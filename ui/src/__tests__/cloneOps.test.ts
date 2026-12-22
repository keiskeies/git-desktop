/**
 * Contract tests for the clone-result report (DESIGN.md D53②/D53④). The
 * product rule: a recursive clone whose child is unreachable still opens the
 * parent, and the notice must never upgrade that half-success into an
 * unqualified success — which is why the headline is the engine's `summaryKey`
 * verbatim (chosen in Rust) and the details are non-empty exactly when
 * something is missing (the dialog's green-vs-warning branch).
 *
 * DISCREPANCY REPORTED (brief vs disk, pinned to disk): the task brief says
 * rows with a null/undefined label are 「skipped」. lib/cloneOps.ts:46-50 does
 * NOT skip them — it collapses them into one aggregated `clone.partialUnnamed`
 * line with the count, so the visible panel count cannot disagree with the
 * notice. Tests below pin the disk behaviour.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { CLONE_PROBLEM_NOTICE_SECONDS, cloneReportLines } from '../lib/cloneOps';
import type { CloneResultDto, FailedSubmoduleDto, OpenRepositoryResultDto } from '../api/types';

/** Translation stub rendering `key{params}` so key identity and args are both visible. */
function makeT(): (key: string, options?: Record<string, unknown>) => string {
  return (key: string, options?: Record<string, unknown>) => (options ? `${key}:${JSON.stringify(options)}` : key);
}

const DESTINATION = 'D:/projects/repo';

function failed(overrides: Partial<FailedSubmoduleDto> = {}): FailedSubmoduleDto {
  return { label: 'vendor/a', actionable: true, path: 'vendor/a', url: null, ...overrides };
}

function cloneResult(failedSubmodules: FailedSubmoduleDto[], repairRoute: CloneResultDto['repairRoute'] = null): CloneResultDto {
  return {
    summaryKey: failedSubmodules.length === 0 ? 'clone.done' : 'clone.partial',
    failedSubmodules,
    repairRoute,
    open: { repoId: 'r1' } as unknown as OpenRepositoryResultDto,
  };
}

const t = makeT();

test('the headline is always the engine summaryKey with the destination interpolated — the UI never upgrades the wording', () => {
  // cloneOps.ts:53-56 passes summaryKey through t with defaultValue:key. A
  // UI-side rewrite of clone.done/clone.partial could turn "some of it is
  // missing" into a success sentence, which is the D53 failure this pins out.
  // The stub renders options as JSON, so defaultValue rides along in the expectation.
  const done = cloneReportLines(cloneResult([]), t, DESTINATION);
  assert.equal(done.headline, `clone.done:{"name":"${DESTINATION}","defaultValue":"clone.done"}`, 'complete clone keeps clone.done, names the destination, and carries the loud-fallback default');
  const partial = cloneReportLines(cloneResult([failed()]), t, DESTINATION);
  assert.equal(partial.headline, `clone.partial:{"name":"${DESTINATION}","defaultValue":"clone.partial"}`, 'partial clone keeps clone.partial — a translation cannot promote it');
  // An engine key the catalog lacks falls back to the raw key, never to blank
  // or to an optimistic sentence. `__unknown__` is the gate's probe marker
  // (UNKNOWN_MARKER in scripts/check-i18n.mjs) — the missing translation IS the
  // case under test, so this must stay a key no locale defines.
  const unknown = cloneReportLines({ ...cloneResult([]), summaryKey: 'clone.__unknown__.brand_new' }, t, DESTINATION);
  assert.match(unknown.headline, /^clone\.__unknown__\.brand_new:/, 'an untranslatable summaryKey shows itself, loud-fallback idiom');
});

test('details are non-empty exactly when the clone is incomplete — the one condition the dialog branches on for green vs warning', () => {
  // Empty failedSubmodules with no claimed repair route (the engine's complete
  // result) must produce zero detail lines; any failed row must produce at least one.
  const complete = cloneReportLines(cloneResult([]), t, DESTINATION);
  assert.deepEqual(complete.details, [], `a complete clone has nothing to act on, got ${JSON.stringify(complete.details)}`);
  const partial = cloneReportLines(cloneResult([failed()]), t, DESTINATION);
  assert.ok(partial.details.length > 0, 'a partial clone must carry detail lines or the dialog would show a green toast');
});

test('named failed rows each get a line — with their tried URL when git named one, bare path when it did not', () => {
  const withUrl = cloneReportLines(cloneResult([failed({ label: 'vendor/a', url: 'https://host/a.git' })]), t, DESTINATION);
  assert.equal(withUrl.details[0], `clone.partialEntry:{"path":"vendor/a","url":"https://host/a.git"}`, 'a sourced failure names both the folder and what git tried');
  const noUrl = cloneReportLines(cloneResult([failed({ label: 'deep', url: null })]), t, DESTINATION);
  assert.equal(noUrl.details[0], 'clone.partialBare:{"path":"deep"}', 'a sourceless failure names only the folder — no invented URL');
});

test('label-less rows are collapsed into one counted clone.partialUnnamed line, never silently dropped', () => {
  // probe60 B1: an aborted recursion can leave a child hollow without naming
  // it. Dropping the row would make the notice disagree with the panel count;
  // the count line keeps them aligned without claiming to name the folder.
  const rows = [failed({ label: null }), failed({ label: undefined }), failed({ label: 'vendor/a' })];
  const report = cloneReportLines(cloneResult(rows), t, DESTINATION);
  const named = report.details.filter((d) => d.startsWith('clone.partialBare') || d.startsWith('clone.partialEntry'));
  assert.equal(named.length, 1, `only the labelled row is named individually, got ${JSON.stringify(named)}`);
  assert.ok(
    report.details.includes('clone.partialUnnamed:{"count":2}'),
    `the two label-less rows must surface as one counted line, got ${JSON.stringify(report.details)}`,
  );
});

test("the repair hint maps only the engine's route: panel/nested/mixed get their sentence, unknown or absent claims nothing", () => {
  // The route comes from the engine comparing proven paths against the
  // destination index; both UI-side guesses (label contains '/', git's own
  // word) are measurably wrong (probe61 F2/C/R, probe60 A2), so silence is a
  // designed outcome and the hint must be absent, not guessed.
  const expected: Record<string, string> = { panel: 'clone.partialPanelHint', nested: 'clone.partialNestedHint', mixed: 'clone.partialMixedHint' };
  for (const route of ['panel', 'nested', 'mixed'] as const) {
    const report = cloneReportLines(cloneResult([failed()], route), t, DESTINATION);
    assert.equal(report.details.at(-1), expected[route], `route=${route} maps to its sentence`);
  }
  for (const route of [null, undefined, 'some_future_route'] as const) {
    // The cast is the point: an unknown route string cannot exist on the wire
    // today, and a new CloneRepairRouteDto variant would fail `satisfies`-style
    // typecheck in hintKeyFor's caller — here we only pin that anything the map
    // does not know adds no line.
    const report = cloneReportLines({ ...cloneResult([failed()]), repairRoute: route as CloneResultDto['repairRoute'] }, t, DESTINATION);
    assert.ok(
      !report.details.some((d) => d.includes('Hint')),
      `route=${String(route)} must add no hint line, got ${JSON.stringify(report.details)}`,
    );
  }
});

test('partial and complete clones never share their headline sentence, and the notice never auto-dismisses', () => {
  // Same-branch guard: a fixture pair must be distinguishable by the headline
  // key alone — that is the whole green-vs-warning contract one level up.
  const partial = cloneReportLines(cloneResult([failed()]), t, DESTINATION);
  const complete = cloneReportLines(cloneResult([]), t, DESTINATION);
  assert.notEqual(partial.headline, complete.headline, 'one sentence cannot describe both outcomes');
  // Duration source check mirrors remoteAddFlow: the notice names folders to
  // act on, so it stays until dismissed; the cited fetchOps constant is
  // re-read so the citation cannot rot (CLONE_PROBLEM_NOTICE_SECONDS comment).
  assert.equal(CLONE_PROBLEM_NOTICE_SECONDS, 0, 'a partial-clone notice must not auto-dismiss');
  const fetchOps = fs.readFileSync(path.resolve(import.meta.dirname, '../lib/fetchOps.tsx'), 'utf8');
  assert.match(fetchOps, /const PROBLEM_NOTICE_SECONDS = 0;/, 'the cited source constant moved away from 0 — reconcile CLONE_PROBLEM_NOTICE_SECONDS with it');
});
