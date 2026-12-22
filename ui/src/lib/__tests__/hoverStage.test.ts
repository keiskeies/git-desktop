/**
 * Unit tests for the hover-stage chip's pure gate and anchor (DESIGN.md 2.9.1
 * 悬停显示「暂存这些行」浮钮, brief DD-3 §2).
 *
 * What each assertion falsifies:
 * - the null-direction tests fail if the chip ever offers a line write where
 *   `stageLineRefs` would reject the tab (the toolbar labels the same button
 *   with the reason — two surfaces must not disagree), and the unstage test
 *   fails if a staged tab's chip were gated on the old worktree-only flag;
 * - the in-flight/empty-selection tests fail if the chip can be clicked while
 *   the write it would trigger is refused (in-flight-write guard) or has nothing to
 *   stage (DD-3 §2 chose "needs a selection" over a second line-set builder);
 * - the pointer test fails if the chip stays up after the pointer leaves the
 *   rows — a button pinned to a row the user is no longer reading;
 * - the anchor tests fail if the anchor lands on a cell the gutter would not
 *   let the user select (padding row, context row, removed-right/added-left),
 *   or stops being the LAST selected row, which is what DD-3 §2.3 pins;
 * - the out-of-view tests fail if a clipped anchor is clamped into view instead
 *   of hiding the chip (测不到就不显示).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { anchorTopInView, hoverStageVisible, lastSelectedRow } from '../hoverStage';
import { isSelectableLine, lineKey, selectableLineRefs } from '../lineSelect';
import type { DiffRow, DiffSideLine } from '../diffLayout';

const side = (line: number | null, status: DiffSideLine['status']): DiffSideLine => ({
  line,
  text: 'x',
  status,
});

const row = (left: DiffSideLine | null, right: DiffSideLine | null): DiffRow => ({
  key: `r${left?.line ?? 'n'}-${right?.line ?? 'n'}`,
  left,
  right,
  changeIndex: left || right ? 0 : null,
  hunkIndex: 0,
  firstOfHunk: false,
});

const openGate = {
  direction: 'stage' as const,
  writing: false,
  loading: false,
  selectedCount: 2,
  pointerInRows: true,
};

test('chip shows for an open worktree selection with the pointer inside the rows', () => {
  assert.equal(hoverStageVisible(openGate), true);
});

test('chip shows for an unstage direction too — a staged tab unstages lines from here', () => {
  assert.equal(hoverStageVisible({ ...openGate, direction: 'unstage' }), true);
});

test('chip never shows when the scope has no writable direction (commit/stash tabs)', () => {
  assert.equal(hoverStageVisible({ ...openGate, direction: null }), false);
});

test('chip hides while a stage write is in flight or the diff is refetching', () => {
  assert.equal(hoverStageVisible({ ...openGate, writing: true }), false);
  assert.equal(hoverStageVisible({ ...openGate, loading: true }), false);
});

test('chip hides without a selection: no hover-to-stage-one-line second semantics', () => {
  assert.equal(hoverStageVisible({ ...openGate, selectedCount: 0 }), false);
});

test('chip hides once the pointer leaves the rows', () => {
  assert.equal(hoverStageVisible({ ...openGate, pointerInRows: false }), false);
});

test('anchor is the last row carrying a selected added line', () => {
  const rows = [
    row(side(1, 'removed'), null),
    row(null, side(1, 'added')),
    row(side(2, 'context'), side(2, 'context')),
    row(null, side(3, 'added')),
    row(null, side(4, 'added')),
  ];
  assert.equal(lastSelectedRow(rows, new Set(['right:1', 'right:4'])), 4);
});

test('anchor accepts a selected removed line on the left side', () => {
  const rows = [row(side(7, 'removed'), null), row(null, side(7, 'added'))];
  assert.equal(lastSelectedRow(rows, new Set(['left:7'])), 0);
});

test('anchor is the later of two selections regardless of click order', () => {
  const rows = [row(side(3, 'removed'), null), row(null, side(3, 'added'))];
  assert.equal(lastSelectedRow(rows, new Set(['right:3', 'left:3'])), 1);
});

test('a selection key on a non-selectable cell cannot anchor the chip', () => {
  // A context row shows one line number for both panes; neither gutter is
  // clickable there, so a key pointing at it must not anchor anything.
  const context = [row(side(9, 'context'), side(9, 'context'))];
  assert.equal(lastSelectedRow(context, new Set(['left:9'])), null);
  assert.equal(lastSelectedRow(context, new Set(['right:9'])), null);

  // A modified pair shows `removed` left and `added` right, so each pane has its
  // own selectable cell (both views and this module ask the shared
  // `lineSelect.isSelectableLine` per side). Either key anchors that row; a
  // cross-pane key such as `left:4` on an added-only row would not (see the
  // context-row case above).
  const pair = [row(side(4, 'removed'), side(4, 'added'))];
  assert.equal(lastSelectedRow(pair, new Set(['right:4'])), 0);
  assert.equal(lastSelectedRow(pair, new Set(['left:4'])), 0);
  assert.equal(lastSelectedRow(pair, new Set(['left:4', 'right:4'])), 0);

  // Padding cells (line === null, the alignment gap of a short side) are inert.
  const padded = [row(side(1, 'removed'), side(null, 'context'))];
  assert.equal(lastSelectedRow(padded, new Set(['right:null'])), null);
});

test('anchor is null for an empty selection or empty diff', () => {
  assert.equal(lastSelectedRow([], new Set(['right:1'])), null);
  assert.equal(lastSelectedRow([row(null, side(1, 'added'))], new Set()), null);
});

test('a fully visible anchor row reports its own top', () => {
  assert.equal(anchorTopInView(120, 20, 400), 120);
  assert.equal(anchorTopInView(0, 20, 20), 0);
});

test('an anchor clipped by either edge hides the chip instead of clamping it', () => {
  // hangs off the top (scrolled above the wrapper)
  assert.equal(anchorTopInView(-4, 20, 400), null);
  // overhangs the bottom edge
  assert.equal(anchorTopInView(390, 20, 400), null);
  // zero-height wrapper (collapsed panel)
  assert.equal(anchorTopInView(0, 20, 0), null);
});

test('a detached or zero-box measurement is treated as not visible', () => {
  // getBoundingClientRect on a detached element reports all-zero; offsetHeight
  // on one reports 0/NaN depending on the path. None of these may produce a
  // coordinate.
  assert.equal(anchorTopInView(NaN, 20, 400), null);
  assert.equal(anchorTopInView(10, NaN, 400), null);
  assert.equal(anchorTopInView(10, 20, NaN), null);
});

// ---------------------------------------------------------------------------
// Delegation parity (hoverStage.lastSelectedRow vs lineSelect.isSelectableLine)
// — hover-stage acts on the line the user pointed at, so the anchor rule and
// the gutter rule may never disagree: a wider anchor rule would let the chip
// stage bytes the user never looked at. These tests derive the expectation
// from isSelectableLine itself, so the drift they catch is exactly "one copy
// moved and the other stayed".

const src = path.resolve(import.meta.dirname, '../..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

/** Every cell category isSelectableLine can be asked about, per side. */
const matrixCells = (line: number): Array<DiffSideLine | null> => [
  null,
  side(null, 'context'),
  side(null, 'added'),
  side(null, 'removed'),
  side(line, 'context'),
  side(line, 'added'),
  side(line, 'removed'),
];

/** All selection keys the row's visible cells could ever carry. */
const rowKeys = (row: DiffRow): Set<string> => {
  const keys = new Set<string>();
  if (row.left?.line !== null && row.left?.line !== undefined) keys.add(lineKey({ side: 'left', line: row.left.line }));
  if (row.right?.line !== null && row.right?.line !== undefined) keys.add(lineKey({ side: 'right', line: row.right.line }));
  return keys;
};

const cellAccepts = (sideOf: 'left' | 'right', cell: DiffSideLine | null): boolean =>
  cell !== null && isSelectableLine(sideOf, cell.status, cell.line);

test('lastSelectedRow matches isSelectableLine over the full side x status x line matrix', () => {
  const leftCells = matrixCells(11);
  const rightCells = matrixCells(22);
  for (const left of leftCells) {
    for (const right of rightCells) {
      const single = row(left, right);
      const expected = cellAccepts('left', left) || cellAccepts('right', right);
      const got = lastSelectedRow([single], rowKeys(single));
      // Falsified by: either copy widening or narrowing its status/line test —
      // the expectation is COMPUTED from isSelectableLine, so any divergence
      // between the anchor loop and the authoritative predicate fails here.
      assert.equal(got, expected ? 0 : null, `left=${left ? `${left.status}:${left.line}` : 'none'} right=${right ? `${right.status}:${right.line}` : 'none'}`);
    }
  }
});

// A mixed fixture covering the interesting shapes: single-side changes, a
// context seam, a modified pair, an alignment padding cell, and the inverted
// statuses (added-left / removed-right) the engine cannot address.
const parityRows: DiffRow[] = [
  row(side(1, 'removed'), null),
  row(side(2, 'context'), side(5, 'context')),
  row(null, side(6, 'added')),
  row(side(3, 'removed'), side(7, 'added')),
  row(side(null, 'context'), side(8, 'added')),
  row(side(4, 'added'), side(9, 'removed')),
];

test('every key selectableLineRefs mints anchors a row in the same fixture', () => {
  // Falsified by: the anchor rule rejecting a line the selection model minted
  // a key for — the chip would hide (or misanchor) over a line the gutters do
  // offer, disagreeing with what the user can select.
  const refs = selectableLineRefs(parityRows);
  assert.ok(refs.length > 0, 'fixture lost its selectable lines');
  for (const ref of refs) {
    assert.notEqual(lastSelectedRow(parityRows, new Set([lineKey(ref)])), null, `${lineKey(ref)} anchors nothing`);
  }
});

test('no other visible-cell key anchors a row', () => {
  // Falsified by: the anchor rule accepting a line isSelectableLine refuses —
  // context, padding, or the inverted added-left / removed-right combos. That
  // direction of drift is the content-corruption one: the chip would act on a
  // line the user could never have selected.
  const valid = new Set(selectableLineRefs(parityRows).map(lineKey));
  const candidates = new Set<string>();
  for (const one of parityRows) {
    for (const key of rowKeys(one)) candidates.add(key);
  }
  let checked = 0;
  for (const key of candidates) {
    if (valid.has(key)) continue;
    checked += 1;
    assert.equal(lastSelectedRow(parityRows, new Set([key])), null, `${key} anchored a row it must not`);
  }
  // The fixture must actually carry non-selectable visible cells (context pair,
  // added-left, removed-right) or this test proves nothing.
  assert.ok(checked >= 3, `only ${checked} rejected candidates — fixture too weak`);
});

test('with the full valid selection the anchor is the LAST row any side accepts', () => {
  const keys = new Set(selectableLineRefs(parityRows).map(lineKey));
  let expected: number | null = null;
  for (let index = 0; index < parityRows.length; index += 1) {
    if (cellAccepts('left', parityRows[index].left) || cellAccepts('right', parityRows[index].right)) expected = index;
  }
  assert.equal(lastSelectedRow(parityRows, keys), expected);
});

test('hoverStage asks lineSelect instead of restating the status test', () => {
  const source = read('lib', 'hoverStage.ts');
  assert.match(source, /from '\.\/lineSelect'/);
  assert.match(source, /isSelectableLine\(/);
  // Falsified by: restoring an inline `status === 'removed'` / `'added'` copy
  // (the pre-delegation duplication) — two owners of the rule is how the chip
  // and the gutters drift apart, and the parity tests above only stay honest
  // while ONE owner exists.
  assert.equal(/status === '(added|removed|context)'/.test(source), false, 'the duplicated criterion expression came back');
});
