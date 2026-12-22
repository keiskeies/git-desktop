/**
 * Protection gate on the branch-tree rebase rows (DESIGN.md 2.12.6/2.12「不可用项
 * 禁用并给原因」, D52③, D73). The engine's start_rebase calls
 * refuse_if_head_protected BEFORE the sequencer exists (core/src/app/router.rs),
 * so a protected HEAD refuses every rebase target — the honest UI answer is the
 * row itself saying so, mirroring what CommitListPane already does for its
 * interactive-rebase row. What each assertion falsifies:
 *  - `headProtected: true` must disable the row with `log.protectedBranchHint`
 *    (regresses if the gate is dropped from rebaseCurrentOntoEntry, letting the
 *    row dispatch into a guaranteed engine refusal);
 *  - the gate must NOT fire for unprotected HEADs or from the row's OWN name
 *    (the engine guards HEAD's branch only — deleting stays name-scoped via
 *    ensure_branch_writable, rebasing is HEAD-scoped; conflating them would
 *    disable rebases the engine allows);
 *  - hint precedence: opsBlocked > detached > protected > self-target — a
 *    protected self-target row must blame protection, because switching target
 *    would hit a second dead end (regresses if the arms are reordered);
 *  - buildRemoteBranchMenu must forward headProtected to its rebase row
 *    (regresses if the remote row forgets the gate while Local rows have it);
 *  - BranchPane must derive headProtected from HEAD's name (not the row's) and
 *    pass it at every rebase call site, and the current-branch menu must NOT
 *    carry a rebase row (its only target would be HEAD's own tip — a
 *    structurally dead row, unlike a state-disabled one; see BranchPane
 *    currentMenu comment).
 * Loader dance: branchMenu.ts imports values from ContextMenu.tsx (JSX), which
 * scripts/test-loader.mjs compiles with the plain `ts` loader — register a
 * `.tsx`-capable load hook first (src/__tests__/branchMenu.test.ts precedent;
 * scripts/ is read-only).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { transformSync } from 'esbuild';
// @ts-ignore -- no @types/node; node:module's registerHooks exists at runtime.
import hooks from 'node:module';

import type { BranchDto } from '../../api/types';
import type { MenuItemEntry } from '../../components/common/ContextMenu';

type HooksBag = {
  registerHooks(hooks: {
    load(url: string, context: unknown, nextLoad: (url: string, context: unknown) => unknown): unknown;
  }): void;
};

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
      }) as { code: string };
      return { format: 'module', source: code, shortCircuit: true };
    }
    return nextLoad(url, context);
  },
});

const { buildRemoteBranchMenu, rebaseCurrentOntoEntry } = (await import('../branchMenu')) as typeof import('../branchMenu');

const branchPaneSource = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/log/BranchPane.tsx'),
  'utf8',
);

/** Identity translator: the tests pin WHICH key a row carries, not its prose. */
const t = (key: string): string => key;

const headTip = 'bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222';
const otherTip = 'cccc3333cccc3333cccc3333cccc3333cccc3333';
const remoteBranch: BranchDto = { name: 'feature', id: otherTip, isHead: false };

const base = {
  ref: otherTip,
  currentHead: 'main',
  currentHeadId: headTip,
  onSelect: () => undefined,
};

test('protected HEAD disables every rebase row with the protection hint, not silence', () => {
  const entry = rebaseCurrentOntoEntry(t, { ...base, label: 'feature', opsBlocked: false, headProtected: true }) as MenuItemEntry;
  assert.equal(entry.disabled, true);
  assert.equal(entry.hint, 'log.protectedBranchHint');
  // Unprotected HEAD keeps the row live (the gate fires from headProtected
  // alone — never from the target row's name, which is the delete/force-push
  // scope; the engine guards rebase by HEAD only).
  const live = rebaseCurrentOntoEntry(t, { ...base, label: 'feature', opsBlocked: false, headProtected: false }) as MenuItemEntry;
  assert.equal(live.disabled, false);
  // The option defaults to absent/unprotected: call sites that predate the
  // gate keep compiling and keep a live row.
  const defaulted = rebaseCurrentOntoEntry(t, { ...base, label: 'feature', opsBlocked: false }) as MenuItemEntry;
  assert.equal(defaulted.disabled, false);
});

test('hint precedence keeps opsBlocked > detached > protected > self-target', () => {
  const blocked = rebaseCurrentOntoEntry(t, { ...base, label: 'feature', opsBlocked: true, headProtected: true }) as MenuItemEntry;
  assert.equal(blocked.hint, 'conflict.blocksCommit');
  // Detached and protected are mutually exclusive by construction (no branch
  // name ⇒ protectedPatternFor answers null); if a caller ever passes both,
  // detached states the truth the user must fix first.
  const detached = rebaseCurrentOntoEntry(t, {
    ...base,
    label: 'feature',
    opsBlocked: false,
    currentHead: null,
    currentHeadId: null,
    headProtected: true,
  }) as MenuItemEntry;
  assert.equal(detached.hint, 'log.rebaseCurrentOntoDetachedHint');
  // Protected beats self-target: 「same branch」 would send the user to another
  // row that refuses just the same.
  const protectedSelf = rebaseCurrentOntoEntry(t, { ...base, label: 'main', opsBlocked: false, headProtected: true }) as MenuItemEntry;
  assert.equal(protectedSelf.hint, 'log.protectedBranchHint');
});

test('buildRemoteBranchMenu forwards headProtected to its rebase row', () => {
  const deps = (headProtected: boolean | undefined) =>
    buildRemoteBranchMenu({
      t,
      branch: remoteBranch,
      remote: 'origin',
      opsBlocked: false,
      currentHead: 'main',
      currentHeadId: headTip,
      deleteProtected: false,
      headProtected,
      onCheckoutNewLocal: () => undefined,
      onCheckoutAs: () => undefined,
      onMerge: () => undefined,
      onRebase: () => undefined,
      onCompare: () => undefined,
      onFetch: () => undefined,
      onCopyName: () => undefined,
      onShowLog: () => undefined,
      onDeleteRemote: () => undefined,
    });
  const guarded = deps(true).find((entry) => entry.type === 'item' && entry.id === 'rebase-onto-origin/feature') as MenuItemEntry;
  assert.equal(guarded.disabled, true);
  assert.equal(guarded.hint, 'log.protectedBranchHint');
  const live = deps(false).find((entry) => entry.type === 'item' && entry.id === 'rebase-onto-origin/feature') as MenuItemEntry;
  assert.equal(live.disabled, false);
});

test("BranchPane wiring: headProtected comes from HEAD's name and reaches every rebase row", () => {
  // Derived once, from the tree's HEAD name — not the row's name (rebase is
  // HEAD-scoped; delete stays row-scoped, so both must coexist).
  assert.match(branchPaneSource, /const headProtected = Boolean\(protectedFor\(branchTree\?\.head \?\? null\)\)/);
  // Every rebase call site passes it: the local row and the remote builder.
  assert.equal((branchPaneSource.match(/headProtected,/g) ?? []).length, 2);
  // The current-branch menu has no rebase row: its only target is its own tip.
  // Match the CALL form, not the bare name — the pane's WHY comment legitimately
  // explains the removal by naming the function.
  const currentMenu = branchPaneSource.slice(
    branchPaneSource.indexOf('const currentMenu'),
    branchPaneSource.indexOf('const remoteBranchMenu'),
  );
  assert.ok(!/rebaseCurrentOntoEntry\(/.test(currentMenu));
  // The engine-backed refusal ladder stays in the engine: the pane never
  // suppresses the rebase dispatch beyond the row gate (one guard, D73).
  assert.match(branchPaneSource, /type: 'startRebase', repoId, upstream: ref, newBase: null, todo: null/);
});

test('tag and remote deletion have NO undo offer, and must not gain one without engine work', () => {
  // Honesty pin for the D32 audit: the engine records undo ONLY inside
  // with_undo (core/src/app/router.rs). delete_tag runs through
  // with_trusted_session and delete_remote_branch through run_job, both by
  // stated design (a remote ref is not restorable; DESIGN 2.9.4). So the two
  // delete helpers in this pane must stay offerUndo-free — an offer wired onto
  // a lane that records nothing would silently never fire (offerUndo probes
  // undoState and finds no fresh record), which is a fake control (D32/D59).
  const deleteTag = branchPaneSource.slice(branchPaneSource.indexOf('const deleteTag'), branchPaneSource.indexOf('const deleteRemoteBranch'));
  const deleteRemote = branchPaneSource.slice(
    branchPaneSource.indexOf('const deleteRemoteBranch'),
    branchPaneSource.indexOf('const removeRemote'),
  );
  assert.ok(!deleteTag.includes('offerUndo'), 'deleteTag gained an undo offer the engine cannot back');
  assert.ok(!deleteRemote.includes('offerUndo'), 'deleteRemoteBranch gained an undo offer DESIGN 2.9.4 forbids');
  // And the local delete DOES go through the single helper that owns the offer
  // (the gap-⑥ closure stays closed): no raw deleteBranch dispatch in the pane.
  assert.ok(!branchPaneSource.includes("type: 'deleteBranch'"), 'BranchPane bypassed lib/branchOps for the delete');
  // The call form gained the ladder's third argument (the pane lends lib/branchOps
  // its translator + modal for the post-refusal force dialog). The invariant the
  // regex guards is the same as before the ladder: the pane routes the delete
  // through the helper and never hand-assembles the command.
  assert.match(
    branchPaneSource,
    /run\(async \(\) => \{[\s\S]{0,160}?await deleteLocalBranch\(repoId \?\? '', branch\.name, \{/,
  );
});
