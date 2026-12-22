/**
 * The log's date cell (DESIGN.md 5.5) and the divergence counter (D180).
 *
 * What is pinned for the stamp (D236): the exact fixed shape 「2026-12-15
 * 09:07」 — zero-padded, locale-independent, single-space separator — plus the
 * two properties the fixed format exists for: a row's text never changes as it
 * ages, and every row's text has the same width. D179's three-bucket contract
 * (relative / 昨天 / full) is retired; the old boundary tests went with it.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  formatLogTimestamp,
  formatDivergenceCount,
  MAX_DIVERGENCE_SHOWN,
} from '../format';

/** Local wall-clock construction — the stamp reads local fields, like the cell. */
const at = (year: number, month: number, day: number, hour: number, minute: number) =>
  new Date(year, month - 1, day, hour, minute, 0).getTime();
const seconds = (ms: number) => Math.floor(ms / 1000);

test("the stamp is the fixed shape YYYY-MM-DD HH:mm, zero-padded (D236)", () => {
  assert.equal(formatLogTimestamp(seconds(at(2026, 12, 15, 9, 7))), '2026-12-15 09:07');
  // single-digit month/day/hour/minute all pad; the separator is one space.
  assert.equal(formatLogTimestamp(seconds(at(2026, 1, 2, 3, 4))), '2026-01-02 03:04');
  // midnight and the last minute of the day stay in shape
  assert.equal(formatLogTimestamp(seconds(at(2026, 12, 31, 0, 0))), '2026-12-31 00:00');
  assert.equal(formatLogTimestamp(seconds(at(2026, 12, 31, 23, 59))), '2026-12-31 23:59');
});

test("the stamp never mentions 'now': same input, same output, at any later time (D236)", () => {
  // The D179 column re-printed itself as rows aged (「26 分钟之前」 → 「1 小时之
  // 前」); a fixed stamp is a pure function of the commit's own second, so the
  // column cannot reflow while a stationary list is merely being read.
  const s = seconds(at(2026, 12, 15, 11, 34));
  assert.equal(formatLogTimestamp(s), formatLogTimestamp(s));
  assert.equal(formatLogTimestamp(s), '2026-12-15 11:34');
});

test("every stamp has the same width — the whole point of the fixed format (D236)", () => {
  // 16 characters, always: the 120px --ag-log-col-w track holds it at every
  // locale (there is no locale input), and tabular-nums registers the digits.
  const shapes = [
    at(2026, 12, 15, 9, 7),
    at(1999, 1, 1, 0, 0),
    at(2026, 10, 31, 23, 59),
  ].map((ms) => formatLogTimestamp(seconds(ms)));
  for (const s of shapes) {
    assert.equal(s.length, 16, s);
    assert.match(s, /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
  }
});

test("the divergence counter stops at 99+ and keeps the small numbers exact", () => {
  assert.equal(formatDivergenceCount(0), '0');
  assert.equal(formatDivergenceCount(1), '1');
  assert.equal(formatDivergenceCount(MAX_DIVERGENCE_SHOWN), '99');
  assert.equal(formatDivergenceCount(MAX_DIVERGENCE_SHOWN + 1), '99+');
  assert.equal(formatDivergenceCount(4321), '99+');
});
