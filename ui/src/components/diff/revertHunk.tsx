import type { ReactNode } from 'react';
import { App } from 'antd';
import type { TFunction } from 'i18next';
import type { RevertOutcomeDto, WhitespaceStrategy } from '../../api/types';
import { api } from '../../api/commands';
import { PATH_LIST_CONFIRM_WIDTH } from '../../lib/dialogWidth';
import { messageKeyOf } from '../../lib/repoOps';
import { revertRegionLines, revertRegionMoreText, revertResultNotes } from './revertOutcome';

/**
 * 「还原此 Hunk」 (DESIGN.md D101): one hunk of the HEAD↔worktree diff goes back to
 * HEAD **in the working file**, and the index is left alone.
 *
 * This module is the lane's whole conversation with the engine — dispatch, answer,
 * optional confirmation, second dispatch, result line — deliberately shaped like
 * `log/restoreFromFile.tsx`, because that file already settled the two questions
 * this lane would otherwise re-decide: which outcomes are toasts and which are
 * dialogs, and whose words they are in. The engine owns every diagnosis (`revert.*`
 * in `i18n/engineMessages.ts`, reached through `messageKeyOf` or a refusal arm's
 * `reasonKey`); `revertOutcome.ts` owns the four labels that are not diagnoses; and
 * this file owns no copy at all beyond composing them.
 *
 * # Why the panel keeps its own refresh hook
 *
 * `onWritten` is a callback rather than a set of store calls in here, because the
 * state a finished write invalidates belongs to the Diff panel (its line selection,
 * its include column, its refetch counter). Mirroring the staging lanes here would
 * mean importing three stores into a module whose only job is the engine
 * conversation — and would make the one arm that must NOT refresh (`changed_nothing`
 * wrote nothing) a detail of a file that cannot see the difference.
 *
 * # Why every function here returns a promise
 *
 * The caller holds a "one write at a time on this file" flag for the WHOLE lane,
 * including the seconds the confirmation dialog is open. That only works if the lane
 * is await-able end to end, which is why the dialog's dismissal is awaited too
 * (`afterClose`, which antd fires only after an awaited `onOk` has settled). A
 * fire-and-forget lane would clear the flag while the dialog was still up, and the
 * toolbar would look clickable behind a modal that is about to rewrite the file.
 */

/** The `modal`/`message` handles from `App.useApp()`. */
type AppUi = Pick<ReturnType<typeof App.useApp>, 'modal' | 'message'>;

/** One hunk of one path, in the partition the panel is currently rendering. */
export interface RevertHunkRequest {
  ui: AppUi;
  t: TFunction;
  repoId: string;
  path: string;
  /**
   * The hunk indices the user addressed, in the render's own numbering. They travel
   * together with `context`/`strategy` below because a hunk index is a position in a
   * recomputation — the same reasoning `runHunkWrite` records for the staging lanes,
   * and the reason the engine re-diffs at the values it is sent rather than at its
   * defaults.
   */
  hunks: number[];
  /** `settings.diff.contextLines`, as rendered. */
  context: number;
  /** `settings.diff.whitespace`, as rendered. */
  strategy: WhitespaceStrategy;
  /**
   * The `worktreeToken` that came with the diff these hunks were read from. It is
   * what lets the engine ask "is the file still the bytes you clicked in" instead of
   * "is your index in range"; absent when the read had no worktree bytes to vouch
   * for, which weakens the engine's verdict to the range check (core `FileDiffDto`).
   */
  viewedToken?: string;
  /**
   * Runs after an arm that changed the working file — `done` alone. Every refresh the
   * panel owes afterwards (refetch, selection, include column) is the panel's
   * business; see the module doc.
   */
  onWritten: (revertedHunks: number) => void;
}

/**
 * Ask the engine, then present its answer. The confirmed retry is the *identical*
 * request with `confirm: true`: the engine re-reads HEAD, the index and the file and
 * re-decides, so a file that moved while the dialog was open can still answer
 * `stale_view` on the second call rather than being written blind.
 *
 * Refusals do not arrive here as values. `RevertOutcomeDto::as_result` turns
 * `Refused` / `Stale` / `EmptySelection` / `StaleView` into error frames so the app's
 * one toast path renders the engine's sentence plus the path (core
 * `app/router.rs revert_hunks`), which is why the catch block below is the lane's
 * main refusal surface and the switch is mostly unreachable-by-construction.
 */
async function requestRevert(request: RevertHunkRequest, confirm: boolean): Promise<void> {
  const { ui, t, repoId, path, hunks, context, strategy, viewedToken } = request;
  try {
    const outcome = await api.dispatch({
      type: 'revertHunks',
      repoId,
      path,
      hunks,
      context,
      strategy,
      viewedToken,
      confirm,
    });
    await renderRevertOutcome(request, outcome);
  } catch (failure: unknown) {
    // Engine key first, raw key only as the last-resort default — the display rule of
    // every dispatch surface in this app. This is where `revert.rename`,
    // `revert.stale_hunk` and `revert.stale_view` actually reach the user.
    const key = messageKeyOf(failure);
    ui.message.error(t(key, { defaultValue: key }));
  }
}

/**
 * Render the engine's answer, every arm of it.
 *
 * The arms that cannot reach this function are still handled, for the reason
 * `restoreFromFile.tsx` gives for `empty_selection`: the UI must not pretend its own
 * guards are the guard. A switch that silently fell through would turn a future wire
 * change into a click with no feedback — the one failure mode a confirmation lane may
 * not have.
 */
function renderRevertOutcome(request: RevertHunkRequest, outcome: RevertOutcomeDto): Promise<void> {
  const { ui, t, path, onWritten } = request;
  switch (outcome.type) {
    case 'empty_selection':
      // The engine's own sentence, shown rather than swallowed. Reaching it means a
      // keyboard path lost its selection; silence would read as "the click did nothing
      // and no reason", which is worse than the click.
      ui.message.warning(t('revert.empty_selection'));
      return Promise.resolve();
    case 'refused':
      // Renamed / gitlink / new file / binary / missing on disk / lossy bytes /
      // whitespace-hidden change. The engine names the state and the remediation in
      // the same sentence, so the lane adds the path and nothing else.
      ui.message.warning(`${t(outcome.reasonKey)}: ${path}`);
      return Promise.resolve();
    case 'stale':
      // The panel's hunk numbering no longer matches the engine's recompute; the
      // numbers belong to the error frame's context (support detail), not to the
      // sentence the user reads.
      ui.message.warning(t('revert.stale_hunk'));
      return Promise.resolve();
    case 'stale_view':
      ui.message.warning(t('revert.stale_view'));
      return Promise.resolve();
    case 'changed_nothing':
      // Not a failure and not a success: the lane ran and reported truthfully that the
      // file already holds HEAD's bytes in those ranges. `info` is the only tone that
      // is neither of the two, and the arm must not be folded into the success path —
      // the engine's `as_result` refuses to do that either.
      ui.message.info(t('revert.changed_nothing'));
      return Promise.resolve();
    case 'needs_confirmation':
      return askRevertConfirmation(request, outcome);
    case 'done': {
      // `revertedHunks` is the engine's plan count, never a UI-side count. The notes
      // ride on the SAME result line rather than as extra toasts: they qualify the
      // write that just happened, and a stack of toasts reads as several events.
      const main = t('diff.revertHunksDone', { count: outcome.revertedHunks });
      const notes = revertResultNotes(t, outcome.regions);
      if (notes.length === 0) ui.message.success(main);
      else {
        ui.message.success(
          <div>
            <div>{main}</div>
            {notes.map((note) => (
              <div key={note}>{note}</div>
            ))}
          </div>,
        );
      }
      onWritten(outcome.revertedHunks);
      return Promise.resolve();
    }
  }
}

/**
 * The confirmation the engine asked for, which it only ever asks once per request and
 * only for one reason: the index already holds a different version of some of the
 * lines being reverted (core `domain/hunk_revert.rs`: `NeedsConfirmation` is decided
 * from `overlapping_staged` being non-empty).
 *
 * So the dialog answers exactly that question and no other. It quotes the ranges being
 * reverted in the same `@@ -N,M @@` spelling the hunk headers above the rows use
 * (`revertOutcome.ts` states why a second spelling is not acceptable here), then the
 * subset the staging area disagrees about. Both lists are the engine's capped previews
 * with their honest totals: a capped list without its tail reads as a complete one,
 * which is the exact failure `truncated` was added to prevent.
 *
 * `danger` on the OK button rather than an alarming label: the write is reversible
 * through the file's own history but destroys uncommitted work, and the
 * `okButtonProps: { danger: true }` family (CheckoutBlockedDialog,
 * ThreeWayStageDialog, FailureDialog) already carries that weight without making the
 * label presume the user's reason.
 */
function askRevertConfirmation(
  request: RevertHunkRequest,
  plan: Extract<RevertOutcomeDto, { type: 'needs_confirmation' }>,
): Promise<void> {
  const { ui, t, path, hunks } = request;
  const reverted = revertRegionLines(t, plan.revertRegions);
  const revertedMore = revertRegionMoreText(t, plan.revertRegions);
  const staged = revertRegionLines(t, plan.overlappingStaged);
  const stagedMore = revertRegionMoreText(t, plan.overlappingStaged);
  const content: ReactNode = (
    <div>
      <div>{t('diff.revertConfirmLead', { path })}</div>
      <ul className="ag-dialog-risk-list">
        {reverted.map((region) => (
          <li key={region.key}>{region.text}</li>
        ))}
      </ul>
      {revertedMore !== null ? <div>{revertedMore}</div> : null}
      <div>{t('diff.revertConfirmStaged')}</div>
      <ul className="ag-dialog-risk-list">
        {staged.map((region) => (
          <li key={region.key}>{region.text}</li>
        ))}
      </ul>
      {stagedMore !== null ? <div>{stagedMore}</div> : null}
    </div>
  );
  // The promise settles when the dialog is gone, not when the user clicked. antd awaits
  // an async `onOk` before closing, so `afterClose` is the one point that is
  // necessarily later than the confirmed write's own result line — which is what lets
  // the caller hold its one-write-at-a-time flag for the whole lane (module doc).
  return new Promise<void>((resolve) => {
    ui.modal.confirm({
      // Plural pair: the row menu offers one hunk today, but the wire takes a list and
      // the title must not have to change when the toolbar lane grows.
      title: t('diff.revertConfirmTitle', { count: hunks.length }),
      icon: null,
      // One shared width for every risk checklist, because the longest string in this
      // dialog is the path interpolated into the lead line (lib/dialogWidth).
      width: PATH_LIST_CONFIRM_WIDTH,
      content,
      okText: t('diff.revertConfirmOk'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => requestRevert(request, true),
      afterClose: () => resolve(),
    });
  });
}

/**
 * Entry point for the row-menu affordance. The caller has already resolved WHICH
 * hunks (one hunk from a row, or the include column's plan later) and holds the
 * render's partition inputs; everything after this call is the engine's decision,
 * including whether the write is allowed at all.
 *
 * Resolves when the whole lane is over — including a confirmation dialog the user may
 * still be reading, and including a cancel. Callers that hold an "one write at a time
 * on this file" flag await this promise rather than their own dispatch, or the flag
 * drops while the file is still about to be rewritten.
 */
export function revertHunks(request: RevertHunkRequest): Promise<void> {
  return requestRevert(request, false);
}
