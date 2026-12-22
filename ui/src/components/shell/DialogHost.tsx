import { lazy, Suspense } from 'react';
import { useUiStore } from '../../store/uiStore';
const UpdateProjectDialog = lazy(() => import('../sync/UpdateProjectDialog').then((m) => ({ default: m.UpdateProjectDialog })));
const PushDialog = lazy(() => import('../sync/PushDialog').then((m) => ({ default: m.PushDialog })));
const CloneDialog = lazy(() => import('../clone/CloneDialog').then((m) => ({ default: m.CloneDialog })));
const InitRepoDialog = lazy(() => import('../open/InitRepoDialog').then((m) => ({ default: m.InitRepoDialog })));
const RemotesManagerDialog = lazy(() => import('../remote/RemotesManagerDialog').then((m) => ({ default: m.RemotesManagerDialog })));
const SettingsDialog = lazy(() => import('../settings/SettingsDialog').then((m) => ({ default: m.SettingsDialog })));
const IdentityDialog = lazy(() => import('../settings/IdentityDialog').then((m) => ({ default: m.IdentityDialog })));
const LoginDialog = lazy(() => import('../sync/LoginDialog').then((m) => ({ default: m.LoginDialog })));
const CommitAuthorDialog = lazy(() => import('../commit/CommitAuthorDialog').then((m) => ({ default: m.CommitAuthorDialog })));
const CompareDialog = lazy(() => import('../log/CompareDialog').then((m) => ({ default: m.CompareDialog })));
import {
  CreateTagDialog,
  NewBranchDialog,
  RenameBranchDialog,
  SetUpstreamDialog,
} from '../branch/BranchDialogs';
const StashDialog = lazy(() => import('../stash/StashDialog').then((m) => ({ default: m.StashDialog })));
const StashEntryDialog = lazy(() => import('../stash/StashEntryDialog').then((m) => ({ default: m.StashEntryDialog })));
const StashCreateBranchDialog = lazy(() =>
  import('../stash/StashCreateBranchDialog').then((m) => ({ default: m.StashCreateBranchDialog })),
);
const StashBlockedDialog = lazy(() => import('../stash/StashBlockedDialog').then((m) => ({ default: m.StashBlockedDialog })));
const ConflictEditorDialog = lazy(() => import('../conflict/ConflictEditorDialog').then((m) => ({ default: m.ConflictEditorDialog })));
const ThreeWayStageDialog = lazy(() => import('../diff/ThreeWayStageDialog').then((m) => ({ default: m.ThreeWayStageDialog })));
const InteractiveRebaseDialog = lazy(() => import('../log/InteractiveRebaseDialog').then((m) => ({ default: m.InteractiveRebaseDialog })));
const FileHistoryDialog = lazy(() => import('../log/FileHistoryDialog').then((m) => ({ default: m.FileHistoryDialog })));
const ReflogDialog = lazy(() => import('../log/ReflogDialog').then((m) => ({ default: m.ReflogDialog })));
const ApplyPatchDialog = lazy(() => import('../patch/ApplyPatchDialog').then((m) => ({ default: m.ApplyPatchDialog })));
const IgnoreFileDialog = lazy(() => import('../commit/IgnoreFileDialog').then((m) => ({ default: m.IgnoreFileDialog })));
const OperationHistoryDialog = lazy(() => import('../undo/OperationHistoryDialog').then((m) => ({ default: m.OperationHistoryDialog })));
const GitConsoleDialog = lazy(() => import('../console/GitConsoleDialog').then((m) => ({ default: m.GitConsoleDialog })));
const CheckoutBlockedDialog = lazy(() => import('../branch/CheckoutBlockedDialog').then((m) => ({ default: m.CheckoutBlockedDialog })));
const HostKeyDialog = lazy(() => import('../sync/HostKeyDialog').then((m) => ({ default: m.HostKeyDialog })));
const BaselineDialog = lazy(() => import('../diff/BaselineDialog').then((m) => ({ default: m.BaselineDialog })));
const PullMergedDialog = lazy(() => import('../sync/PullMergedDialog').then((m) => ({ default: m.PullMergedDialog })));
const WorktreeAddDialog = lazy(() => import('../worktree/WorktreeAddDialog').then((m) => ({ default: m.WorktreeAddDialog })));
const FailureDialog = lazy(() => import('../error/FailureDialog').then((m) => ({ default: m.FailureDialog })));

/** Single mount point for every dialog, driven by `uiStore.dialog`. */
export function DialogHost() {
  const dialog = useUiStore((state) => state.dialog);
  const close = useUiStore((state) => state.closeDialog);

  return (
    <Suspense fallback={null}>
    <>
      <UpdateProjectDialog
        open={dialog?.kind === 'update'}
        remote={dialog?.kind === 'update' ? dialog.remote ?? null : null}
        branch={dialog?.kind === 'update' ? dialog.branch ?? null : null}
        onClose={close}
      />
      <PushDialog
        open={dialog?.kind === 'push'}
        branch={dialog?.kind === 'push' ? dialog.branch ?? null : null}
        remote={dialog?.kind === 'push' ? dialog.remote ?? null : null}
        upToHere={dialog?.kind === 'push' ? dialog.upToHere ?? null : null}
        onClose={close}
      />
      <CloneDialog
        open={dialog?.kind === 'clone'}
        initialUrl={dialog?.kind === 'clone' ? dialog.url ?? null : null}
        onClose={close}
      />
      <InitRepoDialog open={dialog?.kind === 'initRepo'} onClose={close} />
      <RemotesManagerDialog open={dialog?.kind === 'remotes'} onClose={close} />
      <SettingsDialog
        open={dialog?.kind === 'settings'}
        section={dialog?.kind === 'settings' ? dialog.section ?? 'appearance' : 'appearance'}
        onClose={close}
      />
      <NewBranchDialog
        open={dialog?.kind === 'newBranch'}
        at={dialog?.kind === 'newBranch' ? dialog.at ?? null : null}
        name={dialog?.kind === 'newBranch' ? dialog.name ?? '' : ''}
        onClose={close}
      />
      <RenameBranchDialog
        open={dialog?.kind === 'renameBranch'}
        branch={dialog?.kind === 'renameBranch' ? dialog.name : ''}
        onClose={close}
      />
      <CreateTagDialog
        open={dialog?.kind === 'createTag'}
        at={dialog?.kind === 'createTag' ? dialog.at ?? null : null}
        name={dialog?.kind === 'createTag' ? dialog.name ?? '' : ''}
        onClose={close}
      />
      <SetUpstreamDialog
        open={dialog?.kind === 'setUpstream'}
        branch={dialog?.kind === 'setUpstream' ? dialog.branch : ''}
        onClose={close}
      />
      <StashDialog
        open={dialog?.kind === 'stash'}
        initialMessage={dialog?.kind === 'stash' ? dialog.defaultMessage ?? null : null}
        selectedPaths={dialog?.kind === 'stash' ? dialog.paths ?? null : null}
        initialScope={dialog?.kind === 'stash' ? dialog.scope ?? 'all' : 'all'}
        onClose={close}
      />
      <StashEntryDialog
        open={dialog?.kind === 'stashEntry'}
        entry={dialog?.kind === 'stashEntry' ? dialog.entry : null}
        onClose={close}
      />
      <StashCreateBranchDialog
        open={dialog?.kind === 'stashCreateBranch'}
        entry={dialog?.kind === 'stashCreateBranch' ? dialog.entry : null}
        onClose={close}
      />
      <StashBlockedDialog
        open={dialog?.kind === 'stashBlocked'}
        entry={dialog?.kind === 'stashBlocked' ? dialog.entry : null}
        pop={dialog?.kind === 'stashBlocked' ? dialog.pop : false}
        blocked={dialog?.kind === 'stashBlocked' ? dialog.blocked : null}
        onClose={close}
      />
      <WorktreeAddDialog open={dialog?.kind === 'worktreeAdd'} onClose={close} />
      <IdentityDialog
        open={dialog?.kind === 'identity'}
        onClose={close}
        onSaved={dialog?.kind === 'identity' ? dialog.retry : undefined}
      />
      <LoginDialog
        open={dialog?.kind === 'credential'}
        remote={dialog?.kind === 'credential' ? dialog.remote ?? null : null}
        onClose={close}
        onSaved={dialog?.kind === 'credential' ? dialog.retry : undefined}
      />
      <CommitAuthorDialog open={dialog?.kind === 'commitAuthor'} onClose={close} />
      <CompareDialog />
      <ConflictEditorDialog
        open={dialog?.kind === 'conflict'}
        path={dialog?.kind === 'conflict' ? dialog.path : ''}
        onClose={close}
      />
      <ThreeWayStageDialog
        open={dialog?.kind === 'threeWayStage'}
        path={dialog?.kind === 'threeWayStage' ? dialog.path : ''}
        onClose={close}
      />
      <InteractiveRebaseDialog
        open={dialog?.kind === 'interactiveRebase'}
        upstream={dialog?.kind === 'interactiveRebase' ? dialog.upstream : ''}
        entries={dialog?.kind === 'interactiveRebase' ? dialog.entries : []}
        truncated={dialog?.kind === 'interactiveRebase' ? dialog.truncated : false}
        onClose={close}
      />
      <FileHistoryDialog
        open={dialog?.kind === 'fileHistory'}
        path={dialog?.kind === 'fileHistory' ? dialog.path : ''}
        onClose={close}
      />
      <ReflogDialog open={dialog?.kind === 'reflog'} onClose={close} />
      <ApplyPatchDialog open={dialog?.kind === 'applyPatch'} onClose={close} />
      <IgnoreFileDialog
        open={dialog?.kind === 'ignoreFile'}
        address={dialog?.kind === 'ignoreFile' ? dialog.address : ''}
        originPath={dialog?.kind === 'ignoreFile' ? dialog.originPath ?? null : null}
        onClose={close}
      />
      <OperationHistoryDialog open={dialog?.kind === 'operationHistory'} onClose={close} />
      <GitConsoleDialog open={dialog?.kind === 'gitConsole'} onClose={close} />
      <CheckoutBlockedDialog
        open={dialog?.kind === 'checkoutBlocked'}
        name={dialog?.kind === 'checkoutBlocked' ? dialog.name : ''}
        plan={dialog?.kind === 'checkoutBlocked' ? dialog.plan : null}
        onClose={close}
      />
      <HostKeyDialog
        open={dialog?.kind === 'hostKey'}
        target={
          dialog?.kind === 'hostKey'
            ? { repoId: dialog.repoId ?? null, url: dialog.url ?? null }
            : null
        }
        remote={dialog?.kind === 'hostKey' ? dialog.remote ?? null : null}
        address={dialog?.kind === 'hostKey' ? dialog.url ?? null : null}
        onClose={close}
      />
      <BaselineDialog
        open={dialog?.kind === 'diffBaseline'}
        repoId={dialog?.kind === 'diffBaseline' ? dialog.repoId : ''}
        path={dialog?.kind === 'diffBaseline' ? dialog.path : ''}
        onClose={close}
      />
      <PullMergedDialog
        open={dialog?.kind === 'pullMerged'}
        merged={dialog?.kind === 'pullMerged' ? dialog.merged : null}
        onClose={close}
      />
      {/* Conditionally mounted rather than driven by an `open` prop: the dialog has
          nothing to render without its error, and the single slot already says
          whether one is present. */}
      {dialog?.kind === 'failure' ? (
        <FailureDialog
          error={dialog.error}
          context={dialog.context}
          requestId={dialog.requestId}
          onClose={close}
        />
      ) : null}
    </>
    </Suspense>
  );
}
