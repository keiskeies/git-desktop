/**
 * The one delete-branch gate shared by TitleBar's branch menu and BranchPane's
 * branch context menu (DESIGN.md 2.12.6, 2.12.1 「不可用项禁用并给原因」).
 *
 * Both entry points answer the same two questions — may this branch be deleted,
 * and if not, whose fault is it? — so the precedence lives here instead of being
 * spelled out twice in JSX:
 *   - HEAD comes first: the current branch can never be deleted, and that is the
 *     smaller, always-true reason even when a protection pattern also matches it.
 *   - Protection is the repo-policy reason: the row stays visible but disabled,
 *     and its hint points at Settings → Protected branches (2.10.4).
 *   - Otherwise the branch is free and no hint is attached.
 *
 * The aggregate form feeds a menu-level "Delete Branch…" row, whose disabled
 * state must mirror the rows its flyout would show: if any non-HEAD branch is
 * deletable the row stays enabled; if only protected branches remain it blames
 * protection; a list that is empty or holds only HEAD blames HEAD.
 */
export type BranchDeleteHintKey = 'branch.deleteCurrentDisabled' | 'log.protectedBranchHint';

export interface BranchDeleteGate {
  disabled: boolean;
  hintKey: BranchDeleteHintKey | null;
}

export function branchDeleteGate(branch: { isHead: boolean; protected: boolean }): BranchDeleteGate {
  if (branch.isHead) return { disabled: true, hintKey: 'branch.deleteCurrentDisabled' };
  if (branch.protected) return { disabled: true, hintKey: 'log.protectedBranchHint' };
  return { disabled: false, hintKey: null };
}

export function branchMenuDeleteGate(
  branches: readonly { isHead: boolean; name: string }[],
  isProtected: (name: string) => boolean,
): BranchDeleteGate {
  if (branches.some((branch) => !branch.isHead && !isProtected(branch.name))) {
    return { disabled: false, hintKey: null };
  }
  if (branches.some((branch) => !branch.isHead)) {
    return { disabled: true, hintKey: 'log.protectedBranchHint' };
  }
  return { disabled: true, hintKey: 'branch.deleteCurrentDisabled' };
}
