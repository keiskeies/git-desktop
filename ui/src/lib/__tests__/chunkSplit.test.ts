/**
 * Unit tests for the Split Chunks pure functions (DESIGN.md 2.11.2 「Split chunks」,
 * menu row DESIGN.md 2.12.4 2.12.5).
 *
 * What each assertion falsifies:
 * - "whole chunk selected" fails if the split staging stops being the exact line set
 *   a full-hunk stage would cover (the equivalence the design row promises, kept on
 *   stageLines semantics);
 * - the one-line-chunk test fails if a run of a single line ever needs a partner row
 *   to be recognised as a unit;
 * - first/last-line tests fail if boundary selections leak to neighbours or get
 *   dropped at the chunk edges;
 * - the empty-selection test fails if an unselected chunk silently stages anything
 *   (the menu disables the item from this same empty result — no silent no-op);
 * - the context-seam test fails if context rows stop splitting runs, which would
 *   merge two independent change blocks into one staged unit;
 * - the padding test fails if alignment gaps (line = null) ever produce selectable
 *   refs the engine would reject.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { linesToStage, splitChunkRuns, type StageLineRef } from '../chunkSplit';
import type { DiffRow, DiffSideLine } from '../diffLayout';

const side = (line: number | null, text: string, status: DiffSideLine['status']): DiffSideLine => ({
  line,
  text,
  status,
});

/** Minimal aligned row; changeIndex mirrors alignDiff's rule (null on pure context rows). */
const row = (left: DiffSideLine | null, right: DiffSideLine | null, changeIndex: number | null): DiffRow => ({
  key: `r${left?.line ?? 'x'}-${right?.line ?? 'x'}-${changeIndex}`,
  left,
  right,
  changeIndex,
  hunkIndex: 0,
  firstOfHunk: false,
});

const ctx = (leftLine: number | null, rightLine: number | null): DiffRow =>
  row(side(leftLine, 'ctx', 'context'), side(rightLine, 'ctx', 'context'), null);

const add = (line: number, text = 'new'): DiffRow => row(null, side(line, text, 'added'), 0);

/** alignDiff pairs removals and additions row-wise inside one change block. */
const changeRow = (leftLine: number | null, rightLine: number | null): DiffRow =>
  row(
    leftLine === null ? null : side(leftLine, `l${leftLine}`, 'removed'),
    rightLine === null ? null : side(rightLine, `r${rightLine}`, 'added'),
    0,
  );

const sel = (refs: readonly StageLineRef[]): Set<string> =>
  new Set(refs.map((ref) => `${ref.side}:${ref.line}`));

const asText = (refs: readonly StageLineRef[]): string[] => refs.map((ref) => `${ref.side}:${ref.line}`);

test('whole chunk selected: split staging equals the chunk’s full changed-line set', () => {
  const chunk: DiffRow[] = [
    ctx(1, 1),
    changeRow(2, 2),
    changeRow(3, 3),
    changeRow(null, 4),
    ctx(5, 5),
  ];
  const all: StageLineRef[] = [
    { side: 'left', line: 2 },
    { side: 'right', line: 2 },
    { side: 'left', line: 3 },
    { side: 'right', line: 3 },
    { side: 'right', line: 4 },
  ];
  const runs = splitChunkRuns(chunk, sel(all));
  assert.equal(runs.length, 1, 'one contiguous change block is one run');
  assert.equal(runs[0].selected, true, 'fully chosen run is a whole sub-chunk');
  assert.equal(runs[0].partial, false);
  assert.deepEqual(asText(linesToStage(runs)), asText(all), 'full selection stages exactly the hunk lines');
});

test('one-line chunk: a single added line is its own selectable run', () => {
  const chunk: DiffRow[] = [ctx(9, 9), add(10, 'only'), ctx(11, 10)];
  const runs = splitChunkRuns(chunk, sel([{ side: 'right', line: 10 }]));
  assert.equal(runs.length, 1);
  assert.equal(runs[0].lines.length, 1);
  assert.equal(runs[0].selected, true);
  assert.deepEqual(linesToStage(runs), [{ side: 'right', line: 10 }]);
});

test('first line of a chunk selected: only that line stages, run is partial', () => {
  const chunk: DiffRow[] = [changeRow(2, null), changeRow(3, null), changeRow(4, null)];
  const runs = splitChunkRuns(chunk, sel([{ side: 'left', line: 2 }]));
  assert.equal(runs.length, 1);
  assert.equal(runs[0].partial, true, 'head-only selection is half-chosen, not a whole sub-chunk');
  assert.equal(runs[0].selected, false);
  assert.deepEqual(linesToStage(runs), [{ side: 'left', line: 2 }]);
});

test('last line of a chunk selected: tail edge flushes the run correctly', () => {
  const chunk: DiffRow[] = [changeRow(2, null), changeRow(3, null), changeRow(4, null)];
  const runs = splitChunkRuns(chunk, sel([{ side: 'left', line: 4 }]));
  assert.equal(runs.length, 1);
  assert.equal(runs[0].partial, true);
  assert.deepEqual(linesToStage(runs), [{ side: 'left', line: 4 }]);
});

test('empty selection: no run is selected and nothing is staged', () => {
  const chunk: DiffRow[] = [ctx(1, 1), changeRow(2, 2), changeRow(3, null), add(3, 'x'), ctx(4, 4)];
  const runs = splitChunkRuns(chunk, new Set<string>());
  assert.equal(runs.length, 1);
  assert.equal(runs[0].selected, false);
  assert.equal(runs[0].partial, false, 'an all-off run is not “partially selected”');
  assert.deepEqual(linesToStage(runs), [], 'empty selection yields the empty line set the menu disables on');
});

test('context rows are seams: one hunk with an inner gap splits into two runs', () => {
  const chunk: DiffRow[] = [
    changeRow(2, 2),
    ctx(3, 3),
    ctx(4, 4),
    changeRow(5, 5),
  ];
  // An aligned row makes one run entry per side (removal + addition), so a run
  // is only fully selected when BOTH halves carry a selection key; selecting a
  // single side would make it partial, which this seam test must not confuse.
  const runs = splitChunkRuns(chunk, sel([{ side: 'left', line: 5 }, { side: 'right', line: 5 }]));
  assert.equal(runs.length, 2, 'context lines cut independent change blocks apart');
  assert.equal(runs[0].selected, false);
  assert.equal(runs[0].partial, false);
  assert.equal(runs[1].selected, true);
  assert.deepEqual(linesToStage(runs), [
    { side: 'left', line: 5 },
    { side: 'right', line: 5 },
  ]);
});

test('alignment padding (line = null) carries no selectable refs', () => {
  // Side-by-side gap: removals without an added partner render with a null right side,
  // and an added-only row has a null left side; a padding row has a side whose line is null.
  const padding = row(side(null, '', 'removed'), side(null, '', 'added'), 0);
  const chunk: DiffRow[] = [padding, add(7, 'real')];
  const runs = splitChunkRuns(chunk, sel([{ side: 'left', line: 7 }, { side: 'right', line: 7 }]));
  assert.equal(runs.length, 1);
  assert.deepEqual(
    runs[0].lines,
    [{ side: 'right', line: 7, selected: true }],
    'null-line halves contribute no ChunkLine at all — only the real add is selectable',
  );
  assert.deepEqual(linesToStage(runs), [{ side: 'right', line: 7 }]);
});

test('run order and dedupe: selection keys outside the chunk are ignored, inside order kept', () => {
  const chunk: DiffRow[] = [changeRow(2, 2), add(3, 'tail')];
  const runs = splitChunkRuns(
    chunk,
    sel([
      { side: 'right', line: 3 },
      { side: 'left', line: 2 },
      { side: 'right', line: 99 }, // outside this chunk — must not leak in
      { side: 'left', line: 2 }, // duplicate key — staged once
    ]),
  );
  assert.deepEqual(
    asText(linesToStage(runs)),
    ['left:2', 'right:3'],
    'stage refs follow diff order within the chunk, selection-set order aside',
  );
});
