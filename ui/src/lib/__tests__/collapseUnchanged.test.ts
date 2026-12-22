/**
 * The collapsed display model (lib/collapseUnchanged.ts, DESIGN.md 5.4,
 * D216/D225). The rows below are built by the SAME alignDiff the component
 * calls, so the gap arithmetic is checked against the aligned output's own
 * consequences: every placeholder count must equal the unchanged lines the
 * engine-stated hunk ranges actually leave between them.
 *
 * The two-state rule (D225) is what the expandable flag pins: COLLAPSED
 * placeholders are clickable — a click means "show every line of the file",
 * not "fetch this stretch" — and the EXPANDED state keeps only the placeholders
 * for stretches even EXPAND_CONTEXT could not reach, which state their count
 * and offer no click because no wider read exists to ask.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import { alignDiff } from '../diffLayout';
import { buildDisplay, EXPAND_CONTEXT, gapsFor } from '../collapseUnchanged';
import type { FileDiffDto, FileDiffHunkDto } from '../../api/types';

type Line = FileDiffHunkDto['lines'][number];

const ctx = (left: number, right: number, text = 'ctx'): Line => ({
  status: 'context',
  text,
  leftLine: left,
  rightLine: right,
});
const del = (left: number, text = 'old'): Line => ({ status: 'removed', text, leftLine: left });
const add = (right: number, text = 'new'): Line => ({ status: 'added', text, rightLine: right });

interface HunkSeed {
  leftStart: number;
  rightStart: number;
  lines: Line[];
}

function diff(hunks: HunkSeed[], leftLines?: number, rightLines?: number): FileDiffDto {
  const dto: FileDiffDto = {
    status: 'text',
    changeCount: hunks.length,
    hunks: hunks.map((hunk) => ({
      leftStart: hunk.leftStart,
      leftCount: hunk.lines.filter((line) => line.status !== 'added').length,
      rightStart: hunk.rightStart,
      rightCount: hunk.lines.filter((line) => line.status !== 'removed').length,
      lines: hunk.lines,
    })),
  };
  if (leftLines !== undefined) dto.leftLines = leftLines;
  if (rightLines !== undefined) dto.rightLines = rightLines;
  return dto;
}

/**
 * Two one-line change hunks covering left lines 1 and 41 of an otherwise
 * identical 100-line pair: no head gap, a 39-line middle (2..40), a 59-line
 * tail (42..100).
 */
const twoHunks = (total = 100): FileDiffDto =>
  diff(
    [
      { leftStart: 1, rightStart: 1, lines: [del(1, 'x'), add(1, 'y')] },
      { leftStart: 41, rightStart: 41, lines: [del(41, 'p'), add(41, 'q')] },
    ],
    total,
    total,
  );

const display = (dto: FileDiffDto, expandAll = false) => {
  const aligned = alignDiff(dto);
  return buildDisplay(aligned, dto.leftLines, dto.rightLines, expandAll);
};

test('no side totals means no collapse at all - every row displays plainly', () => {
  const dto = twoHunks();
  delete dto.leftLines;
  delete dto.rightLines;
  const items = display(dto);
  assert.ok(items.every((item) => item.kind === 'row'));
  assert.equal(items.length, alignDiff(dto).rows.length);
});

test('collapsed: middle and tail gaps become two CLICKABLE placeholders with the engine-stated sizes', () => {
  const gaps = display(twoHunks()).filter((item) => item.kind === 'gap');
  assert.deepEqual(
    gaps.map((gap) => gap.kind === 'gap' && [gap.gapIndex, gap.count, gap.expandable]),
    [
      [1, 39, true],
      [2, 59, true],
    ],
  );
});

test('expanded: the same stretches keep their count but lose the click', () => {
  // The expanded read still left these lines out (a middle past two
  // EXPAND_CONTEXT contexts); the placeholder states that truth and offers
  // nothing to click, because 255 is the widest read the protocol has.
  const gaps = display(twoHunks(), true).filter((item) => item.kind === 'gap');
  assert.deepEqual(
    gaps.map((gap) => gap.kind === 'gap' && [gap.gapIndex, gap.count, gap.expandable]),
    [
      [1, 39, false],
      [2, 59, false],
    ],
  );
});

test('both states show the same row items - collapsing hides lines, it never invents them', () => {
  const dto = twoHunks();
  const rowCount = alignDiff(dto).rows.length;
  for (const expandAll of [false, true]) {
    const items = display(dto, expandAll);
    assert.equal(items.filter((item) => item.kind === 'row').length, rowCount);
  }
});

test('a head gap that exists shows up before the first hunk', () => {
  const dto = diff([{ leftStart: 11, rightStart: 11, lines: [del(11), add(11)] }], 20, 20);
  const items = display(dto);
  assert.ok(items[0].kind === 'gap' && items[0].gapIndex === 0 && items[0].count === 10);
});

test('adjacent hunks leave no placeholder between them', () => {
  // The first hunk's own stated range ends exactly where the second begins.
  const dto = diff(
    [
      { leftStart: 1, rightStart: 1, lines: [ctx(1, 1), del(2), add(2), ctx(3, 3)] },
      { leftStart: 4, rightStart: 4, lines: [ctx(4, 4), del(5), add(5)] },
    ],
    6,
    6,
  );
  assert.deepEqual(gapsFor(alignDiff(dto), dto.leftLines, dto.rightLines).map((gap) => gap.index), [2]);
});

test('EXPAND_CONTEXT is the protocol ceiling the engine accepts', () => {
  assert.equal(EXPAND_CONTEXT, 255);
});
