//! Whether a repository should be given a `commit-graph`, and what it costs.
//!
//! DESIGN.md 4.5 虚拟化与内存策略: 「依赖仓库内的 `commit-graph` 文件（缺失时后台生成），把图渲染从
//! O(仓库) 降为 O(可见)」. This module is the 「后台生成」 decision kernel — pure, std-only, and
//! deliberately free of any process or filesystem access. The adapter answers mechanical questions
//! (does the artefact exist, how big is it, how long did the last walk take) and every judgement
//! about *whether* to write lives here, where the constants below are visible together and can be
//! re-derived from the probes that produced them.
//!
//! ## The measured base
//!
//! All rows from `.tmp/cg-probe{7,8,9,10}.log`, git 2.56.0.windows.2, every repository probed with
//! `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null` and an empty `HOME`; timings best-of-three
//! after one unmeasured warm-up launch, with the timer read from `$EPOCHREALTIME` so the harness
//! measures no process of its own. Probes 11 and 12 cover the artefact *shapes* (chain vs single
//! file, and which directory holds them) and are cited at the adapter that acts on them; probe 13
//! prices the second walk site and is cited at that site.
//!
//! **The artefact is exactly `1112 + 60 × commits` bytes.** Six single-file graphs over a
//! merge-bearing history fit that line with no residual (1 020 → 62 312 B, 2 550 → 154 112,
//! 5 100 → 307 112, 10 200 → 613 112, 20 400 → 1 225 112, 40 800 → 2 449 112), and the same pair
//! measured twice across a 200-commit growth gives 14 731 292 → 14 743 292 — a delta of exactly
//! 200 × 60. So the artefact's length is a lossless index of its coverage, which is what lets this
//! policy know how big a graph *is* without asking git.
//!
//! **Writing costs `19 ms + 4.04 µs × commits`, as an upper envelope.** Measured
//! `commit-graph write --reachable`: 23 ms at 1 020, 25 at 2 550, 33 at 5 100, 46 at 10 200, 78 at
//! 20 400, 131 at 40 800, 2 040 ms at 498 806. Those points are *not* collinear — the slope is
//! 2.7 µs/commit across the small end and 4.08 µs/commit across the large end, because a 30 MB
//! graph stops fitting in the page cache — so the line used here is drawn through the two extremes
//! (1 020 and 498 806) and over-predicts the middle by up to 30 % (101 ms predicted at 20 400
//! against 78 ms measured). Deliberate, and the direction is the one that matters: over-pricing the
//! write delays a beneficial file by one more walk, while under-pricing it puts a surprise
//! multi-second spawn in front of a user who asked to scroll. The intercept is a floor rather than
//! a git cost — the same harness times a bare no-op `git` launch at 17-20 ms — so the first
//! millisecond of history is expensive and the rest is cheap, which a rate-only model gets
//! backwards.
//!
//! **The consumer is the ordering walk, and the graph removes its O(仓库) term.** The walk is
//! `rev-list --stdin --topo-order --max-count=<limit>` (`crate::domain::history_order`), measured
//! against the argv the product actually runs at 244 k commits: 1 000 rows in 19 ms with a graph,
//! 621 ms without; 100 000 rows in 195 ms against 733 ms. The ungraphed figure is not a constant
//! per row — 21 ms at 1 020 commits, 621 ms at 244 k, i.e. 18 ms of spawn plus a term proportional
//! to the *repository*, not to the page — because `--topo-order` cannot stop at `--max-count`
//! without generation numbers: it walks every commit to prove the order. That repository-proportional
//! term is exactly the O(仓库) DESIGN 4.5 removes, and its measured slope is 602 ms ÷ 244 k commits.
//!
//! **A graph with a stale tail behaves like a fresh one.** With the graph pinned at 245 504 commits
//! and 152 501 more appended on top, the walk of the newest 1 000 ids measured 22-37 ms at every
//! step of that growth — indistinguishable from the 19 ms of a freshly written graph. The same
//! repository's ahead/behind badge over an entirely ungraphed range did decay (181 ms at 1 000
//! ungraphed commits, 342 ms at 100 000) yet stayed 4× under the 1 353 ms of the same badge with no
//! graph at all. Hence the state machine has one entry and no freshness loop: 「缺失」 is a condition
//! that a single write fixes for good, while 「陈旧」 is a condition whose remedy costs a full rewrite
//! (2 040 ms at 500 k) to recover ~160 ms from a badge that is not on any budget path. A policy
//! that chased HEAD would buy a regression with the file it exists to justify.
//!
//! ## Why there is no repository-size threshold
//!
//! An earlier draft carried a floor — "do not bother below ~10 000 commits" — and the arithmetic
//! deleted it. Price and saving are both linear in commit count, so dividing one by the other
//! cancels the size out: `4.04 ÷ 2.47` means every millisecond spent on the file returns 610 µs on
//! the *next* walk, at 1 000 commits exactly as at 400 000. What separates small repositories from
//! large ones is only the 19 ms launch floor, which amortises over more walks — hence the trigger
//! below counts recovered time rather than occurrences, and no constant floor is needed or
//! defensible.
//!
//! ## Where the wait is accepted
//!
//! The write runs on the app's scheduler tick, not inside the job whose walk produced the evidence.
//! DESIGN.md 4.5's word is 「后台生成」 and that word is doing work: the walk that reveals a missing
//! graph belongs to an operation the user *did* ask for — reverting a selection, ordering a range —
//! and appending a 2 040 ms spawn to it makes the application look as if it had got slower for no
//! reason. A background file the user never asked for should cost them a background slot. The
//! delay this buys is bounded and small: the ratio arm needs several walks before it fires anyway,
//! and the single-walk budget arm waits at most one tick — the shell's 60-second scheduler, the same
//! tick auto-fetch uses. What the walk site does keep is the *evidence*, because that is the part
//! only it can observe — see [`WalkEvidence`].
//!
//! The counter-argument, stated so the decision stays revisitable: DESIGN.md 4.3 puts 「读
//! commit-graph 头部」 on the 冷启动 path that §3 budgets 「冷启动 TTI < 300ms」, and 4.5 calls the
//! file a 「依赖」, which argues that a graph arriving a minute late leaves the user paying. The
//! measurements close that gap from the other side: the 300 ms cold-start budget is met at 244 000
//! commits with or without a graph, because the first paint is a `--first-parent` page (20-25 ms
//! either way), so nothing on a budget path is waiting for this file. The wait is therefore paid by
//! the walk that already happened, once, and by the tick that follows.

//!
//! ## Why the file is written non-split
//!
//! `--split` was rejected on measurements, not taste. Its incremental layer is genuinely cheap
//! (24-33 ms against 2 040 ms for a full rewrite) but buys nothing this policy wants, because the
//! policy never rewrites. A chain costs the reader where a single file does not (a 2-layer chain
//! doubled the reachable-count read, 101 → 215 ms; a 1-layer chain did not) and ordinary repository
//! hygiene destroys it: `git gc` emptied a split chain outright (files=0, 5 219 ms) while leaving a
//! single-file graph byte-identical at 29 905 472 B (6 067 ms, rc 0). A split policy would also
//! have to survive `--split` over an existing single file being a silent 17 ms no-op that still
//! exits 0 — and this policy treats exit status as no evidence at all, because probe 7 measured
//! `write --reachable` under a repository-local `core.commitGraph=false` warning, writing nothing,
//! and exiting 0.
//!
//! A chain the *user* has is left exactly as found: its directory is a fact git's own readers
//! honour, so it satisfies [`GraphState::Chain`] and no write is attempted. Deleting or superseding
//! someone else's artefact to simplify our accounting is not on the table.
//!
//! ## Boundary
//!
//! This module decides; it does not act. The caller owns the spawn, and per the rule DESIGN 4.12.3
//! states for git work (「禁止在 tokio 上跑 git」) it must be the mutation lane. Nothing here can
//! fail, block, or touch a repository.

use std::time::Duration;

/// Bytes the commit-graph format stores per commit entry.
///
/// The slope of the size law recorded in the module doc: six measured artefacts minus their fixed
/// 1 112 B, divided by their commit counts, give 60.0 in all six cases and in the 200-commit delta.
/// The format keeps a generation number, a commit timestamp and two large-binary-search offsets
/// per entry, so it is a layout constant rather than a property of these repositories.
pub const COMMIT_GRAPH_BYTES_PER_COMMIT: u64 = 60;

/// Fixed tables at the front of a commit-graph chunk file, in bytes.
///
/// The constant term of the measured size law (`1 020 × 60 = 61 200` against an artefact of
/// 62 312 B; the residue is identical at all six sizes). A file shorter than this is not a
/// commit-graph whatever it claims, which is the only structural damage test that costs one
/// `stat` — see [`classify_graph_state`] for why a read cannot detect it.
pub const COMMIT_GRAPH_MIN_BYTES: u64 = 1_112;

/// Time every `git` launch pays before it looks at the repository, in ns.
///
/// One number doing two jobs, because measurement says they are the same job: the intercept of the
/// write-cost line (19 ms after removing 4.04 µs × commits) and the floor of the ungraphed walk
/// (21 ms at 1 020 commits, best of three), and the cost of a no-op spawn in the same harness
/// (17-20 ms). Naming it once is what makes "a graph bought below this line is bought with
/// rounding error" a checkable claim instead of a vibe.
const SPAWN_FLOOR_NS: u64 = 19_000_000;

/// Marginal cost of one more commit in a `commit-graph write`, in ns.
///
/// `(2 040 ms − 23 ms) ÷ (498 806 − 1 020)`, the two extremes of the measured range. The mid-range
/// measurements sit below this line by up to 30 % — see the module doc for why the over-estimate is
/// the only defensible direction.
const COMMIT_GRAPH_WRITE_NS_PER_COMMIT: u64 = 4_040;

/// Time the ordering walk saves per commit a graph covers, in ns.
///
/// `602 ms ÷ 244 000 commits` — the 621 ms ungraphed minus the 19 ms graphed walk at the size the
/// probe used. Cross-checked against the size sweep, where it predicts 40 800 commits at
/// 19 + 101 = 120 ms against 107-118 ms measured. This is the O(仓库) term of the module doc, and
/// because it is the *slope*, using it rather than the absolute makes the trigger dimensionless.
const WALK_SAVINGS_NS_PER_COMMIT: u64 = 2_470;

/// What the artefact looks like, as far as a `stat` can tell.
///
/// Distinguished by what a writer must *not* do, which is why "present" is not one case: a
/// user-owned chain is present and must be left alone, while a truncated file is present and is the
/// one state where writing is a repair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphState {
    /// No graph anywhere: no usable `objects/info/commit-graph`, and nothing in
    /// `objects/info/commit-graphs/` that names a layer. An empty chain *directory*, and a
    /// `commit-graph-chain` that lists nothing, both land here — probe 11 measured both reading
    /// through to whatever else is on disk (221 ms and 225 ms for `rev-list --count HEAD` over
    /// 498 806 commits beside a valid single file, against 1 185-1 259 ms with no graph), so they
    /// are not separate states, and with no single file either, they are exactly "no graph".
    Missing,
    /// A split chain with at least one layer — `commit-graphs/commit-graph-chain` is non-empty.
    /// Git's readers honour a chain, so this is a working graph whatever its provenance.
    Chain,
    /// A single file too short to hold one entry per commit (see [`classify_graph_state`]).
    Corrupt,
    /// A single file, structurally plausible — whether or not a chain directory exists beside it.
    Present,
}

impl GraphState {
    /// Whether a usable graph exists, i.e. whether the app's fast path has its dependency.
    pub fn is_usable(self) -> bool {
        matches!(self, Self::Present | Self::Chain)
    }

    /// Whether writing would change anything the readers see.
    ///
    /// 「缺失时后台生成」 covers [`Self::Missing`]; [`Self::Corrupt`] belongs here too because it
    /// behaves like missing — measured, a 400-byte truncation and a text file both left reads at
    /// the no-graph 20-25 ms with no error — while additionally making any integrity story the app
    /// tells about this repository false.
    pub fn needs_write(self) -> bool {
        matches!(self, Self::Missing | Self::Corrupt)
    }
}

/// Classifies the artefact from what two `stat`s yield.
///
/// `single_bytes` is the length of `objects/info/commit-graph` and `chain_layers` the number of
/// layers a readable `objects/info/commit-graphs/commit-graph-chain` lists. There is no
/// repository-size input and there never will be: a commit-graph covers a *reachable subset* by
/// design (a fetch that moved one ref writes a layer for the new reachable set, a partial clone
/// reaches almost nothing), so "smaller than this repository" is normal and must never be read as
/// damage — which is also why the earlier draft of this function took a commit count and the draft
/// was wrong.
///
/// The damage test on the single file is one-sided for the same reason: a legitimate graph may hold
/// *more* than `1112 + 60 × n` for whatever n the caller could have had in mind, so only "too small
/// to hold the fixed tables" counts, and that much needs no second input.
///
/// ## Why the chain is asked first and the file second
///
/// Git's readers consult both locations, so "is there a usable graph" is a disjunction, and probe 11
/// measured that an empty chain location never *disables* a valid single file. The order below is
/// therefore not about reading at all — it is about what a *write* would destroy. A chain with
/// layers wins even when a valid single file also exists, because probe 11 C measured a plain
/// `write --reachable` over a repository with a one-layer chain **deleting those layers** (2 files in
/// `commit-graphs/` before, 0 after) and putting the bytes in the single-file slot. Writing over a
/// chain is the one action in this feature that can damage something the app does not own.
pub fn classify_graph_state(single_bytes: Option<u64>, chain_layers: Option<u64>) -> GraphState {
    // Zero layers is the same as no chain file for every reader-visible question this policy asks,
    // so it does not get a state: probe 11 measured both falling through to the single file, and
    // with no single file both mean "no graph". What is *not* collapsed is an unreadable chain file
    // — the port reports that as an error rather than as `None`, because `None` is what authorises a
    // write (see [`crate::ports::GitSync::graph_artefact`]).
    if chain_layers.unwrap_or(0) > 0 {
        return GraphState::Chain;
    }
    match single_bytes {
        Some(bytes) if bytes >= COMMIT_GRAPH_MIN_BYTES => GraphState::Present,
        Some(_) => GraphState::Corrupt,
        None => GraphState::Missing,
    }
}

/// Coverage implied by an artefact's length, by inverting [`COMMIT_GRAPH_BYTES_PER_COMMIT`].
///
/// This is why the policy never spawns to ask how big the repository is: the file it already
/// stat'd encodes the answer exactly, and the alternative (`rev-list --count HEAD`) measures 101 ms
/// with a graph and 509 ms once a tail is ungraphed — a count-based trigger would create the cost
/// it then measures. `None` for [`GraphState::Missing`], where there is nothing to invert; the
/// trigger's economics do not need it, because the walk's own duration carries the same
/// information.
pub fn coverage_of(artefact_bytes: Option<u64>) -> Option<u64> {
    artefact_bytes
        .filter(|bytes| *bytes >= COMMIT_GRAPH_MIN_BYTES)
        .map(|bytes| (bytes - COMMIT_GRAPH_MIN_BYTES) / COMMIT_GRAPH_BYTES_PER_COMMIT)
}

/// What one ordering walk proved, in the units this decision is priced in.
///
/// The walk site records here and the scheduler reads here, which is the only split that works:
/// the walk is the sole observer of its own duration (the execution trace in
/// [`crate::domain::trace`] is per-job, off by default, and byte-capped, so it cannot be an
/// accumulator), while the decision to write belongs to a background tick that must not be the
/// user's job. See the module doc's 「Where the wait is accepted」.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WalkEvidence {
    recovered: Duration,
    slowest: Option<Duration>,
}

impl WalkEvidence {
    /// No walks observed yet — the state a repository starts in, and the state a tick writes
    /// nothing from.
    pub fn empty() -> Self {
        Self::default()
    }

    /// What one ordering walk of measured duration `walked` would have saved had the graph existed.
    ///
    /// Saturating at zero, which is not a fudge but the measured shape: a walk of 21 ms at 1 020
    /// commits *is* the spawn floor, and a graph buys a repository that small nothing. Everything
    /// above the floor is the O(仓库) term, so this is the one place the floor is subtracted and
    /// every number downstream of it is already net.
    pub fn saving_of(walked: Duration) -> Duration {
        Duration::from_nanos(
            u64::try_from(walked.as_nanos().saturating_sub(u128::from(SPAWN_FLOOR_NS)))
                .unwrap_or(u64::MAX),
        )
    }

    /// Records one walk of measured duration `walked`.
    ///
    /// Both fields come from the same sample because the price is derived from the *observed* walk
    /// rather than from a commit count — that is what keeps the decision free of any extra spawn.
    pub fn record(&mut self, walked: Duration) {
        self.recovered = self.recovered.saturating_add(Self::saving_of(walked));
        self.slowest = Some(match self.slowest {
            Some(previous) if previous >= walked => previous,
            _ => walked,
        });
    }

    /// Walk time recovered so far, net of the spawn floor.
    pub fn recovered(&self) -> Duration {
        self.recovered
    }

    /// The slowest walk seen, which is what the price is derived from.
    pub fn slowest(&self) -> Option<Duration> {
        self.slowest
    }

    /// What writing the graph would cost for a repository whose walk took `walked`.
    ///
    /// The two measured lines composed: `SPAWN_FLOOR + 4 040 ÷ 2 470 × (walked − SPAWN_FLOOR)`. The
    /// commit count is eliminated through the walk's slope, which is what makes the decision need
    /// **no information the read lane did not already produce**. For the same reason the error runs
    /// in the safe direction: a walk slowed by something other than history size (cold packfiles, a
    /// busy disk) is priced as a bigger repository than it is, so the write looks *more* expensive,
    /// never less.
    pub fn price_for(walked: Duration) -> Duration {
        let extra = Self::saving_of(walked)
            .as_nanos()
            .saturating_mul(u128::from(COMMIT_GRAPH_WRITE_NS_PER_COMMIT));
        let marginal =
            u64::try_from(extra / u128::from(WALK_SAVINGS_NS_PER_COMMIT)).unwrap_or(u64::MAX);
        Duration::from_nanos(SPAWN_FLOOR_NS.saturating_add(marginal))
    }

    /// Whether accumulated recovered time has overtaken the price of the file.
    ///
    /// This is the arm the module doc's ratio describes, and the one that eventually covers a
    /// repository whose walks are individually too fast to hurt. Accumulated rather than counted
    /// because that is the unit the arithmetic is in: two 621 ms walks at 244 k commits recover
    /// 1 204 ms against a 1 004 ms file, while nine 2 ms walks at 800 commits are still short of
    /// their 22 ms one. Both numbers come off the same two measurement lines, so no repository is
    /// written for the crime of being small and none is made to wait out an arbitrary count.
    pub fn recovered_enough(recovered: Duration, walked: Duration) -> bool {
        recovered >= Self::price_for(walked)
    }

    /// Whether one walk is already outside the budget DESIGN.md 3 publishes.
    pub fn budget_exceeded(walked: Duration) -> bool {
        walked >= COMMIT_GRAPH_TRIGGER_LATENCY
    }

    /// Whether the recorded walks repay the file, ignoring whether one is needed.
    ///
    /// Either evidence repays it:
    ///
    /// - [`Self::recovered_enough`] — the walks the user has already paid for sum past the price.
    /// - [`Self::budget_exceeded`] — a single walk at or beyond 300 ms means the user is *already*
    ///   past the latency this project published (see [`COMMIT_GRAPH_TRIGGER_LATENCY`]), and making
    ///   them miss twice to prove a point the first miss already made is policy for its own sake.
    pub fn repaid(&self) -> bool {
        // The price is derived from the *observed* walk, so it has to be derived from something: a
        // caller with no walk at all has no evidence, however much "recovered" time it claims.
        let Some(slowest) = self.slowest else {
            return false;
        };
        Self::recovered_enough(self.recovered, slowest) || Self::budget_exceeded(slowest)
    }

    /// The whole decision: does this repository need the file, and have its walks paid for it?
    ///
    /// `state` is re-checked here rather than trusted from the caller because writing over a user's
    /// chain is the one mistake in this feature that damages something outside the app's ownership;
    /// a policy that says "worth it" about a repository that already has a usable graph is wrong
    /// even when its arithmetic is right.
    pub fn wants_write(&self, state: GraphState) -> bool {
        state.needs_write() && self.repaid()
    }

    /// Which arm of [`Self::repaid`] fired, for the Git Console line that has to say why a file
    /// appeared in the user's `.git` ([`crate::domain::trace`]'s job trace is the only place a user
    /// can ask this).
    pub fn reason(&self) -> Option<WriteReason> {
        let slowest = self.slowest?;
        if Self::budget_exceeded(slowest) {
            Some(WriteReason::BudgetExceeded)
        } else if Self::recovered_enough(self.recovered, slowest) {
            Some(WriteReason::Repaid)
        } else {
            None
        }
    }
}

/// Which of the two evidences in [`WalkEvidence::repaid`] justified a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteReason {
    /// One walk reached [`COMMIT_GRAPH_TRIGGER_LATENCY`], so the user is already outside a
    /// published budget.
    BudgetExceeded,
    /// No single walk hurt, but the walks together recovered more than the file costs.
    Repaid,
}

/// Latency at which one walk is already outside a budget DESIGN.md publishes.
///
/// See [`WalkEvidence::repaid`] for how this number is sourced. It is a threshold on the
/// *walk*, so unlike a size floor it is measured in the unit the user feels.
pub const COMMIT_GRAPH_TRIGGER_LATENCY: Duration = Duration::from_millis(300);

#[cfg(test)]
mod tests {
    use super::*;

    /// The size law on the six measured artefacts, not on a fixture.
    #[test]
    fn the_size_law_predicts_every_measured_artefact() {
        for (commits, bytes) in [
            (1_020u64, 62_312u64),
            (2_550, 154_112),
            (5_100, 307_112),
            (10_200, 613_112),
            (20_400, 1_225_112),
            (40_800, 2_449_112),
        ] {
            assert_eq!(
                COMMIT_GRAPH_MIN_BYTES + commits * COMMIT_GRAPH_BYTES_PER_COMMIT,
                bytes,
                "{commits} commits"
            );
            // And the inversion is exact, including the truncation of the division.
            assert_eq!(coverage_of(Some(bytes)), Some(commits));
        }
        assert_eq!(coverage_of(None), None);
        assert_eq!(coverage_of(Some(400)), None);
    }

    /// The write model brackets the five measured points: never much below, over-pricing allowed.
    #[test]
    fn the_write_model_brackets_the_measured_points() {
        // Priced through a walk's saving, which is how the policy actually uses it: a repository of
        // `commits` commits misses a walk of 19 ms + 2.47 µs × commits.
        for (commits, measured_ms) in [
            (1_020u64, 23u64),
            (5_100, 33),
            (10_200, 46),
            (20_400, 78),
            (498_806, 2_040),
        ] {
            let saving = Duration::from_nanos(commits * WALK_SAVINGS_NS_PER_COMMIT);
            let modelled = WalkEvidence::price_for(saving + Duration::from_nanos(SPAWN_FLOOR_NS))
                .as_millis() as u64;
            // One frame of slack below: the model is a cost, and understating a cost is the
            // direction that surprises the user.
            assert!(
                modelled + 16 > measured_ms,
                "{commits} commits: modelled {modelled} ms is below the measured {measured_ms} ms"
            );
            // A third above at most: an envelope that over-prices by more than that would refuse
            // files the measurements say are worth writing.
            let ceiling = measured_ms + measured_ms / 3 + 16;
            assert!(modelled < ceiling, "{commits} commits: modelled {modelled} ms over-prices the measured {measured_ms} ms");
        }
    }

    /// A repository the size of a toy is not worth a file for a walk nobody noticed.
    #[test]
    fn the_smallest_repositories_pay_the_floor_first() {
        let walked = Duration::from_millis(21);
        // Net of the floor, the whole walk is 2 ms of history.
        assert_eq!(WalkEvidence::saving_of(walked), Duration::from_millis(2));
        // The 19 ms + 4 µs/commit price for 1 020 commits is 22.27 ms, so eleven 2 ms recoveries
        // are short of it and twelve clear it. Counting in nanoseconds rather than in walks is the
        // point: the caller never has to know this ratio, only to keep calling `record`.
        let mut evidence = WalkEvidence::empty();
        for _ in 0..11 {
            evidence.record(walked);
        }
        assert_eq!(evidence.recovered(), Duration::from_millis(22));
        assert!(!evidence.wants_write(GraphState::Missing));
        evidence.record(walked);
        assert!(evidence.wants_write(GraphState::Missing));
        assert_eq!(evidence.reason(), Some(WriteReason::Repaid));
        // A walk entirely inside the floor recovers nothing, so a caller that accumulates
        // [`WalkEvidence::saving_of`] can never build a case out of it however often it runs —
        // this is the invariant that replaces a repository-size floor.
        let fast = Duration::from_millis(15);
        assert_eq!(WalkEvidence::saving_of(fast), Duration::ZERO);
        let mut never = WalkEvidence::empty();
        for _ in 0..1_000 {
            never.record(fast);
        }
        assert_eq!(never.recovered(), Duration::ZERO);
        assert!(!never.wants_write(GraphState::Missing));
        assert_eq!(never.reason(), None);
    }

    /// The ratio arm on its own, with the budget arm unable to fire.
    #[test]
    fn fast_walks_accumulate_without_ever_hurthing_once() {
        // A 250 ms walk prices the file at 19 + 231 × 1.636 = 398 ms, and it is *inside* the 300 ms
        // budget, so the budget arm stays shut and only the ratio can decide.
        let walked = Duration::from_millis(250);
        assert!(COMMIT_GRAPH_TRIGGER_LATENCY > walked);
        let price = WalkEvidence::price_for(walked);
        assert!(
            price.as_millis() > 390 && price.as_millis() < 405,
            "{price:?}"
        );
        let mut evidence = WalkEvidence::empty();
        evidence.record(walked);
        assert_eq!(evidence.slowest(), Some(walked));
        assert!(!evidence.wants_write(GraphState::Missing));
        assert_eq!(evidence.reason(), None);
        evidence.record(walked);
        // 2 × 231 ms of recovered walk now exceeds the 398 ms file.
        assert!(evidence.wants_write(GraphState::Missing));
        assert_eq!(evidence.reason(), Some(WriteReason::Repaid));
    }

    /// The 244 k figure the module doc quotes, which reaches the decision on one walk.
    #[test]
    fn one_walk_past_the_published_budget_is_evidence_enough() {
        let mut evidence = WalkEvidence::empty();
        let walked = Duration::from_millis(621);
        assert_eq!(WalkEvidence::saving_of(walked), Duration::from_millis(602));
        // 19 ms + 244 000 × 4.04 µs ≈ 1 005 ms, so the ratio has not been repaid by a single walk —
        // the budget arm is what acts, on the user's first miss rather than a second one.
        let price = WalkEvidence::price_for(walked);
        assert!(
            price.as_millis() > 990 && price.as_millis() < 1_020,
            "{price:?}"
        );
        assert_eq!(evidence.recovered(), Duration::ZERO);
        evidence.record(walked);
        assert!(evidence.recovered() < price);
        assert!(evidence.wants_write(GraphState::Missing));
        assert_eq!(evidence.reason(), Some(WriteReason::BudgetExceeded));
        assert_eq!(COMMIT_GRAPH_TRIGGER_LATENCY, Duration::from_millis(300));
    }

    /// The classification table, including the damage probe 7 could not detect from a read.
    #[test]
    fn a_graph_is_judged_on_what_the_files_can_prove() {
        // Nothing anywhere.
        assert_eq!(classify_graph_state(None, None), GraphState::Missing);
        // probe 7's two fixtures: a 400 B truncation of a real graph, and a text file. Both read
        // fine at 20-25 ms with no error, which is why size is the only test.
        assert_eq!(classify_graph_state(Some(400), None), GraphState::Corrupt);
        assert_eq!(classify_graph_state(Some(25), None), GraphState::Corrupt);
        assert_eq!(
            classify_graph_state(Some(14_731_292), None),
            GraphState::Present
        );
        // A chain of one or more layers is a usable graph regardless of the single-file slot, and
        // is never written over.
        assert_eq!(classify_graph_state(None, Some(1)), GraphState::Chain);
        assert_eq!(
            classify_graph_state(Some(14_731_292), Some(3)),
            GraphState::Chain
        );
        // probe 11 A/B/C: an empty chain directory, or a chain file listing nothing, never shadows
        // a valid single file — 221 ms and 225 ms against 1 185-1 259 ms ungraphed on the same
        // 498 806-commit repository. Both are Present, and both stay out of the repair path. That
        // matters beyond tidiness: probe 11 C measured that writing over a chain *deletes* its
        // layers, so a false "repair needed" here destroys somebody else's artefact every tick.
        assert_eq!(
            classify_graph_state(Some(29_929_472), Some(0)),
            GraphState::Present
        );
        assert_eq!(
            classify_graph_state(Some(29_929_472), None),
            GraphState::Present
        );
        assert!(!classify_graph_state(Some(29_929_472), Some(0)).needs_write());
        // With no single file either, the same two chain shapes are simply no graph — and they are
        // the *same* answer, which is the reason zero layers is not a state of its own.
        assert_eq!(classify_graph_state(None, Some(0)), GraphState::Missing);
        assert_eq!(
            classify_graph_state(None, Some(0)),
            classify_graph_state(None, None)
        );
        // And the chain-less size through the other arm: too small to hold the tables is
        // damage whatever the directory beside it does.
        assert_eq!(
            classify_graph_state(Some(1_111), Some(0)),
            GraphState::Corrupt
        );
        // The ownership/repair rules those states exist to encode.
        assert!(!GraphState::Chain.needs_write());
        assert!(!GraphState::Present.needs_write());
        assert!(GraphState::Missing.needs_write());
        assert!(GraphState::Corrupt.needs_write());
        assert!(GraphState::Chain.is_usable());
        assert!(GraphState::Present.is_usable());
        assert!(!GraphState::Corrupt.is_usable());
        assert!(!GraphState::Missing.is_usable());
    }

    /// The state gate outranks the arithmetic, in both directions.
    #[test]
    fn a_usable_graph_is_never_written_over_however_good_the_math() {
        let mut evidence = WalkEvidence::empty();
        for _ in 0..3 {
            evidence.record(Duration::from_millis(621));
        }
        assert!(evidence.repaid());
        assert!(evidence.wants_write(GraphState::Missing));
        assert!(!evidence.wants_write(GraphState::Chain));
        assert!(!evidence.wants_write(GraphState::Present));
        // Corrupt is the state where "write" means "repair", so it acts on the same arithmetic.
        assert!(evidence.wants_write(GraphState::Corrupt));
    }

    /// No evidence at all is not "zero evidence accumulated".
    #[test]
    fn a_caller_with_no_measured_walk_writes_nothing() {
        let evidence = WalkEvidence::empty();
        assert_eq!(evidence.recovered(), Duration::ZERO);
        assert_eq!(evidence.slowest(), None);
        assert!(!evidence.repaid());
        assert!(!evidence.wants_write(GraphState::Missing));
        assert_eq!(evidence.reason(), None);
    }

    /// The write outcome reports what it covered, because the alternative is a spawn the policy
    /// cannot afford: `commit-graph verify` measures 1 487-2 218 ms and `commit-graph read` does
    /// not exist (rc 129), so the artefact's own length is the only free answer.
    #[test]
    fn an_artefact_states_its_coverage_without_asking_git() {
        // The two ends of the measured range. 29 905 472 B is the artefact probe 10 left behind
        // `git gc`, and the count it inverts to is the `rev-list --count` git answered for that
        // same repository in the same probe (498 406).
        assert_eq!(coverage_of(Some(62_312)), Some(1_020));
        assert_eq!(coverage_of(Some(29_905_472)), Some(498_406));
        // A third, independent pair from a different session on the same fixture grown by 400
        // commits: probe 11 wrote the graph at 498 806 commits, measured 29 929 472 B, and git's own
        // `rev-list --count HEAD` answered 498 806 in the same run. Two probes, two sizes, both
        // exact — the law is not a curve fit.
        assert_eq!(coverage_of(Some(29_929_472)), Some(498_806));
        // A file shorter than the fixed tables covers nothing, and its bytes must not be
        // back-divided into a bogus count (which would come out as 6, then as 11).
        assert_eq!(coverage_of(Some(400)), None);
        assert_eq!(coverage_of(Some(1_111)), None);
        assert_eq!(coverage_of(Some(1_112)), Some(0));
        assert_eq!(coverage_of(None), None);
    }
}
