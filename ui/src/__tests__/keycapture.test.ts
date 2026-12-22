/**
 * Pins the project's defense against the "i18n text bound to mutable state"
 * hazard: every producer that hands a string to something persisted, queued,
 * or redisplayed later must hand back an i18n KEY plus a param bag — the
 * translation happens at render time, never at creation time.
 *
 * Each test therefore asserts two things: the producer's output is a
 * language-independent key/args record, and rendering it in a different
 * language yields different text while a previously rendered sentence stays
 * exactly as it was (snapshot semantics, pinned in i18n.test.ts).
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { i18n, changeLanguage } from '../i18n/index';
import {
  blockedOverflow,
  runStashApply,
  stashApplyToast,
  stashCreateBranchToast,
  stashKeptToast,
  type StashApplyApplied,
  type StashApplyBlocked,
} from '../lib/stashOps';
import { defaultStashMessage, messageDetailOf, messageKeyOf, validateRefName, validateUpstream } from '../lib/repoOps';
import { recoveryDescriptorOf } from '../lib/recoveryOps';
import { useStashStore } from '../store/stashStore';
import type { RecoveryAction, Snapshot, StashDto } from '../api/types';

/** Render a StashToast exactly the way the panels do: one spread of args. */
const render = (toast: { key: string; count: number | null; args: Record<string, string | number> }) =>
  String(toast.count === null ? i18n.t(toast.key, toast.args) : i18n.t(toast.key, { count: toast.count, ...toast.args }));

/**
 * A wire-shaped snapshot: every required `Snapshot` field, no `as never`.
 * A fixture that lies about the union is how a producer typing the full
 * `StashApplyOutcomeDto` (blocked arm included) slips past this file — the
 * toasts now take the `applied` arm, and only a real literal proves that.
 */
const snapshot = (overrides: Partial<Snapshot> = {}): Snapshot => ({
  schemaVersion: 1,
  repoId: 'repo',
  repoRoot: '/repo',
  detached: false,
  generation: 1,
  status: { added: 0, modified: 0, deleted: 0, renamed: 0, untracked: 0, conflicted: 0, total: 0 },
  changes: [],
  moduleRoots: [],
  shallow: false,
  ...overrides,
});

const applied = (overrides: Partial<StashApplyApplied> = {}): StashApplyApplied => ({
  type: 'applied',
  snapshot: snapshot(),
  kept: true,
  ...overrides,
});

const blocked = (overrides: Partial<StashApplyBlocked> = {}): StashApplyBlocked => ({
  type: 'blocked',
  paths: ['docs/a.md', 'src/b.ts'],
  pathCount: 2,
  truncated: false,
  // Same two paths as `paths`: this fixture is the leaf-occupier shape, where the
  // file to move and the file the entry carries are one and the same. Both partition
  // lists follow from that: nothing is out of names and nothing is past the window.
  blockers: {
    paths: ['docs/a.md', 'src/b.ts'],
    pathCount: 2,
    truncated: false,
    movablePaths: ['docs/a.md', 'src/b.ts'],
    stuckPaths: [],
  },
  selector: 'stash@{0}',
  ...overrides,
});

const stashEntry: StashDto = { selector: 'stash@{0}', index: 0, oid: 'abc', time: 0, message: 'WIP on main' };

/**
 * Routes Tauri invokes through `handler` (the boundary @tauri-apps/api/core
 * reads lazily per call, same seam as undo.test.ts) and restores the stores
 * `runStashApply` writes through.
 */
function withInvoke(handler: (cmd: string, args: Record<string, unknown>) => unknown, body: () => Promise<void>): Promise<void> {
  const win = globalThis as unknown as { window: Record<string, unknown> };
  win.window.__TAURI_INTERNALS__ = { invoke: (cmd: string, args?: Record<string, unknown>) => handler(cmd, args ?? {}) };
  return body().finally(() => {
    delete win.window.__TAURI_INTERNALS__;
    useStashStore.getState().reset();
  });
}

test('stashOps: apply/pop toasts persist key+params, not translated text', async () => {
  await changeLanguage('en-US');
  const clean = applied();
  const appliedToast = stashApplyToast(clean, false, 'stash@{2}');
  assert.deepEqual(appliedToast, { key: 'stash.applied', count: null, args: { selector: 'stash@{2}' } });
  assert.equal(render(appliedToast), 'Applied stash@{2}');
  const popped = stashApplyToast(clean, true, 'stash@{2}');
  assert.equal(popped.key, 'stash.popped');
  // The conflicted arms carry the engine's conflict count as `count`, so the
  // plural form resolves at render time, not at creation time.
  const conflicted = stashApplyToast(applied({ conflicts: ['a.txt', 'b.txt'] }), false, 'stash@{0}');
  assert.deepEqual(conflicted, { key: 'stash.appliedConflicts', count: 2, args: { selector: 'stash@{0}' } });
  assert.equal(render(conflicted), 'Applied stash@{0}; 2 files conflicted and the entry was kept');
  const poppedOne = stashApplyToast(applied({ conflicts: ['a.txt'] }), true, 'stash@{0}');
  assert.equal(poppedOne.count, 1);
  assert.equal(render(poppedOne), 'Pop kept stash@{0} because 1 file conflicted');

  // Snapshot semantics on the payload a caller would queue: the rendered
  // sentence is frozen, the key+args record re-renders in the new language.
  const frozenEnglish = render(conflicted);
  await changeLanguage('zh-CN');
  assert.equal(render(conflicted), '已应用 stash@{0}；2 个文件冲突，该记录已保留');
  assert.equal(frozenEnglish, 'Applied stash@{0}; 2 files conflicted and the entry was kept');
  await changeLanguage('en-US');
});

test('stashOps: create-branch toast is the same key+params contract', async () => {
  await changeLanguage('en-US');
  const clean = stashCreateBranchToast(applied({ kept: false }), 'feature/x', 'stash@{1}');
  assert.deepEqual(clean, { key: 'stash.branchCreated', count: null, args: { name: 'feature/x', selector: 'stash@{1}' } });
  assert.equal(render(clean), 'Created feature/x and applied stash@{1}');
  const conflicted = stashCreateBranchToast(applied({ conflicts: ['a', 'b'] }), 'feature/x', 'stash@{1}');
  assert.deepEqual(conflicted, { key: 'stash.branchCreatedConflicts', count: 2, args: { name: 'feature/x', selector: 'stash@{1}' } });
  assert.equal(render(conflicted), 'Created feature/x; 2 files conflicted and stash@{1} was kept');
  await changeLanguage('zh-CN');
  assert.equal(render(clean), '已创建 feature/x 并应用 stash@{1}');
  await changeLanguage('en-US');
});

test('stashOps: runStashApply routes applied to the toast lane and blocked to the dialog lane', async () => {
  // The toast-vs-dialog product decision, pinned at the producer: a refusal is
  // a `{ kind: 'blocked' }` VALUE carrying the engine arm whole — never a toast
  // key, never an exception — because the user must act on the path list and a
  // toast dismisses at exactly the actionable moment.
  await withInvoke(
    () => blocked({ pathCount: 5, truncated: true, paths: ['a.ts', 'b.ts'] }),
    async () => {
      const result = await runStashApply('repo', stashEntry, false);
      assert.equal(result.kind, 'blocked');
      if (result.kind !== 'blocked') return;
      // The engine's honesty survives the trip untouched: true total, flag,
      // cap-cut list and request-time selector all still distinguishable.
      assert.deepEqual(result.blocked, blocked({ pathCount: 5, truncated: true, paths: ['a.ts', 'b.ts'] }));
      // And nothing was refreshed — the refusal spawned no git, so every row
      // on screen is still true.
      assert.equal(useStashStore.getState().loadedFor, null);
    },
  );
  // The applied arm is the mirror image: toast out, list re-read.
  await withInvoke((cmd) => (cmd === 'repo_dispatch' ? applied({ kept: false }) : { entries: [] }), async () => {
    const result = await runStashApply('repo', stashEntry, true);
    assert.equal(result.kind, 'applied');
    if (result.kind !== 'applied') return;
    assert.deepEqual(result.toast, { key: 'stash.popped', count: null, args: { selector: 'stash@{0}' } });
    assert.equal(useStashStore.getState().loadedFor, 'repo');
  });
});

test('stashOps: blockedOverflow follows the engine cap instead of inventing a remainder', async () => {
  // Un-truncated list: zero even when the counts differ by construction —
  // the "and N more" line is claimed by `truncated`, not derived here.
  assert.equal(blockedOverflow(blocked()), 0);
  assert.equal(blockedOverflow(blocked({ paths: ['a.ts'], pathCount: 51, truncated: false })), 0);
  // Cut at the engine cap: the line names the true remainder, pathCount − list.
  assert.equal(blockedOverflow(blocked({ paths: ['a.ts'], pathCount: 51, truncated: true })), 50);
  // Guarded floor: a flag set with nothing actually cut never renders "and -1".
  assert.equal(blockedOverflow(blocked({ pathCount: 2, truncated: true })), 0);
});

test('stashOps: blocked copy is key+params in both languages, plural at render time', async () => {
  // Same contract as the toasts: the dialog holds keys and the numbers, and the
  // sentence (with its plural) resolves when it paints.
  await changeLanguage('en-US');
  assert.equal(String(i18n.t('stash.blockedApplyTitle', { selector: 'stash@{2}' })), 'Cannot apply stash@{2}');
  assert.equal(String(i18n.t('stash.blockedPopTitle', { selector: 'stash@{2}' })), 'Cannot pop stash@{2}');
  assert.equal(String(i18n.t('stash.blockedPaths', { count: 2 })), '2 files are in the way');
  assert.equal(String(i18n.t('stash.blockedPaths', { count: 1 })), '1 file is in the way');
  assert.equal(String(i18n.t('stash.blockedMorePaths', { count: 98 })), 'and 98 more files');
  assert.equal(
    String(i18n.t('stash.createBranchBlocked', { count: 1 })),
    'Nothing was created or changed; 1 untracked file is in the way',
  );
  const frozenHint = String(i18n.t('stash.blockedHint'));
  await changeLanguage('zh-CN');
  assert.equal(String(i18n.t('stash.blockedApplyTitle', { selector: 'stash@{2}' })), '无法应用 stash@{2}');
  assert.equal(String(i18n.t('stash.blockedPaths', { count: 2 })), '2 个文件阻碍应用');
  assert.equal(String(i18n.t('stash.blockedMorePaths', { count: 1 })), '另有 1 个文件');
  assert.equal(
    String(i18n.t('stash.createBranchBlocked', { count: 3 })),
    '未创建分支，也未做任何更改；3 个未跟踪文件阻碍操作',
  );
  assert.equal(String(i18n.t('stash.retry')), '重试');
  // The frozen English sentence stays exactly as it was (snapshot semantics).
  // Its wording names 「改名」 as the first exit because that button now exists; the
  // manual half stayed *outside* the app on purpose — there is no file-rename lane
  // here (only refs are renamed), so no in-app panel may be pointed at.
  assert.equal(
    frozenHint,
    'Rename moves the listed files aside for you. You can also rename or remove them yourself in your file manager, then retry. The entry stays in the list until it applies.',
  );
  assert.equal(String(i18n.t('stash.renameAction')), '改名');
  assert.equal(
    String(i18n.t('stash.blockedHint')),
    '点击「改名」即可为你移开上述文件；你也可以在文件管理器中自行重命名或删除，然后重试。在该记录成功应用前，它会一直保留在列表中。',
  );
  // The rename report's title follows the verb that ran, not the refusal that opened
  // the dialog: keeping 「无法」 over an applied entry would contradict the list below.
  assert.equal(String(i18n.t('stash.renamedDoneTitle', { selector: 'stash@{1}' })), '已应用 stash@{1}');
  assert.equal(String(i18n.t('stash.renamedDonePopTitle', { selector: 'stash@{1}' })), '已弹出 stash@{1}');
  assert.equal(String(i18n.t('stash.renamedLabel', { count: 1 })), '1 个文件已移开');
  assert.equal(String(i18n.t('stash.renamedLabel', { count: 4 })), '4 个文件已移开');
  assert.equal(String(i18n.t('stash.renameConfirmMore', { count: 42 })), '等 42 个');
  await changeLanguage('en-US');
});

test('stashOps: stashKeptToast forwards the ENGINE key and only for its code', async () => {
  await changeLanguage('en-US');
  const kept = { code: 'E_CHECKOUT_RESTORE_CONFLICT', messageKey: 'checkout.stash_kept', context: 'stash@{1}' };
  const toast = stashKeptToast(kept);
  // The key is the engine's own (the sentence names where the entry lives), and
  // the surviving selector travels as an arg, never baked into text.
  assert.deepEqual(toast, { key: 'checkout.stash_kept', count: null, args: { context: 'stash@{1}' } });
  assert.equal(render(toast!), 'Switched, but the stashed changes conflict and are still in the stash list');
  // Every other failure returns null so the caller falls back to messageKeyOf.
  assert.equal(stashKeptToast({ code: 'E_BRANCH_NOT_FOUND', messageKey: 'branch.not_found' }), null);
  assert.equal(stashKeptToast(new Error('boom')), null);
});

test('repoOps: error reporting hands out keys; the stash message is a git payload, not copy', async () => {
  await changeLanguage('en-US');
  assert.equal(messageKeyOf({ code: 'E_X', messageKey: 'branch.not_merged' }), 'branch.not_merged');
  // No messageKey: the code itself is the fallback identifier, not a translated
  // string; a bare Error/`string` becomes messageKey = String(error) under E_UNKNOWN.
  assert.equal(messageKeyOf({ code: 'E_X', messageKey: '' }), 'E_X');
  assert.equal(messageKeyOf('plain text'), 'plain text');
  assert.equal(messageDetailOf({ code: 'E_X', messageKey: 'k', context: 'the surviving detail' }), 'the surviving detail');
  assert.equal(messageDetailOf({ code: 'E_X', messageKey: 'k' }), null);

  // defaultStashMessage becomes a *git object* (the stash commit message), which
  // must stay language-invariant — a zh user's stash list must read like any other.
  const en = defaultStashMessage('main');
  assert.equal(en, 'WIP on main');
  await changeLanguage('zh-CN');
  assert.equal(defaultStashMessage('main'), en);
  assert.equal(defaultStashMessage(null), 'WIP on detached HEAD');
  await changeLanguage('en-US');

  // Validators return keys; the dialog translates at render time.
  assert.equal(validateRefName(''), 'error.refNameRequired');
  assert.equal(validateRefName('bad name'), 'error.invalidRefName');
  assert.equal(validateRefName('..'), 'error.invalidRefName');
  assert.equal(validateRefName('feature/ok.name'), null);
  assert.equal(validateUpstream('origin/main', ['origin']), null);
  assert.equal(validateUpstream('nope/main', ['origin']), 'error.upstreamUnknown');
  assert.equal(String(i18n.t('error.refNameRequired')), 'Enter a name');
  await changeLanguage('zh-CN');
  assert.equal(String(i18n.t('error.refNameRequired')), '请输入名称');
  await changeLanguage('en-US');
});

test('recoveryOps: descriptors carry engine keys + a constant guidance key, never rendered text', async () => {
  await changeLanguage('en-US');
  const meta = { actionKey: 'recovery.none', destructive: false };
  const none = recoveryDescriptorOf({ type: 'no_safe_action' }, { repoId: null }, meta);
  // Exact shape: guidance/steps keys are spread conditionally, so an absent
  // one must be absent, not undefined — the dialog gates buttons on `run`.
  assert.deepEqual(none, { actionKey: 'recovery.none', destructive: false, run: null });
  assert.equal(String(i18n.t(none.actionKey)), 'There is no safe automatic fix for this failure');
  await changeLanguage('zh-CN');
  assert.equal(String(i18n.t(none.actionKey)), '该故障没有安全的自动修复方式');
  await changeLanguage('en-US');

  const retried: RecoveryAction = { type: 'retry_same_command' };
  const retryMeta = { actionKey: 'recovery.retry_same_command', destructive: false };
  const withRetry = recoveryDescriptorOf(retried, { repoId: null, retry: async () => undefined }, retryMeta);
  // The guidance line is a UI-owned CONSTANT key, not copy chosen at creation
  // time: it re-renders with the live language every time the dialog paints.
  assert.equal(withRetry.guidanceKey, 'failure.guidance.retry');
  assert.equal(typeof withRetry.run, 'function');
  assert.equal(String(i18n.t(withRetry.guidanceKey!)), 'This runs the same operation again, unchanged.');
  const frozenGuidance = String(i18n.t(withRetry.guidanceKey!));
  await changeLanguage('zh-CN');
  assert.equal(String(i18n.t(withRetry.guidanceKey!)), '这会原样重新执行同一操作。');
  assert.equal(frozenGuidance, 'This runs the same operation again, unchanged.');
  await changeLanguage('en-US');
  // Without a retry closure the same arm degrades to the engine label with no
  // button and no guidance key at all.
  const noRetry = recoveryDescriptorOf(retried, { repoId: null }, retryMeta);
  assert.equal(noRetry.run, null);
  assert.equal('guidanceKey' in noRetry, false);

  // Actionable-but-not-here arms print manual steps as keys + params too.
  const hostKey = recoveryDescriptorOf({ type: 'review_host_key' }, { repoId: null }, meta);
  assert.deepEqual(hostKey, {
    actionKey: 'recovery.none',
    destructive: false,
    run: null,
    guidanceKey: 'failure.guidance.manualOnly',
    stepsKey: 'failure.steps.reviewHostKey',
  });
  const discard = recoveryDescriptorOf({ type: 'discard_untracked_and_retry' }, { repoId: null }, meta);
  assert.equal(discard.stepsKey, 'failure.steps.discardUntracked');
});
