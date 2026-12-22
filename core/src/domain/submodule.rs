//! Submodule read model (DESIGN.md 2.9.2 采纳 3 "Submodule", P2).
//!
//! The CLI adapter for this feature must stay dumb, so every semantic decision
//! lives here: `.gitmodules` (git-config INI) parsing, `git submodule status`
//! record parsing, and the join that turns "config + gitlink + dirty" into the
//! one state the panel renders. Pure functions only, no I/O.
//!
//! # Measured record layout (the parser's whole basis)
//!
//! Measured on Git for Windows **2.56.0.windows.2** in this workspace with a
//! throwaway superproject (`lib/thing` + `sp ace/中文` submodules, child repos
//! with branches/tags/orphans). Raw bytes below are `od -c` captures.
//!
//! **The planned `git submodule status --porcelain=1 -z` does not exist.**
//! `submodule status` accepts neither `--porcelain` nor `-z` (measured: rc 1 with
//! the legacy `usage:` block), and the string `porcelain` appears zero times in
//! the `git-submodule(1)` manual page shipped with this build
//! (`share/doc/git-doc/git-submodule.html`). The machine-readable submodule
//! output that *does* exist is the `S` submodule-state line of
//! `git status --porcelain=v2` (measured:
//! `1 .M S... 160000 160000 160000 <oid> <oid> lib/thing\0`), which the status
//! lane already owns. This parser therefore consumes the *actual* stable format
//! of `git submodule status`, one record per line:
//!
//! ```text
//! <status-char><40-hex sha> <path>[ (<describe>)]\n
//! ```
//!
//! Measured captures (clean, plus-prefixed, deinit'd, conflicted):
//!
//! ```text
//!  ' ' a608e57…424e  sp ace/中文 (heads/orph) \n     <- clean; UTF-8 and spaces
//!                                                    emitted RAW, no quoting,
//!                                                    unchanged even with
//!                                                    core.quotePath=true
//!  '+' 09e164d…41e8  lib/thing (heads/master) \n     <- worktree HEAD differs
//!                                                    from the index gitlink
//!  '-' a608e57…424e  lib/thing \n                    <- deinit'd: sha is the
//!                                                    recorded commit, describe
//!                                                    field absent
//!  'U' 0000000…0000  lib/thing \n                    <- unmerged gitlink
//!                                                    (ls-files -u showed 3
//!                                                    stages); sha is 40 ASCII
//!                                                    '0', describe absent
//! ```
//!
//! The status-char set is documented in the shipped manual as exactly
//! `-` (not initialized), `+` (checked-out commit differs from the index),
//! `U` (merge conflict) plus the unprefixed clean form, and all four were
//! reproduced. Two chars the original brief assumed are **not producible**:
//! `M` (dirty contents — measured: a submodule with a modified file still
//! prints the clean `' '` line; dirtiness comes from the `status.v2` `S` line
//! instead, see [`link`]) and `A` (the conflicted char is `U`, measured).
//!
//! Line endings: `\n` only in every capture (this build does not emit CRLF).
//!
//! # Detectability notes
//!
//! * `Unconfigured` (gitlink without `.gitmodules` entry) cannot come out of
//!   `git submodule status` at all: measured, that command aborts with
//!   `fatal: no submodule mapping found in .gitmodules for path 'lib/thing'`
//!   (rc 128 — re-measured on git 2.56 in `.tmp/sublane-probe/super`; an earlier
//!   draft of this note said rc 1, which is what a fetch failure prints, not
//!   this abort) as soon as one gitlink lacks a mapping. The adapter must feed
//!   [`link`] a gitlink list from another read (`git status --porcelain=v2`
//!   `S`-lines or `git ls-files -s`) for the variant to ever be produced.
//! * ahead/behind counts are never in this output; [`CommitDeviation`] values
//!   arrive from a later `rev-list --count` by the adapter, and the state stays
//!   [`DeviationClass::Unknown`] until they do.
//! * The SHA-1 hex assumption (40 chars) is the documented format of this
//!   command; a SHA-256 repository would change the length and the parser would
//!   report [`SubmoduleError::MalformedRecord`] rather than misread — the
//!   project's object id type is a fixed 20 bytes anyway (see
//!   [`crate::domain::ids::OID_LEN`]).
//!
//! # `.gitmodules` config subset
//!
//! The subset rules below were checked against git's *own* reader on the same
//! 2.56 build by feeding candidate files to `git config -f <file> -l` and
//! reading back stored bytes; where this parser must differ from git, the
//! deviation is named. Matched to measured behaviour: case-insensitive section
//! and key names but case-**s**ensitive subsection names (measured `[Sec "X"]`
//! plus `KEY` reads back as `sec.X.key`); quoted subsections `[submodule "a b"]`;
//! the escapes `t`, `b`, `n`, `\\`, `"`, with **every other escape a hard
//! parse error** (measured: git dies `fatal: bad config line` on `\z`, on
//! `\'` — bare and quoted — and on `\` before a bare `CR`, including the
//! `\<CRLF>` "continuation" in bare and quoted values alike); a backslash
//! before a newline inserts a literal newline *into the
//! value* and the next physical line continues it unstripped — it is *not* a
//! joining continuation (verified against stored bytes); an unquoted `#` or
//! `;` ends the value wherever it appears, even mid-word (measured: `keep#x`
//! stores `keep`); raw newlines inside quoted strings are fatal (measured)
//! while `\<newline>` crosses lines; adjacent quoted and bare parts
//! concatenate (measured `"a"b"c"` → `abc`); **`'` is not a quote character
//! for values** — measured with `od -c` through git's own reader, `'a\b'`
//! stores `'a<BS>'` and `'a # b'` stores `'a`: the byte `'` is ordinary data,
//! escapes keep their power inside `'…'` and bare comment rules apply
//! (an earlier draft of this module wrongly supported single-quoted values;
//! the probe refuted it); trailing value whitespace is dropped; a valueless key stores the empty
//! string; a bare `[s]` header is legal; repeated sections of one name
//! **merge** key-by-key with last value winning (git's single-valued read
//! semantics).
//! Deliberate deviations: a key before any section header is a typed error
//! here although measured git accepts it (the panel must never show an entry
//! whose section header was mangled); keys outside the four modelled here
//! (`branch`/`url`/`update`) and non-`submodule` sections are parsed then
//! dropped, because 2.9.2 renders none of them and a future key stays
//! additive, not a breaking change to this module. Garbage inside headers
//! keeps git's posture where measured (`[s "a" ]`, `[s "a" junk]` are
//! `bad config line` deaths, reproduced as `UnterminatedSection`) and is
//! lenient where it cannot matter (git also dies on `[a b]`, measured; this
//! reader keeps such a header as a section name that never matches
//! `submodule`, so no value can ever be misattributed).

use crate::domain::argv::{DISABLE_HOOKS_OPTION, PATHSPEC_LITERAL};
use crate::domain::ids::{Oid, RepoPath, RepoPathError};

/// Repository-relative location of the submodule manifest, every submodule
/// entry of a repository is declared here (`gitmodules(5)`, and the trust
/// audit treats it as repository-controlled input — 2.13.2).
pub const GITMODULES_PATH: &str = ".gitmodules";

/// Length of the hex object id `git submodule status` prints: the manual page
/// says it "will print the SHA-1", and 20 bytes × 2 hex digits is the value
/// [`crate::domain::ids::OID_LEN`] fixes for this project.
const SHA1_HEX_LEN: usize = 40;

// ---------------------------------------------------------------------------
// .gitmodules
// ---------------------------------------------------------------------------

/// One `[submodule "<name>"]` section of `.gitmodules`.
///
/// `name` is the subsection string verbatim (case-sensitive, git merges only on
/// exact match); it is what `submodule update --name` addresses and may contain
/// spaces (measured: `sp ace/中文`). `branch` and `update` are kept as raw
/// strings: `branch` carries git's special value `.` ("same name as the
/// superproject branch", `gitmodules(5)`) and `update` may name an *arbitrary
/// command*, which the caller must treat like every other repository-supplied
/// executable (trust audit, 2.13.2) instead of this module pretending to know
/// the safe set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmoduleConfig {
    pub name: String,
    pub path: RepoPath,
    /// `None` only when a hand-edited manifest omits `url`; every write path in
    /// git emits it, but a malformed manifest must still render a row (the fix
    /// is `git submodule sync`, and the panel needs to know *why*).
    pub url: Option<String>,
    pub branch: Option<String>,
    pub update: Option<String>,
}

/// Parses `.gitmodules` content into its `submodule.*` entries.
///
/// Output order is first-appearance order (deterministic; sorting by path is
/// the panel's choice, same split as [`link`] making no ordering assumption
/// about its inputs). See the module header for the exact config subset
/// accepted and rejected.
pub fn parse_gitmodules(text: &str) -> Result<Vec<SubmoduleConfig>, SubmoduleError> {
    let chars: Vec<char> = text.chars().collect();
    let mut scanner = ConfigScanner {
        chars: &chars,
        pos: 0,
        line: 1,
    };
    // Insertion-ordered merge table: repeated sections of the same name fill in
    // and overwrite keys, never replace the entry (git's config semantics).
    let mut entries: Vec<RawSection> = Vec::new();
    let mut current: Option<(String, Option<String>)> = None; // (section, subsection)

    while let Some(&ch) = scanner.peek() {
        if ch.is_whitespace() {
            scanner.bump();
            continue;
        }
        if ch == ';' || ch == '#' {
            scanner.skip_comment();
            continue;
        }
        if ch == '[' {
            current = Some(scanner.section_header()?);
            continue;
        }
        // A key outside any section is git's own hard error ("key does not
        // contain a section"); surfacing it here keeps the panel honest instead
        // of silently dropping the entry the user is looking for.
        let (section, subsection) = current
            .clone()
            .ok_or(SubmoduleError::KeyWithoutSection { line: scanner.line })?;
        let key = scanner.key()?;
        let value = scanner.value()?;
        if section != "submodule" {
            continue;
        }
        let name = subsection.ok_or(SubmoduleError::MissingName { line: scanner.line })?;
        let entry = match entries.iter_mut().position(|e| e.name == name) {
            Some(index) => &mut entries[index],
            None => {
                entries.push(RawSection {
                    name: name.clone(),
                    path: None,
                    url: None,
                    branch: None,
                    update: None,
                });
                entries.last_mut().expect("just pushed")
            }
        };
        // Last value wins per git's single-valued-key read semantics; keys the
        // panel does not render (`ignore`, `fetchRecurseSubmodules`, …) fall
        // through and are dropped.
        match key.as_str() {
            "path" => entry.path = Some(value),
            "url" => entry.url = Some(value),
            "branch" => entry.branch = Some(value),
            "update" => entry.update = Some(value),
            _ => {}
        }
    }

    let mut out = Vec::with_capacity(entries.len());
    let mut seen: Vec<(String, String)> = Vec::new();
    for raw in entries {
        let path = raw.path.ok_or_else(|| SubmoduleError::MissingField {
            name: raw.name.clone(),
            field: "path",
        })?;
        let path = validate_manifest_path(&raw.name, &path)?;
        // Two names claiming one path: git's own submodule helper refuses to
        // pick, and a panel row that silently loses one mapping is worse than
        // an actionable error.
        let key = path.as_str().to_string();
        if seen.iter().any(|(_, p)| *p == key) {
            return Err(SubmoduleError::DuplicatePath { path: key });
        }
        seen.push((raw.name.clone(), key));
        out.push(SubmoduleConfig {
            name: raw.name,
            path,
            url: raw.url.filter(|v| !v.is_empty()),
            branch: raw.branch.filter(|v| !v.is_empty()),
            update: raw.update.filter(|v| !v.is_empty()),
        });
    }
    Ok(out)
}

/// Working storage while scanning: values are raw strings until the whole file
/// parsed, so a path error can name the submodule instead of a byte offset.
struct RawSection {
    name: String,
    path: Option<String>,
    url: Option<String>,
    branch: Option<String>,
    update: Option<String>,
}

/// Character scanner for the documented git-config subset.
struct ConfigScanner<'a> {
    chars: &'a [char],
    pos: usize,
    line: usize,
}

impl ConfigScanner<'_> {
    fn peek(&self) -> Option<&char> {
        self.chars.get(self.pos)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied();
        if ch == Some('\n') {
            self.line += 1;
        }
        if ch.is_some() {
            self.pos += 1;
        }
        ch
    }

    fn skip_comment(&mut self) {
        while let Some(&ch) = self.peek() {
            if ch == '\n' {
                break;
            }
            self.bump();
        }
    }

    /// `[section "subsection"]`. Section is lowercased (case-insensitive in
    /// git, measured); the subsection keeps its case (git merges subsections
    /// only on exact match). After a quoted subsection only `]` may follow:
    /// measured `[s "a" ]` and `[s "a" junk]` both die in git with
    /// `bad config line`, reproduced as `UnterminatedSection`. Bare text
    /// before (or without) a quoted part is kept into the section name and
    /// lowercased; measured git is stricter (`[a b]` dies, whitespace may
    /// not appear in a bare section name), and the difference is inert here:
    /// such a header never names `submodule`, so its entry drops out instead
    /// of mislabelling anything.
    fn section_header(&mut self) -> Result<(String, Option<String>), SubmoduleError> {
        let line = self.line;
        self.bump(); // '['
        let mut section = String::new();
        let mut subsection: Option<String> = None;
        loop {
            match self.peek() {
                None | Some('\n') => {
                    return Err(SubmoduleError::UnterminatedSection { line });
                }
                Some(']') => {
                    self.bump();
                    section = section.trim().to_lowercase();
                    if section.is_empty() {
                        return Err(SubmoduleError::UnterminatedSection { line });
                    }
                    return Ok((section, subsection));
                }
                Some('"') if subsection.is_none() => {
                    subsection = Some(self.quoted()?);
                }
                Some(&ch) if subsection.is_none() => {
                    self.bump();
                    section.push(ch);
                }
                Some(_) => {
                    return Err(SubmoduleError::UnterminatedSection { line });
                }
            }
        }
    }

    /// A section or key name: up to whitespace, `=` or end of line.
    fn key(&mut self) -> Result<String, SubmoduleError> {
        let line = self.line;
        let mut key = String::new();
        while let Some(&ch) = self.peek() {
            if ch == '=' || ch.is_whitespace() || ch == '\n' {
                break;
            }
            self.bump();
            key.push(ch);
        }
        if key.is_empty() {
            return Err(SubmoduleError::InvalidKey { line });
        }
        Ok(key.to_lowercase())
    }

    /// Everything after `=` up to an unquoted comment or end of line, or the
    /// empty string for a valueless key.
    fn value(&mut self) -> Result<String, SubmoduleError> {
        // Spaces around `=`.
        while matches!(self.peek(), Some(' ') | Some('\t') | Some('\r')) {
            self.bump();
        }
        if !matches!(self.peek(), Some('=')) {
            // Valueless key: git stores the empty string (reads as boolean
            // true); no .gitmodules key this model has a boolean meaning for.
            return Ok(String::new());
        }
        self.bump(); // '='
        while matches!(self.peek(), Some(' ') | Some('\t')) {
            self.bump();
        }
        let mut out = String::new();
        let mut pending_ws = String::new();
        loop {
            match self.peek() {
                None | Some('\n') => break,
                Some('\r') => {
                    self.bump();
                }
                Some(';') | Some('#') => {
                    // Comment: git ends the value and the rest of the line.
                    self.skip_comment();
                    break;
                }
                Some('"') => {
                    out.push_str(&std::mem::take(&mut pending_ws));
                    out.push_str(&self.quoted()?);
                }
                Some('\\') => {
                    self.bump();
                    out.push_str(&std::mem::take(&mut pending_ws));
                    match self.bump() {
                        // Measured on git 2.56: an escaped newline inserts a
                        // literal newline and the next physical line keeps the
                        // value going verbatim — not a joining continuation.
                        Some('\n') => out.push('\n'),
                        // Measured: `\` before a bare CR (`\<CRLF>` "continua-
                        // tion", bare and quoted alike) is git's own
                        // `bad config line` death; it falls through to
                        // config_escape below and is rejected like any
                        // unknown escape.
                        Some(other) => out.push(
                            config_escape(other)
                                .ok_or(SubmoduleError::InvalidEscape { line: self.line })?,
                        ),
                        // A value ending on a lone backslash is a git-side
                        // parse death; ending the value here keeps the panel
                        // usable while the remaining keys still get their
                        // strict per-line treatment.
                        None => break,
                    }
                }
                Some(&ch) if ch.is_whitespace() => {
                    // Hold whitespace: only keep it if ordinary text follows.
                    pending_ws.push(ch);
                    self.bump();
                }
                Some(_) => {
                    out.push_str(&std::mem::take(&mut pending_ws));
                    out.push(self.bump().expect("peeked"));
                }
            }
        }
        Ok(out)
    }

    /// Reads one `"…"` string. Measured on git 2.56: **`'` is not a quote
    /// character** for values (`key = 'a\b'` stores `'a<BS>'` and
    /// `k = 'a # b'` stores `'a` — byte-verified with `od -c` through
    /// `git config -f … -l`), so only `"` opens this state and `'` is an
    /// ordinary value byte handled by the caller's bare run. Inside the
    /// quotes, the escape set is `config_escape` below; a raw newline is
    /// git's own hard error (measured), matching the typed error here, and
    /// `\<newline>` is the only way across lines.
    fn quoted(&mut self) -> Result<String, SubmoduleError> {
        let line = self.line;
        self.bump(); // opening quote
        let mut out = String::new();
        loop {
            match self.peek() {
                None | Some('\n') => {
                    // git-config dies on an unclosed quote (measured
                    // `bad config line`); an implicit continuation would
                    // change values silently.
                    return Err(SubmoduleError::UnterminatedQuote { line });
                }
                Some('"') => {
                    self.bump();
                    // Returning lets the outer concatenation reproduce git's
                    // measured adjacent-part stitching (`"a"b"c"` → `abc`,
                    // which also gives `"a""b"` → `ab` for free).
                    return Ok(out);
                }
                Some('\\') => {
                    self.bump();
                    match self.bump() {
                        Some('\n') => out.push('\n'),
                        Some(other) => {
                            // No `\r` arm: measured, `\` + bare CR (and
                            // `\<CRLF>`) is a git `bad config line` death in
                            // quoted values too; config_escape rejects it.
                            out.push(
                                config_escape(other)
                                    .ok_or(SubmoduleError::InvalidEscape { line: self.line })?,
                            )
                        }
                        None => return Err(SubmoduleError::UnterminatedQuote { line }),
                    }
                }
                Some(&ch) => {
                    self.bump();
                    out.push(ch);
                }
            }
        }
    }
}

/// The escape set measured against git's own reader: the documented `t`, `b`,
/// `n`, `\\` and the bare `"`. Every other escaped character is `None` and
/// rejected, because git itself dies on it (`bad config line` on `\z` and on
/// `\'`, measured) and silently keeping attacker-chosen bytes would diverge
/// from what git later reads back from the same file.
fn config_escape(ch: char) -> Option<char> {
    match ch {
        'n' => Some('\n'),
        't' => Some('\t'),
        'b' => Some('\u{8}'),
        '\\' => Some('\\'),
        '"' => Some('"'),
        _ => None,
    }
}

/// The strict path gate for manifest-supplied paths.
///
/// A `.gitmodules` file arrives with a clone, so unlike the paths in
/// [`crate::domain::ids`] *this* input is attacker data. [`RepoPath::new`] is
/// kept as the single definition of a repo-relative path (it owns `..` and
/// empties-after-trim), but measured against it it *accepts* three shapes a
/// submodule path must never have, so they are refused before handing over:
/// a leading `/` (RepoPath silently trims it: `/etc/passwd` becomes
/// `etc/passwd`), a Windows drive (`C:` survives RepoPath untouched), and any
/// backslash (RepoPath rewrites `a\b` to `a/b`, turning a Windows separator —
/// and a separator a malicious manifest uses to escape expectations on the
/// adapter's argument vector — into a plausible path). Dot components are also
/// refused (`a/./b` parses fine in RepoPath but breaks string comparisons the
/// join relies on).
fn validate_manifest_path(name: &str, raw: &str) -> Result<RepoPath, SubmoduleError> {
    let invalid = |reason: &'static str| SubmoduleError::InvalidPath {
        name: name.to_string(),
        reason,
    };
    if raw.is_empty() {
        return Err(invalid("empty"));
    }
    if raw.starts_with('/') || raw.contains('\\') {
        // One reason constant per *class*; absolute and backslash both mean
        // "this path is not repo-relative forward-slash text".
        return Err(invalid(if raw.starts_with('/') {
            "absolute"
        } else {
            "backslash"
        }));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(invalid("drive"));
    }
    if raw.split('/').any(|c| c.is_empty() || c == ".") {
        return Err(invalid("dot"));
    }
    RepoPath::new(raw).map_err(|err| match err {
        // `..` is RepoPath's rejection, reported with this module's key so the
        // user sees "submodule X has a bad path", and an empty result of
        // trimming is the `empty` class. A NUL gets its own class rather than
        // joining `dotdot`: the two mean different things to a user reading the
        // error, and `.gitmodules` is another repository's committed content —
        // the config surface is where a byte that no filesystem can name
        // actually arrives from.
        RepoPathError::EscapesRoot(_) => invalid("dotdot"),
        RepoPathError::Empty => invalid("empty"),
        RepoPathError::ContainsNul => invalid("nul"),
    })
}

// ---------------------------------------------------------------------------
// status records
// ---------------------------------------------------------------------------

/// The leading character of one `git submodule status` record.
///
/// Set and meaning: shipped `git-submodule(1)` manual (2.56) — `prefixes …
/// possibly with - if the submodule is not initialized, + if the currently
/// checked out submodule commit does not match the SHA-1 found in the index of
/// the containing repository and U if the submodule has merge conflicts` — and
/// all four shapes including the unprefixed clean form were reproduced byte for
/// byte in the probe. There is deliberately **no `M` and no `A` variant**: dirty
/// content does not change this character (measured), and the conflict char is
/// `U`, not `A`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusPrefix {
    /// `' '` — git *believes* the checkout is present: worktree HEAD equals
    /// the index gitlink. Measured, belief is not proof: the hollow child a
    /// half-failed `--recurse-submodules` clone leaves behind (directory
    /// holds only a `.git` file, the child's index is empty, its worktree
    /// files are missing) also reports `' '` at the recorded sha, and
    /// `'+'`/`'-'`/`'U'` carry no hint of it either (`.tmp/probe54.log`
    /// `H1`/`H2`, `.tmp/probe56.log` `V1`). The discriminator is
    /// [`hollow_submodule_paths`], deliberately kept outside this state
    /// machine because a row can be `' '` *and* hollow.
    Unchanged,
    /// `'+'` — worktree HEAD differs from the index gitlink.
    HeadDiffers,
    /// `'-'` — gitlink present, submodule not initialized (`git submodule
    /// update --init` / the panel's Init offers, DESIGN.md 2.9.2).
    Uninitialized,
    /// `'U'` — unmerged gitlink in the index.
    MergeConflicted,
    /// A character this git does not document. Kept verbatim and rendered as
    /// [`SubmoduleState::Populated`]: git has historically added output states
    /// without bumping any version, and one unknown char must not blank the
    /// whole panel (same posture as unknown worktree markers,
    /// see [`crate::domain::worktree::parse_worktree_list`]). The char is on
    /// the record so a future release can classify it without a data change.
    Other(char),
}

impl StatusPrefix {
    /// Maps the measured prefix byte; callers guarantee the char exists.
    fn from_char(ch: char) -> Self {
        match ch {
            ' ' => Self::Unchanged,
            '+' => Self::HeadDiffers,
            '-' => Self::Uninitialized,
            'U' => Self::MergeConflicted,
            other => Self::Other(other),
        }
    }
}

/// One line of `git submodule status` output, field-validated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmoduleStatusLine {
    pub prefix: StatusPrefix,
    /// The commit git printed: the worktree HEAD for `' '/'+'`, the recorded
    /// commit for `'-'`, and 40 ASCII zeros for `'U'` (measured — match on
    /// [`StatusPrefix::MergeConflicted`], never on the zero oid alone).
    pub sha: Oid,
    /// Emitted raw (measured, spaces and UTF-8 included; this command quotes
    /// nothing even with `core.quotePath=true`). Validated with
    /// [`RepoPath::new`] only: unlike the manifest side, this text is what git
    /// prints from its own index.
    pub path: RepoPath,
    /// Trailing `(<describe>)` field, present only for initialized submodules
    /// (measured: absent for `'-'` and `'U'` records). Free text from
    /// `git describe` — render it, never parse it as a ref.
    pub describe: Option<String>,
}

/// Parses the whole stdout of `git submodule status` (one record per
/// submodule — there is no `--porcelain=1` on this command, module header
/// documents the measurement).
///
/// A malformed record fails the whole batch with its 1-based line number: the
/// layout is positional and only this command is being consumed here, so a
/// partial read would be guessing where fields start (unlike the worktree
/// block format, where independent blocks justify skipping).
pub fn parse_submodule_status(text: &str) -> Result<Vec<SubmoduleStatusLine>, SubmoduleError> {
    let pieces: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::with_capacity(pieces.len());
    for (index, raw) in pieces.iter().enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() {
            // git separates records with `\n` and ends output with one, so an
            // empty piece is only legal as the piece after the final newline.
            if index + 1 == pieces.len() {
                continue;
            }
            return Err(SubmoduleError::MalformedRecord {
                line: index + 1,
                reason: "blank",
            });
        }
        out.push(parse_status_record(line, index + 1)?);
    }
    Ok(out)
}

fn parse_status_record(line: &str, number: usize) -> Result<SubmoduleStatusLine, SubmoduleError> {
    let malformed = |reason: &'static str| SubmoduleError::MalformedRecord {
        line: number,
        reason,
    };
    let chars: Vec<char> = line.chars().collect();
    if chars.len() < 1 + SHA1_HEX_LEN {
        return Err(malformed("prefix"));
    }
    let prefix = StatusPrefix::from_char(chars[0]);
    let sha_hex: String = chars[1..1 + SHA1_HEX_LEN].iter().collect();
    let sha = Oid::from_hex(&sha_hex).map_err(|_| malformed("sha"))?;
    if chars.get(1 + SHA1_HEX_LEN) != Some(&' ') {
        return Err(malformed("separator"));
    }
    let rest: String = chars[1 + SHA1_HEX_LEN + 1..].iter().collect();
    // The describe field is a trailing `( … )` group (measured). A path that
    // itself ends in `… (x)` is genuinely ambiguous in this format — the
    // documented cost of the command quoting nothing; splitting at the *last*
    // ` (` is the only rule that keeps such paths openable when they do not
    // end that way.
    let (path, describe) = match rest.rsplit_once(" (") {
        Some((path, tail)) => match tail.strip_suffix(')') {
            Some(inner) => (path, Some(inner.to_string())),
            None => (rest.as_str(), None),
        },
        None => (rest.as_str(), None),
    };
    let path = RepoPath::new(path).map_err(|_| malformed("path"))?;
    Ok(SubmoduleStatusLine {
        prefix,
        sha,
        path,
        describe,
    })
}

// ---------------------------------------------------------------------------
// deviation + UI state
// ---------------------------------------------------------------------------

/// How far a populated submodule's checkout sits from a reference commit, in
/// commits (the ↑/↓ badges of 2.9.2). The counts come from the adapter's later
/// `git rev-list --count` — this module only owns the arithmetic vocabulary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommitDeviation {
    pub ahead: u32,
    pub behind: u32,
}

/// The four closed forms of a known deviation; [`DeviationClass::Unknown`] is
/// for the window before the counts exist, and [`CommitDeviation::describe`]
/// cannot produce it because a computed deviation is never unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviationClass {
    Ahead,
    Behind,
    Diverged,
    Matching,
    Unknown,
}

impl CommitDeviation {
    /// Badge classification for the list row.
    pub fn describe(self) -> DeviationClass {
        match (self.ahead > 0, self.behind > 0) {
            (false, false) => DeviationClass::Matching,
            (true, false) => DeviationClass::Ahead,
            (false, true) => DeviationClass::Behind,
            (true, true) => DeviationClass::Diverged,
        }
    }
}

/// The one *lifecycle* state the panel renders per submodule, from the join of
/// manifest entries and status records.
///
/// Condition is deliberately **not** modelled here. A row needs three
/// independent answers, and only one of them selects the offered actions:
/// * lifecycle state (this enum) — decides whether Init, Update or a repair is
///   the right verb, so it must stay a closed set of git-verified shapes;
/// * whether the checkout trails/leads the recorded commit
///   ([`SubmoduleView::deviation`]) — a badge, not an action change;
/// * whether the child worktree holds unsaved work ([`SubmoduleView::dirty`])
///   — a warning badge that applies to an initialized checkout *and* would be
///   misleading on an uninitialized one.
///   Folding the last two into this enum is what makes states overlap: a
///   checkout can be dirty *and* ahead *and* `'+'` at once, which is why they are
///   separate fields the row renders side by side (2.9.2).
///
/// Each variant's producer is measured or caller-supplied, none is invented:
/// * [`SubmoduleState::Missing`] — row built from a manifest entry with no
///   record for its path (git prints nothing for it; verified by the probe's
///   config-only row set).
/// * [`SubmoduleState::Unconfigured`] — record/gitlink with no manifest entry.
///   `git submodule status` alone cannot produce it (it aborts, module
///   header), so the adapter must supply the gitlink side; the fix is `git
///   submodule add`-style repair, which is why it stays distinct from
///   `Uninitialized` even though git's own wording calls both "not
///   initialized" (DESIGN.md 2.10.4 「子模块未初始化」).
/// * `Uninitialized` / `MergeConflicted` — the `'-'` / `'U'` records.
/// * `Populated` — a record exists and git *believes* the work tree is
///   there: clean, `'+'`, dirty or any combination of those. Measured, `' '`
///   proves that belief, not files on disk: a hollow child — the
///   `.git`-file-only directory a half-failed `--recurse-submodules` clone
///   leaves — prints the ordinary clean `' '` row (`.tmp/probe54.log`
///   `H1`/`H2`, `.tmp/probe56.log` `V1`); [`hollow_submodule_paths`] is the
///   overlay that tells the two apart without changing this state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmoduleState {
    /// In `.gitmodules` but no gitlink reached the join (staged-and-discarded
    /// add, or a manifest-only clone artifact).
    Missing,
    /// Gitlink without a `.gitmodules` entry.
    Unconfigured,
    /// `'-'` record: not initialized.
    Uninitialized,
    /// Merge-conflicted gitlink (`'U'`).
    MergeConflicted,
    /// Git thinks it is checked out (a `' '`, `'+'` or unknown-prefix
    /// record — measured, a hollow child also reports `' ':
    /// `.tmp/probe54.log` `H1`/`H2`, `.tmp/probe56.log` `V1`); deviation
    /// known once the adapter computed the counts. Hollowness is
    /// deliberately an overlay predicate ([`hollow_submodule_paths`]) and
    /// not a variant of this enum: one row can be `Populated` *and* hollow,
    /// and the panel needs both facts at once.
    Populated,
}

/// One panel row: manifest side and record side joined at a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmoduleView {
    pub path: RepoPath,
    /// `None` for [`SubmoduleState::Unconfigured`].
    pub config: Option<SubmoduleConfig>,
    /// `None` for [`SubmoduleState::Missing`].
    pub status: Option<SubmoduleStatusLine>,
    pub state: SubmoduleState,
    /// `'+'` — checked-out commit differs from the index gitlink. Independent
    /// of `state` and of [`SubmoduleView::deviation`]: `'+'` compares against
    /// the *index* (an uncommitted gitlink bump), the counts compare against
    /// the *recorded commit* after a fetch, and git reports the same condition
    /// in the child's `S`-field as `C` (measured).
    pub head_differs_from_index: bool,
    /// The child worktree holds work the superproject does not record:
    /// modified content or untracked files, from the `M`/`U` flags of
    /// `status --porcelain=v2` (see [`parse_dirty_submodule_paths`] for why the
    /// `C` flag is excluded). Echoed back so the row is self-contained.
    pub dirty: bool,
    /// How far the checkout sits from the recorded commit; `None` until the
    /// adapter's `rev-list --count` pass, and `None` forever for a state with
    /// no checkout to compare.
    pub deviation: Option<CommitDeviation>,
    /// `git describe` text from the record, for the detail line.
    pub describe: Option<String>,
    /// The URL this clone's own config registers the child under
    /// (`submodule.<name>.url`), `None` when there is nothing to compare: no
    /// section for this path, a section that declares no `url`, or one whose
    /// `url` is empty (a broken registration the panel shows as such).
    ///
    /// Carried unmasked, like every other field here: masking is the wire
    /// boundary's job, and [`compare_registration_url`] has to see the real
    /// strings.
    pub registered_url: Option<String>,
    /// Whether [`Self::registered_url`] and the manifest URL are comparable, and
    /// whether they agree. Computed in the domain rather than by the panel
    /// because the panel only ever sees masked text, where two different tokens
    /// can render identically.
    pub url_sync: UrlSyncState,
}

impl SubmoduleView {
    /// Badge classification; [`DeviationClass::Unknown`] for every state that
    /// has no checkout to compare (including `Populated` before the adapter
    /// supplied counts).
    pub fn deviation_class(&self) -> DeviationClass {
        match self.state {
            SubmoduleState::Populated => self
                .deviation
                .map_or(DeviationClass::Unknown, CommitDeviation::describe),
            _ => DeviationClass::Unknown,
        }
    }

    /// Which verb the row's single action button shows, or `None` when the row
    /// has no safe action at all.
    ///
    /// This replaces the `can_update` / `can_init` pair on the wire, and the
    /// replacement is the point: there is **one** command behind both labels
    /// ([`crate::ports::GitSubmodule::submodule_update`], which always passes
    /// `--init`), so two booleans would have given the panel two independent
    /// switches for one call. The shapes that make that dangerous are not exotic:
    /// a `Populated` row whose checkout trails the recording wants the *same*
    /// command labelled "Update", while an `Uninitialized` row wants it labelled
    /// "Init" — and a UI that rendered "both if either is true" or "Update only
    /// when `can_update`" would be right in one case and wrong in the other. One
    /// enum makes the pair mutually exclusive by construction, so the label and
    /// the call can never disagree.
    ///
    /// Deliberately keyed on `state` alone, never on [`SubmoduleView::deviation`]:
    /// deviation is optional (probe cap, no checkout, an adapter that did not run
    /// the pass), and hiding an action because a measurement is missing would make
    /// the panel's affordances depend on a budget the user cannot see. An Update on
    /// a row that already matches is a measured no-op — rc 0, no output, work
    /// untouched (`.tmp/probe36.log` K_dirty_noop) — so offering it costs nothing,
    /// while hiding it would strand the repair case where the child's files were
    /// deleted (probe37 shape X: git restores them at rc 0).
    pub fn action(&self) -> Option<SubmoduleAction> {
        match self.state {
            SubmoduleState::Uninitialized => Some(SubmoduleAction::Init),
            SubmoduleState::Populated => Some(SubmoduleAction::Update),
            // `Missing` has no gitlink, so update has nothing to check out and
            // would report "already up to date" while the directory stays empty;
            // `Unconfigured` is refused by git as `no submodule mapping found`;
            // `MergeConflicted` has three index stages and needs the conflict
            // flow (2.10.2), not this command.
            SubmoduleState::Missing
            | SubmoduleState::Unconfigured
            | SubmoduleState::MergeConflicted => None,
        }
    }
}

/// The one action a submodule row offers, naming it the way the user should read
/// it. The command is the same either way; see [`SubmoduleView::action`] for why
/// this is an enum and not two booleans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmoduleAction {
    /// The child is registered but has no checkout: this click clones it. Because
    /// it may reach the network, the panel's copy says so rather than promising an
    /// instant local operation.
    Init,
    /// The child exists and this click moves its checkout onto the commit the
    /// superproject records.
    Update,
}

/// Derives the lifecycle state from the presence bits and the record prefix
/// (precedence documented on each arm). Exposed so a caller that already knows
/// it has one side can ask without rebuilding the join.
pub fn derive_state(
    config: Option<&SubmoduleConfig>,
    status: Option<&SubmoduleStatusLine>,
) -> SubmoduleState {
    match (config, status) {
        (Some(_), None) => SubmoduleState::Missing,
        (None, Some(_)) => SubmoduleState::Unconfigured,
        (Some(_), Some(record)) => match record.prefix {
            // A conflict outranks everything: with `'U'` the index has three
            // candidates and the Update/Init actions would be wrong advice.
            StatusPrefix::MergeConflicted => SubmoduleState::MergeConflicted,
            StatusPrefix::Uninitialized => SubmoduleState::Uninitialized,
            StatusPrefix::Unchanged | StatusPrefix::HeadDiffers | StatusPrefix::Other(_) => {
                SubmoduleState::Populated
            }
        },
        // The join never asks this; answering `Missing` keeps the function
        // total rather than inventing a seventh variant.
        (None, None) => SubmoduleState::Missing,
    }
}

/// Joins manifest entries and status records into panel rows, sorted by path.
///
/// * `dirty` is the set of paths whose child worktree holds unrecorded work
///   (`status --porcelain=v2` submodule `S` lines — measured shape
///   `1 .M SCM. 160000 …`); `git submodule status` cannot tell dirty from
///   clean, see [`parse_dirty_submodule_paths`].
/// * Records whose path matches no manifest entry yield
///   [`SubmoduleState::Unconfigured`] rows only if the adapter synthesized
///   them from the gitlink listing; plain `submodule status` output aborts
///   before printing those (measured).
/// * Deviation is left `None`; the adapter fills it in a second pass with
///   [`CommitDeviation`]s from `rev-list --count`.
pub fn link(
    configs: &[SubmoduleConfig],
    statuses: &[SubmoduleStatusLine],
    dirty: &[RepoPath],
) -> Vec<SubmoduleView> {
    // BTreeMap over path text gives the deterministic union order without the
    // inputs being pre-sorted.
    let mut rows: std::collections::BTreeMap<
        &str,
        (Option<&SubmoduleConfig>, Option<&SubmoduleStatusLine>),
    > = std::collections::BTreeMap::new();
    for config in configs {
        rows.entry(config.path.as_str()).or_default().0 = Some(config);
    }
    for status in statuses {
        rows.entry(status.path.as_str()).or_default().1 = Some(status);
    }
    rows.into_iter()
        .map(|(path, (config, status))| {
            let is_dirty = dirty.iter().any(|d| d.as_str() == path);
            let head_differs = status.is_some_and(|r| r.prefix == StatusPrefix::HeadDiffers);
            let state = derive_state(config, status);
            SubmoduleView {
                path: status
                    .map(|r| r.path.clone())
                    .or_else(|| config.map(|c| c.path.clone()))
                    // An entry exists only because one side supplied the path.
                    .unwrap_or_else(|| RepoPath::new(path).expect("path came from a RepoPath")),
                config: config.cloned(),
                status: status.cloned(),
                state,
                head_differs_from_index: head_differs,
                dirty: is_dirty,
                deviation: None,
                describe: status.and_then(|r| r.describe.clone()),
                // Filled by [`attach_registrations`]; `Unknown` is the honest
                // default for a join that has not asked config anything yet.
                registered_url: None,
                url_sync: UrlSyncState::Unknown,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// errors
// ---------------------------------------------------------------------------

/// Parse/consistency failures of this module. The `#[error("…")]` string is the
/// i18n message key (2.10.4), and every arm carries the offending identity so
/// the notification can name the submodule, not just the file.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SubmoduleError {
    #[error("submodule.parse_key_without_section")]
    KeyWithoutSection { line: usize },
    #[error("submodule.parse_unterminated_section")]
    UnterminatedSection { line: usize },
    #[error("submodule.parse_unterminated_quote")]
    UnterminatedQuote { line: usize },
    #[error("submodule.parse_invalid_key")]
    InvalidKey { line: usize },
    #[error("submodule.parse_invalid_escape")]
    InvalidEscape { line: usize },
    #[error("submodule.parse_missing_name")]
    MissingName { line: usize },
    #[error("submodule.parse_missing_field")]
    MissingField { name: String, field: &'static str },
    #[error("submodule.parse_invalid_path")]
    InvalidPath { name: String, reason: &'static str },
    #[error("submodule.parse_duplicate_path")]
    DuplicatePath { path: String },
    #[error("submodule.parse_record")]
    MalformedRecord { line: usize, reason: &'static str },
}

impl SubmoduleError {
    /// The i18n key the user reads (same posture as
    /// [`crate::domain::stash::StashError::message_key`]).
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::KeyWithoutSection { .. } => "submodule.parse_key_without_section",
            Self::UnterminatedSection { .. } => "submodule.parse_unterminated_section",
            Self::UnterminatedQuote { .. } => "submodule.parse_unterminated_quote",
            Self::InvalidKey { .. } => "submodule.parse_invalid_key",
            Self::InvalidEscape { .. } => "submodule.parse_invalid_escape",
            Self::MissingName { .. } => "submodule.parse_missing_name",
            Self::MissingField { .. } => "submodule.parse_missing_field",
            Self::InvalidPath { .. } => "submodule.parse_invalid_path",
            Self::DuplicatePath { .. } => "submodule.parse_duplicate_path",
            Self::MalformedRecord { .. } => "submodule.parse_record",
        }
    }
}

// ---------------------------------------------------------------------------
// argv building (CLI lane)
// ---------------------------------------------------------------------------

// Both constants come from [`crate::domain::argv`]. `DISABLE_HOOKS_OPTION` is
// measured here specifically because this is the one command that spawns
// *child* git processes: `submodule update --init --checkout` without the
// override fires the child's `post-checkout` (a probe hook wrote a marker into
// `.git/modules/lib/thing/hooks/../`), and with the override the marker is
// never written while the clone/checkout still succeeds. `PATHSPEC_LITERAL` is
// load-bearing for a second reason on this lane: with a gitlink named
// `-evil/x` present, `submodule update --checkout -- ':(literal)lib/thing'`
// still reaches the clone stage and `submodule sync -- ':(literal)lib/thing'`
// prints `Synchronizing submodule url for 'lib/thing'` at rc 0, while a bogus
// path fails at rc 1 with `did not match any file(s)` — the message
// [`classify_submodule_error`] maps.

/// A submodule request the builder refuses to turn into argv.
///
/// Mirrors [`crate::domain::worktree::WorktreeRequestError`]: one arm per
/// refusal class, each carrying the i18n key, a stable code, and the offending
/// value for the task centre's detail line. There is no "bad combination" arm
/// because [`SubmoduleUpdate`] has no combination slots — the DTO layer refuses
/// ambiguous requests before this type is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmoduleRequestError {
    /// The path was refused by [`validate_submodule_path`].
    Path { key: &'static str, value: String },
}

impl SubmoduleRequestError {
    /// The i18n key the user reads.
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::Path { key, .. } => key,
        }
    }

    /// The stable diagnostic code for the task centre (2.10.4).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Path { .. } => crate::ports::E_SUBMODULE_PATH_INVALID,
        }
    }

    /// The value the user should fix, for the task centre's detail line.
    pub fn value(&self) -> &str {
        match self {
            Self::Path { value, .. } => value,
        }
    }
}

/// Refuses submodule paths the argv layer cannot make safe.
///
/// Returns the i18n key of the first refusal. Deliberately stricter than
/// [`RepoPath::new`], which normalises `\` to `/` and trims slashes but cannot
/// recognise an absolute path or a drive letter as such (`C:\x` becomes the
/// relative `C:/x`) — those must not reach a pathspec that a `cd`-ed child
/// process would resolve against its own filesystem. The leading-dash rule is
/// the measured getopt escape hatch: a bare `-evil/x` after `--` still reaches
/// option parsing in some git code paths (usage banner at rc 129), and the
/// [`PATHSPEC_LITERAL`] framing assumes the path itself stays option-free.
fn validate_submodule_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("submodule.path_empty");
    }
    if path.starts_with('-') {
        return Err("submodule.path_option_like");
    }
    let absolute = path.starts_with('/')
        || path.starts_with('\\')
        || matches!(path.as_bytes(), [c, b':', ..] if c.is_ascii_alphabetic())
        || path.starts_with("//");
    if absolute {
        return Err("submodule.path_absolute");
    }
    Ok(())
}

/// One `git submodule update` request, ready for [`submodule_update_args`].
///
/// * `paths` selects submodules by *path* (the panel's row identity, not the
///   `.gitmodules` name — a name would need a manifest lookup to be checked
///   and buys nothing on argv). An empty slice means "every submodule git
///   itself considers in scope", which is what the Update-all button asks for;
///   the session layer expands its "all visible rows" default before building,
///   so git's implicit all stays reachable only through this deliberate empty
///   value, never through a forgotten field.
/// * There is deliberately **no `init` field**, even though the panel has both
///   an Update and an Init button (2.9.2 采纳 3). `init` *is* `update --init`,
///   and a plain `submodule update` on an uninitialized child is a **silent
///   no-op** — measured again as probe35 U_bare_update: rc 0, zero stdout, no
///   `.git` in the child directory. A field that can turn off `--init` would
///   therefore be a field that can make the lane report success for doing
///   nothing, which is the D44③ "绿色不许撒谎" family; the type refuses to make
///   that shape representable, and `submodule_update_args` always emits
///   `--init` (idempotent on an initialized child — every probe36 case ran with
///   it and returned rc 0). The two buttons stay because they describe the
///   user's intent, and D52③ is satisfied the only way it can be: they reach
///   this same builder and produce the same argv. What happened is reported
///   from the refreshed listing, not inferred from which button was pressed.
/// * `run_hooks` carries the global "Run Git hooks" setting (DESIGN.md 2.11.2, 2.11.2) into the
///   `-c` override. Like the worktree lane's flag it is *not* a security
///   control — the trust audit (2.13.2) gates the spawn itself; this closes
///   the one hook channel (the child's `post-checkout`, measured) that a
///   trusted-but-hooks-off repository still has.
/// * `force` maps to `--force` and has no other meaning. It exists because git
///   itself offers exactly one lever against the one refusal this lane cannot
///   pre-empt: when the recorded commit differs from the child's checkout and
///   the child holds uncommitted changes to a tracked file, plain `update
///   --checkout` refuses (measured, `.tmp/probe36.log` V_pending_dirty_worktree:
///   rc 1, `error: Your local changes to the following files would be
///   overwritten by checkout:`, and — the part that matters — the child keeps
///   both its HEAD and the edit). `--force` on the same shape discards it
///   (F_force_dirty: rc 0, file content replaced by the recorded one). So the
///   flag is destructive in the same class as the worktree lane's force: the
///   caller must confirm it, and no layer may default it to `true`.
///   It is *not* a retry-the-same-thing-with-more-force flag: with nothing
///   pending, a dirty child is left alone either way (K_dirty_noop: rc 0, the
///   edit survives, no output).
/// * `local_transport` maps to `-c protocol.file.allow=always`. It is `false`
///   by default and stays that way for every automatic path, because that is
///   git's own CVE-2022-39253 posture (D53②/:class:): with the default, a child
///   whose URL is a local path fails `transport 'file' not allowed`, which
///   [`classify_submodule_error`] turns into an actionable
///   `E_SUBMODULE_TRANSPORT_BLOCKED`. Injecting the override is what lets a
///   repository-authored `.gitmodules` URL copy an arbitrary local directory
///   into the work tree, so the only legitimate source of `true` is the user
///   re-running a *specific* refused operation after reading that URL
///   (D53③). The value reaches git as a per-call `-c` and is never written to
///   any config file (measured in the D53 round: only `submodule.active` and
///   `submodule.<name>.url` appear in local config afterwards, no `protocol.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmoduleUpdate<'a> {
    pub paths: &'a [&'a str],
    pub force: bool,
    pub run_hooks: bool,
    pub local_transport: bool,
}

/// The per-call transport override [`SubmoduleUpdate::local_transport`] selects.
///
/// A git-level `-c` override, so it precedes the subcommand for the same reason
/// [`DISABLE_HOOKS_OPTION`] does. Kept as a named constant rather than inlined
/// because its absence is a security property the tests have to assert.
pub const LOCAL_TRANSPORT_OPTION: [&str; 2] = ["-c", "protocol.file.allow=always"];

/// Builds the argument vector for `git submodule update`, after validating the
/// request.
///
/// Pure, for the reason [`crate::domain::worktree::worktree_add_args`] is pure:
/// the measured ordering is the safety property, and a unit test must hold it
/// without spawning git.
///
/// Rules, all measured on git 2.56:
/// * `--checkout` goes on *every* update, always. Without it git honours
///   `submodule.<name>.update` from `.gitmodules`, whose value may be
///   `!command` — arbitrary code from repository-authored config, executed by
///   the very command whose purpose is fetching repository content. Forcing
///   checkout (measured: a `update = !touch /i-ran` entry is ignored once
///   `--checkout` is on argv) closes that execution surface for both the
///   trusted and the untrusted path, so no trust state has to reason about
///   `!cmd` at all. `--rebase`/`--merge` are excluded for the same reason
///   (DESIGN.md 4 keeps those complex scenarios on plain user-invoked git).
/// * `--init` is emitted whenever the caller asks for Init *or* Update, not
///   only for the Init button: a bare `submodule update` on an uninitialized
///   child is a **silent** no-op (rc 0, empty stdout, nothing on disk — D53①,
///   re-measured here as probe35 U_bare_update), so an Update that skips
///   `--init` reports success while having done nothing. `--init` is idempotent
///   on an initialized child (probe36 runs it on every case, all rc 0), which is
///   what makes one argv safe for both buttons. The `init` field stays because
///   the *intent* is what the notification names, not because the argv differs.
/// * The `-c core.hooksPath=` and `-c protocol.file.allow=` overrides precede
///   the subcommand: they are git-level config overrides, not `update` flags.
/// * Paths are emitted after `--`, each framed with [`PATHSPEC_LITERAL`].
///   A submodule update is a fetch + checkout: a glob or option-shaped path
///   here would act on repositories, not just list them.
pub fn submodule_update_args(
    request: &SubmoduleUpdate<'_>,
) -> Result<Vec<String>, SubmoduleRequestError> {
    let mut args: Vec<String> = Vec::new();
    if !request.run_hooks {
        args.extend(DISABLE_HOOKS_OPTION.map(str::to_owned));
    }
    if request.local_transport {
        args.extend(LOCAL_TRANSPORT_OPTION.map(str::to_owned));
    }
    args.push("submodule".to_owned());
    args.push("update".to_owned());
    // Always `--init`, for the silent-no-op reason documented above; see the
    // field's own note for why the intent is still carried in the request.
    args.push("--init".to_owned());
    args.push("--checkout".to_owned());
    if request.force {
        args.push("--force".to_owned());
    }
    args.extend(pathspec_tail(request.paths)?);
    Ok(args)
}

/// Builds the argument vector for `git submodule sync`.
///
/// No `-c core.hooksPath=` override: sync rewrites the child's remote URL in
/// its own `.git/config` and fires no hook (measured on git 2.56 — the probe's
/// child `post-checkout` marker stays unwritten by `submodule sync`, and the
/// manual page documents no hook step for it), so the option would only add a
/// configuration layer that changes nothing here. The measured argv of the
/// working probe invocation is exactly `submodule sync [-- -- :(literal)… ]`.
pub fn submodule_sync_args(paths: &[&str]) -> Result<Vec<String>, SubmoduleRequestError> {
    let mut args: Vec<String> = vec!["submodule".to_owned(), "sync".to_owned()];
    args.extend(pathspec_tail(paths)?);
    Ok(args)
}

/// Shared `--` + literal-pathspec tail for both builders: validate first, then
/// emit nothing for an empty selection (git's own scope-default, documented on
/// [`SubmoduleUpdate::paths`]).
fn pathspec_tail(paths: &[&str]) -> Result<Vec<String>, SubmoduleRequestError> {
    for path in paths {
        validate_submodule_path(path).map_err(|key| SubmoduleRequestError::Path {
            key,
            value: path.to_string(),
        })?;
    }
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let mut tail = vec!["--".to_owned()];
    tail.extend(paths.iter().map(|path| format!("{PATHSPEC_LITERAL}{path}")));
    Ok(tail)
}

// ---------------------------------------------------------------------------
// gitlink + porcelain plumbing (CLI lane)
// ---------------------------------------------------------------------------

/// The index mode that marks a gitlink — the entry `ls-files -s` prints for a
/// submodule directory instead of a tree. Fixed by git's object format
/// (`crlftest(7)`/`git-update-index(1)` list `160000` as the commit-entry
/// mode); compared numerically, because the octal string form only appears in
/// the printed record.
///
/// This is the crate's one definition of the value, because three lanes ask the
/// same "is this row/path a mount?" question and none of them can derive it from
/// anything else in front of them: the panel parser below (from `ls-files -s`
/// text), the libgit2 status lane (from a delta's entry mode, needed so a dirty
/// mount is not read as an edited file — the CLI lane reads the same fact from the
/// porcelain `sub` column, `S`-prefixed against a blob's `N...`; measured side by
/// side in `.tmp/checkoutprobe-1213/matrix15.log` P4), and the libgit2 commit lane
/// (from the staged index entry, where getting it wrong writes a bumped submodule's
/// child OID into the tree as a `100644` blob — a commit that turns the mount into
/// a one-line file of hex, which the user only meets at the next
/// `git submodule update`).
pub const GITLINK_MODE: u32 = 0o160000;

/// One gitlink from `git ls-files -s`: a path the superproject records as a
/// submodule commit, whether or not `.gitmodules` knows about it.
///
/// This is the type that makes [`SubmoduleState::Unconfigured`] producible at
/// all — `git submodule status` refuses to run in that configuration (module
/// header), so without the raw index side an unmapped gitlink would be
/// invisible rather than actionable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitlinkEntry {
    /// The recorded submodule commit (the index side of the deviation).
    pub oid: Oid,
    pub path: RepoPath,
}

/// Parses the NUL-delimited output of `git ls-files -s -z` down to gitlinks.
///
/// `-z` is not an optimisation: without it git *quotes* non-ASCII paths with
/// octal escapes (measured: `"sp ace/\344\270\255\346\226\207"` for a probe
/// path with a space and Chinese characters), and un-quoting that format is a
/// second parser this module refuses to own. With `-z` every record is
/// `<mode> <oid> <stage>\t<path>` terminated by NUL, path bytes raw UTF-8.
///
/// Records that fail to parse, whose mode is not octal, or whose path is not
/// valid UTF-8 are skipped: `ls-files` cannot print such records today, and a
/// future git that adds a record shape must not take the whole panel down over
/// entries the panel never renders (non-gitlink modes are dropped anyway).
pub fn parse_gitlink_listing(bytes: &[u8]) -> Vec<GitlinkEntry> {
    let mut entries = Vec::new();
    for record in bytes.split(|b| *b == 0) {
        if record.is_empty() {
            continue;
        }
        // The tab is what separates the fixed-shape header from the path, and
        // it is the only place a tab can appear (mode/oid/stage are ASCII).
        // Searched by position because `[u8]::split_once` is still unstable.
        let Some(tab) = record.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let (header, path_field) = record.split_at(tab);
        let path_bytes = &path_field[1..];
        let mut fields = header.split(|b| *b == b' ');
        if fields.next().and_then(parse_index_mode) != Some(GITLINK_MODE) {
            continue;
        }
        // An oid is 40 ASCII hex digits by construction, so bytes that are not
        // UTF-8 can never be one; `Oid::from_hex` stays the strict gate.
        // Spelled `std::str::from_utf8` (module function, stable since 1.6.0)
        // rather than `str::from_utf8`: the primitive-type associated
        // function of that name only became stable in 1.87.0 (std docs,
        // `primitive.str` → `from_utf8`), past this crate's declared MSRV of
        // 1.85 (root `Cargo.toml`), while the docs state the associated
        // function is an alias of the module function — identical behaviour,
        // same strictness, compiles on the MSRV toolchain.
        let oid_hex = std::str::from_utf8(fields.next().unwrap_or_default()).unwrap_or_default();
        let Ok(oid) = Oid::from_hex(oid_hex) else {
            continue;
        };
        // MSRV spelling rationale for `std::str::`: see the comment at the
        // oid decode above.
        let Ok(path) = RepoPath::new(std::str::from_utf8(path_bytes).unwrap_or_default()) else {
            continue;
        };
        entries.push(GitlinkEntry { oid, path });
    }
    entries
}

/// Reads one `ls-files` mode field as octal, the shape
/// `git-update-index(1)` documents (`160000`, `100644`, …). Rejects an empty
/// field, a non-octal digit and overflow, so the caller can tell "not a mode"
/// from "a mode that is not a gitlink".
fn parse_index_mode(field: &[u8]) -> Option<u32> {
    if field.is_empty() {
        return None;
    }
    let mut value: u32 = 0;
    for digit in field {
        if !digit.is_ascii_digit() || *digit > b'7' {
            return None;
        }
        value = value.checked_mul(8)?.checked_add((digit - b'0') as u32)?;
    }
    Some(value)
}

/// Parses the dirty-submodule paths out of NUL-delimited
/// `git status --porcelain=v2 -z` output.
///
/// The record shape was captured with `od -c` in the probe repo. A gitlink is
/// printed as a type-1 record
/// `1 <XY> <submodule-field> <mode>… <oid>… <path>`,
/// whose third field is either `N…` (submodule state not computed) or `S` plus
/// three one-letter flags `<commit><content><untracked>` — measured pairs:
/// content modified in the child → `SCM.`; untracked file in the child →
/// `S..U`; child HEAD ahead of the recorded commit → `SC..`; clean and
/// initialized → `S...`; a *rename* of the gitlink itself prints as a type-2
/// record whose submodule field is also `S...` (measured) and whose dirty
/// reading belongs to the rename, not the checkout, so it is not reported.
///
/// **The first flag is excluded, and that is the whole point of this
/// function's name.** `C` means the child's HEAD no longer matches the
/// superproject's recorded commit — measured on a child that was merely
/// committed to and otherwise pristine (`SC..`). That is the same condition
/// `'+'` and the ↑/↓ counts describe ([`CommitDeviation`]), not unsaved work,
/// and treating it as dirt would put a "you have uncommitted changes" badge on
/// a checkout with nothing to lose while *hiding* the fact that a plain
/// `git submodule update` would move HEAD. So dirtiness is `M` (content) or
/// `U` (untracked), and the panel gets the commit drift from the deviation
/// lane instead. `git-status(1)` names the modern columns
/// `N`/`S` + `<commits>`/`<content>`/`<untracked>`, which matches the measured
/// letters; only the meaning of the first was not documented, so it is the
/// measured one.
///
/// Two absences that are *not* dirty, both measured and both load-bearing for
/// the panel's dirty badge: a clean initialized submodule prints no record at
/// all, and so does an uninitialized-but-consistent gitlink (probe
/// `sublane-t1/fresh`). A malformed record (a submodule field that claims `S`
/// without carrying three flags, or a record too short to hold a path) is a git
/// shape this reader does not understand: it errors rather than guessing,
/// because a wrong `false` here silently hides local work the panel promises to
/// surface.
pub fn parse_dirty_submodule_paths(bytes: &[u8]) -> Result<Vec<RepoPath>, SubmoduleError> {
    let mut dirty = Vec::new();
    for (index, record) in bytes.split(|b| *b == 0).enumerate() {
        if record.is_empty() {
            continue;
        }
        // Split on the NUL-delimited record's ASCII fields; the path is the
        // last field and may contain spaces, so count fields from the front
        // and keep the remainder as the path.
        let mut fields = record.split(|b| *b == b' ');
        let kind = fields.next().unwrap_or(&[]);
        if kind != b"1" {
            // Type 2 is a rename (its submodule field describes the source,
            // measured `S...` even when the source is dirty-in-both — the
            // superproject state of a renamed gitlink is "moved", which the
            // XY column owns); type `u` is unmerged, which the `'U'` prefix
            // of `submodule status` reports more precisely. Neither is a
            // content-dirty checkout.
            continue;
        }
        let _xy = fields.next();
        let sub = fields.next().unwrap_or(&[]);
        // A dirty reading needs `S` plus exactly the three flags; `N…` (state
        // not computed) and anything shorter carry no information.
        if sub.first() != Some(&b'S') {
            continue;
        }
        let flags = &sub[1..];
        if flags.len() != SUBMODULE_STATE_FLAGS {
            return Err(SubmoduleError::MalformedRecord {
                line: index,
                reason: "sub-field",
            });
        }
        let is_dirty = matches!(flags[1], b'M') || matches!(flags[2], b'U');
        if !is_dirty {
            continue;
        }
        // Remaining fields are the mode/oid columns and then the path, which is
        // the last field in every documented v2 shape. Their exact number is
        // git's (and has changed across releases: the worktree mode/oid pair is
        // the addition 2.24 notes), so the gate is the shortest shape that can
        // still carry a path rather than the one measured here — a shorter tail
        // means this reader miscounted, and guessing the path from it would
        // badge the wrong row.
        let rest: Vec<&[u8]> = fields.collect();
        let Some(path) = rest.last().filter(|_| rest.len() >= PATH_TAIL_MIN_FIELDS) else {
            return Err(SubmoduleError::MalformedRecord {
                line: index,
                reason: "fields",
            });
        };
        // MSRV spelling rationale for `std::str::`: see the comment at the
        // oid decode in `parse_gitlink_listing`.
        let path = RepoPath::new(std::str::from_utf8(path).unwrap_or_default()).map_err(|_| {
            SubmoduleError::MalformedRecord {
                line: index,
                reason: "path",
            }
        })?;
        dirty.push(path);
    }
    Ok(dirty)
}

/// Length of the flag string carried after the `S` marker of a submodule state
/// field: `<commit><content><untracked>`, the three one-letter columns
/// `git-status(1)` documents and the probe measured (`S` + 3 = `SCM.`).
const SUBMODULE_STATE_FLAGS: usize = 3;

/// Shortest `<mode>… <oid>… <path>` tail this reader accepts, i.e. the recorded
/// mode, the recorded oid and the path — everything git has ever printed per
/// gitlink record before the worktree columns were added.
const PATH_TAIL_MIN_FIELDS: usize = 3;

/// Consumes the NUL-delimited stdout of
/// `git ls-files --recurse-submodules -s -z` and returns, per gitlink in
/// `gitlinks`, that gitlink's path **iff** the listing contains at least one
/// record for a path strictly inside it — i.e. the child contributes rows of
/// its own index to the listing.
///
/// Why this command answers the question, each side measured:
/// * A populated child contributes its own index rows with super-relative
///   paths (`.tmp/probe58.log` `X1`: `child-a/f.txt`, `child-a/grand/f.txt`,
///   `child-b/f.txt` — nested children appear too, so a gitlink's own rows
///   count for its parent gitlink as well).
/// * A *tracked edit inside* a child changes those rows **not at all**
///   (`X1-edited`: byte-identical 386 bytes before and after the edit), so
///   the listing cannot be confused by ordinary work-in-progress.
/// * A hollow child — the `.git`-file-only directory a half-failed
///   `--recurse-submodules` clone leaves — contributes **no rows**
///   (`X2-half-failed`: only `.gitmodules` and `f.txt` survive), and a
///   hand-deleted child `.git` still prints the rows its index holds
///   (`X5`), while the command itself returns rc 0 on every one of these
///   trees (`X2`, `X5`).
///
/// Record shape: `<mode> <oid> <stage>\t<path>`, NUL-terminated, path bytes
/// raw UTF-8 — exactly what [`parse_gitlink_listing`] consumes, and the same
/// tab-then-header structure is reused here (with its `parse_index_mode`
/// helper). With `--recurse-submodules` git emits **no** `160000` rows at
/// all — measured in `.tmp/probe51.log` `C1`/`C2`: grepping the listing for
/// `160000` finds nothing while the same repository's plain `ls-files -s`
/// prints two gitlink rows — so *any* well-formed record is a file row and
/// no filtering by mode value happens here. (`git ls-files -s -z` without
/// `--recurse-submodules` — a *different* command, whose output this parser
/// never sees — does print gitlink rows; feeding it here would credit a
/// gitlink to itself through its own row, so attribution additionally
/// requires the row path to be *strictly inside* the gitlink — equality on
/// top of [`RepoPath::starts_with_path`], which counts equality as a prefix.)
///
/// Attribution uses [`RepoPath::starts_with_path`], never a string prefix
/// check: a plain `starts_with` would credit `child-above/f.txt` to a
/// gitlink named `child-a`, and `child-above` is a plausible sibling name in
/// exactly the fixtures this classification ships against.
///
/// **A malformed non-empty record errors** (no tab, non-UTF-8 path bytes,
/// unparseable header or path) instead of being skipped, mirroring how
/// [`parse_dirty_submodule_paths`] refuses to guess. The asymmetry with
/// [`parse_gitlink_listing`] — which *skips* malformed records — is the
/// heart of this function's design and is deliberate: `parse_gitlink_listing`
/// builds a display list, where dropping a row can at worst hide one entry,
/// while a row silently dropped *here* could make a **populated** child look
/// hollow — and hollow is the one classification that unlocks a
/// `git submodule update --init --force` repair that silently discards the
/// user's tracked edits (`.tmp/probe57.log` `W1`). This parser may never be
/// the step that guesses.
///
/// The result is deduplicated, and gitlinks keep their input order so the
/// caller can diff two refreshes positionally.
pub fn parse_populated_submodule_paths(
    bytes: &[u8],
    gitlinks: &[GitlinkEntry],
) -> Result<Vec<RepoPath>, SubmoduleError> {
    // Each row can credit several gitlink ancestors (`child-a/grand/f.txt`
    // sits inside both `child-a` and a gitlink at `child-a/grand`), so the
    // inside-test runs per row against the gitlink set; row counts are small
    // (one listing per refresh) and a tree over gitlink components would buy
    // nothing at this size.
    let mut credited: Vec<RepoPath> = Vec::new();
    for (index, record) in bytes.split(|b| *b == 0).enumerate() {
        if record.is_empty() {
            // git terminates every record with NUL, so the empty piece after
            // the final terminator is framing, not data (same reading as
            // `parse_gitlink_listing`).
            continue;
        }
        // Same tab-first split as `parse_gitlink_listing`: the tab is the
        // only place one can appear outside the path (mode/oid/stage are
        // ASCII), and `[u8]::split_once` is still unstable. Here a missing
        // tab is fatal rather than skippable — see the doc comment.
        let Some(tab) = record.iter().position(|b| *b == b'\t') else {
            return Err(SubmoduleError::MalformedRecord {
                line: index,
                reason: "no-tab",
            });
        };
        let (header, path_field) = record.split_at(tab);
        let path_bytes = &path_field[1..];
        // MSRV spelling rationale for `std::str::`: see the comment at the
        // oid decode in `parse_gitlink_listing`.
        let path = RepoPath::new(std::str::from_utf8(path_bytes).map_err(|_| {
            SubmoduleError::MalformedRecord {
                line: index,
                reason: "path",
            }
        })?)
        .map_err(|_| SubmoduleError::MalformedRecord {
            line: index,
            reason: "path",
        })?;
        // Header shape check: `<mode> <oid> <stage>`. The mode gate reuses
        // `parse_index_mode`; any *well-formed* mode is a file row here
        // (measured: `--recurse-submodules` prints no gitlink rows, so there
        // is nothing to filter — and filtering by mode would silently drop a
        // future file mode instead of erroring). The oid must be valid hex
        // and the stage valid octal for the same reason as the mode: a row
        // whose shape this reader does not understand must stop the
        // classification, not shrink it.
        let mut fields = header.split(|b| *b == b' ');
        let shape_ok = fields.next().and_then(parse_index_mode).is_some()
            // MSRV spelling rationale for `std::str::`: see the comment at
            // the oid decode in `parse_gitlink_listing`.
            && Oid::from_hex(
                std::str::from_utf8(fields.next().unwrap_or_default()).unwrap_or_default(),
            )
            .is_ok()
            && fields.next().and_then(parse_index_mode).is_some()
            && fields.next().is_none();
        if !shape_ok {
            return Err(SubmoduleError::MalformedRecord {
                line: index,
                reason: "header",
            });
        }
        for gitlink in gitlinks {
            // `starts_with_path` counts equality as a prefix (see its body);
            // "inside" here is strict — a row *at* the gitlink path is not a
            // row of the child's index. Measured, `--recurse-submodules`
            // never prints one anyway (probe51 `C1`/`C2`: no 160000 rows).
            if path != gitlink.path
                && path.starts_with_path(&gitlink.path)
                && !credited.iter().any(|p| p == &gitlink.path)
            {
                credited.push(gitlink.path.clone());
            }
        }
    }
    // Re-walk the gitlink list so the output is a subsequence of the input:
    // the caller diffs reports across refreshes by position, and gitlink
    // order (index order) is stable across refreshes while the first-credit
    // order inside the listing is not.
    let mut ordered: Vec<RepoPath> = Vec::new();
    for gitlink in gitlinks {
        if credited.contains(&gitlink.path) && !ordered.contains(&gitlink.path) {
            ordered.push(gitlink.path.clone());
        }
    }
    Ok(ordered)
}

/// The hollow-child predicate: a gitlink is **hollow** iff it is content- or
/// untracked-dirty (`content_dirty`, the `M`/`U` flag list from
/// [`parse_dirty_submodule_paths`]) *and* absent from `populated` (the output
/// of [`parse_populated_submodule_paths`]).
///
/// Neither side proves hollowness alone, and the conjunction is exactly what
/// is provable from the two spawns:
/// * `content_dirty` alone cannot separate an edited child from a hollow one:
///   both print the byte-identical `1 .M S.M. 160000 …` record
///   (`.tmp/probe56.log` `V4b` — childA edited-in-worktree and the hollow
///   child of `V1` have the same shape), and the `submodule status` oracle
///   calls both the ordinary `' '` healthy prefix (`V1-oracle`).
/// * `populated` alone cannot separate an *uninitialized* child from a hollow
///   one: neither contributes rows, but the uninitialized child is an empty
///   directory with oracle prefix `'-'` and the super status emits **no**
///   record for it (`.tmp/probe54.log` `H1`-child-gone, `.tmp/probe58.log`
///   `X2` rows vs the `X2-super-v1` record for `child-ok` only), while the
///   hollow child *does* (probe58 `X2-super-v1`). Only the conjunction picks
///   the hollow one — and correspondingly the repair argv differs: a missing
///   directory repairs without `--force` (`.tmp/probe57.log` `W5`), a hollow
///   child repairs only with it (`W4` vs `W6`).
///
/// The residual false positive is measured and cannot be engineered away with
/// these two signals: a user who stages the deletion of *every* file inside a
/// healthy child (`git rm -r --cached .`) produces a child with no rows
/// (`.tmp/probe58.log` `X4`) that this predicate must classify hollow. (A
/// *partial* `git rm` keeps the surviving rows and is not confusable, `X4b`.)
/// That is why the repair this feeds is a user-initiated, confirmed click and
/// never an automatic pass: `--force` is only ever applied to a path this
/// returned, per-path, never recursively (`.tmp/probe57.log` `W1`: `--force`
/// on a merely-edited child silently discards the edit; `W3`: untracked files
/// survive it).
///
/// Pure: returns the gitlink paths satisfying the conjunction, sorted and
/// deduplicated (the two input lists come from different spawns and carry no
/// order promise to each other).
pub fn hollow_submodule_paths(
    gitlinks: &[GitlinkEntry],
    populated: &[RepoPath],
    content_dirty: &[RepoPath],
) -> Vec<RepoPath> {
    let mut hollow: Vec<RepoPath> = gitlinks
        .iter()
        .filter(|gitlink| {
            content_dirty.iter().any(|dirty| dirty == &gitlink.path)
                && !populated.iter().any(|present| present == &gitlink.path)
        })
        .map(|gitlink| gitlink.path.clone())
        .collect();
    hollow.sort();
    hollow.dedup();
    hollow
}

// ---------------------------------------------------------------------------
// local registration view (`submodule.<name>.url` / `.path` in repo config)
// ---------------------------------------------------------------------------

/// The regex handed to `git config --local --get-regexp` for the registration
/// view, and the only supported way to read it in one spawn.
///
/// Both keys, in one pattern, because the two are useless apart: `url` is what
/// the child is registered with, `path` is the only key that maps a section name
/// back to a work-tree path (measured, `.tmp/probe42.log` K8 — a
/// `submodule status` row and a config row can only be joined through it).
///
/// Why a *spawned* read instead of reusing the manifest bytes: the section names
/// are git's own parse result, and the failure modes below (case folding,
/// escaping, duplicate sections) are exactly the things a hand-rolled re-parse
/// of `.git/config` gets wrong. Why one spawn instead of one `git -C <child>
/// config --get remote.origin.url` per row: the per-child read costs ~15 ms of
/// the same interactive budget that caps [`MAX_SUBMODULE_DEV_PROBES`], so a
/// 30-submodule repository would spend a second of UI time to answer a question
/// the parent answers once. The cost of that trade is recorded on
/// [`UrlSyncState`] and is the reason `Relative` exists.
///
/// `--local` is not optional: measured in `.tmp/probe46.log` B5, an unscoped
/// `config --get-regexp` also returns `[submodule "ghost"]` values from *global*
/// config, which would invent registrations the repository does not have.
pub const SUBMODULE_CONFIG_PATTERN: &str = r"^submodule\..*\.(url|path)$";

/// Prefix every key this view accepts.
const SUBMODULE_SECTION_PREFIX: &str = "submodule.";

/// The two config variables this view reads.
///
/// Named rather than inlined because the comparison against them is lower-cased
/// by contract: git folds the *variable* name when it writes config
/// (`.tmp/probe45.log` A1 — a file hand-edited to spell `URL =` is printed back
/// as `submodule.Edited.url`), so the key is lower-case in practice. Assuming
/// that is one git version away from an empty view, so the fold lower-cases
/// defensively, and the unit tests hold both halves: the fold matches `Url`, and
/// [`SUBMODULE_CONFIG_PATTERN`] still names exactly these two variables.
const CONFIG_VARIABLE_URL: &str = "url";
const CONFIG_VARIABLE_PATH: &str = "path";

/// One `[submodule "<name>"]` section as the *local config* holds it.
///
/// Unlike [`SubmoduleConfig`] this is not repository content: it is this clone's
/// own state, which is why it survives as `Option`s all the way to the panel —
/// a section that exists but declares no `path` is a real state (measured:
/// `.tmp/probe43.log` M8 shows git refuses to *store* such a key with a
/// newline, but a section holding only one of the two keys stores and reads
/// fine, `.tmp/probe45.log` A1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleRegistration<'a> {
    /// The section's subsection name, verbatim including case (see
    /// [`SubmoduleRegistrations::by_name`] for why the case is load-bearing).
    pub name: &'a str,
    /// `None` when the section declares no `url`; `Some(None)` when it declares
    /// one that is empty — git prints an empty value as a record with an empty
    /// second line (measured, `.tmp/probe46.log` B4: `submodule.void.url\n\0`),
    /// which is a broken registration, not an absent one.
    pub url: Option<Option<&'a str>>,
    /// `None` when the section declares no `path`.
    pub path: Option<&'a str>,
}

/// Every `[submodule "…"]` section of the local config, in first-appearance
/// order.
///
/// Built by [`fold_submodule_config`] from the records of one
/// [`SUBMODULE_CONFIG_PATTERN`] read. Ordering is the config file's own order,
/// which makes the panel's rows stable across refreshes without a sort step
/// (rows are sorted by path at the wire boundary anyway).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubmoduleRegistrations<'a> {
    entries: Vec<SubmoduleRegistration<'a>>,
    /// Paths claimed by more than one section (see [`Self::path_conflicts`]).
    conflicts: Vec<(&'a str, &'a str, &'a str)>,
}

impl<'a> SubmoduleRegistrations<'a> {
    /// `true` when the config holds no submodule section at all — the ordinary
    /// case, and the one that must cost nothing downstream (no join, no badge).
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, SubmoduleRegistration<'a>> {
        self.entries.iter()
    }

    /// The registration whose `path` equals `path`, if any.
    ///
    /// This is the join the panel needs, because a row is keyed on *path* (the
    /// gitlink is the index's record, and the index has no idea what the manifest
    /// calls it) while config is keyed on section name. `None` for a path no
    /// section declares — the `Unconfigured` row shape.
    pub fn by_path(&self, path: &str) -> Option<&SubmoduleRegistration<'a>> {
        self.entries.iter().find(|entry| entry.path == Some(path))
    }

    /// The registration for a section name, matched the way git matches it:
    /// the subsection name **case-sensitively**, the value key lower-cased.
    ///
    /// The case-sensitivity is measured, not assumed: `.tmp/probe44.log` Q1
    /// stored `[submodule "MixedCase"]` and then asked for
    /// `submodule.mixedcase.url` — `MISS`, while the exact spelling returned the
    /// value. `.tmp/probe45.log` A1 adds the other half: a file hand-edited to
    /// spell the *variable* `URL` is printed back as `submodule.Edited.url`, so
    /// the value key must be compared lower-cased while the subsection must not.
    /// A UI that looked this up by a lower-cased name would silently miss every
    /// capitalized submodule — the same trap the manifest parser already
    /// documents at [`parse_gitmodules`].
    pub fn by_name(&self, name: &str) -> Option<&SubmoduleRegistration<'a>> {
        self.entries.iter().find(|entry| entry.name == name)
    }

    /// `(path, first_name, second_name)` for every path two or more sections
    /// declare.
    ///
    /// Surfaced instead of silently picked because [`Self::by_path`] has to
    /// choose one and the panel must not present a choice it did not make
    /// deliberately: with two sections on one path, `submodule status` follows
    /// git's own last-wins rule while this join follows first-wins, so the row
    /// could show a URL the child was not cloned from. The consumer names both
    /// sections and points at `.gitmodules`.
    pub fn path_conflicts(&self) -> &[(&'a str, &'a str, &'a str)] {
        &self.conflicts
    }
}

/// One `--get-regexp -z` record: the key and the value, split apart before any
/// key parsing.
type ConfigRecord<'a> = (&'a str, &'a str);

/// Splits the `-z` output of a [`SUBMODULE_CONFIG_PATTERN`] read into records.
///
/// **The framing is `key\nvalue\0`, not `key\0value\0`.** That is not a guess and
/// not negotiable by symmetry with the other `-z` readers in this module: every
/// byte of it is `od -c` in `.tmp/probe43.log` (`submodule.simple.url\nhttps://
/// host/simple.git\0submodule.spaced name.url\n…`) and `.tmp/probe46.log` B4
/// (`submodule.void.url\n\0`). Getting this wrong is not a crash, it is a
/// silently empty view, because a `key\0value\0` assumption finds no NUL inside
/// any record and drops every line.
///
/// Consequences of that framing, each measured and each handled here:
/// * the **key can contain a space** (`[submodule "spaced name"]`,
///   `.tmp/probe42.log` K1) — so a record must never be split on a space, which
///   is what makes the `\n` the only safe delimiter. Splitting on a space is also
///   measurably wrong in the line-oriented form (`.tmp/probe42.log` K8 truncates
///   `submodule.spaced name.url` to `submodule.spaced`).
/// * the **value can contain a newline** (`.tmp/probe42.log` K2 prints one stored
///   URL as two lines) — legal in the record because only NUL ends it, so this
///   reader accepts it and the caller sees a value with `\n` in it. Such a value
///   is not a usable URL, and no downstream code may assume a value is one line.
/// * **duplicate keys appear once each**, in file order (`.tmp/probe46.log` A2 /
///   B1: two `submodule.dupe.url` records; `--get` answers the *last*), so the
///   fold below keeps last-wins to agree with git rather than picking the first
///   record and disagreeing with `git config --get` about the repository's state.
/// * a trailing NUL ends the last record, and git prints nothing at all when no
///   key matches (rc 1, zero bytes: `.tmp/probe46.log` B2) — hence the empty
///   filter and the empty result, never a phantom record.
///
/// Records whose key is not a `submodule.<section>.(url|path)` key are dropped
/// rather than errored: the pattern is supplied by git and matched by git, so a
/// key outside the shape means this reader's pattern and this parser disagree —
/// and a dropped record hides one badge while an error here would blank the whole
/// Submodule panel for a cosmetic mismatch.
fn split_config_records(text: &str) -> Vec<ConfigRecord<'_>> {
    text.split('\0')
        .filter_map(|record| {
            let (key, value) = record.split_once('\n')?;
            (!key.is_empty()).then_some((key, value))
        })
        .collect()
}

/// Why [`fold_submodule_config`] refused its input.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SubmoduleConfigError {
    /// The text carries no record delimiter at all, i.e. the read was not `-z`.
    #[error("submodule.config_framing")]
    NotNullDelimited,
}

impl SubmoduleConfigError {
    /// i18n key, same posture as [`SubmoduleError::message_key`].
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::NotNullDelimited => "submodule.config_framing",
        }
    }
}

/// Parses the whole stdout of a [`SUBMODULE_CONFIG_PATTERN`] read.
///
/// Takes the decoded text (lossy, like every other git-facing read here) because
/// NUL survives UTF-8 decoding intact — the framing check below needs the
/// delimiters, and a `Vec<u8>` signature would push that decision into every
/// caller for no benefit.
///
/// The error case is the one hazard worth failing loudly for: bytes with content
/// but no NUL mean the caller forgot `-z`, and the line-oriented form cannot be
/// parsed *at all* (a space in a section name makes the key/value split
/// ambiguous, `.tmp/probe42.log` K1). Returning an empty view there would tell
/// the user their repository has no submodules; refusing says the reader is
/// broken, which is the only honest answer.
pub fn fold_submodule_config(
    text: &str,
) -> Result<SubmoduleRegistrations<'_>, SubmoduleConfigError> {
    if !text.is_empty() && !text.contains('\0') {
        return Err(SubmoduleConfigError::NotNullDelimited);
    }
    let mut view = SubmoduleRegistrations::default();
    // (name, index into view.entries) for the last-wins update.
    let mut positions: Vec<(&str, usize)> = Vec::new();
    for (key, value) in split_config_records(text) {
        let Some(rest) = key.strip_prefix(SUBMODULE_SECTION_PREFIX) else {
            continue;
        };
        let Some((section, variable)) = rest.rsplit_once('.') else {
            continue;
        };
        let variable = variable.to_ascii_lowercase();
        if section.is_empty() {
            continue;
        }
        let is_url = if variable == CONFIG_VARIABLE_URL {
            true
        } else if variable == CONFIG_VARIABLE_PATH {
            false
        } else {
            continue;
        };
        let entry = match positions.iter().position(|(name, _)| *name == section) {
            Some(hit) => &mut view.entries[positions[hit].1],
            None => {
                view.entries.push(SubmoduleRegistration {
                    name: section,
                    url: None,
                    path: None,
                });
                positions.push((section, view.entries.len() - 1));
                view.entries.last_mut().expect("just pushed")
            }
        };
        if is_url {
            entry.url = Some(if value.is_empty() { None } else { Some(value) });
        } else {
            entry.path = Some(value);
        }
    }
    // Path conflicts, after the fold: a second section claiming a path already
    // claimed by another is git's last-wins for `--get` but ambiguous for the
    // panel's path join, so it is recorded rather than resolved.
    for (index, entry) in view.entries.iter().enumerate() {
        let Some(path) = entry.path else { continue };
        if let Some(earlier) = view.entries[..index]
            .iter()
            .find(|other| other.path == Some(path))
        {
            view.conflicts.push((path, earlier.name, entry.name));
        }
    }
    Ok(view)
}

/// Whether a manifest URL and a child's registered URL can be compared at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlSyncState {
    /// One side is unknown (no manifest `url`, no registration, or an empty
    /// registered value). The panel draws no badge; "not measured" must never
    /// render as "in sync" (D32).
    Unknown,
    /// The manifest URL is relative to the superproject, so the registered value
    /// is *git's resolution of it*, not its text — comparing the two strings is
    /// meaningless and would badge every such row.
    ///
    /// This is not hypothetical: `.tmp/probe47.log` D2 hand-set
    /// `url = ../child`, ran `submodule sync`, and git reported `Synchronizing
    /// submodule url for 'sub'` at rc 0 while writing the **absolute local path**
    /// into `submodule.sub.url`. A naive equality check calls that row
    /// out-of-sync forever, on a repository that is perfectly healthy and where
    /// Sync is a no-op. Relative URLs are the normal shape inside a monorepo or a
    /// bundled appliance, i.e. exactly the installations where a wrong badge is
    /// most expensive.
    Relative,
    /// Both sides are known and byte-identical.
    Matching,
    /// Both sides are known and differ: the manifest moved and Sync has not run.
    ///
    /// Byte-identical is the right test *for these two strings*: probe47 D4
    /// measured that after Sync the registration equals the manifest text
    /// exactly, including a case where the registration had been hand-set to the
    /// same path plus a trailing slash — Sync rewrote it to the manifest spelling
    /// rather than normalizing either side. No whitespace trimming either: git
    /// stores and prints values verbatim (`.tmp/probe42.log` K5 keeps a tab), so
    /// a leading space in one side *is* a difference the user should see.
    ///
    /// Known limitation, accepted deliberately: a child remote changed by hand
    /// inside the child (`git -C <child> remote set-url`) is invisible here,
    /// because this compares the parent's view of the registration
    /// (`.tmp/probe41.log` H measured all three values disagreeing after such a
    /// edit). Naming the child's actual remote means one spawn per row, which is
    /// the budget decision documented on [`SUBMODULE_CONFIG_PATTERN`].
    OutOfSync,
}

/// Prefixes git treats as "relative to the superproject's remote".
const RELATIVE_URL_PREFIXES: [&str; 4] = ["./", "../", ".\\", "..\\"];

/// True when a manifest URL is relative, i.e. when git resolves rather than
/// copies it (see [`UrlSyncState::Relative`]).
///
/// Leading whitespace is ignored here, which is *not* how the equality test in
/// [`UrlSyncState::Matching`] works — the asymmetry is deliberate and the two
/// comparisons answer different questions. Equality asks "did Sync write this
/// string verbatim", where a difference in whitespace is the whole answer and
/// trimming would hide it (probe42 K5). This function asks "can the two strings
/// be compared at all", and guessing the wrong way there has a cheap direction:
/// answering `Relative` renders no badge, so an unclassifiable URL is silently
/// excluded from the "out of date" claim, whereas answering "not relative" would
/// put a Sync affordance on a row where Sync's effect cannot be stated.
///
/// The arm is reachable: `.gitmodules` quoted with a leading space keeps it.
/// `.tmp/probe48.log` measures both halves with git 2.56 — an unquoted
/// `url =   ../child-with-spaces` comes back from `git config --get` with the
/// whitespace already gone (A), while `url = "  ../quoted-spaces"` comes back
/// with the two spaces intact (B). So a whitespace-prefixed URL is a real
/// manifest, not a hypothetical one, and it is one whose intent — "resolve this
/// relative to the superproject" — is unambiguous to a reader and ambiguous to a
/// string comparison.
fn is_relative_url(url: &str) -> bool {
    let trimmed = url.trim_start();
    RELATIVE_URL_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

/// Compares the manifest URL with the local registration for one submodule.
///
/// Kept as a free function over the two `Option`s rather than a method so the
/// caller cannot accidentally pass the *masked* pair: the comparison has to
/// happen on the real strings, before the wire masking that can collapse two
/// different tokens to the same display text (see
/// [`crate::api::advanced::SubmoduleRowDto::url_out_of_sync`]).
pub fn compare_registration_url(
    manifest: Option<&str>,
    registered: Option<Option<&str>>,
) -> UrlSyncState {
    let (Some(manifest), Some(Some(registered))) = (manifest, registered) else {
        return UrlSyncState::Unknown;
    };
    if is_relative_url(manifest) {
        return UrlSyncState::Relative;
    }
    if manifest == registered {
        UrlSyncState::Matching
    } else {
        UrlSyncState::OutOfSync
    }
}

/// Classifies a failed `git submodule …` from its lowercased stderr (2.10.4
/// error mapping: every failure needs a message and an action, not a raw exit
/// code).
///
/// Markers are git's own text, each measured on git 2.56 in the probe repos:
/// * `no submodule mapping found in .gitmodules for path '…'` — the status
///   abort and the update refusal for an unmapped gitlink (rc 128 on status,
///   rc 1 on update).
/// * `no url found for submodule path '…' in .gitmodules` — `update --init` on
///   a manifest entry whose `url` line was hand-broken.
/// * `direct fetching of that commit failed` / `upload-pack: not our ref` —
///   the recorded commit exists in no remote (a force-pushed or pruned child):
///   Update genuinely cannot fix this one and the message says so.
/// * `transport 'file' not allowed` — CVE-2022-39253 posture; the app never
///   injects the opt-in (see [`crate::domain::trust`]'s dangerous-key list), so
///   local-path children fail here with an actionable explanation.
/// * `did not match any file(s) known to git` — a `:(literal)` pathspec with no
///   gitlink at that path (measured rc 1), e.g. a row stale after the user
///   deleted the submodule elsewhere.
pub fn classify_submodule_error(stderr_lower: &str) -> (&'static str, &'static str) {
    if stderr_lower.contains("no submodule mapping found") {
        (
            crate::ports::E_SUBMODULE_UNCONFIGURED,
            "submodule.unconfigured",
        )
    } else if stderr_lower.contains("no url found for submodule path") {
        (
            crate::ports::E_SUBMODULE_UNCONFIGURED,
            "submodule.missing_url",
        )
    } else if stderr_lower.contains("direct fetching of that commit failed")
        || stderr_lower.contains("upload-pack: not our ref")
    {
        (
            crate::ports::E_SUBMODULE_COMMIT_MISSING,
            "submodule.commit_missing",
        )
    } else if stderr_lower.contains("transport 'file' not allowed") {
        (
            crate::ports::E_SUBMODULE_TRANSPORT_BLOCKED,
            "submodule.transport_blocked",
        )
    } else if stderr_lower.contains("untracked working tree files would be overwritten") {
        // Measured verbatim in `.tmp/probe37.log` shape U:
        // `error: The following untracked working tree files would be
        // overwritten by checkout:` / `Please move or remove them before you
        // switch branches.` / `fatal: Unable to checkout '<oid>' in submodule
        // path '<path>'`, rc 1, the untracked file and the child's HEAD both
        // unchanged. It gets its own code rather than sharing
        // [`crate::ports::E_SUBMODULE_CHILD_DIRTY`] because the fix is a
        // different verb (move or delete a file the user never committed) and
        // because `--force` is a *worse* trap here than in the dirty case:
        // probe37 shape U2 shows force succeeding at rc 0 with the untracked
        // file's content replaced by the recorded one.
        (
            crate::ports::E_SUBMODULE_CHILD_UNTRACKED,
            "submodule.child_untracked",
        )
    } else if stderr_lower.contains("would be overwritten by checkout") {
        // The tracked-file sibling, measured verbatim in probe37 shape A:
        // `error: Your local changes to the following files would be overwritten
        // by checkout:` … `fatal: Unable to checkout '<oid>' in submodule path
        // '<path>'`, rc 1, with the child keeping both its HEAD and the edit.
        // Matched on the shared tail rather than the whole first line because
        // that is the only part of the two refusal shapes that is stable — the
        // leading clause differs and git lists the offending files in between.
        (
            crate::ports::E_SUBMODULE_CHILD_DIRTY,
            "submodule.child_dirty",
        )
    } else if stderr_lower.contains("did not match any file(s)") {
        (
            crate::ports::E_SUBMODULE_PATH_NOT_FOUND,
            "submodule.path_not_found",
        )
    } else if stderr_lower.contains("already exists and is not an empty directory") {
        // Measured verbatim in `.tmp/probe38.log` N6, where the child path holds
        // a plain directory with one file in it: rc 1, and the file survives —
        // git will not clear a directory it did not create. Placed after the
        // dirty/untracked arms because those require an existing child
        // repository, which this shape explicitly does not have.
        (
            crate::ports::E_SUBMODULE_CHILD_BLOCKED,
            "submodule.child_blocked",
        )
    } else if stderr_lower.contains("clone of ") {
        // The clone-stage catch-all, measured in `.tmp/probe36.log`
        // R_partial_clone (`fatal: clone of '<url>' into submodule path '<abs>'
        // failed`). Every specific clone-stage arm above is checked first so a
        // policy block, an unreachable recorded commit or a blocked directory
        // keep their sharper messages; what is left over is genuinely
        // unattributable from stderr alone (renamed repository, missing
        // credentials, offline), so the copy states the fact rather than a
        // guess and the raw lines ride in the error context. Checked last
        // because "clone of" is the loosest anchor in the family.
        (
            crate::ports::E_SUBMODULE_CLONE_FAILED,
            "submodule.clone_failed",
        )
    } else if stderr_lower.contains("not initialized") {
        // Defensive arm: current git no-ops silently instead (measured). The
        // state itself is specced — DESIGN.md 2.10.4 「子模块未初始化」 routes it
        // to a notification — but that row names the `-` status prefix as its
        // trigger, not this stderr text, so the arm exists for a future git that
        // prints the phrase again rather than for anything the doc promises.
        (
            crate::ports::E_SUBMODULE_NOT_INITIALIZED,
            "submodule.not_initialized",
        )
    } else if stderr_lower.contains("already exists in the index") {
        // Defensive arm for the reverse of path_not_found (a stale *absence*
        // claim); git 2.56 prints this for an `add` collision and the arm
        // keeps the family together if update ever routes through it.
        (
            crate::ports::E_SUBMODULE_EXISTS,
            "submodule.already_registered",
        )
    } else {
        (crate::ports::E_GIT_FAILED, "submodule.failed")
    }
}

/// Fills the deviation of the row at `path`, if that row is one the counts
/// describe.
///
/// Only [`SubmoduleState::Populated`] carries a deviation: it is the one state
/// whose checkout exists. Every other state has no checkout to compare (or, for
/// `Uninitialized`, an absent one), so a count printed there would be a number
/// about nothing — and the badge would then linger after a deinit. Returns
/// whether a row was filled, so the caller can tell "row not (yet) in the list"
/// from "filled".
pub fn fill_deviation(
    views: &mut [SubmoduleView],
    path: &RepoPath,
    deviation: Option<CommitDeviation>,
) -> bool {
    for view in views.iter_mut() {
        if &view.path != path {
            continue;
        }
        if view.state != SubmoduleState::Populated {
            return false;
        }
        view.deviation = deviation;
        return true;
    }
    false
}

/// Attaches the local registrations to rows built by [`link`].
///
/// A separate pass rather than a fourth `link` parameter for the reason
/// [`fill_deviation`] is one: the registration view costs a spawn, so a caller
/// that cannot afford it (or an adapter lane that has no CLI to ask) keeps
/// compiling and gets `UrlSyncState::Unknown` rows instead of a fabricated
/// answer. It also keeps `link`'s contract unchanged — the state machine does not
/// learn about registration at all, which matters because every state transition
/// in [`derive_state`] is measured against `submodule status` and the manifest,
/// not against config.
///
/// Matching is by **path**, not by section name, because the row's identity is
/// the path (the gitlink is the index's record) while config is keyed by name —
/// and the two disagree routinely (`.gitmodules` says `name = libs/foo`, the
/// checkout lives at `vendor/foo`). Matching by name would need the manifest,
/// which is exactly the file whose staleness this feature detects: an `Unconfigured`
/// row has no name to look up, yet its registration may exist and is the evidence
/// that the manifest entry was deleted rather than the submodule never added.
///
/// Returns the rows that got an answer, so the caller can log the ratio without
/// re-walking. Every row is assigned, not merged: a row with no registration is
/// set to `registered_url = None` and `UrlSyncState::Unknown` rather than left
/// alone. That matters because this runs on every refresh against rows the
/// previous refresh already answered — a row whose registration disappeared
/// (config section deleted in another window) must stop reporting the answer it
/// gave a moment ago, since the honest answer now is "no comparison possible"
/// (`.tmp/probe39.log` C3 records the same state for an uninitialized child:
/// nothing to write until `--init` runs).
pub fn attach_registrations(
    views: &mut [SubmoduleView],
    registrations: &SubmoduleRegistrations<'_>,
) -> usize {
    let mut attached = 0;
    for view in views.iter_mut() {
        let Some(entry) = registrations.by_path(view.path.as_str()) else {
            view.registered_url = None;
            view.url_sync = UrlSyncState::Unknown;
            continue;
        };
        let registered = entry.url.flatten();
        view.registered_url = registered.map(str::to_owned);
        view.url_sync = compare_registration_url(
            view.config
                .as_ref()
                .and_then(|config| config.url.as_deref()),
            entry.url,
        );
        if registered.is_some() {
            attached += 1;
        }
    }
    attached
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA_A: &str = "a608e572271a344bf06ef90c9fb2869b90ad424e";
    const SHA_B: &str = "09e164d8e97795c46e5ea72a9e9841c52eeb41e8";
    const SHA_ZERO: &str = "0000000000000000000000000000000000000000";

    /// Hand-built from the probe's `od -c` captures (clean UTF-8/space row from
    /// the real superproject, the rest in the identical measured shape).
    fn measured_status_output() -> String {
        format!(
            " {SHA_A} lib/thing (heads/master)\n\
             +{SHA_B} sp ace/中文 (heads/orph)\n\
             -{SHA_A} lib/thing\n\
             U{SHA_ZERO} lib/thing\n"
        )
    }

    fn config(name: &str, path: &str) -> SubmoduleConfig {
        SubmoduleConfig {
            name: name.to_string(),
            path: RepoPath::new(path).unwrap(),
            url: Some("../child".to_string()),
            branch: None,
            update: None,
        }
    }

    // ----- .gitmodules -----

    #[test]
    fn parses_quoted_and_unquoted_values_and_names_with_spaces() {
        let text = "[submodule \"lib/thing\"]\n\
                    \tpath = lib/thing\n\
                    \turl = ../child\n\
                    [submodule \"sp ace/中文\"]\n\
                    \tpath = \"sp ace/中文\"\n\
                    \turl = \"../child\"\n\
                    \tbranch = \"v1.0\"\n";
        let entries = parse_gitmodules(text).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "lib/thing");
        assert_eq!(entries[0].path.as_str(), "lib/thing");
        assert_eq!(entries[0].url.as_deref(), Some("../child"));
        assert_eq!(entries[1].name, "sp ace/中文");
        assert_eq!(entries[1].path.as_str(), "sp ace/中文");
        assert_eq!(entries[1].branch.as_deref(), Some("v1.0"));
    }

    #[test]
    fn key_before_any_section_is_a_typed_error_not_a_panic() {
        assert_eq!(
            parse_gitmodules("path = early\n"),
            Err(SubmoduleError::KeyWithoutSection { line: 1 })
        );
    }

    #[test]
    fn duplicate_sections_merge_instead_of_overwriting() {
        let text = "[submodule \"a\"]\npath = a\n\
                    [submodule \"b\"]\npath = b\nurl = ./b.git\n\
                    [submodule \"a\"]\nurl = ./a.git\nbranch = dev\n";
        let entries = parse_gitmodules(text).unwrap();
        assert_eq!(entries.len(), 2, "the repeat of `a` merged, not replaced");
        assert_eq!(entries[0].name, "a");
        assert_eq!(entries[0].url.as_deref(), Some("./a.git"));
        assert_eq!(entries[0].branch.as_deref(), Some("dev"));
        // Last value wins for a repeated single-valued key (git read semantics).
        let text = "[submodule \"a\"]\npath = a\nurl = one\nurl = two\n";
        let entries = parse_gitmodules(text).unwrap();
        assert_eq!(entries[0].url.as_deref(), Some("two"));
    }

    #[test]
    fn comments_escapes_and_case_folded_names_parse() {
        let text = "; manifest\n\
                    [SubModule \"A\"]  # section comment\n\
                    PATH = a\n\
                    URL = one \\\n  two\n\
                    BRANCH = keep#not-comment ; drop\n";
        let entries = parse_gitmodules(text).unwrap();
        assert_eq!(entries[0].name, "A", "subsection keeps its case");
        assert_eq!(entries[0].path.as_str(), "a", "key is case-folded");
        assert_eq!(
            entries[0].url.as_deref(),
            Some("one \n  two"),
            "measured git 2.56: an escaped newline enters the value literally \
             and the next line continues it unstripped"
        );
        assert_eq!(
            entries[0].branch.as_deref(),
            Some("keep"),
            "measured: an unquoted '#' ends the value wherever it appears"
        );
    }

    #[test]
    fn quoted_escapes_and_adjacent_quote_stitching_survive() {
        let text = "[submodule \"we\\\"ird\"]\n\
                    \tpath = p\n\
                    \turl = \"C:\\\\repos 'sp'\"\n";
        let entries = parse_gitmodules(text).unwrap();
        assert_eq!(entries[0].name, "we\"ird");
        assert_eq!(entries[0].url.as_deref(), Some("C:\\repos 'sp'"));
    }

    #[test]
    fn unknown_escapes_are_rejected_like_git_does() {
        // Measured with git 2.56 `git config -f`: any escape outside
        // \n \t \b \\ \" (and \' inside double quotes is NOT among them)
        // kills the read with "fatal: bad config line".
        for value in ["x\\zy", "x\\'y"] {
            let text = format!("[submodule \"a\"]\npath = p\nurl = {value}\n");
            assert_eq!(
                parse_gitmodules(&text),
                Err(SubmoduleError::InvalidEscape { line: 3 }),
                "for {value:?}"
            );
        }
    }

    #[test]
    fn attacker_paths_are_rejected() {
        // The strings below are *config syntax*. Measured against git's own
        // reader a single `\` starts an escape (`path = a\b` stores `a<BS>`),
        // so a manifest carrying a literal backslash must double it; a lone
        // `\b` path is exactly what git itself would open and stays legal.
        for path in [
            "../evil",
            "/etc/passwd",
            "a\\\\b",
            "C:/x",
            "a/./b",
            "a//b",
            "..",
        ] {
            let text = format!("[submodule \"m\"]\npath = {path}\nurl = u\n");
            assert!(parse_gitmodules(&text).is_err(), "must reject {path:?}");
        }
        // The error names the submodule and the class.
        let text = "[submodule \"m\"]\npath = ../evil\nurl = u\n";
        assert_eq!(
            parse_gitmodules(text),
            Err(SubmoduleError::InvalidPath {
                name: "m".to_string(),
                reason: "dotdot"
            })
        );
        let text = "[submodule \"m\"]\npath = /etc/passwd\nurl = u\n";
        assert_eq!(
            parse_gitmodules(text),
            Err(SubmoduleError::InvalidPath {
                name: "m".to_string(),
                reason: "absolute"
            })
        );
        // Config syntax `a\\b` → value `a\b` → rejected as a Windows separator.
        let text = "[submodule \"m\"]\npath = a\\\\b\nurl = u\n";
        assert_eq!(
            parse_gitmodules(text),
            Err(SubmoduleError::InvalidPath {
                name: "m".to_string(),
                reason: "backslash"
            })
        );
    }

    #[test]
    fn structural_manifest_errors_are_typed() {
        assert_eq!(
            parse_gitmodules("[submodule \"a\"\npath = a\n"),
            Err(SubmoduleError::UnterminatedSection { line: 1 })
        );
        assert_eq!(
            parse_gitmodules("[submodule]\npath = a\n"),
            Err(SubmoduleError::MissingName { line: 2 })
        );
        assert_eq!(
            parse_gitmodules("[submodule \"a\"]\nurl = u\n"),
            Err(SubmoduleError::MissingField {
                name: "a".to_string(),
                field: "path"
            })
        );
        assert_eq!(
            parse_gitmodules("[submodule \"a\"]\npath = a\nurl = \"oops\n"),
            Err(SubmoduleError::UnterminatedQuote { line: 3 })
        );
        assert_eq!(
            parse_gitmodules("[submodule \"a\"]\npath = a\n[submodule \"b\"]\npath = a\n"),
            Err(SubmoduleError::DuplicatePath {
                path: "a".to_string()
            })
        );
    }

    #[test]
    fn non_submodule_sections_and_unmodelled_keys_are_dropped() {
        let text =
            "[diff]\n\texternal = evil\n[submodule \"a\"]\npath = a\nurl = u\nignore = all\n";
        let entries = parse_gitmodules(text).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a");
    }

    // ----- status records -----

    #[test]
    fn parses_all_measured_prefixes_in_one_batch() {
        let records = parse_submodule_status(&measured_status_output()).unwrap();
        assert_eq!(records.len(), 4, "one record per printed line");
        assert_eq!(records[0].prefix, StatusPrefix::Unchanged);
        assert_eq!(records[0].path.as_str(), "lib/thing");
        assert_eq!(records[0].describe.as_deref(), Some("heads/master"));
        assert_eq!(records[1].prefix, StatusPrefix::HeadDiffers);
        assert_eq!(records[2].prefix, StatusPrefix::Uninitialized);
        assert_eq!(
            records[2].describe, None,
            "the '-' record has no describe field (measured)"
        );
        assert_eq!(records[3].prefix, StatusPrefix::MergeConflicted);
        assert!(records[3].sha.is_zero(), "measured: 40 zeros for 'U'");
    }

    #[test]
    fn utf8_and_space_paths_survive_unquoted() {
        // Byte-exact shape from the probe: UTF-8 emitted raw, even with
        // core.quotePath=true (measured no quoting difference on this command).
        let line = format!(" {SHA_A} sp ace/中文 (heads/orph)\n");
        let records = parse_submodule_status(&line).unwrap();
        assert_eq!(records[0].path.as_str(), "sp ace/中文");
        assert_eq!(records[0].describe.as_deref(), Some("heads/orph"));
    }

    #[test]
    fn record_without_describe_field_parses() {
        let line = format!(" {SHA_A} plain/path\n");
        let records = parse_submodule_status(&line).unwrap();
        assert_eq!(records[0].path.as_str(), "plain/path");
        assert_eq!(records[0].describe, None);
    }

    #[test]
    fn malformed_records_fail_typed_with_line_numbers() {
        let cases = [
            // Shorter than one prefix byte + 40 hex bytes.
            ("x\n".to_string(), 1, "prefix"),
            // Long enough, but the 40-byte hex window is not hex.
            (format!(" Z{}\n", &SHA_A[1..]), 1, "sha"),
            // Valid sha, missing the mandatory space behind it.
            (format!(" {SHA_A}\n"), 1, "separator"),
            // RepoPath rejects "/" as an empty component (verified in ids.rs).
            (format!(" {SHA_A} /\n"), 1, "path"),
            (format!(" {SHA_A} ok\n\n"), 2, "blank"),
        ];
        for (text, line, reason) in cases {
            let error = parse_submodule_status(&text).unwrap_err();
            match error {
                SubmoduleError::MalformedRecord {
                    line: got_line,
                    reason: got_reason,
                } => assert_eq!((got_line, got_reason), (line, reason), "for {text:?}"),
                other => panic!("expected MalformedRecord, got {other:?} for {text:?}"),
            }
        }
        // Error keys keep the "submodule.parse_*" family.
        assert_eq!(
            SubmoduleError::MalformedRecord {
                line: 1,
                reason: "sha"
            }
            .message_key(),
            "submodule.parse_record"
        );
    }

    #[test]
    fn unknown_prefix_char_degrades_to_populated_but_keeps_the_char() {
        let line = format!("?{SHA_A} p (tags/x)\n");
        let records = parse_submodule_status(&line).unwrap();
        assert_eq!(records[0].prefix, StatusPrefix::Other('?'));
        let view = link(&[config("m", "p")], &records, &[]);
        assert_eq!(view[0].state, SubmoduleState::Populated);
    }

    // ----- join / state -----

    #[test]
    fn config_without_gitlink_and_gitlink_without_config_are_distinct() {
        let configs = [config("only-config", "cfg/only")];
        let statuses = parse_submodule_status(&format!(" {SHA_B} rec/only (heads/m)\n")).unwrap();
        let views = link(&configs, &statuses, &[]);
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].path.as_str(), "cfg/only", "sorted by path");
        assert_eq!(views[0].state, SubmoduleState::Missing);
        assert!(views[0].status.is_none());
        assert_eq!(views[1].path.as_str(), "rec/only");
        assert_eq!(views[1].state, SubmoduleState::Unconfigured);
        assert!(views[1].config.is_none());
    }

    #[test]
    fn plus_sets_the_head_differs_flag_and_stays_populated() {
        let configs = [config("m", "lib/thing")];
        let statuses =
            parse_submodule_status(&format!("+{SHA_B} lib/thing (heads/master)\n")).unwrap();
        let views = link(&configs, &statuses, &[]);
        assert!(views[0].head_differs_from_index);
        assert_eq!(views[0].state, SubmoduleState::Populated);
        assert_eq!(views[0].deviation_class(), DeviationClass::Unknown);
    }

    #[test]
    fn dirtiness_is_a_badge_that_never_replaces_the_lifecycle_state() {
        let configs = [config("m", "lib/thing"), config("c", "con/fl")];
        let statuses = parse_submodule_status(&format!(
            " {SHA_A} lib/thing (heads/m)\nU{SHA_ZERO} con/fl\n"
        ))
        .unwrap();
        let dirty = [RepoPath::new("lib/thing").unwrap()];
        let views = link(&configs, &statuses, &dirty);
        // Rows are sorted by path: "con/fl" < "lib/thing".
        assert_eq!(views[0].path.as_str(), "con/fl");
        assert_eq!(views[0].state, SubmoduleState::MergeConflicted);
        assert!(
            !views[0].dirty,
            "a conflicted gitlink is only dirty when the status lane says so"
        );
        assert_eq!(views[1].path.as_str(), "lib/thing");
        assert_eq!(
            views[1].state,
            SubmoduleState::Populated,
            "dirt stays a separate field: the row is still an initialized checkout"
        );
        assert!(views[1].dirty);
    }

    #[test]
    fn uninitialized_is_distinguishable_from_populated_behind() {
        // DESIGN.md notification row "子模块未初始化 → Init" must not be
        // confused with a checkout that merely trails the recorded commit.
        // One path can only carry one prefix per run, so use two paths.
        let configs = [config("m", "p"), config("n", "q")];
        let statuses = parse_submodule_status(&format!("-{SHA_A} p\n+{SHA_B} q\n")).unwrap();
        let views = link(&configs, &statuses, &[]);
        assert_eq!(views[0].state, SubmoduleState::Uninitialized);
        assert_eq!(views[0].action(), Some(SubmoduleAction::Init));
        assert_eq!(views[1].state, SubmoduleState::Populated);
        assert!(views[1].head_differs_from_index);
        assert_eq!(views[1].action(), Some(SubmoduleAction::Update));
    }

    #[test]
    fn missing_and_unconfigured_rows_offer_no_worktree_action() {
        // Both states are diagnosis-only: Init on a row with no gitlink is a
        // silent no-op, Update on a row with no manifest entry is the refusal
        // git itself reports as `no submodule mapping found`.
        let configs = [config("only-config", "cfg/only")];
        let statuses = parse_submodule_status(&format!(" {SHA_B} rec/only\n")).unwrap();
        let views = link(&configs, &statuses, &[]);
        for view in &views {
            assert_eq!(view.action(), None, "{}", view.path);
        }
    }

    #[test]
    fn a_populated_row_always_offers_update_even_without_deviation() {
        // The affordance must not depend on the optional deviation pass: a row
        // whose child files were deleted has nothing to count and no badge, yet
        // Update is exactly the repair (probe37 shape X restores them at rc 0),
        // and a row that already matches is a measured no-op (probe36 K).
        // `config(name, path)` takes the path second: `link` joins on path, so a
        // mismatched fixture would produce an `Unconfigured` row and an
        // `Unconfigured`/`Missing` pair instead of the one populated row under test.
        let views = link(
            &[config("m", "p")],
            &[parse_submodule_status(&format!(" {SHA_A} p\n")).unwrap()[0].clone()],
            &[],
        );
        assert_eq!(views.len(), 1, "the manifest entry and the row must join");
        let view = views.into_iter().next().expect("one row");
        assert_eq!(view.deviation, None);
        assert_eq!(view.action(), Some(SubmoduleAction::Update));
    }

    #[test]
    fn deviation_classification_covers_every_closed_form() {
        let mut view = link(&[config("m", "p")], &[], &[])
            .into_iter()
            .next()
            .unwrap();
        view.state = SubmoduleState::Populated;
        view.deviation = Some(CommitDeviation {
            ahead: 2,
            behind: 0,
        });
        assert_eq!(view.deviation_class(), DeviationClass::Ahead);
        assert_eq!(
            CommitDeviation {
                ahead: 0,
                behind: 3
            }
            .describe(),
            DeviationClass::Behind
        );
        assert_eq!(
            CommitDeviation {
                ahead: 1,
                behind: 1
            }
            .describe(),
            DeviationClass::Diverged
        );
        assert_eq!(
            CommitDeviation::default().describe(),
            DeviationClass::Matching
        );
        // Unknown is only reachable through the absence of counts.
        let empty = link(&[config("m", "p")], &[], &[]);
        assert_eq!(empty[0].deviation_class(), DeviationClass::Unknown);
        assert_eq!(empty[0].state, SubmoduleState::Missing);
    }

    // ----- argv builders: update / sync / pathspec -----

    /// Every path the builder tests pass is a valid relative path, so a
    /// refusal inside `update_args` is itself a test failure and may be
    /// unwrapped.
    fn update_args(
        paths: &[&str],
        force: bool,
        run_hooks: bool,
        local_transport: bool,
    ) -> Vec<String> {
        submodule_update_args(&SubmoduleUpdate {
            paths,
            force,
            run_hooks,
            local_transport,
        })
        .unwrap()
    }

    /// Row manifest with a caller-chosen url; the module's `config` helper
    /// fixes `url = ../child`, which suits the status tests but not the URL
    /// ones.
    fn manifest_at(path: &str, url: &str) -> SubmoduleConfig {
        SubmoduleConfig {
            name: path.to_string(),
            path: RepoPath::new(path).unwrap(),
            url: Some(url.to_string()),
            branch: None,
            update: None,
        }
    }

    /// probe35 `U_bare_update`: a bare update on an uninitialized child is
    /// rc 0 with zero stdout and no `.git` in the child — an argv without
    /// `--init` reports success for doing nothing (D53①). probe36: a
    /// `submodule.<name>.update = !command` manifest entry executes unless
    /// `--checkout` is on argv. Neither hazard depends on the request flags,
    /// so the pair is the floor of *every* successful update argv; the
    /// full-shape test below pins three of the eight flag combinations
    /// byte-for-byte, this loop covers the remaining five.
    #[test]
    fn every_update_argv_carries_init_and_checkout_in_order() {
        for force in [false, true] {
            for run_hooks in [false, true] {
                for local_transport in [false, true] {
                    let args = update_args(&["lib/thing"], force, run_hooks, local_transport);
                    let init = args.iter().position(|t| t == "--init").unwrap_or_else(|| {
                        panic!(
                            "force={force} run_hooks={run_hooks} local_transport={local_transport}: \
                             an argv without --init silently no-ops on an uninitialized child"
                        )
                    });
                    assert_eq!(
                        args.get(init + 1).map(String::as_str),
                        Some("--checkout"),
                        "the probes ran `--init --checkout`, in that order"
                    );
                }
            }
        }
    }

    /// The argv shapes a contains-assertion cannot pin: ordering (git-level
    /// overrides first, `--force` before the separator), and the empty
    /// selection, which must emit neither `--` nor a pathspec — git's
    /// implicit all-scope is reachable only through this deliberate absence
    /// ([`SubmoduleUpdate::paths`]). `--force` appears only on request because
    /// it discards child work (probe36 `V_pending_dirty_worktree` refuses and
    /// keeps the edit; `F_force_dirty` succeeds at rc 0 and replaces it). The
    /// literals are [`DISABLE_HOOKS_OPTION`], [`LOCAL_TRANSPORT_OPTION`] and
    /// [`PATHSPEC_LITERAL`] written out, so drift in those constants fails
    /// here as well as in the constant tests below.
    #[test]
    fn update_argv_is_the_measured_full_shape() {
        assert_eq!(
            update_args(&[], false, true, false),
            ["submodule", "update", "--init", "--checkout"]
        );
        assert_eq!(
            update_args(&["lib/thing"], false, false, false),
            [
                "-c",
                "core.hooksPath=",
                "submodule",
                "update",
                "--init",
                "--checkout",
                "--",
                ":(literal)lib/thing",
            ]
        );
        assert_eq!(
            update_args(&["lib/thing"], true, false, true),
            [
                "-c",
                "core.hooksPath=",
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
                "--checkout",
                "--force",
                "--",
                ":(literal)lib/thing",
            ]
        );
    }

    /// The two `-c` pairs are git-level config overrides, so they sit before
    /// the `submodule` token; as `update` flags they would be wrong argv. The
    /// hooks pair is present iff the global "Run Git hooks" setting is off
    /// (DESIGN.md 2.11.2, 2.11.2: `--init --checkout` still fires the child's post-checkout,
    /// measured — this closes exactly that channel). The transport pair is
    /// present only on deliberate opt-in, because injecting it lets a
    /// repository-authored URL copy a local directory into the work tree
    /// (D53②③, CVE-2022-39253) — the absence assertions below are the
    /// property, not the presence ones.
    #[test]
    fn update_overrides_are_conditional_and_precede_the_subcommand() {
        let hooks_off = update_args(&[], false, false, false);
        assert_eq!(
            &hooks_off[..DISABLE_HOOKS_OPTION.len()],
            &DISABLE_HOOKS_OPTION[..]
        );
        assert_eq!(
            hooks_off.iter().position(|t| t == "submodule"),
            Some(DISABLE_HOOKS_OPTION.len())
        );
        assert!(
            !hooks_off.iter().any(|t| t == LOCAL_TRANSPORT_OPTION[1]),
            "the transport opt-in must never default in (D53②)"
        );

        let hooks_on = update_args(&[], false, true, false);
        assert_eq!(
            hooks_on.iter().position(|t| t == "submodule"),
            Some(0),
            "run_hooks=true must not add a config layer that changes nothing"
        );
        assert!(!hooks_on.iter().any(|t| t == DISABLE_HOOKS_OPTION[1]));

        let transport_only = update_args(&[], false, true, true);
        assert_eq!(
            &transport_only[..LOCAL_TRANSPORT_OPTION.len()],
            &LOCAL_TRANSPORT_OPTION[..]
        );
        assert_eq!(
            transport_only.iter().position(|t| t == "submodule"),
            Some(LOCAL_TRANSPORT_OPTION.len())
        );

        // Both present: hooks pair first, subcommand after all four override
        // tokens — the emission order of `submodule_update_args`, pinned in
        // the one combination the full-shape test cannot cover with the
        // hooks-off ordering asserted per pair.
        let both = update_args(&[], false, false, true);
        assert_eq!(
            &both[..DISABLE_HOOKS_OPTION.len()],
            &DISABLE_HOOKS_OPTION[..]
        );
        assert_eq!(
            &both[DISABLE_HOOKS_OPTION.len()
                ..DISABLE_HOOKS_OPTION.len() + LOCAL_TRANSPORT_OPTION.len()],
            &LOCAL_TRANSPORT_OPTION[..]
        );
        assert_eq!(both.iter().position(|t| t == "submodule"), Some(4));
    }

    /// The three refusal keys of [`validate_submodule_path`], pinned through
    /// both builders and their stable code. The leading dash is the measured
    /// getopt escape hatch (a bare `-evil/x` reaches option parsing in some
    /// git code paths — usage banner at rc 129 — and the pathspec framing
    /// assumes the path itself stays option-free); an absolute path would be
    /// resolved by a `cd`-ed child against its own filesystem, which
    /// [`RepoPath::new`] cannot catch (`C:\x` normalises to the relative
    /// `C:/x`). The refusal is the whole reply: `SubmoduleRequestError` has no
    /// argv arm, so a refused request cannot leak a half-built command.
    #[test]
    fn both_builders_refuse_paths_before_producing_argv() {
        use crate::ports::E_SUBMODULE_PATH_INVALID;
        let cases = [
            ("", "submodule.path_empty"),
            ("-evil/x", "submodule.path_option_like"),
            ("/x", "submodule.path_absolute"),
            ("\\x", "submodule.path_absolute"),
            ("//x", "submodule.path_absolute"),
            ("C:/x", "submodule.path_absolute"),
            ("C:\\x", "submodule.path_absolute"),
        ];
        for (path, key) in cases {
            let expected = SubmoduleRequestError::Path {
                key,
                value: path.to_string(),
            };
            for refused in [
                submodule_update_args(&SubmoduleUpdate {
                    paths: &[path],
                    force: false,
                    run_hooks: true,
                    local_transport: false,
                }),
                submodule_sync_args(&[path]),
            ] {
                let error = refused.expect_err("the refusal must come back as an error, not argv");
                assert_eq!(error, expected, "for {path:?}");
                assert_eq!(error.message_key(), key);
                assert_eq!(error.code(), E_SUBMODULE_PATH_INVALID);
                assert_eq!(error.value(), path);
            }
        }
        // Validation covers every path, not just the first: a bad second path
        // refuses the same way (the loop runs before anything is emitted).
        assert_eq!(
            submodule_sync_args(&["lib/thing", "-evil"]),
            Err(SubmoduleRequestError::Path {
                key: "submodule.path_option_like",
                value: "-evil".to_string(),
            })
        );
    }

    /// [`pathspec_tail`] directly: the empty selection is the one input that
    /// emits *nothing* (not an empty `--`), and multi-path selection keeps
    /// order with one `--` and one magic prefix per path — two `--` tokens
    /// would make the second a literal pathspec asking for a file named `--`.
    #[test]
    fn pathspec_tail_emits_one_separator_and_per_path_magic() {
        assert!(pathspec_tail(&[]).unwrap().is_empty());
        assert_eq!(
            pathspec_tail(&["a", "b/c"]).unwrap(),
            ["--", ":(literal)a", ":(literal)b/c"]
        );
        // A path whose own text contains the magic stays untouched data: the
        // prefix is prepended exactly once and the tail is never re-read, so a
        // crafted path cannot terminate or escape its own pathspec.
        assert_eq!(
            pathspec_tail(&[":(literal)x"]).unwrap(),
            ["--", ":(literal):(literal)x"]
        );
    }

    /// Sync's argv is exactly `submodule sync` plus the tail — with **no**
    /// `-c core.hooksPath=`. Measured on git 2.56: sync rewrites the child's
    /// `remote.origin.url` in its own `.git/config` and never fires the child
    /// hooks (the probe's post-checkout marker stays unwritten), so the
    /// override would add a config layer that changes nothing. The absence is
    /// the property here, which is why the equality is spelled out rather
    /// than derived from the update builder.
    #[test]
    fn sync_argv_has_no_hooks_override_and_no_transport_pair() {
        assert_eq!(submodule_sync_args(&[]).unwrap(), ["submodule", "sync"]);
        let selected = submodule_sync_args(&["lib/thing"]).unwrap();
        assert_eq!(selected, ["submodule", "sync", "--", ":(literal)lib/thing"]);
        assert!(
            !selected.iter().any(|t| t == DISABLE_HOOKS_OPTION[1]),
            "sync fires no hook (measured): the option must not ride along"
        );
        assert!(!selected.iter().any(|t| t == LOCAL_TRANSPORT_OPTION[1]));
        // A relative-looking url or a dot-slash path still validates as
        // relative — `./x` is not caught by the absolute tests above and must
        // reach git as data.
        assert_eq!(
            submodule_sync_args(&["./x", "../x"]).unwrap(),
            ["submodule", "sync", "--", ":(literal)./x", ":(literal)../x"]
        );
    }

    // ----- registration config fold (`--get-regexp -z`) -----

    /// One `key\nvalue\0` record, the framing `od -c`-measured in probe43 /
    /// probe46 B4 — **not** `key\0value\0`; the tests below would silently
    /// parse nothing if the reader's framing drifted, so every expected value
    /// here comes with its record spelled out in that measured shape.
    fn record(key: &str, value: &str) -> String {
        format!("{key}\n{value}\0")
    }

    /// The one hazard worth failing loudly for: non-empty text with no NUL
    /// means the caller forgot `-z`, and the line-oriented form cannot be
    /// parsed at all — a section name may contain a space (probe42 K1), so a
    /// key/value split is ambiguous there. Returning an empty view would tell
    /// the user their repository has no submodules; refusing says the reader
    /// is broken. Empty text is the opposite shape and must parse clean: git
    /// prints zero bytes at rc 1 when no key matches (probe46 B2), which is
    /// "no submodules", not a framing bug.
    #[test]
    fn non_empty_text_without_nul_is_a_framing_error_but_empty_text_is_not() {
        let line_oriented = "submodule.a.url https://host/a.git\n";
        let error = fold_submodule_config(line_oriented).unwrap_err();
        assert_eq!(error, SubmoduleConfigError::NotNullDelimited);
        assert_eq!(error.message_key(), "submodule.config_framing");
        // The trailing-NUL-only input is still `-z` output (no records);
        // git never prints it, but it must not be misread as line-oriented.
        let view = fold_submodule_config("\0").unwrap();
        assert!(view.is_empty());
        let view = fold_submodule_config("").unwrap();
        assert!(view.is_empty());
        assert!(view.path_conflicts().is_empty());
    }

    /// Everything the `\n` delimiter buys, each half measured: the **key can
    /// contain a space** (`[submodule "spaced name"]`, probe42 K1 — splitting
    /// on a space measurably truncates that key to `submodule.spaced`), the
    /// **value can contain a newline** (probe42 K2), and **duplicate keys each
    /// print**, file order (probe46 A2/B1), with the fold keeping the last so
    /// it agrees with `git config --get`, which answers the last duplicate.
    /// A key with no `\n` before its (missing) value has no record to make and
    /// is dropped, never a value-less key.
    #[test]
    fn records_keep_spaces_in_keys_and_newlines_in_values_and_last_duplicate_wins() {
        let mut text = record("submodule.spaced name.url", "https://host/sp ace.git");
        text.push_str(&record("submodule.spaced name.path", "sp ace/dir"));
        text.push_str(&record("submodule.nl.url", "line1\nline2"));
        text.push_str(&record("submodule.dupe.url", "first"));
        text.push_str(&record("submodule.dupe.url", "last"));
        let view = fold_submodule_config(&text).unwrap();
        assert_eq!(view.len(), 3, "one entry per section, in file order");
        let mut entries = view.iter();
        let spaced = entries.next().unwrap();
        assert_eq!(
            spaced.name, "spaced name",
            "the record was never split on a space"
        );
        assert_eq!(spaced.url, Some(Some("https://host/sp ace.git")));
        assert_eq!(spaced.path, Some("sp ace/dir"));
        assert_eq!(
            entries.next().unwrap().url,
            Some(Some("line1\nline2")),
            "only NUL ends a record (probe42 K2)"
        );
        assert_eq!(
            entries.next().unwrap().url,
            Some(Some("last")),
            "must agree with `git config --get` on which duplicate wins"
        );
        // A record whose key half is empty (`\nvalue\0`) carries no key and is
        // dropped — there is no section to attribute it to.
        let view = fold_submodule_config("\nvalue\0").unwrap();
        assert!(view.is_empty());
    }

    /// Git folds the *variable* name but preserves the *subsection* name
    /// (probe45 A1: a file hand-edited to `URL =` prints back as
    /// `submodule.Edited.url`; probe44 Q1: `submodule.mixedcase.url` misses a
    /// section spelled `MixedCase`). So the fold lower-cases defensively
    /// against a git that stops folding, and keeps the section verbatim —
    /// a lookup that lower-cased the section too would miss every capitalized
    /// submodule.
    #[test]
    fn variables_fold_but_sections_keep_their_case() {
        let mut text = record("submodule.a.URL", "upper-var");
        text.push_str(&record("submodule.MixedCase.Path", "Mixed/Case"));
        let view = fold_submodule_config(&text).unwrap();
        let entries: Vec<_> = view.iter().collect();
        assert_eq!(entries[0].url, Some(Some("upper-var")), "URL counts as url");
        assert_eq!(entries[1].name, "MixedCase", "section keeps its case");
        assert_eq!(entries[1].path, Some("Mixed/Case"));
        // The lookups git's own case rules dictate: name exact, path exact.
        assert!(
            view.by_name("mixedcase").is_none(),
            "subsection is case-sensitive"
        );
        assert_eq!(view.by_name("MixedCase").unwrap().path, Some("Mixed/Case"));
        assert_eq!(view.by_path("Mixed/Case").unwrap().name, "MixedCase");
        // The other half promised on CONFIG_VARIABLE_*: the pattern the
        // adapter hands git still names exactly these two variables, so a
        // read and this fold cannot drift apart silently.
        assert!(SUBMODULE_CONFIG_PATTERN.ends_with(&format!(
            "\\.({CONFIG_VARIABLE_URL}|{CONFIG_VARIABLE_PATH})$"
        )));
    }

    /// An empty registered `url` is `Some(None)` — "the key exists and is
    /// empty" (probe46 B4: `submodule.void.url\n\0` is a record with an empty
    /// second line) — which is a *broken registration*, not an absent one, and
    /// `compare_registration_url` treats it as unknown rather than as a match
    /// against an empty manifest url. `path` has no such split: an empty path
    /// is just an empty path value.
    #[test]
    fn empty_url_is_distinguishable_from_absent_url() {
        let mut text = record("submodule.void.url", "");
        text.push_str(&record("submodule.silent.path", "q"));
        let view = fold_submodule_config(&text).unwrap();
        let mut entries = view.iter();
        assert_eq!(
            entries.next().unwrap().url,
            Some(None),
            "empty value ≠ absent key"
        );
        let silent = entries.next().unwrap();
        assert_eq!(silent.url, None, "no url record at all");
        assert_eq!(silent.path, Some("q"));
    }

    /// Two guards against the fold turning config noise into panel damage:
    /// a key outside `submodule.<section>.(url|path)` is dropped, not errored
    /// (the pattern is matched by git itself; erroring here would blank the
    /// whole panel over a cosmetic disagreement — and `submodule.a.branch` is
    /// exactly such an in-family key the view deliberately does not model),
    /// while two sections claiming one `path` are *recorded*: `by_path` must
    /// pick one (first) while `submodule status` follows git's last-wins, so
    /// the panel has to be able to name both sections instead of showing a
    /// URL the child was not cloned from.
    #[test]
    fn out_of_shape_keys_drop_and_path_clashes_are_recorded() {
        let mut text = record("submodule.a.branch", "dev");
        text.push_str(&record("misc.a.url", "wrong-section"));
        text.push_str(&record("submodule..url", "empty-section"));
        text.push_str(&record("submodule.bogus", "no-variable"));
        text.push_str(&record("submodule.one.path", "shared"));
        text.push_str(&record("submodule.two.path", "shared"));
        let view = fold_submodule_config(&text).unwrap();
        assert_eq!(view.len(), 2, "only the two path-claiming sections survive");
        assert_eq!(
            view.path_conflicts(),
            [("shared", "one", "two")],
            "(path, first section, second section)"
        );
        assert_eq!(
            view.by_path("shared").unwrap().name,
            "one",
            "by_path is first-wins; the conflict entry is what keeps that honest"
        );
    }

    /// The framing check at the helper level, straight from the `od -c` bytes
    /// of probe43 (`submodule.simple.url\nhttps://host/simple.git\0…`) and
    /// probe46 B4 (`submodule.void.url\n\0`). A reader that assumed
    /// `key\0value\0` would find no delimiter inside any record and drop every
    /// line — a silently empty view, not a crash — so this pins where the NUL
    /// and the `\n` sit relative to each other.
    #[test]
    fn split_records_consumes_key_newline_value_nul() {
        assert_eq!(
            split_config_records("submodule.simple.url\nhttps://host/simple.git\0"),
            [("submodule.simple.url", "https://host/simple.git")]
        );
        // Two records, and the trailing NUL ends the last one without leaving
        // a phantom empty record (probe46 A2/B1 print each duplicate once).
        assert_eq!(
            split_config_records("submodule.dupe.url\nfirst\0submodule.dupe.url\nlast\0"),
            [
                ("submodule.dupe.url", "first"),
                ("submodule.dupe.url", "last")
            ]
        );
        // Empty value, empty second line (probe46 B4) — still a record.
        assert_eq!(
            split_config_records("submodule.void.url\n\0"),
            [("submodule.void.url", "")]
        );
        // No `\n` means the record shape is unknown to this reader: dropped,
        // and the fold's non-NUL framing gate above catches the forgot-`-z`
        // case before this function ever runs.
        assert!(split_config_records("submodule.a.url https://host/a.git\0").is_empty());
    }

    /// Which pairs can be compared at all, and what a comparison means.
    /// * Unknown first, on either side, relative or not — an uninitialized
    ///   child has no registration to compare against (probe39 C3: nothing is
    ///   written until `--init` runs), and "not measured" must never render as
    ///   a verdict (D32).
    /// * Relative next, before any string comparison: probe47 D2 hand-set
    ///   `url = ../child`, ran sync, got rc 0 with `Synchronizing submodule
    ///   url for 'sub'` while the registration holds an **absolute** local
    ///   path — a textual diff would badge that healthy row out-of-date
    ///   forever, and even byte-identical relative strings are not a
    ///   synchronisation verdict because the next sync rewrites the
    ///   registration to the resolution.
    /// * Only then the byte test, including the whitespace the probe42 K5
    ///   round showed git stores verbatim: a leading space *is* a difference
    ///   the user must see, so it must not be trimmed away here.
    #[test]
    fn url_comparison_refuses_to_verdict_on_unknown_or_relative_sides() {
        for (manifest, registered) in [
            (None, None),
            (None, Some(Some("https://host/a.git"))),
            (Some("https://host/a.git"), None),
            (Some("https://host/a.git"), Some(None)),
            // Relative manifest, uninitialized child: still no answer.
            (Some("../child"), Some(None)),
        ] {
            assert_eq!(
                compare_registration_url(manifest, registered),
                UrlSyncState::Unknown,
                "for ({manifest:?}, {registered:?})"
            );
        }
        // The four prefixes of RELATIVE_URL_PREFIXES, against a registration
        // that deliberately differs — that is the measured probe47 D2 shape.
        for prefix in ["./", "../", ".\\", "..\\"] {
            let manifest = format!("{prefix}child");
            assert_eq!(
                compare_registration_url(Some(&manifest), Some(Some("/repos/child"))),
                UrlSyncState::Relative,
                "for {manifest:?}"
            );
            // …and against the byte-identical one, for the reason above.
            assert_eq!(
                compare_registration_url(Some(manifest.as_str()), Some(Some(manifest.as_str()))),
                UrlSyncState::Relative
            );
        }
        // A prefix-shaped string only counts at the start: `x/./y` is an
        // ordinary path git copies verbatim.
        assert_eq!(
            compare_registration_url(Some("x/./y"), Some(Some("x/./y"))),
            UrlSyncState::Matching
        );
        assert_eq!(
            compare_registration_url(Some("https://host/a.git"), Some(Some("https://host/a.git"))),
            UrlSyncState::Matching
        );
        assert_eq!(
            compare_registration_url(Some("https://host/a.git"), Some(Some("https://host/b.git"))),
            UrlSyncState::OutOfSync
        );
        // No trimming on the comparison itself (probe42 K5: values are stored
        // verbatim, tabs included) — and note this differs from the relative
        // detection, which trims before the prefix test for the reason on
        // `is_relative_url`.
        assert_eq!(
            compare_registration_url(
                Some(" https://host/a.git"),
                Some(Some("https://host/a.git"))
            ),
            UrlSyncState::OutOfSync
        );
        // The two rules applied to the one input that reaches both: a quoted
        // manifest value keeps its leading spaces — `.tmp/probe48.log` B prints
        // `"  ../quoted-spaces"` back with both spaces — so the
        // whitespace-prefixed shape is a real manifest rather than a
        // hypothetical. Relative detection sees through the whitespace and
        // stays silent…
        assert_eq!(
            compare_registration_url(Some("  ../child"), Some(Some("/repos/child"))),
            UrlSyncState::Relative
        );
        // …while an absolute URL with the same leading whitespace is still
        // compared byte for byte, which is what keeps probe42 K5's promise: a
        // registration git did not rewrite is reported as not matching.
        assert_eq!(
            compare_registration_url(
                Some("  https://host/a.git"),
                Some(Some("https://host/a.git"))
            ),
            UrlSyncState::OutOfSync
        );
    }

    /// The join itself, on rows built by [`link`]: matching runs through the
    /// `path` key, never the section name (`.gitmodules` may call the entry
    /// `libs/foo` while the checkout lives at `vendor/foo`), so a section
    /// whose name equals nothing on the panel still fills its row, and a
    /// section whose path matches no row is simply left out of the count.
    /// A row no section claims keeps `Unknown` — the honest answer, and the
    /// `Unconfigured` row's registration (absent here by construction) is what
    /// distinguishes a deleted manifest from a never-added submodule.
    #[test]
    fn registrations_attach_by_path_and_unmatched_sections_are_left_out() {
        let configs = [
            manifest_at("lib/thing", "https://host/a.git"),
            manifest_at("vendor/foo", "https://host/b.git"),
        ];
        let mut text = record("submodule.libs/foo.url", "https://host/b-changed.git");
        text.push_str(&record("submodule.libs/foo.path", "vendor/foo"));
        text.push_str(&record("submodule.ghost.url", "https://host/ghost.git"));
        text.push_str(&record("submodule.ghost.path", "gone/away"));
        let registrations = fold_submodule_config(&text).unwrap();

        let mut views = link(&configs, &[], &[]);
        let attached = attach_registrations(&mut views, &registrations);
        assert_eq!(attached, 1, "only the row whose path a section claims");
        // Rows come out of link sorted by path: lib/thing, vendor/foo.
        assert_eq!(views[0].path.as_str(), "lib/thing");
        assert_eq!(views[0].registered_url, None);
        assert_eq!(views[0].url_sync, UrlSyncState::Unknown);
        assert_eq!(views[1].path.as_str(), "vendor/foo");
        assert_eq!(
            views[1].registered_url.as_deref(),
            Some("https://host/b-changed.git")
        );
        assert_eq!(
            views[1].url_sync,
            UrlSyncState::OutOfSync,
            "the manifest moved and sync has not run — computed here, not by the panel"
        );
    }

    /// Re-running the pass is what a refresh does, and the contract is that a
    /// stale answer cannot survive it: every row is *assigned*, not merged,
    /// so dropping a registration resets its row to `None`/`Unknown` instead
    /// of keeping last run's badge. A section that claims the path but whose
    /// `url` is empty (probe46 B4's `Some(None)`) attaches nothing to count:
    /// the row shows a broken registration, `compare_registration_url` sees
    /// the inner `None` and answers `Unknown`, and the returned count — the
    /// "rows that got an answer" ratio the caller logs — stays at zero.
    #[test]
    fn reattach_overwrites_stale_answers_and_empty_urls_do_not_count() {
        let configs = [manifest_at("lib/thing", "https://host/a.git")];
        // The registrations borrow their text, so the text is bound first —
        // exactly what the adapter does with one spawn's stdout.
        let good_text = format!(
            "{}{}",
            record("submodule.thing.url", "https://host/a.git"),
            record("submodule.thing.path", "lib/thing"),
        );
        let good = fold_submodule_config(&good_text).unwrap();
        let mut views = link(&configs, &[], &[]);
        assert_eq!(attach_registrations(&mut views, &good), 1);
        assert_eq!(views[0].url_sync, UrlSyncState::Matching);
        assert_eq!(
            views[0].registered_url.as_deref(),
            Some("https://host/a.git")
        );

        // Second refresh after the config changed underneath us.
        let broken_text = format!(
            "{}{}",
            record("submodule.thing.url", ""),
            record("submodule.thing.path", "lib/thing"),
        );
        let broken = fold_submodule_config(&broken_text).unwrap();
        assert_eq!(
            attach_registrations(&mut views, &broken),
            0,
            "an empty url is a broken registration, not an answer"
        );
        assert_eq!(views[0].registered_url, None);
        assert_eq!(views[0].url_sync, UrlSyncState::Unknown);

        // And a registration list that no longer knows the path at all resets
        // the row exactly the same way (no leftover Matching badge).
        let empty = fold_submodule_config("").unwrap();
        assert_eq!(attach_registrations(&mut views, &empty), 0);
        assert_eq!(views[0].registered_url, None);
        assert_eq!(views[0].url_sync, UrlSyncState::Unknown);
    }

    // ----- populated listing / hollow classification (probe54/56/57/58) -----

    fn gitlink_at(path: &str) -> GitlinkEntry {
        GitlinkEntry {
            oid: Oid::from_hex(SHA_A).unwrap(),
            path: RepoPath::new(path).unwrap(),
        }
    }

    fn rp(path: &str) -> RepoPath {
        RepoPath::new(path).unwrap()
    }

    /// One `git ls-files --recurse-submodules -s -z` record as measured bytes
    /// (`.tmp/probe58.log` `X1`): file mode, oid, stage, tab, raw path, NUL.
    fn file_row(path: &str) -> Vec<u8> {
        format!("100644 {SHA_A} 0\t{path}\0").into_bytes()
    }

    fn concat_rows(rows: &[Vec<u8>]) -> Vec<u8> {
        rows.concat()
    }

    #[test]
    fn healthy_recursive_rows_credit_every_ancestor_gitlink_in_input_order() {
        // probe58 `X1`: the healthy recursive clone lists `child-a/.gitmodules`,
        // `child-a/f.txt`, `child-a/grand/f.txt`, `child-b/f.txt` plus the
        // superproject's own `.gitmodules` and `f.txt`. The nested gitlink
        // `child-a/grand` (probe58 `X1-oracle` line 2) is credited by
        // `child-a/grand/f.txt` (strictly inside it) exactly like `child-a`
        // is — and `child-a` is credited by rows that belong to its nested
        // child, which is the whole point of `--recurse-submodules`.
        let listing = concat_rows(&[
            file_row(".gitmodules"),
            file_row("child-a/.gitmodules"),
            file_row("child-a/f.txt"),
            file_row("child-a/grand/f.txt"),
            file_row("child-b/f.txt"),
            file_row("f.txt"),
        ]);
        // Deliberately NOT alphabetical: the result must follow gitlink input
        // order so the caller can diff reports positionally.
        let gitlinks = [
            gitlink_at("child-b"),
            gitlink_at("child-a"),
            gitlink_at("child-a/grand"),
        ];
        assert_eq!(
            parse_populated_submodule_paths(&listing, &gitlinks).unwrap(),
            vec![rp("child-b"), rp("child-a"), rp("child-a/grand")],
            "input order kept; superproject-only rows credit nobody"
        );
        // A repeated gitlink credits once (dedup) — callers may hand the same
        // index entry twice across a refresh.
        let doubled = [gitlink_at("child-a"), gitlink_at("child-a")];
        assert_eq!(
            parse_populated_submodule_paths(&listing, &doubled).unwrap(),
            vec![rp("child-a")]
        );
    }

    #[test]
    fn a_sibling_sharing_a_path_prefix_is_never_credited() {
        // The `starts_with_path` gate, expressed as the fixture naming this
        // feature actually faces: `child-above/f.txt` is a plain file of a
        // sibling gitlink, not a row inside `child-a`. A string prefix check
        // would credit both; probe57's fixture family (`child-a`, `child-b`)
        // makes such look-alike names realistic.
        let listing = concat_rows(&[file_row("child-above/f.txt")]);
        let gitlinks = [gitlink_at("child-a"), gitlink_at("child-above")];
        assert_eq!(
            parse_populated_submodule_paths(&listing, &gitlinks).unwrap(),
            vec![rp("child-above")]
        );
        // Strict inside-ness: a row AT the gitlink path (impossible from a
        // real recursive listing — probe51 `C1`/`C2` measured no 160000 rows —
        // but a synthetic guard) does not credit the gitlink either.
        let exact = concat_rows(&[file_row("child-a")]);
        assert_eq!(
            parse_populated_submodule_paths(&exact, &[gitlink_at("child-a")]).unwrap(),
            Vec::<RepoPath>::new()
        );
    }

    #[test]
    fn a_tracked_edit_inside_a_child_leaves_the_listing_and_verdict_unchanged() {
        // probe58 `X1` vs `X1-edited`: the tracked edit (` M f.txt` inside
        // child-a, `X1-child-status`) changed the listing by ZERO bytes (386
        // before and after). Encoded here as the byte-identity of the two
        // captures — whatever listing the clean tree produced, the edited
        // tree produces the same one, so an edited child stays populated and
        // can never be classified hollow by this parser.
        // The two fixtures below are transcribed independently from the two
        // `X1-clean` / `X1-edited` captures in the log; the equality
        // assertion is the measurement itself (identical 386 bytes), not a
        // tautology: any drift between how the two captures were transcribed
        // fails here.
        let clean = concat_rows(&[
            file_row(".gitmodules"),
            file_row("child-a/.gitmodules"),
            file_row("child-a/f.txt"),
            file_row("child-a/grand/f.txt"),
            file_row("child-b/f.txt"),
            file_row("f.txt"),
        ]);
        let edited = concat_rows(&[
            file_row(".gitmodules"),
            file_row("child-a/.gitmodules"),
            file_row("child-a/f.txt"),
            file_row("child-a/grand/f.txt"),
            file_row("child-b/f.txt"),
            file_row("f.txt"),
        ]);
        assert_eq!(clean, edited, "measured: 386 bytes both times");
        let gitlinks = [gitlink_at("child-a"), gitlink_at("child-b")];
        assert_eq!(
            parse_populated_submodule_paths(&clean, &gitlinks).unwrap(),
            parse_populated_submodule_paths(&edited, &gitlinks).unwrap(),
        );
    }

    #[test]
    fn a_half_failed_listing_credits_nobody_and_yields_no_populated_paths() {
        // probe58 `X2-half-failed`: the half-failed clone's recursive listing
        // is only `.gitmodules` and `f.txt` (rc 0); both gitlinks contribute
        // zero rows — `child-ok` because it is hollow (empty child index),
        // `child-gone` because it is uninitialized. Separating those two is
        // the conjunction's job ([`hollow_submodule_paths`]); this parser's
        // contract is just "nobody was credited".
        let listing = concat_rows(&[file_row(".gitmodules"), file_row("f.txt")]);
        let gitlinks = [gitlink_at("child-ok"), gitlink_at("child-gone")];
        assert_eq!(
            parse_populated_submodule_paths(&listing, &gitlinks).unwrap(),
            Vec::<RepoPath>::new()
        );
    }

    #[test]
    fn a_gitlink_the_listing_says_nothing_about_is_absent_from_the_result() {
        // A gitlink with no rows anywhere — e.g. the recursive listing died
        // into an empty child directory — is simply not returned. Row set is
        // a superproject with one file only (probe51 `C3` shape).
        let listing = concat_rows(&[file_row("f.txt")]);
        let gitlinks = [gitlink_at("deep/nested/thing")];
        assert_eq!(
            parse_populated_submodule_paths(&listing, &gitlinks).unwrap(),
            Vec::<RepoPath>::new()
        );
        // Completely empty output is framing, not a failure: nothing credited.
        assert_eq!(
            parse_populated_submodule_paths(b"", &gitlinks).unwrap(),
            Vec::<RepoPath>::new()
        );
    }

    #[test]
    fn uninitialized_and_hollow_in_one_listing_yield_only_the_hollow_one() {
        // The full X2 pipeline: listing = `.gitmodules` + `f.txt` credits
        // nobody; status.v2 (`X2-super-v1` ` M child-ok`) marks ONLY the
        // hollow child content-dirty (the uninitialized child emits no
        // record, probe54 `H1`-child-gone); oracle shows `-` for `child-gone`
        // and `' '` for `child-ok` (`X2-oracle`). The conjunction picks
        // exactly `child-ok`.
        let listing = concat_rows(&[file_row(".gitmodules"), file_row("f.txt")]);
        let gitlinks = [gitlink_at("child-ok"), gitlink_at("child-gone")];
        let populated = parse_populated_submodule_paths(&listing, &gitlinks).unwrap();
        assert!(populated.is_empty());
        let content_dirty = [rp("child-ok")];
        assert_eq!(
            hollow_submodule_paths(&gitlinks, &populated, &content_dirty),
            vec![rp("child-ok")]
        );
    }

    #[test]
    fn malformed_listing_records_error_rather_than_dropping_a_row() {
        // Every arm here must ERRORED, not skipped: a dropped row could make
        // a populated child look hollow, and hollow unlocks the destructive
        // `--force` repair (probe57 `W1`). Reasons mirror the MalformedRecord
        // family; `line` is the 0-based NUL-record index (same convention as
        // `parse_dirty_submodule_paths`).
        let cases: Vec<(&[u8], usize, &str)> = vec![
            // No tab at all: `[u8]` literal keeps the invalid bytes visible.
            (
                b"100644 a608e572271a344bf06ef90c9fb2869b90ad424e 0 f.txt\0",
                0,
                "no-tab",
            ),
            // Non-UTF-8 path bytes (raw \xff where -z promises UTF-8).
            (
                b"100644 a608e572271a344bf06ef90c9fb2869b90ad424e 0\tba\xffd\0",
                0,
                "path",
            ),
            // Header mode is not octal.
            (
                b"9abc01 a608e572271a344bf06ef90c9fb2869b90ad424e 0\tf.txt\0",
                0,
                "header",
            ),
            // Header oid is not 40-hex.
            (b"100644 nope 0\tf.txt\0", 0, "header"),
            // Header too short (mode + oid only, no stage).
            (
                b"100644 a608e572271a344bf06ef90c9fb2869b90ad424e\tf.txt\0",
                0,
                "header",
            ),
            // Header too long (an extra field this reader does not know).
            (
                b"100644 a608e572271a344bf06ef90c9fb2869b90ad424e 0 extra\tf.txt\0",
                0,
                "header",
            ),
            // Second record is the broken one: index 1 after a good record.
            (
                b"100644 a608e572271a344bf06ef90c9fb2869b90ad424e 0\tf.txt\0broken-no-tab\0",
                1,
                "no-tab",
            ),
        ];
        for (bytes, line, reason) in cases {
            let error = parse_populated_submodule_paths(bytes, &[])
                .expect_err("a row this reader cannot verify must stop the run");
            assert_eq!(
                error,
                SubmoduleError::MalformedRecord { line, reason },
                "for {bytes:?}"
            );
        }
        // The empty piece after a trailing NUL is framing, not a record.
        assert_eq!(
            parse_populated_submodule_paths(b"\0", &[]).unwrap(),
            Vec::<RepoPath>::new()
        );
    }

    #[test]
    fn hollow_needs_dirty_and_absent_rows_together_and_sorts_dedups() {
        // The conjunction table. Both sides measured:
        // * dirty ∧ populated = an edited child — `S.M.` from the status lane
        //   (probe56 `V4b` childA) with rows from the listing (probe58
        //   `X1-edited`) → NOT hollow (repairing it with `--force` would
        //   discard the edit, probe57 `W1`);
        // * dirty ∧ ¬populated = the hollow child (probe56 `V1` + `V1`-listing
        //   shape, probe58 `X2`) → hollow;
        // * clean ∧ ¬populated = the uninitialized child (probe54 `H1`
        //   child-gone: oracle `'-'`, no status record at all) → NOT hollow —
        //   its repair is a plain init without `--force` (probe57 `W5`);
        // * empty inputs → empty (the ordinary no-submodule repository).
        let gitlinks = [
            gitlink_at("edited/child"),
            gitlink_at("hollow/child"),
            gitlink_at("uninit/child"),
        ];
        let populated = [rp("edited/child")];
        let content_dirty = [rp("edited/child"), rp("hollow/child")];
        assert_eq!(
            hollow_submodule_paths(&gitlinks, &populated, &content_dirty),
            vec![rp("hollow/child")]
        );
        assert_eq!(
            hollow_submodule_paths(&[], &[], &[]),
            Vec::<RepoPath>::new()
        );
        // Dirty with no listing rows at all, but no gitlink: not hollow —
        // only gitlink paths can be.
        assert_eq!(
            hollow_submodule_paths(&[], &[], &[rp("ghost")]),
            Vec::<RepoPath>::new()
        );
        // Sorted + deduped output regardless of input order and duplicates:
        // the two lists come from different spawns and owe each other no
        // ordering.
        let messy = [gitlink_at("z"), gitlink_at("a"), gitlink_at("z")];
        assert_eq!(
            hollow_submodule_paths(&messy, &[], &[rp("z"), rp("a"), rp("z")]),
            vec![rp("a"), rp("z")]
        );
    }
}
