//! Subset revert: reverse **one commit, selected paths** (DESIGN.md 2.11.4
//! 「可取消勾选文件」/ 「Revert Selected Changes」).
//!
//! ## Why this lane exists at all
//!
//! `git revert` has no pathspec. Measured on git 2.56.0.windows.2 (`.tmp/dd1-probe*`):
//! `git revert --no-commit --no-edit HEAD~1 -- a.txt` exits **128** with
//! `fatal: bad revision 'a.txt'` and leaves the work tree and index untouched, and
//! `git revert -h` lists no `--pathspec-from-file`. So the obvious implementation —
//! append `-- <paths>` to the existing revert argv — is not a partial success, it is
//! a hard failure whose stderr mentions "revision". A file subset therefore has to be
//! produced by hand: read the commit's diff limited to those paths, reverse-apply it,
//! and commit the result through the normal commit lane (hooks, `commit-msg`, signing
//! and scope validation stay in one place).
//!
//! ## The three traps this module exists to prevent
//!
//! 1. **A one-sided rename silently destroys content.** Limiting the diff to one side
//!    of a rename produces `new file mode` (new side) or `deleted file mode` (old
//!    side) instead of a `rename from`/`rename to` pair — and `git apply --reverse
//!    --binary --check` reports **rc=0** for both, with or without `--index`
//!    (`.tmp/r42-guard/gate4.txt` R1/R2: gate rc=0, real apply rc=0). Applied for real,
//!    the new-side form deletes the file's content instead of reverting it (probe19 R1:
//!    `D  <new>` with the old path absent). A *filtered* listing cannot detect this: with
//!    only the new side in the pathspec the same commit reports `A <new>` (probe20 N1).
//!    Hence [`expand_renames`] consumes the **unfiltered** listing ([`listing_argv`]) —
//!    the gate cannot see this hazard, so the listing is the only place it can be caught.
//! 2. **`--3way --check` is not a gate, and `--3way` alone is not safe.** For a patch
//!    that cannot apply cleanly, `git apply --reverse --3way --check` returns **rc=0**
//!    while printing `Applied patch to 'a.txt' with conflicts.`; the plain
//!    `--reverse --check` returns rc=1 (probe19/probe20, `.tmp/r41-3wayprobe`). And a
//!    real `--3way` apply that *cannot* merge leaves `<<<<<<< ours` markers in the
//!    user's work tree plus `UU` stages in the index (measured, same probe) — which is
//!    unrecoverable from our side, because a subset revert parks no `REVERT_HEAD` to
//!    `--continue` or `--abort`. Refusing on plain `--check` alone was nonetheless too
//!    narrow: it also refuses every merge revert whose content is still mergeable,
//!    i.e. exactly the case `git revert` handles. So the lane gates twice —
//!    [`gate_argv`] for the cheap context answer, then [`merge_check_argv`] against a
//!    **scratch copy** of the index, whose measured rc separates "mergeable" from
//!    "conflicting" with the work tree and real index provably untouched — and only a
//!    passing check may be followed by [`merge_apply_argv`].
//! 3. **The user's config can erase the information we depend on.** With
//!    `diff.renames=false` the same commit lists `D a.txt` + `A b.txt` instead of
//!    `R100 a.txt b.txt` (probe19 Q1), which is exactly the blind spot of trap 1.
//!    [`CONFIG_PINS`] is therefore load-bearing, not cosmetic.
//!
//! Every byte-level claim in this file comes from the probes named inline; the unit
//! tests at the bottom re-assert them so a future argv change has to break a test.

use crate::domain::argv::PATHSPEC_LITERAL;
use crate::domain::ids::{Oid, RepoPath};

/// Config overrides pinned on every git call of this lane, as leading `-c` argv
/// elements (same shape as [`crate::domain::argv::DISABLE_HOOKS_OPTION`]).
///
/// Each pin closes one measured failure mode:
/// - `diff.renames=true` — without it a user setting turns a rename into a
///   delete+add pair and [`expand_renames`] can no longer see the pairing
///   (probe19 Q1: 27-byte `D|a.txt|A|b.txt|` vs 28-byte `R100|a.txt|b.txt|`).
/// - `diff.noprefix=false` — `git apply` needs the `a/`/`b/` prefixes; a
///   `noprefix=true` user setting produces patches that fail with
///   `error: git diff header lacks filename information`.
/// - `core.quotePath=false` — the listing is read as raw bytes for exact
///   [`RepoPath`] comparison; without this pin a non-ASCII path would come back
///   octal-escaped and every membership test would fail for CJK filenames.
///
/// Written as one constant so no call site can pin some and forget the rest.
pub const CONFIG_PINS: [&str; 6] = [
    "-c",
    "diff.renames=true",
    "-c",
    "diff.noprefix=false",
    "-c",
    "core.quotePath=false",
];

/// Read the diff of `id` restricted to `paths` and write it to `out_path`.
///
/// - `--format=` suppresses the commit header; without it the message would be fed
///   to `git apply` as junk. It does **not** suppress a `-z` name-status listing
///   (probe18 L1: 10 bytes `A\0two.txt\0`), which is why one argv serves both reads.
/// - `--binary` without `--3way`: a binary section is otherwise reduced to
///   `Binary files … differ` (122 bytes) which no apply can act on; with it we get a
///   real `GIT binary patch` section (222 bytes, probe19 Q2).
/// - `--first-parent` is **always** on. For a merge it is the difference between a
///   usable diff and nothing: plain `git show` on a merge emits 0 bytes, which would
///   otherwise be read as "this commit touched none of these paths". For an ordinary
///   commit it is inert, and it is measured byte-identical to
///   `--diff-merges=first-parent` for both the patch and the `-z` listing (probe17
///   A3/A4; probe22 E4: a real merge, 3 tokens on `rev-list --parents`, lists
///   `A\0s.txt\0` = 8 bytes and patches 114 bytes). One spelling for every commit
///   means no parent arithmetic and no version gate at the call site.
/// - `--output=<file>` keeps the patch out of stdout: the process helper lossy-decodes
///   and trims stdout, and a patch's trailing newline is not
///   decoration. The flag is documented since git 2.30.0, our floor
///   (`MIN_GIT_MINOR = 30`), and produces a byte-identical file (probe16).
/// - Pathspecs always carry [`PATHSPEC_LITERAL`]: `git show` has no
///   `--pathspec-from-file`, so a literal `*`/`?`/`[` in a filename cannot be passed
///   safely any other way (D38: a bare `a[1].txt` also matched `a1.txt`).
pub fn show_argv(id: &str, paths: &[RepoPath], out_path: &str) -> Vec<String> {
    let mut argv = pinned("show");
    argv.push("--format=".to_string());
    argv.push("--no-color".to_string());
    argv.push("--first-parent".to_string());
    argv.push("--binary".to_string());
    argv.push(format!("--output={out_path}"));
    argv.push(id.to_string());
    argv.extend(pathspec_args(paths));
    argv
}

/// Read the **unfiltered** `-z` name-status listing of `id` into `out_path`.
///
/// Unfiltered on purpose: a pathspec-limited listing loses rename pairing (probe20
/// N1/N1b: selecting one side of a rename yields a bare `A`/`D` row), and that row is
/// the only signal that turns a content-destroying one-sided patch into a rename.
/// Layout (probe18 L2b, 96 bytes for 2 renames + 1 add + 1 modify): a rename is
/// `R100\0<old>\0<new>\0`, every other status is `<XY>\0<path>\0`.
pub fn listing_argv(id: &str, out_path: &str) -> Vec<String> {
    let mut argv = pinned("show");
    argv.push("--format=".to_string());
    argv.push("--name-status".to_string());
    argv.push("-z".to_string());
    argv.push("--first-parent".to_string());
    argv.push(format!("--output={out_path}"));
    argv.push(id.to_string());
    argv
}

/// Pre-flight: would this patch reverse cleanly onto the content that is checked out?
///
/// `--check` with **no `--3way`** — see trap 2 in the module docs. Measured refusals,
/// all rc=1 with the index and work tree untouched (probe19/probe20):
/// `error: <path>: does not exist in index` (a later commit deleted the file),
/// `error: <path>: does not match index` (uncommitted work-tree edit),
/// `error: patch failed: <path>:1` + `error: <path>: patch does not apply`
/// (a later commit edited the content).
///
/// **No `--index`, deliberately.** `--check` is supposed to be the read of this pair,
/// and `--index` breaks that promise: on a repository whose file is deleted in the work
/// tree while the index still holds it, the shipped `--index --check` spelling
/// *restores the file from the index* — rc=0 with `git status` reporting a clean tree,
/// and on the mergeable variant it restores the file **while returning the refusing
/// rc=1** (`.tmp/r42-guard/matrix.txt` S2/S3, `.tmp/r42-guard/gate2.txt` S12; the same
/// argv without `--index` leaves the tree untouched on all seven shapes and keeps every
/// verdict). A pre-flight that writes is not a pre-flight: it voids the confirm dialog's
/// "nothing partially applied", and on the plain branch it was the mechanism for a
/// silent failure — gate rc=0, real apply rc=0, the user's deletion cancelled by a
/// click that meant "undo this commit", with no guard in reach because
/// [`revert_paths`](crate::ports::GitWrite::revert_paths) refuses resurrections only
/// after the gate fails.
///
/// Dropping it loses no refusal. The extra question `--index` asked — "does the index
/// agree too?" — is still answered, with the same stderr and still before a single byte
/// is written, by [`apply_argv`], which keeps the flag: an index holding a staged
/// version of its own refuses the *real* apply with rc=1 `does not match index`, tree
/// untouched (`.tmp/r42-guard/gate3.txt` S14/S16). So the gate now reads and the write
/// still checks, which is the arrangement the pair was always meant to have.
///
/// This is the *first* gate, and its rc=1 is not yet a refusal: it is also what a
/// merge revert of a still-mergeable commit looks like, which [`merge_check_argv`]
/// then decides. Only the pair together is an answer.
pub fn gate_argv(patch_path: &str) -> Vec<String> {
    let mut argv = pinned("apply");
    argv.push("--reverse".to_string());
    argv.push("--binary".to_string());
    argv.push("--check".to_string());
    argv.push(patch_path.to_string());
    argv
}

/// Mergeability pre-check: same reversal, resolved by git's 3-way merge, into a
/// **scratch copy** of the index.
///
/// This is what `git revert` does and what a context patch cannot: when a later
/// commit edited other lines of the same file, `--check` above reports
/// `error: patch failed: <path>:1` while the reversal is still perfectly
/// resolvable. Measured (`.tmp/r41-3wayprobe/scratch.sh`):
/// - plain `--check` on that state: **rc=1** `patch does not apply`;
/// - `--3way --cached` on a scratch index: **rc=0** `Applied patch to 'f.txt'
///   cleanly.` for the mergeable case and **rc=1** `U f.txt` for a genuinely
///   conflicting one — and in both runs `git status --porcelain` stayed empty and
///   the file kept its bytes, which is the whole reason for the scratch copy;
/// - `--check` **with** `--3way` is useless as a gate: rc=0 even when the real
///   apply conflicts, printing `Applied patch to 'f.txt' with conflicts.`
///
/// `--cached` and `GIT_INDEX_FILE` are a pair, never optional: without them the
/// same argv writes conflict markers into the user's work tree and `UU` stages into
/// the real index — measured rc=1 with `<<<<<<< ours` left inside the file, which no
/// sequencer state would let us undo (`REVERT_HEAD` is never created here). The
/// caller therefore points `GIT_INDEX_FILE` at a copy of `repo.index().path()` and
/// drops it afterwards; nothing but this argv may touch it.
pub fn merge_check_argv(patch_path: &str) -> Vec<String> {
    let mut argv = pinned("apply");
    argv.push("--reverse".to_string());
    argv.push("--cached".to_string());
    argv.push("--binary".to_string());
    argv.push("--3way".to_string());
    argv.push(patch_path.to_string());
    argv
}

/// Environment pair for [`merge_check_argv`]: the scratch index, and nothing else.
///
/// `GIT_INDEX_FILE` is exported rather than passed as `-c core.indexFile=…` because
/// the latter does not exist — the index path is an environment override in git's
/// CLI, and `apply` reads it before it reads the repository's `.git` directory.
pub const INDEX_FILE_ENV: &str = "GIT_INDEX_FILE";

/// Reverse the patch into the index (and the work tree), no commit.
///
/// `--binary` must be repeated here: probe20 B1 shows a `--binary` patch
/// reverse-applied **without** `--binary` still returns rc=0 and deletes the file —
/// a silent content loss on the far side of the pipe.
///
/// `--index` stays, and it is a check as much as a staging instruction: an index that
/// holds a staged version of its own refuses this argv with rc=1 `does not match index`
/// before anything is written (`.tmp/r42-guard/gate3.txt` S14/S16, both spellings of the
/// real apply). [`gate_argv`] no longer asks that question, so this is where the answer
/// comes from — keep the flag here when touching either builder.
pub fn apply_argv(patch_path: &str) -> Vec<String> {
    apply_base(patch_path)
}

/// [`apply_argv`] plus git's 3-way merge, for the patch [`merge_check_argv`] proved
/// mergeable.
///
/// Run only *after* that check succeeded, because this is the argv that writes
/// markers when it cannot merge. The check and this call are the same patch, same
/// index content and same merge base, so an rc=0 check followed by a non-zero apply
/// means the repository changed underneath us — an honest `revert.failed`, not a
/// conflict the user caused. Measured (`.tmp/r41-3wayprobe/scratch.sh` CASE 3): a
/// clean 3-way apply lands **one stage-0 entry** (`git ls-files -s` shows no
/// conflict stages), so the commit lane that follows sees an ordinary staged change.
pub fn merge_apply_argv(patch_path: &str) -> Vec<String> {
    let mut argv = apply_base(patch_path);
    argv.insert(argv.len() - 1, "--3way".to_string());
    argv
}

/// The apply shape shared by [`apply_argv`] and [`merge_apply_argv`].
fn apply_base(patch_path: &str) -> Vec<String> {
    let mut argv = pinned("apply");
    argv.push("--reverse".to_string());
    argv.push("--index".to_string());
    argv.push("--binary".to_string());
    argv.push(patch_path.to_string());
    argv
}

/// Read the raw subject of `id` into `out_path`.
///
/// `--output` is required, not an optimisation: stdout is trimmed by the process
/// helper, and a subject may legitimately start with a tab (probe19 S1 preserves the
/// leading tab through `--output`, 18 bytes) or be empty (probe19 S3: **1 byte**
/// `\n`). Decoding happens in [`subject_line_from_bytes`].
///
/// `--first-parent` is what makes `--output` usable at all on a merge commit.
/// `git show -s` on a merge still selects *combined diff* mode, and git refuses that
/// pairing outright: `fatal: combined diff and '--output' cannot be used together`,
/// rc=128 with no file written (`.tmp/r41-subjprobe.log`, a real divergent merge —
/// 3 tokens on `rev-list --parents`). `--first-parent` leaves combined mode, so the
/// whole lane works for one shape of commit. It cannot change the answer it prints:
/// `%s` reads the commit object, not a diff, and the probe shows the same
/// `merge "quoted" subject\n` bytes with and without the flag, and the same bytes on
/// an ordinary commit (`--diff-merges=off` and `-m --first-parent` also clear the
/// refusal; `--first-parent` is the spelling the sibling `show_argv`/`listing_argv`
/// already use, so the lane keeps one shape for every commit). `log -1 --format=%s
/// --output=` works on a merge, but `log` walks — the flag is the smaller change and
/// keeps every call in this module on `show`.
pub fn subject_argv(id: &str, out_path: &str) -> Vec<String> {
    let mut argv = pinned("show");
    argv.push("-s".to_string());
    argv.push("--format=%s".to_string());
    argv.push("--first-parent".to_string());
    argv.push(format!("--output={out_path}"));
    argv.push(id.to_string());
    argv
}

/// Turn the bytes of `subject_argv` into the single line git puts after `Revert `.
///
/// `--format=%s` yields the first line plus one `\n` (probe19 S1/S3), so at most one
/// trailing newline is stripped; a subject that is itself whitespace keeps its bytes
/// because git keeps them (`git revert` of a tab-prefixed subject quotes the tab).
pub fn subject_line_from_bytes(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.strip_suffix('\n').unwrap_or(text.as_ref()).to_string()
}

/// `Revert "<subject>"` — the subject is quoted **verbatim**.
///
/// Measured against git's own output (probe15 P*, probe19 M1/S2, probe87): embedded
/// `"` are not escaped (`a"b"c` → `Revert "a"b"c"`), a leading tab survives, CJK
/// survives, `%` and `\` stay literal and only the first line is taken. Reproducing
/// git's wording is the point: a branch can contain both git-authored whole-commit
/// reverts and ours, and `git log` must not read like two tools were used (DESIGN
/// D14/D44: no invented third wording).
///
/// One deliberate divergence: git swaps the word to `Reapply` when the subject it is
/// reverting already *is* a revert subject — measured (probe88, 11 shapes) as exactly
/// `Revert "` + at least one more `"` + end-of-subject, case-sensitive, no leading
/// whitespace, so `Revert x`, `revert "x"`, `Revert  "x"` and `XRevert "x"` all stay
/// `Revert`. We keep `Revert` regardless, because this lane can revert a **subset** of
/// a commit: `Reapply` would claim the whole commit is back when it is not, which is a
/// stronger promise than the operation delivers.
pub fn revert_subject(subject: &str) -> String {
    format!("Revert \"{subject}\"")
}

/// `This reverts commit <40-hex>.` — the body git writes, measured verbatim
/// (probe19 M1: `…\n\nThis reverts commit e6d48b1d8edf8e5059d893ba40f6ae6ecd26f1e3.\n`).
/// git stores the **full** hex here, never an abbreviation, and always the period.
pub fn revert_body(id: &Oid) -> String {
    format!("This reverts commit {}.", id.to_hex())
}

/// True when the part-of note would be the message's **last** paragraph.
///
/// `git commit -s` (and our sign-off path) appends its trailer after `trim_end()`, so
/// a trailer-only message stays a trailer block; but a *prose* paragraph after the
/// trailers would sit below them and read as part of the trailer block. The caller
/// decides, because only it knows whether a sign-off will be added.
pub const fn part_of_note_is_last(sign_off: bool) -> bool {
    !sign_off
}

/// A trailer-safe single line: fold every CR/LFF-adjacent newline to a space.
///
/// An untrimmed newline inside a `key: value` line would end the trailer block early
/// and silently turn the rest of the value into body prose.
fn trailer_value(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_string()
}

/// The `X-Git-Revert-Paths:` trailer naming a path subset revert.
///
/// Trailer form (not a prose paragraph) because a subset may span hundreds of files:
/// putting a file list in the body would bury the `This reverts commit` line that
/// tools and humans scan for. Trailer keys are `([A-Za-z0-9-]+: )` per
/// `git interpret-trailers`, and the value must be one line.
pub fn part_of_trailer(paths: &[RepoPath]) -> String {
    let names = paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!("X-Git-Revert-Paths: {}", trailer_value(&names))
}

/// Compose the message of a subset-revert commit.
///
/// Shape is git's own revert message — [`revert_subject`], blank line,
/// [`revert_body`] — plus, when `part_of` is [`Some`], the [`part_of_trailer`] as the
/// last paragraph. The caller passes `None` when a sign-off will be appended (see
/// [`part_of_note_is_last`]). No trailing blank line: git stores a single `\n`
/// (probe19 M1 `cat-file` tail) and the commit lane owns final newline normalisation.
pub fn commit_message(subject: &str, id: &Oid, part_of: Option<&[RepoPath]>) -> String {
    let mut message = format!("{}\n\n{}\n", revert_subject(subject), revert_body(id));
    if let Some(paths) = part_of.filter(|paths| !paths.is_empty()) {
        message.push('\n');
        message.push_str(&part_of_trailer(paths));
        message.push('\n');
    }
    message
}

/// The rename pairs inside an **unfiltered** `-z` name-status listing.
///
/// A rename row is `R<score>\0<old>\0<new>\0` (probe18 L2b); every other row is
/// `<status>\0<path>\0`. Rows are consumed left to right so a copy row (`C…`, same
/// shape) cannot desynchronise the walk. Status letters are matched on their first
/// byte because a rename can carry a merge-style two-letter status (`R1\0…`).
pub fn expand_renames(listing: &[u8]) -> Vec<(RepoPath, RepoPath)> {
    let mut pairs = Vec::new();
    let mut records = listing.split(|byte| *byte == 0);
    while let Some(status) = records.next() {
        if status.is_empty() {
            continue;
        }
        let Some(old) = records.next().and_then(path_of) else {
            break;
        };
        if status[0] == b'R' || status[0] == b'C' {
            let Some(new) = records.next().and_then(path_of) else {
                break;
            };
            pairs.push((old, new));
        }
    }
    pairs
}

/// Paths to hand to [`show_argv`] so the patch covers `selection` completely.
///
/// Two rules, both from trap 1:
/// - **Refuse before expanding.** A selected path absent from the unfiltered listing
///   makes `git show` exit **128** with `fatal: pathspec '…' did not match any files`
///   (probe13 N1) — including the case where it was deleted *after* the commit. That
///   is the same `E_PATHSPEC_NO_MATCH`/`revert.no_file_changes` answer as an empty
///   patch, and answering it here keeps a 128 with a "pathspec" word in it out of the
///   user's face. A **directory** selection is checked with prefix matching
///   ([`RepoPath::starts_with_path`], probe20 N4 expands below a directory) because a
///   directory is absent from the listing by definition.
/// - **Carry both sides of every rename** whose either side is in scope, so the patch
///   says `rename from`/`rename to` and the reverse is a rename in place of content
///   destruction. Renaming a path *out of* the selection still drags its old name
///   along: a one-sided patch is never safe.
///
/// Returns the paths sorted and de-duplicated (git's own listing order is unrelated to
/// the user's click order), or the offending path as `Err`.
pub fn expand_selection(listing: &[u8], selection: &[RepoPath]) -> Result<Vec<RepoPath>, RepoPath> {
    let touched = listing_paths(listing);
    let mut in_scope = Vec::new();
    for path in selection {
        let hit = touched
            .iter()
            .any(|touched| touched == path || touched.starts_with_path(path));
        if !hit {
            return Err(path.clone());
        }
        in_scope.push(path.clone());
    }
    for (old, new) in expand_renames(listing) {
        let old_in = in_scope
            .iter()
            .any(|path| path == &old || old.starts_with_path(path));
        let new_in = in_scope
            .iter()
            .any(|path| path == &new || new.starts_with_path(path));
        if old_in || new_in {
            in_scope.push(old);
            in_scope.push(new);
        }
    }
    in_scope.sort_by(|a, b| a.display().cmp(b.display()));
    in_scope.dedup();
    Ok(in_scope)
}

/// Every path a `-z` name-status listing mentions, renames contributing both sides.
pub fn listing_paths(listing: &[u8]) -> Vec<RepoPath> {
    let mut paths = Vec::new();
    let mut records = listing.split(|byte| *byte == 0);
    while let Some(status) = records.next() {
        if status.is_empty() {
            continue;
        }
        let is_pair = status[0] == b'R' || status[0] == b'C';
        let Some(old) = records.next().and_then(path_of) else {
            break;
        };
        paths.push(old);
        if is_pair {
            let Some(new) = records.next().and_then(path_of) else {
                break;
            };
            paths.push(new);
        }
    }
    paths
}

/// `-- <literal pathspec>` arguments, or nothing for an empty selection.
///
/// The empty case returns empty rather than panicking: the *commit* lane reads its
/// message through this module without a path subset, and an empty pathspec means
/// "the whole commit", never "no paths" — see the callers, which refuse an empty
/// subset before reaching here (`git show --format= <id> --` is not a subset at all).
pub fn pathspec_args(paths: &[RepoPath]) -> Vec<String> {
    let mut args = Vec::with_capacity(paths.len() + 1);
    if paths.is_empty() {
        return args;
    }
    args.push("--".to_string());
    args.extend(
        paths
            .iter()
            .map(|path| format!("{PATHSPEC_LITERAL}{}", path.display())),
    );
    args
}

fn pinned(subcommand: &str) -> Vec<String> {
    let mut argv = CONFIG_PINS
        .iter()
        .map(|s| (*s).to_string())
        .collect::<Vec<_>>();
    argv.push(subcommand.to_string());
    argv
}

fn path_of(bytes: &[u8]) -> Option<RepoPath> {
    if bytes.is_empty() {
        return None;
    }
    Some(RepoPath::from_git_output(
        String::from_utf8_lossy(bytes).into_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(items: &[&str]) -> Vec<RepoPath> {
        items
            .iter()
            .map(|item| RepoPath::new(*item).expect("test path"))
            .collect()
    }

    /// probe18 L1: `--format=` + `--name-status -z` still yields `A\0two.txt\0`.
    fn listing_a_two() -> Vec<u8> {
        b"A\0two.txt\0".to_vec()
    }

    /// probe20 N1c, verbatim: 2 renames + 1 modify, unfiltered.
    fn listing_renames() -> Vec<u8> {
        b"R100\0docs/deep.txt\0docs/deep-renamed.txt\0R100\0one.txt\0renamed/one-moved.txt\0M\0two.txt\0"
            .to_vec()
    }

    #[test]
    fn listing_argv_pins_config_and_avoids_pathspec() {
        let argv = listing_argv("abc", "/tmp/list");
        // Asserted against CONFIG_PINS rather than raw slots: the pin list is one
        // constant precisely so a new pin cannot be added without a call site
        // breaking, and slot indices would make every addition look like a bug here.
        let head = CONFIG_PINS.len();
        assert_eq!(&argv[..head], CONFIG_PINS.as_slice());
        assert_eq!(argv[head], "show");
        assert!(argv.contains(&"--name-status".to_string()));
        assert!(argv.contains(&"-z".to_string()));
        assert!(argv.contains(&"--first-parent".to_string()));
        assert!(argv.contains(&"--output=/tmp/list".to_string()));
        assert!(argv.contains(&"abc".to_string()));
        assert!(
            !argv.contains(&"--".to_string()),
            "the listing must be unfiltered or rename pairing is lost"
        );
    }

    #[test]
    fn show_argv_carries_binary_output_and_literal_pathspecs() {
        let argv = show_argv("abc", &paths(&["a.txt", "b.txt"]), "/tmp/p.diff");
        let position = argv.iter().position(|a| a == "abc").expect("id");
        assert!(
            argv[..position].contains(&"--output=/tmp/p.diff".to_string()),
            "--output must precede the revision: {argv:?}"
        );
        assert!(argv.contains(&"--format=".to_string()));
        assert!(argv.contains(&"--no-color".to_string()));
        assert!(argv.contains(&"--binary".to_string()));
        assert_eq!(
            &argv[argv.iter().position(|a| a == "--").unwrap()..],
            ["--", ":(literal)a.txt", ":(literal)b.txt",]
        );
    }

    #[test]
    fn every_diff_reading_pins_rename_detection_and_first_parent() {
        // One spelling for merges and non-merges alike (probe17 A3/A4, probe22 E4):
        // a call site that had to decide would eventually decide wrong, and a merge
        // read without it answers "no diff" — indistinguishable from "no changes".
        for argv in [
            show_argv("m", &paths(&["a.txt"]), "/tmp/p.diff"),
            listing_argv("m", "/tmp/l"),
        ] {
            assert!(
                argv.contains(&"--first-parent".to_string()),
                "{argv:?} would report a merge as having no diff"
            );
            assert!(
                argv.windows(2)
                    .any(|w| w[0] == "-c" && w[1] == "diff.renames=true"),
                "{argv:?} would lose rename pairing under diff.renames=false"
            );
        }
    }

    #[test]
    fn the_context_gate_asks_git_to_read_and_nothing_else() {
        let argv = gate_argv("/tmp/p.diff");
        assert_eq!(argv[CONFIG_PINS.len()], "apply");
        assert!(argv.contains(&"--reverse".to_string()));
        assert!(argv.contains(&"--binary".to_string()));
        assert!(argv.contains(&"--check".to_string()));
        assert_eq!(argv.last().map(String::as_str), Some("/tmp/p.diff"));
        assert!(
            !argv.iter().any(|a| a.contains("3way") || a == "-3"),
            "--check without --3way is the only reading whose rc=1 already means no: {argv:?}"
        );
        // The one flag this lane removed on purpose. `--index` turns the pre-flight into
        // a write: measured, it restores a work-tree-deleted file from the index — rc=0
        // with a clean `git status`, and on a mergeable shape it restores the file while
        // still returning the refusing rc=1 (`.tmp/r42-guard/matrix.txt` S2/S3,
        // `gate2.txt` S12). Nothing here needs the index to be consulted: the index
        // check belongs to the argv that writes, and `apply_argv` keeps it.
        assert!(
            !argv.contains(&"--index".to_string()),
            "a pre-flight that mutates the work tree voids the confirm dialog's promise \
             and resurrects deletions on the branch that has no guard: {argv:?}"
        );
    }

    #[test]
    fn the_plain_apply_asks_for_no_merge_and_no_check() {
        let argv = apply_argv("/tmp/p.diff");
        assert_eq!(argv[CONFIG_PINS.len()], "apply");
        assert!(argv.contains(&"--reverse".to_string()));
        assert!(argv.contains(&"--index".to_string()));
        assert!(argv.contains(&"--binary".to_string()));
        assert_eq!(argv.last().map(String::as_str), Some("/tmp/p.diff"));
        assert!(!argv.contains(&"--check".to_string()));
        assert!(
            !argv.iter().any(|a| a.contains("3way") || a == "-3"),
            "the cheap lane must stay context-only: {argv:?}"
        );
    }

    #[test]
    fn the_mergeability_check_writes_only_to_the_scratch_index() {
        let argv = merge_check_argv("/tmp/p.diff");
        assert_eq!(argv[CONFIG_PINS.len()], "apply");
        assert!(argv.contains(&"--reverse".to_string()));
        assert!(argv.contains(&"--binary".to_string()));
        assert!(argv.contains(&"--3way".to_string()));
        assert_eq!(argv.last().map(String::as_str), Some("/tmp/p.diff"));
        // The pair that makes the check side-effect-free. `--index` here would put
        // markers in the work tree; `--check --3way` would answer rc=0 for a conflict
        // (both measured, `.tmp/r41-3wayprobe/scratch.sh`), so either substitution
        // silently converts a refusal into corrupted user files.
        assert!(argv.contains(&"--cached".to_string()));
        assert!(
            !argv.contains(&"--index".to_string()),
            "--index would write conflict markers into the user's work tree: {argv:?}"
        );
        assert!(
            !argv.contains(&"--check".to_string()),
            "--check with --3way reports rc=0 for a conflicting patch: {argv:?}"
        );
        assert_eq!(INDEX_FILE_ENV, "GIT_INDEX_FILE");
    }

    #[test]
    fn the_merge_apply_is_the_plain_apply_plus_three_way() {
        let plain = apply_argv("/tmp/p.diff");
        let merged = merge_apply_argv("/tmp/p.diff");
        // One flag apart, and still last-on-the-line patch path with --index: the
        // staged-oracle and the commit lane downstream are identical for both lanes.
        assert_eq!(merged.len(), plain.len() + 1);
        let differing = plain
            .iter()
            .zip(merged.iter())
            .position(|(a, b)| a != b)
            .expect("exactly one inserted flag");
        assert_eq!(merged[differing], "--3way");
        assert_eq!(plain[differing], "/tmp/p.diff");
        assert_eq!(merged.last().map(String::as_str), Some("/tmp/p.diff"));
        assert!(merged.contains(&"--index".to_string()));
        assert!(merged.contains(&"--binary".to_string()));
        assert!(!merged.contains(&"--check".to_string()));
    }

    #[test]
    fn empty_selection_produces_no_pathspec_separator() {
        assert!(pathspec_args(&[]).is_empty());
    }

    #[test]
    fn listing_paths_reads_both_sides_of_a_rename() {
        let found = listing_paths(&listing_renames());
        assert_eq!(
            found
                .iter()
                .map(|p| p.display())
                .collect::<Vec<_>>()
                .join(","),
            "docs/deep.txt,docs/deep-renamed.txt,one.txt,renamed/one-moved.txt,two.txt"
        );
        assert_eq!(listing_paths(&listing_a_two()), paths(&["two.txt"]));
    }

    #[test]
    fn expand_renames_pairs_only_rename_and_copy_rows() {
        let pairs = expand_renames(&listing_renames());
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].0.display(), "docs/deep.txt");
        assert_eq!(pairs[1].1.display(), "renamed/one-moved.txt");
        assert!(expand_renames(&listing_a_two()).is_empty());
        // A copy row has the same three-field shape and must not desynchronise the
        // walk of the rows that follow it.
        let mixed = b"C75\0src/a.rs\0src/b.rs\0M\0two.txt\0";
        let pairs = expand_renames(mixed);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].1.display(), "src/b.rs");
        assert_eq!(listing_paths(mixed).len(), 3);
    }

    #[test]
    fn expand_renames_survives_truncated_and_empty_input() {
        // A truncated last field must not panic: the caller treats an unparsable
        // listing as "this commit changed nothing", never as a partial answer.
        assert!(expand_renames(b"").is_empty());
        assert!(expand_renames(b"R100\0a\0").is_empty());
        assert!(expand_renames(b"R100\0").is_empty());
    }

    #[test]
    fn expand_selection_refuses_a_path_the_commit_never_touched() {
        // probe13 N1: `git show <id> -- <absent>` is rc=128 `fatal: pathspec '…' did
        // not match any files`; we answer with the business code instead.
        let err = expand_selection(&listing_a_two(), &paths(&["gone.txt"])).unwrap_err();
        assert_eq!(err.display(), "gone.txt");
    }

    #[test]
    fn expand_selection_adds_the_partner_of_a_selected_rename() {
        // probe20 N2: both sides in the pathspec is what makes the reverse a rename.
        let expanded = expand_selection(&listing_renames(), &paths(&["one.txt"])).unwrap();
        assert_eq!(
            expanded.iter().map(|p| p.display()).collect::<Vec<_>>(),
            ["one.txt", "renamed/one-moved.txt"]
        );
        // Selecting the **new** side must pull the old side too (probe18 L3: one-sided
        // new-side patches read `new file mode` and destroy content on apply).
        let expanded =
            expand_selection(&listing_renames(), &paths(&["renamed/one-moved.txt"])).unwrap();
        assert_eq!(
            expanded.iter().map(|p| p.display()).collect::<Vec<_>>(),
            ["one.txt", "renamed/one-moved.txt"]
        );
    }

    #[test]
    fn expand_selection_leaves_unrelated_renames_out() {
        let expanded = expand_selection(&listing_renames(), &paths(&["two.txt"])).unwrap();
        assert_eq!(
            expanded.iter().map(|p| p.display()).collect::<Vec<_>>(),
            ["two.txt"]
        );
    }

    #[test]
    fn expand_selection_accepts_a_directory_and_pulls_renames_inside_it() {
        // probe20 N4: `:(literal)docs` expands below the directory; the directory
        // itself is never a listing row, so membership must be a prefix test.
        // The directory stays in the result on purpose: the listing only shows
        // rename pairs here, so dropping it would silently limit the patch to the
        // two renamed files and leave every other change under `docs` untouched
        // while the UI still reported "docs reverted".
        let expanded = expand_selection(&listing_renames(), &paths(&["docs"])).unwrap();
        assert_eq!(
            expanded.iter().map(|p| p.display()).collect::<Vec<_>>(),
            ["docs", "docs/deep-renamed.txt", "docs/deep.txt"]
        );
    }

    #[test]
    fn expand_selection_deduplicates_a_selected_rename_pair() {
        let expanded = expand_selection(
            &listing_renames(),
            &paths(&["one.txt", "renamed/one-moved.txt"]),
        )
        .unwrap();
        assert_eq!(expanded.len(), 2);
    }

    #[test]
    fn expand_selection_handles_non_ascii_names() {
        // probe18 L5: the listing carries raw UTF-8 (core.quotePath=false).
        let name = "docs/\u{4e2d}\u{6587}-2.txt";
        let listing = format!("A\0{name}\0").into_bytes();
        let expanded = expand_selection(&listing, &paths(&[name])).unwrap();
        assert_eq!(expanded[0].display(), name);
        assert!(expand_selection(&listing, &paths(&["docs/other.txt"])).is_err());
    }

    #[test]
    fn subject_bytes_strip_exactly_one_newline() {
        assert_eq!(
            subject_line_from_bytes(b"\t   tabbed subject\n"),
            "\t   tabbed subject"
        );
        assert_eq!(subject_line_from_bytes(b"plain"), "plain");
        // probe19 S3: an empty message is the single byte `\n` ⇒ empty subject.
        assert_eq!(subject_line_from_bytes(b"\n"), "");
        assert_eq!(subject_line_from_bytes(b""), "");
        // A subject that ends in real whitespace keeps it: git quotes it verbatim.
        assert_eq!(subject_line_from_bytes(b"trailing \n"), "trailing ");
    }

    #[test]
    fn subject_quotes_the_original_verbatim() {
        // probe19 S2 + probe87: CJK, quotes, `%` and `\` all reach the message
        // unchanged. probe87 is the direct check that git never escapes: it writes
        // `Revert "a"b"c"` for the subject `a"b"c`, so escaping here would put
        // backslashes in a log line git itself would not have produced.
        assert_eq!(
            revert_subject("登录\"页面 %s \\path"),
            "Revert \"登录\"页面 %s \\path\""
        );
        // probe15 + probe88: git flips the word to `Reapply` when it recognises a
        // whole-commit revert, and we deliberately keep `Revert` because ours may be
        // a partial revert — claiming `Reapply` would promise that the whole commit
        // is back (DESIGN D14/D44 forbids inventing a stronger claim than we deliver).
        assert_eq!(
            revert_subject("Revert \"add login page\""),
            "Revert \"Revert \"add login page\"\""
        );
    }

    #[test]
    fn body_names_the_full_hex_with_a_period() {
        // probe19 M1, measured from git's own revert.
        let id = Oid::from_hex("e6d48b1d8edf8e5059d893ba40f6ae6ecd26f1e3").unwrap();
        assert_eq!(
            revert_body(&id),
            "This reverts commit e6d48b1d8edf8e5059d893ba40f6ae6ecd26f1e3."
        );
    }

    #[test]
    fn message_matches_git_shape_with_no_trailing_blank_line() {
        let id = Oid::from_bytes([0x01; 20]);
        let message = commit_message("add login page", &id, None);
        assert_eq!(
            message,
            "Revert \"add login page\"\n\nThis reverts commit 0101010101010101010101010101010101010101.\n"
        );
        // probe19 E1: git itself writes `Revert ""` for an empty subject.
        let empty = commit_message("", &id, None);
        assert!(
            empty.starts_with("Revert \"\"\n\n"),
            "empty subject must degrade like git: {empty:?}"
        );
    }

    #[test]
    fn message_appends_the_path_trailer_as_its_own_paragraph() {
        let id = Oid::from_bytes([0x02; 20]);
        let message = commit_message("t", &id, Some(&paths(&["b.txt", "a/c.txt"])));
        let lines = message.lines().collect::<Vec<_>>();
        assert_eq!(lines[0], "Revert \"t\"");
        assert_eq!(lines[1], "");
        assert!(lines[2].starts_with("This reverts commit "));
        assert_eq!(lines[3], "");
        assert_eq!(lines[4], "X-Git-Revert-Paths: b.txt, a/c.txt");
        assert!(message.ends_with("a/c.txt\n"));
        assert!(!message.ends_with("\n\n"));
        // An empty subset means "whole commit": no trailer, no empty paragraph.
        assert!(!commit_message("t", &id, Some(&[])).contains("X-Git-Revert-Paths"));
    }

    #[test]
    fn trailer_value_can_never_break_the_trailer_block() {
        let note = part_of_trailer(&paths(&["a\nb.txt", "c  d.txt"]));
        assert_eq!(note, "X-Git-Revert-Paths: a b.txt, c d.txt");
        assert_eq!(note.lines().count(), 1);
    }

    #[test]
    fn part_of_note_yields_to_an_appended_sign_off() {
        assert!(!part_of_note_is_last(true));
        assert!(part_of_note_is_last(false));
    }
}
