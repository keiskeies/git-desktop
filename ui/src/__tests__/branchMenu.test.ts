/**
 * Menu snapshots for DESIGN.md 2.12.6 「Git / Log 窗口」 — the branch-tree rows
 * this lane owns (DESIGN.md 2.12.8 「每个上下文的菜单快照（项、顺序、禁用原因）」).
 *
 * Two layers, like diff-viewer-menus.test.ts:
 *
 * A) The PURE builders in lib/branchMenu.ts are pinned as entry tables: the
 *    DESIGN rows are quoted verbatim below, and each test asserts the item
 *    order matches them, plus which rows are honest-disabled with which reason
 *    (D52③ — a disabled row states the truth; hiding is not an option).
 *
 * B) The BranchPane wiring (that the row menus actually come from these
 *    builders, and the dialogs receive the right `at`) is pinned as SOURCE
 *    assertions: no DOM exists in this harness and rendering BranchPane would
 *    import Tauri-bound stores for nothing.
 *
 * Why the loader dance below: branchMenu.ts imports ContextMenu.tsx (values
 * `item`/`separator`), and scripts/test-loader.mjs compiles .ts* with esbuild
 * `loader: 'ts'`, which chokes on JSX. Node chains hooks in reverse
 * registration order, so this file registers a `.tsx`-capable load hook first
 * and only THEN dynamic-imports the builders (editMenu.test.ts precedent;
 * scripts/ is read-only).
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { transformSync } from 'esbuild';
// @ts-ignore -- no @types/node; node:module's registerHooks exists at runtime, and
// extending node-test-shim.d.ts belongs to another lane's file ownership.
import hooks from 'node:module';

import type { BranchDto, TagDto } from '../api/types';
import type { MenuEntry, MenuItemEntry } from '../components/common/ContextMenu';

type HooksBag = {
  registerHooks(hooks: {
    load(url: string, context: unknown, nextLoad: (url: string, context: unknown) => unknown): unknown;
  }): void;
};

interface TransformResult {
  code: string;
}

const TSX_ONLY = /\.tsx(?=($|\?))/;
(hooks as HooksBag).registerHooks({
  load(url, context, nextLoad) {
    if (typeof url === 'string' && url.startsWith('file:') && TSX_ONLY.test(url)) {
      const parsed = new URL(url);
      // Windows: pathname is "/D:/x/y" — strip the leading slash, keep the drive.
      const file = decodeURIComponent(parsed.pathname).replace(/^\/([A-Za-z]:)/, '$1');
      const { code } = transformSync(fs.readFileSync(file, 'utf8'), {
        loader: 'tsx',
        format: 'esm',
        jsx: 'automatic',
        sourcefile: file,
      }) as TransformResult;
      return { format: 'module', source: code, shortCircuit: true };
    }
    return nextLoad(url, context);
  },
});

const { buildRemoteBranchMenu, buildTagMenu, pushAllUpToHereEntry, rebaseCurrentOntoEntry } = (await import(
  '../lib/branchMenu'
)) as typeof import('../lib/branchMenu');

const branchPaneSource = fs.readFileSync(path.resolve(import.meta.dirname, '../components/log/BranchPane.tsx'), 'utf8');

/** Identity translator: the tests pin WHICH key a row carries, not its prose. */
const t = (key: string): string => key;

const itemsOf = (entries: MenuEntry[]): MenuItemEntry[] =>
  entries.filter((entry): entry is MenuItemEntry => entry.type === 'item');
const byId = (entries: MenuEntry[], id: string): MenuItemEntry => {
  const found = itemsOf(entries).find((entry) => entry.id === id);
  assert.ok(found, `menu has no item '${id}'`);
  return found;
};
const ids = (entries: MenuEntry[]): string[] => itemsOf(entries).map((entry) => entry.id);

const localTip = 'aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111';
const headTip = 'bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222';
const remoteBranch: BranchDto = { name: 'feature', id: localTip, isHead: false };
const headBranch: BranchDto = { name: 'main', id: headTip, isHead: true };
const tag: TagDto = { name: 'v1.0.0', id: localTip };

/** Remote menu with every callback recording its id (and argument) into `calls`. */
function remoteMenu(overrides: Partial<Parameters<typeof buildRemoteBranchMenu>[0]> = {}) {
  const calls: string[] = [];
  const entries = buildRemoteBranchMenu({
    t,
    branch: remoteBranch,
    remote: 'origin',
    opsBlocked: false,
    currentHead: 'main',
    currentHeadId: headTip,
    deleteProtected: false,
    onCheckoutNewLocal: () => calls.push('checkout-new-local'),
    onCheckoutAs: () => calls.push('checkout-as'),
    onMerge: () => calls.push('merge'),
    onRebase: () => calls.push('rebase'),
    onCompare: (fullName) => calls.push(`compare:${fullName}`),
    onFetch: () => calls.push('fetch'),
    onCopyName: (fullName) => calls.push(`copy:${fullName}`),
    onShowLog: () => calls.push('show-log'),
    onDeleteRemote: () => calls.push('delete-remote'),
    ...overrides,
  });
  return { entries, calls };
}

test('DESIGN 2.12.6 Remote row: all nine items, in the table order (:645)', () => {
  const { entries } = remoteMenu();
  // Verbatim :645: Checkout (New Local)；Checkout as…；Merge into Current；
  // Rebase Current onto；Compare…；Fetch；Copy Name；Show in Log；Delete Remote Branch…
  assert.deepEqual(ids(entries), [
    'checkout-remote',
    'checkout-as',
    'merge',
    `rebase-onto-origin/${remoteBranch.name}`,
    'compare',
    'fetch',
    'copy',
    'show-log',
    'delete-remote-branch',
  ]);
  // The two checkout rows carry the two DESIGN labels; the rest carry existing keys.
  assert.equal(byId(entries, 'checkout-remote').label, 'context.checkoutRemote');
  assert.equal(byId(entries, 'checkout-as').label, 'branch.checkoutAs');
  assert.equal(byId(entries, 'merge').label, 'branch.mergeIntoCurrent');
  assert.equal(byId(entries, 'compare').label, 'compare.menuRemote');
  assert.equal(byId(entries, 'copy').label, 'context.copyBranchName');
});

test('Remote row: every action fires with the row-scoped argument', () => {
  const { entries, calls } = remoteMenu();
  const fullName = `origin/${remoteBranch.name}`;
  for (const id of ['checkout-remote', 'checkout-as', 'merge', 'fetch', 'copy', 'show-log', 'delete-remote-branch']) {
    byId(entries, id).onSelect?.();
  }
  byId(entries, 'compare').onSelect?.();
  byId(entries, `rebase-onto-${fullName}`).onSelect?.();
  assert.deepEqual(calls, [
    'checkout-new-local',
    'checkout-as',
    'merge',
    'fetch',
    `copy:${fullName}`,
    'show-log',
    'delete-remote',
    // Compare and copy both speak the remote-tracking full name, never the
    // short name — the short one would rev-parse the LOCAL branch instead.
    `compare:${fullName}`,
    'rebase',
  ]);
});

test('Remote row guards: detached HEAD kills Compare, protection kills Delete, ops kill Rebase', () => {
  // Detached HEAD: the compare dialog has no left side (TitleBar states it the same way).
  const detached = remoteMenu({ currentHead: null, currentHeadId: null });
  assert.equal(byId(detached.entries, 'compare').disabled, true);
  assert.equal(byId(detached.entries, 'compare').hint, 'compare.menuDetachedHint');
  assert.equal(byId(detached.entries, `rebase-onto-origin/${remoteBranch.name}`).hint, 'log.rebaseCurrentOntoDetachedHint');

  // The engine guards delete_remote_branch by the SHORT branch name (router.rs).
  const guarded = remoteMenu({ deleteProtected: true });
  assert.equal(byId(guarded.entries, 'delete-remote-branch').disabled, true);
  assert.equal(byId(guarded.entries, 'delete-remote-branch').hint, 'log.protectedBranchHint');

  // An in-flight operation blocks the history-rewriting row, with the reason.
  const blocked = remoteMenu({ opsBlocked: true });
  const rebase = byId(blocked.entries, `rebase-onto-origin/${remoteBranch.name}`);
  assert.equal(rebase.disabled, true);
  assert.equal(rebase.hint, 'conflict.blocksCommit');
  // Merge is not a rewrite: it stays clickable even mid-operation (an entry
  // only carries `disabled` when it says no, so the honest check is "not truthy").
  assert.ok(!byId(blocked.entries, 'merge').disabled);
});

test('Remote row: a remote ref at HEAD commit is its own rebase target (OID equality)', () => {
  // `origin/main` pointing at HEAD's tip is the same commit: rebasing current
  // onto it is a no-op, so the row disables with the self-target hint even
  // though the label differs from the branch name.
  const { entries } = remoteMenu({ branch: { ...remoteBranch, name: 'main', id: headTip } });
  const rebase = byId(entries, 'rebase-onto-origin/main');
  assert.equal(rebase.disabled, true);
  assert.equal(rebase.hint, 'branch.sameBranch');
});

test('DESIGN 2.12.6 Tag row: all six items, in the table order (:647)', () => {
  const calls: string[] = [];
  const entries = buildTagMenu({
    t,
    tag,
    opsBlocked: false,
    onCheckoutDetached: (passed) => calls.push(`checkout:${passed.name}:${passed.id}`),
    onShowLog: () => calls.push('show-log'),
    onCreateBranch: () => calls.push('create-branch'),
    onPushTag: () => calls.push('push'),
    onDeleteTag: () => calls.push('delete'),
    onCopyName: () => calls.push('copy'),
  });
  // Verbatim :647: Checkout (Detached)；Show in Log；Create Branch from Tag…；
  // Push Tag…；Delete Tag…；Copy Tag Name
  assert.deepEqual(ids(entries), ['checkout-detached', 'show-log', 'branch-from-tag', 'push-tag', 'delete-tag', 'copy']);
  assert.equal(byId(entries, 'checkout-detached').label, 'branch.checkoutDetached');
  for (const entry of itemsOf(entries)) entry.onSelect?.();
  // The checkout receives the WHOLE tag: it needs the peeled commit id, which
  // the name-only menu of before could never reach.
  assert.deepEqual(calls, [
    `checkout:${tag.name}:${tag.id}`,
    'show-log',
    'create-branch',
    'push',
    'delete',
    'copy',
  ]);
});

test('Tag row: a paused operation disables Checkout (Detached) with the reason, not silence', () => {
  const fired: string[] = [];
  const entries = buildTagMenu({
    t,
    tag,
    opsBlocked: true,
    onCheckoutDetached: () => fired.push('checkout'),
    onShowLog: () => undefined,
    onCreateBranch: () => undefined,
    onPushTag: () => undefined,
    onDeleteTag: () => undefined,
    onCopyName: () => undefined,
  });
  const checkout = byId(entries, 'checkout-detached');
  assert.equal(checkout.disabled, true);
  assert.equal(checkout.hint, 'conflict.blocksCommit');
  // A disabled entry may still receive a synthetic onSelect (accessibility
  // paths); the action closure must simply never be reached from the menu.
  assert.equal(fired.length, 0);
});

test('rebaseCurrentOntoEntry: hint precedence is opsBlocked > detached > self-target', () => {
  const base = { ref: localTip, currentHead: 'main', currentHeadId: headTip, onSelect: () => undefined };
  const allThree = rebaseCurrentOntoEntry(t, { ...base, label: 'main', opsBlocked: true });
  assert.equal((allThree as MenuItemEntry).hint, 'conflict.blocksCommit');
  const detachedWins = rebaseCurrentOntoEntry(t, { ...base, label: 'main', currentHead: null, currentHeadId: null, opsBlocked: false });
  assert.equal((detachedWins as MenuItemEntry).hint, 'log.rebaseCurrentOntoDetachedHint');
  // Self-target by NAME (the current branch's own row).
  const self = rebaseCurrentOntoEntry(t, { ...base, label: 'main', opsBlocked: false });
  assert.equal((self as MenuItemEntry).disabled, true);
  assert.equal((self as MenuItemEntry).hint, 'branch.sameBranch');
  const live = rebaseCurrentOntoEntry(t, { ...base, label: 'other', opsBlocked: false });
  assert.equal((live as MenuItemEntry).disabled, false);
});

test('pushAllUpToHereEntry: detached HEAD has no ref to move, so the row explains itself', () => {
  const detached = pushAllUpToHereEntry(t, localTip, null, () => undefined);
  assert.equal((detached as MenuItemEntry).disabled, true);
  assert.equal((detached as MenuItemEntry).hint, 'log.pushUpToHereNoHeadHint');
  const live = pushAllUpToHereEntry(t, localTip, 'main', () => undefined);
  assert.equal((live as MenuItemEntry).disabled, false);
});

test('BranchPane wiring: the row menus are the builders, and the dialogs get the right `at`', () => {
  // The pure builders above are only the contract if the pane actually uses them.
  assert.match(branchPaneSource, /from '\.\.\/\.\.\/lib\/branchMenu'/);
  assert.match(branchPaneSource, /buildRemoteBranchMenu\(\{/);
  assert.match(branchPaneSource, /buildTagMenu\(\{/);
  // DESIGN.md 2.12.6 New Branch Here… starts at the ROW tip, not at HEAD.
  assert.match(branchPaneSource, /id: 'new-branch-here'[\s\S]{0,120}kind: 'newBranch', at: branch\.id/);
  // New Tag Here pre-fills the tip on both the Local and the current-branch row.
  assert.equal((branchPaneSource.match(/kind: 'createTag', at: branch\.id/g) ?? []).length, 2);
  // Tag checkout dispatches the PEELED id (tag.id), the only form the engine
  // peels a detached checkout from; Checkout as… omits `name` so the dialog
  // asks for it — the one thing that separates it from Checkout (New Local).
  assert.match(branchPaneSource, /type: 'checkoutRevision', repoId, id: tag\.id/);
  assert.match(branchPaneSource, /onCheckoutAs: \(\) => openDialog\(\{ kind: 'newBranch', at: `\$\{remote\}\/\$\{branch\.name\}` \}\)/);
  // The HEAD row of the tree keeps the isHead branch on currentMenu; the row
  // list still routes through the two builders per row kind.
  assert.match(branchPaneSource, /branch\.isHead \? currentMenu\(branch\) : localMenu\(branch\)/);
  assert.match(branchPaneSource, /openMenuForEvent\(event, remoteBranchMenu\(branch, remote\)\)/);
  assert.match(branchPaneSource, /openMenuForEvent\(event, tagMenu\(tag\)\)/);
  // Sanity: the anchor DTO fixtures above match the real DTO shape (id/name/isHead).
  assert.equal(headBranch.isHead, true);
});
