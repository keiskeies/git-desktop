//! Application-order pass for **multi-commit** history operations
//! (DESIGN.md 2.11.4, D52③, D54).
//!
//! ## The property this protects
//!
//! When the user selects several commits for revert or cherry-pick, the engine
//! applies them one at a time. For commits that are **ancestors of each other**
//! the order is not a preference but a correctness constraint, and the two
//! operations need *opposite* orders:
//!
//! - **Revert** reverse-applies each commit's patch. For `base → c1 → c2`
//!   (`c1` older) the engine must revert `c2` before `c1`: the reverse patch of
//!   `c1` only matches the tree *after* `c2` is undone. Measured (probe25, probe30,
//!   probe31): applying oldest-first is a semantic lie — the whole-commit lane
//!   surfaces a conflict at best, and the subset lane returns a misleading
//!   `patch.failed` whose wording blames the work tree when the real cause is our
//!   own application order.
//! - **Cherry-pick** forward-applies each commit's patch onto the target. The same
//!   chain must pick `c1` before `c2`. Measured directly in probe31 on git
//!   2.56.0.windows.2: `cherry-pick c1 c2` applied both cleanly (`rc=0`, file
//!   content `v2`), while `cherry-pick c2 c1` conflicted on the second commit
//!   (`CONFLICT (content)`, `rc=1`, work tree left with conflict markers).
//!
//! One topological walk rooted at the user's selection answers both, because the
//! walk is a descendant-first ordering of everything the selection reaches:
//! ranking the selection by first appearance puts every commit after its own
//! descendants and before its own ancestors, so [`Order`] only has to choose which
//! end to dispatch from. probe31 confirms the ranking is feed-order independent
//! (feeding `[c1, c3]` still emits `c3` first) and probe30 validated
//! first-appearance ranking against an independent ancestry oracle across 12
//! randomised shapes — single merge tip, unrelated tips, clock-skewed child,
//! ancestors listed first, truncation at 4 and 9 rows, every commit as its own tip
//! — with **zero** order violations.
//!
//! ## Why one walk, and not pairwise ancestry
//!
//! The obvious test — `merge_base`/`--is-ancestor` per pair — is quadratic in the
//! selection and one process spawn per comparison. Measured on a 200 000-commit
//! repository: **933 ms** per `--is-ancestor` (probe26), so `n²` spawns is unusable
//! on any real repository. A committer-date sort is *wrong*, not merely slow: a
//! child can carry an older committer date than its parent under clock skew
//! (measured child `ct=946684800` vs parent `ct=1796771210`, probe25/probe30),
//! which orders the chain backwards with total confidence. `git log --no-walk
//! --topo-order` only replays its argument order (probe24), so it cannot rank an
//! unordered selection either.
//!
//! [`crate::ports::GitRead::history_order_rank`] is the single bounded walk that
//! does: `git rev-list --stdin --topo-order --max-count=<limit>`, ids over stdin
//! (argv overflows — 1000 ids exit `126 Argument list too long`, probe29).
//!
//! ## The refusals, and why each is the honest answer
//!
//! Applying a wrong order silently mis-reverts or half-applies a chain, so every
//! case where the order cannot be *proven* is refused instead of guessed:
//!
//! - **[`HistoryWalk::Truncated`]** — the walk hit [`ORDER_WALK_ROW_BUDGET`] before it
//!   finished, so the picture is incomplete.
//! - **[`Unordered::Unreachable`]** — a selected commit is not in the walk's
//!   output. This is the shape of a stale selection: git aborts the whole call
//!   with `fatal: bad object` when an id no longer resolves (measured, probe33:
//!   `rc=128`, **zero** stdout — never a partial list), and an id that resolves to
//!   a non-commit contributes nothing to the walk (measured, probe33: a blob id
//!   exits 0 with 0 rows). Both mean "the list you acted on is out of date", and
//!   refreshing the log is the only action that can help.
//!
//! Neither refusal applies to a single selected commit, which needs no ordering
//! and therefore no walk at all: the common revert of one commit pays nothing.

use std::collections::HashSet;

use crate::domain::ids::Oid;

/// Which end of the topological order the caller dispatches from, so
/// [`dispatch`] stays a pure ordering primitive that does not know what it is
/// ordering *for*.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Descendants before ancestors — [`crate::ports::GitWrite::revert_commit`]
    /// and the subset-revert lane. See the module doc's revert bullet.
    DescendantsFirst,
    /// Ancestors before descendants — [`crate::ports::GitWrite::cherry_pick`].
    /// See the module doc's cherry-pick bullet.
    AncestorsFirst,
}

/// Row ceiling for the ordering walk, in commits.
///
/// The walk spans the distance between the two most distant selected commits, so
/// only the repository bounds it and a ceiling is required. It is priced by the
/// two resources the walk actually consumes:
///
/// - **Memory**, the binding one. The CLI lane reads a child process to EOF into a
///   buffer ([`crate::adapters::cli`]'s spawn drains stdout with `read_to_end`), and
///   a walk row is a 40-hex id plus its newline — measured at exactly **41 bytes**
///   per row at every size from 1 to 200 000 rows (probe33). The ceiling is set
///   where the raw buffer plus the parsed ids stays a rounding error against the
///   tightest memory promise in DESIGN.md §3, the 150 MB idle-RSS row: at 250 000
///   rows the payload is 10.25 MB and the `Vec<Oid>` beside it 5 MB (20 bytes per
///   id, [`crate::domain::ids::OID_LEN`]), ≈10% of that budget for the duration of
///   one operation. Doubling the ceiling would double a transient buffer to defend
///   a span no interaction produces.
/// - **Time**, never the binding one, and conditional on the graph in a way worth stating.
///   Two measured shapes: a *linear* history walks at ≈0.92 µs per row warm (200 000 rows in
///   (232 ms − 48 ms spawn floor), probe33), while a *merge-bearing* history walks at
///   1.8-2.5 µs per row **with** a commit-graph (100 000 rows at 195 ms against 244 000
///   commits, probe 9) — `--topo-order` is not the driver, topology is (the same default-order
///   walk costs 218 ms, so topo adds ~6%). Without a graph the per-row figure stops
///   describing the cost at all: the walk pays O(仓库) instead of O(可见), measured as
///   2.47 µs per commit *in the repository* (1 000 rows at 621 ms against the same 244 000
///   commits). So a ceiling cannot be priced in rows alone, and at the full ceiling a
///   merge-bearing walk is ~470 ms — which is fine, because this lane runs on a job
///   (4.12.3) and §3's 300 ms budget is a *frame* budget that was never being spent here.
///   What the number is really for is the opposite direction: it is the reason
///   DESIGN.md 4.5's commit-graph is load-bearing rather than nice, and the reason the
///   policy in [`crate::domain::commitgraph`] exists.
///
/// 250 000 rows is a quarter of the largest repository DESIGN.md §3 scopes a
/// guarantee for (the `Log 滚动` row: 100 万 commit), so the refusal domain is
/// narrow: a selection is only refused when its two extremes are more than a
/// quarter of an in-scope repository apart in topological order. Reverting or
/// picking such a selection still works one commit at a time, because the
/// single-commit lane walks nothing.
pub const ORDER_WALK_ROW_BUDGET: usize = 250_000;

/// What one ordering walk proved about the selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryWalk {
    /// The walk finished within the ceiling. `ranked` is every commit it emitted,
    /// descendant-first and topologically ordered; it is a superset of the
    /// selection (the walk passes through the ancestors in between), which is why
    /// [`dispatch`] narrows it back down.
    Complete { ranked: Vec<Oid> },
    /// The walk was cut at the caller's row ceiling: the engine asked git for one row
    /// beyond it and that extra row actually appeared, which can only mean
    /// `--max-count` truncated the walk. A repository whose history merely *ends* at
    /// the ceiling answers with exactly the ceiling's row count and is complete
    /// (measured, probe33: asking 250 001 rows of a 200 000-commit repository yields
    /// 200 000). The extra row is therefore a probe, and seeing it means the picture
    /// is incomplete.
    Truncated,
}

/// The ordering could not be established. The two cases stay separate because the
/// user's next step differs: one is "pick a narrower selection", the other is
/// "refresh, the list you acted on is stale".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unordered {
    /// The walk was cut before it proved the order. `budget` echoes
    /// [`ORDER_WALK_ROW_BUDGET`] so the message can quote the real limit instead of
    /// the UI layer keeping a second copy of it.
    Truncated { budget: usize },
    /// `count` selected commits never appeared in the walk — see the module doc's
    /// second refusal.
    Unreachable { count: usize },
}

/// Narrow the walk's proof to the selection and orient it for `order`.
///
/// Ranking is by first appearance in the descendant-first walk, which is already
/// the emission order in [`HistoryWalk::Complete::ranked`], so this only flips direction
/// for cherry-pick, drops the commits the user did not select, and refuses what the
/// walk could not prove. Keeping duplicates out is not cosmetic: applying the same
/// commit twice in one batch is never what a selection means, and dropping the
/// repeat is the only answer that does not invent a second change.
///
/// Two commits that are ancestors of neither other are incomparable; the walk's
/// order between them is preserved, because git's tie-break is deterministic and no
/// alternative is provably more correct.
pub fn dispatch(walk: HistoryWalk, selection: &[Oid], order: Order) -> Result<Vec<Oid>, Unordered> {
    let ranked = match walk {
        HistoryWalk::Truncated => {
            return Err(Unordered::Truncated {
                budget: ORDER_WALK_ROW_BUDGET,
            })
        }
        HistoryWalk::Complete { ranked } => ranked,
    };

    // De-duplicate while keeping first-selection order, so the membership check
    // below counts commits rather than user clicks.
    let mut seen: HashSet<Oid> = HashSet::with_capacity(selection.len());
    let distinct: Vec<Oid> = selection
        .iter()
        .copied()
        .filter(|oid| seen.insert(*oid))
        .collect();

    // Membership against the whole walk, so a hash set rather than a scan: the walk
    // may hold [`ORDER_WALK_ROW_BUDGET`] rows and a large selection is linear in
    // itself, which multiplies out to seconds for an operation that must stay inside
    // the budget the ceiling above is priced against.
    let reached: HashSet<Oid> = HashSet::from_iter(ranked.iter().copied());

    // A selected commit the walk never reached cannot be placed, and inventing a
    // position for it is precisely the failure this module exists to prevent.
    let unreachable = distinct.iter().filter(|oid| !reached.contains(oid)).count();
    if unreachable > 0 {
        return Err(Unordered::Unreachable { count: unreachable });
    }

    // Keep the walk's order; drop the commits that were only walked through.
    let mut ranked: Vec<Oid> = ranked
        .into_iter()
        .filter(|oid| seen.contains(oid))
        .collect();
    if matches!(order, Order::AncestorsFirst) {
        ranked.reverse();
    }
    Ok(ranked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(byte: u8) -> Oid {
        Oid::from_bytes([byte; crate::domain::ids::OID_LEN])
    }

    // probe31's fixture: linear chain base → c1 → c2 → c3 (base oldest), so a walk
    // rooted at {base, c3} emits [c3, c2, c1, base].
    const C3: u8 = 0x33;
    const C2: u8 = 0x22;
    const C1: u8 = 0x11;
    const BASE: u8 = 0x00;

    fn walk(bytes: &[u8]) -> HistoryWalk {
        HistoryWalk::Complete {
            ranked: bytes.iter().map(|b| oid(*b)).collect(),
        }
    }

    #[test]
    fn revert_dispatches_newest_first_even_when_selected_oldest_first() {
        // The log pane dispatches the visible oldest-first order; an unordered lane
        // would revert c1 then c3 and mis-apply their shared-path patches (D54②).
        let got = dispatch(
            walk(&[C3, C2, C1, BASE]),
            &[oid(BASE), oid(C3)],
            Order::DescendantsFirst,
        )
        .unwrap();
        assert_eq!(got, vec![oid(C3), oid(BASE)]);
    }

    #[test]
    fn cherry_pick_is_the_exact_reverse_of_revert() {
        // probe31 measured the asymmetry directly: oldest-first picks cleanly,
        // newest-first conflicts on the second commit.
        let selection = [oid(C1), oid(C3), oid(C2)];
        let revert = dispatch(walk(&[C3, C2, C1]), &selection, Order::DescendantsFirst).unwrap();
        let pick = dispatch(walk(&[C3, C2, C1]), &selection, Order::AncestorsFirst).unwrap();
        assert_eq!(revert, vec![oid(C3), oid(C2), oid(C1)]);
        let mut flipped = revert;
        flipped.reverse();
        assert_eq!(pick, flipped);
    }

    #[test]
    fn walk_order_beats_selection_order() {
        let w = walk(&[C3, C2, C1]);
        let a = dispatch(w.clone(), &[oid(C1), oid(C3)], Order::DescendantsFirst).unwrap();
        let b = dispatch(w, &[oid(C3), oid(C1)], Order::DescendantsFirst).unwrap();
        assert_eq!(a, b);
        assert_eq!(a, vec![oid(C3), oid(C1)]);
    }

    #[test]
    fn incomparable_tips_keep_the_walks_deterministic_order() {
        // Neither tip reaches the other; the walk still emits one first, and that
        // order survives rather than following the (arbitrary) selection order.
        let got = dispatch(
            walk(&[0xA1, 0xB1]),
            &[oid(0xB1), oid(0xA1)],
            Order::DescendantsFirst,
        )
        .unwrap();
        assert_eq!(got, vec![oid(0xA1), oid(0xB1)]);
    }

    #[test]
    fn duplicate_selection_collapses_to_one_application() {
        let got = dispatch(
            walk(&[C2, C1]),
            &[oid(C2), oid(C2), oid(C1)],
            Order::DescendantsFirst,
        )
        .unwrap();
        assert_eq!(got, vec![oid(C2), oid(C1)]);
    }

    #[test]
    fn commits_only_walked_through_are_not_applied() {
        // A walk of {c3, base} passes through c2 and c1; reverting those too would
        // undo far more than the user selected.
        let got = dispatch(
            walk(&[C3, C2, C1, BASE]),
            &[oid(BASE), oid(C3)],
            Order::DescendantsFirst,
        )
        .unwrap();
        assert_eq!(got, vec![oid(C3), oid(BASE)]);
    }

    #[test]
    fn truncation_is_refused_and_names_the_budget() {
        let err = dispatch(
            HistoryWalk::Truncated,
            &[oid(C3), oid(C1)],
            Order::DescendantsFirst,
        )
        .unwrap_err();
        assert_eq!(
            err,
            Unordered::Truncated {
                budget: ORDER_WALK_ROW_BUDGET
            }
        );
    }

    #[test]
    fn unreachable_commit_is_refused_before_any_application() {
        // Partial application is the damage to avoid: refusing the whole batch beats
        // applying the reachable half in an order that ignores the other half.
        let err = dispatch(walk(&[C3]), &[oid(C3), oid(C1)], Order::AncestorsFirst).unwrap_err();
        assert_eq!(err, Unordered::Unreachable { count: 1 });
    }

    #[test]
    fn empty_selection_dispatches_nothing() {
        assert!(dispatch(walk(&[]), &[], Order::DescendantsFirst)
            .unwrap()
            .is_empty());
    }

    // Moved out of the test body as a compile-time pin. 41 is probe33's measured
    // bytes per row; the arithmetic is the budget cross-check, kept verbatim.
    const ROW_BYTES: usize = 41;
    const _: () = assert!(
        ORDER_WALK_ROW_BUDGET * ROW_BYTES < 12 * 1024 * 1024,
        "walk payload must stay a rounding error against the idle RSS budget"
    );

    #[test]
    fn budget_is_priced_from_measured_bytes_not_rounded_for_convenience() {
        // 250 000 rows is 10.25 MB of walk payload at probe33's measured 41 bytes per
        // row. Pinned so a "tidier" 1<<18 or 1_000_000 cannot silently move the
        // memory profile this ceiling exists to protect (DESIGN.md §3 idle RSS).
        assert_eq!(ORDER_WALK_ROW_BUDGET, 250_000);
    }
}
