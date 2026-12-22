/**
 * Pure builders for the branch-tree context rows of DESIGN.md 2.12.6.
 *
 * Deliberately pure — no store, no IPC, no JSX — because DESIGN.md 2.12.8
 * 「每个上下文的菜单快照（项、顺序、禁用原因）」 pins these tables in
 * src/__tests__/branchMenu.test.ts without rendering React. Row *actions*
 * arrive as closures from BranchPane, which owns dialogs, toasts and stores;
 * labels arrive pre-translated through `t`, the same shape lib/editMenu.ts and
 * lib/fetchOps.tsx use. Which rows exist, in what order, and what a disabled
 * row says about itself is decided here and nowhere else.
 */

import { item, separator, type MenuEntry } from '../components/common/ContextMenu';
import type { BranchDto, TagDto } from '../api/types';

/** The `t` of `useTranslation`, narrowed to what menus need (fetchOps.tsx:10 precedent). */
export type BranchMenuTranslator = (key: string, options?: Record<string, unknown>) => string;

export interface RebaseEntryOptions {
  /** Hex tip OID the rebase runs against; the engine parses `upstream` as an Oid (session.rs start_rebase). */
  ref: string;
  /** What the label names the target with: a local branch name, or `remote/branch` for remote rows. */
  label: string;
  opsBlocked: boolean;
  /** HEAD's branch *name* (null when detached); the engine's protected-branch guard also refuses detached HEAD rebases. */
  currentHead: string | null;
  /** Tip OID of HEAD's branch; a row whose tip equals it rebases the branch onto itself. */
  currentHeadId: string | null;
  /**
   * Whether HEAD's branch matches the protection list. Optional (defaults to
   * false) so every existing call site and the sibling snapshot test keep
   * compiling; the three branch-tree hosts all pass it. The engine's
   * start_rebase refuses a protected HEAD (refuse_if_head_protected, router.rs),
   * so with a protected current branch EVERY row's rebase entry dispatches into
   * a guaranteed refusal — 2.12/D52③ says the row must say so before the click.
   * This is the same ladder CommitListPane already puts on its interactive
   * rebase row (`rewriteHint ?? protectedHint`); rebasing is a rewrite of the
   * checked-out branch, and no target choice escapes it, so the gate is on the
   * entry, not on the target (D73).
   */
  headProtected?: boolean;
  onSelect: () => void;
}

/**
 * Rebase Current onto «label» (2.12.6: the same action on Local, current-branch
 * and Remote rows, so it is one factory wired everywhere). Self-target is
 * disabled with the same hint the Merge row uses — rebasing a branch onto
 * itself is a no-op the user should see as such. The check runs on the tip OID
 * because every caller's `ref` is an OID: a name-vs-OID comparison could never
 * match, so `label === currentHead` covers the named current branch and
 * `ref === currentHeadId` covers remote rows that point at HEAD's commit.
 */
export function rebaseCurrentOntoEntry(t: BranchMenuTranslator, o: RebaseEntryOptions): MenuEntry {
  const selfTarget = o.label === o.currentHead || (o.currentHeadId !== null && o.ref === o.currentHeadId);
  return item({
    id: `rebase-onto-${o.label}`,
    label: t('log.rebaseCurrentOnto', { ref: o.label }),
    // Hint precedence: opsBlocked (larger blast radius) wins over detached HEAD,
    // which wins over a protected HEAD, which wins over self-target — ContextMenu
    // renders at most one hint per row. Detached and protected are mutually
    // exclusive by construction (protectedPatternFor answers null without a
    // branch name), so the detached arm never hides the protected arm. The
    // protected arm beats self-target because it is the entry-wide refusal:
    // every other target would also refuse, and the user who only sees
    // 「same branch」 will try another row and hit a second dead end.
    disabled: o.opsBlocked || !o.currentHead || o.headProtected === true || selfTarget,
    hint: o.opsBlocked
      ? t('conflict.blocksCommit')
      : !o.currentHead
        ? t('log.rebaseCurrentOntoDetachedHint')
        : o.headProtected
          ? t('log.protectedBranchHint')
          : t('branch.sameBranch'),
    onSelect: o.onSelect,
  });
}

/**
 * Push All up to Here from a branch row (2.12.6 Local row). Mirrors the commit
 * row's lane exactly: open the push dialog with the row's tip as the ceiling —
 * the dialog owns remote/tags selection, and upToHere caps what moves.
 */
export function pushAllUpToHereEntry(
  t: BranchMenuTranslator,
  commitId: string,
  currentHead: string | null,
  onSelect: () => void,
): MenuEntry {
  return item({
    id: `push-up-to-here-${commitId}`,
    label: t('log.pushAllUpToHereBranch'),
    // The push dialog needs a branch ref to move; detached HEAD has none
    // (same reason the commit row passes branchTree.head as `branch`).
    disabled: !currentHead,
    hint: t('log.pushUpToHereNoHeadHint'),
    onSelect,
  });
}

export interface RemoteMenuDeps {
  t: BranchMenuTranslator;
  branch: BranchDto;
  remote: string;
  opsBlocked: boolean;
  currentHead: string | null;
  currentHeadId: string | null;
  onCheckoutNewLocal: () => void;
  onCheckoutAs: () => void;
  onMerge: () => void;
  onRebase: () => void;
  onCompare: (fullName: string) => void;
  onFetch: () => void;
  onCopyName: (fullName: string) => void;
  onShowLog: () => void;
  onDeleteRemote: () => void;
  /**
   * Whether the SHORT branch name matches the protection list — the engine
   * guards delete_remote_branch by that name (router.rs), so the row must say
   * no before the click instead of letting the engine throw (D52③).
   */
  deleteProtected: boolean;
  /**
   * Whether HEAD's branch is protected; forwarded to the rebase row, which the
   * engine refuses on a protected HEAD regardless of target (see
   * RebaseEntryOptions). Optional for the same reason there: existing callers
   * and the sibling snapshot test predate the gate.
   */
  headProtected?: boolean;
}

/**
 * Remote branch row, in the DESIGN.md 2.12.6 order verbatim:
 * Checkout (New Local)；Checkout as…；Merge into Current；Rebase Current onto；
 * Compare…；Fetch；Copy Name；Show in Log；Delete Remote Branch….
 * Separators group the row visually without moving anything.
 */
export function buildRemoteBranchMenu(d: RemoteMenuDeps): MenuEntry[] {
  // Every ref-shaped call (compare, copy) uses the remote-tracking full name;
  // the engine rev_parses it on both sides of a compare (session.rs compare).
  const fullName = `${d.remote}/${d.branch.name}`;
  return [
    item({ id: 'checkout-remote', label: d.t('context.checkoutRemote'), onSelect: d.onCheckoutNewLocal }),
    // The second checkout form: same dialog, name deliberately left empty so
    // the user renames at creation — that is the only difference from the row above.
    item({ id: 'checkout-as', label: d.t('branch.checkoutAs'), onSelect: d.onCheckoutAs }),
    separator(),
    // Merge is not a history rewrite, so (like the Local row's Merge) it carries
    // no protected-branch gate: the engine only guards rebases/force pushes.
    item({ id: 'merge', label: d.t('branch.mergeIntoCurrent'), onSelect: d.onMerge }),
    rebaseCurrentOntoEntry(d.t, {
      ref: d.branch.id,
      label: fullName,
      opsBlocked: d.opsBlocked,
      currentHead: d.currentHead,
      currentHeadId: d.currentHeadId,
      headProtected: d.headProtected,
      onSelect: d.onRebase,
    }),
    item({
      id: 'compare',
      label: d.t('compare.menuRemote'),
      // The dialog's left side is the current branch (three-dot compare runs
      // merge-base(left,right)…right), and a detached HEAD has none — the same
      // gate TitleBar's Compare section states.
      disabled: !d.currentHead,
      hint: d.t('compare.menuDetachedHint'),
      onSelect: () => d.onCompare(fullName),
    }),
    separator(),
    item({ id: 'fetch', label: d.t('shell.fetch'), onSelect: d.onFetch }),
    separator(),
    item({ id: 'copy', label: d.t('context.copyBranchName'), onSelect: () => d.onCopyName(fullName) }),
    item({ id: 'show-log', label: d.t('context.openInLog'), onSelect: d.onShowLog }),
    separator(),
    item({
      id: 'delete-remote-branch',
      label: d.t('branch.deleteRemoteBranch'),
      danger: true,
      disabled: d.deleteProtected,
      hint: d.t('log.protectedBranchHint'),
      onSelect: d.onDeleteRemote,
    }),
  ];
}

export interface TagMenuDeps {
  t: BranchMenuTranslator;
  tag: TagDto;
  opsBlocked: boolean;
  onCheckoutDetached: (tag: TagDto) => void;
  onShowLog: (tag: TagDto) => void;
  onCreateBranch: (tag: TagDto) => void;
  onPushTag: (tag: TagDto) => void;
  onDeleteTag: (tag: TagDto) => void;
  onCopyName: (tag: TagDto) => void;
}

/**
 * Tag row, in the DESIGN.md 2.12.6 order verbatim:
 * Checkout (Detached)；Show in Log；Create Branch from Tag…；Push Tag…；
 * Delete Tag…；Copy Tag Name. No separator moves a row out of that order.
 */
export function buildTagMenu(d: TagMenuDeps): MenuEntry[] {
  return [
    item({
      id: 'checkout-detached',
      label: d.t('branch.checkoutDetached'),
      // A paused rebase/merge owns HEAD's position right now; this is the same
      // guard CommitListPane puts on its Checkout Revision row (D52③: disabled
      // with the reason, never hidden).
      disabled: d.opsBlocked,
      hint: d.t('conflict.blocksCommit'),
      onSelect: () => d.onCheckoutDetached(d.tag),
    }),
    item({ id: 'show-log', label: d.t('context.openInLog'), onSelect: () => d.onShowLog(d.tag) }),
    item({ id: 'branch-from-tag', label: d.t('branch.createFromTag'), onSelect: () => d.onCreateBranch(d.tag) }),
    item({ id: 'push-tag', label: d.t('branch.pushTag'), onSelect: () => d.onPushTag(d.tag) }),
    item({ id: 'delete-tag', label: d.t('branch.deleteTag'), danger: true, onSelect: () => d.onDeleteTag(d.tag) }),
    item({ id: 'copy', label: d.t('context.copyTagName'), onSelect: () => d.onCopyName(d.tag) }),
  ];
}
