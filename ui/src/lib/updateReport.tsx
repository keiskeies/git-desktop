import type { ReactNode } from 'react';
import type {
  UpdateCandidateDto,
  UpdateCleanupSkipDto,
  UpdatePreviewDto,
  UpdateResultDto,
} from '../api/types';
import {
  PullSummaryLine,
  pullReport,
  pullViewAction,
  type PullReportMessage,
  type PullViewAction,
} from './pullReport';

/**
 * The result report of an Update Project run (DESIGN.md 2.9.7 「Update Project 对话框」).
 *
 * Update Project is a pull plus two questions, and the pull half already had a
 * sentence (`sync.pullDone` / `sync.pullConflicts`). What it never had is a way to say
 * what the *other two answers* did — that 3 branches were deleted, that a protected one
 * was kept, that the parked work is still in the stash. Those facts arrive in
 * `UpdateResultDto` and would otherwise be silently dropped, which is the worst shape a
 * destructive summary can take: the user ticked a checkbox, the app destroyed
 * something, and nothing said so.
 *
 * The words are split out of the dialog the way `lib/fetchOps.tsx` and
 * `lib/cloneOps.ts` split theirs, so the product rules below are assertable without a
 * component, and so a future inline panel can read the same lines.
 */

/**
 * How long an update problem stays on screen.
 *
 * Same choice as `PROBLEM_NOTICE_SECONDS` (lib/fetchOps.tsx:23) and for the same
 * reason: this notice names branches and stash entries the user has to act on, so it
 * must not expire mid-read. AntD's 4.5s default is timed for a notice you only glance
 * at. `__tests__/updateReport.test.ts` re-reads the cited source so this cannot drift
 * away from it unnoticed, the same guard `cloneOps` and `remoteAddFlow` carry.
 */
export const UPDATE_PROBLEM_NOTICE_SECONDS = 0;

/**
 * How many individually-named rows one summary lists before it says 「and N more」.
 *
 * Five, the app's established row window for a path/branch list:
 * `.ag-checkout-blocked-list` in `styles/app.css` is capped at
 * `calc(var(--ag-change-row-h) * 5)` for exactly this shape of panel ("name the rows,
 * then admit there are others"). One difference makes the overflow line mandatory here
 * rather than decorative: that panel scrolls and a corner notification does not, so
 * past five rows the count is the only honest signal left. The engine does not cap its
 * cleanup report (`update_cleanup` reports every branch it touched), so this list does
 * have a length this side has to account for.
 */
export const UPDATE_REPORT_MAX_ROWS = 5;

/** Whether the user could have ticked this candidate row. */
export function isSelectableCandidate(candidate: UpdateCandidateDto): boolean {
  return !candidate.isCurrent && !candidate.protectedRefused;
}

/**
 * The branches the cleanup checkbox starts out ticking.
 *
 * Everything offered except the rows the engine already refuses — a protected branch or
 * the checked-out one. Both stay *rendered* in the list rather than hidden (2.10.4
 * 「列表解释自己的缺口」), they simply cannot be selected, and so they never reach the
 * `except` list either: sending a name the user was never allowed to decline would
 * record a refusal they did not make.
 */
export function selectableCandidateBranches(
  preview: Pick<UpdatePreviewDto, 'candidates'>,
): string[] {
  return preview.candidates.filter(isSelectableCandidate).map((candidate) => candidate.branch);
}

/**
 * The `except` list for a run: selectable rows the user un-ticked.
 *
 * Only those. The engine's `plan_cleanup` treats a name in `except` as "leave this one
 * alone" and drops it from both its deletes and its skips, so a name the user could not
 * have declined would erase a row from the *report* as well as from the damage. And a
 * protected branch needs no `except` entry to survive: `update_project` snapshots the
 * protected list before the job starts and re-checks it at delete time.
 */
export function updateExceptList(
  preview: Pick<UpdatePreviewDto, 'candidates'>,
  checked: ReadonlySet<string> | readonly string[],
): string[] {
  const chosen = checked instanceof Set ? checked : new Set(checked);
  return preview.candidates
    .filter((candidate) => isSelectableCandidate(candidate) && !chosen.has(candidate.branch))
    .map((candidate) => candidate.branch);
}

/**
 * Why one skipped row was kept, as an engine message key, or `null` when the engine
 * reported no reason.
 *
 * The keys are the engine's (`sync.update.skip_*`) — the same sentences the failure lane
 * shows — because "not fully merged" and "used by another worktree" have different fixes
 * and a UI-side guess between them is a coin flip. That is also why `deleteFailed`
 * carries its own key rather than being folded into one "git refused" line.
 *
 * `null` exists because `UpdateCleanupEntryDto.skip` is nullable in the wire type (`null`
 * marks a deleted row, which normally travels in `deleted`). A row that arrives in
 * `skipped` with no reason prints its name without one: inventing a cause is the one
 * thing this list cannot do.
 */
export function updateSkipReasonKey(skip: UpdateCleanupSkipDto | null): string | null {
  if (!skip) return null;
  switch (skip.type) {
    case 'protected':
      return 'sync.update.skip_protected';
    case 'current':
      return 'sync.update.skip_current';
    case 'deleteFailed':
      return skip.reason;
  }
}

/**
 * What an Update Project run says: one headline plus zero or more detail lines.
 *
 * The headline priority is deliberate. A run whose parked work could not be restored
 * already has a sentence carrying both halves — the engine's `sync.update.stash_kept`
 * opens with "Updated, but…", which is the true shape (the refs really moved and the
 * work is safe in a named entry). It outranks the conflicts sentence because a user who
 * believes their edits are gone will not read a count. Otherwise the pull verdict decides
 * the headline, which is where :387's 「已自动合并 N」 lands: Update Project *is* a pull,
 * so the spec row that says an inbound merge must announce its tally applies here as much
 * as to 「更新并推送」. `pullReport` answers "nothing" for a run that merged nothing or
 * could not be counted, and only then does `sync.pullDone` speak — ending a run with
 * "done" while the index is unmerged is the lie this DTO exists to avoid, and "done"
 * after forty files landed is the worthless truth :387 exists to replace.
 *
 * `conflicts` is reported whenever the index has any. Under the stash headline it joins
 * the details instead of being the headline, because that count covers the inbound merge
 * *and* what the failed restore left behind, and the stash sentence gives no number to
 * act on.
 *
 * A run stopped before its merge commit takes `pullPending` as its headline, and never
 * `pullAutoMerged`: Update Project is the only surface that can produce that state (the
 * recovery legs send a neutral 「不要扣留提交」), and this dialog is also where the user
 * ticked 「提交前先检查」. Reporting 「更新完成，已自动合并 12 个文件」 for it would describe a
 * finished merge in the one place where the repository says otherwise, so the number moves
 * into a sentence that admits the commit is still missing.
 *
 * `action` is :387's 「查看」, and it is returned beside the headline rather than baked
 * into it so this function stays a pure read of the DTO. The surfaces differ in how much
 * room they have: the toast composes the pair into one node (AntD opens one node per
 * call), the corner notice puts it in its title. A `ReactNode` headline would force the
 * first shape on both, and cost every caller a render to assert against.
 */
export interface UpdateReport {
  headline: string;
  details: string[];
  /** Present only for a clean run whose merge resolved files — see the module note. */
  action: PullViewAction | null;
}

export function updateReportLines(
  result: UpdateResultDto,
  t: (key: string, options?: Record<string, unknown>) => string,
): UpdateReport {
  // Narrowed by destructuring rather than through a boolean alias: `stashFailed && error !== null`
  // stored in a `const` does not carry the null-check into the branch below.
  const stashError = result.stashFailed ? result.stashError : null;
  const stashKept = stashError !== null;
  const pull = pullReport(result.autoMerge, result.conflicts, result.mergePending);
  const pullSentence = t(pull.messageKey, pull.params);

  const headline = stashKept ? t(stashError.messageKey, { defaultValue: stashError.messageKey }) : pullSentence;

  const details: string[] = [];
  if (stashKept && pull.kind !== 'plain') {
    // The same sentence the headline would have carried, including the merged half when
    // there is one — dropping it would report 「冲突 2」 for a run that also landed ten
    // files, and the reader has no way to tell which number the engine counted.
    //
    // For a *clean* merge under a stash refusal the tally joins the details rather than
    // the title: the number is the fact that must survive, but 「查看」 does not travel
    // with it, because a link to the inbound files beside 「your work is still in the
    // stash」 competes with the one sentence the user has to act on — and those files are
    // staged, so the Change List lists them anyway.
    details.push(pullSentence);
  }

  const cleanup = result.cleanup;
  if (cleanup) {
    if (cleanup.deleted.length > 0) {
      details.push(t('sync.updateResultDeleted', { count: cleanup.deleted.length }));
    }
    if (cleanup.skipped.length > 0) {
      // The count first, then who and why: "2 branches skipped" is the size of the
      // surprise and the per-row lines are what the user acts on.
      details.push(t('sync.updateResultSkipped', { count: cleanup.skipped.length }));
      for (const row of cleanup.skipped.slice(0, UPDATE_REPORT_MAX_ROWS)) {
        const reasonKey = updateSkipReasonKey(row.skip);
        details.push(
          reasonKey
            ? t('sync.updateResultSkipRow', {
                branch: row.branch,
                reason: t(reasonKey, { defaultValue: reasonKey }),
              })
            : t('sync.updateResultSkipBare', { branch: row.branch }),
        );
      }
      const unlisted = cleanup.skipped.length - Math.min(cleanup.skipped.length, UPDATE_REPORT_MAX_ROWS);
      if (unlisted > 0) details.push(t('sync.updateCleanMore', { count: unlisted }));
    }
    if (cleanup.pruned.length > 0) {
      details.push(t('sync.updateResultPruned', { count: cleanup.pruned.length }));
    }
    // Branches this run's own prune made eligible. They were not in the dialog's list,
    // because when the user read it their remote branch still existed — so the deleted
    // count can exceed the rows on screen. Without this line the summary reads
    // "deleted 3" after a dialog that offered 2, and the honest reading looks like a bug.
    if (cleanup.newlyGone.length > 0) {
      details.push(t('sync.updateResultNewlyGone', { names: cleanup.newlyGone.join(', ') }));
    }
    // A prune that could not reach the network is a sentence inside a *success* payload:
    // the update landed, so this is an incompleteness notice, never a red failure.
    if (cleanup.pruneError) {
      details.push(t(cleanup.pruneError, { defaultValue: cleanup.pruneError }));
    }
  }
  // :387's affordance survives only when the tally *is* the headline. Under the stash
  // headline it was demoted to a detail line, and a detail line is text.
  return { headline, details, action: stashKept ? null : pullViewAction(pull, t) };
}

/**
 * Whether this result reports a problem rather than facts.
 *
 * Deliberately not `details.length > 0`, the rule `reportFetch` uses: an update that
 * deleted the three branches the user just ticked has detail lines and no problem.
 * Colouring that amber would teach the user that the cleanup checkbox is dangerous, when
 * the checkbox working as asked is the whole point of it. The real problems are an
 * unmerged index, a merge left staged and uncommitted, work still sitting in the stash,
 * and a cleanup that could not finish looking.
 *
 * `mergePending` counts as a problem even though the user asked for it, because this
 * function's only job is to choose between a toast that fades and a notice that stays. A
 * run that ends with the repository mid-merge is the one shape where the user has to come
 * back and do something, and 「已自动合并 12」 fading after ten seconds while a
 * 「合并进行中」 banner stays pinned is the pairing that makes people close and reopen the
 * app to check. The tint is not a verdict on the run — the warning tint is this app's
 * "you have the next move", and here the user literally does.
 */
export function updateHasProblems(result: UpdateResultDto): boolean {
  return (
    result.conflicts > 0 || result.mergePending || result.stashFailed || result.cleanup?.pruneError != null
  );
}

/**
 * The pieces of the AntD app context an update report needs, as plain structural types so
 * this module stays free of AntD instance imports (`App.useApp()` is per-component).
 * Same shape as `FetchReportDeps`, widened with `message.warning` because the conflicts
 * state can arrive with nothing else to report.
 *
 * `message` is the pull lane's own surface rather than a bare `{ success, warning }`,
 * because Update Project's headline *is* the pull sentence — and :387's sentence needs the
 * third method, the one that carries 「查看」 in the same node. Two shapes for one
 * sentence would be two places to keep the key, the tint and the reading time in sync.
 */
export interface UpdateReportDeps {
  t: (key: string, options?: Record<string, unknown>) => string;
  message: PullReportMessage;
  notification: {
    warning: (config: { message: ReactNode; description?: ReactNode; duration?: number }) => void;
  };
}

/**
 * Shows what an Update Project run did.
 *
 * Three surfaces, by how much attention the run needs: nothing to report gets the quiet
 * success toast; a run that only *did things* (branches deleted, refs pruned) gets a
 * warning-tinted notice that stays, because "which branches?" is a question asked after
 * a toast has faded; a run with a real problem gets the same notice, and the headline
 * already says which.
 *
 * A merged tally with nothing else to report takes the third arm of `PullReportMessage`
 * rather than `success`, which is what puts 「查看」 on it. The tint stays green either
 * way: the toast is keyed `pull-summary` (see `PULL_TOAST_KEY`), so a second inbound pull
 * replaces this summary instead of stacking a second one over the Change List its 「查看」
 * opens. The corner notice is unkeyed by contrast — it is the surface that must survive
 * while the user reads a list of branch names.
 *
 * The caller decides whether this runs at all when the restore leg failed: it tries
 * `offerRecovery` first and falls back here, because a recovery dialog opening on top of
 * a summary of itself is two modals for one event — the contract `lib/recoveryOps.ts`
 * sets for every caller.
 */
export function reportUpdate(result: UpdateResultDto, deps: UpdateReportDeps): void {
  const { headline, details, action } = updateReportLines(result, deps.t);
  if (details.length === 0) {
    if (updateHasProblems(result)) deps.message.warning(headline);
    else if (action) deps.message.withAction(headline, action);
    else deps.message.success(headline);
    return;
  }
  deps.notification.warning({
    // A notice stays until it is dismissed, so there is room for the affordance in its
    // title: `PullSummaryLine` puts the sentence and 「查看」 in one line, which is also
    // what keeps them in one AntD node. Only reachable when the stash headline is absent
    // — `updateReportLines` demotes the tally to a detail line otherwise.
    message: action ? <PullSummaryLine item={{ sentence: headline, action }} /> : headline,
    description:
      details.length > 1 ? details.map((line, index) => <div key={index}>{line}</div>) : details[0],
    duration: UPDATE_PROBLEM_NOTICE_SECONDS,
  });
}
