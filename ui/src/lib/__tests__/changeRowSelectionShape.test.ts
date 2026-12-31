/**
 * Static CSS pin for design doc §3.12 / §5.6 — selected vs keyboard highlight
 * must be two different shapes that can coexist.
 *
 * Selected = left accent bar + tinted fill (checkbox membership).
 * Keyboard highlight = the `--ag-active-bg` wash (D244), not a border/ring:
 * it paints `background-color`, the same channel as the selected fill, so the
 * active rule is guarded by `:not(.is-selected)` and a row that is both keeps
 * the selected fill and bar without stacking a second wash over it. The bar
 * stays a `background-image`, so that channel is still independent.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const css = fs.readFileSync(path.resolve(import.meta.dirname, '../../styles/app.css'), 'utf8');

function ruleBody(selector: string): string {
  const at = css.indexOf(`\n${selector} {`);
  assert.ok(at >= 0, `no rule for ${selector}`);
  const open = css.indexOf('{', at);
  return css.slice(open, css.indexOf('}', open));
}

const ACTIVE = '.ag-change-row.is-active:not(.is-selected)';

test('selected rows get a left accent bar plus the tinted fill, and no focus ring', () => {
  const body = ruleBody('.ag-change-row.is-selected');
  assert.match(body, /background-image:/, 'selected needs its own accent bar channel');
  assert.match(body, /--ag-accent-fill/, 'the bar must use the accent fill token');
  assert.match(body, /--ag-focus-width/, 'the bar width reuses the shared focus width token');
  assert.match(body, /background-color:\s*var\(--ag-selected-bg\)/, 'the tinted fill stays');
  assert.doesNotMatch(body, /box-shadow/, 'selection must not borrow the focus ring paint');
});

test('keyboard highlight is the active wash, not a ring or border, and never stacks on selection', () => {
  const active = ruleBody(ACTIVE);
  assert.match(active, /background-color:\s*var\(--ag-active-bg\)/);
  assert.doesNotMatch(active, /box-shadow/, 'the inset ring is gone (D244)');
  assert.doesNotMatch(active, /border/, 'no border grows or repaints the fixed-height row');
  const selected = ruleBody('.ag-change-row.is-selected');
  assert.doesNotMatch(selected, /box-shadow/);
  assert.equal(css.indexOf('\n.ag-change-row.is-active {'), -1, 'is-active alone must not rule: the :not(.is-selected) guard is required');
});

test('both marks survive together: selection keeps fill + bar, active never overwrites either', () => {
  const selected = ruleBody('.ag-change-row.is-selected');
  const active = ruleBody(ACTIVE);
  assert.match(selected, /background-image:/);
  assert.match(selected, /background-color:\s*var\(--ag-selected-bg\)/);
  assert.match(active, /background-color:/);
  assert.match(ACTIVE, /:not\(\.is-selected\)/, 'the wash does not paint over the reviewed selected fill');
  assert.doesNotMatch(active, /background-image/, 'the wash must not reset the selected bar channel');
});
