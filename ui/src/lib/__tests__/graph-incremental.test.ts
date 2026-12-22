import test from 'node:test';
import assert from 'node:assert/strict';

import {
  advanceGraphLayout,
  EMPTY_GRAPH_LAYOUT,
  gutterWidth,
  LANE_GUTTER_W,
  laneCount,
  layoutCommits,
  LANE_COLORS,
  laneX,
  DOT_RADIUS,
  maxLaneCount,
  MAX_LANES,
  type GraphCommit,
  type GraphLayout,
  type RowLayout,
} from '../graph';

/**
 * Contract tests for the incremental fold — [`advanceGraphLayout`] is how the pane
 * realises DESIGN.md 4.5 「泳道计算增量追加，不重算全图」, and the one claim worth
 * testing is that it is *behaviour-preserving*: for any commit list and any way the
 * store delivers it, the fold's rows, gutter aggregate and honesty flag must equal
 * what [`layoutCommits`] and the whole-list scans answer, row for row and field for
 * field. Anything less is an optimisation that changes the picture.
 *
 * The identity assertions (`===` on row objects) carry the performance half: row
 * objects are what [`layoutRow`] builds, so "the cached rows came back as the same
 * objects" is a direct count of the work an append did *not* do, without a timer.
 */

/** Every field of a row, at every index — the equality the spec's ban on 「重算全图」 must not break. */
function assertRowsIdentical(actual: readonly RowLayout[], expected: readonly RowLayout[], where: string): void {
  assert.equal(actual.length, expected.length, `${where}: row count diverged`);
  for (let i = 0; i < expected.length; i += 1) {
    assert.deepEqual(actual[i], expected[i], `${where}: row ${i} diverged`);
  }
}

/** The fold's aggregates must be exactly what the whole-list scans answer. */
function assertAggregatesExact(graph: GraphLayout, where: string): void {
  assert.equal(graph.maxLaneCount, maxLaneCount(graph.layouts), `${where}: gutter aggregate drifted from the rows`);
  assert.equal(graph.saturated, graph.layouts.some((row) => row.saturated), `${where}: honesty flag drifted from the rows`);
}

/** mulberry32, same generator the corpus in `graph.test.ts` uses: same sequence on every platform. */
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
 * Same seeded log shapes as `graph.test.ts` — trunk continuation, branch forks, and the
 * rare octopus past [`MAX_LANES`] that reaches the saturation path — so the fold is
 * exercised on the DAGs the lane tests already treat as the hard cases.
 */
function randomLog(seed: number, rows: number): GraphCommit[] {
  const rand = rng(seed);
  const log: GraphCommit[] = [];
  for (let i = 0; i < rows; i += 1) {
    const below = i;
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

/** One row per fold step, so a failure names the page that broke the invariant. */
function foldInPages(log: GraphCommit[], pageCount: number): GraphLayout {
  let graph = EMPTY_GRAPH_LAYOUT;
  for (let page = 1; page <= pageCount; page += 1) {
    graph = advanceGraphLayout(graph, log.slice(0, Math.round((log.length * page) / pageCount)));
  }
  return graph;
}

test('advancing an empty fold to an empty list keeps the empty-pane answers', () => {
  const graph = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, []);
  assert.deepEqual(graph.layouts, []);
  assert.equal(graph.maxLaneCount, maxLaneCount([]), 'the fold and the scan must agree that no rows still reserves one lane');
  assert.equal(graph.saturated, false);
  assert.equal(gutterWidth(graph.maxLaneCount), 14, 'an empty pane hugs its one reserved lane (D232), not the 90px fallback');
});

test('a fold advanced page by page equals one whole layoutCommits pass', () => {
  // The page-boundary case the spec names: scroll continuation must reproduce the
  // single-pass rows exactly, whatever page width the store happens to deliver.
  for (let seed = 1; seed <= 32; seed += 1) {
    const log = randomLog(seed, 200);
    for (const pageCount of [1, 2, 3, 7]) {
      const graph = foldInPages(log, pageCount);
      assertRowsIdentical(graph.layouts, layoutCommits(log), `seed ${seed}, ${pageCount} pages`);
      assertAggregatesExact(graph, `seed ${seed}, ${pageCount} pages`);
    }
  }
});

test('property: any split point replays to the same rows and reuses the verified prefix', () => {
  // Content-verified split + purity of [`layoutRow`] means the rows above the split
  // come back as the *same objects* (no rewrite), and the rows below it are indistinguishable
  // from a full pass. Deep equality covers every field of `RowLayout`, `saturated` included.
  for (let seed = 1; seed <= 256; seed += 1) {
    const log = randomLog(seed, 240);
    const expected = layoutCommits(log);
    for (const part of [1, 2, 3]) {
      const split = Math.floor((log.length * part) / 4);
      const cached = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, log.slice(0, split));
      const graph = advanceGraphLayout(cached, log);
      assertRowsIdentical(graph.layouts, expected, `seed ${seed}, split ${split}`);
      assertAggregatesExact(graph, `seed ${seed}, split ${split}`);
      // Cache-hit proof: the prefix arrives as the same row objects, so an append
      // built exactly the new rows and rewrote nothing.
      for (let i = 0; i < split; i += 1) {
        assert.equal(graph.layouts[i], cached.layouts[i], `seed ${seed}: cached row ${i} was rewritten at split ${split}`);
      }
      const before = new Set(cached.layouts);
      const fresh = graph.layouts.filter((row) => !before.has(row)).length;
      assert.equal(fresh, log.length - split, `seed ${seed}: an append of ${log.length - split} rows laid out ${fresh} rows`);
    }
  }
});

test('content-equal re-delivery with a fresh array keeps every row object', () => {
  // `store/logStore.ts` rebuilds and re-sorts the array on every fetch gesture and a
  // re-emitted page swaps in content-equal DTO objects; neither identity nor length may
  // trigger a recompute there.
  const log = randomLog(7, 150);
  const first = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, log);
  const reDelivered = log.map((commit) => ({ id: commit.id, parents: [...commit.parents] }));
  const second = advanceGraphLayout(first, reDelivered);
  assert.notEqual(second.commits, first.commits, 'the store delivered a new array');
  assert.equal(second.layouts, first.layouts, 'the layouts array itself carried over, keeping row-level memoization alive');
  for (let i = 0; i < first.layouts.length; i += 1) {
    assert.equal(second.layouts[i], first.layouts[i], `row ${i} was rewritten by a no-op delivery`);
  }
  assert.equal(second.maxLaneCount, first.maxLaneCount);
  assert.equal(second.saturated, first.saturated);
  // The fold pins the array the pane holds *now*, not the generation it first saw.
  assert.equal(second.commits, reDelivered);
  // The same array object cannot have grown, and checking so costs nothing.
  assert.equal(advanceGraphLayout(second, reDelivered), second);
});

test('the gutter aggregate follows a wide cached prefix an appended tail cannot see', () => {
  // The trap incremental layout falls into: `gutterWidth` is pane-level (DESIGN.md 5.2
  // 「每多一条活动泳道加宽」) and follows the busiest row of the whole list, so an
  // append that only looked at its own rows would shrink the column back and shift every
  // vertical. Fixture: an octopus wider than the palette at the head of the *cached*
  // prefix, drained immediately, then a purely linear tail — every tail row uses one lane.
  const octopusParents = Array.from({ length: MAX_LANES + 2 }, (_, i) => `p${i}`);
  const prefix: GraphCommit[] = [
    { id: 'wide', parents: octopusParents },
    ...octopusParents.slice(0, MAX_LANES).map((_, lane) => ({ id: `p${MAX_LANES - 1 - lane}`, parents: ['under'] })),
    // A root with no parents: the prefix drains to a completely empty lane state, so
    // every appended tail row provably rides lane 0 alone.
    { id: 'under', parents: [] },
  ];
  const tail: GraphCommit[] = Array.from({ length: 10 }, (_, i) => ({
    id: `t${i}`,
    parents: i + 1 < 10 ? [`t${i + 1}`] : [],
  }));
  const whole = [...prefix, ...tail];
  const expected = layoutCommits(whole);

  const cached = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, prefix);
  assert.ok(cached.maxLaneCount > LANE_COLORS, 'the fixture must put a past-the-palette row in the cached prefix');
  assert.ok(cached.saturated, 'the octopus beyond the tracked capacity must report itself in the cached prefix');

  const graph = advanceGraphLayout(cached, whole);
  assertRowsIdentical(graph.layouts, expected, 'wide-prefix fixture');
  assertAggregatesExact(graph, 'wide-prefix fixture');

  // The scenario the aggregates exist for: the widest and the saturating rows are both
  // in the prefix, so nothing the append could compute from its own rows reports them.
  const tailRows = expected.slice(prefix.length);
  assert.equal(maxLaneCount(tailRows), 1, 'every appended row is linear');
  assert.equal(tailRows.some((row) => row.saturated), false, 'no appended row saturates');
  assert.equal(graph.maxLaneCount, cached.maxLaneCount, 'the gutter kept the prefix-wide maximum across the append');
  assert.ok(gutterWidth(graph.maxLaneCount) > LANE_GUTTER_W, 'the grown gutter survived the append');
  assert.ok(
    laneX(MAX_LANES - 1) + DOT_RADIUS <= gutterWidth(graph.maxLaneCount),
    'and the column is still wide enough for the lanes the prefix drew',
  );
});

test('a head shift replays honestly instead of trusting the cache', () => {
  // A refresh landing commits on top changes the id at row 0, so the split walk must
  // diverge immediately and reproduce a full pass — never splice new rows onto a stale
  // lane state.
  const old = randomLog(11, 160);
  const cached = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, old);
  const shifted: GraphCommit[] = [
    { id: 'new-head', parents: [old[0].id] },
    { id: 'new-head-2', parents: ['new-head', old[Math.floor(old.length / 2)].id] },
    ...old,
  ];
  const graph = advanceGraphLayout(cached, shifted);
  assertRowsIdentical(graph.layouts, layoutCommits(shifted), 'head shift');
  assertAggregatesExact(graph, 'head shift');
});

test('divergence below the head reuses only the rows above it', () => {
  // The walk must stop at the first commit whose content differs — here a commit the
  // store re-emitted with an extra parent — replay everything from there, and rebuild
  // the pane aggregates from the surviving rows rather than the invalidated prefix state.
  const log = randomLog(23, 200);
  const split = 95;
  const cached = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, log.slice(0, 150));
  const extraParent = log[split + 10].id;
  const changed: GraphCommit[] = log.map((commit, i) =>
    i === split ? { id: commit.id, parents: [...commit.parents, extraParent] } : commit,
  );
  const graph = advanceGraphLayout(cached, changed);
  assertRowsIdentical(graph.layouts, layoutCommits(changed), 'mid divergence');
  assertAggregatesExact(graph, 'mid divergence');
  for (let i = 0; i < split; i += 1) {
    assert.equal(graph.layouts[i], cached.layouts[i], `row ${i} above the divergence must not be touched`);
  }
  // The divergence sits inside the cached block (150 cached, 95 reused), so the rows
  // between them were thrown away and the aggregates rebuilt from the survivors.
  assert.ok(split < cached.layouts.length);
});

test('a shorter or different list replaces the fold instead of merging into it', () => {
  // Repository switch: the new list may share no prefix with the old one at all, and
  // the fold must answer for exactly the list it was handed — rows and aggregates.
  const first = randomLog(31, 180);
  const cached = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, first);
  for (const replacement of [first.slice(2), randomLog(99, 60), []]) {
    const graph = advanceGraphLayout(cached, replacement);
    assertRowsIdentical(graph.layouts, layoutCommits(replacement), `replacement of ${replacement.length} rows`);
    assertAggregatesExact(graph, `replacement of ${replacement.length} rows`);
  }
});

test('a saturated row stays reported after quiet pages arrive', () => {
  // The honesty banner (DESIGN.md D139 ④) is computed pane-wide; if the fold only knew
  // its newest rows, a busy page would silently switch the banner off while its own
  // condensed fan is still on screen.
  const crowded: GraphCommit = {
    id: 'crowd',
    parents: Array.from({ length: MAX_LANES + 4 }, (_, i) => `q${i}`),
  };
  const drain: GraphCommit[] = [
    crowded,
    { id: 'q0', parents: [] },
    ...crowded.parents.slice(1).map((id, i) => ({ id, parents: [i % 2 === 0 ? 'q0' : `q${i + 2}`] })),
  ];
  const quiet: GraphCommit[] = [
    { id: 'x0', parents: [] },
    { id: 'x1', parents: ['x0'] },
    { id: 'x2', parents: ['x1'] },
  ];
  const whole = [...drain, ...quiet];
  const cached = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, drain);
  assert.ok(cached.saturated);
  const graph = advanceGraphLayout(cached, whole);
  assert.ok(graph.saturated, 'quiet rows may not retract a saturation the prefix already drew');
  assertRowsIdentical(graph.layouts, layoutCommits(whole), 'saturation persistence');
});

test('the fold retains one extra reference, over the array the pane already holds', () => {
  // Memory honesty: the fold's verification input is the store's own array by reference —
  // never a copy of it — and after the array is replaced the fold must release the old
  // generation rather than pin it.
  const log = randomLog(5, 80);
  const first = advanceGraphLayout(EMPTY_GRAPH_LAYOUT, log);
  assert.equal(first.commits, log, 'the fold pins the delivered array itself, not a copy');
  const rebuilt = [...log];
  const second = advanceGraphLayout(first, rebuilt);
  assert.equal(second.commits, rebuilt, 'a replaced array releases the previous generation');
  // The layouts are shared references, not a second copy of the rows.
  const whole = advanceGraphLayout(second, [...log, { id: 'extra', parents: [log[0].id] }]);
  for (let i = 0; i < second.layouts.length; i += 1) {
    assert.equal(whole.layouts[i], second.layouts[i]);
  }
  assert.notEqual(whole.layouts, second.layouts, 'the layouts array is a new spine over shared row objects');
});

test('the fold aggregate bounds every corpus row it ever laid out', () => {
  // Cheap cross-check that the fold never smuggles a row whose width disagrees with the
  // gutter the pane would reserve for it.
  for (let seed = 100; seed <= 132; seed += 1) {
    const log = randomLog(seed, 240);
    const graph = foldInPages(log, 4);
    assert.ok(graph.maxLaneCount <= MAX_LANES, `seed ${seed}: an aggregate past the tracked capacity`);
    for (const row of graph.layouts) {
      assert.ok(laneCount(row) >= 1 && laneCount(row) <= graph.maxLaneCount, `seed ${seed}: row wider than its pane gutter`);
    }
    assert.equal(gutterWidth(graph.maxLaneCount), gutterWidth(maxLaneCount(graph.layouts)));
  }
});
