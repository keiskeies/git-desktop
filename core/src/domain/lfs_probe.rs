//! Assembling the LFS gate and the install preview out of *raw readings*.
//!
//! [`crate::domain::lfs_fetch`] decides what to do once the state of the world is
//! known. This module decides what the state of the world **is**, from bytes and
//! file listings an adapter collected. The split exists for the same reason every
//! other pure module in this directory exists: the measured shapes — what
//! `git lfs version` prints, what `git lfs env` prints, what a git-lfs hook looks
//! like — are load-bearing and belong in unit tests, not in transport code that a
//! later refactor will rewrite. Nothing here spawns a process or touches a
//! filesystem.
//!
//! ## The measured facts this module encodes
//!
//! Measured on git 2.56.0.windows.2 with git-lfs 3.8.0, isolated config
//! (`GIT_CONFIG_GLOBAL`/`GIT_CONFIG_SYSTEM` pointed at empty files, `LC_ALL=C`,
//! the four git-redirect variables unset), probe repository
//! `.tmp/m33-lfsprobe/` (2026-12-10, D88):
//!
//! * `git config --get filter.lfs.process` in an *uninitialised* repo exits **1**
//!   (unset), and `git lfs env` then prints
//!   `git config filter.lfs.process = ""` — the empty-quoted form
//!   [`crate::domain::lfs_fetch::env_reports_initialised`] parses.
//! * `git lfs install --local` prints `Updated Git hooks.` / `Git LFS initialized.`
//!   and afterwards `git config --local` holds exactly four `filter.lfs.*` keys —
//!   `required`, `clean`, `smudge`, `process` — while `.git/hooks/` gains
//!   `post-checkout`, `post-commit`, `post-merge`, `pre-push`.
//! * **Without that initialisation, `git add` stages the real bytes and git says
//!   nothing**: with `*.bin filter=lfs diff=lfs merge=lfs -text` in
//!   `.gitattributes` and no filter configured, a 3 000-byte `big.bin` staged as a
//!   3 000-byte blob whose first bytes were the literal `AAAA…`; after
//!   `git lfs install --local` the same shape of file (2 000 bytes) staged as a
//!   129-byte pointer. Zero bytes on stderr in both runs. This is why the install
//!   repair is a product feature rather than a terminal exercise, and why the
//!   preview has to be honest about what it changes.
//! * `git lfs install` has **no** `--dry-run`: the flag exits **127** with
//!   `Error: unknown flag: --dry-run` and writes nothing. It does have
//!   `--skip-repo`, `--manual` and `--force`. So a preview cannot be "git-lfs
//!   tells us what it would do"; it has to be "here is what is on disk now",
//!   which is what [`HooksInventory`] and [`LocalFilterState`] provide.

use crate::domain::lfs_fetch::{Gate, LfsAvailability, LfsVersion, MIN_LFS_VERSION};
use std::collections::BTreeMap;

/// Prefix of the line a git-lfs-managed hook uses to call back into git-lfs.
///
/// Basis, measured 2026-12-10 in `.tmp/m33-lfsprobe/repo/.git/hooks/pre-push`
/// (written by git-lfs 3.8.0). The file is three lines; the third is
/// literally `git lfs pre-push "$@"` at column 0, while the line above it
/// mentions `Git LFS` and `git-lfs` *inside a quoted message*. So the marker
/// is this prefix **anchored to the start of a line**, never a whole-buffer
/// `contains`: the project's measured rule for git-adjacent output is that an
/// unanchored substring match turns a repository's own text into a
/// classification. A hook that only mentions git-lfs in a comment or an error
/// string is a *foreign* hook as far as this module is concerned, and the
/// consequence of a false positive here is severe — we would tell the user
/// their own `pre-push` is already an LFS hook, then let a plain
/// `git lfs install` refuse at it and look broken.
pub const LFS_HOOK_LINE_PREFIX: &str = "git lfs ";

/// `true` when some line of `content` *starts* with [`LFS_HOOK_LINE_PREFIX`]
/// followed by a subcommand-shaped word (`[a-z]` then `[a-z0-9-]*`).
///
/// The word check is not decoration, and neither is where it stops. The measured
/// call is `git lfs pre-push "$@"`, so the subcommand token ends at the first
/// whitespace and the arguments after it are irrelevant — requiring the whole
/// remainder to be subcommand-shaped rejects the real hook (verified against the
/// verbatim bytes in the test below). Conversely the prefix itself carries the
/// trailing space, which is what keeps `git lfs.sh` out: that name has no space
/// after `lfs`, so `strip_prefix` never matches. A line of only the prefix plus
/// blanks has no token and is rejected too.
///
/// Leading whitespace is not tolerated, because git-lfs writes the call at column
/// 0 and an indented look-alike is exactly the "inside a message" case the prefix
/// rule exists to reject.
pub fn hook_contains_lfs_call(content: &str) -> bool {
    content.lines().any(|line| {
        let Some(rest) = line.strip_prefix(LFS_HOOK_LINE_PREFIX) else {
            return false;
        };
        match rest.split_whitespace().next() {
            None => false,
            Some(subcommand) => {
                let mut chars = subcommand.chars();
                match chars.next() {
                    Some(first) if first.is_ascii_lowercase() => {}
                    _ => return false,
                }
                chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            }
        }
    })
}

/// What the hooks directory holds, classified by whether git-lfs already owns
/// the file.
///
/// This is a **description of the present**, deliberately not a prediction of
/// the future. git-lfs chooses which hooks it wants, and that set is a property
/// of the installed git-lfs version — the measured 3.8.0 run wrote four files
/// (`post-checkout`, `post-commit`, `post-merge`, `pre-push`), and hard-coding
/// that list as what *will* happen would make the preview a claim about a
/// program we do not control. The honest and more useful statement is the one
/// this struct makes: which hooks exist, which git-lfs already owns, and which
/// belong to somebody else (the case where a plain install refuses and only
/// `--force` — overwriting the user's file — would proceed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HooksInventory {
    /// Hooks that already call git-lfs, so an install has nothing to do to them.
    pub lfs_owned: Vec<String>,
    /// Hooks that exist and do **not** call git-lfs. A custom `pre-push` lands
    /// here, and it is the reason `install` can fail without `--force`.
    pub foreign: Vec<String>,
    /// Every non-template file in the directory. Counting only real hooks
    /// matters: a fresh clone ships ~14 `*.sample` templates, and reporting
    /// those as "18 files will be touched" is the kind of inflated number that
    /// makes a preview untrustworthy.
    pub total: usize,
}

impl HooksInventory {
    /// Classify `(file name, content)` pairs. `name` is the bare file name as
    /// it appears in the hooks directory; ordering is the caller's and is
    /// preserved so the UI list is stable.
    ///
    /// `*.sample` files are excluded from every field: they are git's own
    /// disabled templates, present in every repository created by `git init`,
    /// and one of them (`pre-push.sample`) mentions the very words a naive
    /// matcher would key on.
    pub fn from_hooks<I, S>(hooks: I) -> HooksInventory
    where
        I: IntoIterator<Item = (String, S)>,
        S: AsRef<str>,
    {
        let mut inventory = HooksInventory::default();
        for (name, content) in hooks {
            if name.ends_with(".sample") {
                continue;
            }
            inventory.total += 1;
            if hook_contains_lfs_call(content.as_ref()) {
                inventory.lfs_owned.push(name);
            } else {
                inventory.foreign.push(name);
            }
        }
        inventory
    }

    /// Whether an install has any repository-side work at all. Filters are not
    /// considered here — see [`InstallPreview::is_noop`], which is the question
    /// the UI actually asks.
    pub fn needs_hook_work(&self) -> bool {
        // Derived from [`Self::state`] rather than restated: two expressions of
        // the same rule drift the first time one of them gains an arm.
        !matches!(self.state(), HookState::Owned)
    }

    /// Which of the three hook situations this inventory describes.
    ///
    /// An enum rather than two booleans because the UI sentence differs per
    /// case and a boolean pair invites a renderer to draw its own precedence:
    /// a repository with both foreign hooks *and* no LFS hook needs the
    /// "your own pre-push will block this" warning, not the friendlier "nothing
    /// is set up yet". Foreign therefore outranks empty.
    pub fn state(&self) -> HookState {
        if !self.foreign.is_empty() {
            HookState::Foreign
        } else if self.lfs_owned.is_empty() {
            HookState::None
        } else {
            HookState::Owned
        }
    }
}

/// The three hook situations an install can meet. See
/// [`HooksInventory::state`] for why these are cases rather than flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookState {
    /// Every hook present already calls git-lfs: nothing to do.
    Owned,
    /// No hooks at all (or only git's disabled templates).
    None,
    /// At least one hook belongs to somebody else, so a plain install refuses
    /// and only `--force` — replacing the user's file — proceeds.
    Foreign,
}

impl HookState {
    pub fn message_key(self) -> &'static str {
        match self {
            HookState::Owned => "lfs.hooks.owned",
            HookState::None => "lfs.hooks.none",
            HookState::Foreign => "lfs.hooks.foreign",
        }
    }
}

/// The four `filter.lfs.*` keys a complete git-lfs filter setup writes locally.
///
/// Basis, measured 2026-12-10 after `git lfs install --local`
/// (`git config --local --get-regexp '^filter\.lfs\.'`): `filter.lfs.required`,
/// `filter.lfs.clean`, `filter.lfs.smudge`, `filter.lfs.process`. This list is
/// used to describe a state (`Absent` / `Partial` / `Complete`), never to write
/// or to "repair" anything — we never set a filter ourselves, because the
/// correct values belong to git-lfs and a guessed `git-lfs clean -- %f` from us
/// would be this tool's definition of a filter rather than git's.
pub const FILTER_KEYS: [&str; 4] = [
    "filter.lfs.required",
    "filter.lfs.clean",
    "filter.lfs.smudge",
    "filter.lfs.process",
];

/// How much of the filter configuration this repository has.
///
/// The distinction that earns three states instead of a boolean is the D88
/// footgun: `Absent` is the state where `git add` quietly commits real bytes,
/// while `Partial` is a half-configured repo (a filter removed by hand, or an
/// interrupted `--file=` edit) whose behaviour depends on which key survived.
/// Both block transfers, but they are different sentences in the UI and a
/// boolean would collapse them into the less actionable one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalFilterState {
    /// None of [`FILTER_KEYS`] is set.
    Absent,
    /// Some are set. `present` lists which, `missing` which are not.
    Partial {
        present: Vec<String>,
        missing: Vec<String>,
    },
    /// All of [`FILTER_KEYS`] is set.
    Complete,
}

impl LocalFilterState {
    /// Classify a `--local` config dump. Keys are compared exactly as
    /// `git config --list --local` spells them (`filter.lfs.clean`), and a key
    /// whose value is empty counts as **absent**: `filter.lfs.process = ""` is
    /// precisely the shape `git lfs env` prints in an uninitialised repo when a
    /// user has cleared the value by hand, and treating it as configured would
    /// re-open the silent-real-bytes bug this whole lane exists to close.
    pub fn from_local_config<'a, I>(entries: I) -> LocalFilterState
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let map: BTreeMap<&str, &str> = entries
            .into_iter()
            .filter(|(_, value)| !value.trim().is_empty())
            .collect();
        let present: Vec<String> = FILTER_KEYS
            .iter()
            .filter(|key| map.contains_key(*key))
            .map(|key| (*key).to_string())
            .collect();
        let missing: Vec<String> = FILTER_KEYS
            .iter()
            .filter(|key| !map.contains_key(*key))
            .map(|key| (*key).to_string())
            .collect();
        match (present.is_empty(), missing.is_empty()) {
            (true, _) => LocalFilterState::Absent,
            (false, true) => LocalFilterState::Complete,
            (false, false) => LocalFilterState::Partial { present, missing },
        }
    }

    /// Whether transfers may run: only a complete filter set counts.
    pub fn filters_installed(&self) -> bool {
        matches!(self, LocalFilterState::Complete)
    }

    /// Copy key for the state, so the panel never derives its own sentence from
    /// a match it could get backwards. `partial` gets its own key rather than
    /// reusing `absent`'s because the actionable advice differs: an absent set
    /// is "this repo was never set up", a partial one is "something here is
    /// half-removed, and which filter survived decides what `git add` does".
    pub fn message_key(&self) -> &'static str {
        match self {
            LocalFilterState::Absent => "lfs.filters.absent",
            LocalFilterState::Partial { .. } => "lfs.filters.partial",
            LocalFilterState::Complete => "lfs.filters.complete",
        }
    }
}

/// Which half of "is git-lfs usable here" the readings support.
///
/// [`crate::domain::lfs_fetch::Initialised`] — re-exported here because this is
/// the module that computes it — carries the third state, so no folding happens
/// in this layer any more. That is deliberate: the fold was a `bool` in `Gate`,
/// which forced the caller that could not read `git lfs env` to choose between
/// two user-visible lies (claim the repository is uninitialised, or let a
/// transfer run where `git add` may silently commit real bytes). The gate now
/// reports `Unknown` as its own block cause, so a probe failure is visible
/// instead of being laundered into a setup offer.
pub use crate::domain::lfs_fetch::Initialised;

/// Is git-lfs present and new enough, given the raw answer to
/// `git lfs version`?
///
/// `output` is the captured stdout only when the spawn succeeded and git
/// reported success — the capability probe's rule (`adapters/cli.rs`
/// `capabilities`: a non-zero `git lfs version` means the extension is absent,
/// which is the answer we want). `None` therefore means "not a git command".
///
/// A *successful but unparsable* banner is kept distinct from "missing"
/// ([`LfsAvailability::Unrecognised`]). Consequence of folding the two: a
/// distribution that decorates the banner (a vendor suffix before the version,
/// a wrapper script printing a notice first) would be reported to the user as
/// "git-lfs is not installed — install it", sending them to fix a dependency
/// that is sitting right there. That is a worse failure than an honest
/// "we could not read git-lfs's version, transfers are disabled until that is
/// checked", and it is the same posture as [`Initialised::Unknown`] above.
pub fn availability_of(version_line: Option<&str>) -> LfsAvailability {
    match version_line {
        None => LfsAvailability::BinaryMissing,
        Some(text) => match LfsVersion::parse_output(text) {
            Some(version) if version.at_least(MIN_LFS_VERSION) => LfsAvailability::Present(version),
            Some(version) => LfsAvailability::VersionTooOld(version),
            None => LfsAvailability::Unrecognised(text.trim().to_string()),
        },
    }
}

/// What an explicit `git lfs install --local` would meet on this repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallPreview {
    pub availability: LfsAvailability,
    pub filters: LocalFilterState,
    pub hooks: HooksInventory,
    /// The directory the hooks were read from: `core.hooksPath` when set,
    /// otherwise the repository's own `hooks` directory. Carried because the
    /// preview must name the place it is about to write into — a "files will
    /// change" notice without a path is a warning the user cannot verify. The
    /// adapter resolves it (git's own precedence), this type only reports it.
    pub hooks_dir: String,
    /// `true` when `core.hooksPath` redirected the hooks elsewhere. Then the
    /// files are *shared* with every other worktree and possibly with hooks the
    /// user maintains for other tools, which changes how loudly the preview has
    /// to speak.
    pub hooks_path_override: bool,
}

impl InstallPreview {
    /// Nothing to do: filters complete and no foreign hook in the way.
    ///
    /// Note what is *not* required here — that every hook is already
    /// git-lfs-owned. A repository may legitimately have zero hooks of any kind
    /// and complete filters after `install --skip-repo`; offering an install
    /// there would be noise. Conversely foreign hooks always keep the entry
    /// live, because the run may refuse at them and the user needs to see why.
    pub fn is_noop(&self) -> bool {
        self.filters.filters_installed() && self.hooks.foreign.is_empty()
    }
}

/// Assemble [`Initialised`] from `git lfs env` output.
pub fn initialised_of(env_output: Option<&str>) -> Initialised {
    match env_output.and_then(crate::domain::lfs_fetch::env_reports_initialised) {
        Some(true) => Initialised::Yes,
        Some(false) => Initialised::No,
        None => Initialised::Unknown,
    }
}

/// The gate, from the two readings that answer its two questions.
///
/// Lives here rather than as a [`crate::domain::lfs_fetch::Gate`] constructor
/// because the gate is this module's answer — `lfs_fetch` deliberately does not
/// know how the state of the world is read, and importing [`availability_of`]
/// into it would invert the dependency this file's module note states.
///
/// The two arguments are the raw captures, not the readings struct: this module
/// stays free of the port types, exactly like every other function here. Callers
/// that hold [`crate::ports::LfsProbeReadings`] destructure it once at the
/// boundary.
pub fn gate_of(version_output: Option<&str>, env_output: Option<&str>) -> Gate {
    Gate {
        availability: availability_of(version_output),
        initialised: initialised_of(env_output),
    }
}

/// The install preview, from the readings that describe what an install would
/// meet. Split out of the session so the *meaning* of an install — which config
/// keys, which hooks, which directory — stays under this module's unit tests
/// instead of being re-derived by every caller that shows the dialog.
pub fn install_preview_of(
    version_output: Option<&str>,
    local_filter_entries: &[(String, String)],
    hooks: &[(String, String)],
    hooks_dir: String,
    hooks_path_override: bool,
) -> InstallPreview {
    InstallPreview {
        availability: availability_of(version_output),
        filters: LocalFilterState::from_local_config(
            local_filter_entries
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str())),
        ),
        hooks: HooksInventory::from_hooks(hooks.iter().map(|(n, c)| (n.clone(), c.as_str()))),
        hooks_dir,
        hooks_path_override,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::lfs_fetch::BlockCause;

    /// The measured git-lfs 3.8.0 `pre-push`, copied from
    /// `.tmp/m33-lfsprobe/repo/.git/hooks/pre-push` (2026-12-10). Kept verbatim
    /// so the marker rule is tested against the real bytes, not against a
    /// tidy paraphrase of them.
    const MEASURED_PRE_PUSH: &str = concat!(
        "#!/bin/sh\n",
        "command -v git-lfs >/dev/null 2>&1 || { printf >&2 \"\\n%s\\n\\n\" \"This repository is configured for Git LFS but 'git-lfs' was not found on your path. If you no longer wish to use Git LFS, remove this hook by deleting the 'pre-push' file in the hooks directory (set by 'core.hookspath'; usually '.git/hooks').\"; exit 2; }\n",
        "git lfs pre-push \"$@\"\n",
    );

    #[test]
    fn measured_git_lfs_hook_is_recognised() {
        assert!(hook_contains_lfs_call(MEASURED_PRE_PUSH));
    }

    #[test]
    fn a_hook_that_only_mentions_git_lfs_in_text_is_foreign() {
        // The exact hazard: the guard line above the call contains `git-lfs`
        // and `Git LFS`, and a whole-buffer `contains` would classify a user's
        // own hook as LFS-owned if it quoted that message.
        assert!(!hook_contains_lfs_call(
            "#!/bin/sh\n# Runs after Git LFS. Handles git-lfs deploys.\nexit 0\n"
        ));
        assert!(!hook_contains_lfs_call("echo \"git lfs pre-push \"$@\"\n"));
    }

    #[test]
    fn indented_and_truncated_lookalikes_are_foreign() {
        assert!(!hook_contains_lfs_call("  git lfs pre-push \"$@\"\n"));
        assert!(!hook_contains_lfs_call("git lfs \n"));
        assert!(!hook_contains_lfs_call("git lfs.sh now\n"));
        assert!(!hook_contains_lfs_call(""));
    }

    #[test]
    fn a_tab_indented_call_is_still_foreign() {
        // Falsifier for a `trim_start()` shortcut: git-lfs writes at column 0,
        // and accepting indentation would accept the message-quoted case.
        assert!(!hook_contains_lfs_call("\tgit lfs pre-push\n"));
    }

    #[test]
    fn sample_templates_never_count_as_hooks() {
        let inventory = HooksInventory::from_hooks([
            ("pre-push.sample".to_string(), "pre-push stuff".to_string()),
            ("applypatch-msg.sample".to_string(), "x".to_string()),
        ]);
        assert_eq!(inventory.total, 0);
        assert!(inventory.lfs_owned.is_empty() && inventory.foreign.is_empty());
        // Invisible templates leave the repo indistinguishable from the measured
        // empty-hooks directory, so the install offer stays live. Had a template
        // counted as owned, `needs_hook_work` would go false here and the panel
        // would claim git-lfs already owns a hook that nothing runs.
        assert!(inventory.needs_hook_work());
    }

    #[test]
    fn a_sample_that_mentions_the_call_is_still_invisible() {
        // `pre-push.sample` ships with git and its text is full of the words a
        // naive matcher keys on. Content must not rescue a template from the
        // name-based exclusion.
        let inventory = HooksInventory::from_hooks([(
            "pre-push.sample".to_string(),
            MEASURED_PRE_PUSH.to_string(),
        )]);
        assert_eq!(inventory.total, 0);
        assert!(inventory.lfs_owned.is_empty());
    }

    #[test]
    fn inventory_separates_owned_from_foreign_and_keeps_order() {
        let inventory = HooksInventory::from_hooks([
            ("pre-push".to_string(), MEASURED_PRE_PUSH.to_string()),
            ("pre-commit".to_string(), "#!/bin/sh\nexit 0\n".to_string()),
            ("post-merge".to_string(), MEASURED_PRE_PUSH.to_string()),
        ]);
        assert_eq!(inventory.total, 3);
        assert_eq!(inventory.lfs_owned, vec!["pre-push", "post-merge"]);
        assert_eq!(inventory.foreign, vec!["pre-commit"]);
        assert!(inventory.needs_hook_work());
    }

    #[test]
    fn empty_hooks_directory_needs_hook_work_and_offers_install() {
        // The measured uninitialised repo: zero non-sample files, zero filters.
        let inventory = HooksInventory::from_hooks(Vec::<(String, String)>::new());
        assert_eq!(inventory.total, 0);
        assert!(inventory.needs_hook_work());
    }

    #[test]
    fn complete_state_needs_no_install_even_with_an_empty_hooks_dir() {
        let preview = InstallPreview {
            availability: LfsAvailability::Present(MIN_LFS_VERSION),
            filters: LocalFilterState::Complete,
            hooks: HooksInventory::default(),
            hooks_dir: ".git/hooks".to_string(),
            hooks_path_override: false,
        };
        assert!(preview.is_noop());
    }

    #[test]
    fn foreign_hook_keeps_the_entry_live_even_with_complete_filters() {
        let preview = InstallPreview {
            availability: LfsAvailability::Present(MIN_LFS_VERSION),
            filters: LocalFilterState::Complete,
            hooks: HooksInventory {
                lfs_owned: vec![],
                foreign: vec!["pre-push".to_string()],
                total: 1,
            },
            hooks_dir: ".git/hooks".to_string(),
            hooks_path_override: false,
        };
        assert!(!preview.is_noop(), "a custom pre-push must stay visible");
    }

    #[test]
    fn measured_post_install_config_is_complete() {
        // Verbatim from `git config --local --get-regexp '^filter\.lfs\.'`
        // after `git lfs install --local`, 2026-12-10.
        let state = LocalFilterState::from_local_config([
            ("filter.lfs.required", "true"),
            ("filter.lfs.clean", "git-lfs clean -- %f"),
            ("filter.lfs.smudge", "git-lfs smudge -- %f"),
            ("filter.lfs.process", "git-lfs filter-process"),
        ]);
        assert_eq!(state, LocalFilterState::Complete);
        assert!(state.filters_installed());
    }

    #[test]
    fn measured_uninitialised_repo_is_absent() {
        // `git config --get filter.lfs.process` exited 1 there, so a `--local`
        // dump carries none of the four keys.
        let state = LocalFilterState::from_local_config([("core.repositoryformatversion", "0")]);
        assert_eq!(state, LocalFilterState::Absent);
        assert!(!state.filters_installed());
    }

    #[test]
    fn an_empty_value_counts_as_absent_not_configured() {
        // The `filter.lfs.process = ""` shape `git lfs env` shows when a value
        // was cleared by hand. Folding it into "present" re-opens the silent
        // real-bytes commit, which is the whole reason D88 exists.
        let state = LocalFilterState::from_local_config([
            ("filter.lfs.process", ""),
            ("filter.lfs.clean", "git-lfs clean -- %f"),
            ("filter.lfs.smudge", "git-lfs smudge -- %f"),
            ("filter.lfs.required", "true"),
        ]);
        assert!(!state.filters_installed());
        match state {
            LocalFilterState::Partial { present, missing } => {
                assert_eq!(missing, vec!["filter.lfs.process"]);
                assert_eq!(present.len(), 3);
            }
            other => panic!("expected Partial, got {other:?}"),
        }
    }

    #[test]
    fn all_empty_values_are_absent_rather_than_partial() {
        let state = LocalFilterState::from_local_config([
            ("filter.lfs.process", ""),
            ("filter.lfs.clean", "   "),
        ]);
        assert_eq!(state, LocalFilterState::Absent);
    }

    #[test]
    fn measured_version_banner_is_present() {
        // `git lfs version` on the probe host, single line (`logs/s116` shape).
        let availability =
            availability_of(Some("git-lfs/3.8.0 (GitHub; windows amd64; go 1.25.1)"));
        assert_eq!(
            availability,
            LfsAvailability::Present(LfsVersion {
                major: 3,
                minor: 8,
                patch: 0
            })
        );
    }

    #[test]
    fn missing_command_is_missing_and_not_unrecognised() {
        assert_eq!(availability_of(None), LfsAvailability::BinaryMissing);
    }

    #[test]
    fn a_parsing_failure_is_reported_as_unrecognised_not_missing() {
        // The honesty test for this module: a vendor wrapper that exits 0 with a
        // banner we cannot parse must not be reported as "install git-lfs".
        let availability = availability_of(Some("git-lfs enterprise wrapper (no version info)"));
        match availability {
            LfsAvailability::Unrecognised(raw) => assert!(raw.contains("enterprise wrapper")),
            other => panic!("expected Unrecognised, got {other:?}"),
        }
    }

    #[test]
    fn unrecognised_raw_text_is_trimmed_but_not_rewritten() {
        match availability_of(Some("  hello  \n")) {
            LfsAvailability::Unrecognised(raw) => assert_eq!(raw, "hello"),
            other => panic!("expected Unrecognised, got {other:?}"),
        }
    }

    #[test]
    fn too_old_version_keeps_its_number_for_the_upgrade_offer() {
        // MIN_LFS_VERSION is the floor lane C measured as the first release with
        // the `filter-process` shape this lane relies on.
        let availability = availability_of(Some("git-lfs/2.0.0 (GitHub; windows amd64; go 1.14)"));
        match availability {
            LfsAvailability::VersionTooOld(v) => assert_eq!((v.major, v.minor, v.patch), (2, 0, 0)),
            other => panic!("expected VersionTooOld, got {other:?}"),
        }
    }

    #[test]
    fn unknown_reaches_the_gate_as_its_own_block_cause() {
        assert_eq!(initialised_of(None), Initialised::Unknown);
        assert_eq!(
            initialised_of(Some("nothing we measured\n")),
            Initialised::Unknown
        );
        // The falsifier for the old `bool` gate: a read failure must surface as
        // "state unknown", never as the setup offer.
        let gate = crate::domain::lfs_fetch::Gate {
            availability: LfsAvailability::Present(MIN_LFS_VERSION),
            initialised: initialised_of(None),
        };
        assert_eq!(gate.blocked(), Some(BlockCause::StateUnknown));
        assert_eq!(
            gate.blocked().map(BlockCause::message_key),
            Some("lfs.state_unknown")
        );
        let uninitialised = crate::domain::lfs_fetch::Gate {
            availability: LfsAvailability::Present(MIN_LFS_VERSION),
            initialised: initialised_of(Some("git config filter.lfs.process = \"\"\n")),
        };
        assert_eq!(
            uninitialised.blocked(),
            Some(BlockCause::NotInitialised),
            "a real `no` keeps its own, more actionable sentence"
        );
    }

    #[test]
    fn measured_env_shapes_decide_yes_and_no() {
        let yes = "git-lfs/3.8.0 (GitHub; windows amd64; go 1.25.1)\ngit config filter.lfs.process = \"git-lfs filter-process\"\n";
        let no = "git-lfs/3.8.0 (GitHub; windows amd64; go 1.25.1)\ngit config filter.lfs.process = \"\"\n";
        assert_eq!(initialised_of(Some(yes)), Initialised::Yes);
        assert_eq!(initialised_of(Some(no)), Initialised::No);
    }

    #[test]
    fn a_repository_file_mentioning_the_env_line_does_not_claim_initialisation() {
        // The prefix in `env_reports_initialised` is anchored on the line
        // start; a file in the repo containing the text must not flip the gate.
        let text =
            "notes/git-lfs.md says: git config filter.lfs.process = \"git-lfs filter-process\"\n";
        assert_ne!(initialised_of(Some(text)), Initialised::Yes);
    }

    #[test]
    fn gate_of_agrees_with_the_hand_built_gate() {
        // The fold the session uses must be the same judgement the hand-built
        // gates above express — one reading path, not a second opinion.
        let g = gate_of(
            Some("git-lfs/3.8.0 (GitHub; windows amd64; go 1.25.1)"),
            Some("git config filter.lfs.process = \"git-lfs filter-process\"\n"),
        );
        assert_eq!(g.blocked(), None);
        assert_eq!(g.initialised, Initialised::Yes);
        let missing = gate_of(None, None);
        assert_eq!(missing.availability, LfsAvailability::BinaryMissing);
        assert_eq!(
            missing.blocked().map(BlockCause::message_key),
            Some("lfs.binary_missing")
        );
    }

    #[test]
    fn install_preview_of_reads_the_measured_initialised_shapes() {
        // A repo where git-lfs is installed and initialised: filters complete,
        // the four hooks it writes are its own, so the preview is a no-op and the
        // session hides the install button entirely.
        let config: Vec<(String, String)> = FILTER_KEYS
            .iter()
            .map(|k| (k.to_string(), "git-lfs filter-process".to_string()))
            .collect();
        let hooks: Vec<(String, String)> = ["pre-push", "post-checkout", "post-merge"]
            .iter()
            .map(|n| (n.to_string(), MEASURED_PRE_PUSH.to_string()))
            .collect();
        let preview = install_preview_of(
            Some("git-lfs/3.8.0 (GitHub; windows amd64; go 1.25.1)"),
            &config,
            &hooks,
            ".git/hooks".to_string(),
            false,
        );
        assert!(preview.is_noop());
        assert_eq!(preview.hooks.state(), HookState::Owned);
        assert_eq!(preview.filters, LocalFilterState::Complete);

        // The user's own `pre-push` alongside the filters: the entry stays live
        // and `--force` is the only thing that could proceed.
        let mut mixed = hooks.clone();
        mixed.push(("pre-commit".to_string(), "#!/bin/sh\nexit 0\n".to_string()));
        let preview = install_preview_of(
            Some("git-lfs/3.8.0 (GitHub; windows amd64; go 1.25.1)"),
            &config,
            &mixed,
            "/shared/hooks".to_string(),
            true,
        );
        assert!(!preview.is_noop());
        assert_eq!(preview.hooks.foreign, vec!["pre-commit".to_string()]);
        assert!(preview.hooks_path_override);

        // Empty config dump = a fresh clone: nothing installed, no hooks.
        let preview = install_preview_of(
            Some("git-lfs/3.8.0 (GitHub; windows amd64; go 1.25.1)"),
            &[],
            &[],
            ".git/hooks".to_string(),
            false,
        );
        assert_eq!(preview.filters, LocalFilterState::Absent);
        assert_eq!(preview.hooks.state(), HookState::None);
        assert!(
            !preview.is_noop(),
            "an uninitialised repo is offered an install"
        );
    }
}
