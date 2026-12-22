/**
 * Column geometry contract: every row must be the same grid, and the grid must be
 * built from tokens rather than from numbers that happen to line up today
 * (DESIGN.md 5.5 / 2.4.2). The header no longer shares this template as a visual
 * row (D176 — it is clipped to zero height), which makes the row-to-row
 * agreement the only thing the template guarantees, and therefore the thing
 * worth pinning.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import { AUTHOR_TRACK, logColumnTemplate } from '../logColumns';
import type { LogShowOptions } from '../../store/logStore';

const shown = (over: Partial<LogShowOptions> = {}): LogShowOptions => ({
  tagNames: false,
  commitTimestamp: true,
  author: true,
  compactRefs: true,
  ...over,
});

/**
 * The subject track: it carries a floor, not a bare `1fr` — a `1fr` is sized
 * after every definite track has grown to its limit, so it resolved to 0
 * whenever the refs budget was wide enough to claim the row. Refs are not a
 * track any more (D173), but the floor still keeps the subject readable next to
 * the two fixed columns. A token, so this test still pins "no literal widths".
 */
const MESSAGE = 'minmax(var(--ag-log-msg-min-w), 1fr)';

test('tracks come from tokens only — a literal width would be a second source for the same column', () => {
  const template = logColumnTemplate({ showGraph: true, show: shown() });
  assert.equal(template, ['var(--ag-graph-gutter-w)', MESSAGE, AUTHOR_TRACK, 'var(--ag-log-col-w)'].join(' '));
});

test('refs own no track: they ride inside the subject cell (D173, at its tail by D175)', () => {
  // The whole reason the refs track went away: a dedicated track had to be
  // budgeted in advance, and at a narrow pane it collapsed to 0 — the refs then
  // existed and painted nothing. A template that names it again would bring the
  // collapse back, so it is asserted absent rather than merely unasserted.
  for (const showGraph of [true, false]) {
    assert.equal(
      logColumnTemplate({ showGraph, show: shown() }).includes('--ag-refs-col-w'),
      false,
      'the column template must not reintroduce a refs track',
    );
  }
});

test('a disabled column is omitted rather than zero-width, so the rest share the full width', () => {
  const template = logColumnTemplate({ showGraph: false, show: shown({ author: false }) });
  assert.equal(template, `${MESSAGE} var(--ag-log-col-w)`);
});

test('the last optional column being off leaves no trailing separator', () => {
  const template = logColumnTemplate({ showGraph: false, show: shown({ author: false, commitTimestamp: false }) });
  assert.equal(template, MESSAGE);
  assert.equal(template.includes('  '), false);
});
