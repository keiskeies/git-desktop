/**
 * Unit tests for the line-selection model (DESIGN.md 2.9.1 行选择
 * 「点击行号槽选行；Shift 连选；Ctrl 多段」, keyboard parity DESIGN.md 2.8,
 * stale-selection fix TASK-line-select §3).
 *
 * What each assertion falsifies:
 * - plain-click tests fail if a click stops toggling or stops re-anchoring —
 *   the anchor is the only thing the next Shift can extend from;
 * - the Shift-across-gap test fails if the range is taken over LINE NUMBERS
 *   (a number interval 1..5 would drag in the context line 3 and the other
 *   side's line 8 — rows the gutter never lets the user select, and
 *   `stageLines` would then write the wrong lines);
 * - the cross-side test fails if Shift ever extends across the two independent
 *   number axes instead of degrading to a plain click + re-anchor;
 * - the replace tests fail if a Shift drag accumulates its superseded
 *   segments (lastRange not removed) or if Ctrl-added segments are wrongly
 *   wiped by the next Shift (over-removal);
 * - the normalization test fails if Cmd stops meaning Ctrl (macOS,
 *   DESIGN.md 2.12.1) or if a bare Shift loses shift;
 * - the prune tests fail if a stale or foreign key survives into a dispatch
 *   (wrong-line staging), if the drop COUNT lies (user believes dropped lines
 *   were staged), or if a legacy key like `left:03` is not canonicalized;
 * - the null-anchor / stale-anchor tests fail if a degraded Shift throws or
 *   wipes the selection instead of behaving exactly like a plain click;
 * - the structural pins fail if the dispatch path loses its prune guard, if a
 *   view wires the mouse but forgets the keyboard, or if the selection state
 *   is split back into two cells that can tear.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {
  emptyLineSelection,
  isSelectableLine,
  lineKey,
  parseLineKey,
  pruneSelection,
  selectableLineRefs,
  selectLine,
  modifiersFromEvent,
  type LineRef,
  type LineSelectState,
} from '../lineSelect';
import type { DiffRow, DiffSideLine } from '../diffLayout';

const src = path.resolve(import.meta.dirname, '../..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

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

const L = (line: number): LineRef => ({ side: 'left', line });
const R = (line: number): LineRef => ({ side: 'right', line });
const plain = { shift: false, additive: false };
const shift = { shift: true, additive: false };
const ctrl = { shift: false, additive: true };

const state = (anchor: LineRef | null, lastRange: readonly string[] = []): LineSelectState => ({
  anchor,
  lastRange: [...lastRange],
});

/**
 * The shared scenario: a hunk whose changed lines are split by a context row,
 * with the other side's additions interleaved AFTER the context — so a Shift
 * over this range must skip both the context line (unselectable) and the
 * right-side line (other axis).
 *
 *   row A  left removed 1
 *   row B  left removed 2
 *   row C  context 3 / 7          <- seam, not selectable either side
 *   row D  left removed 4
 *   row E              right 8    <- other axis, after the seam
 *   row F  left removed 5
 */
const rows: DiffRow[] = [
  row(side(1, 'removed'), null),
  row(side(2, 'removed'), null),
  row(side(3, 'context'), side(7, 'context')),
  row(side(4, 'removed'), null),
  row(null, side(8, 'added')),
  row(side(5, 'removed'), null),
];
const ordered: LineRef[] = selectableLineRefs(rows);

test('selectableLineRefs walks rows in order, left before right, skipping context and padding', () => {
  // Falsified by: reordering the axes (right first), selecting context rows,
  // or inventing a line for alignment padding — any of which would make the
  // Shift interval disagree with what the gutters render as clickable.
  assert.deepEqual(ordered, [L(1), L(2), L(4), R(8), L(5)]);
});

test('isSelectableLine mirrors the engine split: removed-left and added-right only', () => {
  // Falsified by: allowing added-left or removed-right (the engine's
  // `split_selection` reads old numbers on the left, new on the right — the
  // other combination addresses nothing writable) or padding nulls.
  assert.equal(isSelectableLine('left', 'removed', 1), true);
  assert.equal(isSelectableLine('right', 'added', 1), true);
  assert.equal(isSelectableLine('left', 'added', 1), false);
  assert.equal(isSelectableLine('right', 'removed', 1), false);
  assert.equal(isSelectableLine('left', 'context', 1), false);
  assert.equal(isSelectableLine('right', 'context', 1), false);
  assert.equal(isSelectableLine('left', 'removed', null), false);
  assert.equal(isSelectableLine('right', 'added', undefined), false);
});

test('plain click toggles the line and sets the anchor; clicking it again removes it', () => {
  const first = selectLine({ ordered, current: new Set(), state: state(null), target: L(1), modifiers: plain });
  assert.deepEqual([...first.keys], ['left:1']);
  assert.deepEqual(first.state.anchor, L(1));
  // Falsified by: a toggle that only ever adds (row click could not deselect),
  // or a click that loses the anchor (Shift would then have nothing to extend).
  const second = selectLine({ ordered, current: first.keys, state: first.state, target: L(1), modifiers: plain });
  assert.deepEqual([...second.keys], []);
  assert.deepEqual(second.state.anchor, L(1));
});

test('Shift takes the interval over the SELECTABLE sequence, not over line numbers', () => {
  // Anchor L1, target L5. The line-number interval 1..5 would add L3 — a
  // context row the gutter never renders as selectable — and a naive both-sides
  // window would add R8, which lives on the other number axis.
  const first = selectLine({ ordered, current: new Set(), state: state(null), target: L(1), modifiers: plain });
  const ranged = selectLine({ ordered, current: first.keys, state: first.state, target: L(5), modifiers: shift });
  assert.deepEqual([...ranged.keys].sort(), ['left:1', 'left:2', 'left:4', 'left:5']);
  assert.equal(ranged.keys.has('right:8'), false, 'cross-axis line joined the range');
  assert.equal(ranged.keys.has('left:3'), false, 'context line joined the range');
  // Falsified by: the anchor advancing to the target (every Shift drag would
  // extend from a moving base instead of the clicked start).
  assert.deepEqual(ranged.state.anchor, L(1), 'Shift must keep the anchor');
  assert.deepEqual(ranged.state.lastRange, ['left:1', 'left:2', 'left:4', 'left:5']);
});

test('Shift works backwards too — the interval is order-agnostic', () => {
  const first = selectLine({ ordered, current: new Set(), state: state(null), target: L(5), modifiers: plain });
  const ranged = selectLine({ ordered, current: first.keys, state: first.state, target: L(1), modifiers: shift });
  assert.deepEqual([...ranged.keys].sort(), ['left:1', 'left:2', 'left:4', 'left:5']);
});

test('cross-side Shift degrades to a plain click and re-anchors on the clicked side', () => {
  // Falsified by: any cross-axis interval (left 1..right 8 is not a visual
  // range — the two gutters count independently), or by a degradation that
  // throws / clears instead of toggling the target.
  const first = selectLine({ ordered, current: new Set(), state: state(null), target: L(1), modifiers: plain });
  const cross = selectLine({ ordered, current: first.keys, state: first.state, target: R(8), modifiers: shift });
  assert.deepEqual([...cross.keys].sort(), ['left:1', 'right:8']);
  assert.deepEqual(cross.state.anchor, R(8));
  assert.deepEqual(cross.state.lastRange, []);
});

test('a second Shift replaces the previous Shift segment instead of accumulating', () => {
  // L1 anchor, Shift→L4 selects {1,2,4}; Shift→L2 must leave {1,2}: the stale
  // L4 is dropped because the previous range is retracted before the new one
  // is added. Falsified by: append-only Shift (dragging back leaves ghosts).
  const first = selectLine({ ordered, current: new Set(), state: state(null), target: L(1), modifiers: plain });
  const wide = selectLine({ ordered, current: first.keys, state: first.state, target: L(4), modifiers: shift });
  assert.deepEqual([...wide.keys].sort(), ['left:1', 'left:2', 'left:4']);
  const narrow = selectLine({ ordered, current: wide.keys, state: wide.state, target: L(2), modifiers: shift });
  assert.deepEqual([...narrow.keys].sort(), ['left:1', 'left:2']);
  assert.deepEqual(narrow.state.anchor, L(1));
});

test('Shift replacement spares Ctrl-added segments outside the new range', () => {
  // Ctrl clicks L5 (segment + new anchor), then Shift→L4 extends from L5 —
  // and the old L1 stays, because Shift only retracts keys IT minted
  // (lastRange), never the whole selection.
  const a = selectLine({ ordered, current: new Set(), state: state(null), target: L(1), modifiers: plain });
  const b = selectLine({ ordered, current: a.keys, state: a.state, target: L(5), modifiers: ctrl });
  assert.deepEqual(b.state.lastRange, [], 'Ctrl must end the replaceable range');
  const c = selectLine({ ordered, current: b.keys, state: b.state, target: L(4), modifiers: shift });
  assert.deepEqual([...c.keys].sort(), ['left:1', 'left:4', 'left:5']);
  assert.deepEqual(c.state.anchor, L(5), 'Shift extends from the Ctrl anchor');
});

test('Ctrl click toggles, re-anchors, and keeps every other segment', () => {
  const a = selectLine({ ordered, current: new Set(), state: state(null), target: L(1), modifiers: plain });
  const b = selectLine({ ordered, current: a.keys, state: a.state, target: L(4), modifiers: ctrl });
  assert.deepEqual([...b.keys].sort(), ['left:1', 'left:4']);
  assert.deepEqual(b.state.anchor, L(4));
  const c = selectLine({ ordered, current: b.keys, state: b.state, target: L(4), modifiers: ctrl });
  // Falsified by: a Ctrl click that only ever adds (no way to un-pick one of
  // several segments) or that leaves the anchor on the removed line's side.
  assert.deepEqual([...c.keys], ['left:1']);
  assert.deepEqual(c.state.anchor, L(4));
});

test('Ctrl+Shift is handled as plain Shift — no third semantics', () => {
  const a = selectLine({ ordered, current: new Set(), state: state(null), target: L(1), modifiers: plain });
  const both = selectLine({
    ordered,
    current: a.keys,
    state: a.state,
    target: L(2),
    modifiers: { shift: true, additive: true },
  });
  assert.deepEqual([...both.keys].sort(), ['left:1', 'left:2']);
  assert.deepEqual(both.state.anchor, L(1), 'range branch keeps the anchor');
});

test('modifiersFromEvent folds Cmd into Ctrl and maps Shift', () => {
  // The pure module never reads the platform; this adapter is the single place
  // macOS Cmd and Windows/Linux Ctrl become one intent (DESIGN.md 2.12.1).
  // Falsified by: dropping metaKey (Cmd+click would toggle without additive
  // grouping on macOS) or OR-ing shift into additive.
  assert.deepEqual(modifiersFromEvent({ shiftKey: false, ctrlKey: false, metaKey: false }), plain);
  assert.deepEqual(modifiersFromEvent({ shiftKey: true, ctrlKey: false, metaKey: false }), shift);
  assert.deepEqual(modifiersFromEvent({ shiftKey: false, ctrlKey: true, metaKey: false }), ctrl);
  assert.deepEqual(modifiersFromEvent({ shiftKey: false, ctrlKey: false, metaKey: true }), ctrl);
  assert.deepEqual(modifiersFromEvent({ shiftKey: true, ctrlKey: false, metaKey: true }), {
    shift: true,
    additive: true,
  });
});

test('parseLineKey round-trips lineKey and rejects foreign grammar', () => {
  assert.equal(parseLineKey(lineKey(L(42)))?.line, 42);
  assert.deepEqual(parseLineKey(lineKey(R(7))), R(7));
  // Falsified by: a lenient parse that accepts a second colon, a non-digit or
  // an unsafe magnitude — those would mint `line: NaN` wire operands.
  for (const bad of ['', 'left:', ':3', 'middle:3', 'left:1:2', 'left:x', 'LEFT:1', 'left:-1', 'left:12345678901234567890']) {
    assert.equal(parseLineKey(bad), null, `${bad} must not parse`);
  }
});

test('pruneSelection drops stale and foreign keys and reports the count honestly', () => {
  const current = new Set(['left:1', 'left:2', 'left:9', 'middle:3', 'left:1:2', 'left:x', 'left:03']);
  const { keys, dropped } = pruneSelection([L(1), L(2), L(3)], current);
  // left:9 is gone from the diff; middle:3/left:1:2/left:x parse to nothing.
  // left:03 PARSES, canonicalizes to left:3 and survives (the grammar's
  // job) — a re-keyed legacy set therefore does not lose valid content.
  assert.deepEqual([...keys].sort(), ['left:1', 'left:2', 'left:3']);
  assert.equal(dropped, 4, 'one lie per key the user thinks is still selected');
});

test('pruneSelection of an empty or fully valid set reports zero drops and keeps order-independent keys', () => {
  assert.deepEqual(pruneSelection(ordered, new Set()), { keys: new Set(), dropped: 0 });
  const all = new Set(ordered.map(lineKey));
  const kept = pruneSelection(ordered, all);
  assert.equal(kept.dropped, 0);
  assert.deepEqual([...kept.keys].sort(), [...all].sort());
});

test('Shift with a null anchor degrades to a plain click — no throw, no wipe', () => {
  const kept = new Set(['right:8']);
  const result = selectLine({ ordered, current: kept, state: state(null), target: L(2), modifiers: shift });
  // Falsified by: a range branch that indexes a missing anchor (crash) or
  // resets the keys (the user's Ctrl segments vanish on one stray Shift).
  assert.deepEqual([...result.keys].sort(), ['left:2', 'right:8']);
  assert.deepEqual(result.state.anchor, L(2));
});

test('Shift with an anchor the re-read dropped degrades the same way', () => {
  // The diff was re-read under the user: the anchor's line no longer exists
  // in the selectable sequence. Extension is impossible, so this is a plain
  // click — but the stale ANCHOR must not join anything and the surviving
  // selection must be pruned by the same shared criterion.
  const stale = new Set(['left:99', 'right:8']);
  const result = selectLine({ ordered, current: stale, state: state(L(99)), target: L(2), modifiers: shift });
  assert.deepEqual([...result.keys].sort(), ['left:2', 'right:8']);
  assert.equal(result.keys.has('left:99'), false, 'stale key survived a click-time prune');
});

test('a click prunes stale keys out of the live selection, not just out of the dispatch', () => {
  // Falsified by: pruning only at dispatch — a stale key would keep rendering
  // as selected, inflate the hover-chip count, and get unioned into ranges.
  const stale = new Set(['left:1', 'left:42']);
  const result = selectLine({ ordered, current: stale, state: state(null), target: L(2), modifiers: plain });
  assert.deepEqual([...result.keys].sort(), ['left:1', 'left:2']);
});

test('selectLine never mutates its inputs', () => {
  const current = new Set(['left:1']);
  const before = state(L(1), ['left:1']);
  const result = selectLine({ ordered, current, state: before, target: L(4), modifiers: shift });
  // Falsified by: in-place Set mutation — React would skip the re-render and
  // the hover chip count would freeze mid-drag.
  assert.deepEqual([...current], ['left:1']);
  assert.deepEqual(before.lastRange, ['left:1']);
  assert.notEqual(result.keys, current);
});

test('lineKey produces exactly the engine operand shape', () => {
  // The generated StageLineDto is {side, line}; keys are their identity —
  // falsified by any extra prefix or separator drift.
  assert.equal(lineKey({ side: 'left', line: 12 }), 'left:12');
  assert.equal(lineKey({ side: 'right', line: 0 }), 'right:0');
});

test('emptyLineSelection hands out fresh objects every call', () => {
  const a = emptyLineSelection();
  const b = emptyLineSelection();
  assert.notEqual(a, b);
  assert.notEqual(a.keys, b.keys);
  assert.notEqual(a.state.lastRange, b.state.lastRange);
});

// ---------------------------------------------------------------------------
// Structural pins (posture: src/__tests__/module-menu-scope.test.ts) —
// the pure logic above cannot see the wiring; these fail if a component edit
// bypasses it.

const diffArea = read('components', 'diff', 'DiffArea.tsx');

/** Substring from `marker` to `until` (both search-string anchors). */
function between(source: string, marker: string, until: string): string {
  const start = source.indexOf(marker);
  assert.notEqual(start, -1, `${marker} not found`);
  const end = source.indexOf(until, start);
  assert.notEqual(end, -1, `${until} not found after ${marker}`);
  return source.slice(start, end);
}

test('stageLineRefs prunes through pruneSelection before any dispatch is possible', () => {
  const funnel = between(diffArea, 'const stageLineRefs', 'const stageSelectedLines');
  const prunedAt = funnel.indexOf('pruneSelection(');
  const dispatchedAt = funnel.indexOf('api.dispatch');
  assert.notEqual(prunedAt, -1, 'the write funnel lost its stale-selection guard');
  assert.notEqual(dispatchedAt, -1);
  // Falsified by: any edit that hoists the dispatch above the guard, or
  // deletes the guard while leaving the dispatch reachable.
  assert.ok(prunedAt < dispatchedAt, 'api.dispatch reachable before pruneSelection');
  // Both directions write the PRUNED refs, not the raw input.
  assert.match(funnel, /type: 'stageLines'[^\n]*lines: validRefs/);
  assert.match(funnel, /type: 'unstageLines'[^\n]*lines: validRefs/);
});

test('stageSelectedLines reaches the engine only through the guarded funnel', () => {
  const body = between(diffArea, 'const stageSelectedLines', 'const stageHint');
  assert.match(body, /stageLineRefs\(/, 'the toolbar path bypasses the funnel');
  // Falsified by: a refactor that inlines a second `api.dispatch({type:'stageLines'})`
  // here — it would re-create the very wrong-line write path the prune fixes.
  assert.equal(body.includes('api.dispatch'), false, 'dispatch outside the guarded funnel');
});

test('line writes stay single-sourced in the funnel', () => {
  assert.equal(diffArea.match(/type: 'stageLines'/g)?.length, 1);
  assert.equal(diffArea.match(/type: 'unstageLines'/g)?.length, 1);
});

test('the selection lives in ONE state cell and every consumer reads its keys', () => {
  // Falsified by: splitting anchor/keys back into two useStates (tear between
  // the click halves) or reintroducing a parallel Set the views read from.
  assert.match(diffArea, /const \[lineSelection, setLineSelection\] = useState<LineSelection>/);
  assert.match(diffArea, /const selectedLines = lineSelection\.keys;/);
  assert.equal(/useState<Set<string>>/.test(diffArea), false, 'a second line-selection Set state reappeared');
});

for (const file of ['UnifiedView.tsx', 'SideBySideView.tsx']) {
  test(`${file} carries normalized modifiers on EVERY onToggleLine call site`, () => {
    const source = read('components', 'diff', file);
    const sites = source.match(/onToggleLine\?\.\([^\n]+/g) ?? [];
    // One for the mouse, one for Enter/Space — one fewer means the keyboard
    // (or the mouse) stopped reporting clicks at all.
    assert.ok(sites.length >= 2, `${file}: ${sites.length} toggle sites, expected mouse + keyboard`);
    for (const site of sites) {
      // Falsified by: `onToggleLine?.(side, line)` — the handler then sees a
      // plain click and Shift/Ctrl range-select silently dies in the view.
      assert.match(site, /modifiersFromEvent\(event\)/, `${file}: a toggle site drops the modifiers`);
    }
  });
}

test('SideBySideView asks the shared criterion instead of re-inlining it', () => {
  const source = read('components', 'diff', 'SideBySideView.tsx');
  // Falsified by: restoring the per-call-site `status === <status>` comparison
  // (the pre-fix duplication) — a second copy of the selectable rule is exactly
  // how the ordered sequence and the clickable gutters would drift apart. A
  // COMMENT may still name the old parameter (history); the EXPRESSION must not
  // come back. D184 adds the row and its index so the gutter can host the
  // arrow/checkbox, but neither is a re-inlined selectable-status argument.
  assert.equal(/status === selectableStatus/.test(source), false, 'the duplicated criterion expression came back');
  const gutterCalls = source.match(/gutter\('[a-z]+',[^\n)]*\)/g) ?? [];
  assert.ok(gutterCalls.length >= 2, 'SideBySideView no longer calls gutter for both sides');
  for (const call of gutterCalls) {
    // side + line + status + row + index (D184); the old fourth-argument
    // "which status" form had only four and re-inlined the selectable rule.
    assert.equal(call.split(',').length, 5, `a stale gutter arity came back: ${call}`);
  }
  assert.match(source, /isSelectableLine\(side, status, line\)/);
  assert.match(source, /selectedLines\?\.has\(lineKey\(/);
});
