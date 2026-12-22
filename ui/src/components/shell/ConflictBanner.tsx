import { useState } from 'react';
import { App as AntApp, Button, Input, Modal, Tooltip } from 'antd';
import { WarningOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useOpsStore } from '../../store/opsStore';
import { useUiStore } from '../../store/uiStore';
import { useExternalMerge } from '../../lib/externalRoles';
import { ROW_HINT_SEPARATOR } from '../../lib/format';
import {
  confirmAbortOperation,
  confirmRebaseStep,
  conflictOperationName,
  continueDialogCopy,
  rebasePauseNotice,
  runContinueOperation,
  runRebaseStep,
  type RebaseStepCommand,
} from '../../lib/conflictOps';
import { BatchScanDialog } from '../conflict/BatchScanDialog';

/**
 * Operation banner for merge / rebase / cherry-pick / revert / conflicts
 * (DESIGN.md 2.10.2). Continue / Skip / Abort map onto the matching backend
 * command; "Resolve Conflicts" opens the three-way editor, and the merge-tool
 * button hands the first conflicted file to the user's external merge tool
 * (2.14.4) through the preview → confirm → launch flow, which is where the
 * trust gate and the command-line disclosure live.
 */
export function ConflictBanner() {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const repoId = repo?.repoId ?? null;
  const state = useOpsStore((store) => (repoId ? store.states[repoId] ?? null : null));
  const openDialog = useUiStore((store) => store.openDialog);
  // Hook rules: composed before the early return below. An unconfigured merge
  // tool is not hidden here — the hook answers with the notice that links
  // straight to the Tools settings, which beats a button that does nothing.
  const openMergeTool = useExternalMerge();

  const [continueOpen, setContinueOpen] = useState(false);
  const [continueMessage, setContinueMessage] = useState('');
  const [busy, setBusy] = useState(false);
  // The batch-scan panel is local state rather than a `DialogRequest` kind on
  // purpose: uiStore's single `dialog` slot would evict whichever dialog is
  // already open, and this panel is designed to hand off *to* the editor —
  // closing itself and opening the editor in one click, not swapping slots.
  const [scanOpen, setScanOpen] = useState(false);

  if (!repoId || !state) return null;
  const active = state.merge || state.rebase || state.cherryPick || state.revert || state.conflicts;
  if (!active) return null;

  const conflicts = (repo?.snapshot?.changes ?? []).filter((change) => change.kind === 'conflict');
  const operation = conflictOperationName(t, state);
  // Every action lane lives in lib/conflictOps.ts, shared with the commit panel's
  // Merge-Conflicts node menu (2.12.4) — one dispatch truth for both surfaces.
  const host = { t, message, setBusy };

  // Skip and Abort go through the pause guard; Continue never does (it discards
  // nothing). The banner owns the modal, so it passes its own `modal.confirm`, and the
  // snapshot's rows so a Skip that would cost more than the dropped commit can name them
  // — the same rows the engine's own guard counts (`rebaseStepRiskPaths`).
  const step = (command: RebaseStepCommand) =>
    confirmRebaseStep(host, repoId, command, state.rebasePause, (options) => modal.confirm(options), repo?.snapshot?.changes ?? []);

  // The engine's own sentence for *which* pause this is, plus the position in the
  // todo list. `rebase: true` alone cannot say whether the sequencer stopped or is
  // replaying, and the two need different answers — the count line below is about
  // files, which is a different question, so the notice is its own line.
  const pauseNotice = rebasePauseNotice(t, state);

  // The secondary line answers "where am I, and what is left", in the order a user
  // acts on it: the files still blocking (they have buttons beside this line), then
  // the engine's pause sentence, then the position in the todo list. The pause label
  // is dropped when conflicted files are already listed — `conflict.files` plus the
  // Resolve buttons say the same thing in the language of the controls — while the
  // counter stays, because "step 2 of 5" is the one figure a file count cannot give.
  const secondaryFragments: string[] = [];
  if (conflicts.length > 0) secondaryFragments.push(t('conflict.files', { count: conflicts.length }));
  if (pauseNotice) {
    if (conflicts.length === 0) secondaryFragments.push(pauseNotice.label);
    if (pauseNotice.progress) secondaryFragments.push(pauseNotice.progress);
  }
  const secondaryLine = secondaryFragments.join(ROW_HINT_SEPARATOR);

  const continueOperation = () => runContinueOperation(host, { setOpen: setContinueOpen, setMessage: setContinueMessage }, repoId, continueMessage);

  // Bound through an arrow: AntD's instance methods may close over the modal
  // context, so the runner must receive a plain function, not a detached method.
  const abortOperation = () => confirmAbortOperation(host, repoId, operation, (options) => modal.confirm(options));
  const dialog = continueDialogCopy(t, operation);

  const resolveConflicts = () => {
    const first = conflicts[0];
    if (first) openDialog({ kind: 'conflict', path: first.path });
  };

  // Same first-file rule as the built-in resolver: the external tool takes one
  // file's three stages, and cycling files stays inside the tool or the dialog.
  const mergeExternally = () => {
    const first = conflicts[0];
    if (first && repoId) openMergeTool(repoId, first.path);
  };

  return (
    <>
      <div className="ag-conflict-banner" role="alert">
        <WarningOutlined className="ag-conflict-icon" />
        <div className="ag-conflict-text">
          <strong>{t('conflict.inProgress', { operation })}</strong>
          {secondaryLine ? (
            <span className="ag-conflict-count">{secondaryLine}</span>
          ) : (
            // The two labels are interpolated rather than written into the sentence: this
            // branch is reached precisely when the buttons this notice renders are the whole
            // answer, and a hint that named a control in another words would stop pointing
            // at it the moment a locale renamed it. Continue and Abort are the pair every
            // operation state offers — rebase adds Skip beside them, which is why the
            // sentence names two options instead of claiming there are only two.
            // A named rebase pause never reaches here (it fills the line above), which is
            // the point: at an `edit` stop the buttons are *not* the whole answer, the user
            // is expected to change the commit first.
            <span className="ag-conflict-count">
              {t('conflict.noFilesToResolve', {
                continueLabel: t('conflict.continue'),
                abortLabel: t('conflict.abort'),
              })}
            </span>
          )}
        </div>
        <div className="ag-conflict-actions">
          {conflicts.length > 0 ? (
            <Button size="small" disabled={busy} onClick={resolveConflicts}>
              {t('conflict.resolveFirst')}
            </Button>
          ) : null}
          {conflicts.length > 0 ? (
            <Button size="small" disabled={busy} onClick={mergeExternally}>
              {t('context.openMergeTool')}
            </Button>
          ) : null}
          {conflicts.length > 0 ? (
            // Repo-level entry for the batch scan (登记项 ⑥). Deliberately not
            // in the per-file context menus: the scan answers "what could a
            // batch pass take across the whole repo", a question one file
            // cannot ask. It reads nothing but the engine's scan and writes
            // nothing — every adoption still goes through the editor.
            <Button size="small" disabled={busy} onClick={() => setScanOpen(true)}>
              {t('conflict.batchScanEntry')}
            </Button>
          ) : null}
          {state.rebase ? (
            <>
              <Button size="small" type="primary" disabled={busy} onClick={() => void runRebaseStep(host, repoId, 'rebaseContinue')}>
                {t('conflict.continue')}
              </Button>
              <Button size="small" disabled={busy} onClick={() => void step('rebaseSkip')}>
                {t('conflict.skip')}
              </Button>
              <Button size="small" danger disabled={busy} onClick={() => void step('rebaseAbort')}>
                {t('conflict.abort')}
              </Button>
            </>
          ) : (
            <>
              <Tooltip title={conflicts.length > 0 ? t('conflict.continueBlocked') : undefined}>
                <span>
                  <Button
                    size="small"
                    type="primary"
                    disabled={busy || conflicts.length > 0}
                    onClick={() => setContinueOpen(true)}
                  >
                    {t('conflict.continue')}
                  </Button>
                </span>
              </Tooltip>
              <Button size="small" danger disabled={busy} onClick={abortOperation}>
                {t('conflict.abort')}
              </Button>
            </>
          )}
        </div>
      </div>

      <Modal
        open={continueOpen}
        title={dialog.title}
        onCancel={() => setContinueOpen(false)}
        onOk={() => void continueOperation()}
        okText={dialog.okText}
        cancelText={dialog.cancelText}
        confirmLoading={busy}
        destroyOnHidden
        width={460}
      >
        <div className="ag-field">
          <div className="ag-field-label">{dialog.messageLabel}</div>
          <Input
            value={continueMessage}
            placeholder={dialog.placeholder}
            onChange={(event) => setContinueMessage(event.target.value)}
            onPressEnter={() => {
              if (!busy) void continueOperation();
            }}
          />
          <div className="ag-field-hint">{dialog.hint}</div>
        </div>
      </Modal>

      <BatchScanDialog open={scanOpen} repoId={repoId} onClose={() => setScanOpen(false)} />
    </>
  );
}
