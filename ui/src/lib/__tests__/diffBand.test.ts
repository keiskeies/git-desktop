/**
 * The mid-band's block model (lib/diffBand.ts, DESIGN.md 2.3 / D183).
 *
 * `SideBySideView` renders three things from this map — the arrow's row, the
 * bracket's capped ends, and which sentence the arrow carries — so the model has
 * to be right about two facts per block: its ROW EXTENT and which SIDES hold
 * lines. The rows below are built by the same `alignDiff` the component calls,
 * so these are not assertions about a hand-written row shape; they are the
 * aligned output's own consequences.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import { alignDiff } from '../diffLayout';
import { bandBlocks, type BandKind } from '../diffBand';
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

function diff(hunks: Line[][]): FileDiffDto {
  return {
    status: 'text',
    changeCount: hunks.length,
    hunks: hunks.map((lines, index) => ({
      leftStart: 1 + index * 100,
      leftCount: lines.filter((line) => line.status !== 'added').length,
      rightStart: 1 + index * 100,
      rightCount: lines.filter((line) => line.status !== 'removed').length,
      lines,
    })),
  };
}

const kinds = (dto: FileDiffDto): { kind: BandKind; firstRow: number; lastRow: number }[] =>
  [...bandBlocks(alignDiff(dto)).values()]
    .sort((a, b) => a.firstRow - b.firstRow)
    .map(({ kind, firstRow, lastRow }) => ({ kind, firstRow, lastRow }));

test('a replacement block is `mod` and ends at its last changed row', () => {
  // context / removed / added / context — the paired row is the block.
  assert.deepEqual(kinds(diff([[ctx(1, 1), del(2), add(2), ctx(3, 3)]])), [{ kind: 'mod', firstRow: 1, lastRow: 1 }]);
});

test('a pure insertion is `add` and a pure deletion is `del`', () => {
  // The two shapes D164 ③ used to exclude from the arrow. `add` means the LEFT
  // side is empty (adopting it deletes these lines); `del` means the RIGHT side
  // is empty (adopting it puts the lines back) — the kind names the empty side,
  // which is exactly what the arrow's sentence has to say.
  assert.deepEqual(kinds(diff([[ctx(1, 1), add(2), add(3), ctx(4, 4)]])), [{ kind: 'add', firstRow: 1, lastRow: 2 }]);
  assert.deepEqual(kinds(diff([[ctx(1, 1), del(2), del(3), ctx(4, 4)]])), [{ kind: 'del', firstRow: 1, lastRow: 2 }]);
});

test('an uneven block stays `mod` and is not cut short by its short side', () => {
  // 3 removed against 1 added: alignDiff pads the short side with nulls, and the
  // block has to keep all three rows — a `lastRow` that stopped at the paired row
  // would cap the bracket one row above the block's own last line.
  const dto = diff([[ctx(1, 1), del(2), del(3), del(4), add(2), ctx(5, 3)]]);
  assert.deepEqual(kinds(dto), [{ kind: 'mod', firstRow: 1, lastRow: 3 }]);
  // Both sides really are present: the pairing only happens on row 1, the two
  // padding rows carry a left line and a null right.
  const rows = alignDiff(dto).rows;
  assert.ok(rows[1].left && rows[1].right, 'row 1 is the paired row');
  assert.ok(rows[3].left && rows[3].right === null, 'row 3 is a padded row: left only');
});

test('two blocks in one hunk are two entries with the same hunk index', () => {
  const blocks = bandBlocks(alignDiff(diff([[ctx(1, 1), add(2), ctx(3, 3), del(3), ctx(4, 3)]])));
  assert.equal(blocks.size, 2);
  const [first, second] = [...blocks.values()].sort((a, b) => a.firstRow - b.firstRow);
  assert.deepEqual([first.kind, second.kind], ['add', 'del']);
  assert.equal(first.hunkIndex, second.hunkIndex, 'one hunk, two blocks — the arrow writes the hunk either way');
  assert.ok(first.lastRow < second.firstRow, 'blocks never overlap: a context row separates them');
});

test('context rows never open or extend a block', () => {
  // A hunk whose only change is a single added line, surrounded by context: the
  // block is that line, and the trailing context does not become its end.
  const blocks = bandBlocks(alignDiff(diff([[ctx(1, 1), ctx(2, 2), add(3), ctx(4, 3), ctx(5, 4)]])));
  assert.deepEqual([...blocks.values()].map(({ firstRow, lastRow }) => [firstRow, lastRow]), [[2, 2]]);
});
