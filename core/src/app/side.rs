//! The side of the diff read path that turns content into a cache key.
//!
//! [`crate::domain::lru`] holds bytes and enforces a budget; it deliberately knows
//! nothing about diffs, so someone else has to answer three questions correctly on
//! every read: what identifies these two sides, what does an answer cost, and when
//! is consulting the cache cheaper than computing. Those three answers live here,
//! in one file, because each is a place where a lane that "just does it locally"
//! would be silently wrong.
//!
//! # Which pairs this caches, and why that set is not "everything"
//!
//! [`crate::app::diff::compute_pair_dto`] is a pure function of exactly three
//! things: the two sides' arms with their bytes and refused sizes, the whitespace
//! strategy, and the effective context. So the identity that names its answer is
//! "those two sides" — no path, no baseline, no revision, no mtime. Two baselines
//! that resolve to byte-identical sides produce the same hunks, and keying them
//! apart would spend hits to buy nothing. That is the same reading the revert lane
//! already uses: [`crate::api::FileDiffDto::worktree_token`] hashes the worktree
//! *content*, which is why one token serves all three baselines.
//!
//! Identity is only half of it; cost is the other half. The digest that names a
//! side reads that side's bytes, and a side may be up to the read ceiling
//! ([`crate::ports::BLOB_READ_LIMIT`], 1 GiB), while the compute worth amortising
//! is 69–73 ms and only on the *text* path (`bench diff 10000`: `open` 0–1 ms,
//! `read` 0–1 ms, `compute` 69–73 ms — `.tmp/bench-diffsplit.log`). Hence
//! [`digestible`], and with it the bound that makes the miss path's cost
//! provable rather than hopeful: at most two sides, each at most
//! [`MAX_DIGEST_BYTES_PER_SIDE`].
//!
//! The exclusion loses nothing, and the waterfall says so: hunks require both
//! sides to classify [`ContentKind::Text`], and `Text` requires
//! `len <= LARGE_FILE_BYTES`. A pair with an over-gate side can therefore only
//! answer `Oversized` (read-gate refusal or render gate), `Binary`, `Absent` or
//! `Image` — each a branch plus at most a header parse, none of them the 70 ms.
//! Digesting such a pair would pay a pass over up to a gigabyte to save
//! microseconds. That is also why the gate is the render gate rather than a tuned
//! "maximum hashable size": it is the exact width at which the expensive arm stops
//! existing, so no new number is introduced to maintain.
//!
//! # The key's preimage
//!
//! One leg per side, each fixed-width until the last:
//! `arm tag (1 byte) ‖ content length (u64 little-endian) ‖ content`. Both legs
//! carry the length, so `Absent` (arm 1, length 0, no content) cannot collide with
//! an empty file (arm 0, length 0), and a read-gate refusal (arm 2) is named by the
//! size it measured instead of by content it does not have. Nothing needs a
//! separator: the tag and the length are fixed width and the content comes last, so
//! no boundary between legs is movable — the property
//! [`crate::domain::digest::Sha256::with_context`] buys with a length prefix,
//! obtained here for free from the shape of the input.
//!
//! DESIGN.md 4.12.7's row still reads `key = (oldOid, newOid, 空白策略)`. It is
//! implemented as "each side identified by the content it was computed from" — the
//! worktree and index sides have no oid to name them, which is precisely why
//! [`Side::from_digest`] exists — plus the fourth leg the row omits, for the reason
//! in [`crate::domain::lru`]'s module docs: leaving context out answers a wider
//! request with narrower hunks, which is wrong rather than slow.
//!
//! # The charge is measured, never estimated
//!
//! [`LruCache::insert`] cannot see the heap behind `V`, so
//! [`CacheKey::identity_bytes`] plus [`payload_bytes`] is the budget's only input.
//! `payload_bytes` walks real capacities (`Vec::capacity`, `String::capacity`),
//! because `size_of::<FileDiffDto>()` would charge a 1 MiB diff about forty bytes
//! and turn 「LRU 64MB」 into a suggestion. It walks the fields the cached value
//! never fills today (`base`, `worktree_token`, `rename_from` — every lane attaches
//! provenance *after* computing, which is what lets one key serve four lanes)
//! rather than skipping them: a measure that is only correct for today's shape is
//! one refactor away from being wrong, and covering them costs three lines.

use crate::api::{ApiError, DiffBaselineDto, FileDiffDto, FileDiffHunkDto, FileDiffLineDto};
use crate::domain::diff::WhitespaceStrategy;
use crate::domain::digest::Sha256;
use crate::domain::lru::{
    CacheKey, CacheReport, InsertReport, LruCache, Side, DIFF_CACHE_BUDGET_BYTES,
};
use crate::ports::{BlobBytes, FileContentPair};
use std::mem::size_of;
use std::sync::{Mutex, MutexGuard};

/// The largest content this lane will feed to a digest, per side.
///
/// Not a tuned cap: it is [`crate::domain::diff::LARGE_FILE_BYTES`] under another
/// name, because the sentence that justifies the *digest* cost is a different
/// sentence from the one that justifies the *render* limit, and the gate test
/// ([`digestible`]) reads better against a name that says what it bounds. At this
/// width a miss pays at most two digests: SHA-256 compresses at 0.6–1.7 cycles per
/// byte with SHA-NI and 2–10 without, so ≈1.2–3.4 ms for 2 MiB against the 69–73 ms
/// of compute it can replace — see `core/src/domain/digest.rs` for the same
/// arithmetic on the same bound.
pub const MAX_DIGEST_BYTES_PER_SIDE: usize = crate::domain::diff::LARGE_FILE_BYTES;

/// `BlobBytes::Bytes` — the side exists and these are its bytes.
///
/// The three tags are assigned by an exhaustive `match` over [`BlobBytes`], never
/// by reading a discriminant, so a fourth arm of that enum becomes a compile error
/// here rather than a new content shape quietly reusing an old tag — which would be
/// a key collision between two different answers, in a cache whose whole contract
/// is that one key names one answer. The values are uninterpreted: only their
/// pairwise distinctness and their one-byte width matter.
const ARM_BYTES: u8 = 0;
const ARM_ABSENT: u8 = 1;
const ARM_TOO_LARGE: u8 = 2;

/// Byte width of the length leg, named because the leg's *fixed* width is what
/// makes the preimage unambiguous (`to_le_bytes` on the side's `u64` length). A
/// narrower leg would truncate a refused multi-gigabyte file onto a collision with
/// a smaller one, since [`BlobBytes::TooLarge::size`] and every size the DTO
/// carries are `u64`. The endianness is arbitrary — this preimage is never
/// displayed, parsed, or shared with another implementation — and all that matters
/// is that it is fixed, which is what stops a length's bytes from bleeding into the
/// content that follows.
const LENGTH_LEG_BYTES: usize = size_of::<u64>();

/// One side's contribution to the digest, as `(arm tag, length, content)`.
///
/// `content` is borrowed, not copied: the pair is still owned by the caller and
/// moves into the renderer untouched afterwards, so minting a key adds a read pass
/// and no allocation.
fn side_leg(side: &BlobBytes) -> (u8, u64, Option<&[u8]>) {
    match side {
        BlobBytes::Bytes(bytes) => (ARM_BYTES, bytes.len() as u64, Some(bytes.as_slice())),
        // Length 0 for the absent side: the arm tag is what separates this from an
        // empty file, and a nonzero "length of nothing" would be a claim about
        // content that is not there.
        BlobBytes::Absent => (ARM_ABSENT, 0, None),
        // No content leg, so the length leg *is* this refusal's identity — honest,
        // because the answer the waterfall produces for this arm depends on nothing
        // but the size it measured before refusing.
        BlobBytes::TooLarge { size } => (ARM_TOO_LARGE, *size, None),
    }
}

/// Whether naming this side costs no more than [`MAX_DIGEST_BYTES_PER_SIDE`] of
/// digesting. `Absent` and `TooLarge` cost nothing: they carry no content.
fn digestible(side: &BlobBytes) -> bool {
    match side {
        BlobBytes::Bytes(bytes) => bytes.len() <= MAX_DIGEST_BYTES_PER_SIDE,
        _ => true,
    }
}

/// The cache key for one pair under one rendering configuration.
///
/// `None` means "do not consult the cache for this pair", per [`digestible`] and
/// the module header's cost argument. Callers mint once and hand the same key to
/// [`DiffCache::read`]: minting is the step with a cost, so minting twice digests
/// twice.
pub fn key_for(
    pair: &FileContentPair,
    strategy: WhitespaceStrategy,
    context: usize,
) -> Option<CacheKey> {
    if !digestible(&pair.base) || !digestible(&pair.worktree) {
        return None;
    }
    let side = |side: &BlobBytes| -> Side {
        let (tag, len, content) = side_leg(side);
        let mut hasher = Sha256::new();
        hasher.update(&[tag]);
        let leg = len.to_le_bytes();
        debug_assert_eq!(
            leg.len(),
            LENGTH_LEG_BYTES,
            "the length leg must stay fixed-width for the preimage to be unambiguous"
        );
        hasher.update(&leg);
        if let Some(content) = content {
            hasher.update(content);
        }
        // `bytes` repeats the length leg as the key's second discriminator: free
        // inside a slot already sized by it, and it keeps a length-only caller able
        // to contradict a stale identity. See [`Side::bytes`].
        Side::from_digest(&hasher.finish(), len)
    };
    Some(CacheKey::new(
        side(&pair.base),
        side(&pair.worktree),
        strategy,
        context,
    ))
}

/// Resolve the viewer context lines. The client sends the value from
/// `settings.diff.contextLines`; lanes without a viewer (patch export) pass
/// `None` and receive the design default. Values below the documented minimum
/// `settings::CONTEXT_LINES_MIN` are raised to it, matching `Settings::normalize`.
///
/// This is the only definition on the read path, and it lives here rather than
/// beside its callers because [`CacheKey::context`] stores its output: a key built
/// from a raw request value and one built from a clamped value would be two keys
/// for one answer, so normalization has to sit wherever the key is minted — not in
/// a convention each caller remembers.
pub fn context_lines(context: Option<u8>) -> usize {
    context
        .unwrap_or(crate::settings::DEFAULT_CONTEXT_LINES)
        .max(crate::settings::CONTEXT_LINES_MIN) as usize
}

/// Heap bytes one cached answer owns behind its own pointers.
///
/// Capacities, never lengths or `size_of` guesses: capacity ≥ length always, and
/// capacity is what the allocator actually holds on the cache's behalf. See the
/// module header for why an estimate is not good enough here.
pub fn payload_bytes(dto: &FileDiffDto) -> usize {
    let strings = |value: &Option<String>| value.as_ref().map(String::capacity).unwrap_or(0);
    // The hunk vector and its line vectors are the payload: a 10k-line diff is one
    // `Vec<FileDiffHunkDto>` holding a few `Vec<FileDiffLineDto>` holding one
    // `String` per rendered line, so a per-line pass is the cheapest walk that is
    // still exact — the line bodies are the majority of the bytes.
    let mut bytes = dto.hunks.capacity() * size_of::<FileDiffHunkDto>();
    for hunk in &dto.hunks {
        bytes += hunk.lines.capacity() * size_of::<FileDiffLineDto>();
        for line in &hunk.lines {
            bytes += line.text.capacity();
        }
    }
    // `image` is `Option<ImagePairInfoDto>`, `Copy` all the way down and owning
    // nothing: charged zero by not appearing above rather than by a comment
    // asserting the struct is small.
    bytes += strings(&dto.worktree_token) + strings(&dto.rename_from);
    match &dto.base {
        Some(base) => bytes + strings(&base.resolved_oid) + baseline_bytes(&base.baseline),
        None => bytes,
    }
}

/// Heap behind [`DiffBaselineDto`]: only the `Revspec` arm spells anything.
fn baseline_bytes(baseline: &DiffBaselineDto) -> usize {
    match baseline {
        DiffBaselineDto::Head | DiffBaselineDto::Index => 0,
        DiffBaselineDto::Revspec { spec } => spec.capacity(),
    }
}

/// Total charge of one entry as [`LruCache::insert`] sees it from the outside: the
/// key's two identity tokens plus the measured payload. The cache adds its own slot
/// and owner-row overheads on top; these two numbers are the heap behind the
/// pointers, which is the half it cannot see.
fn entry_bytes(key: &CacheKey, dto: &FileDiffDto) -> usize {
    key.identity_bytes() + payload_bytes(dto)
}

/// The diff read cache: one process-wide [`LruCache`] plus the lock, the charge
/// measurement, and the periodic report that every read lane would otherwise
/// duplicate.
///
/// Held as `Arc<DiffCache>` by the router and by each session, exactly like
/// [`crate::app::frames::FrameVault`], because the budget is one per process
/// (DESIGN.md 4.12.7's 「LRU 64MB」 is a total, not a per-repository allowance)
/// while the entries belong to repositories that open, suspend, and close
/// independently — which is what [`DiffCache::release`] and its owner token are for
/// ([`LruCache::release_owned`]).
///
/// # Lock order
///
/// This mutex is a **leaf**: while it is held, nothing is computed and no other lock
/// is taken. Both halves are enforced by construction — [`DiffCache::lookup`] only
/// calls the cache's O(1) `get`/`observe`, and [`DiffCache::store`] measures the
/// charge and clones the answer *before* locking so the critical section is the
/// insert alone. [`DiffCache::read`] runs its `compute` closure with the lock
/// released, which is what lets a caller hold its own session lock across a whole
/// read: the edge is `session → diff cache`, never the reverse, exactly the shape
/// [`crate::app::frames::FrameVault`] already documents for the same reason.
pub struct DiffCache {
    inner: Mutex<LruCache<CacheKey, FileDiffDto>>,
}

impl Default for DiffCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DiffCache {
    /// A cache at the budget the design table mandates. There is no setter on
    /// purpose: moving the number means moving the table row first, and a runtime
    /// knob would turn 「上限 64MB」 from a requirement into a default.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(LruCache::with_budget(DIFF_CACHE_BUDGET_BYTES)),
        }
    }

    /// Locks, recovering from poisoning the way [`crate::app::frames::FrameVault`]
    /// does. The state behind this lock is an LRU order and a byte total: a panic
    /// elsewhere in the process can leave them merely *untidy* — one entry more or
    /// less than the budget, self-correcting on the next insert — but never able to
    /// answer a diff wrongly. Propagating the poison instead turns one unrelated
    /// panic into every later diff failing, which is the worse outcome and one the
    /// user has no way to act on.
    fn lock(&self) -> MutexGuard<'_, LruCache<CacheKey, FileDiffDto>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The cached answer for `key`, if any, plus the periodic report this read
    /// completed.
    ///
    /// Both under one lock so the report's counters and the hit it describes are
    /// the same instant's facts — that coincidence is why [`LruCache::observe`]
    /// exists. Logging lives here rather than in the caller so that 「命中 LRU 直接
    /// 返回」 is observable for *every* lane by construction instead of by four
    /// separate good intentions.
    pub fn lookup(&self, key: &CacheKey) -> Option<FileDiffDto> {
        let mut cache = self.lock();
        let found = cache.get(key);
        if let Some(report) = cache.observe() {
            log_report(&report);
        }
        found
    }

    /// Caches `dto` under `key` as `owner`'s entry, charging the key's identities
    /// plus the payload's measured capacities.
    ///
    /// An answer too big for the budget on its own is *served but not cached*
    /// ([`InsertReport::Rejected`]) rather than forced in: the caller already holds
    /// the value, so the honest consequence of one enormous diff is that it gets
    /// recomputed, not that it evicts every other repository's work.
    pub fn store(&self, key: &CacheKey, dto: &FileDiffDto, owner: &str) {
        // Measure and take ownership of the stored value *before* locking, and keep them
        // as separate locals rather than arguments of the `insert` call: a method call
        // evaluates its receiver before its arguments, so `self.lock().insert(x.clone(),
        // …)` acquires the mutex first and clones inside the critical section. That
        // matters because `payload_bytes` is a per-line pass over a 10k-line answer and
        // the clone is a second one — held across the process-wide mutex, one enormous
        // diff would stall every other repository's diff read for as long as its render
        // took to produce.
        let charge = entry_bytes(key, dto);
        let owned_key = key.clone();
        let owned_dto = dto.clone();
        let report = self.lock().insert(owned_key, owned_dto, charge, owner);
        match report {
            InsertReport::Stored { evicted } if evicted > 0 => {
                // Observable cache pressure, not an error: it says one answer
                // admitted itself by retiring others, which is the budget working.
                tracing::debug!(
                    owner,
                    evicted,
                    "diff cache admitted an entry by evicting older ones"
                );
            }
            InsertReport::Stored { .. } => {}
            InsertReport::Rejected { entry_bytes } => {
                tracing::debug!(
                    owner,
                    entry_bytes,
                    budget = DIFF_CACHE_BUDGET_BYTES,
                    "diff cache answer too large to cache; served uncached"
                );
            }
        }
    }

    /// One diff read: serve from cache, else compute and cache.
    ///
    /// This is the only sequence allowed in front of
    /// [`crate::app::diff::compute_pair_dto`] on the diff read lanes. A lane that
    /// calls the renderer directly is *correct* but invisible to the budget; a lane
    /// that looks up without storing never hits twice. Either drift is invisible in
    /// review, which is why the pair lives in one function.
    ///
    /// `key` is an `Option` because the caller minted it through [`key_for`], which
    /// declines over-gate pairs; `None` therefore means "compute, and do not
    /// cache", not "the caller had nothing to say". `compute` is a closure rather
    /// than the pair itself so a lane can keep its own provenance attachments inside
    /// the call and cannot cache an attached answer by accident — see
    /// [`DiffCache::lock`]'s leaf-lock rule for the other half of that choice.
    pub fn read(
        &self,
        key: Option<CacheKey>,
        owner: &str,
        compute: impl FnOnce() -> Result<FileDiffDto, ApiError>,
    ) -> Result<FileDiffDto, ApiError> {
        if let Some(key) = &key {
            if let Some(found) = self.lookup(key) {
                return Ok(found);
            }
        }
        let dto = compute()?;
        if let Some(key) = &key {
            self.store(key, &dto, owner);
        }
        Ok(dto)
    }

    /// Drops every entry `owner` stored and returns how many went. This is the
    /// close path's and the suspend path's half of the process-wide budget — see
    /// [`LruCache::release_owned`] for why scoping cannot be left to eviction order.
    pub fn release(&self, owner: &str) -> usize {
        self.lock().release_owned(owner)
    }

    /// The counters and occupancy for the diagnostics surface. Deliberately not the
    /// windowed [`LruCache::observe`]: a status read must neither count as a cache
    /// read nor consume the read lane's next log boundary.
    pub fn status(&self) -> CacheStatus {
        let cache = self.lock();
        CacheStatus {
            entries: cache.len(),
            used_bytes: cache.total_bytes(),
            hits: cache.hits(),
            misses: cache.misses(),
            budget: DIFF_CACHE_BUDGET_BYTES,
        }
    }
}

/// A non-intrusive snapshot of the cache's state, for diagnostics.
///
/// A local struct rather than [`CacheReport`] because that type is a *window*
/// report whose contract is "one per log boundary"; reusing it here would mean
/// either lying about the window or making a status read consume one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheStatus {
    pub entries: usize,
    pub used_bytes: usize,
    pub hits: u64,
    pub misses: u64,
    pub budget: usize,
}

/// One report per 2^`OBSERVE_PERIOD_BITS` reads, at `debug` — see
/// [`crate::domain::lru`]'s observability section for why the window is a power of
/// two and why the destination is the log rather than a new DTO, one IPC command
/// and a pair of message keys.
fn log_report(report: &CacheReport) {
    tracing::debug!(
        reads = report.reads,
        hits = report.hits,
        misses = report.misses,
        entries = report.entries,
        used_bytes = report.used_bytes,
        budget = report.budget,
        "diff cache window"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::DiffStatusDto;
    use crate::domain::diff::{ContentKind, FileDiff, DEFAULT_CONTEXT};
    use crate::domain::digest::Digest;

    fn pair(base: BlobBytes, worktree: BlobBytes) -> FileContentPair {
        FileContentPair { base, worktree }
    }

    fn bytes(text: &str) -> BlobBytes {
        BlobBytes::Bytes(text.as_bytes().to_vec())
    }

    fn key(base: BlobBytes, worktree: BlobBytes) -> CacheKey {
        key_for(
            &pair(base, worktree),
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        )
        .expect("fixture sides are inside the digest gate")
    }

    /// The identity *is* content, so identical bytes in must mean identical key
    /// out. This is the property the design trades the oid for: a moved HEAD whose
    /// blob is unchanged stays a hit.
    #[test]
    fn equal_content_yields_equal_keys() {
        let first = key(bytes("a\nb\n"), bytes("a\nc\n"));
        let second = key(bytes("a\nb\n"), bytes("a\nc\n"));
        assert_eq!(first, second);
        assert_eq!(first.identity_bytes(), 2 * Digest::BYTES);
    }

    /// Every leg has to bite: changing either side's content, either side's arm, or
    /// either viewer option must yield a different key, or the cache serves one
    /// pane's hunks in another's frame.
    #[test]
    fn each_leg_distinguishes() {
        let base = key(bytes("a\n"), bytes("b\n"));
        assert_ne!(base, key(bytes("a\n"), bytes("c\n")));
        assert_ne!(base, key(bytes("z\n"), bytes("b\n")));
        assert_ne!(base, key(BlobBytes::Absent, bytes("b\n")));
        assert_ne!(base, key(bytes(""), bytes("b\n")));
        assert_ne!(base, key(BlobBytes::TooLarge { size: 2 }, bytes("b\n")));
        let with = |strategy, context| {
            key_for(&pair(bytes("a\n"), bytes("b\n")), strategy, context).unwrap()
        };
        assert_ne!(
            base,
            with(WhitespaceStrategy::TrimWhitespaces, DEFAULT_CONTEXT)
        );
        assert_ne!(
            base,
            with(WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT + 1)
        );
    }

    /// `Absent` and "empty file" are different statements — a deleted or
    /// never-existing path versus a zero-byte file the user can open — and the
    /// waterfall renders them differently, so their keys must differ even though
    /// both carry zero bytes. Both directions, because the length leg is identical.
    #[test]
    fn absence_is_not_emptiness() {
        assert_ne!(
            key(BlobBytes::Absent, bytes("a\n")),
            key(bytes(""), bytes("a\n"))
        );
        assert_ne!(
            key(bytes("a\n"), BlobBytes::Absent),
            key(bytes("a\n"), bytes(""))
        );
    }

    /// Two refusals of different measured size answer differently (the card quotes
    /// the size), and a refusal must not alias real content of the same length —
    /// arm 2 has no content leg, so the tag is what does that work.
    #[test]
    fn refused_sides_are_named_by_their_size() {
        assert_ne!(
            key(BlobBytes::TooLarge { size: 1 }, bytes("a\n")),
            key(BlobBytes::TooLarge { size: 2 }, bytes("a\n"))
        );
        assert_ne!(
            key(BlobBytes::TooLarge { size: 2 }, bytes("a\n")),
            key(bytes("a\n"), bytes("a\n"))
        );
    }

    /// The over-gate exclusion in both directions, on either side: exactly at the
    /// gate is cacheable, one byte over is not, and a refusal beside an
    /// over-gate sibling stays in scope. A flipped comparison would put a
    /// full-content digest back on the miss path for the repository's largest files.
    #[test]
    fn gate_declines_oversized_sides_only() {
        let at_gate = vec![b'a'; MAX_DIGEST_BYTES_PER_SIDE];
        let over = vec![b'a'; MAX_DIGEST_BYTES_PER_SIDE + 1];
        let mint = |base, worktree| {
            key_for(
                &pair(base, worktree),
                WhitespaceStrategy::DoNotIgnore,
                DEFAULT_CONTEXT,
            )
            .is_some()
        };
        assert!(mint(BlobBytes::Bytes(at_gate.clone()), BlobBytes::Absent));
        assert!(mint(BlobBytes::Absent, BlobBytes::Bytes(at_gate)));
        assert!(!mint(BlobBytes::Bytes(over.clone()), BlobBytes::Absent));
        assert!(!mint(BlobBytes::Absent, BlobBytes::Bytes(over)));
        assert!(mint(
            BlobBytes::TooLarge { size: u64::MAX },
            BlobBytes::Absent
        ));
    }

    /// The context leg stores the **effective** value: a bare `None`, an explicit
    /// default, and a request below the floor must all land on one key, or every
    /// viewer that omits the parameter gets a private miss forever.
    #[test]
    fn context_normalization_collapses_the_request_shapes() {
        assert_eq!(
            context_lines(None),
            crate::settings::DEFAULT_CONTEXT_LINES as usize
        );
        assert_eq!(
            context_lines(Some(crate::settings::DEFAULT_CONTEXT_LINES)),
            context_lines(None)
        );
        assert_eq!(
            context_lines(Some(0)),
            crate::settings::CONTEXT_LINES_MIN as usize
        );
        assert_eq!(context_lines(Some(12)), 12);
        // Above the documented maximum the request is the request: clamping there
        // is `Settings::normalize`'s job on the way in, and silently narrowing a
        // number here would make the key disagree with the hunk list.
        assert_eq!(
            context_lines(Some(crate::settings::CONTEXT_LINES_MAX)),
            crate::settings::CONTEXT_LINES_MAX as usize
        );
    }

    /// Capacities are what the budget needs, so the measure must survive a
    /// reallocation that leaves the length unchanged. A length-based measure is
    /// identical here and would under-charge every grown vector.
    #[test]
    fn payload_charges_capacity_not_length() {
        let diff = FileDiff::compute(
            b"one\n",
            b"two\n",
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        let mut dto = FileDiffDto::text(&diff, Some(4), Some(4));
        let measured = payload_bytes(&dto);
        assert!(measured > 0, "a diff with hunks owns heap");

        let mut lines: Vec<FileDiffLineDto> = std::mem::take(&mut dto.hunks[0].lines);
        let length_before = lines.len();
        lines.reserve(length_before + 4_096);
        assert_eq!(
            lines.len(),
            length_before,
            "the fixture must not grow the length"
        );
        dto.hunks[0].lines = lines;
        assert!(
            payload_bytes(&dto) > measured,
            "a reallocated line vector has to raise the charge"
        );
    }

    /// A notice owns nothing but its optional strings: the measure must not invent
    /// heap for it, or the cache would spend budget on a card that renders one
    /// sentence.
    #[test]
    fn notice_payload_charges_no_hunks() {
        let dto = FileDiffDto::notice(DiffStatusDto::Binary, Some(9), None);
        assert_eq!(payload_bytes(&dto), 0);
    }

    /// The gate and the renderer's expensive arm are related the way the cost
    /// argument claims, checked per side across the boundary rather than asserted
    /// from a comment.
    ///
    /// Two one-directional properties, because equality would be a lie — a binary
    /// file inside the gate is digestible and never reaches the text arm, and
    /// caching that cheap answer is fine:
    /// 1. **cost bound**: a side [`digestible`] accepts carries at most the gate's
    ///    bytes, so a miss never digests more than two gate-widths;
    /// 2. **no expensive answer is declined**: a side that can reach
    ///    `FileDiff::compute` is always accepted. That arm is reached exactly when
    ///    the side has bytes classifying [`ContentKind::Text`] (the renderer's own
    ///    `side_status` in `app/diff.rs` is where it decides), and
    ///    `Text` means `len <= LARGE_FILE_BYTES`.
    ///
    /// A drift of one byte in the accepted direction puts a 70 ms compute outside
    /// the cache for the repository's largest files; in the other direction, a
    /// gigabyte digest on the miss path. Both pass every other test here.
    #[test]
    fn gate_bounds_the_digest_and_spares_the_expensive_arm() {
        let gate = MAX_DIGEST_BYTES_PER_SIDE;
        let sides = [
            BlobBytes::Absent,
            BlobBytes::TooLarge { size: u64::MAX },
            BlobBytes::TooLarge {
                size: gate as u64 + 1,
            },
            BlobBytes::Bytes(Vec::new()),
            BlobBytes::Bytes(vec![b'a'; gate - 1]),
            BlobBytes::Bytes(vec![b'a'; gate]),
            BlobBytes::Bytes(vec![b'a'; gate + 1]),
            BlobBytes::Bytes(vec![b'a'; gate * 2]),
            BlobBytes::Bytes({
                let mut bytes = vec![b'a'; 64];
                bytes[17] = 0; // binary well inside the gate
                bytes
            }),
        ];
        for side in &sides {
            let len = side.as_bytes().map_or(0, <[u8]>::len);
            if digestible(side) {
                assert!(len <= gate, "accepted a {len}-byte digest");
            }
            let reaches_text_arm = side
                .as_bytes()
                .is_some_and(|bytes| ContentKind::of(bytes) == ContentKind::Text);
            assert!(
                !reaches_text_arm || digestible(side),
                "declined the expensive arm at {len} bytes"
            );
        }
    }

    /// Provenance rides on the cached value's fields *after* compute in every lane,
    /// so today it charges zero — but the walk covers it, and this asserts the cover
    /// rather than the current zero, so the number is already right the day a lane
    /// caches an attached value.
    #[test]
    fn attached_provenance_is_counted_when_present() {
        let oid = "0".repeat(40);
        let spec = "v1.0.0-rc1".to_string();
        let dto = FileDiffDto::notice(DiffStatusDto::Text, None, None).with_base(
            crate::api::DiffBaseDto {
                baseline: DiffBaselineDto::Revspec { spec: spec.clone() },
                resolved_oid: Some(oid.clone()),
            },
        );
        assert_eq!(payload_bytes(&dto), spec.capacity() + oid.capacity());
        // Head and Index name nothing, so they add nothing.
        let head = FileDiffDto::notice(DiffStatusDto::Text, None, None).with_base(
            crate::api::DiffBaseDto {
                baseline: DiffBaselineDto::Head,
                resolved_oid: None,
            },
        );
        assert_eq!(payload_bytes(&head), 0);
    }

    /// The host's claim to the user, end to end: a miss computes and stores, the
    /// identical pair hits, and the hit is equal to the computed answer. Also pins
    /// that a hit costs no compute — the counter proves which path answered.
    #[test]
    fn miss_computes_then_hit_returns_the_same_answer() {
        let cache = DiffCache::new();
        let key = key(BlobBytes::Absent, bytes("one\nTWO\n"));
        let mut computes = 0;
        let answer = |cache: &DiffCache, computes: &mut usize| {
            cache
                .read(Some(key.clone()), "repo-a", || {
                    *computes += 1;
                    Ok(FileDiffDto::notice(DiffStatusDto::Text, None, Some(8)))
                })
                .unwrap()
        };
        let first = answer(&cache, &mut computes);
        let second = answer(&cache, &mut computes);
        assert_eq!(first, second);
        assert_eq!(computes, 1, "the second read must not compute");
        let status = cache.status();
        assert_eq!(status.hits, 1);
        assert_eq!(status.misses, 1);
        assert_eq!(status.entries, 1);
        assert!(status.used_bytes < status.budget);
    }

    /// Owner scoping is what makes 「上限 64MB」 one allowance instead of one per
    /// repository: closing a repository drops its entries and none of another's.
    #[test]
    fn release_drops_only_the_owners_entries() {
        let cache = DiffCache::new();
        for repo in ["repo-a", "repo-b"] {
            let key = key(BlobBytes::Absent, bytes(repo));
            cache
                .read(Some(key), repo, || {
                    Ok(FileDiffDto::notice(DiffStatusDto::Text, None, None))
                })
                .unwrap();
        }
        assert_eq!(cache.status().entries, 2);
        assert_eq!(cache.release("repo-a"), 1);
        assert!(cache
            .lookup(&key(BlobBytes::Absent, bytes("repo-b")))
            .is_some());
        assert!(cache
            .lookup(&key(BlobBytes::Absent, bytes("repo-a")))
            .is_none());
        assert_eq!(cache.release("repo-a"), 0, "release is idempotent");
    }

    /// A declined key is neither an error nor a cached answer: the pair is computed
    /// and simply not remembered. Silently caching a `None` key would collapse every
    /// over-gate file in the repository onto one entry.
    #[test]
    fn declined_key_computes_without_caching() {
        let cache = DiffCache::new();
        let huge = vec![b'x'; MAX_DIGEST_BYTES_PER_SIDE + 1];
        let content = pair(BlobBytes::Bytes(huge), bytes("y\n"));
        let key = key_for(&content, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT);
        assert!(key.is_none());
        let mut computes = 0;
        for _ in 0..2 {
            let dto = cache
                .read(key.clone(), "repo-a", || {
                    computes += 1;
                    crate::app::diff::compute_pair_dto(
                        &content,
                        WhitespaceStrategy::DoNotIgnore,
                        DEFAULT_CONTEXT,
                    )
                })
                .unwrap();
            assert_eq!(dto.status, DiffStatusDto::Oversized);
        }
        assert_eq!(computes, 2, "a declined pair never occupies the cache");
        assert_eq!(cache.status().entries, 0);
        assert_eq!(cache.status().hits, 0);
    }

    /// The cache and the renderer must agree on what the gate means, at the exact
    /// boundary and through the real renderer rather than a stub answer.
    ///
    /// Inside the gate the pair has a key *and* is served twice from one compute;
    /// one byte over, the key is declined, the answer is the render gate's
    /// `Oversized` notice, and the compute runs again. Those are three separate
    /// claims — key minting, waterfall arm, cache behaviour — and the test only
    /// means anything because they are asserted together: a gate flipped to `>`
    /// still declines the right pairs, and only the second read of the inside-gate
    /// case notices.
    #[test]
    fn gate_and_waterfall_agree_at_the_boundary() {
        let cases = [
            (
                "side exactly at the gate",
                vec![b'a'; MAX_DIGEST_BYTES_PER_SIDE],
                // Present at one side and absent at the other is a deletion, not an
                // absence: the waterfall reaches the text arm because `Text` is
                // `len <= LARGE_FILE_BYTES` and the gate is `>`.
                DiffStatusDto::Text,
                true,
            ),
            (
                "side one byte over the gate",
                vec![b'a'; MAX_DIGEST_BYTES_PER_SIDE + 1],
                DiffStatusDto::Oversized,
                false,
            ),
        ];
        for (name, side, expected, expect_key) in cases {
            let content = pair(BlobBytes::Bytes(side), BlobBytes::Absent);
            let dto = crate::app::diff::compute_pair_dto(
                &content,
                WhitespaceStrategy::DoNotIgnore,
                DEFAULT_CONTEXT,
            )
            .unwrap();
            assert_eq!(dto.status, expected, "{name}: waterfall arm");
            let key = key_for(&content, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT);
            assert_eq!(key.is_some(), expect_key, "{name}: key minted");

            let cache = DiffCache::new();
            let mut computes = 0;
            for read in 0..2 {
                let answer = cache
                    .read(key.clone(), "repo-a", || {
                        computes += 1;
                        crate::app::diff::compute_pair_dto(
                            &content,
                            WhitespaceStrategy::DoNotIgnore,
                            DEFAULT_CONTEXT,
                        )
                    })
                    .unwrap();
                assert_eq!(answer, dto, "{name}: read {read} served a different answer");
            }
            assert_eq!(
                computes,
                if expect_key { 1 } else { 2 },
                "{name}: the cache must serve exactly the pairs it was given a key for"
            );
        }
    }
}
