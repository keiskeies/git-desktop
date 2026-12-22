/**
 * Decision tests for the Update Project dialog (DESIGN.md 2.9.7: a pull plus the
 * 「先 stash 本地变更」 and 「清理已删除分支」 extras).
 *
 * The dialog's decision logic lives inline in `UpdateProjectDialog.tsx` between
 * hooks, so it cannot be called without a renderer (and no DOM renderer exists in
 * this harness — the browser globals stay deliberately thin). These tests
 * therefore run the dialog's *own formulas*: each single-line decision expression
 * is read out of the component source and evaluated against boundary inputs, so
 * the assertions execute production text rather than a re-typed copy of it. If a
 * formula is rewritten into a shape this file cannot read, the extraction fails
 * the suite with a pointer, which is the same structural-guard contract
 * `lib/__tests__/updateReport.test.ts` carries for the dialog (its
 * 「routes its result through this module」 guard).
 *
 * The invariant map (task brief numbering):
 * 1 preview-is-not-a-job     -> the first two tests (read-only dispatch, no job
 *                               surface, no snapshot application in loadPreview).
 * 2 stale-preview refusal    -> the epoch-guard test, the derived-answer tests,
 *                               and the submit-payload test.
 * 3 stash/clean forcing      -> the truth-table tests. NOTE: the brief paraphrased
 *                               the rule as 「clean forces stash」; the code does
 *                               not do that (see the test named 「the forcing rule
 *                               the code really implements…」). What it does do —
 *                               and what is pinned — is that a stale/absent
 *                               preview forces BOTH answers off.
 * 4 protected refusal        -> the except-list behaviour, the report behaviour,
 *                               and the engine guards (refused, never deleted;
 *                               the park is tracked-only and never takes -u).
 * 5 candidate_total          -> the moreCount boundary test at 0, 1, truncation,
 *                               the negative clamp, and the u32 ceiling, plus the
 *                               wire-width guards.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  selectableCandidateBranches,
  updateExceptList,
  updateHasProblems,
  updateReportLines,
} from '../../../lib/updateReport';
import type {
  Snapshot,
  UpdateCandidateDto,
  UpdateCleanupEntryDto,
  UpdatePreviewDto,
  UpdateResultDto,
} from '../../../api/types';

/** `ui/src`, the root every guarded path below is written against. */
const src = path.resolve(import.meta.dirname, '../../..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');
/** The engine tree (one level above `ui`), source of truth for the wire width and the park. */
const readCore = (...parts: string[]) => fs.readFileSync(path.resolve(src, '..', '..', 'core', ...parts), 'utf8');

const dialog = read('components', 'sync', 'UpdateProjectDialog.tsx');
/** The named decision expression the component computes on one line (`const x = <expr>;`). */
function dialogFormula(name: string): string {
  const match = new RegExp(`const ${name} = ([^;\\r\\n]+);`).exec(dialog);
  if (!match) {
    throw new Error(
      `UpdateProjectDialog no longer computes \`${name}\` as a single-line const — re-derive ` +
        `updateProjectDecision.test.ts against the new shape instead of loosening the pin.`,
    );
  }
  return match[1];
}
/** Evaluate one extracted formula against the dialog's own variable names. */
function evaluate<T>(name: string, scope: Record<string, unknown>): T {
  const expr = dialogFormula(name);
  const names = Object.keys(scope);
  const fn = new Function(...names, `return (${expr});`) as (...args: unknown[]) => T;
  return fn(...names.map((key) => scope[key]));
}

/** The dialog state the derived answers read (the hooks' values, minus the renderer). */
interface DialogDecisionState {
  preview: UpdatePreviewDto | null;
  loading: boolean;
  previewError: string | null;
  stashChanges: boolean;
  cleanDeleted: boolean;
}
/** Recompute every derived answer exactly the way the component body does, in order. */
function derive(state: DialogDecisionState) {
  const scope: Record<string, unknown> = {
    preview: state.preview,
    loading: state.loading,
    previewError: state.previewError,
    stashChanges: state.stashChanges,
    cleanDeleted: state.cleanDeleted,
  };
  scope.extrasDisabled = evaluate<boolean>('extrasDisabled', scope);
  scope.willStash = evaluate<boolean>('willStash', scope);
  scope.candidates = evaluate<UpdateCandidateDto[]>('candidates', scope);
  return {
    extrasDisabled: scope.extrasDisabled as boolean,
    willStash: scope.willStash as boolean,
    pruneFailed: evaluate<boolean>('pruneFailed', scope),
    doStash: evaluate<boolean>('doStash', scope),
    doClean: evaluate<boolean>('doClean', scope),
    moreCount: evaluate<number>('moreCount', scope),
  };
}

const stateDefaults = {
  loading: false,
  previewError: null,
  stashChanges: true,
  cleanDeleted: false,
} as const;
function withState(over: Partial<DialogDecisionState>): DialogDecisionState {
  return { preview: null, ...stateDefaults, ...over };
}

function candidate(overrides: Partial<UpdateCandidateDto> & { branch: string }): UpdateCandidateDto {
  return {
    branch: overrides.branch,
    upstream: overrides.upstream ?? `origin/${overrides.branch}`,
    protectedRefused: overrides.protectedRefused ?? false,
    isCurrent: overrides.isCurrent ?? false,
  };
}
function candidates(count: number): UpdateCandidateDto[] {
  return Array.from({ length: count }, (_, index) => candidate({ branch: `b${index}` }));
}
function previewDto(overrides: Partial<UpdatePreviewDto>): UpdatePreviewDto {
  return {
    willStash: false,
    localChanges: 0,
    untracked: 0,
    candidates: [],
    wouldPrune: [],
    pruneError: null,
    candidateTotal: 0,
    truncated: false,
    ...overrides,
  };
}

/** Identity-with-options `t`, so every assertion says WHICH sentence was chosen. */
function makeT() {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = (key: string, options?: Record<string, unknown>) => {
    calls.push({ key, options });
    return options ? `${key}:${JSON.stringify(options)}` : key;
  };
  return { t, calls };
}
function resultFixture(overrides: Partial<UpdateResultDto>): UpdateResultDto {
  return {
    snapshot: {} as unknown as Snapshot,
    conflicts: 0,
    // `null` rather than omitted: the DTO says "the engine could not tell", which is the
    // same answer the UI renders as no number at all (`lib/pullReport.tsx`).
    autoMerge: null,
    // Same reason as `autoMerge` above: the summary is a nullable engine answer, so a
    // fixture that omitted it would not be a DTO the wire can send.
    incoming: null,
    // `false`: a merge left before its commit needs 「提交前先检查」, which only this dialog can
    // tick. The cases that exercise the withheld state say `mergePending: true` themselves.
    mergePending: false,
    stashed: false,
    stashFailed: false,
    stashError: null,
    restoreConflicts: [],
    cleanup: null,
    ...overrides,
  };
}
function skipped(branch: string, skip: UpdateCleanupEntryDto['skip']): UpdateCleanupEntryDto {
  return { branch, upstream: `origin/${branch}`, skip };
}

/** Slice of the component source between two unique markers. */
function slice(from: string, to: string, label: string): string {
  const start = dialog.indexOf(from);
  const end = dialog.indexOf(to, start + 1);
  if (start < 0 || end < 0) throw new Error(`could not locate the ${label} in UpdateProjectDialog.tsx`);
  return dialog.slice(start, end);
}
const loadPreviewSlice = slice('const loadPreview = () => {', 'useEffect(', 'loadPreview body');
const effectSlice = slice('useEffect(() => {', 'const head =', 'open-reset effect');
const submitSlice = slice('const submit = async () => {', '<Modal', 'submit body');

const count = (source: string, needle: string) => source.split(needle).length - 1;

/* ------------------------------------------------------------------------- *
 * Invariant 1 — the preview is a read, not a job
 * ------------------------------------------------------------------------- */

test('the preview is a plain typed read: one dispatch site, no job surface, no state advance', () => {
  // The preview rides the same typed dispatch entry as every command, but the
  // command itself is a domain read (core/src/domain/update.rs owns the DTO). A
  // preview that ran as a job would need a progress surface and a cancel lane the
  // dialog deliberately does not have (its header comment: "a read, not a job").
  assert.match(dialog, /void api\s*\.dispatch\(\{ type: 'updatePreview', repoId \}\)/);
  assert.equal(count(dialog, "type: 'updatePreview'"), 1, 'every preview read goes through the single dispatch site in loadPreview');
  assert.equal(count(dialog, "type: 'updateProject'"), 1, 'the preview dispatch is not the run dispatch wearing a costume');
  assert.ok(!dialog.includes('jobsStore'), 'the dialog never touches job state');
  assert.ok(!/jobStart|runJob|cancelJob/.test(dialog), 'the preview has no job lifecycle to report');
  // "Cannot advance an operation state": loadPreview writes only its own three
  // pieces of dialog state; the snapshot the preview response carries is dropped,
  // because applying it would let a background read mutate the shell.
  assert.match(loadPreviewSlice, /setPreview\(result\.preview\);/);
  assert.ok(!loadPreviewSlice.includes('applySnapshot'), 'a preview response must not advance the app snapshot');
  assert.ok(!loadPreviewSlice.includes("type: 'updateProject'"), 'loadPreview cannot start a run');
  assert.equal(count(dialog, 'applySnapshot('), 1, 'applySnapshot exists exactly once — on the submit result only');
  assert.match(submitSlice, /applySnapshot\(result\.snapshot\)/);
});

/* ------------------------------------------------------------------------- *
 * Invariant 2 — a stale preview cannot authorize an action
 * ------------------------------------------------------------------------- */

test('a superseded preview answer is dropped by the epoch guard before it can reach dialog state', () => {
  // The epoch is bumped synchronously before the dispatch, so two in-flight
  // answers can be told apart; every continuation checks it first.
  assert.match(loadPreviewSlice, /const attempt = epoch\.current \+ 1;\s*epoch\.current = attempt;/);
  assert.ok(
    loadPreviewSlice.indexOf('const attempt = epoch.current + 1') < loadPreviewSlice.indexOf(".dispatch({ type: 'updatePreview'"),
    'the epoch must move before the request goes out, or a fast answer could race its own bump',
  );
  const guard = 'if (epoch.current !== attempt) return;';
  assert.equal(count(loadPreviewSlice, guard), 2, 'the then-arm and the catch-arm each carry the identity guard');
  const guardIdx = loadPreviewSlice.indexOf(guard);
  assert.ok(
    guardIdx < loadPreviewSlice.indexOf('setPreview(result.preview)') &&
      guardIdx < loadPreviewSlice.indexOf('setChecked(new Set(selectableCandidateBranches(result.preview)))'),
    'a stale response may not write preview or the tick set',
  );
  assert.match(loadPreviewSlice, /\.catch\(\(failure: unknown\) => \{\s*if \(epoch\.current !== attempt\) return;/,
    'a stale failure may not write previewError either — it would disable extras for the newer read');
  assert.match(loadPreviewSlice, /\.finally\(\(\) => \{\s*if \(epoch\.current === attempt\) setLoading\(false\);/,
    'a stale answer may not end the loading state of the newer read');
  // Every re-read goes through loadPreview, hence through a bump: open, and retry.
  assert.match(effectSlice, /setPreview\(null\);/, 're-opening clears the previous preview, so a stale one cannot authorize anything');
  assert.match(effectSlice, /loadPreview\(\);/);
  assert.match(dialog, /onClick=\{loadPreview\}/, 'the retry button re-reads through the same epoch bump');
});

test('without a current preview neither extra can fire — derived from the formulas in the dialog source', () => {
  const nullPreview = derive(withState({ preview: null }));
  assert.equal(nullPreview.willStash, false, 'no preview means no answer to the stash question, not a default yes');
  assert.equal(nullPreview.doStash, false, 'a ticked stash box with no preview parks nothing');
  assert.equal(nullPreview.doClean, false, 'a ticked cleanup box with no preview deletes no branches');

  // The window the open-effect creates deliberately: preview nulled, loading not
  // yet resolved. Both answers are forced off for the whole window.
  const loading = derive(withState({ preview: previewDto({ willStash: true }), loading: true, cleanDeleted: true, stashChanges: true }));
  assert.equal(loading.extrasDisabled, true);
  assert.equal(loading.doStash, false);
  assert.equal(loading.doClean, false, 'a ticked, untouchable cleanup box must not delete branches the user cannot decline');

  const failed = derive(withState({ preview: previewDto({ willStash: true }), previewError: 'sync.update.prune_unavailable', cleanDeleted: true, stashChanges: true }));
  assert.equal(failed.extrasDisabled, true);
  assert.equal(failed.doStash, false);
  assert.equal(failed.doClean, false);

  // The happy path proves the gates above are what block, not a stuck-off constant.
  const ready = derive(withState({ preview: previewDto({ willStash: true }), cleanDeleted: true }));
  assert.equal(ready.extrasDisabled, false);
  assert.equal(ready.doStash, true);
  assert.equal(ready.doClean, true);

  // The engine will_stash=false veto outranks the user tick, and cleanup stays
  // independent of it: a clean worktree never pays for a park, while branch
  // cleanup still runs when the user asked for it.
  const nothingToPark = derive(withState({ preview: previewDto({ willStash: false }), cleanDeleted: true }));
  assert.equal(nothingToPark.doStash, false, 'willStash=false vetoes the park even with the box ticked');
  assert.equal(nothingToPark.doClean, true, 'cleanup is its own answer, not a consequence of the park');
});

test('submit sends the derived answers — the raw checkbox states never reach the payload', () => {
  assert.match(submitSlice, /if \(!repoId \|\| busy\) return;/, 'a second submit cannot race the first');
  assert.match(submitSlice, /stashChanges: doStash,/, 'the park half sends the derived answer');
  assert.match(
    submitSlice,
    /clean: doClean \? \{ type: 'allGone', except: updateExceptList\(preview, checked\) \} : \{ type: 'off' \},/,
    'the cleanup half sends off unless a current preview authorized allGone — "I did not look" cannot read as "delete everything"',
  );
  assert.ok(!dialog.includes('stashChanges: stashChanges,'), 'the raw box state must not bypass the derivation');
  assert.ok(!dialog.includes('clean: cleanDeleted'), 'the raw box state must not bypass the derivation');
});

/* ------------------------------------------------------------------------- *
 * Invariant 3 — the forcing rule (what the code really does)
 * ------------------------------------------------------------------------- */

test('the forcing rule the code really implements: staleness forces BOTH answers off; clean does NOT force stash', () => {
  // The task brief paraphrased the rule as 「clean forces doStash」. It read a
  // different feature: `clean` here deletes local branches whose remote-tracking
  // branch is gone (UpdateCleanModeDto::AllGone), not untracked files, and the
  // park never touches untracked files either — so the hazard the paraphrase
  // guards against cannot occur in this flow, and the component deliberately
  // keeps the two answers independent. What the code actually forces, per its own
  // comment block, is that `extrasDisabled` *forces the answer off* rather than
  // only greying the box. Both halves are pinned by truth table over the real
  // extracted formulas.
  const ready = previewDto({ willStash: true });
  for (const stashChanges of [false, true]) {
    for (const cleanDeleted of [false, true]) {
      const d = derive(withState({ preview: ready, stashChanges, cleanDeleted }));
      assert.equal(d.doStash, stashChanges, 'doStash keys off the user tick + engine willStash, never off cleanDeleted');
      assert.equal(d.doClean, cleanDeleted, 'doClean keys off the user tick + a present preview, never off stashChanges');
    }
  }
  // And with extras disabled, both destructives are off regardless of any tick
  // combination — the actual forcing rule.
  for (const stashChanges of [false, true]) {
    for (const cleanDeleted of [false, true]) {
      const d = derive(withState({ preview: ready, loading: true, stashChanges, cleanDeleted }));
      assert.equal(d.doStash, false);
      assert.equal(d.doClean, false);
    }
  }
  // Formula-text guard so the truth table above stays honest about the shape.
  assert.equal(dialogFormula('doStash'), 'stashChanges && willStash && !extrasDisabled');
  assert.equal(dialogFormula('doClean'), 'cleanDeleted && preview !== null && !extrasDisabled');
});

test('a refused prune keeps both extras available — only loading or a failed preview disables them', () => {
  // pruneFailed must not leak into extrasDisabled: a network-stalled prune is
  // exactly the case where the user still needs this dialog (component header).
  const pruned = derive(withState({ preview: previewDto({ willStash: true, pruneError: 'sync.update.prune_unavailable' }), cleanDeleted: true }));
  assert.equal(pruned.pruneFailed, true, 'the warning state is derived from pruneError');
  assert.equal(pruned.extrasDisabled, false);
  assert.equal(pruned.doStash, true);
  assert.equal(pruned.doClean, true);
  // The formula itself reads loading and previewError only.
  assert.equal(dialogFormula('extrasDisabled'), 'loading || previewError !== null');
  assert.equal(dialogFormula('pruneFailed'), '(preview?.pruneError ?? null) !== null');
});

/* ------------------------------------------------------------------------- *
 * Invariant 4 — protected paths are refused, not deleted; the park is tracked-only
 * ------------------------------------------------------------------------- */

test('protected and current branches are untouchable by construction: never selectable, never in the except list, kept visible with their reason', () => {
  const preview = previewDto({
    candidates: [
      candidate({ branch: 'feature/a' }),
      candidate({ branch: 'main', protectedRefused: true }),
      candidate({ branch: 'feature/keep', protectedRefused: true }),
      candidate({ branch: 'now', isCurrent: true }),
      candidate({ branch: 'feature/b' }),
    ],
  });
  // The dialog seeds its tick set from the engine's selectable set, so a protected
  // row is never silently "ticked" on the user's behalf.
  assert.deepEqual(selectableCandidateBranches(preview), ['feature/a', 'feature/b']);
  // Untouched selection = the engine's rule (delete every selectable). `except`
  // carries only names the user could have declined; a protected name in `except`
  // would erase the engine's refusal row from the report as well as the delete.
  assert.deepEqual(updateExceptList(preview, new Set<string>()), ['feature/a', 'feature/b']);
  assert.deepEqual(updateExceptList(preview, new Set(['feature/a', 'main', 'now'])), ['feature/b']);
  assert.ok(!updateExceptList(preview, new Set(['main', 'feature/keep'])).some((n) => n === 'main' || n === 'feature/keep'),
    'a protection refusal is expressed by the engine, not laundered into an except entry');
  // Refused rows stay rendered, disabled, with a reason — never hidden.
  assert.match(dialog, /candidates\.map\(\(candidate\) =>/);
  assert.match(dialog, /disabled=\{candidate\.isCurrent \|\| candidate\.protectedRefused\}/);
  assert.match(dialog, /candidate\.protectedRefused\s*\?\s*t\('sync\.updateCleanRowProtected'\)/);
});

test('a protected branch that reaches the cleanup run comes back as a skip row, never as a deletion', () => {
  const { t, calls } = makeT();
  const result = resultFixture({
    cleanup: {
      deleted: ['feature/a'],
      skipped: [skipped('main', { type: 'protected' })],
      pruned: [],
      newlyGone: [],
      pruneError: null,
    },
  });
  const report = updateReportLines(result, t);
  assert.deepEqual(report.details, [
    'sync.updateResultDeleted:{"count":1}',
    'sync.updateResultSkipped:{"count":1}',
    'sync.updateResultSkipRow:{"branch":"main","reason":"sync.update.skip_protected:{\\"defaultValue\\":\\"sync.update.skip_protected\\"}"}',
  ]);
  assert.ok(calls.some((entry) => entry.key === 'sync.updateResultSkipRow' && entry.options && String(entry.options.branch) === 'main'),
    'main is only ever named as kept');
  assert.ok(calls.every((entry) => entry.key === 'sync.updateResultDeleted' || !('count' in (entry.options ?? {})) || entry.options?.count !== undefined),
    'deleted branches are counted, never laundered into a skip');
  assert.equal(updateHasProblems(result), false, 'an honoured protection is the checkbox working, not a problem');
});

test('the Reset-vs-protected guard and the tracked-only park hold on the engine side', () => {
  // Spelled with slashes, not dots: a quoted `session.rs` is indistinguishable
  // from a namespaced key to the i18n audit (same note as updateReport.test.ts).
  const session = readCore('src', 'app/session.rs');
  // A Reset-strategy update against a protected branch is refused *before* the
  // park — refusal, not deletion, and not even a parked witness.
  assert.match(session, /self\.ensure_update_resets_nothing\(&pull, protected\)\?;/);
  assert.ok(
    session.indexOf('self.ensure_update_resets_nothing(&pull, protected)') < session.indexOf('let parked = if options.stash_changes'),
    'the reset guard must run before anything is parked',
  );
  // The park is tracked-only: `stash_push` is called with the untracked flag off,
  // and untracked paths are subtracted out of the parked-changes count, so the
  // park touches tracked work and leaves untracked files exactly where they are.
  assert.match(session, /self\.write\.stash_push\(message, false\)/);
  assert.match(session, /\.saturating_sub\(summary\.untracked\)/);
  const update = readCore('src', 'domain/update.rs');
  assert.match(update, /`stash push -u` off/);
  // The dialog renders the two counts as separate promises, and the untracked
  // note only ever says 「stays where it is」.
  assert.match(dialog, /t\('sync\.updateStashTracked', \{ count: preview\?\.localChanges \?\? 0 \}\)/);
  assert.match(dialog, /t\('sync\.updateStashUntracked', \{ count: preview\?\.untracked \?\? 0 \}\)/);
  assert.match(dialog, /t\('sync\.updateStashUntrackedNote'\)/);
});

/* ------------------------------------------------------------------------- *
 * Invariant 5 — candidate_total semantics
 * ------------------------------------------------------------------------- */

test('moreCount is the wire total minus the listed rows, clamped at zero — pinned at 0, 1, truncation and the u32 ceiling', () => {
  // The dialog's own extracted formula:
  //   preview?.truncated ? Math.max(preview.candidateTotal - candidates.length, 0) : 0
  assert.equal(dialogFormula('moreCount'), 'preview?.truncated ? Math.max(preview.candidateTotal - candidates.length, 0) : 0');
  const listed = candidates(100);

  // 0 — nothing truncated, nothing hidden, at either end.
  assert.equal(derive(withState({ preview: previewDto({ candidates: [], candidateTotal: 0, truncated: false }) })).moreCount, 0);
  assert.equal(derive(withState({ preview: previewDto({ candidates: listed, candidateTotal: 100, truncated: false }) })).moreCount, 0);
  // 1 — one branch past the cap.
  assert.equal(derive(withState({ preview: previewDto({ candidates: listed, candidateTotal: 101, truncated: true }) })).moreCount, 1);
  // The engine cap's realistic overshoot.
  assert.equal(derive(withState({ preview: previewDto({ candidates: listed, candidateTotal: 107, truncated: true }) })).moreCount, 7);
  // The clamp: a total below the listed count can only arrive from a broken
  // sender, and a negative 「and {{count}} more」 would be worse than silence.
  assert.equal(derive(withState({ preview: previewDto({ candidates: candidates(5), candidateTotal: 2, truncated: true }) })).moreCount, 0);
  // The u32 ceiling: the wire type cannot carry more than this, and JS renders
  // it exactly (well under 2^53), so the biggest possible sentence is honest.
  const U32_MAX = 4294967295;
  assert.ok(Number.isSafeInteger(U32_MAX));
  assert.equal(derive(withState({ preview: previewDto({ candidates: listed, candidateTotal: U32_MAX, truncated: true }) })).moreCount, U32_MAX - 100);
  // And zero is never printed — the line exists only for a real remainder.
  assert.match(dialog, /moreCount > 0 \?[\s\S]{0,90}t\('sync\.updateCleanMore', \{ count: moreCount \}\)/);
});

test('candidate_total travels as a u32, saturates at its ceiling, and the preview cap is 100', () => {
  const update = readCore('src', 'domain/update.rs');
  assert.match(update, /pub candidate_total: u32,/);
  assert.match(update, /u32::try_from\(self\.candidates\.len\(\)\)\.unwrap_or\(u32::MAX\)/,
    'saturating cast — a wrapping one could report a total smaller than the list it truncates');
  assert.match(update, /pub const MAX_CLEANUP_CANDIDATES: usize = 100;/);
  assert.match(update, /self\.candidates\.truncate\(MAX_CLEANUP_CANDIDATES\)/);
  assert.match(read('api', 'types.ts'), /candidateTotal: number;/, 'the UI mirror carries the count as a plain number');
});
