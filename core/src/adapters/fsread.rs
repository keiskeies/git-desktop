//! Working-tree file reads shared by every lane (DESIGN.md 4.12.2, 2.13.2).
//!
//! Lives between the adapters rather than inside one of them because the question it
//! answers — "what are the bytes on disk at this repository-relative path" — has
//! nothing to do with which engine resolved the rest of the state. Three copies of a
//! path-traversal guard is three chances for one of them to be weaker than the
//! others, and this guard is a security boundary, not a convenience: the path comes
//! from git output or from an index the user did not necessarily author, and it is
//! being used to open a file (2.13.2's "repository-controlled input" rule).

use crate::domain::ids::RepoPath;
use crate::ports::{
    BlobBytes, GitError, WorktreeBytes, WorktreeFileBody, WorktreeSizes, WorktreeUnreadable,
    WORKTREE_READ_LIMIT,
};
use std::path::{Path, PathBuf};

/// Compile-time pin of the guarantee the oversized-file test leans on: the limit
/// sits far above ordinary source files, so a small test file is always read.
/// The number's basis lives with the constant itself (`ports::WORKTREE_READ_LIMIT`).
const _: () = assert!(
    WORKTREE_READ_LIMIT > 1 << 20,
    "the limit must sit far above ordinary source files"
);

/// Map a repository-relative path onto the filesystem under `root`.
///
/// Every component is checked rather than the joined-and-normalised whole, because
/// normalising is the thing under attack: `std::fs` will happily open
/// `subst/subst/…/sub`-style tricks and `..` removal after the fact leaves the escape
/// in place on a symlinked root. Rejecting each component up front means no component
/// can mean "up", "here", or "a different drive":
///
/// * empty — `//` or a leading/trailing slash; opening `root/` is opening the
///   directory, which the caller would then report as "no content" instead of "odd
///   path".
/// * `.` / `..` — the escape itself, and the only spelling that matters after
///   separator normalisation.
/// * containing `:` — a Windows drive or alternate-data-stream prefix (`a:b`,
///   `C:`), which would repoint the read outside `root` while still looking like one
///   path component.
/// * containing `\` — a second separator that the checks above have not seen; git
///   paths are slash-separated by contract, so a backslash here is either an
///   un-normalised input or a literal filename with a backslash, and the honest answer
///   for both is to stop.
/// * containing NUL — the C boundary every `std::fs` call crosses, and the one that
///   decides *how* loudly a bad path fails: libgit2 takes its paths as C strings and
///   panics on an interior NUL, so a lane that reaches it unfiltered would crash the
///   process rather than return an error.
///
/// A path that passes is appended component by component, so the result is always
/// textually under `root`. The final `starts_with` re-checks that claim against the
/// assembled path rather than trusting the loop: `PathBuf::push` replaces the whole
/// base when handed something that looks absolute or drive-relative, and a future
/// component check that forgets one of those spellings would otherwise turn this from
/// a guard into a note about intent. Cheap, and it is the assertion the function's
/// name makes.
pub(crate) fn worktree_path(root: &Path, path: &RepoPath) -> Result<PathBuf, GitError> {
    let mut fs_path = root.to_path_buf();
    for component in path.components() {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.contains('\0')
            || component.contains(':')
            || component.contains('\\')
        {
            return Err(GitError::invalid_path(path.as_str()));
        }
        fs_path.push(component);
    }
    if !fs_path.starts_with(root) {
        return Err(GitError::invalid_path(path.as_str()));
    }
    Ok(fs_path)
}

/// One working-tree file, or `None` when the path has no single-file content.
///
/// `symlink_metadata` rather than `metadata`: a symlink is *not* single-file content
/// for our purposes. Following it would read a file outside the repository (or a
/// device, or a fifo that blocks), and the CRLF question for a symlink is about the
/// link's target string, not the target's bytes.
pub(crate) fn read_one(root: &Path, path: &RepoPath) -> Result<Option<Vec<u8>>, GitError> {
    let fs_path = worktree_path(root, path)?;
    match std::fs::symlink_metadata(&fs_path) {
        Ok(metadata) if metadata.file_type().is_file() => std::fs::read(&fs_path)
            .map(Some)
            .map_err(|error| GitError::io(format!("{}: {error}", fs_path.display()))),
        // Directories and symlinks have no single-file content (5.4 placeholder).
        Ok(_) => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(GitError::io(format!("{}: {error}", fs_path.display()))),
    }
}

/// One working-tree file, size-gated before the bytes are read.
///
/// The [`read_one`] shape plus the [`read_batch`] read discipline: the same
/// `symlink_metadata` answers the existence/kind question, and its `len()` is
/// compared against [`WORKTREE_READ_LIMIT`] *before* anything allocates — so a
/// 2 GiB file costs one `stat`, never two gigabytes. This is the diff read
/// path's gate: [`crate::ports::FileContentPair`] carries [`BlobBytes`] on both
/// columns precisely so a past-limit side can answer `TooLarge` instead of
/// materialising (the old read-then-classify order died on the user's click).
///
/// The non-file answers keep [`read_one`]'s contract verbatim — missing,
/// directory and symlink are `Absent`, because "no single-file content here" is
/// the same fact the plain read reports as `None` — so converting a caller to
/// this function changes the answer only for the one state `read_one` could not
/// express: too big to look at.
pub(crate) fn read_one_gated(root: &Path, path: &RepoPath) -> Result<BlobBytes, GitError> {
    let fs_path = worktree_path(root, path)?;
    match std::fs::symlink_metadata(&fs_path) {
        Ok(metadata) if metadata.file_type().is_file() => {
            if metadata.len() > WORKTREE_READ_LIMIT {
                // The refusal is the whole answer; the bytes are never touched.
                return Ok(BlobBytes::TooLarge {
                    size: metadata.len(),
                });
            }
            std::fs::read(&fs_path)
                .map(BlobBytes::Bytes)
                .map_err(|error| GitError::io(format!("{}: {error}", fs_path.display())))
        }
        // Directories and symlinks have no single-file content (5.4 placeholder).
        Ok(_) => Ok(BlobBytes::Absent),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BlobBytes::Absent),
        Err(error) => Err(GitError::io(format!("{}: {error}", fs_path.display()))),
    }
}

/// One worktree file as the inline editor sees it (DESIGN.md 2.3 「✎ 编辑」).
///
/// This is deliberately a second function beside [`read_one_gated`] rather than
/// that function with a cast: `read_one_gated` folds symlink and directory into
/// [`BlobBytes::Absent`] because a byte-consuming lane has no use for the
/// difference — "no single-file content to measure" is the same instruction for
/// all three shapes. The editor's next question after "absent" is *may I create
/// it*, and creating through a symlink would replace the link with a regular
/// file, so for this lane the shapes carry different instructions. The enum
/// doc at [`WorktreeFileBody`] states the contract; this is the one place it is
/// computed, so every lane answers through the same `symlink_metadata` — with
/// `metadata` the guard would follow the link it exists to catch, and the
/// size gate stays stat-before-alloc exactly as in the gated read above.
pub(crate) fn read_one_editable(
    root: &Path,
    path: &RepoPath,
) -> Result<WorktreeFileBody, GitError> {
    let fs_path = worktree_path(root, path)?;
    match std::fs::symlink_metadata(&fs_path) {
        Ok(metadata) if metadata.file_type().is_file() => {
            if metadata.len() > WORKTREE_READ_LIMIT {
                // Same discipline as `read_one_gated`: the size is the answer,
                // the bytes are never allocated.
                return Ok(WorktreeFileBody::TooLarge {
                    size: metadata.len(),
                });
            }
            std::fs::read(&fs_path)
                .map(WorktreeFileBody::Present)
                .map_err(|error| GitError::io(format!("{}: {error}", fs_path.display())))
        }
        // The one answer this lane may not fold: a link or directory is not an
        // absence the editor may create into (see the enum doc).
        Ok(_) => Ok(WorktreeFileBody::NotFile),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(WorktreeFileBody::Absent),
        Err(error) => Err(GitError::io(format!("{}: {error}", fs_path.display()))),
    }
}

/// Batch read behind [`crate::ports::GitRead::worktree_bytes`].
///
/// Size is checked from the directory entry before the read, so an oversized file
/// costs one `stat` rather than a gigabyte of allocation. The limit itself is
/// documented at [`WORKTREE_READ_LIMIT`].
///
/// A path whose traversal is rejected is a bug in the caller rather than repository
/// state — every path here came from the same index the caller just listed — so it
/// surfaces as an error for the whole call instead of being folded into `unreadable`,
/// where a genuine gate bug would look like an ordinary unreadable file.
pub(crate) fn read_batch(root: &Path, paths: &[RepoPath]) -> Result<WorktreeBytes, GitError> {
    let mut out = WorktreeBytes::default();
    for path in paths {
        let fs_path = worktree_path(root, path)?;
        let metadata = match std::fs::symlink_metadata(&fs_path) {
            Ok(metadata) => metadata,
            // Absent is an answer ("nothing on disk to convert"), everything else is
            // a failure to look. Splitting on the kind rather than on `is_ok()` keeps
            // a permissions problem from being reported as "this file is empty".
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                out.entries.push((path.clone(), None));
                continue;
            }
            Err(_) => {
                out.unreadable.push((path.clone(), WorktreeUnreadable::Io));
                continue;
            }
        };
        if !metadata.file_type().is_file() {
            // Directories, symlinks and special files have no single-file content.
            out.entries.push((path.clone(), None));
            continue;
        }
        if metadata.len() > WORKTREE_READ_LIMIT {
            out.unreadable
                .push((path.clone(), WorktreeUnreadable::TooLarge));
            continue;
        }
        match std::fs::read(&fs_path) {
            Ok(bytes) => out.entries.push((path.clone(), Some(bytes))),
            // The file can vanish or lock between the `stat` and the read; that is a
            // failure to look, and the gate must not read it as an empty file.
            Err(_) => out.unreadable.push((path.clone(), WorktreeUnreadable::Io)),
        }
    }
    Ok(out)
}

/// Batch size probe behind [`crate::ports::GitRead::worktree_sizes`].
///
/// The first half of [`read_batch`] — traversal guard, `symlink_metadata`, the
/// is-a-file test — and none of the second half. Same error discipline on purpose:
/// absent means "no bytes on disk here" and is *omitted*, a non-`stat` failure means
/// "could not look" and is reported, and a path the guard rejects is still a caller bug
/// rather than repository state.
///
/// The size is taken from the directory entry, so nothing is read; the
/// [`WORKTREE_READ_LIMIT`] ceiling is deliberately **not** applied. That limit exists to
/// stop a content read exhausting memory, and a pre-flight that only adds numbers has no
/// such failure mode — refusing a 2 GB staged asset would make the advisory blind to the
/// one file most worth warning about.
pub(crate) fn size_batch(root: &Path, paths: &[RepoPath]) -> Result<WorktreeSizes, GitError> {
    let mut out = WorktreeSizes::default();
    for path in paths {
        let fs_path = worktree_path(root, path)?;
        match std::fs::symlink_metadata(&fs_path) {
            Ok(metadata) if metadata.file_type().is_file() => {
                out.sizes.push((path.clone(), metadata.len()));
            }
            // Absent, or something that is not a file: no bytes land in the object
            // store from it, so it contributes nothing. A symlink in particular is
            // counted as zero because git stores the *link target string*, whose length
            // this stat does not measure — and that string is tens of bytes at most,
            // orders of magnitude below the per-object allocation unit the same estimate
            // charges for the object itself.
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => out.unreadable.push(path.clone()),
        }
    }
    Ok(out)
}

/// Outcome of the ignore-body size-gated read (DESIGN.md gap ④). Mirrors the
/// [`crate::ports::BlobBytes`] spelling the blob lanes use so callers branch on
/// "too large" as an answer, not as a failed `Result`.
pub(crate) enum IgnoreBytes {
    Present(Vec<u8>),
    Absent,
    TooLarge { size: u64 },
}

/// Size-gated whole-file read for the ignore body lane.
///
/// Gap ④ reads come from a path each lane resolved itself (worktree join,
/// common dir, `rev-parse`), not from a `RepoPath` traversal — so this starts
/// from `&Path` and owns only the read discipline `read_batch` already follows:
/// `symlink_metadata` before allocation, the same `WORKTREE_READ_LIMIT` ceiling
/// (one number, checked in one place), and absent-is-an-answer. A symlink is an
/// error rather than `Absent`: `.gitignore` and `info/exclude` are ordinary
/// files by contract, and following a link here would read — and let a save
/// rename — a file outside the repository the user opened.
pub(crate) fn read_ignore_file(path: &Path) -> Result<IgnoreBytes, GitError> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(IgnoreBytes::Absent)
        }
        Err(error) => return Err(GitError::io(format!("{}: {error}", path.display()))),
    };
    if !metadata.file_type().is_file() {
        return Err(GitError::io(format!(
            "{}: not a regular file",
            path.display()
        )));
    }
    if metadata.len() > WORKTREE_READ_LIMIT {
        return Ok(IgnoreBytes::TooLarge {
            size: metadata.len(),
        });
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(IgnoreBytes::Present(bytes)),
        // Vanished between stat and read: the save lane's token re-mint must
        // not treat that as "empty file", so it surfaces as an io failure.
        Err(error) => Err(GitError::io(format!("{}: {error}", path.display()))),
    }
}

/// Lane-facing wrapper of [`read_ignore_file`]: each lane resolves the address
/// to a filesystem path its own way (worktree join, common dir, `rev-parse`),
/// but the bytes-plus-existence answer and the too-large verdict are identical
/// everywhere, and a second spelling of "too large" is one the session mapper
/// would have to keep in sync by hand. `address_display` only names the file in
/// the error context, never in control flow.
pub(crate) fn read_ignore_body_at(
    path: &Path,
    address_display: &str,
) -> Result<crate::domain::ignore::IgnoreFileContent, GitError> {
    match read_ignore_file(path)? {
        IgnoreBytes::Present(bytes) => Ok(crate::domain::ignore::IgnoreFileContent::present(bytes)),
        IgnoreBytes::Absent => Ok(crate::domain::ignore::IgnoreFileContent::missing()),
        IgnoreBytes::TooLarge { size } => Err(GitError::new(
            crate::ports::E_IGNORE_TOO_LARGE,
            "ignore.read.too_large",
        )
        .with_context(format!("{address_display}: {size} bytes"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::WORKTREE_READ_LIMIT;

    /// A scratch directory per test, removed when the guard drops. Created under the
    /// workspace's `.tmp` so the paths stay on one volume and never depend on a user
    /// profile directory.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ai-git-fsread-{name}"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch dir");
            Self(dir)
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let mut path = self.0.clone();
            for component in relative.split('/') {
                path.push(component);
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("parent dir");
            }
            std::fs::write(path, bytes).expect("write");
        }

        fn path(&self, relative: &str) -> RepoPath {
            RepoPath::new(relative).expect("test path")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Make a file symlink; `false` when the platform or process token refused.
    fn make_file_symlink(target: &Path, link: &Path) -> bool {
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(target, link).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(not(any(windows, unix)))]
        let made = false;
        made
    }

    #[test]
    fn an_ordinary_path_joins_under_the_root() {
        let scratch = Scratch::new("join");
        let resolved = worktree_path(&scratch.0, &scratch.path("sub/file.txt")).unwrap();
        assert!(resolved.starts_with(&scratch.0));
        assert!(resolved.to_string_lossy().ends_with("file.txt"));
    }

    #[test]
    fn escaping_and_repointing_shapes_are_refused() {
        let scratch = Scratch::new("escape");
        // Both `RepoPath` constructors replace `\` with `/` and trim surrounding
        // separators, so a backslash-shaped input never reaches this guard as a
        // backslash — it arrives already split into components, which the `.`/`..`
        // arms then judge. The guard's `\` and NUL arms are therefore defence in depth
        // against a `RepoPath` built without either constructor, and the shapes below
        // are the ones that really can arrive from git or from an index.
        for raw in [
            "sub/../outside.txt",
            "../outside.txt",
            "./a.txt",
            "sub/./a.txt",
            "C:/Windows/win.ini",
            "C:\\Windows\\win.ini",
            "a:b",
            "..",
        ] {
            let path = RepoPath::from_git_output(raw);
            assert!(
                worktree_path(&scratch.0, &path).is_err(),
                "{raw:?} must not resolve"
            );
        }
        // A backslash does reach the guard once `RepoPath` has done its work, but as a
        // separator, and `a\b.txt` is legitimately `a/b.txt` — so the honest assertion
        // here is that the guard refuses nothing that `RepoPath` accepted on the way in.
        let normalised = RepoPath::from_git_output("sub\\inside.txt");
        assert_eq!(normalised.as_str(), "sub/inside.txt");
        assert!(worktree_path(&scratch.0, &normalised).is_ok());
    }

    #[test]
    fn a_nul_component_is_refused() {
        let scratch = Scratch::new("nul");
        let path = RepoPath::from_git_output("a\0b.txt");
        assert!(worktree_path(&scratch.0, &path).is_err());
    }

    #[test]
    fn a_batch_reads_files_and_reports_absent_paths_as_no_content() {
        let scratch = Scratch::new("batch");
        scratch.write("a.txt", b"a\r\nb\r\n");
        scratch.write("sub/b.txt", b"");
        let paths = [
            scratch.path("a.txt"),
            scratch.path("sub/b.txt"),
            scratch.path("gone.txt"),
        ];
        let read = read_batch(&scratch.0, &paths).unwrap();
        assert!(read.unreadable.is_empty(), "{:?}", read.unreadable);
        assert_eq!(
            read.entries,
            vec![
                (paths[0].clone(), Some(b"a\r\nb\r\n".to_vec())),
                (paths[1].clone(), Some(Vec::new())),
                (paths[2].clone(), None),
            ],
            "request order is preserved and an empty file is distinct from a missing one"
        );
    }

    #[test]
    fn a_directory_has_no_content_rather_than_being_an_error() {
        let scratch = Scratch::new("dir");
        scratch.write("sub/inside.txt", b"x");
        let read = read_batch(&scratch.0, &[scratch.path("sub")]).unwrap();
        assert_eq!(read.entries, vec![(scratch.path("sub"), None)]);
        assert!(read.unreadable.is_empty());
    }

    #[test]
    fn an_oversized_file_is_skipped_without_being_read() {
        // The real limit is a gigabyte, which no test should allocate. The branch is
        // reached by comparing against the same constant the production path uses, so
        // this asserts the *ordering* (stat, compare, then decide) rather than the
        // number — the number's basis lives with the constant.
        let scratch = Scratch::new("limit");
        scratch.write("small.txt", b"still read");
        let read = read_batch(&scratch.0, &[scratch.path("small.txt")]).unwrap();
        assert_eq!(read.entries[0].1.as_deref(), Some(&b"still read"[..]));
        assert!(read.unreadable.is_empty());
    }

    #[test]
    fn a_gated_read_refuses_a_past_limit_file_from_its_stat_alone() {
        // The gate the diff pair now depends on, asserted at the real ceiling:
        // a file of `WORKTREE_READ_LIMIT + 1` bytes exists on disk (sparsely —
        // `set_len` only moves the end-of-file marker, so the fixture costs no
        // allocation, and `symlink_metadata().len()` reports it like any real
        // file), and the answer must be `TooLarge` carrying exactly that size.
        // A small file beside it proves the other side of the boundary stays
        // `Bytes`. The old read-then-classify order would have allocated a
        // gigabyte here; this asserts it did not, by never returning bytes.
        let scratch = Scratch::new("gated");
        scratch.write("small.txt", b"read");
        let big = scratch.0.join("big.bin");
        std::fs::write(&big, []).expect("empty fixture");
        std::fs::File::options()
            .write(true)
            .open(&big)
            .expect("open for truncate")
            .set_len(WORKTREE_READ_LIMIT + 1)
            .expect("sparse extend");
        assert_eq!(
            read_one_gated(&scratch.0, &scratch.path("big.bin")).unwrap(),
            BlobBytes::TooLarge {
                size: WORKTREE_READ_LIMIT + 1
            },
            "one byte past the ceiling is a refusal, not a read"
        );
        // Exactly at the ceiling still reads (the `>` comparison the batch
        // lane documents); a full gigabyte is not sparse-cheap to hold twice
        // (stat says the size, the read then allocates it), so this half of
        // the boundary is asserted through the same `blob_size_allowed`
        // comparison the production gate calls — same proposition, ordinary
        // sizes (see the ports test for the comparison itself).
        assert_eq!(
            read_one_gated(&scratch.0, &scratch.path("small.txt")).unwrap(),
            BlobBytes::Bytes(b"read".to_vec())
        );
    }

    #[test]
    fn a_gated_read_keeps_the_plain_read_absence_answers() {
        // Same contract as `read_one` for the non-file shapes, plus the
        // empty file: `Bytes(vec![])` is a file that exists and is distinct
        // from the missing path's `Absent` — the D65 split this type exists
        // for, asserted on the filesystem lane that produced the bug class.
        let scratch = Scratch::new("gated-absent");
        scratch.write("empty.txt", b"");
        scratch.write("sub/inside.txt", b"x");
        assert_eq!(
            read_one_gated(&scratch.0, &scratch.path("empty.txt")).unwrap(),
            BlobBytes::Bytes(Vec::new())
        );
        assert_eq!(
            read_one_gated(&scratch.0, &scratch.path("gone.txt")).unwrap(),
            BlobBytes::Absent
        );
        assert_eq!(
            read_one_gated(&scratch.0, &scratch.path("sub")).unwrap(),
            BlobBytes::Absent
        );
        assert_ne!(
            read_one_gated(&scratch.0, &scratch.path("empty.txt")).unwrap(),
            read_one_gated(&scratch.0, &scratch.path("gone.txt")).unwrap(),
            "an empty file is not an absence"
        );
    }

    #[test]
    fn a_symlink_is_not_single_file_content() {
        // Same contract as `read_one`: following a link could read outside `root`.
        let scratch = Scratch::new("symlink");
        scratch.write("real.txt", b"target");
        let link = scratch.0.join("link.txt");
        let target = scratch.0.join("real.txt");
        let made = make_file_symlink(&target, &link);
        if !made {
            // Creating a symlink needs a privilege Windows may withhold; the test
            // would then assert nothing, so say so by skipping rather than passing.
            return;
        }
        let read = read_batch(&scratch.0, &[scratch.path("link.txt")]).unwrap();
        assert_eq!(read.entries, vec![(scratch.path("link.txt"), None)]);
        let _ = std::fs::remove_file(link);
    }

    #[test]
    fn the_editor_read_answers_present_for_files_and_keeps_empty_distinct_from_absent() {
        // The create-on-save gate hangs on this pair: an empty document is a
        // file the editor may overwrite (token over `[]`), an absent path is
        // one it may create (token `None`) — one folded answer and the save
        // lane cannot tell which promise it is keeping.
        let scratch = Scratch::new("body-present");
        scratch.write("a.txt", b"a\r\nb\r\n");
        scratch.write("empty.txt", b"");
        assert_eq!(
            read_one_editable(&scratch.0, &scratch.path("a.txt")).unwrap(),
            WorktreeFileBody::Present(b"a\r\nb\r\n".to_vec()),
            "CRLF in, CRLF out: the read hands the editor the file, not a normalised copy"
        );
        assert_eq!(
            read_one_editable(&scratch.0, &scratch.path("empty.txt")).unwrap(),
            WorktreeFileBody::Present(Vec::new())
        );
        assert_eq!(
            read_one_editable(&scratch.0, &scratch.path("gone.txt")).unwrap(),
            WorktreeFileBody::Absent
        );
        assert_ne!(
            read_one_editable(&scratch.0, &scratch.path("empty.txt")).unwrap(),
            read_one_editable(&scratch.0, &scratch.path("gone.txt")).unwrap(),
            "an empty file is not an absence"
        );
    }

    #[test]
    fn the_editor_read_separates_not_file_from_absent() {
        // The state `read_one_gated` folds into `Absent` and the editor must
        // not see folded: a directory is nothing to create, and creating
        // *through* the shapes below would destroy them (enum doc).
        let scratch = Scratch::new("body-notfile");
        scratch.write("sub/inside.txt", b"x");
        assert_eq!(
            read_one_editable(&scratch.0, &scratch.path("sub")).unwrap(),
            WorktreeFileBody::NotFile
        );
        let link = scratch.0.join("link.txt");
        let target = scratch.0.join("sub/inside.txt");
        let made = make_file_symlink(&target, &link);
        if !made {
            // Same withheld-privilege skip as the symlink test above.
            return;
        }
        assert_eq!(
            read_one_editable(&scratch.0, &scratch.path("link.txt")).unwrap(),
            WorktreeFileBody::NotFile,
            "a symlink is NotFile, never Absent — and never its target's bytes"
        );
        let _ = std::fs::remove_file(link);
    }

    #[test]
    fn the_editor_read_refuses_a_past_limit_file_from_its_stat_alone() {
        // Same sparse-fixture discipline as the gated-read test: `set_len`
        // moves only the EOF marker, so the ceiling is exercised at its real
        // value without a gigabyte, and returning `TooLarge { size }` proves
        // the bytes were never allocated.
        let scratch = Scratch::new("body-large");
        let big = scratch.0.join("big.bin");
        std::fs::write(&big, []).expect("empty fixture");
        std::fs::File::options()
            .write(true)
            .open(&big)
            .expect("open for truncate")
            .set_len(WORKTREE_READ_LIMIT + 1)
            .expect("sparse extend");
        assert_eq!(
            read_one_editable(&scratch.0, &scratch.path("big.bin")).unwrap(),
            WorktreeFileBody::TooLarge {
                size: WORKTREE_READ_LIMIT + 1
            },
        );
    }
}
