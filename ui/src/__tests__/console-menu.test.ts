/**
 * Pure unit tests for `lib/consoleOutput.ts` — the two decisions behind the Git
 * console context menu (DESIGN.md 2.12.7 「Git 控制台：Copy Command；Copy Output；
 * Clear」) that must hold without a DOM:
 *
 * 1. Copy Output assembly: stdout first, then stderr, each section headed, and
 *    the headings come from the translator — never from a literal the code owns
 *    (no decorative prefixes). With one stream empty the copy is that stream
 *    verbatim, no heading; with both empty it is the empty string. Stream text
 *    is passed through untouched (no trim, no re-wrap).
 * 2. The Clear predicate: the pane has something to clear exactly when the run
 *    history is non-empty or the transient error line is shown; the typed
 *    command is deliberately not part of the predicate (Clear never eats it).
 *
 * The `t` stub below is an identity that records its calls, so "headings go
 * through i18n" is asserted, not assumed: a code-side literal would never appear
 * in `seen`.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { consoleHasContent, consoleOutputText } from '../lib/consoleOutput';

/** Identity translator that records every key it is asked for. */
function spyTranslate() {
  const seen: string[] = [];
  const t = (key: string) => {
    seen.push(key);
    return `[${key}]`;
  };
  return { t, seen };
}

test('copy output: stdout only copies stdout verbatim, no heading', () => {
  const { t, seen } = spyTranslate();
  const out = consoleOutputText({ stdout: 'M  file.ts\n', stderr: '' }, t);
  assert.equal(out, 'M  file.ts\n');
  assert.deepEqual(seen, []); // empty stream means no heading asked for at all
});

test('copy output: stderr only copies stderr verbatim, no heading', () => {
  const { t, seen } = spyTranslate();
  const out = consoleOutputText({ stdout: '', stderr: 'fatal: nope\n' }, t);
  assert.equal(out, 'fatal: nope\n');
  assert.deepEqual(seen, []);
});

test('copy output: both streams → stdout first, each under its i18n heading', () => {
  const { t, seen } = spyTranslate();
  const out = consoleOutputText({ stdout: 'out-A\n', stderr: 'err-B\n' }, t);
  // The blank line is the section separator meeting stdout's own trailing
  // newline — kept on purpose: stream text is never trimmed.
  assert.equal(out, '[console.outHeading]\nout-A\n\n[console.errHeading]\nerr-B\n');
  // The headings are translator-owned: exactly these two keys, in this order.
  assert.deepEqual(seen, ['console.outHeading', 'console.errHeading']);
});

test('copy output: neither stream → empty string', () => {
  const { t, seen } = spyTranslate();
  assert.equal(consoleOutputText({ stdout: '', stderr: '' }, t), '');
  assert.deepEqual(seen, []);
});

test('copy output: stream text is never trimmed or re-wrapped', () => {
  const { t } = spyTranslate();
  const raw = '  spaced   \n\n\n'; // leading, inner and trailing whitespace intact
  assert.equal(consoleOutputText({ stdout: raw, stderr: '' }, t), raw);
  const both = consoleOutputText({ stdout: raw, stderr: raw }, t);
  assert.ok(both.includes(raw) && both.endsWith(raw));
});

test('clear predicate: history or error enables Clear, typed command does not', () => {
  assert.equal(consoleHasContent(0, false), false); // fresh dialog: nothing to clear
  assert.equal(consoleHasContent(1, false), true); // one run in history
  assert.equal(consoleHasContent(0, true), true); // only the transient error line
  assert.equal(consoleHasContent(2, true), true);
});
