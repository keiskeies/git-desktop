/**
 * Contract guards for the reset confirmation copy builder (`lib/resetOps.ts`) —
 * the dialog whose whole job is to say what a hard reset destroys, because the
 * engine deliberately does not refuse one. 更正（第 90 轮）：引擎自第 90 轮起会
 * 拒绝未带 `ack` 的脏区硬重置（`hard_reset_allows_dirty_work`，见 `resetOps.ts`
 * 头注的同轮更正），本文件守的是按下 OK 之前那道点名确认——它不再是唯一防线，
 * 但它断言的每一条仍然成立。No DOM, identity `t`, the
 * `resolveByRemovalConfirm.test.ts` pattern.
 *
 * What each test defends:
 * 1. only hard names files. Soft and mixed leave the worktree alone and keep is
 *    refused by git itself when it is dirty (`.tmp/r84-resetfacts.log` R7), so an
 *    at-risk sentence on those arms would teach the user that the dialog cries
 *    wolf — and wolf-crying loss dialogs get clicked through;
 * 2. a hard reset over a snapshot that names nothing still carries the general
 *    warning (the snapshot read can lag the worktree), and the two disclosures
 *    are mutually exclusive rather than stacked;
 * 3. untracked rows are never named: `.tmp/r84-resetfacts.log` R3 measured an
 *    untracked file surviving `git reset --hard` (`?? untracked.txt` still on
 *    disk afterwards), and a dialog that overstates loss discredits the losses
 *    it names correctly;
 * 4. the named list is bounded to `DISCARD_PATHS_NAMED` and the remainder counted
 *    rather than dropped — the `editClose.test.ts` straddle fixture shape;
 * 5. both surfaces get the same body and keep their own title (the one copy
 *    distinction that is a real fact, not drift);
 * 6. the danger rule and the cancel answer survive the move into the builder.
 *
 * The final test renders the new copy through the real catalog in both shipped
 * languages — the `keycapture.test.ts` precedent — because the sentences
 * themselves are the deliverable: "say what is lost, say it cannot be recovered"
 * is only pinned if the actual English and Chinese strings are asserted.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { i18n, changeLanguage } from '../../i18n/index';
import type { ChangeDto, ChangeKind, ResetMode } from '../../api/types';
import { DISCARD_PATHS_NAMED } from '../editGuard';
import type { Translate } from '../editGuard';
import { hardResetRiskPaths, resetConfirmCopy, RESET_MODE_LABEL } from '../resetOps';

/**
 * Identity translator that also reports a language, so `joinPaths` is
 * deterministic (the editGuard.test.ts precedent): every returned string carries
 * the catalog key plus the values interpolated into it, which lets the
 * assertions below pin WHICH key and WHICH numbers each branch prints without
 * restating prose.
 */
function makeT(language = 'en-US') {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>): string => {
    calls.push({ key, options });
    const parts: string[] = [];
    if (typeof options?.path === 'string') parts.push(`path=${options.path}`);
    if (typeof options?.count === 'number') parts.push(`count=${options.count}`);
    if (typeof options?.paths === 'string') parts.push(`paths=${options.paths}`);
    if (typeof options?.mode === 'string') parts.push(`mode=${options.mode}`);
    if (typeof options?.hash === 'string') parts.push(`hash=${options.hash}`);
    return parts.length > 0 ? `${key}<${parts.join(' ')}>` : key;
  }) as Translate & { language?: string };
  t.language = language;
  return { t, calls };
}

/**
 * Every at-risk key the builder may render (the One/Many/More set). A regex
 * rather than a quoted stem string: check-i18n demands every quoted
 * namespace-prefixed literal — in comments included — exist in the catalog, and
 * this probe is deliberately a stem no catalog entry carries.
 */
const AT_RISK_KEY = /^log\.resetAtRisk/;

/** A wire-shaped change row: the builder reads `path` and `kind`; the rest is DTO shape. */
const change = (path: string, kind: ChangeKind = 'modified', stage: 'staged' | 'unstaged' = 'unstaged'): ChangeDto => ({
  path,
  kind,
  stage,
  removalAllowed: kind !== 'untracked',
});

const facts = (mode: ResetMode, changes: ChangeDto[], overrides: { surface?: 'log' | 'reflog'; hash?: string } = {}) => ({
  surface: overrides.surface ?? ('log' as const),
  mode,
  hash: overrides.hash ?? 'abc1234',
  changes,
});

const untrackedOnly = () => [change('notes.txt', 'untracked'), change('scratch.bin', 'untracked')];

test('soft, mixed and keep never name at-risk files, no matter how dirty the snapshot is', () => {
  // R7: `git reset --keep` with dirty files is refused by git itself (rc 128),
  // so keep has no before-the-fact loss to disclose; soft and mixed leave the
  // worktree alone by definition. An at-risk sentence on any of them is a lie.
  const dirty = [change('src/a.ts'), change('src/b.ts', 'added', 'staged')];
  for (const mode of ['soft', 'mixed', 'keep'] as ResetMode[]) {
    const { t, calls } = makeT();
    const copy = resetConfirmCopy(t, facts(mode, dirty));
    assert.equal(copy.content, `log.resetBody<mode=context.reset${mode[0].toUpperCase()}${mode.slice(1)}>`);
    assert.deepEqual(hardResetRiskPaths(mode, dirty), [], `${mode} must contribute no at-risk paths`);
    assert.ok(
      !calls.some((call) => AT_RISK_KEY.test(call.key)),
      `${mode} must not render an at-risk sentence`,
    );
    assert.ok(!calls.some((call) => call.key === 'log.resetHardWarn'), `${mode} must not warn about discards`);
    assert.deepEqual(copy.okButtonProps, { danger: false }, `${mode} is not styled dangerous`);
  }
});

test('hard over a clean snapshot keeps the general warning — the read can lag the worktree', () => {
  const { t, calls } = makeT();
  const copy = resetConfirmCopy(t, facts('hard', []));
  assert.equal(copy.content, 'log.resetBody<mode=context.resetHard> log.resetHardWarn');
  assert.ok(!calls.some((call) => AT_RISK_KEY.test(call.key)), 'nothing named means nothing at-risk rendered');
  assert.deepEqual(copy.okButtonProps, { danger: true }, 'hard stays the dangerous arm');
});

test('hard over an untracked-only snapshot names nothing: untracked files survive (measured R3)', () => {
  // `.tmp/r84-resetfacts.log` R3: after `git reset --hard` the scratch repo still
  // showed `?? untracked.txt` on disk — git left it alone. The excluded kind is
  // therefore `kind === 'untracked'` and nothing else; the general warning still
  // covers the lag, but the dialog must not promise the loss of a file git keeps.
  const { t, calls } = makeT();
  const copy = resetConfirmCopy(t, facts('hard', untrackedOnly()));
  assert.deepEqual(hardResetRiskPaths('hard', untrackedOnly()), []);
  assert.ok(
    !calls.some((call) => AT_RISK_KEY.test(call.key)),
    'an untracked file must never be named at risk — R3 measured it surviving a hard reset',
  );
  assert.equal(copy.content, 'log.resetBody<mode=context.resetHard> log.resetHardWarn');
});

test('hard over one dirty tracked file names that file and drops the general warning', () => {
  const { t } = makeT();
  const copy = resetConfirmCopy(t, facts('hard', [change('src/a.ts')]));
  assert.equal(copy.content, 'log.resetBody<mode=context.resetHard> log.resetAtRiskOne<path=src/a.ts>');
});

test('every tracked kind is at risk; only untracked is not', () => {
  // R1 destroyed an unstaged modification, R2 a staged new file (blob referenced
  // by no ref afterwards), R9 a staged-only modification — staged vs unstaged
  // and content shape made no difference to git's scissors, so the filter is
  // exactly `kind !== 'untracked'`.
  const rows = [
    change('a.txt', 'modified', 'unstaged'),
    change('b.txt', 'added', 'staged'),
    change('c.txt', 'deleted', 'staged'),
    change('d.txt', 'renamed', 'staged'),
    change('e.txt', 'type_changed', 'unstaged'),
    change('f.txt', 'conflict', 'unstaged'),
    change('keep.txt', 'untracked', 'unstaged'),
  ];
  assert.deepEqual(hardResetRiskPaths('hard', rows), ['a.txt', 'b.txt', 'c.txt', 'd.txt', 'e.txt', 'f.txt']);
});

test('two paths ride the counted body with the locale-joined list', () => {
  const { t, calls } = makeT();
  resetConfirmCopy(t, facts('hard', [change('src/a.ts'), change('src/b.ts')]));
  const many = calls.find((call) => call.key === 'log.resetAtRiskMany');
  assert.equal(many?.options?.count, 2, 'the count is exactly the at-risk set');
  assert.match(String(many?.options?.paths), /src\/a\.ts/);
  assert.match(String(many?.options?.paths), /src\/b\.ts/);
  assert.ok(!calls.some((call) => call.key === 'log.resetAtRiskMore'), 'nothing past the cap means no remainder');
  assert.ok(!calls.some((call) => call.key === 'log.resetHardWarn'), 'the named sentence replaces the general one, never stacks');
});

test('the straddle: exactly the cap is named, the remainder counted, nothing dropped', () => {
  // The editClose.test.ts fixture shape: a set that crosses the named-window edge
  // is the only input that proves the cut and the count both happen.
  const dirtyPaths = Array.from({ length: DISCARD_PATHS_NAMED + 2 }, (_, i) => `g${i}.txt`);
  assert.equal(dirtyPaths.length, DISCARD_PATHS_NAMED + 2, 'the fixture must straddle the named-path cap');
  const { t, calls } = makeT();
  resetConfirmCopy(t, facts('hard', dirtyPaths.map((path) => change(path))));
  const many = calls.find((call) => call.key === 'log.resetAtRiskMany');
  assert.equal(many?.options?.count, dirtyPaths.length, 'the count is the at-risk set, not the named window');
  const more = calls.find((call) => call.key === 'log.resetAtRiskMore');
  assert.deepEqual(more?.options, { count: 2 }, 'the names past the cap are counted, not dropped');
  const paths = String(many?.options?.paths);
  const named = paths.match(/\.txt/g)?.length ?? 0;
  assert.equal(named, DISCARD_PATHS_NAMED, 'exactly the cap of names is shown, no more');
  for (const path of dirtyPaths.slice(0, DISCARD_PATHS_NAMED)) {
    assert.ok(paths.includes(path), `${path} is inside the cap and must be named`);
  }
  for (const path of dirtyPaths.slice(DISCARD_PATHS_NAMED)) {
    assert.ok(!paths.includes(path), `${path} is past the cap and may not crowd the dialog`);
  }
});

test('both surfaces share the body and the answer buttons; only the title differs', () => {
  // D32 drift guard: the reflog dialog used to restate the whole confirm and had
  // already forked one string (`reflog.resetHardWarn`). Everything but the title
  // must come from one place.
  const dirty = [change('src/a.ts')];
  const logPane = resetConfirmCopy(makeT().t, facts('hard', dirty));
  const reflog = resetConfirmCopy(makeT().t, facts('hard', dirty, { surface: 'reflog' }));
  assert.equal(logPane.title, 'log.resetTitle<hash=abc1234>');
  assert.equal(reflog.title, 'reflog.resetTitle<hash=abc1234>');
  assert.equal(reflog.content, logPane.content, 'the body is one sentence set, not two copies');
  assert.equal(reflog.okText, logPane.okText);
  assert.equal(reflog.okText, 'log.resetConfirm');
  assert.equal(reflog.cancelText, 'context.cancel', 'cancel stays the app’s one safe answer');
  assert.deepEqual(reflog.okButtonProps, { danger: true });
});

test('the mode-name table is the builder’s, and stays complete', () => {
  assert.deepEqual(RESET_MODE_LABEL, {
    soft: 'context.resetSoft',
    mixed: 'context.resetMixed',
    hard: 'context.resetHard',
    keep: 'context.resetKeep',
  });
});

/**
 * The copy itself, in both shipped languages (the keycapture.test.ts precedent).
 * `t.language` is set explicitly per render so `joinPaths` does not depend on
 * the machine locale.
 */
test('the shipped copy says what is lost and that it cannot be recovered, in en and zh', async () => {
  const realT = (language: string): Translate => {
    const t = ((key: string, options?: Record<string, unknown>) => String(i18n.t(key, options))) as Translate & {
      language: string;
    };
    t.language = language;
    return t;
  };

  await changeLanguage('en-US');
  const single = resetConfirmCopy(realT('en-US'), facts('hard', [change('src/report.csv')])).content;
  assert.match(single, /src\/report\.csv/, 'en names the file');
  assert.match(single, /destroys/i, 'en says what happens to the changes');
  assert.match(single, /cannot be recovered/i, 'en says it is unrecoverable');
  const many = resetConfirmCopy(realT('en-US'), facts('hard', Array.from({ length: DISCARD_PATHS_NAMED + 2 }, (_, i) => change(`f${i}.ts`)))).content;
  assert.match(many, new RegExp(`${DISCARD_PATHS_NAMED + 2} files`), 'en counts every at-risk file, not just the named window');
  assert.match(many, /and 2 more files/, 'en counts the remainder past the cap');

  await changeLanguage('zh-CN');
  const zhSingle = resetConfirmCopy(realT('zh-CN'), facts('hard', [change('src/report.csv')])).content;
  assert.match(zhSingle, /src\/report\.csv/, 'zh names the file');
  assert.match(zhSingle, /无法恢复/, 'zh says it is unrecoverable');
  const zhMany = resetConfirmCopy(realT('zh-CN'), facts('hard', [change('a.txt'), change('b.txt'), change('c.txt')])).content;
  assert.match(zhMany, /3 个文件/, 'zh counts the at-risk set');
  assert.match(zhMany, /a\.txt、b\.txt和?c\.txt/, 'zh joins the named list with its own conjunction (、 … 和), not an English comma-and');

  await changeLanguage('en-US');
});
