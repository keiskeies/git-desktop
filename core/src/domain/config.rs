//! Reads of single `git config` keys and the prefill they imply.
//!
//! Two things live here, and they are related in one direction only: the config
//! *scope* vocabulary (git's own `--show-scope` labels, shared by every surface
//! that answers "configured where?") and the commit-template read
//! (DESIGN.md 2.2 ✎ 提交模板 / 2.11.2, wireframe DESIGN.md 5.3 `[模板]`).
//!
//! # Why the scope vocabulary moved out of [`crate::domain::identity`]
//! It is git's vocabulary, not the identity surface's: `commit.template`,
//! `user.signingkey` and every later config read answers the same
//! "which layer won" question, and a second enum for the same five labels is the
//! kind of near-duplicate that drifts (D31: the engine states a fact once and
//! consumers read it). The identity surface keeps its established name through a
//! re-export so its wire contract did not have to change for a rename.
//!
//! # Measured basis for the labels (git 2.56.0.windows.2, `.tmp/ct-p4.log`)
//! `git config --list --show-scope` prints exactly `system`, `global`, `local`,
//! `worktree` and **`command`** — the last one for a value coming from `-c` on
//! the command line *or* from `GIT_CONFIG_PARAMETERS`. Identity's enum predated
//! that measurement and had no `command` arm, so an identity defined only by a
//! `-c` override was shown with its value and no provenance; it now says what it
//! is. An unrecognised label still yields `None` rather than a guess, which is
//! how a scope added by a future git degrades to "value without provenance"
//! instead of pointing the user at the wrong file to edit.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// The config layer a value was read from, in git's resolution order (later
/// overrides earlier per key).
///
/// Distinct from [`crate::ports::IdentityScope`], which is a *write* target
/// (`Repository` / `Global`): a read answer cannot be encoded as a two-value
/// write target, because "configured in the system config" and "not configured
/// at all" must not render the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigScope {
    /// System-wide config (`%(prefix)/etc/gitconfig`).
    System,
    /// `~/.gitconfig` / `$XDG_CONFIG_HOME/git/config` (and their includes).
    Global,
    /// Repository config (`.git/config`, including the files it includes).
    Local,
    /// Per-worktree config (`config.worktree`) — a layer git resolves and this
    /// product surfaces, but never writes: `GitWrite::set_identity` has no
    /// worktree target.
    Worktree,
    /// A value injected for one invocation: `-c key=value` on the command line
    /// or an entry in `GIT_CONFIG_PARAMETERS` (`.tmp/ct-p4.log`). Never a target
    /// this product writes, and never "what the person configured on this
    /// machine" — which is why the *person* identity reading excludes it.
    Command,
}

impl ConfigScope {
    /// Maps a git `--show-scope` label onto this enum. An unrecognised label —
    /// a scope added by a future git — yields `None`, so the value is kept
    /// without a claimed layer instead of being guessed into one. Matching is
    /// exact: git emits these labels in this exact case (gitconfig(5) /
    /// `scope_name()` in git's `config.c`).
    pub fn from_git_label(label: &str) -> Option<Self> {
        match label {
            "system" => Some(Self::System),
            "global" => Some(Self::Global),
            "local" => Some(Self::Local),
            "worktree" => Some(Self::Worktree),
            "command" => Some(Self::Command),
            _ => None,
        }
    }

    /// The git label this variant was parsed from; inverse of
    /// [`ConfigScope::from_git_label`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Global => "global",
            Self::Local => "local",
            Self::Worktree => "worktree",
            Self::Command => "command",
        }
    }
}

/// One config value plus the layer that owns it — the answer to
/// `git config --show-scope --get <key>`.
///
/// `scope: None` means the value was read but its layer could not be attributed
/// (unknown scope label): showing a real value without provenance beats hiding
/// it, while the "configured where?" affordance stays honest by omitting the
/// layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedValue {
    /// git's own expansion when the read asked for one (see
    /// [`crate::ports::GitRead::scoped_path_value`]): `~/x` becomes an absolute
    /// path, an absolute value stays absolute, and a relative value is returned
    /// unchanged because resolving it is the caller's job — see
    /// [`resolve_relative_path`].
    pub value: String,
    pub scope: Option<ConfigScope>,
}

/// The framing of `git config --show-scope --get -z <key>`: one `<scope>\0`
/// field followed by one `<value>\0` field.
///
/// Basis: probe `.tmp/ct-p10.log` against git 2.56.0.windows.2, dumped with
/// `od -c` (probe 8 read the same output through a shell variable and lost the
/// NULs, which is why this measurement had to be redone without a text filter).
/// The cases that shape the parser:
///
/// - `local\0.gitmessage\0` — the ordinary case (Q27a).
/// - `local\0\0` — a value set to the empty string is a *real* value, not an
///   unset key (Q27e; `git commit` then fails with `could not read ''`, so the
///   caller must keep it and let the read report a broken template).
/// - `local\0first\nsecond\0` — a value containing a real LF keeps it inside the
///   field, which is the whole reason `-z` is mandatory (Q27g).
/// - surrounding spaces are preserved verbatim (Q29: `local\0   .gitmessage   \0`),
///   so nothing here trims.
/// - a key set in several layers yields **one** pair: `--get` prints the
///   effective value only, and it is the winning layer (Q31 `local\0local-tpl\0`
///   with the key present in both global and local).
///
/// Returns `Ok(None)` only for an *unset* key, which the adapter signals with an
/// empty stdout; `Err` means the stream is not in the framing measured above,
/// and the caller must surface that rather than guess a value out of it.
pub fn parse_scoped_get_stream(stdout: &[u8]) -> Result<Option<ScopedValue>, ScopeStreamError> {
    if stdout.is_empty() {
        return Ok(None);
    }
    // git terminates the last field too (Q27a ends with `\0`), so a trailing
    // separator is framing, not an empty extra value. Splitting after dropping
    // it yields exactly [scope, value] for every measured shape.
    let body = stdout.strip_suffix(&[0u8]).unwrap_or(stdout);
    let mut fields = body.split(|byte| *byte == 0);
    // SAFETY of the shape: `split` on a non-empty body always yields a first
    // field, so the `while let` below cannot silently swallow a lone field.
    let Some(scope_field) = fields.next() else {
        return Err(ScopeStreamError::MissingScope);
    };
    let Some(value_field) = fields.next() else {
        return Err(ScopeStreamError::MissingValue);
    };
    if fields.next().is_some() {
        // More than one pair would mean `--get` stopped being "the one effective
        // value". Rather than pick one, refuse: an unattributed template is
        // better than a template that is not the one git would have used.
        return Err(ScopeStreamError::UnexpectedEntries);
    }
    let scope_label =
        std::str::from_utf8(scope_field).map_err(|_| ScopeStreamError::UnreadableScopeLabel)?;
    // An unrecognised label is not an error: the value is real and stays, only
    // the attribution is withheld (see [`ScopedValue::scope`]).
    let scope = ConfigScope::from_git_label(scope_label);
    let value = std::str::from_utf8(value_field)
        .map_err(|_| ScopeStreamError::UnreadableValue)?
        .to_string();
    Ok(Some(ScopedValue { value, scope }))
}

/// `git config --show-scope --get -z` printed something this build cannot read.
/// Reported, never salvaged: every arm means "the answer we would give is a
/// guess".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeStreamError {
    /// No scope field before the first separator.
    MissingScope,
    /// A scope field with no value field after it.
    MissingValue,
    /// More than one `scope`/`value` pair.
    UnexpectedEntries,
    /// The scope label is not UTF-8 (labels are ASCII in git's source).
    UnreadableScopeLabel,
    /// The value is not UTF-8. A GUI cannot show it and this product does not
    /// lossy-decode config content it may later write back.
    UnreadableValue,
}

/// Join a path that git leaves relative to the directory git resolves it
/// against, leaving every other spelling untouched.
///
/// # Why the caller resolves at all
/// `git config --path` expands `~/x` and absolute values but **not** relative
/// ones (probe `.tmp/ct-p7.log` Q21a/b/e: `--path` printed `.gitmessage` and
/// `./gone.txt` unchanged), so the join is this product's job — and joining onto
/// the wrong directory prefill a different file than the one `git commit` would
/// have used, which no error message would ever reveal.
///
/// # The base: the current worktree's top level, for *every* config layer
/// Measured in `.tmp/ct-p11.log` with the editor recording the first line of the
/// buffer git handed it, one candidate file per plausible base:
///
/// - **not the process cwd** — `A.txt` run from `sub/` opened the top-level file
///   while `sub/A.txt` existed next to it (Q33b; same in a linked worktree, Q33f).
/// - **not `.git/`** — `.git/A.txt` existed and was never chosen (Q33a).
/// - **not the directory holding the config that named it** — a value set only in
///   `GIT_CONFIG_GLOBAL`, with `home/A.txt` present, still read the repository's
///   top-level file (Q33c/Q33d). This is the one that would have been a plausible
///   guess and is wrong: the layer decides *which value wins*, never *what it is
///   relative to*.
/// - **the current worktree's top level** — the same global value opened
///   *that worktree's* `A.txt` inside a linked worktree (Q33e), and a local value
///   set in the linked worktree stayed inside it (Q33j) while the main checkout
///   kept reading its own (Q33k).
///
/// So one base serves every layer: [`crate::ports::GitRead`]'s session root, which
/// *is* the current worktree. That is why this function takes a single `root`
/// instead of a per-scope base table, and why the caller must pass the worktree it
/// is showing rather than the main checkout.
///
/// `../` is not special-cased: `A.txt` → repo top, `../A.txt` → the parent
/// directory, both matching git (Q33i opened the parent's file), because a
/// template outside the repository is a legitimate thing to configure.
///
/// # The one spelling this cannot reproduce
/// A value starting with `/` on Windows: `std::path::Path::is_absolute()` says
/// relative (no prefix) while git-for-windows opens it under the msys root, so
/// for that one exotic value the path we try is the repository-relative reading.
/// It is reported as a not-found naming the path actually opened, never as a
/// silent read of a different file. A value configured that way is rare on
/// Windows by construction: the MSYS shell rewrites `/x` in a `git config`
/// argument before git sees it (observed in `.tmp/ct-p10.log` Q27d, where the
/// *stored* value was already `C:/Program Files/Git/x.txt`).
#[must_use]
pub fn resolve_relative_path(value: &str, root: &Path) -> std::path::PathBuf {
    let path = std::path::Path::new(value);
    // `\...` and `\\server\share` are absolute on Windows and `is_absolute`
    // knows both; the leading-slash test covers the POSIX spelling on every
    // platform (where `is_absolute` already agrees) and documents the Windows
    // exception above rather than hiding it.
    if path.is_absolute() || value.starts_with('/') || value.starts_with('\\') {
        return path.to_path_buf();
    }
    root.join(path)
}

/// Whether the layer that owns a template value is repository data.
///
/// This is the trust gate's question, and it is a domain question rather than a
/// session one because it is a property of git's layer model: `Local` and
/// `Worktree` are bytes inside the repository, so a repository cloned from a
/// stranger chooses them; `Global`, `System` and `Command` are the user's own
/// machine-level or per-invocation choices, and gating those would refuse to
/// prefill the template the user configured for themselves — the worst possible
/// reading of "protect the user from the repository" (DESIGN.md 2.13.2).
///
/// `scope: None` (an unrecognised label from a future git) counts as repository
/// data: fail closed. An unknown layer is more likely to be a new repository-side
/// layer than a new machine-level one, and a template that silently refuses is a
/// smaller error than a template that silently reads.
#[must_use]
pub fn is_repository_controlled(scope: Option<ConfigScope>) -> bool {
    match scope {
        Some(ConfigScope::Local) | Some(ConfigScope::Worktree) => true,
        Some(ConfigScope::Global) | Some(ConfigScope::System) | Some(ConfigScope::Command) => false,
        None => true,
    }
}

/// Bytes of a commit message a prefill may hand to the editor.
///
/// # Basis for the number
/// `1 << 20` is the same budget the diff lane already uses for "this file is too
/// big to put in a text surface" ([`crate::domain::diff::LARGE_FILE_BYTES`]) and
/// the same ceiling DESIGN.md sets for one message crossing the IPC boundary
/// (DESIGN.md 4.10 and DESIGN.md 4.12.4 「单条消息上限 1MB」). The value is therefore inherited
/// from two documented limits in this codebase rather than invented for this
/// feature — and it is a limit *this product* needs, not one git has: git was
/// measured reading a 2 000 000-byte template in full (`.tmp/ct-p2.log` Q15,
/// editor buffer 2 000 205 bytes), so without a ceiling a repository's config
/// could push an arbitrarily large blob into both the IPC message and the editor.
///
/// Exceeding it is a **refusal, not a truncation**: a silently shortened commit
/// message is content corruption that ends up in an immutable object, which is
/// the opposite of what a prefill is for.
pub const MAX_TEMPLATE_BYTES: u64 = 1 << 20;

/// What a readable `commit.template` setting turned out to be.
///
/// Every arm except [`CommitTemplate::NotConfigured`] carries an
/// [`CommitTemplateOrigin`], because the "configured where?" question does not
/// get less important when the answer is bad: a template that points at a missing
/// file, or one a repository chose for itself, is exactly the case where the layer
/// tells the user whose setting to edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitTemplate {
    /// `commit.template` is set in no readable layer. Not an error and not
    /// worth a toast: it is the default state of every repository, and DESIGN.md
    /// 2.2 lists the template button as an optional affordance.
    NotConfigured,
    /// The setting resolved to a file whose bytes this product can prefill.
    Ready {
        origin: CommitTemplateOrigin,
        text: String,
    },
    /// The setting names a file, but its content is unavailable; the reason is
    /// user-facing because each arm has a different fix.
    Broken {
        origin: CommitTemplateOrigin,
        problem: CommitTemplateProblem,
    },
    /// The repository is restricted (DESIGN.md 2.13.2 / 4.10) and the path came
    /// from repository config, so the bytes stay on disk until the user trusts
    /// it. The path and layer are still reported: that is configuration content,
    /// the same class of value the identity surface shows for an untrusted
    /// repository, and withholding it would hide the evidence the user needs in
    /// order to decide.
    NotTrusted(CommitTemplateOrigin),
}

/// The file a `commit.template` value pointed at, plus the config layer that
/// named it. Named "origin" rather than "source" or "ref" because both of those
/// are already loaded words in this codebase (a git *ref* is a branch or a tag,
/// and `IdentitySource` is the layer alone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitTemplateOrigin {
    /// The file actually opened, after the resolution in
    /// [`resolve_relative_path`]. Already in git's slash spelling (the session
    /// layer's job), so the UI can quote it back and the user can `cat` it.
    pub path: String,
    /// `None` only when git attributed the value to a scope label this build does
    /// not know — the same honest degradation the identity surface uses.
    pub scope: Option<ConfigScope>,
}

/// Decode template bytes and attach the origin the caller knows.
///
/// The origin is an argument rather than something the decoder invents: it only
/// sees bytes, and a placeholder string inside it would be a value no compiler can
/// check and no test would notice when it went wrong.
#[must_use]
pub fn decode_template(bytes: &[u8], origin: CommitTemplateOrigin) -> CommitTemplate {
    match decode_template_text(bytes) {
        Ok(text) => CommitTemplate::Ready { origin, text },
        Err(problem) => CommitTemplate::Broken { origin, problem },
    }
}

/// Why a configured template could not be prefilled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitTemplateProblem {
    /// The path does not exist, is not a regular file, or could not be opened.
    /// git's own answers, measured with an isolated config: missing file →
    /// `fatal: could not read './nope.txt': No such file or directory` (rc 128),
    /// a directory → `... : Invalid argument` (rc 128), and the commit aborts
    /// (`commit.template` is load-bearing for the editor path; `git commit -m`
    /// ignores it entirely, `.tmp/ct-p1.log` Q6/Q7).
    Unreadable,
    /// Bigger than [`MAX_TEMPLATE_BYTES`], with the byte count so the message
    /// can name both numbers instead of "too big".
    TooLarge { bytes: u64 },
    /// Not valid UTF-8. Deliberately not lossy-decoded: a replacement character
    /// would be committed into an immutable object, and the alternative —
    /// refusing — names a real configuration problem the user can fix.
    NotText,
}

/// Decode template bytes into the text to prefill.
///
/// The bytes arrive verbatim: git copies the template into the editor buffer
/// untouched and appends exactly one LF before its comment block, keeping CR,
/// trailing blank lines and a BOM (`od -c` on the real buffer,
/// `.tmp/ct-p6.log` — an earlier probe that appeared to show CR being stripped
/// had piped the buffer through a text filter, which rewrote the line endings).
/// Verbatim is what we want, with one deliberate exception:
///
/// **A leading UTF-8 BOM is removed.** git would have carried it into the
/// message (measured: the BOM bytes reach the buffer), and since this product
/// stores the editor's content as the commit message, the BOM would become an
/// invisible character at the start of a permanent object — and of every tool's
/// rendering of it. Dropping it is a change from git's behaviour, made because
/// the alternative is silent content corruption; the rest of the file, including
/// a BOM appearing anywhere else, stays byte-verbatim.
pub fn decode_template_text(bytes: &[u8]) -> Result<String, CommitTemplateProblem> {
    const BOM: &[u8] = b"\xEF\xBB\xBF";
    let body = bytes.strip_prefix(BOM).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(text) => Ok(text.to_string()),
        Err(_) => Err(CommitTemplateProblem::NotText),
    }
}

/// Read the bytes of a template file, refusing anything this product cannot prefill.
///
/// Lives next to the decoder it feeds rather than in a session, because the three
/// refusals are one judgement about the same object ("can these bytes become a
/// prefill") and the session already has enough to do. It is also the only place the
/// [`MAX_TEMPLATE_BYTES`] budget can be enforced *before* allocation: the size comes
/// from the `stat`, so a repository's config never decides how much memory this
/// process spends.
///
/// Symlinks are followed, matching git's own `open()` on the same path; the
/// repository-trust decision is the caller's and happens before this is reached.
pub fn read_template_bytes(path: &Path) -> Result<Vec<u8>, CommitTemplateProblem> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        // git: `fatal: could not read '<value>': No such file or directory`
        // (`.tmp/ct-p8.log` Q23f), and the commit aborts.
        Err(_) => return Err(CommitTemplateProblem::Unreadable),
    };
    if !metadata.is_file() {
        // A directory answers `fatal: … : Invalid argument` (`.tmp/ct-p11.log` Q33h)
        // and a device or fifo would block the read; "this path has no template
        // content" is one honest answer for all of them.
        return Err(CommitTemplateProblem::Unreadable);
    }
    let size = metadata.len();
    if size > MAX_TEMPLATE_BYTES {
        return Err(CommitTemplateProblem::TooLarge { bytes: size });
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        // The file can vanish or lock between the `stat` and the read. That is a
        // failure to look, and reporting it as an empty template would let a race
        // answer "this template says nothing".
        Err(_) => Err(CommitTemplateProblem::Unreadable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn bytes(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }

    /// Stand-in origin for the decoder tests: the decoder's job is the bytes, so
    /// the tests need an origin that is obviously not the answer.
    fn origin() -> CommitTemplateOrigin {
        CommitTemplateOrigin {
            path: "D:/repo/.gitmessage".to_string(),
            scope: Some(ConfigScope::Local),
        }
    }

    #[test]
    fn every_measured_scope_label_round_trips() {
        // The five labels `.tmp/ct-p4.log` printed. Round-tripping matters twice:
        // a rename breaks the parse silently, and the labels are the wire form
        // the settings page quotes back to someone reading a `git config`
        // transcript.
        for label in ["system", "global", "local", "worktree", "command"] {
            let scope = ConfigScope::from_git_label(label)
                .unwrap_or_else(|| panic!("label {label} must be recognised"));
            assert_eq!(scope.as_str(), label);
        }
    }

    #[test]
    fn an_unknown_scope_label_keeps_the_value_without_provenance() {
        // A scope a future git adds must not become "local" by default, and must
        // not lose the value either.
        let parsed = parse_scoped_get_stream(&bytes("session\0tpl.txt\0")).unwrap();
        let value = parsed.expect("the value is real");
        assert_eq!(value.value, "tpl.txt");
        assert_eq!(value.scope, None);
    }

    #[test]
    fn scope_labels_are_matched_exactly() {
        // `scope_name()` prints lower case; a label that differs only in case is
        // not something git emits, so inventing a variant for it would be a
        // guess.
        assert_eq!(ConfigScope::from_git_label("Local"), None);
        assert_eq!(ConfigScope::from_git_label(" local"), None);
    }

    #[test]
    fn empty_stdout_is_an_unset_key() {
        // Measured rc=1 with both streams empty (`.tmp/ct-p10.log` Q30).
        assert_eq!(parse_scoped_get_stream(&[]).unwrap(), None);
    }

    #[test]
    fn an_empty_value_is_a_value_not_an_unset_key() {
        // `local\0\0` (Q27e). Collapsing this into `None` would hide a real
        // misconfiguration: `git commit` fails with `could not read ''` here.
        let parsed = parse_scoped_get_stream(b"local\0\0").unwrap();
        let value = parsed.expect("an empty value is still set");
        assert_eq!(value.value, "");
        assert_eq!(value.scope, Some(ConfigScope::Local));
    }

    #[test]
    fn spaces_and_newlines_inside_the_value_survive() {
        // Q29 (spaces) and Q27g (embedded LF). Trimming either would make the
        // path we open differ from the one git opens, and `-z` exists precisely
        // so a value containing a newline cannot fake a second entry.
        let parsed = parse_scoped_get_stream(b"local\0   tpl.txt   \0")
            .unwrap()
            .unwrap();
        assert_eq!(parsed.value, "   tpl.txt   ");
        let parsed = parse_scoped_get_stream(b"local\0first\nsecond\0")
            .unwrap()
            .unwrap();
        assert_eq!(parsed.value, "first\nsecond");
    }

    #[test]
    fn tilde_and_absolute_values_arrive_pre_expanded() {
        // The adapter asks with `--path`, so the expansion git itself performs
        // (Q27b/Q27c) is what this layer sees; nothing here re-implements it.
        let parsed = parse_scoped_get_stream(b"global\0D:/home/me/m.txt\0")
            .unwrap()
            .unwrap();
        assert_eq!(parsed.value, "D:/home/me/m.txt");
        assert_eq!(parsed.scope, Some(ConfigScope::Global));
    }

    #[test]
    fn malformed_framings_are_refused() {
        // Each arm is "the answer we would give is a guess", so the parser says
        // so instead of picking a default.
        assert_eq!(
            parse_scoped_get_stream(b"local").unwrap_err(),
            ScopeStreamError::MissingValue
        );
        assert_eq!(
            parse_scoped_get_stream(b"local\0tpl\0global\0other\0").unwrap_err(),
            ScopeStreamError::UnexpectedEntries
        );
        assert_eq!(
            parse_scoped_get_stream(&[0xFF, 0x00, b'x', 0x00]).unwrap_err(),
            ScopeStreamError::UnreadableScopeLabel
        );
        assert_eq!(
            parse_scoped_get_stream(&[b'l', b'o', b'c', b'a', b'l', 0x00, 0xFF, 0x00]).unwrap_err(),
            ScopeStreamError::UnreadableValue
        );
    }

    #[test]
    fn relative_values_join_the_repository_root() {
        let root = PathBuf::from("D:/repo");
        // `.tmp/ct-p1.log` Q3 and `.tmp/ct-p9.log` Q26c: git reads `tpl.txt` and
        // `./x.txt` from the top level, whatever the cwd was.
        assert_eq!(
            resolve_relative_path("tpl.txt", &root),
            PathBuf::from("D:/repo/tpl.txt")
        );
        assert_eq!(
            resolve_relative_path("./x.txt", &root),
            PathBuf::from("D:/repo/./x.txt")
        );
        // `../` escapes the repository and git follows it (`.tmp/ct-p9.log`
        // Q26d read the parent directory's file), so it stays a relative spelling
        // for `join` to normalise — it is not rejected, matching git.
        assert_eq!(
            resolve_relative_path("../x.txt", &root),
            PathBuf::from("D:/repo/../x.txt")
        );
    }

    #[test]
    fn absolute_values_never_join_the_root() {
        // Q27c (drive letter, forward slashes) and `.tmp/ct-p9.log` Q26b (the
        // same value with backslashes both reach the same file).
        let root = PathBuf::from("D:/repo");
        for value in [
            "D:/elsewhere/m.txt",
            "D:\\elsewhere\\m.txt",
            "\\\\server\\share\\m.txt",
            "\\m.txt",
            "/mnt/elsewhere/m.txt",
        ] {
            let resolved = resolve_relative_path(value, &root);
            assert!(
                !resolved.starts_with(&root),
                "{value} must not be read as a path inside the repository, got {resolved:?}"
            );
        }
    }

    #[test]
    fn a_leading_bom_is_dropped_and_anything_else_is_verbatim() {
        // `.tmp/ct-p6.log`: git keeps the BOM. Prefilling it would put an
        // invisible character into a permanent commit object, so the leading one
        // goes; CR, trailing blank lines and a mid-file BOM stay.
        let bom = b"\xEF\xBB\xBFfeat: subject\r\n\r\nbody\r\n";
        let CommitTemplate::Ready { text, .. } = decode_template(bom, origin()) else {
            panic!("a BOM-prefixed UTF-8 template is text");
        };
        assert_eq!(text, "feat: subject\r\n\r\nbody\r\n");

        let CommitTemplate::Ready { text, .. } = decode_template(b"ok\xEF\xBB\xBFtail", origin())
        else {
            panic!("a mid-file BOM is ordinary text");
        };
        // `\u{FEFF}` is the BOM as text: the byte form above decodes to exactly
        // this character, and it is the only spelling a `&str` allows.
        assert_eq!(text, "ok\u{FEFF}tail");
    }

    #[test]
    fn the_origin_travels_with_every_answered_arm() {
        // A ready template without its provenance cannot answer "why does my
        // commit box say this?", and a broken one without it cannot answer "which
        // setting do I fix?" — which is why the type carries it rather than
        // letting the caller remember to attach it.
        let at = CommitTemplateOrigin {
            path: "D:/elsewhere/tpl.txt".to_string(),
            scope: Some(ConfigScope::Global),
        };
        let CommitTemplate::Ready { origin, .. } = decode_template(b"tpl\n", at.clone()) else {
            panic!("plain text is ready");
        };
        assert_eq!(origin, at);

        let CommitTemplate::Broken { origin, problem } = decode_template(&[0xFF], at.clone())
        else {
            panic!("invalid UTF-8 is broken");
        };
        assert_eq!(origin, at);
        assert_eq!(problem, CommitTemplateProblem::NotText);
    }

    #[test]
    fn an_empty_template_file_is_content_not_a_problem() {
        // `.tmp/ct-p1.log` Q8: an empty file is a real, if useless, template.
        let CommitTemplate::Ready { text, .. } = decode_template(b"", origin()) else {
            panic!("empty bytes are valid UTF-8");
        };
        assert_eq!(text, "");
    }

    #[test]
    fn only_the_two_repository_layers_are_gated() {
        // The trust gate's whole shape comes from this split, so it is asserted
        // rather than trusted: gating `global` would refuse to prefill the user's
        // own template, and not gating `local` would read a stranger's file.
        assert!(is_repository_controlled(Some(ConfigScope::Local)));
        assert!(is_repository_controlled(Some(ConfigScope::Worktree)));
        assert!(!is_repository_controlled(Some(ConfigScope::Global)));
        assert!(!is_repository_controlled(Some(ConfigScope::System)));
        assert!(!is_repository_controlled(Some(ConfigScope::Command)));
        // Unattributed fails closed (see the doc).
        assert!(is_repository_controlled(None));
    }

    #[test]
    fn template_budget_matches_the_diff_lane_and_the_ipc_cap() {
        // The documented basis above: one message crossing the boundary is
        // capped at 1 MiB (DESIGN.md 4.10 / 4.12.4) and the diff lane already
        // refuses a bigger file for the same reason. If either changes, this
        // assertion is where the disagreement surfaces.
        assert_eq!(
            MAX_TEMPLATE_BYTES,
            u64::try_from(crate::domain::diff::LARGE_FILE_BYTES).expect("fits in u64")
        );
    }
}
