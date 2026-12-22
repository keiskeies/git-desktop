/**
 * Pure unit tests for `lib/jobTraceCopy.ts` — the assembly decisions behind the
 * task center row menu (DESIGN.md 2.12.7 「任务中心项：Copy Command；Copy Output」)
 * that must hold without a DOM:
 *
 * 1. Which job state blocks a copy, and that the three "no record" engine facts
 *    stay three separate sentences (collapsing them is the defect DESIGN.md
 *    forbids on the trace dialog, so a menu may not flatten them either).
 * 2. Copy Command: `commandLine` verbatim, one per line, never `args`, no
 *    numbering and no headings.
 * 3. Copy Output: one silent-free command copies verbatim with **no heading at
 *    all** — byte-identical to what the trace dialog's per-row copy yields for
 *    the same job — and only the multi-command case assembles headings, which it
 *    takes from the translator rather than from a literal the code owns.
 * 4. Engine text is never trimmed, re-wrapped, or decorated.
 *
 * The `t` stub is an identity that records its calls, so "headings go through
 * i18n" and "the single-command copy asks for no key" are asserted, not assumed.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import type { JobTraceDto, JobTraceLineDto } from '../api/types';
import {
  jobCommandText,
  jobOutputEmptyKey,
  jobOutputText,
  jobTraceMissingKey,
} from '../lib/jobTraceCopy';

/** Identity translator that records every key it is asked for. */
function spyTranslate() {
  const seen: string[] = [];
  const t = (key: string, options?: Record<string, string>) => {
    seen.push(options ? `${key}:${JSON.stringify(options)}` : key);
    return `[${key}]`;
  };
  return { t, seen };
}

function line(commandLine: string, output = ''): JobTraceLineDto {
  return {
    program: 'git',
    args: ['status'],
    commandLine,
    exitCode: 0,
    durationMs: 12,
    output,
    truncated: false,
  };
}

function trace(overrides: Partial<JobTraceDto> & { lines?: JobTraceLineDto[] } = {}): JobTraceDto {
  return {
    jobId: 7,
    unknownJob: false,
    traceAvailable: true,
    lines: [],
    commandsTotal: overrides.lines?.length ?? 0,
    linesTruncated: false,
    linesRetentionCapped: false,
    capacityBytes: 65_536,
    ...overrides,
  };
}

// ---- which state blocks a copy ---------------------------------------------

test('missing-record states map to the dialog\'s own three sentences', () => {
  // The job left retention: a reload cannot help.
  assert.equal(jobTraceMissingKey(trace({ unknownJob: true, lines: [line('git status')] })), 'console.traceUnknown');
  // Tracked but no transcript recorded.
  assert.equal(jobTraceMissingKey(trace({ traceAvailable: false, lines: [line('git status')] })), 'console.traceUnavailable');
  // Tracked, available, nothing inside it.
  assert.equal(jobTraceMissingKey(trace({ lines: [] })), 'console.traceEmpty');
});

test('the three no-copy states stay distinct when several are true at once', () => {
  // Precedence matters: a job that left retention is a different remedy than a
  // job whose record was merely empty, so the stronger fact must win.
  assert.equal(jobTraceMissingKey(trace({ unknownJob: true, traceAvailable: false, lines: [] })), 'console.traceUnknown');
  assert.equal(jobTraceMissingKey(trace({ traceAvailable: false, lines: [] })), 'console.traceUnavailable');
});

test('a job with a transcript is copyable', () => {
  assert.equal(jobTraceMissingKey(trace({ lines: [line('git status')] })), null);
});

// ---- copy command ----------------------------------------------------------

test('copy command: one spawn is its command line verbatim', () => {
  assert.equal(jobCommandText([line('git -c a=b commit -m "x  y"')]), 'git -c a=b commit -m "x  y"');
});

test('copy command: joins every spawn with a plain newline, no numbering or headings', () => {
  const out = jobCommandText([line('git fetch origin'), line('git rebase origin/main')]);
  assert.equal(out, 'git fetch origin\ngit rebase origin/main');
  // The engine ships `args` alongside `commandLine`; a copy that re-joined them
  // would put a second quoter in the product.
  assert.ok(!out.includes('status'), 'args must never leak into the copy');
});

test('copy command: empty transcript is the empty string', () => {
  assert.equal(jobCommandText([]), '');
});

test('copy command: text is never trimmed or re-wrapped', () => {
  assert.equal(jobCommandText([line('  git log --oneline  ')]), '  git log --oneline  ');
});

// ---- copy output -----------------------------------------------------------

test('copy output: nothing recorded is the empty string', () => {
  const { t, seen } = spyTranslate();
  assert.equal(jobOutputText([], t), '');
  assert.deepEqual(seen, []);
});

test('copy output: one command with output copies verbatim with no heading', () => {
  const { t, seen } = spyTranslate();
  const out = jobOutputText([line('git status', ' M src/a.ts\n')], t);
  assert.equal(out, ' M src/a.ts\n');
  // No key at all: the single-command answer must be what the reader sees on
  // screen, with nothing added.
  assert.deepEqual(seen, []);
});

test('copy output: silent commands do not stop the single-answer shortcut', () => {
  // A job of `git config` (silent) then `git status` (output) is still "one
  // command produced output", so it copies verbatim rather than heading one
  // section — a lone heading over one block adds no discrimination.
  const { t, seen } = spyTranslate();
  const out = jobOutputText([line('git config user.name'), line('git status', 'ok\n')], t);
  assert.equal(out, 'ok\n');
  assert.deepEqual(seen, []);
});

test('copy output: several commands with output get one heading per block', () => {
  const { t, seen } = spyTranslate();
  const out = jobOutputText([line('git fetch', 'fetched\n'), line('git push', 'pushed\n')], t);
  // The blank line before the second heading is not padding: engine output
  // ends in a newline, and a block that is NOT newline-terminated must still
  // separate from the next heading. This is the same join `consoleOutputText`
  // uses between stdout and stderr, so the two panes assemble a paste alike.
  assert.equal(out, '[console.jobSection]\nfetched\n\n[console.jobSection]\npushed\n');
  // Each heading is written with the command it identifies, and the copy itself
  // carries no code-owned text.
  assert.deepEqual(seen, [
    'console.jobSection:{"command":"git fetch"}',
    'console.jobSection:{"command":"git push"}',
  ]);
});

test('copy output: a silent command between two loud ones adds no empty section', () => {
  const { t, seen } = spyTranslate();
  const out = jobOutputText(
    [line('git fetch', 'fetched\n'), line('git config core.bare'), line('git push', 'pushed\n')],
    t,
  );
  assert.equal(out, '[console.jobSection]\nfetched\n\n[console.jobSection]\npushed\n');
  assert.equal(seen.length, 2, 'the silent command must not produce a heading');
});

test('copy output: headings name the command, never a position', () => {
  // The transcript a row reaches may be the newest suffix of a longer job, so a
  // number in a paste would claim a position it cannot vouch for.
  const { t } = spyTranslate();
  const out = jobOutputText([line('git fetch', 'a\n'), line('git push', 'b\n')], t);
  assert.ok(!/\b1\b|\b2\b|#/.test(out.replace('git ', '')), `no index decoration: ${out}`);
});

test('copy output: a truncated block is passed through untouched', () => {
  const { t } = spyTranslate();
  const cut = 'partial output…[truncated by engine]';
  const out = jobOutputText([line('git log', cut)], t);
  assert.equal(out, cut);
});

// ---- the empty-output refusal ----------------------------------------------

test('every command silent: a record exists, so only the output copy is refused', () => {
  const lines = [line('git config user.name'), line('git config user.email')];
  // The copy is refused…
  assert.equal(jobOutputEmptyKey(lines), 'console.outputEmpty');
  // …but the command copy is not, because a record does exist.
  assert.equal(jobTraceMissingKey(trace({ lines })), null);
  assert.equal(jobCommandText(lines), 'git config user.name\ngit config user.email');
});

test('empty-output predicate stays out of the way when there is nothing to judge', () => {
  assert.equal(jobOutputEmptyKey([]), null);
  assert.equal(jobOutputEmptyKey([line('git status', 'x')]), null);
});

// ---- the two surfaces agree ------------------------------------------------

test('a one-spawn job copies identically from the row and from the trace dialog', () => {
  // The dialog copies `line.commandLine` and `line.output` (JobTraceDialog.tsx
  // lineEntries). The row copies these functions. For the common one-command job
  // the two must be byte-identical, or one surface is quoting a different job
  // than the other.
  const only = line('git push origin HEAD', 'Everything up-to-date\n');
  const { t } = spyTranslate();
  assert.equal(jobCommandText([only]), only.commandLine);
  assert.equal(jobOutputText([only], t), only.output);
});
