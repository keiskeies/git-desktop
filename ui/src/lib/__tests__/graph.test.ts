import test from 'node:test';
import assert from 'node:assert/strict';

import {
  COMMIT_ROW_HEIGHT,
  DOT_RADIUS,
  DOT_RADIUS_BASE,
  EDGE_W_THROUGH,
  gutterWidth,
  laneColorVar,
  LANE_COLORS,
  laneCount,
  laneX,
  layoutCommits,
  LANE_GUTTER_W,
  layoutRow,
  LANE_SLOT_W,
  maxLaneCount,
  MAX_LANES,
  messageIndent,
  nodeY,
  rowEdges,
  type LaneState,
} from '../graph';

/**
 * Contract tests for the lane layout — `graph.ts` is the only implementation
 * (DESIGN.md 4.8 assigns 「泳道算法」 to the Canvas/SVG component).
 *
 * Two numbers are pinned here because they are the two the module must never
 * conflate again: [`LANE_COLORS`] is the palette (six, `--ag-graph-lane-0..5`,
 * rotated) and [`MAX_LANES`] is the tracking capacity (twelve, measured — see
 * the constant's doc). Conflating them is the P0 defect these tests exist to
 * keep out: with one constant, the 7th concurrent branch overwrote lane 5 and
 * that branch's verticals vanished from the graph.
 *
 * Fixtures stay hand-checkable from the layout rules: a row consumes every lane
 * awaiting its id, sits on the first consumed lane (else the first free one),
 * puts its first parent on its own lane and later parents on their existing lane
 * or the next free one (skipping the node lane).
 */

const EMPTY: LaneState = new Array<string | null>(MAX_LANES).fill(null);
const octopusLog = () => [
  { id: 'm', parents: ['t1', 's1', 's2', 's3', 's4', 's5', 's6'] },
  { id: 's1', parents: ['t1'] },
  { id: 't1', parents: [] },
];
const laneOf = (state: LaneState, oid: string): number => state.indexOf(oid);

/** A lane state written as the lanes it fills, padded to the capacity. */
function lanes(...entries: (string | null)[]): LaneState {
  const out: LaneState = new Array<string | null>(MAX_LANES).fill(null);
  entries.forEach((entry, lane) => {
    out[lane] = entry;
  });
  return out;
}

test('root row has no edges', () => {
  const row = layoutRow(EMPTY, 'c1', []);
  assert.equal(row.nodeLane, 0, 'an empty graph starts on lane 0');
  assert.deepEqual(row.consumed, []);
  assert.deepEqual(row.parentLanes, []);
  assert.deepEqual(row.after, EMPTY, 'a root with no parents leaves no open edges');
  assert.deepEqual(row.before, EMPTY);
  assert.equal(row.saturated, false, 'an ordinary row claims nothing');
});

test('linear history reuses lane zero', () => {
  const first = layoutRow(EMPTY, 'c3', ['c2']);
  assert.equal(first.nodeLane, 0);
  assert.deepEqual(first.parentLanes, [0], 'the first parent stays on the trunk lane');
  const second = layoutRow(first.after, 'c2', ['c1']);
  assert.deepEqual(second.consumed, [0]);
  assert.equal(second.nodeLane, 0);
  assert.deepEqual(second.parentLanes, [0]);
  assert.deepEqual(second.after, lanes('c1'));
});

test('merge opens a second lane then converges', () => {
  const tip = layoutRow(EMPTY, 'c5', ['c4', 'c3']);
  assert.equal(tip.nodeLane, 0);
  assert.deepEqual(tip.parentLanes, [0, 1], 'second parent opens lane 1 — siblings never share a lane');
  const firstParent = layoutRow(tip.after, 'c4', ['c3']);
  assert.deepEqual(firstParent.consumed, [0]);
  assert.deepEqual(firstParent.parentLanes, [0], 'c3 already waits in lane 1; the edge keeps waiting there, no new lane');
  const converge = layoutRow(firstParent.after, 'c3', ['c2']);
  assert.deepEqual(converge.consumed, [0, 1], 'both open edges for c3 terminate at this row');
  assert.equal(converge.nodeLane, 0, 'the node sits on the first consumed lane');
  assert.deepEqual(converge.parentLanes, [0]);
});

test('branch fork gets distinct lanes', () => {
  // Hand-check: c1 parks c2 in lane 0; c3 is not awaited anywhere, so it nodes on the
  // first free lane 1 and its first-parent edge re-parks c2 on that node lane (lane 0's
  // c2 edge keeps waiting); c4 repeats on lane 2; the c2 row then consumes all three
  // open c2 edges at once.
  const base = layoutRow(EMPTY, 'c1', ['c2']);
  const childA = layoutRow(base.after, 'c3', ['c2']);
  assert.equal(childA.nodeLane, 1, 'lane 0 still awaits c2, so c3 nodes beside it');
  assert.deepEqual(childA.consumed, [], 'nothing awaited c3 — it opens a lane, it converges none');
  assert.deepEqual(childA.parentLanes, [1], 'first parent rides the node lane (index-0 rule)');
  const childB = layoutRow(childA.after, 'c4', ['c2']);
  assert.deepEqual(childB.parentLanes, [2], 'the third open c2 edge takes the next free lane — siblings never share');
  const parent = layoutRow(childB.after, 'c2', ['c1']);
  assert.deepEqual(parent.consumed, [0, 1, 2], 'every lane awaiting c2 resolves at this row');
  assert.equal(parent.nodeLane, 0, 'the node sits on the first consumed lane');
  assert.ok(parent.consumed.every((lane) => lane < MAX_LANES));
  assert.ok(parent.parentLanes.every((lane) => lane < MAX_LANES));
});

test('stream carries state between rows', () => {
  const layouts = layoutCommits([
    { id: 'c9', parents: ['c8', 'c7'] },
    { id: 'c8', parents: ['c7'] },
    { id: 'c7', parents: [] },
  ]);
  assert.equal(layouts.length, 3);
  assert.equal(laneOf(layouts[1].before, 'c8'), 0, 'row 2 sees the first-parent edge row 1 opened');
  assert.equal(laneOf(layouts[2].before, 'c7'), 0);
  assert.ok(layouts[2].before.filter((slot) => slot === 'c7').length >= 1);
  assert.deepEqual(layouts[2].after, EMPTY, 'the root drains every open edge');
  // Stream invariant: each row's `before` is exactly the previous row's `after`.
  for (let i = 1; i < layouts.length; i += 1) {
    assert.deepEqual(layouts[i].before, layouts[i - 1].after);
  }
});

/**
 * The invariant that replaces the old bound test. The previous version of this
 * file asserted the *opposite* — `parentLanes.slice(6).every(lane === MAX_LANES - 1)`
 * plus 「the last parent wins the crowded lane」 — which is a lost edge written down
 * as a contract. A branch that was already drawn must never be replaced by a
 * newcomer, because the line that disappears is somebody else's history.
 */
test('no_open_branch_is_ever_evicted', () => {
  const cases: Array<{ before: LaneState; id: string; parents: string[] }> = [
    // More parents than the whole capacity can hold, on an empty pane.
    { before: EMPTY, id: 'c1', parents: Array.from({ length: MAX_LANES + 4 }, (_, i) => `p${i}`) },
    // A half-full pane: the tracked lanes are the ones that must survive.
    {
      before: lanes('a', 'b', 'c', 'd'),
      id: 'newcomer',
      parents: ['a', ...Array.from({ length: MAX_LANES }, (_, i) => `x${i}`)],
    },
    // Nothing awaited the node and every lane is busy: the borrowed lane stays owned by
    // the branch that was already drawn there.
    {
      before: lanes(...Array.from({ length: MAX_LANES }, (_, i) => `held${i}`)),
      id: 'unexpected',
      parents: ['held0', 'intruder'],
    },
  ];
  for (const testCase of cases) {
    const row = layoutRow(testCase.before, testCase.id, testCase.parents);
    for (let lane = 0; lane < MAX_LANES; lane += 1) {
      const was = testCase.before[lane];
      if (was === null || was === testCase.id) continue;
      const now = row.after[lane];
      assert.ok(
        now === was || now === null || testCase.parents.includes(now),
        `lane ${lane} went from ${was} to ${now}: a tracked branch was overwritten`,
      );
    }
    assert.ok(row.saturated, 'a row this crowded must say so');
  }
});

test('octopus merge beyond capacity folds and reports, without an off-capacity lane', () => {
  const parents = Array.from({ length: MAX_LANES + 4 }, (_, i) => `p${i}`);
  const row = layoutRow(EMPTY, 'c1', parents);
  assert.equal(row.after.length, MAX_LANES);
  assert.ok(row.parentLanes.every((lane) => lane >= 0 && lane < MAX_LANES), 'no lane index escapes the state');
  // Up to the capacity every parent gets its own lane; the excess shares the node lane.
  assert.deepEqual(
    row.parentLanes.slice(0, MAX_LANES),
    Array.from({ length: MAX_LANES }, (_, i) => i),
    'a parent that can have a lane always gets one',
  );
  assert.ok(
    row.parentLanes.slice(MAX_LANES).every((lane) => lane === row.nodeLane),
    'the excess folds into the node lane — a merged fan, not a dropped branch',
  );
  assert.equal(row.saturated, true, 'the renderer needs this to say the fan is condensed');
  // And an octopus that *does* fit never reports the flag: the notice must stay rare.
  const fitting = layoutRow(EMPTY, 'c1', parents.slice(0, MAX_LANES));
  assert.equal(fitting.saturated, false);
  assert.equal(new Set(fitting.parentLanes).size, MAX_LANES, 'each of the twelve branches is drawn on its own lane');
});

test('criss-cross merges stay bounded', () => {
  const before = lanes('c1', 'c2');
  const row = layoutRow(before, 'c1', ['c2', 'c3']);
  assert.equal(row.nodeLane, 0, 'the row consumes its own lane-0 edge');
  assert.deepEqual(row.consumed, [0]);
  assert.deepEqual(row.parentLanes, [0, 2], 'c2 keeps lane 1 and c3 opens lane 2 rather than overwriting an open edge');
  assert.equal(row.after[1], 'c2', 'the untouched second lane survives the row');
});

test('oversized state truncates and short state pads to the capacity', () => {
  // The state is always exactly MAX_LANES long, so a longer one is judged on its first
  // capacity lanes and a shorter one keeps its prefix. Truncation is lossless *in
  // practice* — the only writer of a state is this module — and this pins what happens
  // if a future caller hands in something else (see `saturated` for the honest path).
  const wide: LaneState = Array.from({ length: MAX_LANES + 2 }, (_, i) => `l${i}`);
  const beyond = wide[MAX_LANES] as string;
  const row = layoutRow(wide, beyond, []);
  assert.deepEqual(row.consumed, [], 'the id lives past the capacity — the row cannot see it');
  assert.equal(row.after.length, MAX_LANES);
  assert.equal(row.saturated, true, 'a row that cannot see its own edge must not pretend the graph is complete');

  const short: LaneState = ['x'];
  const padded = layoutRow(short, 'y', []);
  assert.equal(padded.nodeLane, 1, 'lane 0 is held by x, so y takes the next free lane');
  assert.equal(padded.after[0], 'x', 'the padded tail keeps the short prefix intact');
});

test('lane geometry and palette: constants match the tokens (DESIGN.md 5.2 / 5.9)', () => {
  // token evidence: tokens.css `--ag-lane-gutter-w` (90px since D228),
  // `--ag-commit-row-h`, and `--ag-graph-lane-0..5` (exactly LANE_COLORS palette entries).
  assert.equal(LANE_COLORS, 6);
  assert.equal(MAX_LANES, 12);
  assert.equal(MAX_LANES % LANE_COLORS, 0, 'the capacity must be a whole number of palette rotations');
  assert.equal(LANE_GUTTER_W, 90);
  assert.equal(COMMIT_ROW_HEIGHT, 26);
  assert.equal(laneX(0), 5, 'lane 0 sits at the 5px inset');
  assert.equal(laneX(1) - laneX(0), LANE_SLOT_W, 'fixed pitch — verticals never shift as lanes open/close (DESIGN.md 5.5)');
  assert.equal(nodeY(), COMMIT_ROW_HEIGHT / 2, 'the dot centers the row');
  // The reservation and the drawing must be the same number, or the fit bound below is a
  // claim about a size the renderer never drew. This is the assertion that keeps the
  // current-branch node from growing out of the column again.
  assert.ok(DOT_RADIUS_BASE < DOT_RADIUS, 'the two node sizes must be distinguishable');
  assert.equal(DOT_RADIUS - DOT_RADIUS_BASE, EDGE_W_THROUGH / 2, 'one hairline apart — see DOT_RADIUS_BASE');
  assert.ok(
    laneX(LANE_COLORS - 1) + DOT_RADIUS <= LANE_GUTTER_W,
    'even a palette-full pane fits the 90px fallback — the fallback must never clip a dot',
  );
  assert.ok(DOT_RADIUS * 2 < LANE_SLOT_W, 'dots on adjacent lanes never touch');
});

test('colour rotates on the palette, not on the capacity', () => {
  assert.equal(laneColorVar(0), 'var(--ag-graph-lane-0)');
  assert.equal(laneColorVar(LANE_COLORS - 1), 'var(--ag-graph-lane-5)');
  assert.equal(laneColorVar(LANE_COLORS), 'var(--ag-graph-lane-0)', 'the palette rotates (DESIGN.md 5.5 「轮换配色」)');
  // The regression this pins: with one constant, lane 9 asked for `--ag-graph-lane-9`,
  // a token that does not exist, and the lane rendered in the fallback colour.
  for (let lane = 0; lane < MAX_LANES; lane += 1) {
    const index = Number(/lane-(\d)\)$/.exec(laneColorVar(lane))![1]);
    assert.ok(index < LANE_COLORS, `lane ${lane} must not reference a token beyond the palette`);
  }
});

test('gutter hugs the lanes the history actually opens (DESIGN.md 5.2 「每多一条活动泳道加宽」, D232)', () => {
  // laneX(last lane) + DOT_RADIUS + a 5px right margin mirroring laneX's left inset:
  // the dots sit centred in the column they paid for, and lanes that are not open
  // cost nothing. Before D232 every pane at or below the palette paid a flat 90px
  // while its trunk dot sat at x=9 — ~81px of gutter between a row's line and its
  // message. That dead room is the regression this test now pins shut:
  assert.equal(gutterWidth(1), 14, 'a one-lane trunk gets a trunk strip, not a 90px column');
  assert.ok(gutterWidth(1) < LANE_GUTTER_W, 'the column may be narrower than the token — that is exactly the change');
  for (let n = 2; n <= MAX_LANES; n += 1) {
    assert.equal(gutterWidth(n), gutterWidth(n - 1) + LANE_SLOT_W, `lane ${n} costs one pitch, no more`);
  }
  assert.equal(gutterWidth(LANE_COLORS), 94, 'a palette-full pane pays 5 + 5×16 + 4 + 5');
  assert.ok(gutterWidth(MAX_LANES) > LANE_GUTTER_W, 'a history past the palette gets a wider column, not a denser one');
  // The fit bound: the widest dot of the widest pane still ends inside the gutter.
  assert.ok(
    laneX(MAX_LANES - 1) + DOT_RADIUS <= gutterWidth(MAX_LANES),
    'the last lane must not spill out of the width the pane reserved for it',
  );
  assert.equal(gutterWidth(MAX_LANES + 50), gutterWidth(MAX_LANES), 'the layout cannot track past the capacity, so the gutter stops there too');
  assert.equal(gutterWidth(0), gutterWidth(1), 'an empty pane still reserves one lane (maxLaneCount of no rows is 1), and hugs it');
});

test('lane capacity is a pane-level constant, not a per-row one', () => {
  const layouts = layoutCommits([
    { id: 'c1', parents: ['c2'] },
    { id: 'c2', parents: ['c3', 'c4'] },
    { id: 'c3', parents: ['c4'] },
    { id: 'c4', parents: [] },
  ]);
  const counts = layouts.map(laneCount);
  const pane = maxLaneCount(layouts);
  assert.equal(pane, Math.max(...counts), 'the gutter follows the busiest row');
  assert.ok(pane >= 2, 'the merge row needs two lanes');
  assert.equal(maxLaneCount([]), 1, 'an empty pane still reserves one lane');
  // Every row must draw at the pane width or the lanes misalign between rows: the check is
  // that no row's lane indices reach past what that width holds.
  for (const layout of layouts) {
    assert.ok(laneCount(layout) <= pane);
    for (const edge of rowEdges(layout)) {
      assert.ok(laneX(edge.lane) + DOT_RADIUS <= gutterWidth(pane), `edge on lane ${edge.lane} escapes the pane gutter`);
    }
  }
});

test('row edges: trunk/through/merge/fork cover exactly the open lanes (rendering contract)', () => {
  // Hand-checked merge row: c5 consumes nothing (fresh), parents c4 (lane 0, node lane)
  // and c3 (lane 1). Then the converging row consumes both.
  const forkRow = layoutRow(EMPTY, 'c5', ['c4', 'c3']);
  const forkEdges = rowEdges(forkRow);
  const kinds = forkEdges.map((edge) => `${edge.kind}@${edge.lane}`).sort();
  assert.deepEqual(kinds, ['fork@1', 'trunk@0'], 'below-node trunk to first parent + fork curve to the side lane');
  const fork = forkEdges.find((edge) => edge.kind === 'fork');
  assert.ok(fork!.path.startsWith(`M ${laneX(0)} ${COMMIT_ROW_HEIGHT / 2}`), 'the fork leaves the dot center');
  assert.ok(fork!.path.endsWith(`L ${laneX(1)} ${COMMIT_ROW_HEIGHT}`.replace('L ', '')) || fork!.path.endsWith(`${laneX(1)} ${COMMIT_ROW_HEIGHT}`), 'the fork lands at the lane bottom');

  const convergeBefore: LaneState = ['c3', 'c3', null, null, null, null];
  const convergeRow = layoutRow(convergeBefore, 'c3', []);
  const convergeEdges = rowEdges(convergeRow);
  const convergeKinds = convergeEdges.map((edge) => `${edge.kind}@${edge.lane}`).sort();
  assert.deepEqual(convergeKinds, ['merge@1', 'trunk@0'], 'the node lane gets a top trunk stub, the side lane an elbow into the dot');
  const merge = convergeEdges.find((edge) => edge.kind === 'merge');
  assert.ok(merge!.path.startsWith(`M ${laneX(1)} 0`), 'the merge elbow starts at the top of its own lane');
  assert.ok(merge!.path.endsWith(`${laneX(0)} ${COMMIT_ROW_HEIGHT / 2}`), 'and curves into the dot on the node lane');

  // Pass-through: a lane whose slot survives the row untouched runs straight through.
  const busy: LaneState = ['keep', 'meets', null, null, null, null];
  const row = layoutRow(busy, 'meets', []);
  const edges = rowEdges(row);
  assert.deepEqual(edges.map((edge) => `${edge.kind}@${edge.lane}`).sort(), ['through@0', 'trunk@1']);
  const through = edges.find((edge) => edge.kind === 'through');
  assert.ok(through!.path.startsWith(`M ${laneX(0)} 0`) && through!.path.endsWith(`L ${laneX(0)} ${COMMIT_ROW_HEIGHT}`));

  // Every edge path is a syntactically bounded SVG polyline/curve inside the
  // pane's gutter×row viewBox (never wider than the reserved gutter).
  for (const edge of [...forkEdges, ...convergeEdges, ...edges]) {
    const numbers = edge.path.match(/-?\d+(\.\d+)?/g)!.map(Number);
    const xs = numbers.filter((_, i) => i % 2 === 0);
    const ys = numbers.filter((_, i) => i % 2 === 1);
    assert.ok(Math.max(...xs) <= LANE_GUTTER_W && Math.min(...xs) >= 0, 'x stays in the gutter');
    assert.ok(Math.max(...ys) <= COMMIT_ROW_HEIGHT && Math.min(...ys) >= 0, 'y stays in the row');
  }
});

test('layoutCommits on empty input returns no rows', () => {
  assert.deepEqual(layoutCommits([]), []);
});

/**
 * Property corpus for the lane layout — the coverage DESIGN.md 4.12.8 states normatively as
 * 「测试：domain 纯函数 + proptest（**泳道布局**、pathspec 匹配）」. The 泳道布局 half of that
 * sentence belongs to this module (DESIGN.md 4.8), so the properties live here; the
 * Rust twin that `domain/graph.rs` used to carry was never wired to a consumer and is deleted
 * rather than left as a second truth whose parity nothing checked.
 *
 * Seeded pseudo-random instead of a shrinking fuzzer, deliberately. Property-test frameworks
 * buy minimisation; the corpus here buys *coverage* — the invariants below are all
 * history-wide (a branch vanishes somewhere in row 3,000), and a hand-written generator for a
 * topologically-ordered DAG is ~25 lines with no dependency. The failure messages carry the
 * seed and the row index, which is what makes a failure reproducible; minimisation would be
 * nice-to-have, not the point.
 *
 * Corpus size: 256 seeds × 240 rows. 256 is the `proptest` default case count, which is what
 * the Rust property tests in this workspace (`domain/argv.rs`, `domain/restore.rs`) run
 * without overriding `ProptestConfig` — the corpus matches the budget the project already
 * accepted rather than inventing a number. 240 rows is the smallest round count that keeps
 * every seed's walk long enough to reach the widths the measurement in [`MAX_LANES`] reports
 * (p99 = 9 concurrent lanes on next.js `main`), so saturation is actually reachable rather
 * than only theoretical.
 */
const CORPUS_SEEDS = 256;
const CORPUS_ROWS = 240;

/** mulberry32: 32-bit state, no dependency, same sequence on every platform and V8 version. */
function rng(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * A commit list in log order (newest first, therefore topological: every parent of row `i`
 * is a row below `i`). Shapes come from the log the graph actually renders:
 *
 * - the head row carries 1 parent, because a loaded page always continues below HEAD;
 * - most rows are a plain commit on the current branch (first parent = the row directly
 *   below, which is what keeps a trunk on one lane);
 * - a fraction forks a second parent onto an older commit, opening a branch lane;
 * - a small fraction is an octopus with more parents than [`MAX_LANES`], which is how the
 *   saturation path gets exercised at all — real octopus merges top out far below that, and
 *   the extra parents are what the fold path exists to absorb honestly.
 */
function randomLog(seed: number, rows: number): { id: string; parents: string[] }[] {
  const rand = rng(seed);
  const log: { id: string; parents: string[] }[] = [];
  for (let i = 0; i < rows; i += 1) {
    const below = i; // candidates are ids 0…i-1, i.e. the commits already emitted
    if (below === 0) {
      log.push({ id: `c${i}`, parents: [] });
      continue;
    }
    const pick = (exclude: Set<number>): number | null => {
      const pool: number[] = [];
      for (let j = 0; j < below; j += 1) if (!exclude.has(j)) pool.push(j);
      if (pool.length === 0) return null;
      return pool[Math.floor(rand() * pool.length)];
    };
    const used = new Set<number>();
    const parents: string[] = [];
    // First parent: the trunk continues on the row below 7 times in 10; the other 3 the
    // walk jumps, which is what a checked-out feature branch looks like in a log.
    const trunk = rand() < 0.7 ? below - 1 : pick(used);
    if (trunk === null) {
      log.push({ id: `c${i}`, parents: [] });
      continue;
    }
    used.add(trunk);
    parents.push(`c${trunk}`);
    const roll = rand();
    let extra = 0;
    if (roll < 0.03) extra = 2 + Math.floor(rand() * (MAX_LANES + 2));
    else if (roll < 0.28) extra = 1;
    for (let e = 0; e < extra; e += 1) {
      const other = pick(used);
      if (other === null) break;
      used.add(other);
      parents.push(`c${other}`);
    }
    log.push({ id: `c${i}`, parents });
  }
  return log;
}

function describeFailure(seed: number, row: number): string {
  return `(seed ${seed}, row ${row}) — re-run with that seed to reproduce`;
}

test('property: a branch that is open keeps its lane unless this commit lands on it', () => {
  // The lane-level half of the P0 defect: writing over an occupied lane does not merely look
  // wrong, it *moves* a branch that other rows already drew, so its verticals jump or vanish.
  for (let seed = 1; seed <= CORPUS_SEEDS; seed += 1) {
    const log = randomLog(seed, CORPUS_ROWS);
    const layouts = layoutCommits(log);
    for (let i = 0; i < layouts.length; i += 1) {
      const row = layouts[i];
      row.before.forEach((slot, lane) => {
        if (slot === null) return;
        const touched = slot === log[i].id || log[i].parents.includes(slot);
        if (touched) return;
        assert.equal(
          row.after[lane],
          slot,
          `lane ${lane} held ${slot}, which ${log[i].id} neither is nor parents, so the lane must be untouched ${describeFailure(seed, i)}`,
        );
      });
    }
  }
});

test('property: no branch disappears from the graph except at its own commit', () => {
  // The set-level statement of the same rule, which is the one the user can see: a line that
  // was drawn above stops existing. Everything still tracked after the row, plus this commit
  // and its parents, must account for everything tracked before it.
  for (let seed = 1; seed <= CORPUS_SEEDS; seed += 1) {
    const log = randomLog(seed, CORPUS_ROWS);
    for (const [i, row] of layoutCommits(log).entries()) {
      for (const branch of new Set(row.before.filter((slot): slot is string => slot !== null))) {
        const accounted =
          row.after.includes(branch) || branch === log[i].id || row.parents.includes(branch);
        assert.ok(
          accounted,
          `${branch} was open above ${log[i].id} and is tracked nowhere below it ${describeFailure(seed, i)}`,
        );
      }
    }
  }
});

test('property: every lane that stays open is painted as a pass-through', () => {
  // The lane-level rule above is about the state; this one is about the pixels, which is what
  // the user actually reads as "my branch is still there". A branch tracked continuously but
  // not drawn is the same defect wearing different clothes, and only this test catches it.
  for (let seed = 1; seed <= CORPUS_SEEDS; seed += 1) {
    const log = randomLog(seed, CORPUS_ROWS);
    for (const [i, row] of layoutCommits(log).entries()) {
      const edges = rowEdges(row);
      row.before.forEach((slot, lane) => {
        if (slot === null || row.after[lane] !== slot || row.consumed.includes(lane)) return;
        const through = edges.find((edge) => edge.kind === 'through' && edge.lane === lane);
        assert.ok(
          through,
          `lane ${lane} carries ${slot} across ${log[i].id} in the state but draws nothing ${describeFailure(seed, i)}`,
        );
        const x = laneX(lane);
        assert.equal(
          through!.path,
          `M ${x} 0 L ${x} ${COMMIT_ROW_HEIGHT}`,
          `a pass-through must span the whole row or the line reads as two dead ends ${describeFailure(seed, i)}`,
        );
      });
    }
  }
});

test('property: an unsaturated row tracks every parent it was given', () => {
  // The fold path is allowed to lose a *placement*; it is never allowed to lose one silently.
  // `saturated` is the only channel the honesty affordance has, so the implication
  // "!saturated ⟹ every parent has a lane" is what makes the flag mean what it says.
  let saturatedRows = 0;
  for (let seed = 1; seed <= CORPUS_SEEDS; seed += 1) {
    const log = randomLog(seed, CORPUS_ROWS);
    for (const [i, row] of layoutCommits(log).entries()) {
      if (row.saturated) {
        saturatedRows += 1;
        continue;
      }
      for (const parent of row.parents) {
        assert.ok(
          row.after.includes(parent),
          `${log[i].id} is a child of ${parent}, which therefore has to hold a lane ${describeFailure(seed, i)}`,
        );
      }
    }
  }
  assert.ok(saturatedRows > 0, 'the corpus must actually reach saturation, or this test proves nothing');
});

test('property: lanes stay inside the capacity and the palette, and the gutter holds them', () => {
  for (let seed = 1; seed <= CORPUS_SEEDS; seed += 1) {
    const log = randomLog(seed, CORPUS_ROWS);
    const layouts = layoutCommits(log);
    const pane = maxLaneCount(layouts);
    const gutter = gutterWidth(pane);
    for (let i = 0; i < layouts.length; i += 1) {
      const row = layouts[i];
      const lanes = [row.nodeLane, ...row.parentLanes, ...row.consumed];
      for (const lane of lanes) {
        assert.ok(
          Number.isInteger(lane) && lane >= 0 && lane < MAX_LANES,
          `lane ${lane} is outside the tracked capacity ${describeFailure(seed, i)}`,
        );
        assert.ok(
          laneX(lane) + DOT_RADIUS <= gutter,
          `lane ${lane} paints outside the pane gutter ${describeFailure(seed, i)}`,
        );
        const color = laneColorVar(lane);
        assert.match(color, /^var\(--ag-graph-lane-[0-5]\)$/, `lane ${lane} leaves the palette ${describeFailure(seed, i)}`);
        assert.equal(color, laneColorVar(lane + LANE_COLORS), 'the palette rotates, the capacity does not');
      }
      assert.ok(laneCount(row) >= 1 && laneCount(row) <= pane);
      for (const edge of rowEdges(row)) {
        assert.ok(
          laneX(edge.lane) + DOT_RADIUS <= gutter,
          `edge on lane ${edge.lane} escapes the pane gutter ${describeFailure(seed, i)}`,
        );
      }
    }
  }
});

test('property: rows chain, so appending a page never needs a recompute', () => {
  // This is the contract behind DESIGN.md 4.5 「泳道计算增量追加，不重算全图」. Today
  // `layoutCommits` recomputes the pane, which satisfies it by construction; pinning it here
  // is what turns an incremental append from a rewrite into a behaviour-preserving
  // optimisation, because the incremental version must reproduce exactly these rows.
  for (let seed = 1; seed <= CORPUS_SEEDS; seed += 1) {
    const log = randomLog(seed, CORPUS_ROWS);
    const layouts = layoutCommits(log);
    for (let i = 1; i < layouts.length; i += 1) {
      assert.deepEqual(
        layouts[i].before,
        layouts[i - 1].after,
        `row ${i} did not continue the state row ${i - 1} left ${describeFailure(seed, i)}`,
      );
    }
    // Replay from the middle reproduces the tail row for row — the property an incremental
    // implementation has to keep.
    const middle = Math.floor(log.length / 2);
    if (middle === 0) continue;
    let state = layouts[middle - 1].after;
    // The open merge spans chain beside the lanes (D226): an incremental replay
    // resumes both, or the fold past the split would not be the same fold.
    let mergeArcs = layouts[middle - 1].mergeArcs;
    for (let i = middle; i < log.length; i += 1) {
      const row = layoutRow(state, log[i].id, log[i].parents, mergeArcs);
      assert.deepEqual(row, layouts[i], `replay from row ${middle} diverged ${describeFailure(seed, i)}`);
      state = row.after;
      mergeArcs = row.mergeArcs;
    }
  }
});

test('message indent hugs the row\'s own graph edge (D235)', () => {
  // D226 drew a staircase of text (one step per open merge span); D235 measures the
  // reference again — each row's message starts at that row's own ink, not at a
  // fixed column and not at a nesting depth — and pins the arithmetic that replaced it.
  const wide = gutterWidth(MAX_LANES);

  assert.equal(messageIndent(undefined, wide), 0, 'a row with no layout hugs nothing');

  // One pitch per unused lane, measured on a row that really draws seven lanes in a
  // twelve-lane pane (an octopus fan): the shift is the gutter the row did not pay.
  const seven = layoutCommits(octopusLog());
  assert.equal(laneCount(seven[0]), 7, 'the fixture is a seven-lane row');
  assert.equal(
    messageIndent(seven[0], wide),
    -(MAX_LANES - 7) * LANE_SLOT_W,
    'every lane the row does not draw comes back to the text, exactly one pitch each',
  );
  // Identity: size the gutter to this row and the row needs no shift at all — the
  // message starts at its own edge plus the mirrored inset, by construction.
  for (const row of seven) {
    assert.equal(
      messageIndent(row, gutterWidth(laneCount(row))),
      0,
      'the widest row in a pane never shifts — indent tracks the ink, not the pane',
    );
  }

  // A plain history in a one-lane pane shifts nothing at all: the gutter is already
  // exactly its ink, so the trunk message sits where D232 put it.
  const plain = layoutCommits([
    { id: 'a', parents: ['b'] },
    { id: 'b', parents: ['c'] },
    { id: 'c', parents: [] },
  ]);
  for (const row of plain) {
    assert.equal(messageIndent(row, gutterWidth(1)), 0, 'a trunk row in a trunk pane pays nothing');
    assert.equal(row.mergeArcs, 0);
  }

  // The train that made D226 a staircase: under D235 the text does not step by the
  // nesting — it steps by the ink. The four merge rows all draw the same seven
  // lanes... except that the train opens its lanes one at a time, so the rows step
  // in as the lanes open, and out as they close: position is the row's own fact.
  const train = layoutCommits([
    { id: 'm4', parents: ['m3', 'f4'] },
    { id: 'm3', parents: ['m2', 'f3'] },
    { id: 'm2', parents: ['m1', 'f2'] },
    { id: 'm1', parents: ['t3', 'f1'] },
    { id: 'f1', parents: ['f1b'] },
    { id: 'f1b', parents: ['t3'] },
    { id: 't3', parents: ['t2'] },
    { id: 't2', parents: [] },
  ]);
  const trainPane = gutterWidth(laneCount(train[3])); // the deepest row sizes the pane
  assert.deepEqual(
    train.map((row) => messageIndent(row, trainPane)),
    //  m4   m3   m2   m1   f1   f1b  t3   t2
    [-48, -32, -16, 0, 0, 0, 0, -16],
    'the message steps in as the train opens lanes and back out as they empty; the row that sizes the pane sits at the column start',
  );
  assert.ok(
    train.every((row) => messageIndent(row, trainPane) <= 0),
    'the message only ever steps toward the graph, never away from it',
  );
  assert.ok(
    train.every((row) => messageIndent(row, trainPane) >= -(MAX_LANES - 1) * LANE_SLOT_W),
    'the deepest possible shift is one pitch short of a full gutter — the message cannot cross the trunk',
  );
});
