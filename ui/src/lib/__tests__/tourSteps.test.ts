import assert from 'node:assert/strict';
import test from 'node:test';
import { CARD_GAP, CARD_MARGIN, TOUR_STEPS, placeCard, visibleSteps } from '../tourSteps';

/**
 * The tour's step table and card geometry (DESIGN.md 2.13.5 「界面导览」).
 *
 * These are the two things about a spotlight tour that fail silently: a step whose
 * anchor name is wrong points at nothing on one machine and works on another, and
 * a card that lands off-screen is unreadable rather than merely ugly. Both are
 * decidable as arithmetic, so they are tested as arithmetic — no DOM, no browser.
 */

test('tour step table: has no duplicate ids, because progress is persisted as a position', () => {
  const ids = TOUR_STEPS.map((step) => step.id);
  assert.equal(new Set(ids).size, ids.length, 'step ids must be unique');
});

test('tour step table: names an anchor for every step, so no step can point at nothing', () => {
  for (const step of TOUR_STEPS) {
    assert.ok(step.anchor.length > 0, `${step.id} needs an anchor`);
  }
});

test('tour step table: cites distinct copy keys per step, including its points', () => {
  for (const step of TOUR_STEPS) {
    assert.match(step.titleKey, /^tour\.[a-z][A-Za-z]*$/);
    assert.match(step.bodyKey, /^tour\.[a-z][A-Za-z]*$/);
    assert.notEqual(step.titleKey, step.bodyKey);
    assert.ok(step.pointKeys.length >= 2 && step.pointKeys.length <= 3, `${step.id} needs two or three points`);
    for (const key of step.pointKeys) assert.match(key, /^tour\.[a-z][A-Za-z]*$/);
  }
  const keys = TOUR_STEPS.flatMap((s) => [s.titleKey, s.bodyKey, ...s.pointKeys]);
  assert.equal(new Set(keys).size, keys.length);
});

test('tour step table: keeps the original six positions, because progress is a list index', () => {
  assert.deepEqual(
    TOUR_STEPS.slice(0, 6).map((s) => s.id),
    ['welcome', 'branch', 'commit', 'diff', 'graph', 'status'],
  );
  assert.deepEqual(
    TOUR_STEPS.slice(6).map((s) => s.id),
    ['logFilter', 'history', 'sync'],
  );
  assert.equal(TOUR_STEPS.length, 9);
});

test('visibleSteps: keeps declared order when every anchor is live', () => {
  assert.deepEqual(visibleSteps(() => true).map((s) => s.id), TOUR_STEPS.map((s) => s.id));
});

test('visibleSteps: drops absent anchors without renumbering the rest', () => {
  // The detached Diff pane is the real case: no commit panel, no status bar and
  // no title bar (DESIGN.md 缺口二).
  const absent = new Set(['.ag-commit-panel', '.ag-statusbar', '.ag-log-toolbar', '.ag-log-scroll', '.ag-titlebar-actions']);
  const live = visibleSteps((sel) => !absent.has(sel));
  assert.deepEqual(live.map((s) => s.id), ['welcome', 'branch', 'diff', 'graph']);
});

test('visibleSteps: yields an empty tour rather than a dialog pointing at empty space', () => {
  assert.deepEqual(visibleSteps(() => false), []);
});

const VIEWPORT = { width: 1200, height: 800 };
const CARD = { width: 320, height: 180 };

function anchorAt(x: number, y: number, width = 200, height = 40) {
  return { x, y, width, height };
}

test('placeCard: prefers the declared side when there is room', () => {
  const placed = placeCard(anchorAt(500, 300), CARD, VIEWPORT, 'bottom', 4);
  assert.equal(placed.placement, 'bottom');
  // gap is measured from the ring, not from the element
  assert.equal(placed.y, 300 + 40 + 4 + CARD_GAP);
  assert.equal(placed.x, 500 + 100 - CARD.width / 2);
});

test('placeCard: flips to the opposite side before trying the other two', () => {
  const low = placeCard(anchorAt(500, 780), CARD, VIEWPORT, 'bottom', 4);
  assert.equal(low.placement, 'top');
  assert.ok(low.y + CARD.height <= 800 - CARD_MARGIN + 0.5, 'card stays in the window');
});

test('placeCard: falls back to a side axis when neither vertical side fits', () => {
  const short = { width: 1200, height: 200 };
  const placed = placeCard(anchorAt(500, 90), CARD, short, 'top', 4);
  assert.ok(placed.placement === 'left' || placed.placement === 'right',
    `expected a horizontal placement, got ${placed.placement}`);
});

test('placeCard: centres when the window is too small for any side', () => {
  const placed = placeCard(anchorAt(20, 20), CARD, { width: 300, height: 200 }, 'bottom', 4);
  assert.equal(placed.placement, 'center');
});

test('placeCard: never leaves the viewport, even when the anchor is partly off-screen', () => {
  // A panel scrolled so its anchor hangs off the right edge.
  const placed = placeCard(anchorAt(1150, 300), CARD, VIEWPORT, 'right', 4);
  assert.equal(placed.placement, 'left', 'right has no room, left does');
  assert.ok(placed.x >= 0 && placed.x + placed.width <= VIEWPORT.width);
  const bottom = placeCard(anchorAt(500, 795), CARD, VIEWPORT, 'top', 4);
  assert.ok(bottom.y >= 0);
});

test('placeCard: keeps the ring gap on the flipped side too', () => {
  const ring = 4;
  const placed = placeCard(anchorAt(10, 300), CARD, VIEWPORT, 'left', ring);
  assert.equal(placed.placement, 'right');
  assert.equal(placed.x, 10 + 200 + ring + CARD_GAP);
});

test('placeCard: tolerates a zero-width anchor without producing NaN', () => {
  // display:none reports a zero rect; the card must still be placeable.
  const placed = placeCard(anchorAt(100, 100, 0, 0), CARD, VIEWPORT, 'bottom', 4);
  assert.ok(Number.isFinite(placed.x) && Number.isFinite(placed.y));
});
