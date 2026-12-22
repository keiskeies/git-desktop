import { api } from '../api/commands';
import { messageKeyOf, refreshRepoState } from './repoOps';
import { offerUndo } from './undo';

/**
 * The message key the engine answers when a plain delete meets an unmerged
 * branch. It is that exact string by construction: core/src/engine/git2.rs
 * delete_branch builds GitError::new(E_BRANCH_NOT_MERGED, "branch.not_merged")
 * — the second argument is the messageKey — and E_BRANCH_NOT_MERGED itself is
 * the literal "E_BRANCH_NOT_MERGED" (core/src/ports/mod.rs).
 */
const BRANCH_NOT_MERGED_KEY = 'branch.not_merged';

/**
 * What the ladder borrows from the host: the active-language translator and the
 * app-scoped modal. Injected rather than imported because no global modal
 * singleton exists in this app — components reach theirs through AntApp.useApp,
 * so the lib stays host-free (the lib/*Dialog host-param pattern) and unit-
 * testable. t is structurally compatible with react-i18next's TFunction.
 */
export interface DeleteBranchUi {
  t: (key: string, options?: Record<string, unknown>) => string;
  confirm: (options: {
    title: string;
    content: string;
    okText: string;
    cancelText: string;
    okButtonProps: { danger: true };
    onOk: () => Promise<void>;
    onCancel: () => void;
  }) => unknown;
}

/**
 * What "delete a local branch" did. `cancelled` exists so a host never reports
 * success for an action that did not happen: both hosts' run() fires the success
 * toast whenever the action resolves, so a void-returning cancel would announce
 * "Deleted branch" for a delete the user just refused (same refusal-as-value
 * posture as checkoutOps' SmartCheckoutResult).
 */
export type DeleteBranchOutcome = { kind: 'deleted' } | { kind: 'cancelled' };

/**
 * The one code path for "delete a local branch, then offer it back" (2.9.4):
 * BranchPane's tree menu and TitleBar's branch menu are two hosts of this step
 * and must not drift (the D32 class of defect — capability paid for engine-side,
 * entry point missing UI-side). Owns the dispatch, the post-delete refresh and
 * the undo offer; errors propagate so the host's error lane keeps its wording
 * and a failed delete never reaches the offer.
 *
 * Refuse-first ladder: the first dispatch always asks for the plain delete,
 * exactly as before. Only when the engine answers `branch.not_merged` does this
 * helper open a danger confirmation that offers force — the refusal itself is
 * the proof the branch is unmerged, so the destructive prompt is always about a
 * branch that really is unmerged, never a guess. The ordinary path therefore
 * keeps its zero friction (no pre-emptive force toggle in any menu), and the
 * engine's own sentence ("use force delete to remove it", engineMessages
 * `branch.not_merged`) finally has something behind it. Same posture as
 * RecoveryDto.destructive (core/src/api/mod.rs: the engine marks what is
 * irreversible; the UI asks only about that).
 */
export async function deleteLocalBranch(repoId: string, name: string, ui: DeleteBranchUi): Promise<DeleteBranchOutcome> {
  // Freshness-gate anchor for offerUndo: read before issuing the mutation —
  // a post-await stamp makes the gate vacuous (lib/undo.ts). The force re-run
  // shares this stamp; it is the same user intent, and a later stamp would
  // only weaken the gate.
  const startedAtMs = Date.now();
  const succeed = async (): Promise<DeleteBranchOutcome> => {
    // Refresh before offer, matching CommitListPane.runAction: the badge must
    // not appear over panes still listing the deleted branch.
    await refreshRepoState(repoId);
    // One offer covers both force modes: `force` only toggles git's
    // not-yet-merged guard, while with_undo's before-snapshot captures the ref
    // before either delete runs (core/src/app/router.rs delete_branch), and
    // restore_refs recreates a missing branch (core/src/app/session.rs).
    await offerUndo(repoId, ['delete_branch'], startedAtMs);
    return { kind: 'deleted' };
  };
  try {
    await api.dispatch({ type: 'deleteBranch', repoId, name, force: false });
  } catch (error) {
    // Every other failure keeps travelling unchanged to the host's error lane;
    // a refusal that is not this one must not be re-asked about.
    if (messageKeyOf(error) !== BRANCH_NOT_MERGED_KEY) {
      throw error;
    }
    let forceFailure: unknown = null;
    const forced = await new Promise<'ok' | 'cancelled' | 'failed'>((resolve) => {
      // Settle-once because AntD fires onCancel for the cancel button, the mask
      // and the X alike, and each of those dismissals is terminal — the promise
      // must not stay pending after one (conflictOps runAcceptFileSideResolution).
      let settled = false;
      const settle = (outcome: 'ok' | 'cancelled' | 'failed') => {
        if (!settled) {
          settled = true;
          resolve(outcome);
        }
      };
      ui.confirm({
        title: ui.t('branch.forceDeleteTitle', { name }),
        // The body opens with the branch name too (both locales interpolate
        // {{name}}), so it must ride the same options the title gets.
        content: ui.t('branch.forceDeleteBody', { name }),
        okText: ui.t('branch.forceDeleteOk'),
        cancelText: ui.t('context.cancel'),
        okButtonProps: { danger: true },
        onOk: async () => {
          try {
            await api.dispatch({ type: 'deleteBranch', repoId, name, force: true });
            settle('ok');
          } catch (failure) {
            // Swallow here so the dialog closes (a rejected onOk leaves it open
            // with no explanation); the captured failure is rethrown below so
            // the host's error lane reports the force failure's own wording,
            // not the original refusal's (conflictOps confirmRebaseStep).
            forceFailure = failure;
            settle('failed');
          }
        },
        // Dismissal dispatches nothing: the branch stays exactly where the
        // engine said it must.
        onCancel: () => settle('cancelled'),
      });
    });
    if (forced === 'cancelled') {
      return { kind: 'cancelled' };
    }
    if (forced === 'failed') {
      // Rethrown unchanged past the settle gate: deleteLocalBranch rejects with
      // the force failure, so the host keeps its error wording, refresh and
      // recovery lane, and never reaches the undo offer or the success toast.
      throw forceFailure;
    }
    return await succeed();
  }
  return await succeed();
}

/**
 * The one code path for "force-push the current branch with a lease"
 * (DESIGN.md 2.10.4 rewrite class). Lives here rather than inline in
 * TitleBar because the status-bar contract test (statusbar-menus.test.ts)
 * forbids a bare `type: 'push'` dispatch in the shell chrome, and BranchPane's
 * per-branch entry must not drift from the TitleBar entry (same D32 rule as
 * deleteLocalBranch). The engine only runs the protected-branch guard when
 * force_with_lease is set (core/src/app/router.rs push), so this call may
 * legitimately be rejected; the host's error lane keeps the engine wording.
 * No undo offer: a push moved a remote ref, which with_undo cannot revert
 * (2.9.4 scope is local HEAD/ref moves).
 */
export async function forcePushWithLease(repoId: string, branch: string): Promise<void> {
  // Same literal option shape as CommitPanel.pushExistingCommit: the payload
  // is static, so no PushOptions import is needed at the call sites.
  const result = await api.dispatch({
    type: 'push',
    repoId,
    options: { remote: null, branch, setUpstream: false, forceWithLease: true, tags: 'none' },
  });
  // A failed push arrives as PushResultDto.pushError, not as a rejected call
  // (CommitPanel.pushExistingCommit precedent); re-throw so the host's
  // messageKeyOf lane shows the engine message.
  if (result.push === 'failed') {
    throw result.pushError ?? { code: 'E_PUSH_FAILED', messageKey: 'push.failed' };
  }
  await refreshRepoState(repoId);
}
