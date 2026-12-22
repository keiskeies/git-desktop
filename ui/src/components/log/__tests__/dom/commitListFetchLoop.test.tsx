/**
 * DOM behaviour suite: CommitListPane's fetch effect must terminate (the blank-first-screen regression guard).
 *
 * The incident: the data-fetch effect (CommitListPane.tsx ~553) listed `branchLoading` in its
 * dependency array. `branchLoading` is the fetch cycle's OWN output — `runRefresh` calls
 * `loadBranches`, which flips it true→false on every settle — so each settle re-ran the effect,
 * which fetched again, which flipped it again. With liveUpdate on (the default) the
 * `answeredFor.current === questionKey` hold is deliberately skipped (`!liveUpdate &&` guards it),
 * so nothing broke the cycle: ~50 IPC round trips/s, a 2 GB renderer, and React's
 * "Maximum update depth exceeded" blanking #root. The fix replaced the transient in-flight flag
 * with the durable store fact `branchTreeKnown = branchTree !== null`, which flips false→true at
 * most ONCE per repo (later reads keep it non-null), so the effect has exactly one legitimate
 * re-run after mount and then rests.
 *
 * The claim pinned here: mounting the REAL CommitListPane for a live repo does not issue an
 * unbounded number of data reads. After mount + quiescence the fake IPC bridge must show a
 * closed, derived count — not merely "fewer than some big number", which a real loop
 * (~50/s) would satisfy for any fixed budget measured shortly after mount. The budget:
 *
 *   repo_log        ∈ [2, 3]    repo_branch_tree ∈ [2, 4]    repo_dispatch = 0
 *
 * Derivation (mounted in StrictMode, exactly what production main.tsx does — its dev-mode
 * double-invocation of mount effects is the build the incident reproduced in):
 * - repo-change effect (lastRepo.current === null) → resetForRepo + loadBranches: tree #1.
 *   Its StrictMode rerun SKIPS: the ref persists across the simulated remount.
 * - fetch effect, both StrictMode passes: selectedRefs is empty so the `branchTreeKnown` gate
 *   passes immediately, liveUpdate bypasses the answeredFor hold → runRefresh each pass:
 *   log #1 + tree #2, then log #2 + tree #3.
 * - The first tree reply lands → branchTree goes null→dto → `branchTreeKnown` flips → the ONE
 *   sanctioned rerun of the fetch effect → log #3 + tree #4. Every later tree reply writes a new
 *   dto but the boolean selector stays true, so the effect never reruns again: quiescence.
 * The lower bounds are the non-vacuity proof (a guard that asserts only ceilings passes on a pane
 * that fetches nothing): ≥1 log read must pair with ≥1 runRefresh, and the repo-change read
 * guarantees ≥1 tree read independently.
 *
 * `repo_dispatch = 0` scopes the task's "remotes" count honestly: the `remotes` read is
 * BranchPane.tsx's effect (dispatch type 'remotes'), and BranchPane is not part of this mount.
 * The pin says the pane under test itself dispatches nothing at mount; if a future commit moves a
 * remotes read into CommitListPane, that change must consciously move this assertion.
 *
 * Tripwire mechanics if the self-edge returns: each `loadBranches` settle would flip the
 * (re-added) `branchLoading` dependency and re-fire the effect. Two facts make the naive
 * tripwire useless here, and both were proven by running the regression rather than reasoning
 * about it. (1) A wall-clock deadline alone is not enough: the loop is macrotask-driven
 * (scheduler → promise settle → setState), so racing the body leaves it parked inside `act`,
 * its `finally` unreachable, its tree mounted, and a core burning after the test reported.
 * (2) Fusing by UNMOUNTING from inside a reply cannot work at all: the loop starts inside
 * `fx.mountUi`'s own `act` (mount effects fire there), so the reply that would pull the plug
 * arrives before any mount handle exists to unmount.
 *
 * So the fuse cuts the FUEL instead. A self-edge needs its own output to flip, and every flip
 * rides on a reply that SETTLES (`loadBranches` flips `branchLoading` false in the settle that
 * writes the tree). Once a command's read count crosses a bound no healthy mount can reach, the
 * override stops answering: that read stays pending forever, `branchLoading` never flips again,
 * the dependency value never changes, and React re-runs nothing — the loop starves within one
 * iteration while the mount stays legal and the test keeps its own lifetime. Nothing the
 * assertions read depends on a fused reply, because on a healthy mount the fuse never fires.
 * The result is a red run that both reports and EXITS; the 15 s deadline stays as the backstop
 * for the other failure mode — a loop that starves the flush so quiescence is never reached.
 * Either way the file fails LOUDLY and TERMINATES on the regression; that asymmetry is why a
 * ceiling this tight is affordable.
 *
 * Environmental gaps repaired here (in-test, not behaviour under test): jsdom ships no
 * Element.prototype.scrollTo (runRefresh calls it on the scroll host), and the fixture's router
 * answers unknown commands with null, which would make fetchPaging throw on `page.frontier` —
 * so `repo_log` gets a well-formed empty LogPageDto whose hasMore:false exits the paging loop
 * after one round (that is what a real empty-repo first page looks like).
 */
import * as fx from '../../../../__tests__/domFixture';
import test from 'node:test';
import assert from 'node:assert/strict';
import * as React from 'react';

type LogPageDto = import('../../../../api/types').LogPageDto;

// jsdom has no layout and no Element.prototype.scrollTo; runRefresh scrolls the list host to
// top before every fetch. Same category as the fixture's matchMedia/ResizeObserver stubs.
if (typeof fx.nativeWindow.Element.prototype.scrollTo !== 'function') {
  fx.nativeWindow.Element.prototype.scrollTo = (): void => { /* no layout in jsdom */ };
}

/** The exact empty first page the engine returns for a repo with no reachable commits. */
function emptyLogPage(): LogPageDto {
  return { commits: [], frontier: [], hasMore: false, pathFilter: 'off', scanTruncated: false };
}

/**
 * The branch tree the fake bridge answers by default (domFixture.tsx `repo_branch_tree`).
 * Re-declared here so installing a fuse override for this command cannot change what a
 * healthy mount sees — an override that returned a different shape would move the very
 * `branchTree !== null` flip this file reasons about.
 */
function emptyBranchTree(): unknown {
  return { head: null, local: [], remotes: [], tags: [] };
}

/** Derived per-mount ceilings from the header trace — the fuse is expressed in these. */
const REPO_LOG_CEILING = 3;
const REPO_BRANCH_TREE_CEILING = 4;

/**
 * Reads allowed before the fuse pulls the plug: two full mounts' worth.
 *
 * The multiplier is not slack for a flaky test. A legal future edit to this file could mount
 * the pane twice (a second repo opened and closed, or a StrictMode variant), and the fuse must
 * not fire on that; one mount's ceiling plus one more is therefore the smallest bound that is
 * still *impossible without a loop*. The loop itself is unbounded, so any factor ≥ 2 both
 * detects it and caps a red run at single-digit IPC calls instead of the tens of thousands the
 * incident produced (~50/s). Measured against the re-injected self-edge: the red run stopped at
 * 9 `repo_log` reads (ceiling 3 × 2, plus the reads already in flight when the fuse closed) and
 * exited with `repo_log must be 2..3, was 9` in ~2.3 s, RC=1 (`.tmp/r96-guard-red2.log`).
 */
const READ_FUSE_FACTOR = 2;

/**
 * Counts reads of `command` and stops answering once the bound is crossed.
 *
 * The never-settling promise is the whole kill: a self-edge needs its own output to flip, every
 * flip rides on a settle, and an unanswered read settles never — so the dep value freezes, the
 * effect stops re-firing, and the loop dies at the dependency rather than at the tree. The
 * count includes the invoke being answered (the fixture pushes the record before routing), hence
 * the strict `>` against the bound.
 */
function readFuse(command: string, ceiling: number, reply: () => unknown): () => unknown {
  const bound = ceiling * READ_FUSE_FACTOR;
  return () => {
    if (fx.invocationsFor(command).length > bound) {
      return new Promise<never>(() => { /* fused: this read is deliberately never answered */ });
    }
    return reply();
  };
}

/**
 * Runs `body` under a wall-clock deadline. The repo's node:test type shim declares only
 * the two-argument `test(name, fn)` form (no runner options), so the loop-starvation
 * backstop named in the header is enforced here instead: if a revived self-edge ever makes
 * `act`/flush never reach quiescence, this rejects with a named failure instead of hanging.
 */
async function withDeadline<T>(ms: number, body: () => Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const work = body();
  try {
    return await Promise.race([
      work,
      new Promise<never>((_resolve, reject) => {
        timer = setTimeout(() => reject(new Error(`fetch-loop tripwire: did not quiesce within ${ms} ms`)), ms);
      }),
    ]);
  } finally {
    clearTimeout(timer);
    // If the deadline already won, a late rejection from `work` must not surface as an
    // unhandled rejection on top of the deadline failure.
    work.catch(() => undefined);
  }
}

test('mounting CommitListPane settles into a closed read count instead of a fetch loop', async () => {
  // Declared outside `withDeadline` so the teardown below still runs when the DEADLINE wins —
  // precisely the case where the raced-away body cannot clean up after itself (see header).
  //
  // The teardown is a nested function rather than inline statements for a type reason that is
  // easy to trip over: control-flow analysis narrows this `let` to `null` in the test body
  // because its only assignment lives inside the `withDeadline` callback, while a captured `let`
  // keeps its DECLARED type inside a nested function. Typing the release against
  // `fx.Mounted | null` is what lets it act on a mount the deadline outlived.
  let mounted: fx.Mounted | null = null;
  const releaseMount = (): void => {
    const victim = mounted;
    mounted = null;
    try {
      victim?.unmount();
    } catch {
      /* a nested teardown while the raced-away act is still parked cannot improve the verdict */
    }
  };
  try {
    await withDeadline(15_000, async () => {
      await fx.seedState();
      // resetInvocations also clears reply overrides, so the override must come after it.
      fx.resetInvocations();

      // App code only through dynamic import (the fixture's hoisting hazard).
      await fx.app();
      const pane = await import('../../CommitListPane');

      // The overrides answer each command with the same payload the fixture's own switch
      // returns, so installing the fuse cannot change what a healthy mount observes.
      fx.setReplyOverride('repo_log', readFuse('repo_log', REPO_LOG_CEILING, emptyLogPage));
      fx.setReplyOverride(
        'repo_branch_tree',
        readFuse('repo_branch_tree', REPO_BRANCH_TREE_CEILING, emptyBranchTree),
      );

      // StrictMode because main.tsx ships it: the double-invoked mount effects are part of the
      // mount the incident reproduced under, and the expected counts above include them.
      mounted = await fx.mountUi(
        React.createElement(React.StrictMode, null, React.createElement(pane.CommitListPane)),
      );

      // Four flush generations: mount effects → tree replies settle → the sanctioned
      // branchTreeKnown rerun → its replies settle. After that the graph is quiescent.
      for (let i = 0; i < 4; i += 1) await fx.flush();

      // Non-vacuity: the assertions below would otherwise pass on a pane that never fetches.
      assert.ok(mounted.container.querySelector('.ag-commit-list-pane'), 'pane must render');
      // The role is asserted through the element rather than an attribute selector because
      // `check-styles` harvests `querySelector('.ag-x')` up to the next `.` or quote: a
      // compound `.ag-log-scroll[role="grid"]` registers the class as `ag-log-scroll[role=`,
      // which no stylesheet can define. The two-part form asks the same question — the grid
      // exists and is the log scroller — and stays legible to that scanner.
      const grid = mounted.container.querySelector('.ag-log-scroll');
      assert.ok(grid, 'the commit grid must be mounted, proving the pane ran past its early returns');
      assert.equal(
        grid?.getAttribute('role'),
        'grid',
        'the list host must expose the grid role, proving it is the real scroller and not a stub',
      );

      const logs = fx.invocationsFor('repo_log').length;
      const trees = fx.invocationsFor('repo_branch_tree').length;
      const dispatches = fx.invocationsFor('repo_dispatch').length;

      // Ceilings from the per-mount trace in the header; a live loop smashes through these
      // within one flush, which is the point.
      assert.ok(logs >= 2 && logs <= REPO_LOG_CEILING, `repo_log must be 2..${REPO_LOG_CEILING}, was ${logs}`);
      assert.ok(
        trees >= 2 && trees <= REPO_BRANCH_TREE_CEILING,
        `repo_branch_tree must be 2..${REPO_BRANCH_TREE_CEILING}, was ${trees}`,
      );
      assert.equal(dispatches, 0, 'CommitListPane itself must not dispatch anything at mount');
    });
  } finally {
    // Best-effort second layer under the fuel fuse. On a healthy run this is the ordinary
    // teardown; on a deadline timeout it is what stops the parked tree from keeping effects
    // alive after the test reported. It must never become the test's failure, hence the
    // swallow inside — a teardown error here would mask the ceiling failure above.
    releaseMount();
  }
});
