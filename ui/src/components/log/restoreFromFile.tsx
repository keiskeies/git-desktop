import type { ReactNode } from 'react';
import type { TFunction } from 'i18next';
import { App } from 'antd';
import type { RestoreOutcomeDto } from '../../api/types';
import { api } from '../../api/commands';
import { PATH_LIST_CONFIRM_WIDTH } from '../../lib/dialogWidth';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { shortHash } from '../../lib/format';

/**
 * 「恢复/更新」 (DESIGN.md 2.4.3 toolbar `?`): put one commit's version of one
 * file back into the worktree (staged too), from the commit-details surface.
 *
 * This module mirrors — deliberately does not re-invent — the confirmation and risk
 * presentation of `FileHistoryDialog`'s 「取得此版本」 (brief §3: 「照抄它的确认与风险呈现
 * 口径，不要另起一套」). It cannot import that component's copy (it lives in the
 * `fileHistory` namespace module, which this lane does not own), so the `log.*` keys here
 * carry the same wording shape and reuse the same engine copy (`restore.missing_in_commit`,
 * `restore.not_a_file` from engineMessages).
 *
 * The decision authority is the engine: every outcome of `restoreFromCommit` is rendered,
 * including `empty_selection`, because the UI must not pretend its own guards are the
 * guard (same stance as FileHistoryDialog's `renderOutcome`).
 */

/** The `modal`/`message` handles from `App.useApp()`. */
type AppUi = Pick<ReturnType<typeof App.useApp>, 'modal' | 'message'>;


/**
 * Ask the engine for one file of one commit, then present its answer. The second call
 * (after the user accepts the risk) is the *identical* request with `confirm: true` —
 * the engine re-decides from live state; this is not a UI-side bypass.
 */
async function restoreFiles(
  ui: AppUi,
  t: TFunction,
  repoId: string,
  commitId: string,
  paths: string[],
  confirm: boolean,
): Promise<void> {
  try {
    const outcome = await api.dispatch({
      type: 'restoreFromCommit',
      repoId,
      commit: commitId,
      paths,
      confirm,
    });
    renderRestoreOutcome(ui, t, repoId, commitId, paths, outcome);
  } catch (failure: unknown) {
    // Errors ride the engine's key channel (invalid oid/path, refusals that *are*
    // errors); key first, raw key only as the last-resort default — same display rule
    // as every other dispatch surface.
    const key = messageKeyOf(failure);
    ui.message.error(t(key, { defaultValue: key }));
  }
}

function renderRestoreOutcome(
  ui: AppUi,
  t: TFunction,
  repoId: string,
  commitId: string,
  paths: string[],
  outcome: RestoreOutcomeDto,
): void {
  switch (outcome.type) {
    case 'empty_selection':
      // The engine's own answer to an empty selection; shown, not swallowed.
      ui.message.warning(t('log.restoreTakeEmpty'));
      return;
    case 'unusable': {
      // Each group answers exactly one engine key: absent paths →
      // `restore.missing_in_commit`, folder/submodule paths → `restore.not_a_file`.
      const parts: string[] = [];
      if (outcome.missing.length > 0) {
        parts.push(`${t('restore.missing_in_commit')}: ${outcome.missing.join(', ')}`);
      }
      if (outcome.notFiles.length > 0) {
        parts.push(`${t('restore.not_a_file')}: ${outcome.notFiles.join(', ')}`);
      }
      ui.message.warning(parts.join('\n'));
      return;
    }
    case 'refused':
      // One reason key shared by every listed path (assess short-circuits per class).
      ui.message.warning(`${t(outcome.reasonKey)}: ${outcome.paths.join(', ')}`);
      return;
    case 'needs_confirmation':
      askRestoreConfirmation(ui, t, repoId, commitId, paths, outcome);
      return;
    case 'done':
      // `written` is the engine's plan number, never a UI-side count. The stash lane
      // needs the stash list re-read and open tabs invalidated — refreshRepoState's job.
      ui.message.success(t('log.restoreTakeDone', { count: outcome.written }));
      void refreshRepoState(repoId, { stash: outcome.stashed });
      return;
  }
}

/**
 * The confirmation the engine asked for. The blocked list is the engine's capped preview
 * plus its honest total (`truncated` forces the tail so a capped list never reads as
 * complete); `creates` gets a count line, not a list — appearing files are
 * non-destructive and would dilute the yes/no question. 「保留副本并继续」 re-sends the
 * identical request with permission granted. All shape and wording follows
 * FileHistoryDialog's `askConfirmation` on purpose.
 */
function askRestoreConfirmation(
  ui: AppUi,
  t: TFunction,
  repoId: string,
  commitId: string,
  paths: string[],
  plan: Extract<RestoreOutcomeDto, { type: 'needs_confirmation' }>,
): void {
  const remaining = Math.max(0, plan.blockedCount - plan.blocked.length);
  const content: ReactNode = (
    <div>
      <div>{t('log.restoreRiskLead')}</div>
      <ul className="ag-dialog-risk-list">
        {plan.blocked.map((row) => (
          <li key={row.path}>{row.path}</li>
        ))}
      </ul>
      {plan.truncated ? <div>{t('log.restoreTakeMore', { count: remaining })}</div> : null}
      {plan.creates.length > 0 ? <div>{t('log.restoreTakeCreates', { count: plan.creates.length })}</div> : null}
      <div>{t('log.restoreTakeStashNote')}</div>
    </div>
  );
  ui.modal.confirm({
    title: t('log.restoreTakeConfirmTitle', { hash: shortHash(commitId) }),
    icon: null,
    // Path-list confirm: one shared width for every risk checklist (lib/dialogWidth).
    width: PATH_LIST_CONFIRM_WIDTH,
    content,
    okText: t('log.restoreTakeConfirmOk'),
    cancelText: t('context.cancel'),
    onOk: () => restoreFiles(ui, t, repoId, commitId, paths, true),
  });
}

/**
 * Entry point for the toolbar/row affordance: starts the engine-gated flow for the given
 * paths of one commit (one path from the row menu, every restorable path of the commit
 * from the toolbar — still a single dispatch, never a per-file loop). Callers disable the
 * affordance themselves only where the *engine* has no path at all — a file the commit
 * deleted is not in that commit's tree, so the request could only ever come back
 * `unusable.missing` (`restore.missing_in_commit`); FileHistoryDialog needs no such guard
 * because its list only contains commits that touched the file. Everything else (unmerged
 * local work, hook policy) stays the engine's call via needs_confirmation/refused.
 */
export function restoreFilesFromCommit(
  ui: AppUi,
  t: TFunction,
  repoId: string,
  commitId: string,
  paths: string[],
): void {
  void restoreFiles(ui, t, repoId, commitId, paths, false);
}
