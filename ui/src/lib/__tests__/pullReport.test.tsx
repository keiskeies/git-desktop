/**
 * Unit tests for the auto-merge tally lane (DESIGN.md 2.10.1 「无冲突」/「部分冲突」).
 *
 * The module under test decides one thing with four possible answers — what an inbound
 * run *says about the files* it resolved — and every one of its failure modes is a
 * sentence that is confidently wrong rather than missing: 「已自动合并 0 个文件」 printed
 * for an engine that never measured, a conflicted run whose merged half turned 「冲突 2」
 * into a number the user reads as the whole run, a 「查看」 that opens the *current*
 * snapshot's list instead of the one the toast described, a 「更新完成」 for a merge the run
 * deliberately left without its commit.
 *
 * Because of that the assertions are on the verdict as data (`kind`, `messageKey`,
 * `params`) rather than on rendered text: `pullReport` is what the recovery lane and the
 * Update Project headline consume, and a key or a param name that drifts breaks a
 * sentence in a file this test does not import. Rendering is exercised where the shape
 * *is* the product — one toast node carrying both the count and its button — through
 * `react-dom/server`, so the element a test inspects is the element the user is shown.
 *
 * The cross-file claims are guarded with fs/regex, and only those: the ten-second
 * citation, the styles the 「查看」 dialog borrows, the two spec rows, and the engine
 * invariants the 「部分冲突」 wording rests on.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

import {
  PULL_NOTICE_SECONDS,
  PULL_PROBLEM_KEY,
  PULL_TOAST_KEY,
  PullSummaryLine,
  openMergedFilesDialog,
  pullMessageApi,
  pullReport,
  pullViewAction,
  reportPull,
  unlistedMergedPaths,
  type PullReport,
  type PullToastConfig,
} from '../pullReport';
import { useUiStore } from '../../store/uiStore';
import type { AutoMergeDto } from '../../api/types';

const src = path.resolve(import.meta.dirname, '../..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');
const readCore = (...parts: string[]) => fs.readFileSync(path.resolve(src, '..', '..', 'core', ...parts), 'utf8');
/** Workspace root: the spec this lane quotes, kept next to the code that quotes it. */
const design = fs.readFileSync(path.resolve(src, '..', '..', 'DESIGN.md'), 'utf8');

function auto(count: number, paths = Math.min(count, 3), truncated = count > paths): AutoMergeDto {
  return {
    count,
    paths: Array.from({ length: paths }, (_, index) => `src/f${index}.ts`),
    truncated,
  };
}

/** Translation stub: the key is the answer, and `calls` shows what the surface asked for. */
function makeT() {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = (key: string, options?: Record<string, unknown>) => {
    // Recorded without an absent `options` key, so a test can write `[{ key: 'x' }]` for a
    // label call; `deepEqual` would otherwise distinguish it from one that carries `undefined`.
    calls.push(options ? { key, options } : { key });
    return key;
  };
  return { t, calls };
}

/** Captures every `message.open()` the lane performs, which is the whole surface. */
function makeMessage() {
  const configs: PullToastConfig[] = [];
  const api = pullMessageApi({ open: (config) => void configs.push(config) });
  return { api, configs };
}

/** Text of a rendered toast node, stripped of AntD's markup. */
function renderText(node: ReactNode): string {
  return renderToStaticMarkup(<>{node}</>);
}

/**
 * Narrows a verdict to one arm, failing the test when the lane chose a different one.
 *
 * The `assert.equal` alone does not satisfy the compiler, and the arms' distinctive fields
 * (`auto`, `merged`) are exactly what the assertions below are about — so the narrow lives in
 * one helper rather than in a cast per test, where it could outlive the claim it stands for.
 */
function arm<K extends PullReport['kind']>(verdict: PullReport, kind: K): Extract<PullReport, { kind: K }> {
  assert.equal(verdict.kind, kind);
  if (verdict.kind !== kind) throw new Error(`expected the ${kind} arm, got ${verdict.kind}`);
  // The cast is not doing the checking — the two lines above are. TypeScript cannot narrow
  // through a `kind` that is a type parameter, so the verified branch still needs restating.
  return verdict as Extract<PullReport, { kind: K }>;
}

test('a run that merged nothing and a run that was never measured get the same plain verdict', () => {
  const absent = pullReport(null, 0, false);
  assert.equal(absent.kind, 'plain');
  assert.equal(absent.messageKey, 'sync.pullDone');
  // An empty map, not `undefined`: every arm carries the pair so consumers read one shape.
  assert.deepEqual(absent.params, {});

  // `undefined` is the wire shape for "this command's DTO has no field yet" — same answer,
  // because the rule is about the *number*, not about which kind of absence produced it.
  assert.equal(pullReport(undefined, 0, false).messageKey, 'sync.pullDone');

  const zeroed = pullReport(auto(0, 0, false), 0, false);
  assert.equal(zeroed.kind, 'plain');
  assert.equal(zeroed.messageKey, 'sync.pullDone');
});

test('a clean inbound merge is the tally plus the list, and the DTO itself travels with it', () => {
  const merged = auto(12);
  const verdict = arm(pullReport(merged, 0, false), 'merged');
  assert.equal(verdict.messageKey, 'sync.pullAutoMerged');
  // `count` is not a typo for a descriptive name: i18next reads the plural from it, and this
  // is the only key in the lane with `_one`/`_other` forms.
  assert.deepEqual(verdict.params, { count: 12 });
  assert.equal(verdict.auto, merged, 'the list is the run’s own, never re-derived');
});

test('conflicts outrank merged files, and the two numbers stay in one sentence', () => {
  const both = arm(pullReport(auto(3), 2, false), 'conflicts');
  assert.equal(both.messageKey, 'sync.pullAutoAndConflicts');
  // Both numbers, named after what they count: :388 writes 「自动合并 3，冲突 2」 as one
  // partition, so a surface that rendered only `conflicts` would hide half the run.
  assert.deepEqual(both.params, { merged: 3, conflicts: 2 });
  assert.equal(both.merged, true);

  const alone = arm(pullReport(null, 2, false), 'conflicts');
  assert.equal(alone.messageKey, 'sync.pullConflicts');
  assert.deepEqual(alone.params, { conflicts: 2 });
  assert.equal(alone.merged, false);
});

test('a conflicted run never leads with a zero it did not measure', () => {
  // The engine ran and found nothing merged (a `Reset`, or a merge that conflicted on every
  // touched file). Prefixing 「自动合并 0」 would present an absence as a measurement —
  // and for `Reset` it would be a number about commits the run discarded.
  const verdict = arm(pullReport(auto(0, 0, false), 4, false), 'conflicts');
  assert.equal(verdict.messageKey, 'sync.pullConflicts');
  assert.deepEqual(verdict.params, { conflicts: 4 });
});

test('a merge left before its commit outranks the tally and never says "completed"', () => {
  // 「提交前先检查」 stops a merge between the worktree and the commit. 「已自动合并 12」 is a
  // complete-sounding sentence about an incomplete run, and 「更新完成」 would contradict the
  // 「合并进行中」 banner the same snapshot produces — so the pending arm takes its own key and
  // carries the count inside a sentence that admits the commit is missing.
  const counted = arm(pullReport(auto(12), 0, true), 'pending');
  assert.equal(counted.messageKey, 'sync.pullPending');
  // `count` so i18next resolves `_one`/`_other`; the bare key is what renders without it.
  assert.deepEqual(counted.params, { count: 12 });
  assert.equal(counted.merged, true);

  // An uncounted withheld merge (the gix read lane has no commit→commit diff) says the same
  // sentence with no number rather than a confident 0 — the rule `AutoMergeDto` exists for.
  const blind = arm(pullReport(null, 0, true), 'pending');
  assert.equal(blind.messageKey, 'sync.pullPending');
  assert.deepEqual(blind.params, {});
  assert.equal(blind.merged, false);

  // Conflicts still outrank it: that sentence names the work *and* the surface that owns it,
  // and an unmerged index is a bigger deviation from "review the staged result" than a
  // missing commit is.
  assert.equal(pullReport(auto(3), 2, true).kind, 'conflicts');
});

test('「查看」 exists only when there is a list to open', () => {
  const { t, calls } = makeT();
  assert.equal(pullViewAction(pullReport(null, 0, false), t), null);
  assert.equal(pullViewAction(pullReport(auto(2), 1, false), t), null, 'the conflict surface already lists its paths');
  // A withheld merge has files too, but they are ordinary staged rows the Change List owns and
  // can unstage; the 「查看」 dialog is titled as a record of a *finished* merge.
  assert.equal(pullViewAction(pullReport(auto(5), 0, true), t), null, 'a pending merge is not a finished one');

  const action = pullViewAction(pullReport(auto(2), 0, false), t);
  assert.ok(action);
  assert.equal(action.label, 'sync.pullViewMerged');
  // Translated at open time rather than at report time, and once: no call would mean the
  // button is labelled with a key, a second would mean the label is re-derived per render.
  assert.deepEqual(calls, [{ key: 'sync.pullViewMerged' }]);
});

test('「查看」 opens the tally of the run that raised it, even after the slot holds something else', () => {
  const { t } = makeT();
  const first = auto(7);
  const action = pullViewAction(pullReport(first, 0, false), t);
  useUiStore.getState().openDialog({ kind: 'stash' });
  try {
    action?.onSelect();
    assert.deepEqual(useUiStore.getState().dialog, { kind: 'pullMerged', merged: first });
  } finally {
    useUiStore.getState().closeDialog();
  }
  // The store is read at click time, so the handler holds no snapshot of the world.
  openMergedFilesDialog(auto(1, 1, false));
  assert.equal(useUiStore.getState().dialog?.kind, 'pullMerged');
  useUiStore.getState().closeDialog();
  assert.equal(useUiStore.getState().dialog, null);
});

test('the remainder of a truncated list is counted from the two quantities the dialog shows', () => {
  assert.equal(unlistedMergedPaths(auto(12)), 9);
  assert.equal(unlistedMergedPaths(auto(3)), 0);
  assert.equal(unlistedMergedPaths(auto(100, 100)), 0);
  // An engine that capped the *count* as well as the list would otherwise make the dialog
  // print a negative number of missing files — a wrongness no reader can spot.
  assert.equal(unlistedMergedPaths({ count: 2, paths: ['a', 'b', 'c'], truncated: false }), 0);
});

test('one pull, one toast: each event class keeps its own slot', () => {
  const { api, configs } = makeMessage();
  api.success('a');
  api.withAction('b', { label: 'V', onSelect: () => {} });
  api.warning('c');
  assert.equal(configs.length, 3, 'every call reaches the surface exactly once');
  assert.equal(configs[0].key, PULL_TOAST_KEY);
  assert.equal(configs[1].key, PULL_TOAST_KEY, 'a second summary replaces the first, it does not stack');
  assert.equal(configs[2].key, PULL_PROBLEM_KEY);
  assert.notEqual(PULL_TOAST_KEY, PULL_PROBLEM_KEY, 'a refusal may not erase a summary, nor a summary a refusal');
  assert.deepEqual([configs[0].type, configs[1].type], ['success', 'success']);
  assert.equal(configs[2].type, 'warning');
});

test('the merged-files toast carries its own reading time; the others inherit the default', () => {
  const { api, configs } = makeMessage();
  api.withAction('b', null);
  api.success('a');
  api.warning('c');
  assert.equal(configs[0].duration, PULL_NOTICE_SECONDS, 'a toast with a button is timed for reading *and* clicking');
  // No button, so nothing to time: every other toast in the app (`openEditor`, `externalRoles`,
  // `conflictOps`) leaves a button-less message at AntD's default, and the conflicted state it
  // describes persists in the Change List, which does not fade.
  assert.equal(configs[1].duration, undefined);
  assert.equal(configs[2].duration, undefined);
});

test('the citation behind the reading time still reads ten seconds', () => {
  // `PULL_NOTICE_SECONDS` is not an independent opinion: it is `ACTION_NOTICE_SECONDS` from
  // the two notices that already offer a button. Parsing the number, instead of re-stating it,
  // means changing the cited figure fails this test rather than silently forking the timing.
  const cited = read('lib', 'openEditor.tsx').match(/const ACTION_NOTICE_SECONDS = (\d+);/);
  assert.ok(cited, 'the citation this constant is derived from was renamed or deleted');
  assert.equal(PULL_NOTICE_SECONDS, Number(cited?.[1]));
  assert.match(read('lib', 'externalRoles.tsx'), /const ACTION_NOTICE_SECONDS = \d+;/);
});

test('the count and its button arrive as one toast node', () => {
  const { api, configs } = makeMessage();
  const opened: AutoMergeDto[] = [];
  api.withAction('12 files', { label: 'View', onSelect: () => opened.push(auto(0, 0, false)) });
  const html = renderText(configs[0].content);
  // Two `message.*` calls would be two toasts, one of them a bare button: :387 pairs the
  // sentence with [查看], so the pairing has to survive into the node.
  assert.match(html, /12 files/);
  assert.match(html, /ant-btn-link/);
  assert.match(html, /View/);
  assert.equal(opened.length, 0, 'rendering must not fire the action');

  // Without an action the node is the sentence alone — no empty link, no stray separator.
  const second = makeMessage();
  second.api.withAction('plain', null);
  assert.equal(renderText(second.configs[0].content), 'plain');
});

test('the standalone line component renders its action only when handed one', () => {
  const onSelect = () => {};
  assert.equal(renderToStaticMarkup(<PullSummaryLine item={{ sentence: 'S', action: null }} />), 'S');
  const withAction = renderToStaticMarkup(
    <PullSummaryLine item={{ sentence: 'S', action: { label: 'V', onSelect } }} />,
  );
  assert.match(withAction, /^S<button[^>]*ant-btn-sm[^>]*>/, 'link button, small — the pairing the notices use');
  assert.match(withAction, /<span>V<\/span>/);
});

test('reportPull prints the conflicted and merged verdicts and stays silent for "nothing"', () => {
  const conflicts = makeMessage();
  reportPull(null, 2, false, { t: makeT().t, message: conflicts.api });
  assert.equal(conflicts.configs.length, 1);
  assert.equal(conflicts.configs[0].type, 'warning');
  assert.equal(renderText(conflicts.configs[0].content), 'sync.pullConflicts');

  const merged = makeMessage();
  reportPull(auto(4), 0, false, { t: makeT().t, message: merged.api });
  assert.equal(merged.configs.length, 1);
  assert.equal(merged.configs[0].type, 'success');
  assert.equal(merged.configs[0].duration, PULL_NOTICE_SECONDS);
  assert.match(renderText(merged.configs[0].content), /ant-btn-link/);

  // A withheld merge is the amber arm without a button: the tint is this lane's "you have the
  // next move", not a verdict on a run that did exactly what it was asked. It lands in the
  // problem slot so an unrelated success toast cannot erase the one sentence telling the user
  // the repository is still mid-merge.
  const pending = makeMessage();
  reportPull(auto(9), 0, true, { t: makeT().t, message: pending.api });
  assert.equal(pending.configs.length, 1);
  assert.equal(pending.configs[0].type, 'warning');
  assert.equal(pending.configs[0].key, PULL_PROBLEM_KEY);
  assert.equal(pending.configs[0].duration, undefined, 'no button, so nothing to time');
  assert.equal(renderText(pending.configs[0].content), 'sync.pullPending');

  // The module never says the *generic* success sentence: the recovery legs
  // (`PushDialog`'s 「更新并推送」, FailureDialog's 「拉取后重试」) continue into another
  // command that reports itself, and a 「更新完成」 on the way through is a second toast.
  for (const empty of [null, auto(0, 0, false)]) {
    const quiet = makeMessage();
    reportPull(empty, 0, false, { t: makeT().t, message: quiet.api });
    assert.deepEqual(quiet.configs, [], 'nothing to report means no toast at all');
  }
});

test('the surface choice still matches the spec line it quotes', () => {
  // :387 opens with 「不弹窗」 — a Toast, not a modal or a corner notification. Pinning the row
  // rather than trusting the comment means a spec change re-opens the decision instead of
  // leaving a toast that quietly contradicts the table. (The same row's 「更新后在 Log 顶部
  // 显示 incoming 摘要」 half is a different surface and deliberately not asserted here.)
  assert.match(design, /无冲突 \| 不弹窗；Toast「已自动合并 N 个文件」\+ \[查看\]/);
  // :388's wording is the reason the two numbers share one key: one breath, not two sentences.
  assert.match(design, /部分冲突 \| 只对冲突文件提示；其余文件已完成自动合并，统计「自动合并 3，冲突 2」/);
});

test('the partition :388 words itself around is still the engine\'s, not a UI-side guess', () => {
  const sync = readCore('src', 'domain', 'sync.rs');
  // The engine removes conflicted paths from the merged set, which is what lets the sentence
  // read as "touched N, of which M are yours". If that subtraction ever changes, 「自动合并 3，
  // 冲突 2」 stops being a partition and both numbers need re-wording.
  assert.match(sync, /a_conflicted_file_is_never_also_counted_as_merged/);
  assert.match(sync, /if inputs\.strategy == PullStrategy::Reset \{/);
  assert.match(sync, /return MergeTally::NOTHING;/);
  // The list is capped engine-side while the count stays exact — the invariant behind
  // `unlistedMergedPaths`, and the reason the 「查看」 dialog prints the whole list it got.
  assert.match(sync, /pub const MAX_AUTO_MERGED_PATHS: usize = 100;/);
});

test('every pull surface still routes through this module', () => {
  // These three call sites are the whole reason the verdict is a key rather than a string.
  // An inline `message.success(t('sync.pullDone'))` compiles, passes type-check and drops the
  // merged half of the run — the failure this lane was extracted to prevent.
  const push = read('components', 'sync', 'PushDialog.tsx');
  assert.match(
    push,
    /reportPull\(pull\.autoMerge, pull\.conflicts, pull\.mergePending, \{ t, message: pullMessageApi\(message\) \}\)/,
  );
  const update = read('components', 'sync', 'UpdateProjectDialog.tsx');
  assert.match(update, /reportUpdate\(result, \{ t, message: pullMessageApi\(message\), notification \}\)/);
  const recovery = read('lib', 'recoveryOps.ts');
  assert.match(recovery, /pullReport\(result\.autoMerge, result\.conflicts, result\.mergePending\)/);
  assert.match(recovery, /messageKey: verdict\.messageKey/, 'the notice arm forwards the key, not a re-worded string');
  // The headline of the Update Project notice is the pull verdict too, so the pending flag has
  // to reach it through `pullReport` — a dialog that read `result.conflicts` on its own would
  // be a second place to decide what a run means.
  assert.match(
    read('lib', 'updateReport.tsx'),
    /pullReport\(result\.autoMerge, result\.conflicts, result\.mergePending\)/,
  );
});

test('the pull lanes splice the hooks option on every strategy with a hook surface, withheld commits included', () => {
  // Two halves of one decision, in the two files that implement it. Refusing the pair in
  // `validate` is still rejected because the router resolves the global `git.runHooks` setting
  // into the same field before validation runs — so `Some(false)` also means "this user has
  // hooks off in settings", and an error would be a settings page blocking an update. What
  // this round changed is the argv: the pull lanes answer with the write lane's
  // `domain::argv::DISABLE_HOOKS_OPTION` on both hooked arms, and `--no-commit` no longer
  // cancels the answer — `pull --ff --no-commit` on an ff-able branch does not stop, it
  // fast-forwards and fires `post-merge` (`.tmp/pullhooks-1212/out4.log` T1), which the
  // option silences (T2), while the divergent shape fires nothing on both legs (T3 ≡ T4).
  const sync = readCore('src', 'domain', 'sync.rs');
  assert.match(sync, /fn withheld_commit_keeps_every_hook_answer_expressible/);
  assert.equal(
    /if self\.no_commit && self\.run_hooks == Some\(false\)/.test(sync),
    false,
    'validate must not refuse the pair: it cannot tell an explicit tick from the global setting',
  );
  // The adapter resolves the carried answer through the policy cell and hands it to the
  // domain's argv builder; the builder is the splice site, before the verb — `-c` is a
  // git-level option and after the subcommand git answers rc 129 `unknown switch 'c'`
  // (`.tmp/pullhooks-1212/out.log` P8).
  const cli = readCore('src', 'adapters', 'cli.rs');
  assert.match(cli, /HookPolicy::resolve\(\s*self\.hooks\.as_ref\(\),\s*options\.run_hooks/);
  assert.match(cli, /crate::domain::sync::pull_args\(/);
  assert.match(sync, /crate::domain::argv::DISABLE_HOOKS_OPTION/);
  // Reset stays outside the splice on both levels: fetch + `reset --hard` fires only the
  // plumbing pair the option does not silence (`domain::hooks`' `HOOK_EXEMPT_VERBS`), so the
  // leg returns before any answer is carried.
  assert.match(cli, /return self\.pull_reset\(remote, branch\);/);
  assert.match(sync, /if matches!\(options\.strategy, PullStrategy::Reset\) \{\s*return Vec::new\(\);/);
  // And the two retired spellings stay retired. The flag was a different question, not a
  // weaker switch: it left `post-merge` firing on a divergent merge pull (P2), silenced
  // nothing on a fast-forward (P7) or squash pull (S1 against S2), and was inert on the
  // rebase arm's eleven-marker roster (P4 ≡ P5). The drop rule was inert where it was
  // written and wrong where it was not (T1 against T2, T3 ≡ T4). A re-issued flag or a
  // re-issued drop would make one switch mean two things again — 「我明明关了 hooks」.
  for (const source of [cli, sync]) {
    assert.equal(/"--no-verify"/.test(source), false, 'the pull lanes speak the option, never the flag');
    assert.equal(/&&\s*!options\.no_commit/.test(source), false, 'the withheld-commit drop must not come back');
  }
});

test('the 「查看」 dialog still borrows the one path-list panel that is sized by row count', () => {
  // `PullMergedDialog` reuses Smart Checkout's list instead of adding a near-identical block.
  // Deleting the CSS would not fail a type check, it would silently unstyle the dialog — so
  // the reuse is asserted where the row-cap constant of the sibling report already is.
  const css = fs.readFileSync(path.resolve(src, 'styles', 'app.css'), 'utf8');
  assert.match(css, /\.ag-checkout-blocked-list \{/);
  assert.match(css, /\.ag-checkout-blocked-more \{/);
  const dialog = read('components', 'sync', 'PullMergedDialog.tsx');
  assert.match(dialog, /className="ag-checkout-blocked-list"/);
  assert.match(dialog, /className="ag-checkout-blocked-more"/);
});

test('the plural driver is used by exactly the one key that has plural forms', () => {
  // i18next picks `_one`/`_other` from a param named `count`. A sibling key that adopts
  // `{{count}}` would start resolving against forms it does not have, so the copy catalog and
  // the producer have to be pinned together (see the note in `lib/pullReport.tsx`).
  const locale = read('i18n', 'locales', 'sync.ts');
  // Nine locale blocks since the locale sweep; every assertion below runs per
  // block, so the plural shape is checked against each language's CLDR
  // categories rather than a two-locale magic number. zh-TW, ja and ko have a
  // single plural form (`_other` only); ru adds `_few`/`_many`; the rest pair
  // `_one` with `_other`.
  const blocks = locale.split(/^export const sync_(\w+) = \{/m).slice(1);
  assert.equal(blocks.length / 2, 9, 'one block per locale');
  const formsOf = (name: string) => (
    name === 'ruRU' ? ['few', 'many', 'one', 'other']
      : name === 'zhTW' || name === 'jaJP' || name === 'koKR' ? ['other']
        : ['one', 'other']);
  // Each locale states its own completion headline; the positive/negative copy
  // checks read it per locale instead of an en+zh disjunction.
  const completedOf: Record<string, RegExp> = {
    en: /Update completed/, zh: /更新完成/, zhTW: /更新完成/, jaJP: /完了/, koKR: /완료/,
    deDE: /abgeschlossen/, frFR: /terminée/, esES: /completad|termin[óo]/, ruRU: /завершено/,
  };
  for (let i = 0; i < blocks.length; i += 2) {
    const name = blocks[i];
    const completed = completedOf[name];
    assert.ok(completed, `no completion headline registered for ${name}`);
    const block = blocks[i + 1];
    const lines = (needle: string) => block.split('\n').filter((line) => line.includes(needle));
    for (const stem of ['pullAutoMerged', 'pullPending']) {
      const forms = lines(`${stem}_`)
        .map((line) => line.match(new RegExp(`^\\s+${stem}_(\\w+):`))?.[1])
        .filter((form): form is string => form !== undefined)
        .sort();
      assert.deepEqual(forms, formsOf(name), `${name}: ${stem} plural forms must match the language's CLDR categories`);
      for (const form of forms) {
        for (const line of lines(`${stem}_${form}:`)) {
          assert.match(line, /\{\{count\}\}/, `${name}: ${stem}_${form} must interpolate count`);
        }
      }
    }
    for (const key of ['pullConflicts:', 'pullAutoAndConflicts:']) {
      const rows = lines(key);
      assert.equal(rows.length, 1, `${name}: ${key} appears once per locale`);
      for (const row of rows) {
        assert.equal(row.includes('{{count}}'), false, `${name}: ${key} has no plural forms; count would be read as a driver`);
      }
    }
    for (const row of lines('pullAutoAndConflicts:')) {
      assert.match(row, /\{\{merged\}\}/);
      assert.match(row, /\{\{conflicts\}\}/);
    }
    // The withheld-merge key is the second one in the lane that needs both
    // shapes, and for a different reason than `pullAutoMerged`: that one
    // pluralises a number it always has, this one has to render *without* a
    // number when the engine could not measure. Without the bare key,
    // i18next's `_other` fallback would print the count sentence with
    // nothing in front of it — the lying zero, spelled with a hole instead
    // of a 0. (The per-stem form loop above already pins every plural form
    // this language's categories need and requires `{{count}}` in each.)
    const pendingBare = lines('pullPending:');
    assert.equal(pendingBare.length, 1, `${name}: one numberless row per locale`);
    for (const row of pendingBare) {
      assert.equal(row.includes('{{count}}'), false, `${name}: the bare row is what renders when there is no count`);
    }
    // A conflicted run and a clean one open the same way, so the difference a
    // user sees is the numbers — which is only true if both sentences claim
    // the same thing first. The pending rows are excluded on purpose: a merge
    // left before its commit is the one inbound outcome that did *not*
    // complete, and the locale's completion headline beside a merge-in-progress
    // banner is the misreport this lane exists to remove.
    for (const row of [...lines('pullConflicts:'), ...lines('pullAutoAndConflicts:'), ...lines('pullAutoMerged_'), ...lines('pullDone:')]) {
      assert.match(row, completed, `${name}: completed-lane copy must carry the locale's completion headline`);
    }
    for (const row of [...lines('pullPending_'), ...pendingBare]) {
      assert.equal(completed.test(row), false, `${name}: a withheld commit may not claim completion`);
    }
  }
});
