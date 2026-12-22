//! Reading the sequencer's pause markers out of the resolved git dir.
//!
//! [`crate::domain::rebase::classify_rebase_pause`] decides what a pause *means* and
//! stays std-only, which leaves it unable to open the files it reasons about. This
//! module is that missing half: one implementation shared by every read adapter, so
//! `gix`, the CLI fallback and any later engine cannot disagree about whether the
//! user is standing on an `edit` stop — the state where the conflict banner's Skip
//! button destroys staged work (see the type-level note on `RebasePause`).
//!
//! Deliberately not `gix`'s `Repository::require_self()`: `gix` already returns the
//! resolved git dir to callers, and the CLI adapter resolves it through
//! `rev-parse --absolute-git-dir`. Both give a directory whose `rebase-merge` child is
//! the one this repository's sequencer writes, including in a linked worktree (whose
//! markers live under `.git/worktrees/<name>/`, not the shared dir) and under
//! `--separate-git-dir`.

use std::path::{Path, PathBuf};

use crate::domain::ids::OID_LEN;
use crate::domain::rebase::{classify_rebase_pause, RebasePause};

/// Upper bound on the bytes read from one marker file.
///
/// Derived, not chosen: the widest thing any marker this module reads can hold is an
/// object id plus the newline `git` appends — `stopped-sha` and `amend` are exactly
/// that, and `msgnum`/`end`/`next`/`last` are a decimal counter far shorter still. An
/// upper bound is needed rather than a plain `read_to_string` because a marker path is
/// attacker-reachable in the sense that matters here: `.git` is written by every hook,
/// filter and credential helper that runs on the user's behalf, and the cost of
/// reading it is paid on the snapshot path where the UI waits. A file larger than this
/// cannot be a valid marker, so it is reported as unreadable and the classifier
/// degrades to "no pause claimed" — the safe side, which never invents an edit state.
pub const MARKER_READ_LIMIT: u64 = (OID_LEN * 2 + 1) as u64;

/// Read the pause markers for the repository whose **resolved** git dir is `git_dir`.
///
/// "Resolved" means the directory that holds *this* worktree's `rebase-merge`:
/// `.git/worktrees/<name>` for a linked worktree, the target of `--separate-git-dir`,
/// or a plain `.git`. Passing the shared common dir instead would silently report
/// `Running` for a rebase paused in a worktree, which is why callers take it from their
/// own engine (`gix`'s `git_dir()`, the CLI's `rev-parse --absolute-git-dir`) rather
/// than joining here.
///
/// `unmerged` comes from the caller too, for the same reason it exists there: the
/// adapters already count unmerged index stages (2.10.2), and the banner must not see a
/// conflict count that disagrees with the change list beside it.
pub fn read_pause(git_dir: &Path, unmerged: bool) -> RebasePause {
    let merge = marker_dir(git_dir, "rebase-merge");
    let apply = marker_dir(git_dir, "rebase-apply");
    classify_rebase_pause(merge.as_deref(), apply.as_deref(), read_marker, unmerged)
}

/// The directory when it is a directory, `None` for absent *or* unreadable.
///
/// The unreadable case matters: a `rebase-merge` that cannot be listed is a rebase
/// whose state this process cannot see, and guessing from the directory's mere
/// existence is exactly the error the classifier forbids (the directory exists for the
/// whole run, so it would claim a pause during a replay).
fn marker_dir(git_dir: &Path, name: &str) -> Option<PathBuf> {
    let path = git_dir.join(name);
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => Some(path),
        _ => None,
    }
}

/// One marker file: `Ok(None)` when absent, `Err` when present and not readable.
///
/// Both are "absent" to the classifier; keeping them distinct here costs nothing and
/// documents the contract the classifier's own doc states. A file over
/// [`MARKER_READ_LIMIT`] fails as unreadable rather than being read and then rejected,
/// so an oversized file cannot make this path allocate.
fn read_marker(path: &Path) -> Result<Option<String>, std::io::Error> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !meta.is_file() || meta.len() > MARKER_READ_LIMIT {
        return Err(std::io::Error::other(format!(
            "{} is not a readable marker ({} bytes)",
            path.display(),
            meta.len()
        )));
    }
    let text = std::fs::read_to_string(path)?;
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::rebase::RebaseProgress;

    /// Write a scratch "git dir" holding exactly the named marker files, mirroring the
    /// byte-exact arms measured in `.tmp/r77arms` and `.tmp/r77exec`. The marker
    /// contents are given as `(name, body)`; a `None` body creates the file empty,
    /// which is how `no-reschedule-failed-exec` and `interactive` actually appear.
    fn git_dir_with(files: &[(&str, Option<&str>)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let merge = dir.path().join("rebase-merge");
        std::fs::create_dir(&merge).expect("create rebase-merge");
        for (name, body) in files {
            let text = body.unwrap_or_default();
            std::fs::write(merge.join(name), text).expect("write marker");
        }
        dir
    }

    fn full_oid(n: u8) -> String {
        let mut hex = format!("{:02x}", n);
        while hex.len() < OID_LEN * 2 {
            hex.push('0');
        }
        hex
    }

    #[test]
    fn plain_git_dir_reads_a_conflict_stop() {
        // Arm 3/5 bytes: `stopped-sha` and no `amend`, counters at 1/1, unmerged stages.
        let sha = format!("{}\n", full_oid(7));
        let dir = git_dir_with(&[
            ("stopped-sha", Some(&sha)),
            ("msgnum", Some("1\n")),
            ("end", Some("1\n")),
            ("no-reschedule-failed-exec", None),
        ]);
        assert_eq!(
            read_pause(dir.path(), true),
            RebasePause::Stopped {
                commit: Some(crate::domain::ids::Oid::from_hex(&sha).expect("fixture oid")),
                editing: None,
                progress: Some(RebaseProgress { done: 1, total: 1 }),
                unmerged: true,
            }
        );
    }

    #[test]
    fn edit_stop_reads_as_an_edit() {
        // Arm 1/C1 bytes: both markers name the same commit. This is the state the
        // destructive-action guard keys on, so the reader — not just the classifier —
        // has to get it out of a real filesystem.
        let sha = format!("{}\n", full_oid(9));
        let dir = git_dir_with(&[
            ("stopped-sha", Some(&sha)),
            ("amend", Some(&sha)),
            ("msgnum", Some("2\n")),
            ("end", Some("3\n")),
        ]);
        assert!(read_pause(dir.path(), false).is_edit_stop());
    }

    #[test]
    fn linked_worktree_markers_are_scoped_to_the_worktree_dir() {
        // A linked worktree keeps its sequencer state under
        // `.git/worktrees/<name>/`, so `read_pause` must be handed that directory.
        // Fed the shared dir instead it returns Running — exactly the bug the doc on
        // `read_pause` warns callers about, and why the argument is the resolved dir
        // rather than a joined `.git`.
        let root = tempfile::tempdir().expect("tempdir");
        let shared = root.path().join(".git");
        let worktree = shared.join("worktrees/feature");
        std::fs::create_dir_all(worktree.join("rebase-merge")).expect("worktree gitdir");
        let sha = format!("{}\n", full_oid(4));
        std::fs::write(worktree.join("rebase-merge/stopped-sha"), &sha).expect("write");
        assert_eq!(read_pause(&shared, false), RebasePause::Running);
        assert!(read_pause(&worktree, false).commit().is_some());
    }

    #[test]
    fn apply_backend_directory_reads_as_applying() {
        // Arm 6: `rebase-apply` with `next`/`last`, nothing in `rebase-merge`.
        let dir = tempfile::tempdir().expect("tempdir");
        let apply = dir.path().join("rebase-apply");
        std::fs::create_dir(&apply).expect("create rebase-apply");
        std::fs::write(apply.join("next"), "1\n").expect("next");
        std::fs::write(apply.join("last"), "4\n").expect("last");
        assert_eq!(
            read_pause(dir.path(), true),
            RebasePause::Applying {
                progress: Some(RebaseProgress { done: 1, total: 4 })
            }
        );
    }

    #[test]
    fn empty_directory_is_running() {
        // The creation window: the directory exists, nothing in it does yet.
        let dir = git_dir_with(&[]);
        assert_eq!(read_pause(dir.path(), false), RebasePause::Running);
    }

    #[test]
    fn missing_directory_is_running() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_pause(dir.path(), false), RebasePause::Running);
    }

    #[test]
    fn unreadable_marker_degrades_to_no_pause() {
        // A `stopped-sha` that cannot be read is not a pause claim. On Windows the
        // cheap way to make a file unreadable is to make the *name* a directory: the
        // classifier then sees "present but not readable" for `stopped-sha`, which the
        // classifier doc requires to fold to absent.
        let dir = tempfile::tempdir().expect("tempdir");
        let merge = dir.path().join("rebase-merge");
        std::fs::create_dir_all(&merge).expect("create rebase-merge");
        std::fs::create_dir(merge.join("stopped-sha")).expect("mask stopped-sha");
        assert_eq!(read_pause(dir.path(), true), RebasePause::Running);
    }

    #[test]
    fn oversized_marker_is_not_read() {
        // The bound is a *bound*, so the case it exists for must be exercised: a
        // `stopped-sha` of 8 KiB is not a marker, and must not become a pause or a
        // 8 KiB allocation on the snapshot path.
        let dir = tempfile::tempdir().expect("tempdir");
        let merge = dir.path().join("rebase-merge");
        std::fs::create_dir_all(&merge).expect("create rebase-merge");
        std::fs::write(merge.join("stopped-sha"), vec![b'a'; 8 * 1024]).expect("write");
        assert_eq!(read_pause(dir.path(), false), RebasePause::Running);
    }

    #[test]
    fn marker_limit_sits_exactly_on_the_widest_valid_marker() {
        // The bound is `OID_LEN * 2 + 1`, so a full oid plus the newline `git` appends
        // must land exactly on it: that one byte of slack is the newline and nothing
        // else. Asserting the relationship rather than 41 keeps the derivation a
        // derivation — if `OID_LEN` grows for SHA-256 the bound follows it, and this
        // test still proves the bound is neither looser nor tighter than the format.
        let dir = tempfile::tempdir().expect("tempdir");
        let merge = dir.path().join("rebase-merge");
        std::fs::create_dir_all(&merge).expect("create rebase-merge");
        let sha = format!("{}\n", full_oid(2));
        assert_eq!(sha.len() as u64, MARKER_READ_LIMIT);
        std::fs::write(merge.join("stopped-sha"), &sha).expect("write");
        assert!(read_pause(dir.path(), false).commit().is_some());
        // One byte longer is rejected by the bound, not by the parser: the contents are
        // still a valid oid, so a pause here would mean the limit never fired.
        std::fs::write(merge.join("stopped-sha"), format!("{sha}\n")).expect("write one longer");
        assert_eq!(read_pause(dir.path(), false), RebasePause::Running);
    }

    #[test]
    fn merge_backend_precedes_apply() {
        // Both backends present is transient at worst, and reading `rebase-merge`
        // first can only under-claim: an empty merge directory yields Running rather
        // than a pause borrowed from the other backend's counters.
        let dir = git_dir_with(&[]);
        std::fs::create_dir(dir.path().join("rebase-apply")).expect("apply dir");
        assert_eq!(read_pause(dir.path(), false), RebasePause::Running);
    }
}
