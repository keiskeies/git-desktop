/**
 * Unit tests for the Annotate row logic (lib/annotate.ts + the hidden-cell
 * application in lib/blame.ts, DESIGN.md 2.11.4 「Annotate | Blame 点击穿透、
 * Annotate Previous Revision、隐藏修订、复制修订号」).
 *
 * What each assertion falsifies:
 * - the trail tests fail if a new step could overwrite the starting point,
 *   forget to destroy the forward tail, or walk the cursor past the chain —
 *   the three ways 「返回起点」 becomes a lie;
 * - the hidden-set tests fail if hiding the same revision twice duplicates it,
 *   if a fold switches only the hash but not the click target, or if a cell
 *   without an engine-recorded predecessor gets a fake fold (D32);
 * - the count test fails if the disclosure number is derived from anything
 *   other than the rendered cells — a count that drifts from the screen is
 *   the dishonesty the design judgement forbids;
 * - the selection test fails if a collapsed (empty) selection re-blocks clicks
 *   or an open selection fails to; both break the click-vs-select contract;
 * - the catalog tests fail if a label key used by the new gutter/menu/toolbar
 *   copy exists in one locale only (same hole the stageScope catalog closes).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { BlameLineDto } from '../../api/types';
import { applyHiddenCells, buildBlameCells, type BlameCell } from '../blame';
import {
  annotateBack,
  annotateForward,
  blameCellTarget,
  hideRevision,
  hiddenLineCount,
  revealAllHidden,
  revealRevision,
  selectionBlocksActivate,
  stepIntoAnnotate,
  withAnnotateCursor,
  type AnnotateOrigin,
  type HiddenRevs,
} from '../annotate';
import { diff_en, diff_zh } from '../../i18n/locales/diff';

const ORIGIN: AnnotateOrigin = { kind: 'worktree', path: 'src/a.ts' };

function line(partial: Partial<BlameLineDto> & Pick<BlameLineDto, 'line' | 'id'>): BlameLineDto {
  return {
    authorName: 'a',
    authorEmail: 'a@example.com',
    time: 0,
    summary: 's',
    boundary: false,
    previous: null,
    parent: null,
    ...partial,
  };
}

const STOP_B = { id: 'bbbb', path: 'src/a.ts' };
const STOP_C = { id: 'cccc', path: 'old/a.ts' };

test('trail: first step captures the origin lazily and lands the cursor on itself', () => {
  let built = 0;
  const trail = stepIntoAnnotate(null, () => { built += 1; return ORIGIN; }, STOP_B);
  assert.equal(built, 1);
  assert.deepEqual(trail.origin, ORIGIN);
  assert.deepEqual(trail.steps, [STOP_B]);
  assert.equal(trail.cursor, 0);
});

test('trail: later steps keep the FIRST origin — 返回起点 never means second-oldest', () => {
  let built = 0;
  let trail = stepIntoAnnotate(null, () => { built += 1; return ORIGIN; }, STOP_B);
  trail = stepIntoAnnotate(trail, () => { built += 1; return { kind: 'commit', commitId: 'x', path: 'y' }; }, STOP_C);
  assert.equal(built, 1, 'origin builder runs only on the first step');
  assert.deepEqual(trail.origin, ORIGIN);
  assert.deepEqual(trail.steps, [STOP_B, STOP_C]);
  assert.equal(trail.cursor, 1);
});

test('trail: stepping into the same (id, path) twice is a no-op, not a duplicate stop', () => {
  const trail = stepIntoAnnotate(null, () => ORIGIN, STOP_B);
  const again = stepIntoAnnotate(trail, () => ORIGIN, { ...STOP_B });
  assert.equal(again, trail, 'identity: no re-render churn for a repeated step');
});

test('trail: a new step destroys the forward tail (browser model, like lib/diffNav)', () => {
  let trail = stepIntoAnnotate(null, () => ORIGIN, STOP_B);
  trail = stepIntoAnnotate(trail, () => ORIGIN, STOP_C);
  trail = withAnnotateCursor(trail, 0); // back to B
  trail = stepIntoAnnotate(trail, () => ORIGIN, { id: 'dddd', path: 'src/a.ts' });
  assert.deepEqual(trail.steps.map((s) => s.id), ['bbbb', 'dddd']);
  assert.equal(trail.cursor, 1);
});

test('trail: back walks toward the origin; cursor 0 → origin; origin → null', () => {
  let trail = stepIntoAnnotate(null, () => ORIGIN, STOP_B);
  trail = stepIntoAnnotate(trail, () => ORIGIN, STOP_C);
  assert.deepEqual(annotateBack(trail), { type: 'step', index: 0, stop: STOP_B });
  trail = withAnnotateCursor(trail, 0);
  assert.deepEqual(annotateBack(trail), { type: 'origin' });
  trail = withAnnotateCursor(trail, -1);
  assert.equal(annotateBack(trail), null);
});

test('trail: forward walks toward the frontier and stops there (deeper needs a fresh blame)', () => {
  let trail = stepIntoAnnotate(null, () => ORIGIN, STOP_B);
  trail = stepIntoAnnotate(trail, () => ORIGIN, STOP_C);
  trail = withAnnotateCursor(trail, -1);
  assert.deepEqual(annotateForward(trail), { type: 'step', index: 0, stop: STOP_B });
  trail = withAnnotateCursor(trail, 1);
  assert.equal(annotateForward(trail), null);
});

test('trail: cursor clamps, so a stale button can never index past the chain', () => {
  const trail = stepIntoAnnotate(null, () => ORIGIN, STOP_B);
  assert.equal(withAnnotateCursor(trail, 99).cursor, 0);
  assert.equal(withAnnotateCursor(trail, -99).cursor, -1);
});

test('hidden set: hide is idempotent, reveal is surgical, reveal-all empties', () => {
  let hidden: HiddenRevs = {};
  hidden = hideRevision(hidden, 'aaaa', 'aaaaaaa');
  hidden = hideRevision(hidden, 'bbbb', 'bbbbbbb');
  assert.deepEqual(hidden, { aaaa: 'aaaaaaa', bbbb: 'bbbbbbb' });
  const same = hideRevision(hidden, 'aaaa', 'other');
  assert.equal(same, hidden, 're-hiding keeps the ORIGINAL label');
  assert.deepEqual(revealRevision(hidden, 'aaaa'), { bbbb: 'bbbbbbb' });
  assert.deepEqual(revealAllHidden(), {});
});

test('hidden set: reveal of an unknown id returns the identical object (no churn)', () => {
  const hidden: HiddenRevs = { aaaa: 'aaaaaaa' };
  assert.equal(revealRevision(hidden, 'nope'), hidden);
});

test('applyHiddenCells: empty set is identity; a fold swaps hash AND target together', () => {
  const cells = buildBlameCells(
    [line({ line: 1, id: 'aaaa', previous: { id: 'bbbb', path: 'old/a.ts' } })],
    'en',
  );
  assert.equal(applyHiddenCells(cells, {}), cells, 'empty hidden set must not copy the map');
  const next = applyHiddenCells(cells, { aaaa: 'aaaaaaa' });
  assert.notEqual(next, cells, 'input map never mutated');
  const cell = next.get(1)!;
  assert.equal(cell.hash, 'bbbb', 'displayed hash is the FOLD TARGET, not the hidden id');
  assert.deepEqual(cell.hidden, { id: 'aaaa', hash: 'aaaaaaa', foldTo: { id: 'bbbb', hash: 'bbbb', path: 'old/a.ts' } });
  // C3: the fold target carries the OLD path, so a click after a rename opens
  // the file where the old commit actually holds it.
  assert.deepEqual(blameCellTarget(cell), { id: 'bbbb', hash: 'bbbb', path: 'old/a.ts' });
});

test('applyHiddenCells: no recorded predecessor → no fake fold; the cell keeps its own id', () => {
  const cells = buildBlameCells([line({ line: 2, id: 'aaaa', boundary: true })], 'en');
  const next = applyHiddenCells(cells, { aaaa: 'aaaaaaa' });
  const cell = next.get(2)!;
  assert.equal(cell.hidden?.foldTo, undefined);
  assert.equal(cell.hash, 'aaaa', 'what is shown is what a click acts on');
  assert.deepEqual(blameCellTarget(cell), { id: 'aaaa', hash: 'aaaa', path: null });
});

test('applyHiddenCells: cells of other revisions are carried over untouched', () => {
  const cells = buildBlameCells([line({ line: 1, id: 'aaaa' }), line({ line: 2, id: 'bbbb' })], 'en');
  const next = applyHiddenCells(cells, { aaaa: 'aaaaaaa' });
  assert.equal(next.get(2), cells.get(2), 'identity: untouched cells are not rebuilt');
});

test('hiddenLineCount counts RENDERED hidden cells only — the disclosure cannot drift', () => {
  const cells = buildBlameCells(
    [
      line({ line: 1, id: 'aaaa', previous: { id: 'bbbb', path: 'src/a.ts' } }),
      line({ line: 2, id: 'cccc' }),
    ],
    'en',
  );
  assert.equal(hiddenLineCount(cells.values()), 0);
  const next = applyHiddenCells(cells, { aaaa: 'aaaaaaa', cccc: 'ccccccc' });
  assert.equal(hiddenLineCount(next.values()), 2, 'both fold-less and folded cells count as hidden');
});

test('blameCellTarget: a plain cell targets its own revision at the current tab path', () => {
  const cell: Pick<BlameCell, 'line' | 'hash' | 'hidden'> = {
    line: line({ line: 1, id: 'aaaa' }),
    hash: 'aaaa',
  };
  assert.deepEqual(blameCellTarget(cell), { id: 'aaaa', hash: 'aaaa', path: null });
});

test('selection guard: only an OPEN selection blocks the click-through', () => {
  assert.equal(selectionBlocksActivate(null), false);
  assert.equal(selectionBlocksActivate(undefined), false);
  assert.equal(selectionBlocksActivate({ isCollapsed: true }), false);
  assert.equal(selectionBlocksActivate({ isCollapsed: false }), true);
});

// The two label catalogs are scanned as literals by check-i18n, but the
// gutter menu and the toolbar build some labels through expressions; these
// assertions keep both locales honest for keys the scan cannot see through.
test('locales: every annotate key exists in BOTH locales', () => {
  const keys = [
    'blameHiddenOf',
    'blameHide',
    'blameReveal',
    'blameCopyHash',
    'blameCopyHashDone',
    'annotateHiddenLines_one',
    'annotateHiddenLines_other',
    'annotateRevealAll',
    'annotateReturnOrigin',
    'annotateOriginWorktree',
    'annotateBackTo',
    'annotateBackDisabled',
    'annotateForwardTo',
    'annotateForwardDisabled',
  ] as const;
  for (const key of keys) {
    assert.ok(key in diff_en, `diff_en.${key} missing`);
    assert.ok(key in diff_zh, `diff_zh.${key} missing`);
    assert.notEqual(diff_en[key], key, `diff_en.${key} is a bare key`);
    assert.notEqual(diff_zh[key], key, `diff_zh.${key} is a bare key`);
  }
});

test('locales: interpolate slots stay in sync across locales', () => {
  for (const key of ['blameHiddenOf', 'blameHide', 'blameReveal', 'annotateBackTo', 'annotateForwardTo'] as const) {
    const en = (diff_en[key] as string).includes('{{hash}}');
    const zh = (diff_zh[key] as string).includes('{{hash}}');
    assert.equal(en, zh, `{{hash}} present in one locale only for ${key}`);
    assert.ok(en, `{{hash}} missing from diff_en.${key}`);
  }
  for (const key of ['annotateHiddenLines_one', 'annotateHiddenLines_other'] as const) {
    assert.ok((diff_en[key] as string).includes('{{count}}'), `{{count}} missing in diff_en.${key}`);
    assert.ok((diff_zh[key] as string).includes('{{count}}'), `{{count}} missing in diff_zh.${key}`);
  }
});
