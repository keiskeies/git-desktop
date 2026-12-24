/**
 * Static CSS pin for design doc §3.12 / §5.6 — selected vs keyboard focus must
 * be two different shapes that can coexist.
 *
 * Selected = left accent bar + tinted fill (checkbox membership).
 * Keyboard focus = the 2px inset ring (unchanged). They use different
 * paint channels (background-image vs box-shadow), so a row that is both
 * shows both marks without either overwriting the other.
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

test('selected rows get a left accent bar plus the tinted fill, and no focus ring', () => {
  const body = ruleBody('.ag-change-row.is-selected');
  assert.match(body, /background-image:/, 'selected needs its own accent bar channel');
  assert.match(body, /--ag-accent-fill/, 'the bar must use the accent fill token');
  assert.match(body, /--ag-focus-width/, 'the bar width reuses the shared focus width token');
  assert.match(body, /background-color:\s*var\(--ag-selected-bg\)/, 'the tinted fill stays');
  assert.doesNotMatch(body, /box-shadow/, 'selection must not borrow the focus ring paint');
});

test('keyboard focus keeps the 2px inset ring and is not repainted by selection', () => {
  const active = ruleBody('.ag-change-row.is-active');
  assert.match(active, /box-shadow:\s*inset 0 0 0 var\(--ag-focus-width\) var\(--ag-focus-ring\)/);
  const selected = ruleBody('.ag-change-row.is-selected');
  assert.doesNotMatch(selected, /box-shadow/);
});

test('both marks survive together: one uses background-image, the other box-shadow', () => {
  const selected = ruleBody('.ag-change-row.is-selected');
  const active = ruleBody('.ag-change-row.is-active');
  assert.match(selected, /background-image:/);
  assert.match(active, /box-shadow:/);
});