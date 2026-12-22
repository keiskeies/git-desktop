/**
 * Unit tests for the Update Project result report (DESIGN.md 2.9.7 「是否 stash 本地变更 /
 * 是否清理已删除分支」).
 *
 * The behaviour that matters is which sentence leads and which facts survive at all. Update
 * Project is the app's only command that answers three questions in one run, and the pull half
 * already had a sentence while the park and the cleanup had none — so the failure mode these tests
 * defend against is not a wrong word but a dropped one: branches deleted and nothing said.
 *
 * `lib/updateReport.tsx` is importable here (the test loader compiles JSX with esbuild's `tsx`
 * loader, `scripts/test-loader.mjs:63`), so the AntD surfaces are exercised through stubs rather
 * than by re-reading source text. Only the *cross-file* claims are guarded with fs/regex: the
 * duration citation and the row-cap derivation, which are the two places where this module can
 * drift from a file it does not import.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  UPDATE_PROBLEM_NOTICE_SECONDS,
  UPDATE_REPORT_MAX_ROWS,
  isSelectableCandidate,
  reportUpdate,
  selectableCandidateBranches,
  updateExceptList,
  updateHasProblems,
  updateReportLines,
  updateSkipReasonKey,
  type UpdateReportDeps,
} from '../updateReport';
import type {
  ApiError,
  AutoMergeDto,
  Snapshot,
  UpdateCandidateDto,
  UpdateCleanupDto,
  UpdateCleanupEntryDto,
  UpdateCleanupSkipDto,
  UpdatePreviewDto,
  UpdateResultDto,
} from '../../api/types';
import { useUiStore } from '../../store/uiStore';
import type { PullViewAction } from '../pullReport';

/** `ui/src`, the root every guarded path below is written against. */
const src = path.resolve(import.meta.dirname, '../..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');
/** One guarded assertion reads the engine's own cap, which lives at the workspace root. */
const readCore = (...parts: string[]) => fs.readFileSync(path.resolve(src, '..', '..', 'core', ...parts), 'utf8');

/** Translation stub that renders `key{params}` so each test can see which key was used. */
function makeT() {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = (key: string, options?: Record<string, unknown>) => {
    calls.push({ key, options });
    // An empty map renders as the bare sentence, which is what i18next does: extra options it does
    // not interpolate change nothing. `pullReport`'s `plain` arm carries `params: {}` — the arm
    // exists so consumers can read one shape for every verdict — and rendering it as `{}` here
    // would compare against a string no real locale can produce.
    if (!options || Object.keys(options).length === 0) return key;
    return `${key}:${JSON.stringify(options)}`;
  };
  return { t, calls };
}

function candidate(overrides: Partial<UpdateCandidateDto> & { branch: string }): UpdateCandidateDto {
  return {
    branch: overrides.branch,
    upstream: overrides.upstream ?? `origin/${overrides.branch}`,
    protectedRefused: overrides.protectedRefused ?? false,
    isCurrent: overrides.isCurrent ?? false,
  };
}

/** The shape the preview type needs where a helper only reads `candidates`. */
function preview(candidates: UpdateCandidateDto[]): UpdatePreviewDto {
  return {
    willStash: false,
    localChanges: 0,
    untracked: 0,
    candidates,
    wouldPrune: [],
    pruneError: null,
    candidateTotal: candidates.length,
    truncated: false,
  };
}

function entry(branch: string, skip: UpdateCleanupSkipDto | null): UpdateCleanupEntryDto {
  return { branch, upstream: `origin/${branch}`, skip };
}

function cleanup(overrides: Partial<UpdateCleanupDto>): UpdateCleanupDto {
  return {
    deleted: overrides.deleted ?? [],
    skipped: overrides.skipped ?? [],
    pruned: overrides.pruned ?? [],
    newlyGone: overrides.newlyGone ?? [],
    pruneError: overrides.pruneError ?? null,
  };
}

function result(overrides: Partial<UpdateResultDto>): UpdateResultDto {
  return {
    snapshot: {} as unknown as Snapshot,
    conflicts: overrides.conflicts ?? 0,
    // Default `null`, not a zero-count DTO: "the engine could not tell" and "the engine
    // merged nothing" render the same way on purpose (`lib/pullReport.tsx`), and the
    // tests that care about the difference say so in their own fixture.
    autoMerge: overrides.autoMerge ?? null,
    // Same default as `autoMerge`: a run whose summary the engine withheld is what the
    // report path sees most often, and the tests that exercise the strip say so.
    incoming: overrides.incoming ?? null,
    // `false` because a withheld merge commit is the exception: only Update Project can
    // produce it, and only when 「提交前先检查」 was ticked. The tests that pin the withheld
    // reporting say `mergePending: true` in their own fixture.
    mergePending: overrides.mergePending ?? false,
    stashed: overrides.stashed ?? false,
    stashFailed: overrides.stashFailed ?? false,
    stashError: overrides.stashError ?? null,
    restoreConflicts: overrides.restoreConflicts ?? [],
    cleanup: overrides.cleanup ?? null,
  };
}

/** An engine tally, with the list long enough to make the truncation rules visible. */
function auto(count: number, paths = Math.min(count, 3)): AutoMergeDto {
  return { count, paths: Array.from({ length: paths }, (_, i) => `f${i}.txt`), truncated: count > paths };
}

/** The engine's restore refusal, in the shape `update_restore_error` produces. */
const STASH_ERROR: ApiError = {
  code: 'E_UPDATE_RESTORE_CONFLICT',
  messageKey: 'sync.update.stash_kept',
  context: 'stash@{0}',
};

function makeDeps() {
  const t = makeT();
  const success: string[] = [];
  const warning: string[] = [];
  const withAction: { sentence: string; action: PullViewAction | null }[] = [];
  const notices: Parameters<UpdateReportDeps['notification']['warning']>[0][] = [];
  const deps: UpdateReportDeps = {
    t: t.t,
    message: {
      success: (content) => void success.push(String(content)),
      warning: (content) => void warning.push(String(content)),
      withAction: (sentence, action) => void withAction.push({ sentence: String(sentence), action }),
    },
    notification: { warning: (config) => void notices.push(config) },
  };
  return { t: t.t, calls: t.calls, deps, success, warning, withAction, notices };
}

test('a clean update with nothing else to say gets the quiet success toast', () => {
  const { deps, success, warning, notices } = makeDeps();
  const res = result({});
  reportUpdate(res, deps);
  assert.deepEqual(success, ['sync.pullDone']);
  assert.deepEqual(warning, []);
  assert.deepEqual(notices, [], 'a corner notice for nothing would train the user to ignore notices');
});

test('a cleanup that only did what it was told is a notice, not a warning toast', () => {
  const { t } = makeT();
  const report = updateReportLines(result({ cleanup: cleanup({ deleted: ['a', 'b'] }) }), t);
  // The headline stays the plain success sentence: the branches the user ticked are gone, which is
  // the checkbox working, not a problem.
  assert.equal(report.headline, 'sync.pullDone');
  assert.deepEqual(report.details, ['sync.updateResultDeleted:{"count":2}']);
  assert.equal(updateHasProblems(result({ cleanup: cleanup({ deleted: ['a', 'b'] }) })), false);
});

test('the deleted count is a sentence of its own even when nothing else happened', () => {
  const { deps, notices, success } = makeDeps();
  reportUpdate(result({ cleanup: cleanup({ deleted: ['a'] }) }), deps);
  assert.deepEqual(success, [], 'a run that destroyed branches must not vanish into a fading toast');
  assert.equal(notices.length, 1);
  assert.equal(notices[0].message, 'sync.pullDone');
  // One line stays a bare string (AntD renders it inline); more than one becomes the stacked form.
  assert.equal(notices[0].description, 'sync.updateResultDeleted:{"count":1}');
  assert.equal(notices[0].duration, 0);
});

test('conflicts outrank the success sentence but not the restore refusal', () => {
  const plain = makeT();
  const conflicted = updateReportLines(result({ conflicts: 2 }), plain.t);
  // `conflicts`, not `count`: the key names its number after what it counts, so the :388
  // sibling can put a second number in the same sentence (`lib/pullReport.tsx`).
  assert.deepEqual(conflicted, { headline: 'sync.pullConflicts:{"conflicts":2}', details: [], action: null });

  const kept = makeT();
  const both = updateReportLines(
    result({ conflicts: 2, stashed: true, stashFailed: true, stashError: STASH_ERROR }),
    kept.t,
  );
  // 「Updated, but the stashed changes could not be restored」 leads: a user who believes their
  // edits are gone stops reading before a count.
  assert.match(both.headline, /^sync\.update\.stash_kept/);
  assert.deepEqual(both.details, ['sync.pullConflicts:{"conflicts":2}']);
  assert.equal(
    kept.calls.some((c) => c.key === 'sync.pullDone'),
    false,
    'the engine sentence replaces the UI sentence, it does not follow it',
  );
});

test('a clean inbound merge leads with its tally and offers the list', () => {
  const { t, calls } = makeT();
  const report = updateReportLines(result({ autoMerge: auto(12, 3) }), t);
  // :387 replaces 「更新完成」 rather than following it — one headline per run, and the
  // count is the sentence the spec asks for. `count` is the plural driver of this key.
  assert.equal(report.headline, 'sync.pullAutoMerged:{"count":12}');
  assert.deepEqual(report.details, []);
  assert.ok(report.action, 'a tally without 「查看」 is half of :387');
  assert.equal(report.action?.label, 'sync.pullViewMerged');
  assert.deepEqual(calls[0], { key: 'sync.pullAutoMerged', options: { count: 12 } });
});

test('「查看」 opens the tally of the run that raised it, not a re-derivation', () => {
  const { t } = makeT();
  const merged = auto(12, 3);
  const report = updateReportLines(result({ autoMerge: merged }), t);
  // The DTO travels inside the dialog request, so a later repository switch cannot make
  // this toast open somebody else's list. Asserted through the store rather than a
  // callback identity: the click handler reads `useUiStore` at click time on purpose.
  report.action?.onSelect();
  const request = useUiStore.getState().dialog;
  try {
    assert.deepEqual(request, { kind: 'pullMerged', merged });
  } finally {
    useUiStore.getState().closeDialog();
  }
  assert.equal(useUiStore.getState().dialog, null, 'the helper must leave the single slot as it found it');
});

test('a conflicted merge reports both numbers as one partition', () => {
  const { t } = makeT();
  const report = updateReportLines(result({ autoMerge: auto(3), conflicts: 2 }), t);
  // :388 writes both in one breath because the engine's tally removes conflicted paths
  // from the merged set. Two sentences would read as two independent tallies.
  assert.deepEqual(report, {
    headline: 'sync.pullAutoAndConflicts:{"merged":3,"conflicts":2}',
    details: [],
    action: null,
  });
});

test('a merge left before its commit leads with its own sentence and no list button', () => {
  const { t, calls } = makeT();
  const report = updateReportLines(result({ autoMerge: auto(12, 3), mergePending: true }), t);
  // Update Project is the only surface that can produce this state (the recovery legs send a
  // neutral 「不要扣留提交」), and it is also where 「提交前先检查」 was ticked — so this is
  // exactly the run that must not be summarised as a finished merge.
  assert.equal(report.headline, 'sync.pullPending:{"count":12}');
  assert.deepEqual(report.details, []);
  assert.equal(report.action, null, 'the staged rows belong to the Change List, not to a finished-merge list');
  assert.deepEqual(calls[0], { key: 'sync.pullPending', options: { count: 12 } });
  // The number is never dropped along with the button: forty files landed and the user has to
  // know the run touched them, even though the commit is missing.
});

test('a withheld commit is unfinished work even when nothing conflicted', () => {
  const { deps, success, warning, notices } = makeDeps();
  reportUpdate(result({ autoMerge: auto(6, 3), mergePending: true }), deps);
  // A toast that fades over a 「合并进行中」 banner that does not is the pairing that makes
  // people reopen the app to check. The warning tint says "you have the next move", which is
  // literally true here — the run did what it was asked.
  assert.deepEqual(success, []);
  assert.deepEqual(warning, ['sync.pullPending:{"count":6}']);
  assert.deepEqual(notices, [], 'with no detail lines there is nothing a notice would add');
  assert.equal(updateHasProblems(result({ autoMerge: auto(6, 3), mergePending: true })), true);
});

test('a withheld commit plus cleanup facts goes to the notice that stays', () => {
  const { deps, notices, warning } = makeDeps();
  reportUpdate(result({ mergePending: true, cleanup: cleanup({ deleted: ['a'] }) }), deps);
  assert.deepEqual(warning, [], 'one event, one surface');
  assert.equal(notices.length, 1);
  // Uncounted (the engine had no commit→commit read) and unmerged at once: the headline is the
  // numberless row, not 「已自动合并 0」 and not 「更新完成」.
  assert.equal(notices[0].message, 'sync.pullPending');
  assert.equal(notices[0].description, 'sync.updateResultDeleted:{"count":1}');
  assert.equal(notices[0].duration, 0);
});

test('a merged tally under a refused restore keeps its number but loses its button', () => {
  const { t } = makeT();
  const report = updateReportLines(
    result({ autoMerge: auto(4), stashed: true, stashFailed: true, stashError: STASH_ERROR }),
    t,
  );
  assert.match(report.headline, /^sync\.update\.stash_kept/);
  assert.deepEqual(report.details, ['sync.pullAutoMerged:{"count":4}']);
  assert.equal(report.action, null, 'a link to the inbound files competes with the one action the user has');
});

test('an engine that could not count is not reported as having merged nothing', () => {
  const { t } = makeT();
  const report = updateReportLines(result({ autoMerge: null }), t);
  // `autoMerge: null` means the lane had no commit→commit read. Printing 「已自动合并 0」
  // would be a confident wrong answer, so the plain sentence stands instead.
  assert.equal(report.headline, 'sync.pullDone');
  assert.equal(report.action, null);
  // A present-but-zero tally is the other honest case: the engine looked and found none.
  const zeroed = updateReportLines(result({ autoMerge: auto(0, 0) }), makeT().t);
  assert.equal(zeroed.headline, 'sync.pullDone');
  assert.equal(zeroed.action, null);
});

test('a stash that stayed without an error object still counts as a problem', () => {
  // `stashFailed` is a flag rather than an inference from `restoreConflicts` because git can refuse
  // a pop for a non-conflict reason. The headline then has no engine sentence to borrow, so the
  // report falls through to the pull sentences — but the *colour* must still say something is wrong.
  const { t } = makeT();
  const report = updateReportLines(result({ stashed: true, stashFailed: true }), t);
  assert.equal(report.headline, 'sync.pullDone');
  assert.equal(updateHasProblems(result({ stashed: true, stashFailed: true })), true);
  const { deps, warning, success } = makeDeps();
  reportUpdate(result({ stashed: true, stashFailed: true }), deps);
  assert.deepEqual(success, [], 'a green toast would claim the work was restored');
  assert.deepEqual(warning, ['sync.pullDone']);
});

test('skipped branches report their number, then who and why, then the remainder', () => {
  const { t } = makeT();
  const skipped = [
    entry('main', { type: 'protected' }),
    entry('feature/x', { type: 'deleteFailed', reason: 'branch.not_merged' }),
    entry('HEAD-detached', { type: 'current' }),
  ];
  const report = updateReportLines(result({ cleanup: cleanup({ skipped }) }), t);
  // Each reason is itself translated with the loud fallback (`defaultValue` = the key), so an
  // engine key that loses its copy still shows as the key rather than as an empty 「已保留：」.
  assert.deepEqual(report.details, [
    'sync.updateResultSkipped:{"count":3}',
    'sync.updateResultSkipRow:{"branch":"main","reason":"sync.update.skip_protected:{\\"defaultValue\\":\\"sync.update.skip_protected\\"}"}',
    // The refusal's own key passes through: 「not fully merged」 and 「used by another worktree」
    // have different fixes, so collapsing them would be a coin flip. `branch.not_merged` is the key
    // `delete_branch` actually returns (adapters/git2.rs, minted into `DeleteFailed` at
    // app/session.rs), not a stand-in.
    'sync.updateResultSkipRow:{"branch":"feature/x","reason":"branch.not_merged:{\\"defaultValue\\":\\"branch.not_merged\\"}"}',
    'sync.updateResultSkipRow:{"branch":"HEAD-detached","reason":"sync.update.skip_current:{\\"defaultValue\\":\\"sync.update.skip_current\\"}"}',
  ]);
});

test('a skipped row with no reason prints its name rather than an invented cause', () => {
  const { t } = makeT();
  // `skip: null` is representable in the wire type (it marks a deleted row), so a reason-free row
  // can arrive; `updateResultSkipBare` exists so the line does not end in an empty 「已保留：」.
  const report = updateReportLines(result({ cleanup: cleanup({ skipped: [entry('a', null)] }) }), t);
  assert.deepEqual(report.details, [
    'sync.updateResultSkipped:{"count":1}',
    'sync.updateResultSkipBare:{"branch":"a"}',
  ]);
  assert.equal(updateSkipReasonKey(null), null);
});

test('individually-named rows stop at the cap and the remainder is counted, not dropped', () => {
  const { t, calls } = makeT();
  const skipped = Array.from({ length: UPDATE_REPORT_MAX_ROWS + 3 }, (_, i) => entry(`b${i}`, { type: 'current' }));
  const report = updateReportLines(result({ cleanup: cleanup({ skipped }) }), t);
  // count line + capped rows + one overflow line.
  assert.equal(report.details.length, UPDATE_REPORT_MAX_ROWS + 2);
  assert.match(report.details[report.details.length - 1], /^sync\.updateCleanMore:/);
  // The count goes to the overflow line, not to the total line (which already carries the full
  // number): `count: 8` twice would read as two different groups of eight.
  assert.deepEqual(calls.at(-1), { key: 'sync.updateCleanMore', options: { count: 3 } });
  assert.deepEqual(calls[1], { key: 'sync.updateResultSkipped', options: { count: 8 } });
  assert.ok(!report.details.some((line) => line.includes('"b8"')), 'rows past the cap are counted, not printed');
});

test('pruning and late eligibility each get their own line', () => {
  const { t } = makeT();
  const report = updateReportLines(
    result({ cleanup: cleanup({ deleted: ['a'], pruned: ['origin/a', 'origin/b'], newlyGone: ['c', 'd'] }) }),
    t,
  );
  assert.deepEqual(report.details, [
    'sync.updateResultDeleted:{"count":1}',
    'sync.updateResultPruned:{"count":2}',
    // Without this the summary reads "deleted 1" after a dialog that offered none, and the honest
    // reading of that is a bug.
    'sync.updateResultNewlyGone:{"names":"c, d"}',
  ]);
});

test('a prune that could not reach the network is a line inside a success report', () => {
  const { t } = makeT();
  const res = result({ cleanup: cleanup({ pruneError: 'sync.update.prune_unavailable' }) });
  const report = updateReportLines(res, t);
  // Translated through the engine key with the key as its own fallback — the loud-fallback idiom
  // that keeps an untranslated sentence visible as the key instead of a blank line.
  assert.deepEqual(report.details, [
    'sync.update.prune_unavailable:{"defaultValue":"sync.update.prune_unavailable"}',
  ]);
  // And it is a problem: the run completed, but part of the answer is missing.
  assert.equal(updateHasProblems(res), true);
  assert.equal(report.headline, 'sync.pullDone', 'the update landed, so this is never a red failure');
});

test('updateHasProblems is not "has details"', () => {
  // The distinction is the whole colour rule: a run that deleted what the user ticked has details
  // and no problem, and painting that amber would teach the user that the checkbox is dangerous.
  assert.equal(updateHasProblems(result({ cleanup: cleanup({ deleted: ['a'], pruned: ['origin/a'] }) })), false);
  assert.equal(updateHasProblems(result({ conflicts: 1 })), true);
  assert.equal(updateHasProblems(result({ stashFailed: true, stashError: STASH_ERROR })), true);
  assert.equal(updateHasProblems(result({ cleanup: cleanup({ pruneError: 'sync.update.prune_unavailable' }) })), true);
  assert.equal(updateHasProblems(result({ cleanup: cleanup({ skipped: [entry('a', { type: 'current' })] }) })), false);
});

test('only rows the user could tick reach the except list', () => {
  const p = preview([
    candidate({ branch: 'a' }),
    candidate({ branch: 'main', protectedRefused: true }),
    candidate({ branch: 'now', isCurrent: true }),
    candidate({ branch: 'b' }),
  ]);
  assert.deepEqual(selectableCandidateBranches(p), ['a', 'b']);
  assert.equal(isSelectableCandidate(candidate({ branch: 'main', protectedRefused: true })), false);
  // Unticking `b` declines one branch; the protected and current rows are absent whether the
  // caller's tick set mentions them or not, because `plan_cleanup` drops an `except` name from its
  // *skips* too — sending one would erase a row the user needs to see explained.
  assert.deepEqual(updateExceptList(p, new Set(['a'])), ['b']);
  assert.deepEqual(updateExceptList(p, ['a', 'main', 'now']), ['b']);
  assert.deepEqual(updateExceptList(p, new Set(['a', 'b'])), []);
});

test('the reason mapping covers every arm the wire type can carry', () => {
  assert.equal(updateSkipReasonKey({ type: 'protected' }), 'sync.update.skip_protected');
  assert.equal(updateSkipReasonKey({ type: 'current' }), 'sync.update.skip_current');
  assert.equal(updateSkipReasonKey({ type: 'deleteFailed', reason: 'branch.not_merged' }), 'branch.not_merged');
});

test('a problem notice never auto-dismisses, and the citation behind it still holds', () => {
  assert.equal(UPDATE_PROBLEM_NOTICE_SECONDS, 0);
  // The comment on that constant cites `lib/fetchOps.tsx`. Re-read the source so the citation
  // cannot rot into a plausible-looking line number pointing at something else.
  assert.match(read('lib', 'fetchOps.tsx'), /const PROBLEM_NOTICE_SECONDS = 0;/);
});

test('the row cap matches the panel it is modelled on, and only that panel', () => {
  assert.equal(UPDATE_REPORT_MAX_ROWS, 5);
  // `.ag-checkout-blocked-list` is the app's existing "name the rows, then admit there are others"
  // panel and the only one sized by a row count; the Update dialog's own candidate list is sized by
  // viewport instead (see the `.ag-update-candidates` block), because its rows are two lines tall.
  // Resolved as one path rather than through `read()`: a quoted `app.css` is indistinguishable from
  // a namespaced key to the i18n scanner, which is the same reason the contrast tests spell their
  // stylesheet path out (contrast-tokens.test.ts).
  const css = fs.readFileSync(path.resolve(src, 'styles/app.css'), 'utf8');
  assert.match(css, /\.ag-checkout-blocked-list \{[^}]*max-height: calc\(var\(--ag-change-row-h\) \* 5\);/);
  assert.match(css, /\.ag-update-candidates \{[^}]*max-height: 40vh;/);
  // The engine's own preview cap has to stay above the report cap, or the report would contradict a
  // list the dialog legitimately showed in full.
  assert.match(readCore('src', 'domain', 'update.rs'), /pub const MAX_CLEANUP_CANDIDATES: usize = 100;/);
});

test('the dialog routes its result through this module rather than a local toast', () => {
  // Structural guard: the pull half of this dialog used to toast `sync.pullDone` inline, and an
  // inline call would keep compiling (and passing every type check) while silently dropping the
  // cleanup and stash halves of the report.
  const dialog = read('components', 'sync', 'UpdateProjectDialog.tsx');
  // `pullMessageApi(message)` is in the asserted call because that helper is what carries the toast
  // key and the reading time: a dialog that passed the raw AntD instance would still compile and
  // still print the right words, but its summary would stack under every later pull.
  assert.match(dialog, /reportUpdate\(result, \{ t, message: pullMessageApi\(message\), notification \}\)/);
  assert.match(dialog, /onClose\(\);\s*\n\s*const restoreRefused/, 'the single dialog slot must be free before a recovery opens');
  assert.match(dialog, /refreshRepoState\(repoId, \{ stash: result\.stashed \|\| result\.stashFailed \}\)/);
});
