import { api, toApiError } from '../api/commands';
import type {
  StashApplyOutcomeDto,
  StashBlockersDto,
  StashDto,
  StashRenamedDto,
} from '../api/types';
import { useAppStore } from '../store/appStore';
import { DISCARD_PATHS_NAMED, joinPaths, localeOf, type Translate } from './editGuard';
import { refreshRepoState } from './repoOps';

/**
 * Stash apply/pop/create-branch outcomes (DESIGN.md 2.14.1 冲突「不自动丢弃」).
 *
 * Every case below comes back as a successful call, so the caller cannot split
 * them with `catch`:
 *
 * - clean — an ordinary success, entry consumed by pop or kept by apply;
 * - conflicted — the work landed with markers, HEAD did not move, and the entry
 *   stayed in the list so the user can retry or drop it on purpose. "Applied"
 *   would hide markers that now block a commit; "failed" would send the user off
 *   to re-stash work that is already in the tree;
 * - create-branch whose pop was refused — the switch is real and the user is
 *   already on the new branch, so where the surviving entry is *is* the message;
 * - blocked — the pre-check refused before git was spawned, so nothing was
 *   touched and the entry stayed put. Not a toast: the user has to act on the
 *   path list the refusal names, which is the same argument the checkout lane
 *   settled for a dialog (DESIGN.md 2.10.4, CheckoutBlockedDialog).
 *
 * The engine computed `kept`, so the copy reads it instead of re-deriving "was
 * this a pop": the same lane decides to withhold the drop on conflict, and the
 * rule living in two places is how the toast starts lying when one side changes.
 */
export interface StashToast {
  key: string;
  /** Plural count, or null for the non-plural copy. */
  count: number | null;
  /**
   * Interpolation the sentence needs. Carried as a bag rather than as separate
   * fields because the panels translate with one spread; `context` is included
   * here for the keys the *engine* owns, which interpolate the surviving entry.
   */
  args: Record<string, string | number>;
}

/**
 * The outcome arm that actually landed in the tree. The `blocked` arm has no
 * snapshot to toast about — the engine refused before spawning anything, the
 * worktree was never touched, and the entry is where it was — so it is handled
 * by the dialog lane, never by the copy below. Narrowing the toasts to this arm
 * is what stops a future caller from writing "Applied stash@{N}" over a refusal.
 */
export type StashApplyApplied = Extract<StashApplyOutcomeDto, { type: 'applied' }>;

/** The refusal arm: the engine's capped path list plus its honest count. */
export type StashApplyBlocked = Extract<StashApplyOutcomeDto, { type: 'blocked' }>;

/**
 * The shape every engine path list carries: a possibly-cut list plus the true
 * total plus the flag saying which of the two the length means. Named once
 * because the refusal's entry paths and its blockers are two lists of the same
 * kind (`StashApplyOutcomeDto.blockers`) rendered by the same one line of copy.
 */
export type CappedPaths = Pick<StashBlockersDto, 'paths' | 'pathCount' | 'truncated'>;

/**
 * How many paths the refusal omits from the dialog's list.
 *
 * The pair `truncated`/`pathCount` is the engine's honesty about its own cap:
 * the list is sorted then cut to `MAX_BLOCKED_PATHS` (core/src/domain/checkout.rs,
 * the cap the stash lane reuses) while `pathCount` keeps the true total. The
 * "and N more" line is shown from `truncated` rather than from
 * `pathCount - paths.length > 0` because on an uncut list that difference is
 * always zero anyway, and deriving it here would let the UI invent a remainder
 * the engine never claimed — the same slice-then-count discipline `editGuard`'s
 * `DISCARD_PATHS_NAMED` follows.
 */
export function blockedOverflow(blocked: CappedPaths): number {
  if (!blocked.truncated) return 0;
  return Math.max(0, blocked.pathCount - blocked.paths.length);
}

/**
 * What `runStashApply` hands its caller, split the way `checkoutOps` splits
 * `runSmartCheckout` from `runCheckoutResolving`: the refusal is a value, not an
 * exception, so a caller never mistakes it for a failure — and on refusal
 * nothing here ran at all, no snapshot and no refresh, because the engine
 * touched neither the tree nor the list. The `blocked` arm carries the engine's
 * answer so the caller's dialog — and its retry button — can show a refusal
 * without re-deriving the cap, the true count and the truncation flag from
 * anything else.
 */
export type RunStashApplyResult =
  | { kind: 'applied'; toast: StashToast }
  | { kind: 'blocked'; blocked: StashApplyBlocked };

/**
 * Toast for a clean or conflicted apply/pop.
 *
 * `selector` is the human label (`stash@{2}`), not the oid the command was
 * addressed by: the user reads the toast against the list in front of them, and
 * a hex id is not a row in that list.
 */
export function stashApplyToast(
  outcome: StashApplyApplied,
  pop: boolean,
  selector: string,
): StashToast {
  const count = outcome.conflicts?.length ?? 0;
  if (count > 0) {
    return {
      key: pop ? 'stash.poppedConflicts' : 'stash.appliedConflicts',
      count,
      args: { selector },
    };
  }
  return { key: pop ? 'stash.popped' : 'stash.applied', count: null, args: { selector } };
}

/**
 * Toast for Create Branch from Stash — the two cases the engine reports as
 * success. A blocked outcome never reaches here: the refusal must keep the
 * name field open for a corrected retry, so StashCreateBranchDialog surfaces
 * it inline rather than through a toast or the shared dialog slot. A refused
 * switch is likewise not this copy: it is an ordinary error naming the real
 * cause, and the created ref was already rolled back (2.9.2).
 */
export function stashCreateBranchToast(
  outcome: StashApplyApplied,
  name: string,
  selector: string,
): StashToast {
  const count = outcome.conflicts?.length ?? 0;
  if (count > 0) {
    return { key: 'stash.branchCreatedConflicts', count, args: { name, selector } };
  }
  return { key: 'stash.branchCreated', count: null, args: { name, selector } };
}

/**
 * Toast for the one create-branch failure that is not an ordinary failure: the
 * branch was created and switched to, but the entry would not apply cleanly, so
 * the engine kept it. The engine's `checkout.stash_kept` names the surviving
 * entry through `ApiError.context`, so that key — not a panel copy — is used;
 * the engine also withheld the drop, and a client-side copy would have to guess
 * which entry it withheld.
 *
 * Returns null for every other failure so the caller falls back to `messageKeyOf`.
 */
export function stashKeptToast(failure: unknown): StashToast | null {
  const error = toApiError(failure);
  if (error.code !== 'E_CHECKOUT_RESTORE_CONFLICT') return null;
  return { key: error.messageKey, count: null, args: { context: error.context ?? '' } };
}

/**
 * Apply or pop one entry (2.14.1). Returns the toast so the caller can surface
 * it and decide what else to refresh, or the refusal so the caller can open the
 * blocked dialog — `StashPane` is the only caller and owns which of the two the
 * user sees, the way the branch pane owns the checkout dialog's presentation.
 *
 * A conflicted apply lands in the 2.10.2 conflict state through the snapshot the
 * engine just returned: the conflicted paths are already `snapshot.changes` rows
 * with `kind: 'conflict'`, so the banner and the three-way editor need no
 * stash-specific signal — which is why nothing here reads the working tree.
 *
 * The blocked arm deliberately skips `applySnapshot` *and* the list refresh:
 * the engine pre-checked and refused before spawning git, so every row on
 * screen is still true, and refreshing would imply something moved.
 */
export async function runStashApply(
  repoId: string,
  entry: StashDto,
  pop: boolean,
): Promise<RunStashApplyResult> {
  const outcome = await api.dispatch({ type: 'stashApply', repoId, id: entry.oid, pop });
  if (outcome.type === 'blocked') return { kind: 'blocked', blocked: outcome };
  useAppStore.getState().applySnapshot(outcome.snapshot);
  // The list moved in every case: pop consumed the entry, and either outcome can
  // renumber the rows the remaining selectors label.
  await refreshRepoState(repoId, { stash: true });
  return { kind: 'applied', toast: stashApplyToast(outcome, pop, entry.selector) };
}

/**
 * The fresh blockers a 「改名」 would move right now (2.10.4 「改名」/ D123).
 *
 * Re-read when the user presses the button rather than reused from the refusal
 * on screen, for the reason the checkout dialog re-reads its plan: the tree is
 * not ours alone, and a confirmation that counts files it no longer needs to
 * move is a confirmation of something else. A zero count is good news, not an
 * error — someone cleared the tree, so 重试 alone now works.
 */
export async function fetchStashRenameBlockers(
  repoId: string,
  entry: StashDto,
): Promise<StashBlockersDto> {
  return api.dispatch({ type: 'stashRenameBlockers', repoId, id: entry.oid });
}

/**
 * What 「改名 + 重试」 gives back. The rename and the retry are one engine command
 * (one decision, one identity resolution — see session.rs
 * `stash_rename_and_apply`), so the caller gets both halves and never has to
 * stitch a second request onto a half-finished one.
 *
 * `renamed` is reported whether or not the retry worked: when the retry is
 * refused again, the moves still happened, and a dialog that shows only the new
 * refusal would hide files the user now has under different names.
 */
export type RunStashRenameResult =
  | { kind: 'applied'; renamed: StashRenamedDto[]; toast: StashToast }
  | { kind: 'blocked'; renamed: StashRenamedDto[]; blocked: StashApplyBlocked };

/**
 * Move the blocking files aside and re-run the refused verb (2.10.4 「改名」).
 *
 * Unlike `runStashApply`, the blocked arm here *does* refresh: files moved, so
 * every row the panels show about those paths is now false. Skipping it would
 * leave a "not in the way" list on screen naming files that are no longer there
 * — the opposite lie from refreshing after a refusal that touched nothing.
 */
export async function runStashRenameAndApply(
  repoId: string,
  entry: StashDto,
  pop: boolean,
): Promise<RunStashRenameResult> {
  const result = await api.dispatch({ type: 'stashRenameAndApply', repoId, id: entry.oid, pop });
  if (result.outcome.type === 'blocked') {
    await refreshRepoState(repoId, { stash: true });
    return { kind: 'blocked', renamed: result.renamed, blocked: result.outcome };
  }
  useAppStore.getState().applySnapshot(result.outcome.snapshot);
  await refreshRepoState(repoId, { stash: true });
  return {
    kind: 'applied',
    renamed: result.renamed,
    toast: stashApplyToast(result.outcome, pop, entry.selector),
  };
}

/**
 * The 「改名」 confirmation, built from the blockers the engine just re-read.
 *
 * Same two rules every irreversible- or surprising-write prompt in this codebase
 * follows (`conflictOps.resolveByRemovalConfirmCopy`, `editGuard.discardBodyMany`):
 * name the targets the write will touch, up to the documented row window
 * {@link DISCARD_PATHS_NAMED}, and count the remainder rather than drop it — a
 * confirmation that says only "the blocking files" asks the user to agree to a set
 * they cannot check.
 *
 * The set named here is the engine's `movablePaths`, which is a third list and the
 * only one this prompt may speak of. The refusal's `paths` are the entry's own files;
 * `blockers.paths` are the on-disk files in the way; `movablePaths` are the ones whose
 * destination name is free, and the write lane renames exactly those (engine contract,
 * `StashBlockersDto`, and `a_refusal_partitions_blockers_into_movable_and_stuck`). A
 * body counting `pathCount` would promise 47 renames to a command that performs 2 —
 * which is also why the singular body needs a movable count of one and not merely a
 * one-element list.
 *
 * The two sets the click does *not* touch still get a line each, because a promise
 * that is merely true is not the same as a useful one: the blockers with no free
 * sibling name will still block the retry a second later, and on a truncated refusal
 * the blockers past the engine's window were never probed for a name at all. Naming
 * them here is what stops 「改名」 from reading as a verb that failed when it worked
 * exactly as designed (D123 ⑪).
 *
 * One string per line rather than one joined paragraph, for two reasons. The caller
 * renders them as separate blocks (the `revertHunk` confirmation's shape), and a
 * joiner between two independently translated sentences would have to be a third
 * translatable decision — Chinese separates sentences without a space and this lane
 * has no business inventing one. `lines` is never empty; the caller's `lines.map` is
 * the whole render.
 *
 * Precondition: `blockers.movablePaths` is non-empty. A refusal whose every blocker
 * is stuck has no confirmation to show — the caller reports `stash.renameNoRoom`
 * instead, because a prompt whose answer is "nothing I can do" is worse than the
 * error that names the files to free.
 *
 * No `danger` styling and no `confirmDangerousActions` gate: a rename deletes
 * nothing (see the dialog's header for why that is also why there is no delete
 * button here), so this prompt's job is to name the files whose names change, not
 * to warn about loss it is not about to cause.
 */
export interface StashRenameConfirmCopy {
  title: string;
  /** Lead sentence first, then one line per set this rename excludes. */
  lines: string[];
  okText: string;
  cancelText: string;
}

export function stashRenameConfirmCopy(
  t: Translate,
  blockers: StashBlockersDto,
  selector: string,
): StashRenameConfirmCopy {
  const movable = blockers.movablePaths;
  const single = movable.length === 1 ? movable[0] : undefined;
  const lines: string[] = [];
  if (single !== undefined) {
    lines.push(t('stash.renameConfirmBody', { path: single, selector }));
  } else {
    lines.push(
      t('stash.renameConfirmBodyMany', {
        count: movable.length,
        selector,
        paths: namedWindow(t, movable),
      }),
    );
  }
  // The set with no free destination name. Its own key and not a clause of the lead
  // sentence because the two halves have different counts and different remedies.
  if (blockers.stuckPaths.length > 0) {
    lines.push(
      t('stash.renameConfirmStays', {
        count: blockers.stuckPaths.length,
        paths: namedWindow(t, blockers.stuckPaths),
      }),
    );
  }
  // Blockers the engine never scanned for a name: `movable`/`stuck` partition the
  // capped window only, so everything past it is in neither list. `blockedOverflow`
  // is the one place that reads the cap honestly (`truncated` rather than a
  // subtraction the UI could invent a remainder from), and the subtraction is over
  // `paths` — the window — never over the movable half, which would count the stuck
  // files twice.
  const beyond = blockedOverflow(blockers);
  if (beyond > 0) {
    lines.push(t('stash.renameConfirmBeyond', { count: beyond }));
  }
  return {
    title: t('stash.renameConfirmTitle'),
    lines,
    okText: t('stash.renameAction'),
    cancelText: t('context.cancel'),
  };
}

/**
 * The named window plus the counted rest, in the one shape every prompt in this
 * codebase uses for a cut list: the first {@link DISCARD_PATHS_NAMED} names joined by
 * the locale's list formatter, then a counted 「and N more」. Split from
 * {@link stashRenameConfirmCopy} because two sets in the same confirmation go through
 * it, and a second hand-written slice is how the two windows stop agreeing.
 */
function namedWindow(t: Translate, paths: readonly string[]): string {
  const named = paths.slice(0, DISCARD_PATHS_NAMED);
  const rest = Math.max(0, paths.length - named.length);
  const joined = joinPaths(named, localeOf(t));
  return rest > 0 ? `${joined} ${t('stash.renameConfirmMore', { count: rest })}` : joined;
}

/**
 * The facts the drop confirmation speaks of: the selector, because that is the
 * entry's name, and the message, because it is the one shipped fact that says
 * *which* entry is being destroyed (the old dialog showed nothing else). Nothing
 * about the entry's size is here, and {@link stashDropConfirmCopy} explains why
 * that is a check that was done, not one that was skipped.
 */
export interface StashDropConfirmFacts {
  selector: string;
  message: string;
}

/** The `modal.confirm` fields StashPane spreads; the `onOk` write stays with the pane. */
export interface StashDropConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  okButtonProps: { danger: true };
}

/**
 * The drop confirmation (DESIGN.md 2.14.1), computed in one place the way
 * {@link stashRenameConfirmCopy}, `conflictOps.resolveByRemovalConfirmCopy` and
 * `resetOps.resetConfirmCopy` do: the old dialog body was the entry's message
 * alone, which describes the thing being destroyed without disclosing what the
 * destruction costs or whether it can come back.
 *
 * Both halves of the sentence are measurements against git 2.56.0.windows.2
 * (`.tmp/r86-stashdrop.log`), not folklore:
 *
 * - Q1/Q3 — a drop removes the entry from the list (Q3: even a non-latest drop is
 *   the same shape, only the remaining rows renumber), and the entry's changes
 *   were exactly its commit's trees, so they leave with it;
 * - Q2 — right after the drop the commit is still readable (`git show` rc 0) but
 *   `git reflog stash` no longer lists it and `git fsck --unreachable` calls it
 *   unreachable; after `git gc --prune=now` the same `git show` is a bad object
 *   (rc 128). Kept for a while, then gone: the sentence therefore promises
 *   neither recovery nor permanence — the exact tightrope the branch
 *   force-delete copy walked (`locales/branch.ts` forceDeleteBody, D150 ⑥);
 * - the "this app gives you no way to bring it back" half is app truth, not git
 *   truth: git's own CLI prints the dropped oid (Q1 `Dropped stash@{0} (<oid>)`),
 *   but this app drops through the libgit2 lane (the git2 adapter's
 *   `GitWrite::stash_drop`, which prints nothing), and a drop records no undo
 *   (the engine's `UndoKind` has no stash arm and the drop route records nothing),
 *   so no surface exists that could hand the oid back. Q4 — a drop with no entry
 *   left is refused by the engine's existing not-found lane before anything runs,
 *   which is why no refusal copy is added here.
 *
 * No path count rides the sentence on purpose. Checked before writing: `StashDto`
 * is selector, index, oid, time, message and branch only (`ui/src/api/types.ts`),
 * so the entry's file count is not data this dialog already has; the list exists
 * only behind a second per-entry read (the viewer's `stashShow`), and neither a
 * wire field nor an engine round-trip is this lane's call to add. A number the
 * app cannot source must not appear in the copy — the loss is therefore disclosed
 * in the units the app really holds: the selector, and the entry's message
 * (renamed to the message the list itself shows via `stash.dropMessage`), which
 * the builder appends as a second sentence so the dialog still says *which*
 * entry is going, exactly as the old dialog did.
 *
 * Pure by construction — no React, no store, `t` injected.
 */
export function stashDropConfirmCopy(
  t: Translate,
  facts: StashDropConfirmFacts,
): StashDropConfirmCopy {
  return {
    // Literal keys per surface (not a computed `stash.${verb}Title`) so the
    // check-i18n gate can see each key and its call site agree.
    title: t('stash.dropTitle', { selector: facts.selector }),
    // Two facts, one string, joined the way resetOps joins body and notice: a
    // space, because both sentences stand on their own in either locale. The
    // message line is skipped for the empty-message case — the engine's stash
    // push takes a free-text message and may hand back "" — so the label never
    // dangles after a colon.
    content: `${t('stash.dropBody', { selector: facts.selector })}${
      facts.message.trim() ? ' ' + t('stash.dropMessage', { message: facts.message }) : ''
    }`,
    okText: t('stash.drop'),
    cancelText: t('context.cancel'),
    okButtonProps: { danger: true },
  };
}

