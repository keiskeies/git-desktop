import { api } from '../api/commands';
import type {
  BlockCountsDto,
  CheckoutBlockedDto,
  CheckoutRenamedDto,
  CheckoutRenameBlockersDto,
} from '../api/types';
import { useAppStore } from '../store/appStore';
import { useUiStore } from '../store/uiStore';
import { blockedOverflow } from './stashOps';
import { DISCARD_PATHS_NAMED, joinPaths, localeOf, type Translate } from './editGuard';
import { refreshRepoState } from './repoOps';

/**
 * Smart checkout (DESIGN.md 2.10.4): switch, or hand the blocking list to the
 * user instead of letting git overwrite local work. A refusal is a value, so a
 * caller never mistakes "the user declined" for a failure, and no mutation
 * command runs after the pre-check already said no (2.10.4 预检失败不发命令).
 */
export type CheckoutStrategy = 'stash' | 'discard' | 'unstage';

export type SmartCheckoutResult =
  | { kind: 'switched'; restoreConflicts: string[] }
  | { kind: 'blocked' };

/**
 * Toast copy for a switch that succeeded. A restore that came back in
 * conflict is still a successful switch - HEAD moved and the shell has to move
 * with it - but it must never be announced as a clean restore, so the choice
 * lives here rather than being re-derived at every call site. Only the stash
 * lane parks work, so the plain pre-check path always reports an empty list.
 */
export function checkoutToastKey(outcome: { restoreConflicts: string[] }): {
  key: string;
  count: number | null;
} {
  const count = outcome.restoreConflicts.length;
  return count > 0
    ? { key: 'checkout.blocked.restoredConflicts', count }
    : { key: 'branch.checkedOut', count: null };
}

export async function runSmartCheckout(
  repoId: string,
  name: string,
): Promise<SmartCheckoutResult> {
  // DESIGN.md 4.2 「切换分支时能取消正在跑的 status」: fire before the checkout
  // invoke, never awaited — see api/commands.ts `cancelRepoReads` for why the
  // order and the abandonment are the feature.
  api.cancelRepoReads(repoId);
  const outcome = await api.repoCheckoutBranchSmart(repoId, name);
  if (outcome.type === 'blocked') {
    useUiStore.getState().openDialog({ kind: 'checkoutBlocked', name, plan: outcome.plan });
    return { kind: 'blocked' };
  }
  useAppStore.getState().applySnapshot(outcome.snapshot);
  await refreshRepoState(repoId);
  return { kind: 'switched', restoreConflicts: outcome.restoreConflicts ?? [] };
}

/**
 * The three follow-ups the blocked dialog offers, one per blocking reason
 * (DESIGN.md 2.10.4). `unstage` is the only exit for a removal the index already
 * recorded: 2.10.4 refuses the stash lane for it, because popping a staged
 * removal either silently drops the removal or leaves an unmerged row. Returns
 * the fresh plan when the engine still refuses - the discard case where nothing
 * was freed, in which case nothing was switched either. Errors are the caller's
 * to word.
 */
export async function runCheckoutResolving(
  repoId: string,
  name: string,
  strategy: CheckoutStrategy,
): Promise<
  | { kind: 'switched'; restoreConflicts: string[] }
  | { kind: 'blocked'; plan: CheckoutBlockedDto }
> {
  // The dialog can sit open for minutes while an auto-fetch starts underneath, so
  // the same pre-checkout cancel applies to the resolving lanes.
  api.cancelRepoReads(repoId);
  const outcome =
    strategy === 'stash'
      ? await api.repoCheckoutBranchStash(repoId, name)
      : strategy === 'unstage'
        ? await api.repoCheckoutBranchUnstage(repoId, name)
        : await api.repoCheckoutBranchDiscard(repoId, name);
  if (outcome.type === 'blocked') return { kind: 'blocked', plan: outcome.plan };
  useAppStore.getState().applySnapshot(outcome.snapshot);
  // Only the stash lane parks work: it creates and/or consumes an entry, so the
  // stash list is stale and has to be re-read. Unstage moves the index back and
  // discard throws away - neither touches the stash list, so neither pays for it.
  await refreshRepoState(repoId, { stash: strategy === 'stash' });
  return { kind: 'switched', restoreConflicts: outcome.restoreConflicts ?? [] };
}

/**
 * The untracked blockers a checkout 「改名」 would move, re-read at the moment the
 * dialog asks (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」 / D123).
 *
 * Re-read rather than reused from the refusal on screen, for the reason the stash
 * lane gives for the same call: the tree is not ours alone, and a confirmation that
 * counts files it no longer needs to move is a confirmation of something else. A
 * zero `pathCount` is good news, not an error — someone cleared the tree, so the
 * plain switch now works and there is nothing to rename.
 */
export async function fetchCheckoutRenameBlockers(
  repoId: string,
  name: string,
): Promise<CheckoutRenameBlockersDto> {
  return api.dispatch({ type: 'checkoutRenameBlockers', repoId, name });
}

/**
 * What 「改名 + 切换」 gives back, split the way {@link runCheckoutResolving} splits
 * its answer: the second refusal is a value, not an exception.
 *
 * `renamed` is reported on both arms. When the switch was refused again the moves
 * still happened, and a dialog that showed only the fresh refusal would hide files
 * the user now has under different names — the new names are the evidence that
 * nothing was deleted, which is the whole reason D123 offers 改名 where it forbids a
 * delete.
 *
 * The blocked arm *does* refresh, unlike {@link runCheckoutResolving}'s: files
 * moved, so every row the panels show about those paths is now false. Skipping it
 * would leave a "in the way" list on screen naming files that are no longer there —
 * the opposite lie from refreshing after a refusal that touched nothing. The engine
 * republishes a snapshot for exactly this case (router.rs `checkout_rename_and_switch`)
 * and the extra {@link refreshRepoState} keeps the branch-scoped reads (log, stash)
 * honest about the new HEAD those files now sit on.
 */
export type RunCheckoutRenameResult =
  | { kind: 'switched'; renamed: CheckoutRenamedDto[]; restoreConflicts: string[] }
  | { kind: 'blocked'; renamed: CheckoutRenamedDto[]; plan: CheckoutBlockedDto };

export async function runCheckoutRenameAndSwitch(
  repoId: string,
  name: string,
): Promise<RunCheckoutRenameResult> {
  // DESIGN.md 4.2 「切换分支时能取消正在跑的 status」, for every verb the refusal dialog
  // can offer: the dialog can sit open across an auto-fetch, and this lane moves files on
  // disk, so a stale read still in flight would describe the tree the write just changed.
  api.cancelRepoReads(repoId);
  const result = await api.dispatch({ type: 'checkoutRenameAndSwitch', repoId, name });
  if (result.outcome.type === 'blocked') {
    await refreshRepoState(repoId);
    return { kind: 'blocked', renamed: result.renamed, plan: result.outcome.plan };
  }
  useAppStore.getState().applySnapshot(result.outcome.snapshot);
  // No rename or switch lane parks work, so the stash list is untouched and is not
  // re-read — the same cost rule as `runCheckoutResolving`.
  await refreshRepoState(repoId);
  return {
    kind: 'switched',
    renamed: result.renamed,
    restoreConflicts: result.outcome.restoreConflicts ?? [],
  };
}

/** Which of the dialog's recovery verbs a plan can honestly offer. */
export type CheckoutLane = 'rename' | 'unstage' | 'stash';

/**
 * The footer rule, read off the engine's pre-cap per-reason totals.
 *
 * The rules are the engine's, not preferences: `checkout_branch_stashing` refuses as
 * soon as the plan holds an `untracked` or a `staged_removal` row (both guards in
 * `core/src/app/session.rs`, measured in `.tmp/checkoutprobe-1213/`), and 「改名」 moves
 * only the untracked half (`checkout_rename_blockers` examines that reason alone). So a
 * control is shown exactly where pressing it can do something — 2.13.1 「无效果不给控制」,
 * whose inverse is that a button whose only outcome is a refusal is a bug the user has
 * to discover.
 *
 * `counts` and not the rows on screen, for the reason recorded on
 * {@link BlockCountsDto}: the window is sorted across the mixed reasons and cut at
 * `MAX_BLOCKED_PATHS`, so deciding from `blocked` would offer 「丢弃并切换」 to a plan whose
 * untracked rows were crowded out of it — the one button D123 forbids for those files.
 * The engine's own guards read the same three numbers, which is the point: the button and
 * the guard cannot then disagree about what is in the way.
 *
 * `untracked` wins over `staged_removal` because the two are not symmetric: a mixed plan
 * still has an exit for its untracked rows, whereas 「取消暂存并切换」 clears only the
 * removals and comes back refused. Discard is deliberately absent from this decision —
 * the caller decides whether to show it, and it is never the primary, because it is the
 * one verb here that destroys work.
 */
export function checkoutLaneFor(counts: BlockCountsDto): CheckoutLane {
  if (counts.untracked > 0) return 'rename';
  if (counts.stagedRemoval > 0) return 'unstage';
  return 'stash';
}

/** The `modal.confirm` fields the dialog spreads. Rendered, not keys: see {@link checkoutRenameConfirmCopy}. */
export interface CheckoutRenameConfirmCopy {
  title: string;
  /** Lead sentence first, then one line per set this rename deliberately excludes. */
  lines: string[];
  okText: string;
  cancelText: string;
}

/**
 * The 「改名」 confirmation, built from the blockers the engine just re-read.
 *
 * Same discipline as `stashOps.stashRenameConfirmCopy`, from which the two rules
 * come unchanged: name the targets the write will touch, up to
 * {@link DISCARD_PATHS_NAMED}, and count the remainder rather than drop it; and speak
 * only of `movablePaths`, the third list and the only one this prompt may promise —
 * `paths` includes rows whose every candidate destination is taken, and past the
 * engine's window nothing was probed at all. A body counting `pathCount` would
 * promise 47 renames to a command that performs 2.
 *
 * Rendered sentences in a `lines` array, the shape D123 ⑪ settled for this dialog
 * family, for the reason recorded there: joining the caveats into one string would
 * make *the separator* a third thing to translate, and Chinese sentences do not take
 * a space between them. Unlike the strings a dialog keeps in state, these are handed
 * straight to `modal.confirm` and do not outlive it, so no live-language repaint is
 * at stake here either.
 *
 * The checkout's own differences from the stash copy are in the sentences, not here:
 * the lead names the branch that could not be switched rather than an entry, and the
 * rename is a step *toward* that switch rather than a retry of a verb. Keys stay
 * literals so the i18n gate can prove each one exists; the branch name is interpolated.
 * The `blocked.` prefix is not decoration — the whole refusal dialog's copy lives under
 * that sub-object in both locales, because these sentences only ever render there.
 *
 * Precondition: `blockers.movablePaths` is non-empty — the caller has the partition
 * and reports `checkout.rename_no_room` itself when nothing can move. No danger
 * styling and no `confirmDangerousActions`: a rename deletes nothing (D123 ⑧), so the
 * one true thing this prompt can warn about is that names change.
 */
export function checkoutRenameConfirmCopy(
  t: Translate,
  blockers: CheckoutRenameBlockersDto,
  name: string,
): CheckoutRenameConfirmCopy {
  const movable = blockers.movablePaths;
  const single = movable.length === 1 ? movable[0] : undefined;
  const lines: string[] = [];
  if (single !== undefined) {
    lines.push(t('checkout.blocked.renameConfirmBody', { path: single, name }));
  } else {
    lines.push(
      t('checkout.blocked.renameConfirmBodyMany', {
        count: movable.length,
        name,
        paths: namedWindow(t, movable),
      }),
    );
  }
  if (blockers.stuckPaths.length > 0) {
    lines.push(
      t('checkout.blocked.renameConfirmStays', {
        count: blockers.stuckPaths.length,
        paths: namedWindow(t, blockers.stuckPaths),
      }),
    );
  }
  // Blockers the engine never scanned for a name: `movablePaths`/`stuckPaths`
  // partition the capped window only. `blockedOverflow` reads the engine's own
  // `truncated` flag rather than letting this module invent a remainder.
  const beyond = blockedOverflow(blockers);
  if (beyond > 0) {
    lines.push(t('checkout.blocked.renameConfirmBeyond', { count: beyond }));
  }
  return {
    title: t('checkout.blocked.renameConfirmTitle'),
    lines,
    okText: t('checkout.blocked.renameAction'),
    cancelText: t('context.cancel'),
  };
}

/**
 * The named window plus the counted rest, in the shape every prompt here uses for a
 * cut list. Kept local rather than imported from `stashOps` because that module's
 * copy of it interpolates a stash-keyed 「and N more」 sentence, and reusing it would
 * put stash copy inside a checkout dialog — the same argument the engine makes for
 * giving 「改名」 its own blockers type instead of sharing `StashBlockersDto`.
 */
function namedWindow(t: Translate, paths: readonly string[]): string {
  const named = paths.slice(0, DISCARD_PATHS_NAMED);
  const rest = Math.max(0, paths.length - named.length);
  const joined = joinPaths(named, localeOf(t));
  return rest > 0 ? `${joined} ${t('checkout.blocked.renameConfirmMore', { count: rest })}` : joined;
}
