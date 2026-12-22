/**
 * Unit tests for the shared list-navigation core (DESIGN.md 2.9.3 「键盘流
 * | 树/列表方向键」). The tree's own tests (`changeTreeNav.test.ts`) cover the
 * per-row-kind *verbs*; these cover the stepping arithmetic every list inherits.
 *
 * The assertions are written against the mistakes that make a list keyboard-hostile
 * in practice, each one a behaviour a hand-rolled switch has actually shipped in
 * this app before (`ContextMenu.tsx` wraps; the repo chooser pre-highlights row 0
 * so an entry-key press jumps to the top):
 * - wrapping at either end instead of clamping, which loses the record being checked;
 * - a page key that degrades into a one-row step because a header or footnote row
 *   happened to sit next to the highlight;
 * - Home/End landing on the leading header row (the reflog table's first child is a
 *   column header — a real case in this app, not a hypothetical);
 * - returning `null` for "already at the end", which makes a caller un-prevent the
 *   event and leak the keystroke into background scrolling.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { edgeFor, edgeIndex, rowStepFor, stepList, viewportRows } from '../listNav';

/** All rows are destinations — the flat-list case. */
const anywhere = (): boolean => true;

/** Skips the first `head` rows: a table with a column header above the records. */
const belowHeader = (head: number) => (index: number): boolean => index >= head;

test('the page length is the scroll viewport divided by the row height', () => {
  assert.equal(viewportRows(440, 24), 18, 'the reflog dialog maxes at 440px of 24px rows (`--ag-change-row-h`, D240)');
  assert.equal(viewportRows(280, 28), 10);
  assert.equal(viewportRows(293, 28), 10, 'a partial row is not a page you can read');
  assert.equal(viewportRows(27, 28), 1, 'a pane shorter than one row still pages one row');
  assert.equal(viewportRows(0, 28), 1, 'an unmounted or collapsed pane is not "this key does nothing"');
  assert.equal(viewportRows(440, 0), 1, 'a zero row height must not divide');
  assert.equal(viewportRows(Number.NaN, 28), 1, 'an unmeasured element pages one row');
  assert.equal(viewportRows(440, -28), 1, 'a negative height is not a height');
});

test('only the six row keys belong to a list', () => {
  assert.equal(rowStepFor('ArrowDown', 10), 1);
  assert.equal(rowStepFor('ArrowUp', 10), -1);
  assert.equal(rowStepFor('PageDown', 10), 10, 'a page is the caller-measured viewport');
  assert.equal(rowStepFor('PageUp', 10), -10);
  assert.equal(rowStepFor('PageDown', 0), 1, 'an unmeasurable viewport still pages one row');
  // Escape / Enter / Tab / the horizontal arrows are the owner's business: a list
  // that claims them becomes a keyboard dead end.
  for (const key of ['Escape', 'Enter', ' ', 'Tab', 'ArrowLeft', 'ArrowRight', 'a', 'F5']) {
    assert.equal(rowStepFor(key, 10), null, `${key} must bubble`);
    assert.equal(edgeFor(key), null);
  }
  assert.equal(edgeFor('Home'), 'first');
  assert.equal(edgeFor('End'), 'last');
});

test('stepping clamps at both ends instead of wrapping', () => {
  const count = 20;
  assert.equal(stepList(count, anywhere, 0, -1), 0, 'Up at the top stays at the top');
  assert.equal(stepList(count, anywhere, count - 1, 1), count - 1, 'Down at the bottom stays at the bottom');
  assert.equal(stepList(count, anywhere, 0, -10), 0, 'a page past the top clamps');
  assert.equal(stepList(count, anywhere, count - 1, 10), count - 1, 'a page past the bottom clamps');
  assert.equal(stepList(count, anywhere, 3, 1), 4);
  assert.equal(stepList(count, anywhere, 3, -1), 2);
  assert.equal(stepList(count, anywhere, 3, 7), 10);
});

test('a page landing on a skipped row still moved a page', () => {
  // Rows 4 and 5 are footnotes; a page from row 2 targets row 7, so the answer
  // must be 7 — not 3, which is what scanning forward from the highlight yields.
  const skipped = new Set([4, 5]);
  const isDestination = (index: number): boolean => !skipped.has(index);
  assert.equal(stepList(20, isDestination, 2, 5), 7);
  assert.equal(stepList(20, isDestination, 3, 2), 6, 'the page skips the footnote run');
  // A single step into a footnote crosses it rather than staying put. Refusing to
  // cross would strand the highlight: the user presses Down forever and never
  // reaches the section below the footnote.
  assert.equal(stepList(20, isDestination, 3, 1), 6, 'one row ahead is a footnote, so keep going');
  // Backward mirror.
  assert.equal(stepList(20, isDestination, 7, -5), 2);
  assert.equal(stepList(20, isDestination, 6, -2), 3, 'a step back into the run crosses to row 3');
});

test('a leading header row is never a destination', () => {
  // The reflog table's first child is the column header, so the physical child
  // index and the record index differ by one — the reason `isDestination` is a
  // predicate over physical rows rather than a remapped index.
  const count = 6;
  assert.equal(edgeIndex(count, belowHeader(1), 'first'), 1);
  assert.equal(edgeIndex(count, belowHeader(1), 'last'), 5);
  assert.equal(stepList(count, belowHeader(1), 1, -1), 1, 'Up from the first record does not enter the header');
  assert.equal(stepList(count, belowHeader(1), 1, -3), 1, 'a page up does not enter the header either');
  assert.equal(stepList(count, belowHeader(1), -1, -1), 5, 'the first Up enters at the bottom record');
});

test('the first row key enters at the end the key travels toward', () => {
  // `-1` means "nothing highlighted yet" (a freshly opened list), not row zero.
  assert.equal(stepList(10, anywhere, -1, 1), 0);
  assert.equal(stepList(10, anywhere, -1, -1), 9, 'Up shows the bottom of the list, not an arbitrary top');
  assert.equal(stepList(10, anywhere, -1, 4), 0);
  assert.equal(stepList(10, anywhere, -1, -4), 9);
});

test('an index past the end resolves toward the list instead of reporting nothing', () => {
  // A refresh or a filter can shrink the listing under the highlight.
  const count = 5;
  assert.equal(stepList(count, anywhere, 40, 1), 4, 'Down clamps onto the new last row');
  assert.equal(stepList(count, anywhere, 40, -1), 3, 'and Up steps back off it');
  assert.equal(stepList(count, anywhere, 40, 0), null, 'a zero step is not a key');
});

test('a highlight left on a row that stopped being a destination finds the nearest one', () => {
  // Degenerate but reachable: the listing refreshed and the highlighted record is
  // gone, so its index now belongs to a header or footnote row.
  const count = 10;
  assert.equal(stepList(count, belowHeader(1), 0, 1), 1, 'forward first, in the direction pressed');
  assert.equal(stepList(count, belowHeader(1), 0, -1), 1, 'then backward, so the key still moves');
});

test('an empty list answers nothing for every entry point', () => {
  assert.equal(stepList(0, anywhere, 0, 1), null);
  assert.equal(stepList(0, anywhere, -1, -1), null);
  assert.equal(edgeIndex(0, anywhere, 'first'), null);
  assert.equal(edgeIndex(0, anywhere, 'last'), null);
  // A list of rows that are all skipped has no destination either — the caller
  // then leaves the key un-prevented rather than trapping it.
  assert.equal(edgeIndex(4, () => false, 'first'), null);
  assert.equal(stepList(4, () => false, 1, 1), null);
});
