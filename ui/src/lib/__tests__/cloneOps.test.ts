/**
 * Unit tests for the partial-clone report (DESIGN.md D53②/D53④).
 *
 * The behaviour that matters is the branch the dialog takes: a green toast appears only when
 * nothing is missing, and every other case produces detail lines that stay on screen. Both are
 * decided here rather than in JSX, so both are assertable — the same split as lib/remoteAddFlow.
 *
 * Two facts from the probes shape the expectations and are restated in `lib/cloneOps.ts`:
 * git's summary names a nested child by a container-relative segment (probe60 `A1`), and a
 * recursion that aborts can leave a second child hollow without naming it at all (probe60 `B1`).
 * The report therefore names what git reported and never claims to be the whole shortfall.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { CLONE_PROBLEM_NOTICE_SECONDS, cloneReportLines } from '../cloneOps';
import type { CloneResultDto, FailedSubmoduleDto, OpenRepositoryResultDto } from '../../api/types';

/** Translation stub that renders `key{params}` so the test can see which key was used. */
function makeT() {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = (key: string, options?: Record<string, unknown>) => {
    calls.push({ key, options });
    return options ? `${key}:${JSON.stringify(options)}` : key;
  };
  return { t, calls };
}

function failed(overrides: Partial<FailedSubmoduleDto> & { label?: string | null }): FailedSubmoduleDto {
  return {
    label: overrides.label ?? null,
    actionable: overrides.actionable ?? true,
    path: overrides.path ?? overrides.label ?? null,
    url: overrides.url ?? null,
  };
}

/**
 * The `repairRoute` a fixture carries. Defaults to `null` — "the engine claimed nothing" — because
 * that is the safe state and because the two tests that are not about routing (headline, per-child
 * lines) describe clones where the engine would in fact be silent: a complete clone has no rows to
 * route, and the unnamed-row test is precisely the unprovable case (`label: null` means
 * `super_path: None`, which makes `repair_route` return `None`). Tests about the guidance line say
 * which route they mean instead of inheriting a guess.
 */
function cloneResult(failedSubmodules: FailedSubmoduleDto[], route: CloneResultDto['repairRoute'] = null): CloneResultDto {
  return {
    summaryKey: failedSubmodules.length === 0 ? 'clone.done' : 'clone.partial',
    failedSubmodules,
    repairRoute: route,
    open: { repoId: 'r1', snapshot: {} as never, watch: { mode: 'polling', degraded: false } as never } as unknown as OpenRepositoryResultDto,
  };
}

/**
 * The destination passed to every report call. Any non-empty string would do for the assertions
 * below, but this one is the shape the dialog actually passes (`snapshot.repoRoot`, an absolute
 * path), so a future interpolation of separators cannot pass here and fail in the app.
 */
const DESTINATION = 'D:/projects/repo';

test('a complete clone has no detail lines, which is what makes it eligible for the green toast', () => {
  const { t, calls } = makeT();
  const report = cloneReportLines(cloneResult([]), t, DESTINATION);
  // The stub renders `key{params}` whenever params are passed, and the headline always carries
  // them, so the key is a prefix here — which is the assertion that matters, because it is the
  // engine's key that decides green-versus-warning, not the sentence around it.
  assert.match(report.headline, /^clone\.done:/);
  assert.deepEqual(report.details, []);
  // The loud-fallback idiom (`defaultValue` = the key) keeps an untranslated summary visible as
  // the raw key instead of a blank toast. `name` travels with it: the question after any clone is
  // "and where is it", so both sentences answer it.
  assert.deepEqual(calls[0], {
    key: 'clone.done',
    options: { name: DESTINATION, defaultValue: 'clone.done' },
  });
});

test('each missing child is its own line, with the source git tried when git named one', () => {
  const { t } = makeT();
  const report = cloneReportLines(
    cloneResult([
      failed({ label: 'vendor/a', url: 'https://host/a.git' }),
      // probe58 `X2`-shaped row where the URL is the actionable half of the message: an
      // unreachable child whose upstream moved is fixed by editing `.gitmodules`, and the path
      // alone does not tell the user what to write there.
      failed({ label: 'vendor/b', url: null }),
    ], 'panel'),
    t,
    DESTINATION,
  );
  assert.match(report.headline, /^clone\.partial:/);
  // The partial headline names the folder too (clone.partial interpolates {{name}}): the notice
  // has to confirm the half that arrived while listing the half that did not.
  assert.ok(report.headline.includes(DESTINATION), report.headline);
  assert.equal(report.details.length, 3, 'two entries plus the guidance line');
  assert.match(report.details[0], /^clone\.partialEntry:/);
  assert.match(report.details[0], /vendor\/a/);
  assert.match(report.details[0], /https:\/\/host\/a\.git/);
  // No URL ⇒ a different sentence, not the same one with an empty hole in it.
  assert.match(report.details[1], /^clone\.partialBare:/);
  assert.ok(!report.details[1].includes('null'));
});

test('a row git gave no usable name for is counted rather than dropped', () => {
  const { t } = makeT();
  // Only the absolute detail line, and its strip was unprovable: `label` is null. Dropping the
  // row would make this notice disagree with the count the Submodules panel reports.
  const report = cloneReportLines(cloneResult([failed({ label: null, url: 'https://host/x.git' })]), t, DESTINATION);
  assert.equal(report.details.length, 1);
  assert.match(report.details[0], /^clone\.partialUnnamed:/);
});

test('the guidance line follows the engine route, not the shape of a path', () => {
  // The four cases are the engine's four answers (CloneRepairRoute + the absent one). Which folder
  // is a panel row is decided in Rust against the destination's index; a UI that re-derived it from
  // the label would send `vendor/a` — a direct submodule in a monorepo-style layout, a real panel
  // row and repairable by exactly that path (probe61 `F2`/`C`/`R`) — off to "open another folder".
  // So this test pins the mapping only, and pins that nothing else can change the answer.
  const cases: [CloneResultDto['repairRoute'], RegExp][] = [
    ['panel', /^clone\.partialPanelHint/],
    ['nested', /^clone\.partialNestedHint/],
    ['mixed', /^clone\.partialMixedHint/],
  ];
  for (const [route, expected] of cases) {
    const { t } = makeT();
    // A separator-bearing label with route 'panel': the label must lose this argument.
    const report = cloneReportLines(cloneResult([failed({ label: 'vendor/a' })], route), t, DESTINATION);
    assert.match(report.details.at(-1) ?? '', expected, `route ${String(route)}`);
    assert.equal(report.details.length, 2, 'one entry plus the guidance line');
  }
});

test('no route means no guidance line, because both sentences would claim something unknown', () => {
  const { t } = makeT();
  // Reached when a child cannot be placed inside the destination or the index could not be read
  // (`CloneOutcome::repair_route` returns None). An omitted field and an explicit null are the same
  // answer to the UI, and the omitted case is the one that matters in production: a clone result
  // produced by an engine predating the field must not fall through to a confident wrong hint.
  const report = cloneReportLines(cloneResult([failed({ label: 'vendor/a' })], undefined), t, DESTINATION);
  // Only the folder line survives — no guidance line appended after it.
  assert.equal(report.details.length, 1);
  assert.match(report.details[0], /^clone\.partialBare:/);
});

test('a partial clone keeps its notice on screen until dismissed', () => {
  // Same choice as PROBLEM_NOTICE_SECONDS (lib/fetchOps.tsx:23): the notice names folders the
  // user has to act on, so it must not expire mid-read.
  assert.equal(CLONE_PROBLEM_NOTICE_SECONDS, 0);
});
