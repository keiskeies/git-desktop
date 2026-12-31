/**
 * Line-number gutter sizing (lib/diffLayout.ts `gutterDigits`).
 *
 * The shipped defect: `.ag-diff-num-w` was a fixed 24px, so a four-digit line
 * number overflowed its 20px content box and `.ag-gutter { overflow: hidden }`
 * clipped the leading digits. The views now write the diff's widest line
 * number (in digits) onto the view root as `--ag-diff-num-digits`, and the
 * gutter widths derive from it. These tests pin the derivation: both rendered
 * sides count, the file totals count even when the visible range is collapsed,
 * the floor keeps a short file's gutter readable, and absurd totals cannot
 * ask for an unbounded column.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  alignDiff,
  gutterDigits,
  DIFF_GUTTER_MIN_DIGITS,
  DIFF_GUTTER_MAX_DIGITS,
  type DiffSideLine,
} from '../diffLayout';
import type { FileDiffDto, FileDiffHunkDto } from '../../api/types';

type Line = FileDiffHunkDto['lines'][number];

const ctx = (left: number, right: number): Line => ({ status: 'context', text: 'ctx', leftLine: left, rightLine: right });
const del = (left: number): Line => ({ status: 'removed', text: 'old', leftLine: left });
const add = (right: number): Line => ({ status: 'added', text: 'new', rightLine: right });

function diff(lines: Line[], totals?: { leftLines?: number; rightLines?: number }): FileDiffDto {
  return {
    status: 'text',
    changeCount: 1,
    leftLines: totals?.leftLines,
    rightLines: totals?.rightLines,
    hunks: [
      {
        leftStart: lines.find((line) => line.leftLine !== undefined)?.leftLine ?? 1,
        leftCount: lines.filter((line) => line.status !== 'added').length,
        rightStart: lines.find((line) => line.rightLine !== undefined)?.rightLine ?? 1,
        rightCount: lines.filter((line) => line.status !== 'removed').length,
        lines,
      },
    ],
  };
}

const digitsOf = (dto: FileDiffDto) => gutterDigits(alignDiff(dto), dto.leftLines, dto.rightLines);

test('four-digit line numbers widen the gutter to four digits', () => {
  // The user's own case: left numbers 1178/1179, right numbers 1266/1267.
  const dto = diff([del(1178), add(1266), ctx(1179, 1267)]);
  assert.equal(digitsOf(dto), 4);
});

test('a short file keeps the three-digit floor', () => {
  const dto = diff([ctx(1, 1), del(12), add(12), ctx(13, 13)]);
  assert.equal(digitsOf(dto), DIFF_GUTTER_MIN_DIGITS);
  assert.equal(DIFF_GUTTER_MIN_DIGITS, 3);
});

test('the wider side decides the shared width', () => {
  // Both sides share one token, so a 2-digit left column beside a 4-digit right
  // column still needs four digits of room.
  const dto = diff([ctx(98, 12498), ctx(99, 12499)]);
  assert.equal(digitsOf(dto), 5);
  const four = diff([ctx(98, 1000), ctx(99, 1001)]);
  assert.equal(digitsOf(four), 4);
});

test('the file totals count even when collapsed rows only show small numbers', () => {
  // Collapsed view: the first hunk sits at line 10, but the file runs to 12,480
  // lines; jumping/scrolling must not clip the last line's five digits.
  const dto = diff([ctx(9, 9), del(10), add(10), ctx(11, 11)], { leftLines: 12480, rightLines: 12500 });
  assert.equal(digitsOf(dto), 5);
});

test('a missing side adds no digits', () => {
  const dto = diff([del(2000), ctx(2001, 1001)]);
  assert.equal(digitsOf(dto), 4);
});

test('absurd totals are capped so the column stays bounded', () => {
  const dto = diff([ctx(1, 1)], { leftLines: Number.MAX_SAFE_INTEGER, rightLines: 1 });
  assert.equal(digitsOf(dto), DIFF_GUTTER_MAX_DIGITS);
  assert.ok(DIFF_GUTTER_MAX_DIGITS <= 9, 'a nine-digit cap still holds any real line count');
});

test('a row line number is counted, not its text width', () => {
  const side: DiffSideLine = { line: 10000, text: 'x', status: 'context' };
  assert.equal(String(side.line).length, 5);
  const dto = diff([ctx(9999, 10000)]);
  assert.equal(digitsOf(dto), 5);
});
