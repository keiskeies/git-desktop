//! Write-side disk-space estimation (DESIGN.md 2.10.3 「磁盘空间 / 权限不足 | 写操作 |
//! 预检提示，避免半途失败」, closed by D119).
//!
//! Pure arithmetic plus one output parser; the platform read lives in
//! [`crate::adapters::volume`] because it is an `unsafe` call, and the UI copy lives
//! with the other engine messages. Nothing here can refuse an operation — see
//! [`Advice`] for why refusal is the wrong output for every measurement we have.
//!
//! ## Why there is no single multiplier
//!
//! The obvious implementation — "warn when free space is less than *k* times the
//! repository size" — was measured and rejected. `.tmp/diskpeak-1212/logs/summary.log`
//! (git 2.56.0.windows.2, NTFS, 10 ms free-space sampling cross-checked against
//! concurrent `du -sk .git`) put the peak-to-`size-pack` ratio of six local operations
//! between **0× and 305×**:
//!
//! | operation | peak ÷ pre-op `size-pack` | what the peak actually tracked |
//! |---|---|---|
//! | `git gc`, already packed | 1.002× | a full rewrite of the store |
//! | `git gc --prune=now` | 1.006× | same |
//! | `git repack -d` (partial) | 0.803× | only the loose objects repacked |
//! | `git gc`, full rewrite | 1.000× | new pack while the old packs live |
//! | `git clone` (hardlinked source) | 60× | the **worktree checkout** only |
//! | `git clone --no-hardlinks` | 115× | store copy **+** worktree |
//! | `git fetch` of 80 MB | 55× | **incoming bytes** (1.02× of them) |
//! | `git add` of one 60 MB file | 305× | **that file** (1.0005× of it) |
//! | `git checkout` swapping 60 MB | 40× | **worktree files** (1.0000×) |
//!
//! The two worst ratios are unbounded *by construction*: `file size ÷ repository size`
//! is whatever the user's working tree happens to be, so no finite constant is honest
//! and any constant is a number chosen to make a demo pass (objective rule 2). What
//! survives is a **per-operation basis** — the quantity the operation is about to
//! write, read from whatever is already known about it — which is what [`SpaceCost`]
//! encodes. Each arm's factor is the measured ratio for that arm, not a guess:
//!
//! * **Store rewrite** (`gc`, `repack`): peak never exceeded 1.006× of `size +
//!   size-pack`, and *even a no-op `gc` pays the full rewrite* (1.002× on an already
//!   packed repository — git writes the new pack before discovering there is nothing to
//!   drop). `size + size-pack` rather than `size-pack` because the loose objects are
//!   rewritten too; the measured no-op case had both equal, and the partial `repack -d`
//!   at 0.803× proves the sum is an upper bound rather than an equality. A store-rewrite
//!   advisory needs a gc/repack lane, which this product does not expose, so the measured
//!   0.803× / 1.006× numbers are kept here as documentation only.
//! * **Object write** (`add`, `commit`): the sum of two measured terms, never one
//!   number. The **content** term is 1.0005× of the staged file bytes — the measured
//!   incompressible 60 MB file produced a 60,017,664-byte loose object (zlib plus
//!   header, never more than ~1.001× of the source), and 200 × 1 MiB of incompressible
//!   data measured 0.9616×. The **per-file** term is what a content sum misses: N new
//!   loose objects cost N allocations, and for a small file the allocation is the whole
//!   cost — 20,000 distinct one-byte files consumed 12,908 KiB of free space for
//!   88,894 bytes of content (measured, 660 B per new object, while `count-objects`
//!   reported the *content* view of the same store: `size: 379`, a 41× understatement;
//!   `.tmp/spaceover-1212/out4.log` case F, `.tmp/spaceover-1212/out2.log` case E). A
//!   commit of many small files is therefore the case a content-only estimate misses by
//!   two orders of magnitude, and it is the common case in a source tree. See
//!   [`SpaceCost::ObjectWrite`] for the two terms and [`OBJECT_OVERHEAD_BYTES`] for the
//!   third, exact one. Worktree bytes stay a **safe upper bound for the content lane**
//!   that can overestimate several-fold on compressible text; overestimating is what a
//!   warning can afford, underestimating is not.
//! * **Worktree write** (`checkout`, `switch`, `merge`): 1.0000× of the incoming file
//!   bytes, and the `.git` directory grew by 0 during the measured swap — the cost is
//!   entirely on the checkout volume.
//! * **Transfer** (`fetch`, `pull`, `clone`'s object phase): tracks incoming bytes,
//!   and **incoming bytes are not knowable before the transfer**. Measured negatives,
//!   `.tmp/diskpeak-1212/logs/c4_pretransfer.log`: `fetch --dry-run` writes 0 bytes to
//!   stdout and one ref line to stderr; `--dry-run --verbose` is byte-identical;
//!   `ls-remote` returns hashes only; `--filter=blob:none --dry-run` returns the same
//!   one line. This is the same fact D88 already used to reject a disk pre-flight for
//!   the LFS lane, so this module answers with [`SpaceCost::Unknowable`] and prints
//!   nothing rather than inventing a floor.

use std::path::Path;

/// Headroom applied to every estimate, 105/100.
///
/// The measured per-arm ratios above are all ≤ 1.006, so this is deliberately not a
/// "git might write more than measured" fudge factor — it is room for the four things
/// the *inputs* cannot capture, each of which pushes the true cost above the estimate:
///
/// * `count-objects` **truncates to whole KiB** — measured, a 3589-byte packed store
///   prints `size-pack: 3` (3.50 KiB) — and each of the two fields it reports loses up
///   to 1 KiB that way. It also excludes each pack's `.rev` (76 B in the same
///   measurement), which a `gc` rewrites along with the rest.
/// * The OS allocates in clusters, so N bytes of new files occupy more than N bytes of
///   free space. NTFS is 4 KiB at default formatting, ext4 up to 64 KiB. For the object
///   lane this is *not* left to headroom — it is an explicit term, because headroom at
///   5 % cannot cover a 41× allocation effect ([`SpaceCost::ObjectWrite`]); it stays
///   headroom-only for the worktree lane, where the file counts are small
///   enough for one percentage to absorb the rounding.
/// * Other programs write to the same volume concurrently; the measurement's own
///   baseline noise was up to 94 KiB on an idle machine over the sampling window,
///   before any real neighbour.
/// * `add`/`commit` measures the *worktree* file, which is the object's content plus
///   whatever the working tree holds that the object will not (measured 1.0005×).
///
/// 5 % is the smallest round percentage that covers the measured 1.006 ratio and all
/// four input gaps with margin, and it is small enough that the warning never reads as
/// arbitrary: at a 1 GB estimate the headroom is 50 MB, which is the difference between
/// "warn" and "stay quiet" only for a volume within 5 % of the boundary.
const ESTIMATE_HEADROOM_NUM: u64 = 105;
const ESTIMATE_HEADROOM_DEN: u64 = 100;

/// What one operation is about to write, expressed in the quantity that actually
/// predicts it. See the module docs for the measurement behind each arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceCost {
    /// New blobs enter the store: `add`, `commit`.
    ///
    /// Both size fields describe **new blobs** — a path whose content already exists in
    /// the object store adds no object and adds nothing to the filesystem. They are two
    /// separate fields rather than one byte total because they scale independently:
    /// `content_bytes` is the worktree size of those files (an upper bound on their
    /// deflated blob size, module docs) and `new_objects` is how many distinct blobs
    /// they produce, which is what the filesystem charges an allocation for. Ten thousand
    /// identical one-byte files are 10,000 bytes of content and **one** new object; ten
    /// thousand distinct ones are the same content and 10,000 objects, and measured 145×
    /// the disk cost (`.tmp/spaceover-1212` cases A/B vs F). A caller that has only the
    /// byte total cannot distinguish the two, which is the whole reason the count is not
    /// derived from it.
    ///
    /// A caller that stats its files instead of reading them — which is what the commit
    /// pre-flight does, so it does not materialise a working tree into RAM — cannot hash
    /// and therefore cannot dedupe. It passes the **selected-path count**, which is one
    /// blob per path: an upper bound that is exact except when several selected paths
    /// share content, and the module rule is that a warning may overestimate.
    ///
    /// `allocation_unit` is [`crate::adapters::volume::allocation_unit`] for the volume
    /// the store lives on. `None` — the volume would not say — withdraws the estimate
    /// rather than dropping to the content term alone, because the content term is
    /// precisely the number measured 41× too low for a many-small-files commit and no
    /// caller can know in advance which shape its commit has. See
    /// [`SpaceCost::estimated_bytes`].
    ObjectWrite {
        new_objects: u64,
        content_bytes: u64,
        allocation_unit: Option<u64>,
    },
    /// Files land in the working tree: `checkout`, `switch`, `merge`, `stash pop`.
    WorktreeWrite { bytes: u64 },
    /// The cost cannot be established from anything knowable before the write.
    ///
    /// The primary instance is the transfer lanes: `fetch`, `pull` and `clone`'s object
    /// phase track incoming bytes, and incoming bytes are not knowable in advance
    /// (module docs, with the measured `--dry-run` negatives).
    ///
    /// The second instance is a *partial* read: a pre-flight that could not size one of
    /// the paths it was asked about cannot bound the write, and an estimate built from a
    /// subset is the confident understatement this module exists to prevent. Callers
    /// reach this arm through [`object_write_cost`] rather than naming it directly, so
    /// "we could not look" and "this cannot be predicted" produce the same silence for
    /// the same reason.
    Unknowable,
    /// A write lane that moves no bulk bytes: ref updates, config edits, `git rm` of a
    /// deletion. Present so callers enumerate instead of defaulting, and because these
    /// are the lanes that keep working on an almost-full volume (measured: a commit
    /// succeeded with 139 KB free, `.tmp/diskspace-agent/out.log` B2).
    Negligible,
}

/// Bytes a new loose object costs on disk beyond its content: 15.
///
/// Measured, not derived from the object format: a blob whose content is 0 B is a
/// 15-byte file, 1 B of content is 16 bytes, 4 B is 19 bytes (`.tmp/spaceover-1212/out.log`
/// case A) — a constant 15 across the sizes where zlib stores instead of compresses.
/// The number is deliberately **not** decomposed into "header + deflate trailer + …"
/// because the decomposition was not measured; the constant is the whole file minus its
/// content, which is the only claim this module needs.
///
/// At the sizes where it matters the term is dwarfed by [`SpaceCost::ObjectWrite`]'s
/// allocation unit (15 B against a 4 KiB cluster), and at large content sizes 15 bytes
/// is far inside the 5 % headroom — so this is here to make the per-object term exact,
/// not to make it larger.
const OBJECT_OVERHEAD_BYTES: u64 = 15;

impl SpaceCost {
    /// Estimated bytes this operation will consume, `None` when it cannot be estimated.
    ///
    /// Saturating arithmetic throughout: an estimate that overflowed into a small
    /// number would silence a warning that a 2 EB store plainly deserves.
    pub fn estimated_bytes(&self) -> Option<u64> {
        let base = match *self {
            Self::ObjectWrite {
                new_objects,
                content_bytes,
                allocation_unit,
            } => {
                // Without the volume's allocation unit, the per-object term is the one
                // number this arm exists to add and it is missing. Returning
                // `content_bytes` would reproduce the measured 41× understatement, and a
                // guessed constant would be wrong in the other direction on ext4 — so
                // the estimate is withdrawn, which the caller renders as silence.
                let unit = allocation_unit?;
                let per_object = OBJECT_OVERHEAD_BYTES.saturating_add(unit);
                content_bytes.saturating_add(new_objects.saturating_mul(per_object))
            }
            Self::WorktreeWrite { bytes } => bytes,
            Self::Unknowable => return None,
            Self::Negligible => return None,
        };
        if base == 0 {
            // Nothing to write; an estimate of zero must not become "warn", and must
            // not become "we measured and this is free" either.
            return None;
        }
        // `base × 105 ÷ 100`, computed as `q × 105 + (r × 105) ÷ 100` so the division
        // happens before the multiplication. Written naively, a store large enough for
        // `base × 105` to overflow saturates to `u64::MAX` and the following `÷ 100`
        // then returns a number a hundred times *too small* — saturation would land in
        // the one direction that turns a warning into a false all-clear. Splitting
        // first keeps the result exact (`base = 100q + r`, so the product is
        // `105q + ⌊105r/100⌋` with `r < 100` never overflowing) and saturates only when
        // the true estimate genuinely exceeds `u64`, where max is the safe answer.
        let quotient = base / ESTIMATE_HEADROOM_DEN;
        let remainder = base % ESTIMATE_HEADROOM_DEN;
        Some(
            quotient
                .saturating_mul(ESTIMATE_HEADROOM_NUM)
                .saturating_add(
                    remainder.saturating_mul(ESTIMATE_HEADROOM_NUM) / ESTIMATE_HEADROOM_DEN,
                ),
        )
    }
}

/// The outcome of comparing an estimate against free space.
///
/// **There is no refusal arm, and adding one later would be a bug, not a feature.**
/// Three independent measured facts forbid it:
///
/// * A commit completed successfully with **139 KB** of free space
///   (`.tmp/diskspace-agent/out.log` B2), so no byte floor can honestly gate an
///   operation. Any threshold that is high enough to be a safe reservation is
///   therefore high enough to block work that demonstrably succeeds.
/// * The estimates are upper bounds by design (up to ~6× for compressible content), so
///   a refusal would refuse on the strength of a number that is known to be too big.
/// * A pre-flight that passes is worse than no pre-flight: D88 rejected the LFS variant
///   for exactly this reason — "预检通过的绿灯反而制造假信心". A warning makes no such
///   promise; it says only what it knows.
///
/// So the engine's whole output is: name the operation's expected cost, let the user
/// decide, and keep git's own failure as the real answer (`errorscan`'s `DiskFull` arm
/// turns `No space left on device` into `E_DISK_FULL` with a retry recovery).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    /// Print nothing. Either the cost is unknowable, or there is room.
    Silent,
    /// `free` is below the estimate: say so, and name both numbers.
    ///
    /// Carrying `needed` is what lets the copy be checkable («释放约 1.2 GB 空间»)
    /// instead of the useless «空间可能不足». The user can verify a number against
    /// their own disk utility; they cannot verify an adjective.
    ///
    /// **Bytes, not strings.** This module deliberately has no byte formatter: the UI
    /// already owns one (`ui/src/lib/diffLayout.ts:formatSize`), used by the diff, the
    /// image viewer and the inline-edit notices. A second formatter in the engine is not
    /// a cosmetic duplication — the two round independently, so the same volume reads
    /// «1.2 GB» in this advisory and «1.21 GB» in the panel beside it, and the reader
    /// cannot tell which to believe. That is fatal here specifically, because the whole
    /// value of this warning is a number the reader checks against their own disk tool.
    /// The engine therefore emits raw counts and the UI formats them once.
    Tight { needed: u64, free: u64 },
}

/// Compare an estimate with the volume's free space.
///
/// `free` is `None` when the platform would not answer ([`crate::adapters::volume`]
/// degrades rather than failing). That must land in [`Advice::Silent`], not in a
/// warning: "we could not read your disk" is not a disk-space warning, and printing
/// one on that trigger would make the advisory fire on every disconnected network
/// share and every permission-restricted mount.
pub fn advise(cost: &SpaceCost, free: Option<u64>) -> Advice {
    let Some(needed) = cost.estimated_bytes() else {
        return Advice::Silent;
    };
    match free {
        Some(free) if free < needed => Advice::Tight { needed, free },
        _ => Advice::Silent,
    }
}

/// The store footprint `git count-objects -v` reports, in KiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreSize {
    /// `size:` — bytes of loose objects.
    pub loose_kib: u64,
    /// `size-pack:` — bytes of packed objects. Includes each pack's `.idx` and excludes
    /// its `.rev`, settled by measurement rather than by assumption, because a gc
    /// estimate that silently omits part of the store is low in the dangerous
    /// direction: a pack written by `git gc` on the fixture repository is 2349 B with a
    /// 1240 B `.idx` and a 76 B `.rev`, and `count-objects` prints `size-pack: 3`
    /// (`-H`: `3.50 KiB`) — 3589 ÷ 1024, while including the `.rev` would print 3.58
    /// (`.tmp/cospec-1212`).
    pub packed_kib: u64,
    /// The output listed at least one `alternate:` line, meaning part of this store
    /// lives elsewhere and the two numbers above do not describe the footprint.
    pub has_alternates: bool,
}

impl StoreSize {
    /// Total reported footprint, KiB. Loose and packed never overlap in git's own
    /// accounting, so this is a sum rather than a max.
    pub fn total_kib(&self) -> u64 {
        self.loose_kib.saturating_add(self.packed_kib)
    }
}

/// Parse `git count-objects -v`.
///
/// Three measured properties decide the parser, and the fourth is a trap worth naming:
///
/// * **Key-anchored, whole-line matches.** The keys are stable ASCII and the output was
///   measured byte-identical under `LC_ALL=C` and `LC_ALL=fr_FR.UTF-8`, so this is
///   git's own machine-facing output rather than localised prose — but values are still
///   read only after an exact `key: ` prefix, so a future key that *contains* `size`
///   (`alternates-size:`) cannot be mistaken for the one we want.
/// * **Missing keys are `None`, not zero.** All eight keys come from one `-v` run, so an
///   answer that omits `size-pack:` is not a repository with a packed size of zero — it
///   is the bare form (which prints one prose sentence instead of keys, measured) or a
///   build whose format changed. Defaulting a missing half of the footprint to zero is
///   the same false all-clear as misreading a value.
/// * **Unparseable values are `None`.** A value that is not a plain unsigned integer
///   means the format changed, and silently treating that as zero produces the one
///   failure mode this module cannot afford: a confident all-clear. The real trigger
///   today is `-H`, which prints `size: 8.93 KiB` and `size-pack: 0 bytes` for the very
///   store whose `-v` output parses — grabbing the leading digits would understate a
///   `1.5 MB` store as 1 MiB.
/// * `count-objects` has **no `-s` switch** (measured: exit 129, `unknown switch 's'`),
///   which is the tempting short form — do not add it.
///
/// Note that alternates do **not** get folded into the numbers: measured,
/// `git clone --shared` reports all zeros while 5 MB of objects sit behind its
/// `objects/info/alternates`, and `-v` merely adds an `alternate:` line. That is why
/// [`has_alternates`] exists and why the caller must not build a [`SpaceCost`] from a
/// store that has them.
///
/// [`has_alternates`]: StoreSize::has_alternates
pub fn parse_count_objects(output: &str) -> Option<StoreSize> {
    let mut loose: Option<u64> = None;
    let mut packed: Option<u64> = None;
    let mut has_alternates = false;
    for line in output.lines() {
        let line = line.trim_end_matches(['\r']);
        if let Some(rest) = line.strip_prefix("alternate:") {
            // Any alternate line, including an empty path, means an out-of-tree store.
            let _ = rest;
            has_alternates = true;
            continue;
        }
        if let Some(value) = line.strip_prefix("size: ") {
            if loose.is_none() {
                loose = Some(value.parse::<u64>().ok()?);
            }
            continue;
        }
        if let Some(value) = line.strip_prefix("size-pack: ") {
            if packed.is_none() {
                packed = Some(value.parse::<u64>().ok()?);
            }
        }
    }
    // `count` and `in-pack` are deliberately not required: they describe counts, not
    // bytes, and a build that changes a count key's name must not silence the advisory.
    Some(StoreSize {
        loose_kib: loose?,
        packed_kib: packed?,
        has_alternates,
    })
}

/// The commit-side [`SpaceCost::ObjectWrite`] from a sizes-only read of the selected
/// paths.
///
/// This is where the two object-write inputs meet, and it is a function rather than
/// inline caller arithmetic because the two rules it encodes are easy to get backwards
/// and both mistakes are silent:
///
/// * **Any unreadable path withdraws the whole cost.** A sum over the paths that
///   happened to be statable is an understatement by an unknown amount, which is the one
///   error direction a warning cannot take. One skipped file must not become "there was
///   nothing to warn about"; a partial read is `None`, and the caller prints nothing.
/// * **One new object per path.** Without content there is no hash, so two selected
///   paths holding identical bytes are counted twice. That overestimates, and only for
///   commits that add the same file under several names — see
///   [`SpaceCost::ObjectWrite`] for why the direction is accepted.
///
/// An empty selection yields [`SpaceCost::Negligible`] rather than `None`: nothing is
/// written, so the caller's answer is "no warning" either way, and naming it keeps
/// `estimated_bytes`' zero rule as the only place zero is decided.
pub fn object_write_cost(
    sizes: impl IntoIterator<Item = u64>,
    unreadable: usize,
    allocation_unit: Option<u64>,
) -> SpaceCost {
    if unreadable > 0 {
        return SpaceCost::Unknowable;
    }
    let mut new_objects = 0u64;
    let mut content_bytes = 0u64;
    for size in sizes {
        new_objects = new_objects.saturating_add(1);
        content_bytes = content_bytes.saturating_add(size);
    }
    if new_objects == 0 {
        return SpaceCost::Negligible;
    }
    SpaceCost::ObjectWrite {
        new_objects,
        content_bytes,
        allocation_unit,
    }
}

/// Which part of a repository a volume was chosen for.
///
/// This travels out of [`volume_for`] alongside the path so that the caller which has to
/// *name* the disk to the user repeats the domain's answer instead of re-deriving it. A
/// second place that decides "store or worktree" is a second place that can disagree, and
/// the disagreement would be invisible: the warning would price one drive and blame
/// another.
///
/// Two arms because those are the two things a user owns and can clean up. The distinction
/// only exists because the store may be elsewhere (`GIT_DIR`, linked worktrees,
/// submodules); when it is not, both arms resolve to the same path and the role is the
/// one the cost actually landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeRole {
    /// The object store: new loose objects.
    Store,
    /// The checked-out files.
    Worktree,
}

/// The volume a cost is asked of, as the role that decides it plus the path to probe.
///
/// The rule it encodes is the one the volume probe cannot derive on its own — the
/// object store and the worktree can be on different volumes (linked worktrees
/// measured in `.tmp/diskprobe-1212`, submodules by the same `.git`-file mechanism), so
/// an advisory must be asked of the volume the cost lands on rather than of "the
/// repository folder".
///
/// What decides each arm is **where the new bytes are written**, not where they were
/// read from. That distinction is the difference between a useful warning and a
/// confident all-clear on a linked worktree:
///
/// * [`SpaceCost::ObjectWrite`] writes the new loose objects — into the store.
///   For a linked worktree or submodule that is the *common* directory, which the
///   measurement above shows is elsewhere: asking the checkout volume here would check
///   a drive the commit never touches. The worktree files themselves are not part of
///   this cost — they are already on disk, and this arm reads their lengths rather
///   than writing them.
/// * [`SpaceCost::WorktreeWrite`] is the one arm whose bytes land in the checkout.
pub fn volume_for<'a>(
    cost: &SpaceCost,
    worktree: &'a Path,
    store: &'a Path,
) -> (VolumeRole, &'a Path) {
    match cost {
        SpaceCost::ObjectWrite { .. } => (VolumeRole::Store, store),
        SpaceCost::WorktreeWrite { .. } => (VolumeRole::Worktree, worktree),
        // Unknowable and negligible costs produce no warning, so the volume is never
        // asked about; returning the worktree keeps the function total without
        // inventing a third answer that would later look meaningful.
        SpaceCost::Unknowable | SpaceCost::Negligible => (VolumeRole::Worktree, worktree),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verbatim `count-objects -v` from `.tmp/cospec-1212/repo` after a commit and a
    /// `git gc` — the whole key list, in git's order, with the trailing key
    /// `size-garbage:` that a hand-written fixture would forget.
    const REAL: &str = "count: 0\nsize: 0\nin-pack: 6\npacks: 1\nsize-pack: 3\nprune-packable: 0\ngarbage: 0\nsize-garbage: 0\n";

    #[test]
    fn real_output_reads_both_sizes() {
        let size = parse_count_objects(REAL).expect("real output parses");
        assert_eq!(size.loose_kib, 0);
        assert_eq!(size.packed_kib, 3);
        assert!(!size.has_alternates);
        assert_eq!(size.total_kib(), 3);
    }

    #[test]
    fn empty_and_crlf_shapes_parse() {
        // A repository with no objects genuinely has an empty store: `None` (cannot
        // read) and "zero bytes" (read, and it is empty) stay different answers.
        let fresh = parse_count_objects("count: 0\nsize: 0\nin-pack: 0\npacks: 0\nsize-pack: 0\nprune-packable: 0\ngarbage: 0\nsize-garbage: 0\n")
            .expect("fresh repo parses");
        assert_eq!(fresh.total_kib(), 0);
        // A trailing CR must not ride into the value: `"3\r"` does not parse as an
        // integer, so without the strip a CRLF-carrying relay would silence every
        // warning rather than mis-read one.
        let crlf = parse_count_objects("count: 1\r\nsize: 4\r\nsize-pack: 8\r\n").expect("crlf");
        assert_eq!(crlf.total_kib(), 12);
    }

    #[test]
    fn the_human_readable_form_is_refused_rather_than_misread() {
        // Measured, `.tmp/cospec-1212`: `count-objects -v -H` prints `size: 8.93 KiB`
        // and `size-pack: 0 bytes` for the store whose plain `-v` output is REAL above.
        // A parser that grabbed the leading digits would read 8 KiB where the truth is
        // 8.93 — and at `1.5 MB` it would read 1 MiB, i.e. understate a gc's peak by
        // half. `None` means the advisory goes quiet, which is the correct response to
        // "the caller passed the wrong flag" and the only response that is not a lie.
        const HUMAN: &str = "count: 6\nsize: 8.93 KiB\nin-pack: 0\npacks: 0\nsize-pack: 0 bytes\nprune-packable: 0\ngarbage: 0\nsize-garbage: 0 bytes\n";
        assert!(
            parse_count_objects(HUMAN).is_none(),
            "-H output must not be parsed as KiB"
        );
    }

    #[test]
    fn the_bare_form_is_not_key_value_and_is_not_parsed() {
        // Measured: `git count-objects` without `-v` prints one prose sentence
        // ("3 objects, 0 kilobytes"), not the key/value form. It contains the word
        // "kilobytes" but no `size: ` line, so it lands here. Pinning it kills the
        // tempting shortcut of "just run count-objects and see what comes back": with
        // no `size:` key the answer must be `None`, never a zero that reads as "empty
        // store, all clear".
        assert!(parse_count_objects("3 objects, 0 kilobytes\n").is_none());
    }

    #[test]
    fn a_malformed_value_is_not_read_as_zero() {
        // The false all-clear is the failure this pins, and the shapes below are the
        // ones git itself can produce: `8.93` and `0 bytes` are real `-H` values, a
        // localised digit group is what a non-C locale could do to a future version,
        // and a negative would mean the field changed meaning.
        assert!(parse_count_objects("count: 1\nsize: 29.3\nsize-pack: 8\n").is_none());
        assert!(parse_count_objects("count: 1\nsize: 1,234\nsize-pack: 8\n").is_none());
        assert!(parse_count_objects("count: 1\nsize: -4\nsize-pack: 8\n").is_none());
        assert!(
            parse_count_objects("count: 1\nsize: 4\n").is_none(),
            "a store read that never reports the packed half is not an upper bound"
        );
    }

    #[test]
    fn a_key_that_merely_contains_size_is_not_the_size_key() {
        // `size-garbage:` is in real output today; a future `size-pack-alternate:` would
        // be the dangerous one. Anchoring on the exact `key: ` prefix covers both.
        let size = parse_count_objects(
            "count: 1\nsize: 4\nsize-pack: 8\nsize-garbage: 9999\nsize-pack-extra: 99999\n",
        )
        .expect("extra keys must not confuse the parser");
        assert_eq!(size.total_kib(), 12);
    }

    #[test]
    fn alternates_are_detected_in_the_store_read() {
        // Verbatim from `.tmp/cospec-1212/clone2` (a `git clone --shared`): every size
        // is zero and an `alternate:` line names where the objects really are. So the
        // two numbers describe nothing, and any store-side estimate built from them —
        // the one this read exists to feed — would be a guaranteed all-clear on a repo
        // that can fill the disk; the flag is what forbids that.
        const SHARED: &str = "count: 0\nsize: 0\nin-pack: 0\npacks: 0\nsize-pack: 0\nprune-packable: 0\ngarbage: 0\nsize-garbage: 0\nalternate: D:/item/ai-git/.tmp/cospec-1212/repo/.git/objects\n";
        let with_alt = parse_count_objects(SHARED).expect("alternate line parses");
        assert!(with_alt.has_alternates);
        assert_eq!(with_alt.total_kib(), 0);
    }

    #[test]
    fn transfer_and_negligible_arms_never_produce_a_number() {
        // D88's fact encoded as a type: an arm that returns `Some` here is an arm
        // somebody filled with a guess.
        assert_eq!(SpaceCost::Unknowable.estimated_bytes(), None);
        assert_eq!(SpaceCost::Negligible.estimated_bytes(), None);
        assert_eq!(
            advise(&SpaceCost::Unknowable, Some(1)),
            Advice::Silent,
            "an unknowable cost must stay quiet even on a full volume"
        );
    }

    #[test]
    fn a_zero_estimate_never_warns() {
        // `git add` of an empty file, or a checkout with no incoming bytes: `Some(0)`
        // would make `free < needed` false everywhere *except* a genuinely full volume,
        // where it would fire on an operation that writes nothing.
        assert_eq!(
            SpaceCost::ObjectWrite {
                new_objects: 0,
                content_bytes: 0,
                allocation_unit: Some(4096),
            }
            .estimated_bytes(),
            None
        );
        assert_eq!(
            advise(&SpaceCost::WorktreeWrite { bytes: 0 }, Some(0)),
            Advice::Silent
        );
    }

    #[test]
    fn many_tiny_files_are_costed_by_their_count_not_their_content() {
        // The measured case this arm exists for: 20,000 distinct one-byte files,
        // 88,894 bytes of content, 12,908 KiB of free space consumed
        // (`.tmp/spaceover-1212/out4.log` F). A content-only estimate would have printed
        // ~87 KiB and stayed silent about a 12.6 MB write.
        let cost = SpaceCost::ObjectWrite {
            new_objects: 20_000,
            content_bytes: 88_894,
            allocation_unit: Some(4096),
        };
        let needed = cost.estimated_bytes().expect("estimate");
        // 12,908 KiB is what git actually took (df-based). The model must clear it —
        // underestimating is the direction this arm exists to fix — and the ceiling is
        // here to catch a term applied twice or multiplied where it should be added.
        // The observed ratio at these inputs is 6.2× (an 80,380 KiB estimate), because
        // NTFS keeps a 16-byte object inside its MFT record and never allocates the
        // cluster this model charges; that overestimate is accepted in `allocation_unit`'s
        // docs, and the 8× bound is only a regression fence, not a claim of accuracy.
        let measured = 12_908_u64 * 1024;
        assert!(
            needed >= measured,
            "estimate {needed} is below the {measured} bytes measured on disk"
        );
        assert!(
            needed <= measured * 8,
            "estimate {needed} is more than 8× the {measured} measured bytes; \
             the per-object term is being applied more than once"
        );
        // And it must be the count, not the content, doing the work: 100× the content is
        // what the pre-fix estimator printed for this exact fixture.
        assert!(needed > 100 * 88_894);
    }

    #[test]
    fn one_large_file_is_costed_by_its_content_not_its_count() {
        // The counter-case that keeps the per-object term from being a tax: one 60 MB
        // incompressible file measured 1.0003× its own size. On a 4 KiB-cluster volume
        // the per-object term must stay a rounding error, or this arm would inflate every
        // ordinary commit.
        let cost = SpaceCost::ObjectWrite {
            new_objects: 1,
            content_bytes: 60_017_664,
            allocation_unit: Some(4096),
        };
        let needed = cost.estimated_bytes().expect("estimate");
        // Content plus the 5 % headroom plus one cluster: if the per-object term were
        // applied anywhere but once, or content were multiplied by the unit instead of
        // added to it, this bound is missed by orders of magnitude.
        let ceiling = 60_017_664u64.saturating_mul(106) / 100;
        assert!(
            needed <= ceiling,
            "one 60 MB file estimated {needed}, above {ceiling} = content + headroom"
        );
    }

    #[test]
    fn an_unknown_allocation_unit_withdraws_the_estimate() {
        // The direction is the whole point: without the volume's unit the only number
        // left is the content sum, measured 41× too low for a many-small-files commit
        // (`.tmp/spaceover-1212/out2.log` E). Silence beats a confident understatement.
        assert_eq!(
            SpaceCost::ObjectWrite {
                new_objects: 20_000,
                content_bytes: 88_894,
                allocation_unit: None,
            }
            .estimated_bytes(),
            None
        );
        assert_eq!(
            advise(
                &SpaceCost::ObjectWrite {
                    new_objects: 20_000,
                    content_bytes: 88_894,
                    allocation_unit: None,
                },
                Some(1),
            ),
            Advice::Silent,
            "a volume that will not say its cluster size must not produce a number"
        );
    }

    #[test]
    fn a_partial_size_read_withdraws_the_commit_estimate() {
        // The direction that matters: one path the reader could not stat must not turn
        // into "the rest is small, all clear". Silence is the only honest output when the
        // selection is only partly measured, no matter how small the measured part is.
        assert_eq!(
            object_write_cost([1], 1, Some(4096)),
            SpaceCost::Unknowable,
            "one unreadable path among one readable one"
        );
        assert_eq!(
            object_write_cost((0..5_000).map(|_| 4_096), 1, Some(4096)),
            SpaceCost::Unknowable,
            "a large measured set is still a partial read"
        );
        assert_eq!(
            advise(&object_write_cost([1], 1, Some(4096)), Some(1)),
            Advice::Silent,
            "and a withdrawal prints nothing even on a full volume"
        );
    }

    #[test]
    fn an_empty_selection_is_negligible_rather_than_unknowable() {
        // Distinguishable on purpose: "nothing selected" is a fact about the commit,
        // "could not measure" is a fact about the reader, and a future caller that wants
        // to say something about one of the two must be able to tell them apart.
        assert_eq!(object_write_cost([], 0, Some(4096)), SpaceCost::Negligible);
        assert_eq!(object_write_cost([], 0, Some(4096)).estimated_bytes(), None);
    }

    #[test]
    fn the_count_is_one_object_per_path_and_the_sum_is_the_content() {
        // The sizes-only reader cannot hash, so it cannot dedupe; the rule is one object
        // per path and this pins the arithmetic that follows from it.
        assert_eq!(
            object_write_cost([100, 200, 300], 0, Some(4096)),
            SpaceCost::ObjectWrite {
                new_objects: 3,
                content_bytes: 600,
                allocation_unit: Some(4096),
            }
        );
    }

    #[test]
    fn the_boundary_is_the_estimate_itself() {
        let cost = SpaceCost::ObjectWrite {
            new_objects: 0,
            content_bytes: 1000,
            allocation_unit: Some(4096),
        };
        let needed = cost.estimated_bytes().expect("estimate"); // 1050
        assert_eq!(needed, 1050);
        assert_eq!(
            advise(&cost, Some(needed)),
            Advice::Silent,
            "exactly enough is enough"
        );
        assert_eq!(
            advise(&cost, Some(needed - 1)),
            Advice::Tight {
                needed,
                free: needed - 1
            }
        );
    }

    #[test]
    fn an_unreadable_volume_silences_rather_than_warning() {
        // Must not warn: that would fire on every unreadable mount, and "could not
        // read the disk" is not a disk-space warning.
        assert_eq!(
            advise(
                &SpaceCost::WorktreeWrite {
                    bytes: 1_000_000_000,
                },
                None,
            ),
            Advice::Silent
        );
    }

    #[test]
    fn tight_names_both_numbers_so_the_copy_can_be_checkable() {
        // The copy says «释放约 X 空间»; a unit-variant of Advice that only names one
        // number would silently make that sentence impossible.
        let advice = advise(
            &SpaceCost::WorktreeWrite {
                bytes: 2 * 1024 * 1024 * 1024,
            },
            Some(1024 * 1024 * 1024),
        );
        let Advice::Tight { needed, free } = advice else {
            panic!("2 GiB of incoming files against 1 GiB free must warn");
        };
        assert!(needed > free);
        // Raw byte counts, not strings: the UI owns the only byte formatter.
        assert_eq!(free, 1024 * 1024 * 1024);
    }

    #[test]
    fn headroom_never_overflows_into_a_small_number() {
        let cost = SpaceCost::WorktreeWrite { bytes: u64::MAX };
        let estimated = cost.estimated_bytes().expect("huge write still estimates");
        // The regression this pins: `base * 105 / 100` saturates at u64::MAX and then
        // divides *down* to ~1.8e17, which is smaller than the write it describes —
        // saturation in the wrong direction, silencing the loudest warning there is.
        assert_eq!(
            estimated,
            u64::MAX,
            "saturating, never wrapping or dividing down"
        );
    }

    #[test]
    fn a_store_cost_is_asked_of_the_store_volume() {
        let worktree = Path::new("/repo/worktree");
        let store = Path::new("/shared/.git");
        assert_eq!(
            volume_for(&SpaceCost::WorktreeWrite { bytes: 1 }, worktree, store),
            (VolumeRole::Worktree, worktree),
            "worktree bytes land on the checkout volume, measured .git growth of 0"
        );
        assert_eq!(
            volume_for(
                &SpaceCost::ObjectWrite {
                    new_objects: 1,
                    content_bytes: 1,
                    allocation_unit: Some(4096),
                },
                worktree,
                store
            ),
            (VolumeRole::Store, store),
            "a commit writes new loose objects into the store, which for a linked \
             worktree is the common dir on another volume; the worktree files are only \
             read to size them — and the allocation unit that prices each new object is \
             the store volume's, not the checkout's"
        );
    }

    #[test]
    fn the_arms_that_never_warn_still_answer_with_the_checkout() {
        // Pinned separately from the test above because the point here is the *role*, not
        // the path: an unpriced cost must not come back naming the store, since the only
        // consumer of the role is the dialog that tells the user which disk to clean, and
        // silence has no disk to name.
        let worktree = Path::new("/repo/worktree");
        let store = Path::new("/shared/.git");
        for cost in [SpaceCost::Unknowable, SpaceCost::Negligible] {
            assert_eq!(
                volume_for(&cost, worktree, store),
                (VolumeRole::Worktree, worktree),
                "{cost:?} produces no warning, so the fallback must never be shown"
            );
        }
    }
}
