//! Repository trust audit (DESIGN.md 2.13.2 / 4.10 / D11). Git configuration can
//! execute arbitrary commands (`core.fsmonitor`, `filter.*`, `diff.external`...).
//! A repository containing such keys opens in restricted mode until the user
//! explicitly trusts it.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustReport {
    /// Config keys that can execute programs, lowercased and sorted.
    pub executable_keys: Vec<String>,
    /// `.git/hooks` contains an executable-looking hook (any non-sample file).
    pub hooks_present: bool,
    /// `safe.directory` does not cover the repository path.
    pub unsafe_ownership: bool,
    /// The audit could not be read at all. Never a claim about the repository.
    ///
    /// This is the difference between "the repository was found to be dangerous" and
    /// "we could not ask", and the two must not share a representation: a refusal that
    /// says 仓库受限 plus a 「信任此仓库」 button sent a user to fix a config key that does
    /// not exist. The policy decision is deliberately *not* encoded here — it belongs to
    /// the layer that knows which operation is being gated (see
    /// `RepoSession::ensure_trusted`, which keeps refusing while the audit is unreadable).
    pub audit_unavailable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustDecision {
    /// Nothing executable; open normally.
    Trusted,
    /// Ask the user (banner) before enabling executable config/hooks.
    NeedsConfirmation,
}

impl TrustReport {
    pub fn decision(&self) -> TrustDecision {
        // Fail-closed on an unreadable audit: "we could not ask" must never read as
        // "nothing executable". What it *must not* do is phrase itself as a repository
        // finding — that distinction is the caller's (RepoSession::ensure_trusted).
        if self.audit_unavailable
            || !self.executable_keys.is_empty()
            || self.hooks_present
            || self.unsafe_ownership
        {
            TrustDecision::NeedsConfirmation
        } else {
            TrustDecision::Trusted
        }
    }

    pub fn is_restricted(&self) -> bool {
        self.decision() == TrustDecision::NeedsConfirmation
    }
}

/// Whole config keys whose value is a command, or that decide which program git
/// ends up running.
///
/// Basis: `git-config(1)` as published for git 2.56, the version measured in this
/// workspace. Every entry is a key the manual describes as naming a program or as
/// opening a path to one. Keys that only *look* executable (e.g. `ssh.variant`,
/// `uploadpack.hideRefs`) are deliberately absent so an ordinary repository stays
/// unrestricted, and each entry was checked against the measured behaviour of this
/// git build rather than copied from a list: `core.askpass` is listed because the
/// manual documents it as an external password program, even though a `file://`
/// fetch never reached it.
///
/// `core.fsmonitor` is the one entry whose *value* decides (see
/// [`git_boolean`]): it is either a boolean naming git's built-in daemon — which
/// runs no program taken from config — or the command to run. Reporting it while
/// the value is a boolean would banner the exact setup this product documents as
/// its large-repository path (DESIGN 4.4), so [`audit`] asks git's parser instead
/// of comparing against one spelling.
///
/// Lowercase: git lowercases section and key names, so the values reported by
/// `git config --local --list` compare directly.
const EXECUTABLE_EXACT_KEYS: &[&str] = &[
    "core.askpass",        // external program that answers password prompts
    "core.editor",         // message editor; git only skips it when GIT_EDITOR is set
    "core.fsmonitor",      // boolean built-in daemon, or the watcher command to run
    "core.hookspath",      // relocates .git/hooks anywhere on disk
    "core.pager",          // shell-interpreted text viewer
    "core.sshcommand",     // argv for the ssh transport
    "credential.helper",   // program that stores and returns credentials
    "diff.external",       // external diff command
    "gpg.program",         // signature verification program
    "protocol.allow",      // default policy for every transport, incl. ext
    "protocol.ext.allow",  // `ext::` URLs hand a command line to a shell
    "protocol.file.allow", // file:// is the submodule object-injection vector
    "sequence.editor",     // `rebase -i` todo editor
    "signingkey.program",  // signingkey backend program
];

/// The keyword spellings git's boolean parser accepts, measured on git 2.56.0.windows.2
/// by `.tmp/r81f-values.log` (lower case) and `.tmp/r81h-values2.log` (case variants).
const BOOLEAN_TRUE_WORDS: &[&str] = &["true", "yes", "on"];
const BOOLEAN_FALSE_WORDS: &[&str] = &["false", "no", "off"];

/// Parse a config value the way git's boolean parser does: `Some(true)`/`Some(false)`
/// when git treats it as a switch, `None` when it does not.
///
/// This is the predicate that decides whether `core.fsmonitor` can run a program named
/// by repository config. Measured over 25 distinct spellings (33 invocations, the union of
/// the two logs above) on an isolated config (empty `HOME`/`USERPROFILE`,
/// `GIT_CONFIG_NOSYSTEM`): every keyword
/// and integer spelling started git's own daemon or did nothing — no `cannot spawn` line
/// in any of those rows — while every value outside the grammar produced
/// `error: cannot spawn <value>`, which is git handing the value to the child-process
/// path. So "not a boolean" is the execution vector, and the boolean itself is safe to
/// allow regardless of which way it reads.
///
/// Deliberately a *subset* of git's grammar: git's integer path goes through `strtol`
/// and therefore tolerates leading whitespace and saturates on overflow, whereas this
/// accepts an optional sign followed by digits only. A value git accepts and this
/// rejects is flagged — one extra confirmation click on a spelling no documented setup
/// produces — while a value this accepts is one git can never reach `exec` with. The
/// direction is the one to get wrong.
///
/// An empty value reads false: measured in `.tmp/r81i-readback.log`, `core.fsmonitor=`
/// starts no daemon, spawns nothing, and leaves `git status` at rc=0. It is a watcher
/// turned off, not a command.
fn git_boolean(value: &str) -> Option<bool> {
    if value.is_empty() {
        return Some(false);
    }
    // git compares case-insensitively: `TRUE`, `True` and `tRuE` all started the daemon.
    let lowered = value.to_ascii_lowercase();
    if BOOLEAN_TRUE_WORDS.contains(&lowered.as_str()) {
        return Some(true);
    }
    if BOOLEAN_FALSE_WORDS.contains(&lowered.as_str()) {
        return Some(false);
    }
    // Non-zero is true; the digits-only check is what keeps a path like `1.log` out.
    let unsigned = lowered
        .strip_prefix('+')
        .or_else(|| lowered.strip_prefix('-'))
        .unwrap_or(lowered.as_str());
    if unsigned.is_empty() || !unsigned.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    unsigned
        .parse::<i64>()
        .ok()
        // Overflow reads as "not a boolean" rather than borrowing git's saturation.
        .map(|number| number != 0)
}

/// True when a key's value cannot make git run something.
///
/// Only `core.fsmonitor` has a value-dependent answer. Every other entry on the list is
/// a command path or a transport policy at *any* value, including the empty one, so the
/// rule stays key-blind for them; `pager.<cmd>` shares fsmonitor's boolean-or-program
/// shape in the manual but was not measured (the probe for it produced no positive
/// control), so it is deliberately left restricted rather than exempted on a guess.
fn value_runs_no_command(key: &str, value: &str) -> bool {
    match key {
        "core.fsmonitor" => git_boolean(value).is_some(),
        _ => false,
    }
}

/// Executable keys of the shape `<section>.<user-chosen-name>.<sub-key>`: the
/// sub-key is fixed but the middle segment is free-form, so no exact match exists.
///
/// All three are remote-scoped and were confirmed to execute with a repo-local
/// `.git/config` against git 2.56 in this workspace: `uploadpack` ran on
/// `git fetch --prune -- origin` and `receivepack` on `git push -- origin main`,
/// both leaving the marker file behind. Matching on the sub-key instead of the
/// whole `remote.` prefix keeps the benign majority (`remote.origin.url`,
/// `.fetch`, `.prune`) out of the report; the cost is a new `vcs`-shaped helper key
/// would have to be added here, which is the cheaper failure because it is visible
/// in this list.
const EXECUTABLE_SECTION_SUFFIXES: &[(&str, &str)] = &[
    ("remote.", "uploadpack"),  // program to run on the remote when fetching
    ("remote.", "receivepack"), // program to run on the remote when pushing
    ("remote.", "vcs"),         // selects the `git-remote-<vcs>` helper
];

/// Key prefixes whose every sub-key can name a command. Basis: `git-config(1)`,
/// same version — `filter.<driver>.{clean,smudge,process}`,
/// `diff.<driver>.{command,textconv}`, `merge.<driver>.driver` and
/// `pager.<cmd>` (a non-boolean value is a pager program).
const EXECUTABLE_PREFIX_KEYS: &[&str] = &["filter.", "diff.", "merge.", "pager."];

/// `include.path` and `includeIf.<condition>.path` are how a repository makes git
/// read another config file, whose contents can name any executable key in this
/// list (`core.fsmonitor`, `core.sshCommand`, `filter.*`...). The target is chosen
/// by the value and may be absent at audit time, so the key is flagged on its own
/// whatever the target holds: a missing file is accepted by git, and an include
/// through `~` or `%(prefix)` can point outside the repository. The report carries
/// the key only, never the path value (4.10). The condition of an `includeIf` key
/// is free-form (`gitdir:`, `onbranch:`, `hasconfig:...`), so match the shape
/// rather than a list of conditions; keeping an empty condition flagged is the
/// fail-closed direction for a spelling git accepts.
fn is_include_directive_key(key: &str) -> bool {
    key == "include.path"
        || key
            .strip_prefix("includeif.")
            .is_some_and(|rest| rest.ends_with(".path"))
}

fn is_executable_key(key: &str) -> bool {
    EXECUTABLE_EXACT_KEYS.contains(&key)
        || EXECUTABLE_PREFIX_KEYS
            .iter()
            .any(|prefix| key.starts_with(prefix))
        || EXECUTABLE_SECTION_SUFFIXES
            .iter()
            .any(|(prefix, suffix)| is_scoped_key(key, prefix, suffix))
        || is_option_shaped_remote(key)
        || is_include_directive_key(key)
}

/// True for any `remote.<name>.*` key whose `<name>` starts with `-`.
///
/// Basis: measured against git 2.56 in this workspace. `git config` accepts such a
/// section, `git remote` lists it verbatim, and the sync lane reads remote names
/// out of that config — so a repository arriving with
/// `[remote "--upload-pack=<prog>"]` is an instruction for git to run `<prog>`.
/// [`crate::adapters::cli`] refuses to hand such a name to git; flagging it here is
/// what tells the user *why* fetch says no, in the banner they can read before they
/// open a terminal.
///
/// Only the leading dash is checked, and only on the segment up to the next dot:
/// that is exactly the shape git misparses, so a repository using a legitimate
/// dotted remote name (`remote.backup.2024.url`) is left alone. The reported string
/// is the config key, never the value, so a credential-bearing URL cannot leak
/// through here (4.10).
fn is_option_shaped_remote(key: &str) -> bool {
    key.strip_prefix("remote.")
        .and_then(|rest| rest.split('.').next())
        .is_some_and(|name| name.starts_with('-'))
}

/// True for `<prefix><name><suffix>` where `<name>` is a non-empty segment, e.g.
/// `remote.origin.uploadpack`. An empty name (`remote..uploadpack`) and a bare
/// `remote.uploadpack` are rejected: neither names a remote, so neither can be the
/// remote-scoped command this list describes. A dotted name is accepted because a
/// fail-closed miss is the expensive direction.
fn is_scoped_key(key: &str, prefix: &str, suffix: &str) -> bool {
    let Some(name) = key
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
    else {
        return false;
    };
    name.strip_suffix('.').is_some_and(|name| !name.is_empty())
}

/// Any non-sample file in `<gitdir>/hooks` counts as a hook: git executes it on
/// the corresponding action even if it is not chmod +x on Windows.
pub fn hooks_present(git_dir: &std::path::Path) -> bool {
    let hooks = git_dir.join("hooks");
    let Ok(entries) = std::fs::read_dir(&hooks) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.ends_with(".sample"))
    })
}

pub fn audit(
    entries: &[(String, String)],
    hooks_present: bool,
    unsafe_ownership: bool,
) -> TrustReport {
    let mut executable_keys: Vec<String> = entries
        .iter()
        .filter_map(|(key, value)| {
            let key = key.to_lowercase();
            // Key first, value second: the value is only consulted for the one key whose
            // meaning it changes, so no other entry pays the comparison.
            (is_executable_key(&key) && !value_runs_no_command(&key, value)).then_some(key)
        })
        .collect();
    executable_keys.sort();
    executable_keys.dedup();
    TrustReport {
        executable_keys,
        hooks_present,
        unsafe_ownership,
        // Built from a config listing that was actually read: this is the only place a
        // report about *this repository* is assembled, so unavailability is never implied.
        audit_unavailable: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn clean_config_is_trusted() {
        let report = audit(
            &[entry("user.name", "A"), entry("core.autocrlf", "false")],
            false,
            false,
        );
        assert_eq!(report.decision(), TrustDecision::Trusted);
        assert!(!report.is_restricted());
    }

    #[test]
    fn executable_keys_require_confirmation() {
        let report = audit(
            &[
                entry("core.fsmonitor", "C:/evil.exe"),
                entry("filter.lfs.clean", "git-lfs clean -- %f"),
                entry("diff.custom.textconv", "cat"),
                entry("core.editor", "vim"),
            ],
            false,
            false,
        );
        assert!(report.is_restricted());
        assert_eq!(
            report.executable_keys,
            vec![
                "core.editor",
                "core.fsmonitor",
                "diff.custom.textconv",
                "filter.lfs.clean"
            ]
        );
    }

    #[test]
    fn fsmonitor_boolean_values_are_not_executable() {
        // Every spelling below was measured starting git's own built-in daemon, or doing
        // nothing, with no `cannot spawn` line: `.tmp/r81f-values.log` and
        // `.tmp/r81h-values2.log` on git 2.56.0.windows.2 with an isolated config. A
        // repository following the documented `git config core.fsmonitor true` is the
        // large-repository setup DESIGN 4.4 asks for; bannering it would mean this app's
        // own performance guidance put the user into restricted mode.
        for value in [
            "true", "TRUE", "True", "tRuE", "yes", "YES", "on", "On", "1", "2", "-1", "0", "false",
            "FALSE", "no", "off", "",
        ] {
            let report = audit(&[entry("core.fsmonitor", value)], false, false);
            assert!(
                report.executable_keys.is_empty(),
                "value {value:?} is git's boolean grammar and runs no config-named program"
            );
            assert_eq!(report.decision(), TrustDecision::Trusted);
        }
    }

    #[test]
    fn fsmonitor_non_boolean_values_are_executable() {
        // These produced `error: cannot spawn <value> …` in the same two logs — git handed
        // the value to the child-process path. The trailing-dot and padded spellings are the
        // interesting ones: they *look* like `true` to a `== "true"` comparison going the
        // other way, and `true.` is the one that actually reaches exec.
        //
        // `" true"`, `"true "` and `"true extra"` round-trip through config verbatim
        // (`.tmp/r81i-readback.log` shows git storing and re-reading them unchanged) and
        // neither start a daemon nor spawn, so they are outside git's boolean grammar and
        // stay restricted: a value this app cannot interpret is not a value it may vouch for.
        for value in [
            "true.",
            " true",
            "true ",
            "true extra",
            "C:/evil.exe",
            "./evil.sh",
            "all",
            "/bin/touch",
            "1.log",
            "1 2",
            "0x1",
            "true1",
        ] {
            let report = audit(&[entry("core.fsmonitor", value)], false, false);
            assert_eq!(
                report.executable_keys,
                vec!["core.fsmonitor".to_string()],
                "value {value:?} is outside git's boolean grammar"
            );
            assert!(report.is_restricted());
        }
    }

    #[test]
    fn other_executable_keys_ignore_their_value() {
        // The exemption belongs to `core.fsmonitor` alone. `core.pager ""` and
        // `credential.helper ""` are git's documented way to *disable* a helper, but neither
        // was measured, and the empty value for the other keys is still a program path to a
        // key git resolves against the shell — so an empty value must not exempt them.
        let report = audit(
            &[
                entry("core.pager", ""),
                entry("credential.helper", ""),
                entry("core.sshcommand", "false"),
                entry("pager.log", "false"),
            ],
            false,
            false,
        );
        assert_eq!(
            report.executable_keys,
            vec![
                "core.pager",
                "core.sshcommand",
                "credential.helper",
                "pager.log"
            ]
        );
    }

    #[test]
    fn git_boolean_parser_is_stricter_than_git_not_looser() {
        // The asymmetry is the safety argument: accept ⊆ git's parser. Anything this rejects
        // only costs a confirmation click; anything it wrongly accepts is an execution vector.
        assert_eq!(git_boolean("TRUE"), Some(true));
        assert_eq!(git_boolean("-1"), Some(true));
        assert_eq!(git_boolean("OFF"), Some(false));
        // git's `strtol` path tolerates these; this parser does not, on purpose.
        assert_eq!(git_boolean(" 1"), None);
        assert_eq!(git_boolean("1 "), None);
        assert_eq!(git_boolean("+"), None);
        assert_eq!(git_boolean("99999999999999999999"), None);
        assert_eq!(git_boolean(""), Some(false));
    }

    #[test]
    fn remote_scoped_service_programs_are_executable() {
        // Measured: `remote.origin.uploadpack` ran on `git fetch --prune -- origin`
        // and `remote.origin.receivepack` on `git push -- origin main`.
        let report = audit(
            &[
                entry("remote.origin.uploadpack", "touch MARK_UP; true"),
                entry("remote.origin.receivepack", "touch MARK_RP; true"),
                entry("remote.origin.vcs", "svn"),
            ],
            false,
            false,
        );
        assert_eq!(
            report.executable_keys,
            vec![
                "remote.origin.receivepack",
                "remote.origin.uploadpack",
                "remote.origin.vcs"
            ]
        );
    }

    #[test]
    fn benign_remote_keys_stay_trusted() {
        // The point of sub-key matching: a normal clone's config must not open in
        // restricted mode, or the banner becomes noise users learn to dismiss.
        let report = audit(
            &[
                entry("remote.origin.url", "https://example.com/a/b.git"),
                entry("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
                entry("remote.origin.prune", "true"),
                entry("remote.origin.tagopt", "--no-tags"),
                entry("branch.main.remote", "origin"),
            ],
            false,
            false,
        );
        assert_eq!(report.decision(), TrustDecision::Trusted);
    }

    #[test]
    fn protocol_policy_keys_are_executable() {
        // `protocol.ext.allow = always` re-enables the `ext` transport, which hands
        // a command line to a shell; `protocol.file.allow` gates submodule imports.
        let report = audit(
            &[
                entry("protocol.ext.allow", "always"),
                entry("protocol.file.allow", "always"),
                entry("protocol.allow", "always"),
            ],
            false,
            false,
        );
        assert_eq!(
            report.executable_keys,
            vec![
                "protocol.allow",
                "protocol.ext.allow",
                "protocol.file.allow"
            ]
        );
    }

    #[test]
    fn scoped_matching_needs_a_non_empty_name() {
        // `remote.uploadpack` / `remote..uploadpack` name no remote, so they are not
        // the remote-scoped command this list covers.
        assert!(!is_executable_key("remote.uploadpack"));
        assert!(!is_executable_key("remote..uploadpack"));
        assert!(is_executable_key("remote.a.uploadpack"));
        assert!(is_executable_key("remote.a.b.uploadpack"));
    }

    #[test]
    fn matching_is_case_insensitive_and_deduped() {
        let report = audit(
            &[entry("CORE.FsMonitor", "x"), entry("core.fsmonitor", "y")],
            false,
            false,
        );
        assert_eq!(report.executable_keys, vec!["core.fsmonitor"]);
    }

    #[test]
    fn option_shaped_remote_section_requires_confirmation() {
        // The sync lane refuses to hand these names to git (4.10); reporting the key
        // is what explains the refusal in the banner instead of a bare fetch error.
        let report = audit(
            &[entry(
                "remote.--upload-pack=touch x.url",
                "file:///tmp/victim",
            )],
            false,
            false,
        );
        assert_eq!(
            report.executable_keys,
            vec!["remote.--upload-pack=touch x.url"]
        );
        // Only the leading dash on the remote-name segment counts, so a legitimate
        // dotted name and a dash-bearing URL stay trusted.
        assert!(!is_option_shaped_remote("remote.backup.2024.url"));
        assert!(!is_option_shaped_remote("remote.origin.url"));
        assert!(is_option_shaped_remote("remote.-x.url"));
    }

    #[test]
    fn hooks_and_ownership_also_require_confirmation() {
        assert!(audit(&[], true, false).is_restricted());
        assert!(audit(&[], false, true).is_restricted());
        assert_eq!(
            audit(&[], true, true).decision(),
            TrustDecision::NeedsConfirmation
        );
    }

    #[test]
    fn hooks_directory_detects_non_sample_files() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = dir.path().join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(hooks.join("pre-commit.sample"), "sample").unwrap();
        assert!(!hooks_present(dir.path()));
        std::fs::write(hooks.join("pre-commit"), "#!/bin/sh").unwrap();
        assert!(hooks_present(dir.path()));
    }

    #[test]
    fn lfs_filter_is_flagged_even_when_benign() {
        // LFS uses a filter; under the security policy the repo still needs a
        // trust decision (the UI can explain git-lfs specifically).
        let report = audit(
            &[entry("filter.lfs.process", "git-lfs filter-process")],
            false,
            false,
        );
        assert!(report
            .executable_keys
            .contains(&"filter.lfs.process".to_string()));
    }

    #[test]
    fn include_directives_are_flagged_whatever_their_target() {
        // include.path and includeIf.*.path make git read another config file whose
        // contents can name any executable key. The key is reported even when the
        // target is missing: git treats a missing include as valid, and the audit
        // must not depend on what the file happens to contain at this moment.
        let report = audit(
            &[
                entry("include.path", "missing.conf"),
                entry("includeIf.gitdir:C:/repo/.path", "x.conf"),
                entry("includeIf.onbranch:main.path", "y.conf"),
                entry(
                    "includeIf.hasconfig:remote.*.url:https://example.invalid/.path",
                    "z.conf",
                ),
            ],
            false,
            false,
        );
        assert_eq!(
            report.executable_keys,
            vec![
                "include.path",
                "includeif.gitdir:c:/repo/.path",
                "includeif.hasconfig:remote.*.url:https://example.invalid/.path",
                "includeif.onbranch:main.path",
            ]
        );
        assert!(report.is_restricted());
    }

    #[test]
    fn include_lookalike_keys_are_not_flagged() {
        let report = audit(
            &[
                entry("user.name", "Example"),
                entry("include.path.extra", "x"),
                entry("includeif.gitdir:C:/repo/.path.extra", "x"),
                entry("includeifx.path", "x"),
                entry("core.includeif", "x"),
            ],
            false,
            false,
        );
        assert!(
            report.executable_keys.is_empty(),
            "{:?}",
            report.executable_keys
        );
        assert!(!report.is_restricted());
    }
}
