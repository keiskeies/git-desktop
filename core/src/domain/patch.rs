//! Unified patch generation (DESIGN.md 2.14.3). Reuses the viewer's diff engine
//! so `git apply` can consume the exact hunks shown in the UI.

use super::diff::{FileDiff, LineStatus, WhitespaceStrategy, DEFAULT_CONTEXT};

/// The index entry shapes git's own format defines for a file, plus the one
/// case the engine cannot settle. Source of the constants: git's index format
/// documentation (`Documentation/technical/index-format.txt`, "Mode, 6 bits":
/// `0100644` normal file, `0100755` executable file, `0120000` symbolic link;
/// the same vocabulary is repeated in `fast-import.txt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexMode {
    /// `100644` — regular, non-executable file.
    Regular,
    /// `100755` — regular file with the executable bit.
    Executable,
    /// `120000` — symbolic link (the blob holds the link target).
    Symlink,
    /// The mode could not be determined. Rendering falls back to `100644`
    /// (see [`IndexMode::octal`]).
    Unknown,
}

impl IndexMode {
    /// Render the mode as git's octal string, the spelling `new file mode` /
    /// `deleted file mode` header lines demand.
    ///
    /// `Unknown` renders `100644` because that is the non-corrupting side:
    /// a `new file mode` line is *mandatory* for an addition (`git apply
    /// --cached` refuses the section without it), so some value must be
    /// emitted, and inventing `100755` or `120000` would fabricate an
    /// exec bit or a file-type change that was never observed. `100644` is
    /// git's own default for a plain file (`git add` records it whenever
    /// neither the symlink nor the exec rule fires), so the worst case is
    /// the pre-fix behavior — a dropped exec bit on the add side, and on
    /// the delete side git ignores the line entirely (only
    /// `warning: <path> has type X, expected Y`, measured in
    /// `.tmp/mode107/case107.log`).
    pub fn octal(self) -> &'static str {
        match self {
            IndexMode::Regular => "100644",
            IndexMode::Executable => "100755",
            IndexMode::Symlink => "120000",
            IndexMode::Unknown => "100644",
        }
    }

    /// The mode `git add` would record for the worktree entry at `rel`.
    ///
    /// Measured on git 2.56.0.windows.2 (`.tmp/mode107/case107.log` and the
    /// m3–m5 probe repos): a worktree symlink becomes `120000` regardless of
    /// `core.symlinks` — even an explicit `-c core.symlinks=false` records
    /// the link — so the rule needs no config read. The exec bit is only
    /// consultable where the filesystem has one: `chmod +x` + `git add` on
    /// Windows records `100644` even with `core.filemode` forced true, so a
    /// non-unix platform truthfully reports "not executable" — exactly what
    /// git itself would record there.
    pub fn from_worktree_file(work_dir: &std::path::Path, rel: &str) -> IndexMode {
        let Ok(meta) = std::fs::symlink_metadata(work_dir.join(rel)) else {
            return IndexMode::Unknown;
        };
        if meta.file_type().is_symlink() {
            return IndexMode::Symlink;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 != 0 {
                return IndexMode::Executable;
            }
        }
        IndexMode::Regular
    }
}

/// Builds a single-file `git apply`-compatible patch. `old`/`new` are the full
/// blobs; absent sides must be passed as an empty slice with `old_exists=false`
/// / `new_exists=false` so `/dev/null` headers and new-file mode lines are right.
/// `old_mode`/`new_mode` describe the *file* on each side: a known mode
/// difference on a modification section emits git's `old mode`/`new mode`
/// header pair (and, when the content is identical, a mode-only patch), while
/// the add/delete headers carry the mode in their mandatory
/// `new file mode`/`deleted file mode` line. An equal or unknown pair emits no
/// change line, so git apply keeps the index entry's mode untouched. Pass
/// [`IndexMode::Unknown`] when the mode was not determined.
pub fn file_patch(
    path: &str,
    old: &[u8],
    new: &[u8],
    old_mode: IndexMode,
    new_mode: IndexMode,
    old_exists: bool,
    new_exists: bool,
    strategy: WhitespaceStrategy,
) -> String {
    let diff = FileDiff::compute(old, new, strategy, DEFAULT_CONTEXT);
    if diff.is_empty() {
        if old == new {
            if old_exists && new_exists && mode_change(old_mode, new_mode).is_some() {
                // Pure mode change: identical bytes, two known different modes.
                // git apply accepts a mode-line section with zero hunks
                // (measured: `.tmp/mode-wt2/probe3.log` L7 — `apply --cached
                // --check` and `apply --cached` both rc 0 and the index entry
                // moves 100644 → 100755), so the header alone is the patch.
                return patch_header(path, old_mode, new_mode, old_exists, new_exists);
            }
            return String::new();
        }
        // Content is identical line-by-line but differs at EOF (the last line's
        // trailing newline). The line-based engine cannot express that, so emit
        // a full replacement hunk, which git apply accepts.
        return whole_file_patch(path, old, new, old_mode, new_mode, old_exists, new_exists);
    }
    let mut out = patch_header(path, old_mode, new_mode, old_exists, new_exists);
    out.push_str(&hunk_body(&diff, old, new));
    out
}

/// Render one computed [`FileDiff`] as unified-diff hunk text: the `@@` line
/// plus every body line, carrying the `\ No newline at end of file` marker
/// after the last line each side contributes when that side's blob lacks the
/// trailing newline (git's marker attaches to the final old-side line of a
/// `-`/context run and independently to the final `+`/context run, so a
/// context line that ends *both* runs takes one marker, not two).
///
/// Extracted from [`file_patch`] because [`rename_patch`] renders the exact
/// same body between a rename header pair: a rename section's hunks must be
/// byte-identical to a modification section's, and a second copy of this loop
/// would be a second place to keep the marker rule correct.
fn hunk_body(diff: &FileDiff, old: &[u8], new: &[u8]) -> String {
    let mut out = String::new();
    let old_tail_newline = old.is_empty() || old.ends_with(b"\n");
    let new_tail_newline = new.is_empty() || new.ends_with(b"\n");
    for hunk in &diff.hunks {
        out.push_str(&hunk.to_string());
        out.push('\n');
        let last_old = hunk
            .lines
            .iter()
            .rposition(|line| matches!(line.status, LineStatus::Context | LineStatus::Removed));
        let last_new = hunk
            .lines
            .iter()
            .rposition(|line| matches!(line.status, LineStatus::Context | LineStatus::Added));
        for (index, line) in hunk.lines.iter().enumerate() {
            let prefix = match line.status {
                LineStatus::Context => ' ',
                LineStatus::Removed => '-',
                LineStatus::Added => '+',
            };
            out.push(prefix);
            out.push_str(&line.text);
            out.push('\n');
            let marker = (Some(index) == last_old && !old_tail_newline)
                || (Some(index) == last_new && !new_tail_newline);
            if marker {
                out.push_str("\\ No newline at end of file\n");
            }
        }
    }
    out
}

/// The rename header: `diff --git` naming both sides, then the
/// `rename from`/`rename to` pair, then the optional `old mode`/`new mode`
/// pair, then `---`/`+++` with the *source* on the `a/` side and the
/// *destination* on the `b/` side.
///
/// Line order is git's own emission order, verified applicable on
/// 2.56.0.windows.2 (`.tmp/r46-rnprobe/ac2/p.patch` round-tripped through
/// `git apply --check` and `git apply`, rc 0, with the mode pair present
/// alongside the rename pair; `.tmp/r46-rnprobe/apply` is the matching
/// add-only-section failure probe).
fn rename_header(
    old_path: &str,
    new_path: &str,
    old_mode: IndexMode,
    new_mode: IndexMode,
) -> String {
    let mut out = format!("diff --git a/{old_path} b/{new_path}\n");
    out.push_str(&format!("rename from {old_path}\nrename to {new_path}\n"));
    if let Some((old, new)) = mode_change(old_mode, new_mode) {
        out.push_str(&format!("old mode {old}\nnew mode {new}\n"));
    }
    out.push_str(&format!("--- a/{old_path}\n+++ b/{new_path}\n"));
    out
}

/// Builds a single-file `git apply`-compatible patch for a *rename* of
/// `old_path` to `new_path`; `old`/`new` are the full blobs of the source
/// (read at the old side's revision) and the destination. This is the only
/// encoding that keeps both halves of a rename: a same-path add-only section
/// for the destination is accepted by git and silently leaves the source on
/// disk (measured on 2.56.0.windows.2 in `.tmp/r46-rnprobe/apply`:
/// `--check` and apply both rc 0, afterwards *both* files exist — accepted
/// and wrong, nothing rejects it). The contract this emits
/// (`.tmp/r46-rnprobe/ac2`, all four shapes rc 0 on `--check` and apply):
/// rename lines are required for the rename meaning, the `a/` side is the
/// source, hunks are optional, and `git apply --index` stages the result as
/// `R old -> new`.
///
/// Differences from [`file_patch`] that a future simplification must not
/// erase:
///
/// - **Both sides exist by definition.** A rename has a source and a
///   destination; `/dev/null`, `new file mode` and `deleted file mode` have
///   no meaning here and are never emitted.
/// - **Never returns an empty string.** A pure rename (identical bytes, no
///   mode change) has zero hunks, and the header *is* the whole patch —
///   git applies the bare rename section cleanly (`.tmp/r46-rnprobe/ac2/p.patch`).
///   `file_patch`'s "empty diff ⇒ empty patch" early return would drop
///   exactly the renames this function exists to encode.
/// - **No `similarity index` line.** git does not validate the value (a bogus
///   `similarity index 1%` applied with rc 0, `.tmp/r46-rnprobe/ac2`), and the
///   project rule is that a number in an artifact needs a derivable source —
///   we compute no similarity score, so any score we printed would be a lie
///   that happens to work. The line is optional, so honesty is free here.
///
/// Bytes that differ only in the *trailing newline* produce no line-diff hunk
/// (the line engine cannot see the difference), exactly like [`file_patch`]'s
/// documented case; the precedent there — a whole-file replacement hunk — is
/// reused with the rename header, with the source on the `a/` side.
pub fn rename_patch(
    old_path: &str,
    new_path: &str,
    old: &[u8],
    new: &[u8],
    old_mode: IndexMode,
    new_mode: IndexMode,
    strategy: WhitespaceStrategy,
) -> String {
    let diff = FileDiff::compute(old, new, strategy, DEFAULT_CONTEXT);
    if diff.is_empty() {
        if old == new {
            // Pure rename, or rename + mode change: zero hunks, the header is
            // the patch (git accepts it; see the doc above).
            return rename_header(old_path, new_path, old_mode, new_mode);
        }
        // Identical line-by-line, different at EOF: full replacement hunk on
        // top of the rename header (file_patch's `whole_file_patch` precedent,
        // with the rename header and the rename-side-aware mode lines).
        let mut out = rename_header(old_path, new_path, old_mode, new_mode);
        out.push_str(&whole_file_body(old, new));
        return out;
    }
    let mut out = rename_header(old_path, new_path, old_mode, new_mode);
    out.push_str(&hunk_body(&diff, old, new));
    out
}

/// The `old mode`/`new mode` pair a modification section must carry, or `None`
/// when there is nothing honest to say. A change line is emitted only when
/// *both* sides are known and differ: a line built from [`IndexMode::Unknown`]
/// would render `100644` (the documented fallback) and thereby assert a mode
/// nobody observed — `git apply --cached` records exactly what the header
/// claims (measured: `.tmp/mode-wt/probe.log` P6), so guessing in a *change*
/// line actively corrupts the index entry, unlike the mandatory add-side
/// `new file mode` fallback [`IndexMode::octal`] documents.
fn mode_change(old_mode: IndexMode, new_mode: IndexMode) -> Option<(&'static str, &'static str)> {
    match (old_mode, new_mode) {
        (IndexMode::Unknown, _) | (_, IndexMode::Unknown) => None,
        _ if old_mode == new_mode => None,
        _ => Some((old_mode.octal(), new_mode.octal())),
    }
}

fn patch_header(
    path: &str,
    old_mode: IndexMode,
    new_mode: IndexMode,
    old_exists: bool,
    new_exists: bool,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("diff --git a/{path} b/{path}\n"));
    if old_exists && new_exists {
        // Modification section: git's own format for a mode change is the
        // `old mode`/`new mode` pair right after the `diff --git` line.
        if let Some((old, new)) = mode_change(old_mode, new_mode) {
            out.push_str(&format!("old mode {old}\nnew mode {new}\n"));
        }
    }
    match (old_exists, new_exists) {
        (false, true) => out.push_str(&format!("new file mode {}\n", new_mode.octal())),
        (true, false) => out.push_str(&format!("deleted file mode {}\n", old_mode.octal())),
        _ => {}
    }
    if old_exists {
        out.push_str(&format!("--- a/{path}\n"));
    } else {
        out.push_str("--- /dev/null\n");
    }
    if new_exists {
        out.push_str(&format!("+++ b/{path}\n"));
    } else {
        out.push_str("+++ /dev/null\n");
    }
    out
}

/// The full-replacement hunk body for two blobs the line engine calls equal:
/// `split_lines` erases a trailing-newline-only difference, so the honest
/// alternative is one hunk that deletes every old line and adds every new one.
/// Extracted so [`file_patch`]'s fallback and [`rename_patch`]'s share the
/// single implementation of the trailing-newline marker rule (see
/// [`hunk_body`] for the same reasoning on the incremental-hunk body).
fn whole_file_body(old: &[u8], new: &[u8]) -> String {
    use super::diff::split_lines;
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let mut out = String::new();
    let left_start = if old_lines.is_empty() { 0 } else { 1 };
    let right_start = if new_lines.is_empty() { 0 } else { 1 };
    out.push_str(&format!(
        "@@ -{left_start},{} +{right_start},{} @@\n",
        old_lines.len(),
        new_lines.len()
    ));
    let old_tail_newline = old.is_empty() || old.ends_with(b"\n");
    let new_tail_newline = new.is_empty() || new.ends_with(b"\n");
    for (index, line) in old_lines.iter().enumerate() {
        out.push('-');
        out.push_str(line);
        out.push('\n');
        if index + 1 == old_lines.len() && !old_tail_newline {
            out.push_str("\\ No newline at end of file\n");
        }
    }
    for (index, line) in new_lines.iter().enumerate() {
        out.push('+');
        out.push_str(line);
        out.push('\n');
        if index + 1 == new_lines.len() && !new_tail_newline {
            out.push_str("\\ No newline at end of file\n");
        }
    }
    out
}

/// `whole_file_patch` is [`rename_header`]'s/`patch_header`'s same-path sibling:
/// a header from [`patch_header`] plus the [`whole_file_body`] replacement hunk.
fn whole_file_patch(
    path: &str,
    old: &[u8],
    new: &[u8],
    old_mode: IndexMode,
    new_mode: IndexMode,
    old_exists: bool,
    new_exists: bool,
) -> String {
    let mut out = patch_header(path, old_mode, new_mode, old_exists, new_exists);
    out.push_str(&whole_file_body(old, new));
    out
}

pub fn combine(patches: impl IntoIterator<Item = String>) -> String {
    patches
        .into_iter()
        .filter(|patch| !patch.is_empty())
        .collect()
}

/// Change kind one file section of a patch performs, mirroring [`super::change::ChangeKind`]
/// minus the worktree-only states a patch cannot express (untracked, conflict).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One targeted file of a previewed patch (DESIGN.md 2.14.3 "预览").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchFilePreview {
    pub path: String,
    /// Rename/copy destinations report the *new* path here.
    pub old_path: Option<String>,
    pub kind: PatchChangeKind,
    pub status: PatchFileStatus,
    /// `git apply --numstat` counts; `None` is git's `-` (binary file).
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
}

/// What would happen to one file if the patch were applied (DESIGN.md 2.14.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchFileStatus {
    /// `git apply --check` accepted the whole patch, so this section applies.
    Applies,
    /// Only `git apply --reverse --check` accepts: the change is already in the
    /// target. Git reports this per *patch*, not per file, so on a mixed patch
    /// every targeted file gets this verdict — an accepted imprecision because
    /// applying that patch would fail everywhere at once.
    AlreadyApplied,
    /// `git apply --check` rejected this file (`error: <path>: patch does not apply`).
    Conflict,
    /// The path is not a file inside this repository (escaping, absolute or
    /// inside `.git`), so the whole patch is refused before anything is
    /// written. Named per file because the only useful answer to "why was my
    /// patch rejected?" is which line of it is the problem.
    Rejected,
    /// Targeted by the patch but no spawn evidence assigns it a better verdict.
    Unknown,
}

/// Whole-patch preview verdict (DESIGN.md 2.14.3 "预览"; never a bare boolean —
/// "would apply" and "needs 3-way" demand different UI copy).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchVerdict {
    /// `git apply --check` passed; applying now would succeed on this content.
    Clean,
    /// `--check` failed and neither rescue applies: at least one file conflicts.
    Conflict,
    /// The patch is not valid patch text (corrupt hunk counts, or a path `git
    /// apply` refuses such as an escape out of the worktree).
    Rejected,
    /// Plain `--check` failed but `--check --3way` would resolve it; the caller
    /// only sets this when the ticked option is off, mirroring the dialog.
    NeedsThreeWay,
    /// The input carries no patch text at all — its own verdict so the UI does
    /// not have to special-case "clean with zero files".
    Empty,
}

/// Everything a read-only preview reports (DESIGN.md 2.14.3). Building it must
/// never mutate the repository; the adapter guarantees this by passing only
/// `--check`/`--numstat`/`--summary`-style flags to git.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchPreview {
    pub verdict: PatchVerdict,
    /// Files in `git apply --numstat` order; `verdict == Empty` has none.
    pub files: Vec<PatchFilePreview>,
    /// `true` when the verdict describes the index rather than the worktree,
    /// mirroring the request's `cached` flag.
    pub cached: bool,
    /// One-line per file, `git apply --stat` order; capped by
    /// [`PREVIEW_SUMMARY_MAX_LINES`]. The adapter fills this only when it costs
    /// no extra spawn (a corrupt-patch run already asked for it).
    pub summary: Vec<String>,
}

/// Ceiling for [`PatchPreview::summary`]. 64 lines bound the "show details"
/// panel and the IPC payload the same way `MAX_DETAIL_CHARS` (app/watcher.rs)
/// bounds notification text: a stat is ~80 bytes, so the whole list stays well
/// under the 1 MB IPC budget even with long paths.
pub const PREVIEW_SUMMARY_MAX_LINES: usize = 64;

/// The exact stdout line git prints when the input has no patch text; matched
/// with `contains` because git prefixes it with `error: ` on stderr.
///
/// `--allow-empty` turns this case into exit 0 with empty stdout, which is why
/// the preview probes empty/garbage input *without* the flag first — without
/// it, empty input and garbage input would be indistinguishable (both exit 0
/// with empty stdout once `--allow-empty` silences the check).
pub const NO_VALID_PATCHES_MARK: &str = "No valid patches in input";

/// Whether one patch-side path names a file the repository does not own.
///
/// The engine refuses these itself rather than waiting for git, for two reasons
/// measured against git 2.56.0.windows.2 with the flag set this adapter passes
/// (`--numstat -z --summary --check`, patch on stdin):
///
/// - **The exit code depends on whether the external target exists**, so
///   trusting git makes the verdict filesystem-dependent. `../x.txt` where the
///   parent's file is *absent* exits **1** with `error: ../x.txt: No such file
///   or directory` — indistinguishable, by exit code alone, from an ordinary
///   stale-context refusal; the same shape where the file *is* present, and
///   every absolute or `.git/` spelling, exits **128**. Classifying only on the
///   code therefore reports an out-of-repo patch as an ordinary conflict.
/// - **The policy belongs to the process that owns the target directory.** Git
///   added `apply.allowUnsafePaths`, so a repository's own `.git/config` can
///   ask git to relax path checks; a write lane whose containment is delegated
///   to a readable-configurable setting is one setting away from writing
///   anywhere (measured: `--no-unsafe-paths` restores the refusal, and 2.56
///   still refused every shape tried, so today the check is defence in depth
///   rather than the only barrier — the reason to keep it is the version
///   history, not the current behaviour).
///
/// Rules, tested against the path as the parser hands it over (the `a/`/`b/`
/// header prefix already removed, the same single component git's default `-p1`
/// drops) with separators normalised the way
/// [`RepoPath::new`](super::ids::RepoPath::new) normalises them:
///
/// - a `..` component anywhere (escaping upwards);
/// - a leading `/` or `\`, or a `X:` drive prefix — POSIX absolute, Windows
///   absolute, UNC and drive-relative. The absolute shapes are read off the
///   *raw* string: trimming leading separators first, which is what a repository
///   path needs, is exactly what erases the difference between `/etc/hosts` and
///   `etc/hosts`;
/// - any `.git` component, which is VCS metadata rather than a working-tree
///   file: writing `hooks/pre-commit` is arbitrary code execution on the next
///   commit, which is the exact threat the trust model (2.13.2 / D11) exists for.
///
/// Testing the string before the strip rather than after it is deliberate. A
/// marker is either a whole component or a leading separator, so dropping the
/// first component can only ever *hide* an escape (`../x` becomes `x`) and can
/// never create one — the pre-strip string is therefore the strictly stricter
/// question, and the one whose answer matches what the UI has to show about the
/// text the user pasted.
///
/// Two accepted costs. A `X:` drive prefix is refused even for a relative path
/// legitimately named `C:notes.txt`, which is creatable on POSIX and not on
/// NTFS; the patch lane is the one place where the stricter answer is the cheap
/// one, because refusing costs the user a re-format and accepting costs a file
/// outside the repository. And symlink-following *inside* the repository is
/// deliberately not a rule: git resolves those itself, a preview would have to
/// become a filesystem scanner to predict it, and the containment story there is
/// git's — asserted by the adapter's preview tests instead.
pub fn path_outside_repository(path: &str) -> bool {
    // Absolute shapes are decided before normalisation: `\` and `/` are the same
    // separator to git on Windows, so a path starting with either one is absolute
    // whichever spelling it arrives in.
    if path.starts_with('/') || path.starts_with('\\') {
        return true;
    }
    let normalized = path.replace('\\', "/");
    if normalized
        .split('/')
        .any(|component| component == ".." || component.eq_ignore_ascii_case(".git"))
    {
        return true;
    }
    // `C:/…`, `C:\…` and the drive-relative `C:notes.txt`. A bare `C:` cannot be
    // a file name on the platforms whose paths git would actually open here.
    let bytes = normalized.as_bytes();
    matches!(
        (bytes.first(), bytes.get(1)),
        (Some(drive), Some(b':')) if drive.is_ascii_alphabetic()
    )
}

/// Every path in `paths` that [`path_outside_repository`] refuses, sorted and
/// de-duplicated.
///
/// Sorting is not cosmetic: the callers hand this list to the UI, and iteration
/// order out of a `HashMap` would move the same patch's rows between two
/// previews of unchanged text. A rename names both sides, so both halves are
/// reported when both escape — the UI collapses them by dropping the side that
/// is its own old path.
pub fn outside_repository_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut outside: Vec<String> = paths
        .into_iter()
        .filter(|path| path_outside_repository(path))
        .map(|path| path.replace('\\', "/"))
        .collect();
    outside.sort();
    outside.dedup();
    outside
}

/// One parsed numstat row: `(adds, dels, new_path, old_path)`. The counts are
/// `None` for a binary file's `-` columns; `old_path` is `Some` only when the
/// row names a rename (resolved out of git's compact or brace spelling, see
/// [`split_rename_paths`]).
pub type NumstatRow = (Option<u64>, Option<u64>, String, Option<String>);

/// Parse one `git apply --numstat` line: `<adds>\t<dels>\t<path>`, with `-` for
/// binary files. Renames arrive as `<adds>\t<dels>\told => new` (or the brace
/// form `dir/{old => new}/f`); the compact form is resolved, the brace form is
/// expanded. `-z` output (`<adds>\t<dels>\0<path>\0`) arrives as one already
/// split pair via [`parse_numstat_pair`].
pub fn parse_numstat_line(line: &str) -> Option<NumstatRow> {
    let mut columns = line.splitn(3, '\t');
    let adds = columns.next()?.trim();
    let dels = columns.next()?.trim();
    let path = columns.next()?.trim();
    if path.is_empty() {
        return None;
    }
    let number = |value: &str| {
        // `-` marks a binary file's line counts (verified on git 2.56 with a
        // binary section); anything else must be a plain count to be trusted.
        if value == "-" {
            None
        } else {
            value.parse::<u64>().ok()
        }
    };
    let (new_path, old_path) = split_rename_paths(path);
    Some((number(adds), number(dels), new_path, old_path))
}

/// `-z` numstat records in the layout this function was written against
/// (`<adds>\t<dels>\0<path>\0`, the counts and the path as *separate* NUL
/// fields). Measured on git 2.56, `git apply --numstat -z` does NOT use this
/// layout: each row arrives as one NUL-terminated `<adds>\t<dels>\t<path>`
/// field — see `split_z_numstat_summary` in the git2 adapter, which feeds each
/// row to [`parse_numstat_line`] instead. This parser stays for producers that
/// emit the split layout; a row of the 2.56 shape feeds it `counts` with no
/// tab to split and is dropped, never mislabelled.
pub fn parse_numstat_pairs(stdout: &str) -> Vec<NumstatRow> {
    let mut records = stdout.split('\0');
    let mut out = Vec::new();
    while let Some(counts) = records.next() {
        if counts.is_empty() {
            // Trailing NUL terminator (or empty output).
            break;
        }
        let Some(path) = records.next() else { break };
        // Re-join so the tab-splitting path handles `-` counts and renames.
        if let Some((adds, dels, new_path, old_path)) =
            parse_numstat_line(&format!("{counts}\t{path}"))
        {
            out.push((adds, dels, new_path, old_path));
        }
    }
    out
}

/// Resolve git's two rename spellings in a numstat/summary path into
/// `(new_path, Some(old_path))`; plain paths return `(path, None)`.
fn split_rename_paths(path: &str) -> (String, Option<String>) {
    if let Some((old, rest)) = path.split_once(" => ") {
        // Embedded form `dir/{a => b}/f`: rebuild both sides from prefix/suffix.
        if let Some(brace) = old.find('{') {
            if let Some((middle, tail)) = rest.split_once('}') {
                let prefix = &old[..brace];
                let suffix = tail.trim_start_matches('/');
                let join = |name: &str| -> String {
                    let mut out = String::from(prefix);
                    out.push_str(name);
                    if !suffix.is_empty() {
                        out.push('/');
                        out.push_str(suffix);
                    }
                    out
                };
                let old_name = old[brace + 1..].trim_end_matches('/');
                return (join(middle.trim()), Some(join(old_name)));
            }
        }
        // Compact form `old => new` at the top level.
        return (rest.to_string(), Some(old.to_string()));
    }
    (path.to_string(), None)
}

/// Classify one file section from `diff --git` header lines of a patch, with
/// the numstat fallback (`/dev/null` side → added/deleted).
pub fn classify_patch_kind(header: &str, old_path: Option<&str>) -> PatchChangeKind {
    let has_old = !header.contains("--- /dev/null");
    let has_new = !header.contains("+++ /dev/null");
    match (has_old, has_new) {
        (false, true) => PatchChangeKind::Added,
        (true, false) => PatchChangeKind::Deleted,
        _ if old_path.is_some() => PatchChangeKind::Renamed,
        _ => PatchChangeKind::Modified,
    }
}

/// Extract per-hunk context lines for `path` (including the `diff`/`---`/`+++`
/// header) from patch text, for "show details" on a conflicting file.
pub fn hunks_for_path(patch: &str, path: &str) -> String {
    let mut out = String::new();
    let mut in_section = false;
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            in_section = patch_section_targets(rest, path);
        }
        if in_section {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// `true` when a `b/<path> ...` tail (or any rename spelling inside a
/// `diff --git` line) names `path`.
fn patch_section_targets(rest: &str, path: &str) -> bool {
    let mut names: Vec<String> = vec![rest.split(' ').next().unwrap_or("").to_string()];
    if let Some(open) = rest.find('{') {
        if let Some(close) = rest.find('}') {
            let prefix = &rest[..open];
            let inner = &rest[open + 1..close];
            // The suffix ends at the left side's closing `}` (the header then
            // continues with ` b/...`); only the path fragment counts.
            let suffix = rest[close + 1..]
                .split(' ')
                .next()
                .unwrap_or("")
                .trim_start_matches('/');
            for name in inner.split(" => ") {
                names.push(name.trim().to_string());
                let mut joined = String::from(prefix);
                joined.push_str(name.trim());
                if !suffix.is_empty() {
                    joined.push('/');
                    joined.push_str(suffix);
                }
                names.push(joined);
            }
        }
    }
    names.iter().any(|name| name == path)
}

/// Split combined `--numstat --summary` stdout at the first summary line.
/// `--numstat` lines start with digits or `-`; `--summary` lines are the
/// ` create/rename/delete mode` block (leading space stripped here) and only
/// ever follow the numstat block (verified on git 2.56).
pub fn split_summary(stdout: &str) -> (Vec<String>, Vec<String>) {
    let mut numstat = Vec::new();
    let mut summary = Vec::new();
    // First token of each summary line, verified against `git apply --summary`
    // output on 2.56; mode lines precede rename lines in git's own order.
    const SUMMARY_HEADS: [&str; 6] = [
        "create mode",
        "delete mode",
        "old mode",
        "new mode",
        "rename",
        "copy",
    ];
    for line in stdout.lines() {
        let head = line.trim_start();
        if line.starts_with(' ') && SUMMARY_HEADS.iter().any(|prefix| head.starts_with(prefix)) {
            summary.push(line.to_string());
        } else {
            numstat.push(line.to_string());
        }
    }
    (numstat, summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shapes git 2.56 refuses as `invalid path`, plus the one shape it
    /// refuses only with `error: …: No such file or directory` (exit 1) because
    /// the external target is absent — the case that made this check necessary.
    #[test]
    fn escaping_absolute_and_git_paths_are_outside_the_repository() {
        for path in [
            "../secret.txt",
            "src/../../secret.txt",
            "../",
            ".git/hooks/pre-commit",
            ".git/config",
            "sub/.git/config",
            "/etc/hosts",
            "//server/share/x.txt",
            "C:/Users/victim/x.txt",
            "C:\\Users\\victim\\x.txt",
            "\\\\server\\share\\x.txt",
            "D:/item/ai-git/.tmp/pprobe/victim.txt",
            ".GIT/CONFIG",
            // The documented false positive: on POSIX this is a legal relative
            // name, on NTFS it is not a name at all, and the patch lane takes the
            // strict side of the trade because refusing costs a re-format.
            "C:/notes.txt",
        ] {
            assert!(
                path_outside_repository(path),
                "{path} must be recognised as outside the repository"
            );
        }
    }

    /// Ordinary repository paths, including names that merely look dangerous,
    /// stay inside: over-refusal here would reject legitimate patches and train
    /// users to distrust the dialog.
    #[test]
    fn ordinary_and_lookalike_paths_stay_inside_the_repository() {
        for path in [
            "a.txt",
            "src/a.txt",
            ".gitignore",
            "gitignore",
            ".github/workflows/ci.yml",
            "my.git/config",
            "a.git/hooks/x",
            "dots..txt",
            "src/….git/x",
            "notes:C:file.txt",
        ] {
            assert!(
                !path_outside_repository(path),
                "{path} must stay inside the repository"
            );
        }
    }

    /// A path that leaves and re-enters the directory is still refused: the `..`
    /// step is what git's own containment check objects to, not where the name
    /// ends up, and predicting the landing point would mean resolving symlinks.
    #[test]
    fn a_path_that_escapes_and_returns_is_still_outside() {
        assert!(path_outside_repository("src/../src/a.txt"));
    }

    #[test]
    fn modified_file_patch_has_git_headers_and_hunk() {
        let patch = file_patch(
            "src/a.txt",
            b"one\ntwo\n",
            b"one\nTWO\n",
            IndexMode::Regular,
            IndexMode::Regular,
            true,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(patch.starts_with("diff --git a/src/a.txt b/src/a.txt\n"));
        // A pure modification carries no mode line at all: `git apply
        // --cached` then preserves the index entry's mode.
        assert!(!patch.contains("mode "));
        assert!(patch.contains("--- a/src/a.txt\n+++ b/src/a.txt\n"));
        assert!(patch.contains("@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n"));
    }

    #[test]
    fn new_file_uses_dev_null_and_mode() {
        let patch = file_patch(
            "x.txt",
            b"",
            b"hello\n",
            IndexMode::Unknown,
            IndexMode::Regular,
            false,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(patch.contains("new file mode 100644"));
        assert!(patch.contains("--- /dev/null"));
        assert!(patch.contains("+++ b/x.txt"));
        assert!(patch.contains("@@ -0,0 +1,1 @@\n+hello\n"));
    }

    #[test]
    fn executable_new_file_emits_755_and_symlink_new_file_emits_120000() {
        let exec = file_patch(
            "run.sh",
            b"",
            b"#!/bin/sh\n",
            IndexMode::Unknown,
            IndexMode::Executable,
            false,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(exec.contains("new file mode 100755\n"));
        let link = file_patch(
            "link",
            b"",
            b"target\n",
            IndexMode::Unknown,
            IndexMode::Symlink,
            false,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(link.contains("new file mode 120000\n"));
    }

    #[test]
    fn unknown_new_mode_falls_back_to_644() {
        // The fallback documented on `IndexMode::octal`: never invent a mode
        // that was not observed, because git apply demands *a* mode line for
        // an addition and 100644 is git's own default.
        let patch = file_patch(
            "x.txt",
            b"",
            b"hello\n",
            IndexMode::Unknown,
            IndexMode::Unknown,
            false,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(patch.contains("new file mode 100644\n"));
    }

    #[test]
    fn deleted_file_uses_dev_null() {
        let patch = file_patch(
            "x.txt",
            b"hello\n",
            b"",
            IndexMode::Regular,
            IndexMode::Unknown,
            true,
            false,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(patch.contains("deleted file mode 100644"));
        assert!(patch.contains("--- a/x.txt"));
        assert!(patch.contains("+++ /dev/null"));
        assert!(patch.contains("-hello\n"));
    }

    #[test]
    fn deletion_of_executable_and_symlink_entries_emits_their_modes() {
        // Deleting a 755 entry must say 755 (git only warns on a mismatch,
        // but the honest header costs nothing and the pre-fix 644 was a lie).
        let exec = file_patch(
            "run.sh",
            b"#!/bin/sh\n",
            b"",
            IndexMode::Executable,
            IndexMode::Unknown,
            true,
            false,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(exec.contains("deleted file mode 100755\n"));
        let link = file_patch(
            "link",
            b"target\n",
            b"",
            IndexMode::Symlink,
            IndexMode::Unknown,
            true,
            false,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(link.contains("deleted file mode 120000\n"));
    }

    #[test]
    fn mode_lines_emitted_for_modifications_in_both_directions() {
        // The data-loss fix: a chmod must be expressible, or `git apply
        // --cached` records the old permissions while claiming success.
        // Fails if `patch_header` drops the pair or swaps the order — git's
        // own format (`old mode` first) is what `git apply` parses.
        let to_exec = file_patch(
            "run.sh",
            b"a\n",
            b"b\n",
            IndexMode::Regular,
            IndexMode::Executable,
            true,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(
            to_exec.starts_with("diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n")
        );
        let to_regular = file_patch(
            "run.sh",
            b"a\n",
            b"b\n",
            IndexMode::Executable,
            IndexMode::Regular,
            true,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(to_regular
            .starts_with("diff --git a/run.sh b/run.sh\nold mode 100755\nnew mode 100644\n"));
    }

    #[test]
    fn mode_only_change_emits_mode_lines_without_hunks() {
        // Identical bytes + known different modes: the patch is exactly the
        // header pair, no `---/+++`-adjacent hunks. Fails if the pre-fix early
        // return swallows the change (empty patch = silently dropped chmod).
        let patch = file_patch(
            "run.sh",
            b"same\n",
            b"same\n",
            IndexMode::Regular,
            IndexMode::Executable,
            true,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert_eq!(
            patch,
            "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n--- a/run.sh\n+++ b/run.sh\n"
        );
    }

    #[test]
    fn mode_lines_suppressed_when_a_side_is_unknown() {
        // `Unknown` must never leak into a change line: its octal fallback is
        // `100644`, so an emitted line would assert an unobserved mode. Fails
        // if `mode_change` stops requiring both sides to be known.
        for (old, new) in [
            (IndexMode::Unknown, IndexMode::Executable),
            (IndexMode::Executable, IndexMode::Unknown),
        ] {
            let patch = file_patch(
                "x.txt",
                b"a\n",
                b"b\n",
                old,
                new,
                true,
                true,
                WhitespaceStrategy::DoNotIgnore,
            );
            assert!(
                !patch.contains(" mode "),
                "{old:?} -> {new:?} leaked a mode line"
            );
        }
    }

    #[test]
    fn missing_trailing_newline_is_marked() {
        let patch = file_patch(
            "x.txt",
            b"a\n",
            b"a",
            IndexMode::Regular,
            IndexMode::Regular,
            true,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(patch.contains("\\ No newline at end of file"));
    }

    #[test]
    fn unchanged_file_yields_empty_patch() {
        let patch = file_patch(
            "x.txt",
            b"same\n",
            b"same\n",
            IndexMode::Regular,
            IndexMode::Regular,
            true,
            true,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert!(patch.is_empty());
    }

    #[test]
    fn pure_rename_is_a_non_empty_header_only_patch() {
        // Identical bytes, no mode change: zero hunks and the header IS the
        // patch — git applies the bare rename section cleanly
        // (`.tmp/r46-rnprobe/ac2/p.patch`). The pre-fix `file_patch` early
        // return would make this empty, which is how renames were lost.
        let patch = rename_patch(
            "old.txt",
            "new.txt",
            b"same\n",
            b"same\n",
            IndexMode::Regular,
            IndexMode::Regular,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert_eq!(
            patch,
            "diff --git a/old.txt b/new.txt\nrename from old.txt\nrename to new.txt\n--- a/old.txt\n+++ b/new.txt\n"
        );
        assert!(!patch.is_empty());
        // No `similarity index`: we derive no score, and a fabricated one —
        // even one that happens to apply (git does not validate it,
        // `.tmp/r46-rnprobe/ac2`) — is a number without a source.
        assert!(!patch.contains("similarity index"));
        // A rename has both sides by definition: never `/dev/null`, never a
        // new/deleted file mode.
        assert!(!patch.contains("/dev/null"));
        assert!(!patch.contains("file mode"));
    }

    #[test]
    fn rename_with_edit_keeps_source_on_a_side_and_emits_hunks() {
        let patch = rename_patch(
            "old.txt",
            "new.txt",
            b"one\ntwo\n",
            b"ONE\ntwo\n",
            IndexMode::Regular,
            IndexMode::Regular,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert_eq!(
            patch,
            "diff --git a/old.txt b/new.txt\nrename from old.txt\nrename to new.txt\n--- a/old.txt\n+++ b/new.txt\n@@ -1,2 +1,2 @@\n-one\n+ONE\n two\n"
        );
        // The `a/` half of every path line is the SOURCE, the `b/` half the
        // DESTINATION (git's own order; a swap renames the wrong file).
        assert!(patch.contains("diff --git a/old.txt b/new.txt\n"));
        assert!(patch.contains("--- a/old.txt\n+++ b/new.txt\n"));
    }

    #[test]
    fn rename_with_mode_change_carries_mode_lines_alongside_rename_lines() {
        // git accepts the mode pair next to the rename pair
        // (`.tmp/r46-rnprobe/ac2/wt2/p.patch`), and dropping the pair would
        // have `git apply --cached` record the old mode while claiming the
        // rename applied (the mode-change data-loss class).
        let patch = rename_patch(
            "run.sh",
            "scripts/run.sh",
            b"same\n",
            b"same\n",
            IndexMode::Regular,
            IndexMode::Executable,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert_eq!(
            patch,
            "diff --git a/run.sh b/scripts/run.sh\nrename from run.sh\nrename to scripts/run.sh\nold mode 100644\nnew mode 100755\n--- a/run.sh\n+++ b/scripts/run.sh\n"
        );
    }

    #[test]
    fn rename_of_trailing_newline_only_change_uses_whole_file_hunk() {
        // The line engine erases the EOF difference, so the rename header is
        // followed by `file_patch`'s documented whole-replacement fallback —
        // with the rename header and the source on the `a/` side.
        let patch = rename_patch(
            "old.txt",
            "new.txt",
            b"same\n",
            b"same",
            IndexMode::Regular,
            IndexMode::Regular,
            WhitespaceStrategy::DoNotIgnore,
        );
        assert_eq!(
            patch,
            "diff --git a/old.txt b/new.txt\nrename from old.txt\nrename to new.txt\n--- a/old.txt\n+++ b/new.txt\n@@ -1,1 +1,1 @@\n-same\n+same\n\\ No newline at end of file\n"
        );
    }

    #[test]
    fn index_mode_octal_covers_every_arm() {
        assert_eq!(IndexMode::Regular.octal(), "100644");
        assert_eq!(IndexMode::Executable.octal(), "100755");
        assert_eq!(IndexMode::Symlink.octal(), "120000");
        assert_eq!(IndexMode::Unknown.octal(), "100644");
    }

    #[test]
    fn combine_skips_empty_entries() {
        let combined = combine(vec!["a".to_string(), String::new(), "b".to_string()]);
        assert_eq!(combined, "ab");
    }

    #[test]
    fn numstat_lines_cover_text_binary_and_rename_forms() {
        assert_eq!(
            parse_numstat_line("4\t2\tsrc/a.txt").expect("text"),
            (Some(4), Some(2), "src/a.txt".to_string(), None)
        );
        // Binary sections report `-` for both counts (git 2.56, verified).
        assert_eq!(
            parse_numstat_line("-\t-\tassets/logo.png").expect("binary"),
            (None, None, "assets/logo.png".to_string(), None)
        );
        assert_eq!(
            parse_numstat_line("0\t0\told.txt => new.txt").expect("compact rename"),
            (
                Some(0),
                Some(0),
                "new.txt".to_string(),
                Some("old.txt".to_string())
            )
        );
        assert_eq!(
            parse_numstat_line("1\t1\tdir/{a.rs => b.rs}").expect("brace rename"),
            (
                Some(1),
                Some(1),
                "dir/b.rs".to_string(),
                Some("dir/a.rs".to_string())
            )
        );
        assert!(parse_numstat_line("not a numstat line").is_none());
    }

    #[test]
    fn numstat_pairs_parse_the_nul_separated_form() {
        // `--numstat -z` writes `<adds>\t<dels>\0<path>\0` with a single path
        // field even for renames (git 2.56, verified).
        let records = parse_numstat_pairs("3\t1\0a.txt\0-\t-\0b.bin\0");
        assert_eq!(
            records,
            vec![
                (Some(3), Some(1), "a.txt".to_string(), None),
                (None, None, "b.bin".to_string(), None),
            ]
        );
        assert!(parse_numstat_pairs("").is_empty());
    }

    #[test]
    fn patch_sections_classify_by_header_markers() {
        let added = "diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n";
        let deleted = "diff --git a/x b/x\ndeleted file mode 100644\n--- a/x\n+++ /dev/null\n";
        let modified = "diff --git a/x b/x\n--- a/x\n+++ b/x\n";
        assert_eq!(classify_patch_kind(added, None), PatchChangeKind::Added);
        assert_eq!(classify_patch_kind(deleted, None), PatchChangeKind::Deleted);
        assert_eq!(
            classify_patch_kind(modified, None),
            PatchChangeKind::Modified
        );
        // A rename keeps both sides; the numstat old path is the signal.
        assert_eq!(
            classify_patch_kind(modified, Some("old/x")),
            PatchChangeKind::Renamed
        );
    }

    #[test]
    fn hunks_are_extracted_per_target_path() {
        let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/dir/{old.rs => new.rs} b/dir/{old.rs => new.rs}\n--- a/dir/old.rs\n+++ b/dir/new.rs\n@@ -1 +1 @@\n-1\n+2\n";
        let first = hunks_for_path(patch, "a.txt");
        assert!(first.starts_with("diff --git a/a.txt"));
        assert!(!first.contains("dir/"));
        // Both rename spellings address the same section.
        let renamed = hunks_for_path(patch, "dir/new.rs");
        assert!(renamed.contains("+++ b/dir/new.rs"));
        assert!(renamed.contains("-1\n+2\n"));
        assert!(hunks_for_path(patch, "dir/old.rs").contains("@@ -1 +1 @@"));
        assert!(hunks_for_path(patch, "missing.txt").is_empty());
    }

    #[test]
    fn summary_block_splits_after_numstat() {
        let stdout =
            "1\t0\tb.txt\n1\t0\tc.txt\n create mode 100644 c.txt\n rename a.txt => b.txt (100%)";
        let (numstat, summary) = split_summary(stdout);
        assert_eq!(numstat, vec!["1\t0\tb.txt", "1\t0\tc.txt"]);
        assert_eq!(
            summary,
            vec![" create mode 100644 c.txt", " rename a.txt => b.txt (100%)"]
        );
    }
}
