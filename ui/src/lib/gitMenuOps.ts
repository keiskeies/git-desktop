/**
 * The Git-status menu behaviour shared by the two DESIGN.md 2.12.3 rows that open
 * it — 「状态栏 Git 状态」(shell/StatusBar) and 「↑/↓ 计数」(shell/TitleBar).
 *
 * One module because D48 ① has already registered what two copies of one entry
 * point become: the fetch pipeline below used to live inside TitleBar and is moved
 * out here *unchanged*, and the Pull/Push rows are built here so both menus open
 * the same dialogs. The dialogs carry the strategy choice and the credential lane
 * (D36/D48) — a menu that dispatched pull or push directly would move the user
 * from the protected channel to the unprotected one, so the row actions are only
 * ever `openDialog`.
 */

import type { ReactNode } from 'react';
import { api } from '../api/commands';
import type { BranchTreeDto } from '../api/types';
import type { DialogRequest } from '../store/uiStore';
import { item, type MenuEntry } from '../components/common/ContextMenu';
import { offerCredentialLogin, offerCredentialLoginForFailed } from './authOps';
import { reportFetch } from './fetchOps';
import { offerRecovery } from './recoveryOps';
import { messageKeyOf, refreshRepoState } from './repoOps';

/**
 * The slice of the AntD app context this module talks through, plus `t`. Shaped
 * like {@link ./fetchOps#FetchReportDeps} (plus `message.error`) for the same
 * reason: the instances come from `App.useApp()`, which is per-component, so the
 * caller injects them instead of this module importing an AntD singleton.
 */
export interface GitOpsUi {
  t: (key: string, options?: Record<string, unknown>) => string;
  message: { success: (content: ReactNode) => void; error: (content: ReactNode) => void };
  notification: { warning: (config: { message: ReactNode; description?: ReactNode; duration?: number }) => void };
}

/**
 * Fetch cannot go through a generic `run`: that takes the success sentence before
 * the call happens, while the honest sentence depends on what the fetch actually
 * did (one remote or every remote, whether anything failed, whether it was
 * stopped). The engine picks the sentence; see lib/fetchOps.
 *
 * Exported as a free function — not kept inside TitleBar — because the status-bar
 * menu (2.12.3 「状态栏 Git 状态」) runs the *same* fetch, and one entry point
 * with two implementations is the drift D48 ① registered.
 */
export function runSharedFetch(repoId: string, ui: GitOpsUi): void {
  const { t, message, notification } = ui;
  // Named so the login dialog's retry re-runs this exact behaviour — report
  // and refresh included — instead of a guessed re-dispatch.
  const run = () => {
    void api
      .dispatch({ type: 'fetch', repoId })
      .then(
        (result) => {
          reportFetch(result, { t, message, notification });
          // A run that completed *around* a refused remote reports it as a
          // value, not a throw — the login dialog still owns that case.
          offerCredentialLoginForFailed(result.failed, run);
        },
        (failure: unknown) => {
          if (offerCredentialLogin(failure, run)) return;
          // No `successKey`: the engine picks the fetch sentence (`reportFetch`),
          // so the retry replays the whole run and gets its own honest report.
          if (
            offerRecovery(failure, {
              repoId,
              operation: 'failure.op.fetchAll',
              retry: async () => {
                const result = await api.dispatch({ type: 'fetch', repoId });
                reportFetch(result, { t, message, notification });
                await refreshRepoState(repoId);
              },
            })
          ) {
            return;
          }
          const key = messageKeyOf(failure);
          message.error(t(key, { defaultValue: key }));
        },
      )
      // Both paths refresh: a run that ends in an error can still have written refs, and
      // the divergence badges next to the branch name are what a fetch changes.
      .finally(() => {
        void refreshRepoState(repoId);
      });
  };
  run();
}

/**
 * Whether the menus can tell anything about the current branch's upstream, judged
 * only from the snapshot/branchTree already in memory — the status bar is
 * permanent chrome, so gating must never fire a read request of its own (an extra
 * request there is a per-frame cost), and `branchTree === null` is 「not yet
 * known」 (the Log window has not loaded the tree yet), never 「no upstream」.
 *
 * And no entry is ever *disabled* over this state, because measured behaviour
 * (git 2.56.0.windows.2, isolated config, a branch with no upstream configured)
 * says 「no upstream」 is not a reason: `git fetch` exits 0 — fetch updates
 * remotes, not the branch's tracking ref — and the Update dialog presents the
 * no-upstream pull as usable (`sync.noUpstreamHint` is the dialog's own visible
 * line; naming a remote/branch works without an upstream, and the dialog's
 * remote/branch-free path keeps `git pull`'s tracking behaviour). Greying Pull or
 * Fetch here would be the false reason D32 forbids *and* would contradict the
 * dialog that offers the same operation. The state therefore only picks the
 * tooltip: 'unknown' says the branch tree is still loading (so a user who never
 * opened Log is not blocked by a made-up reason), 'none' repeats the dialog's own
 * hint verbatim instead of inventing a second sentence.
 */
export type SyncUpstreamState = 'unknown' | 'none' | 'known';

export function upstreamStateOf(branchTree: BranchTreeDto | null): SyncUpstreamState {
  if (branchTree === null) return 'unknown';
  return branchTree.local.some((branch) => branch.isHead && branch.upstream) ? 'known' : 'none';
}

export interface SyncMenuDeps extends GitOpsUi {
  repoId: string;
  /** False only on the first frames, before the active repo's snapshot has arrived. */
  snapshotReady: boolean;
  upstream: SyncUpstreamState;
  /** The two spec rows word the same action differently: 「Fetch」 vs 「Fetch Now」. */
  fetchLabel: string;
  openDialog: (request: DialogRequest) => void;
}

/**
 * The three remote-touching rows, in DESIGN table order. The spec rows say
 * 「Pull」/「Push」; the labels reuse `branchMenu`'s existing copy because the
 * trailing ellipsis is this app's established "opens a dialog" signal, and two
 * sentences for one action would be two sources of copy.
 *
 * `snapshotReady === false` is the only disabled state: every action *exists* at
 * that point, it just has nothing to act on yet, so the rows go grey with the
 * reason in the hint rather than firing a dispatch that must fail.
 */
export function syncMenuEntries(deps: SyncMenuDeps): MenuEntry[] {
  const { repoId, snapshotReady, upstream, fetchLabel, openDialog, t } = deps;
  const loadingHint = snapshotReady ? undefined : t('status.noSnapshot');
  const pullHint = !snapshotReady
    ? t('status.noSnapshot')
    : upstream === 'unknown'
      ? t('status.upstreamLoading')
      : upstream === 'none'
        ? t('sync.noUpstreamHint')
        : undefined;
  return [
    // Fetch keeps no upstream hint on purpose: the probe above says upstreams are
    // irrelevant to it, and a hint would state a dependency that does not exist.
    item({ id: 'fetch', label: fetchLabel, disabled: !snapshotReady, hint: loadingHint, onSelect: () => runSharedFetch(repoId, deps) }),
    item({ id: 'pull', label: t('sync.updateMenu'), disabled: !snapshotReady, hint: pullHint, onSelect: () => openDialog({ kind: 'update' }) }),
    item({ id: 'push', label: t('sync.pushMenu'), disabled: !snapshotReady, hint: loadingHint, onSelect: () => openDialog({ kind: 'push' }) }),
  ];
}
