//! Volume capacity reads behind the write-side disk-space advisory (DESIGN.md
//! 2.10.3 「磁盘空间 / 权限不足 | 写操作 | 预检提示，避免半途失败」).
//!
//! This lives in `adapters` rather than `domain` because the answer is not a fact
//! about git — it is one `unsafe` call per platform into the OS, and every claim in
//! this file is a claim about that call. `domain::space` holds the policy that
//! consumes these numbers; it must stay pure, so the platform boundary ends here.
//!
//! **Why the answer is `Option` and never an error.** The advisory this feeds can
//! only ever say "this looks tight, consider freeing space" — it must never say "no"
//! (D88 rejected byte pre-prediction for the LFS lane, and the same reasoning holds
//! generally: `.tmp/diskspace-agent/out.log` B2 measured a commit that still
//! succeeded with 139 KB free, so *no* floor is a honest refusal). A probe that
//! fails therefore removes the advisory rather than failing the write, which is why
//! the signature returns `None` instead of `GitError`. Turning a missing number into
//! an error frame would make the pre-flight *stricter* than the post-flight: git
//! itself reports out-of-space only by failing, and we already classify that
//! (`errorscan`'s `DiskFull` arm → `E_DISK_FULL`).
//!
//! ## What the platform call actually accepts (measured, `.tmp/volprobe-1212`)
//!
//! Windows is `GetDiskFreeSpaceExW`, unix is `statvfs(2)`. Four properties of the
//! Windows call were measured rather than assumed, because each one would otherwise
//! be a silent `None` in the field:
//!
//! * **A file path is refused** — `scratch\a.txt` fails with `ERROR_DIRECTORY`
//!   (267), both plain and verbatim-prefixed. The parameter is documented as a
//!   directory, and git reports "no space" while writing *files*, so a naive
//!   implementation asked about the wrong kind of path and always got nothing. This
//!   is why [`free_bytes`] walks up to an existing ancestor on failure.
//! * **A non-existent directory is refused** — `ERROR_PATH_NOT_AVAILABLE`-shaped 3.
//!   Same fallback covers it, and it is the reason the fallback is "try, then walk
//!   up" rather than "canonicalize first" (see the junction note below).
//! * **A path longer than 260 works only when it is not re-parsed by the legacy
//!   namespace.** The probe machine has `LongPathsEnabled = 1`, and a 297-character
//!   directory answered correctly with a plain path; a machine without that registry
//!   value would not. Prefixing `\\?\` removes the dependence entirely (measured to
//!   answer identically), which is why [`probe_path`] builds one instead of trusting
//!   the host's setting — a repository under a deep `node_modules`-style tree is
//!   exactly where a disk warning is worth having.
//! * **A junction answers for the target's volume** — a junction under `D:` pointing
//!   at `C:\` returned C:'s numbers. That is the *correct* answer (the bytes the
//!   write consumes really do come from C:), and it is also why `canonicalize` is
//!   not used to build the path: canonicalizing resolves reparse points *and* fails
//!   outright on a path that does not exist yet, and this function is also used to
//!   ask about a directory git is about to create.
//!
//! The number returned is *free space available to this process*, not raw free
//! space: `GetDiskFreeSpaceExW`'s first out-parameter accounts for per-user quotas
//! and ACL limits, and on ext4 `statvfs`'s `f_bavail` excludes the root-reserved
//! pool — measured `.tmp/diskprobe-1212/out.log`, where `f_bavail < f_bfree` on ext4
//! while `bfree == bavail` exactly on NTFS. Using `f_bfree` would over-report on the
//! one filesystem where the difference is largest (default 5 % reserved), which is
//! precisely the filesystem a developer running Linux-with-encryption has.

use std::path::{Path, PathBuf};

/// Free bytes available to this process on the volume holding `path`.
///
/// `path` may be a file, a directory, or a path that does not exist yet: the probe is
/// retried against each ancestor until one answers, which is the shape the measured
/// Windows refusals demand (a file path → 267, a missing directory → 3) and which
/// costs nothing when the first try succeeds — the normal case, because callers pass
/// a repository root or an object-store directory.
///
/// `None` means "the platform would not say": every failure mode — an unreadable
/// volume, a disconnected network share, a platform this file does not implement —
/// collapses here, and the caller must treat it as "no advisory", never as "no
/// space" and never as an error. See the module docs.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let mut current: Option<&Path> = Some(path);
    while let Some(candidate) = current {
        if let Some(free) = probe(candidate) {
            return Some(free);
        }
        current = candidate.parent();
    }
    None
}

/// One platform probe, no fallback. Split out so the fallback loop above stays the
/// only loop in the file and so a test can assert the raw behaviour of the shape that
/// the OS refuses.
fn probe(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        windows_probe(path)
    }
    #[cfg(all(unix, not(windows)))]
    {
        unix_probe(path)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        None
    }
}

/// Bytes a volume hands out at a time for the volume holding `path`.
///
/// This is the term that makes a commit of many small files costable. Content size
/// does not predict it: 20,000 distinct one-byte blobs are 88,894 bytes of content and
/// consumed 12,908 KiB of free space, while `count-objects` — which reports *content*
/// views — printed `size: 379` for the same store, a 41× understatement
/// (`.tmp/spaceover-1212/out4.log` case F, `.tmp/spaceover-1212/out2.log` case E). Each
/// new loose object is a new file, and a new file costs at least one allocation unit on
/// the filesystems in scope — which is why the number is *read from the volume* instead
/// of being one constant:
///
/// * NTFS default formatting is 4096 B per cluster (measured on the probe volume with
///   `fsutil fsinfo ntfsinfo d:`), yet a 16-byte loose object is small enough to live
///   resident in its `$MFT` record, so the free-space delta the same commit produced
///   was 660 B per object — *less* than one cluster. Taking 4096 on NTFS therefore
///   overestimates the tiny-object term by up to 6.2×.
/// * ext4 with 4 KiB blocks pays a whole block *plus* an inode per loose object, so a
///   constant copied from the NTFS measurement would underestimate by several-fold on
///   the filesystem a Linux developer with encrypted home directories has.
///
/// An overestimate is the accepted direction: [free_bytes]'s module docs in
/// [`crate::domain::space`] state why a warning can afford one and a refusal cannot.
/// The value is used as `objects × unit`, so the 6.2× only bites for commits of tens of
/// thousands of sub-cluster files on a volume that is within a few percent of the
/// warning line, and the 5 % headroom there is far too small to cover it either way.
///
/// `None` means the platform would not say, and [`crate::domain::space`] drops the
/// per-object term rather than inventing one.
pub fn allocation_unit(path: &Path) -> Option<u64> {
    let mut current: Option<&Path> = Some(path);
    while let Some(candidate) = current {
        if let Some(unit) = unit_probe(candidate) {
            return Some(unit);
        }
        current = candidate.parent();
    }
    None
}

/// One allocation-unit probe, no fallback. Same split as [`probe`].
fn unit_probe(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        windows_unit(path)
    }
    #[cfg(all(unix, not(windows)))]
    {
        unix_unit(path)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        None
    }
}

/// The directory git's object store for the checkout at `root` really lives in.
///
/// The advisory costs are not all on the worktree volume: `git gc`, repack, fetch and
/// clone write the object store, and for a linked worktree or a submodule that store
/// is *shared* and usually elsewhere — `.tmp/diskprobe-1212/out.log` measured a
/// linked worktree reporting the common directory's store, not its own. Asking about
/// the worktree root for a store-side cost would therefore check the wrong volume and
/// print a confident all-clear.
///
/// Resolution follows git's own rule for a `.git` *file* (a `gitdir: <path>` line,
/// relative to the file's directory when it is relative). When `root` has no `.git`
/// directory and no readable pointer — a bare repository, or a caller that has not
/// located one — `root` itself is returned: for a bare repository that *is* the
/// store, and for anything else it is the closest honest answer to "which volume".
pub fn object_store_dir(root: &Path) -> PathBuf {
    let dot_git = root.join(".git");
    if let Ok(text) = std::fs::read_to_string(&dot_git) {
        if let Some(target) = gitdir_link_target(&text) {
            return resolve_against(root, &target);
        }
    }
    if dot_git.is_dir() {
        return dot_git;
    }
    root.to_path_buf()
}

/// Parse a `gitdir:` pointer file body.
///
/// Deliberately strict about the prefix: git writes `gitdir: ` with exactly one
/// space, and the value is the *rest of the line* — a path may contain spaces, so
/// splitting on whitespace would corrupt `gitdir: /home/me/My Repos/x/.git`. Only the
/// trailing newline/CR is trimmed, never interior or leading whitespace of the value
/// (a POSIX filename may legally end in a space, and git stores what it was given).
pub(crate) fn gitdir_link_target(text: &str) -> Option<String> {
    let line = text.lines().next()?.strip_prefix("gitdir:")?;
    let value = line.trim_end_matches(['\r', '\n']);
    // The space after the colon is part of the format, not part of the path.
    let value = value.strip_prefix(' ').unwrap_or(value);
    if value.is_empty() {
        return None;
    }
    Some(value.to_string())
}

/// Anchor a gitdir pointer at the checkout, mirroring git's own relative-lookup rule.
///
/// An absolute value is used as given — `PathBuf::push` would also drop the base here,
/// but writing the join anyway would suggest the base has an influence it does not.
fn resolve_against(root: &Path, target: &str) -> PathBuf {
    let candidate = Path::new(target);
    if candidate.is_absolute() {
        return candidate.to_path_buf();
    }
    root.join(candidate)
}

/// Build the wide string handed to the Windows call.
///
/// `\\?\` bypasses the legacy parser: no `.`/`..` folding, no 260-character ceiling,
/// no trailing-dot/space stripping — which is what makes the answer independent of the
/// host's `LongPathsEnabled` value (see the module docs). Two spellings have to be
/// rewritten for the prefix to be legal, and both are handled here because both are
/// ordinary for a developer:
///
/// * `C:\x`          → `\\?\C:\x`
/// * `\\server\share` → `\\?\UNC\server\share` (the `\\` becomes the literal `UNC`)
///
/// A path that already carries `\\?\` is passed through untouched — re-prefixing is
/// what produced the malformed double prefix in round one of the probe.
#[cfg(windows)]
pub(crate) fn probe_path_text(path: &Path) -> Option<String> {
    let raw = path.as_os_str().to_str()?;
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with(r"\\?\") {
        return Some(raw.to_string());
    }
    if let Some(unc) = raw.strip_prefix(r"\\") {
        // `\\.\PhysicalDriveX`-style device names live in the device namespace, whose
        // extended-length spelling keeps the dot as its own component: `\\?\.` ++ the
        // part after `\\.`. The separator after the dot is part of that spelling —
        // dropping it yields `\\?\.PhysicalDriveX`, which resolves to nothing.
        if let Some(dot) = unc.strip_prefix(r".\") {
            return Some(format!(r"\\?\.\{dot}"));
        }
        if unc.is_empty() {
            return None;
        }
        return Some(format!(r"\\?\UNC\{unc}"));
    }
    Some(format!(r"\\?\{raw}"))
}

/// Windows: `GetDiskFreeSpaceExW`, whose first out-parameter is free-bytes-available-
/// to-the-caller. The other two out-parameters are requested and discarded rather
/// than left null because the API accepts null pointers — passing real ones costs
/// nothing and keeps the call identical to the documented form, which matters when
/// the next person diffs this against MSDN.
#[cfg(windows)]
fn windows_probe(path: &Path) -> Option<u64> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let text = probe_path_text(path)?;
    let wide: Vec<u16> = OsStr::new(&text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // A NUL inside the original path would be truncated here rather than escaping
    // into the call; `encode_wide` does not reject it, so the check is explicit.
    if wide.iter().take(wide.len() - 1).any(|unit| *unit == 0) {
        return None;
    }
    let mut free_to_caller: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer that outlives the call, and
    // the three out-parameters are live `u64`s. The API writes only to those.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_to_caller,
            &mut total,
            &mut total_free,
        )
    };
    let _ = (total, total_free);
    if ok != 0 {
        Some(free_to_caller)
    } else {
        None
    }
}

/// unix: `statvfs(2)`. `f_bavail * f_frsize` — the available-to-us blocks times the
/// fragment size, falling back to the "optimal transfer block size" field on the
/// filesystems that leave `f_frsize` zero (POSIX leaves it implementation-defined,
/// and the practical consequence of trusting a zero is a free-space answer of zero,
/// i.e. a permanent warning that space is exhausted).
#[cfg(all(unix, not(windows)))]
fn unix_probe(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid C string and `stat` is a writable, correctly-sized
    // struct. `statvfs` only fills the struct.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    let block = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    let avail = stat.f_bavail as u64;
    Some(avail.saturating_mul(block as u64))
}

/// Windows: `GetDiskFreeSpaceW`'s `BytesPerCluster`. Distinct from
/// `GetDiskFreeSpaceExW` used by [`windows_probe`] — that one reports capacity, this
/// one reports the allocation granularity, and MSDN treats them as separate calls
/// precisely because a volume can change one without the other (compression, per-
/// directory compression, ReFS).
#[cfg(windows)]
fn windows_unit(path: &Path) -> Option<u64> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceW;

    let text = probe_path_text(path)?;
    let wide: Vec<u16> = OsStr::new(&text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    if wide.iter().take(wide.len() - 1).any(|unit| *unit == 0) {
        return None;
    }
    let mut sectors_per_cluster: u32 = 0;
    let mut bytes_per_sector: u32 = 0;
    let mut free_clusters: u32 = 0;
    let mut total_clusters: u32 = 0;
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer that outlives the call and the
    // four out-parameters are live `u32`s. The API writes only to those.
    let ok = unsafe {
        GetDiskFreeSpaceW(
            wide.as_ptr(),
            &mut sectors_per_cluster,
            &mut bytes_per_sector,
            &mut free_clusters,
            &mut total_clusters,
        )
    };
    // The 32-bit width of these fields is a real limit rather than a curiosity: a
    // volume formatted with 4 KiB clusters overflows `total_clusters` past 16 TiB, and
    // Windows answers that configuration through the `Ex` variants only. On such a
    // volume this call fails and [`allocation_unit`] returns `None`, which is the safe
    // direction — the per-object term disappears instead of being read as zero.
    let _ = (free_clusters, total_clusters);
    if ok == 0 || sectors_per_cluster == 0 || bytes_per_sector == 0 {
        return None;
    }
    Some(u64::from(sectors_per_cluster).saturating_mul(u64::from(bytes_per_sector)))
}

/// unix: `f_frsize`, the fragment size `statvfs` reports as the unit of available-space
/// accounting — for ext4 and xfs that is the block size a new file rounds up to. The
/// `f_bsize` fallback mirrors [`unix_probe`]: a filesystem that leaves `f_frsize` zero
/// would otherwise report a zero allocation unit, which is the one value that silently
/// erases the per-object term it exists to size.
#[cfg(all(unix, not(windows)))]
fn unix_unit(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid C string and `stat` is a writable, correctly-sized
    // struct. `statvfs` only fills the struct.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    let unit = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    if unit == 0 {
        return None;
    }
    Some(unit as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitdir_pointer_format_is_parsed_exactly_as_git_writes_it() {
        // Real bodies captured from linked worktrees and submodules.
        assert_eq!(
            gitdir_link_target("gitdir: /repo/main/.git/worktrees/wt1\n"),
            Some("/repo/main/.git/worktrees/wt1".to_string())
        );
        assert_eq!(
            gitdir_link_target("gitdir: ../.git/modules/lib\n"),
            Some("../.git/modules/lib".to_string())
        );
        // CRLF body: a `.git` file edited by a Windows text editor keeps its CR, and
        // leaving the CR in the value would aim the probe at a path that cannot exist.
        assert_eq!(
            gitdir_link_target("gitdir: D:\\repo\\.git\\worktrees\\wt1\r\n"),
            Some("D:\\repo\\.git\\worktrees\\wt1".to_string())
        );
    }

    #[test]
    fn gitdir_pointer_values_keep_their_spaces() {
        // The failure this pins is silent and lands on the wrong volume: split-on-
        // whitespace parsing turns this into "/Users/me/My", which exists as a
        // directory more often than one would like.
        assert_eq!(
            gitdir_link_target("gitdir: /Users/me/My Repos/app/.git\n"),
            Some("/Users/me/My Repos/app/.git".to_string())
        );
    }

    #[test]
    fn a_body_that_is_not_a_gitdir_pointer_is_not_a_link() {
        // Anything else under `.git` means the caller's assumption is wrong, and
        // guessing a store location from unrelated text is worse than returning the
        // directory we were given.
        assert_eq!(gitdir_link_target(""), None);
        assert_eq!(gitdir_link_target("gitdir:\n"), None);
        assert_eq!(gitdir_link_target("gitdir: \n"), None);
        assert_eq!(gitdir_link_target("this is not git\n"), None);
        assert_eq!(gitdir_link_target("worktree: x\ngitdir: /y\n"), None);
    }

    #[cfg(windows)]
    #[test]
    fn probe_path_uses_the_spellings_the_namespace_requires() {
        assert_eq!(
            probe_path_text(Path::new(r"D:\item\repo")).as_deref(),
            Some(r"\\?\D:\item\repo")
        );
        assert_eq!(
            probe_path_text(Path::new(r"\\server\share\repo")).as_deref(),
            Some(r"\\?\UNC\server\share\repo")
        );
        assert_eq!(
            probe_path_text(Path::new(r"\\.\PhysicalDrive0")).as_deref(),
            Some(r"\\?\.\PhysicalDrive0")
        );
        // Already-verbatim input must not be re-prefixed.
        assert_eq!(
            probe_path_text(Path::new(r"\\?\D:\item\repo")).as_deref(),
            Some(r"\\?\D:\item\repo")
        );
        assert_eq!(probe_path_text(Path::new("")), None);
    }

    #[test]
    fn a_file_path_still_answers_through_its_directory() {
        // The regression that matters most: measured, the Windows call refuses a file
        // path outright (267), so a future caller that passes a worktree file must
        // still get a number rather than a silent `None`.
        let scratch = scratch_dir("file-arg");
        let file = scratch.join("a.txt");
        std::fs::write(&file, b"x").expect("fixture file");
        let via_file = free_bytes(&file).expect("a file path answers through its parent");
        let via_dir = free_bytes(&scratch).expect("the directory answers directly");
        // Two probes of one volume, microseconds apart: equal or a whole allocation
        // unit apart. Asserting equality would be a flake test on a live volume, and
        // asserting nothing would not show that both numbers are the *same* quantity.
        let delta = via_file.abs_diff(via_dir);
        assert!(
            delta < 64 * 1024 * 1024,
            "file path gave {via_file} and its directory gave {via_dir}; \
             the two must be the same volume's number"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_missing_path_answers_for_the_volume_that_would_hold_it() {
        // Deliberate: `git init` and `git clone` are the two lanes where a disk
        // warning is most useful, and both probe a directory that does not exist yet.
        let scratch = scratch_dir("missing");
        let deep = scratch.join("not-created-yet").join("deeper");
        let free = free_bytes(&deep).expect("the ancestor fallback reaches an existing directory");
        assert!(free > 0, "a real volume answers a non-zero number");
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn an_unanswerable_path_is_none_rather_than_zero() {
        // Zero means "the disk is full" to the policy layer; `None` means "say
        // nothing". An empty path cannot be probed at all, so it must take the second
        // arm — this is the one test that pins the difference between the two.
        assert_eq!(free_bytes(Path::new("")), None);
        assert_eq!(allocation_unit(Path::new("")), None);
    }

    #[test]
    fn the_allocation_unit_is_bytes_and_not_sectors_or_clusters() {
        // The two ways this call is easy to get wrong are both off by a factor of a
        // cluster or a sector: returning `BytesPerSector` alone understates 8× on the
        // measured volume, returning `SectorsPerCluster` alone understates 4096×. A
        // power of two within one machine word's worth of sizes is what a formatter-
        // independent read of `BytesPerCluster` looks like; anything else means the
        // wrong pair of out-parameters was multiplied.
        let scratch = scratch_dir("unit");
        let unit = allocation_unit(&scratch).expect("the scratch volume answers");
        assert!(
            (512..=2 * 1024 * 1024).contains(&unit),
            "allocation unit {unit} is outside any filesystem's block/cluster size"
        );
        assert_eq!(
            unit.count_ones(),
            1,
            "allocation unit {unit} is not a power of two; NTFS cluster sizes and \
             ext4/xfs block sizes all are, so this is the wrong fields multiplied"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn the_allocation_unit_falls_back_to_an_ancestor_like_free_space_does() {
        // `git init` and `git clone` ask about a directory that does not exist yet, and
        // the policy layer drops the per-object term on `None` — so a missing directory
        // must not be the reason a 20,000-file commit prints no warning.
        let scratch = scratch_dir("unit-missing");
        let deep = scratch.join("not-created-yet").join("deeper");
        let unit =
            allocation_unit(&deep).expect("the ancestor fallback reaches an existing directory");
        assert_eq!(
            unit,
            allocation_unit(&scratch).expect("the scratch volume answers directly"),
            "the fallback must answer for the same volume, not a different quantity"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn an_ordinary_repository_root_reports_a_plausible_volume() {
        let scratch = scratch_dir("root");
        let free = free_bytes(&scratch).expect("the scratch volume answers");
        // 1 MiB is well below any volume that can hold a git checkout, and the point
        // of the bound is only to catch a units bug (blocks returned where bytes were
        // promised) or an out-parameter that was never written.
        assert!(
            free > 1024 * 1024,
            "free space should be reported in bytes, got {free}"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn the_store_of_a_plain_checkout_is_its_dot_git_directory() {
        let scratch = scratch_dir("store-plain");
        std::fs::create_dir(scratch.join(".git")).expect("fixture .git dir");
        assert_eq!(object_store_dir(&scratch), scratch.join(".git"));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_gitdir_pointer_reroutes_the_store_to_the_shared_directory() {
        // The measured linked-worktree case: the store is the common dir, so a gc
        // advisory must be asked of *that* volume.
        let scratch = scratch_dir("store-link");
        std::fs::write(
            scratch.join(".git"),
            "gitdir: ../shared/.git/worktrees/wt1\n",
        )
        .expect("fixture .git file");
        assert_eq!(
            object_store_dir(&scratch),
            scratch.join("../shared/.git/worktrees/wt1")
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[cfg(windows)]
    #[test]
    fn an_absolute_gitdir_pointer_is_not_re_anchored() {
        // `PathBuf::push` *replaces* the base when handed an absolute path, so the
        // relative branch is the only one that needs joining; a naive `join` would
        // still work by accident here but would hide the intent.
        let scratch = scratch_dir("store-abs");
        std::fs::write(
            scratch.join(".git"),
            "gitdir: C:\\other\\.git\\worktrees\\wt1\n",
        )
        .expect("fixture .git file");
        assert_eq!(
            object_store_dir(&scratch),
            PathBuf::from("C:\\other\\.git\\worktrees\\wt1")
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// A scratch directory under the platform temp dir, unique per case. Probes need a
    /// real volume, so these tests are deliberately not hermetic about the filesystem
    /// — but they touch only their own directory and remove it.
    fn scratch_dir(tag: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("ai-git-volume-{}-{:x}", tag, std::process::id()));
        std::fs::create_dir_all(&path).expect("scratch dir");
        path
    }
}
