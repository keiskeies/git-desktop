import { useCallback, useEffect, useRef, useState } from 'react';
import { App as AntApp, Button, Input, Modal, Tooltip } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { PatchPreviewDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { GIT_INPUT_READ_DEBOUNCE_MS } from '../../lib/debounce';
import { CHANGE_BADGE, badgeClass } from '../../lib/format';
import { messageDetailOf, messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { DialogError, OptionRow } from '../common/DialogForm';
import { StatusBadge } from '../common/Ui';

export interface ApplyPatchDialogProps {
  open: boolean;
  onClose: () => void;
}

/**
 * A failure note shown by this dialog.
 *
 * The key alone is not an answer: the refusals this dialog can hit name the
 * offending paths through `ApiError.context`, and a user told "the patch
 * touches paths outside the repository" without being told *which* has nothing
 * to fix. The detail therefore travels with the key through every assignment so
 * a caller cannot drop it by accident.
 */
interface ErrorNote {
  key: string;
  detail: string | null;
}

/** The request a verdict was computed for, kept with the answer so the Apply
 *  gate can prove the verdict describes the operation about to run. */
interface PreviewState {
  patch: string;
  cached: boolean;
  threeWay: boolean;
  result: PatchPreviewDto;
}

/** Copy this dialog decides itself, as opposed to an answer the engine gave. */
const note = (key: string): ErrorNote => ({ key, detail: null });

/** An engine failure keeps its detail: the key says what went wrong, the
 *  context says where. */
const failureNote = (failure: unknown): ErrorNote => ({
  key: messageKeyOf(failure),
  detail: messageDetailOf(failure),
});

/**
 * Apply Patch (DESIGN.md 2.14.3): paste or pick a file, worktree / index / 3-way.
 *
 * The preview is what makes Apply an informed click. `git apply` is all-or-
 * nothing, so the risk being managed is not a half-applied repository but the
 * user's own certainty — and a verdict is the only honest way to give it. The
 * verdict therefore *gates* Apply rather than merely decorating the panel: an
 * Apply that has not been answered for exactly this text and these options is a
 * guess, and the dialog refuses to guess on the user's behalf.
 */
export function ApplyPatchDialog({ open, onClose }: ApplyPatchDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [text, setText] = useState('');
  const [fileHint, setFileHint] = useState<string | null>(null);
  const [cached, setCached] = useState(false);
  const [threeWay, setThreeWay] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ErrorNote | null>(null);
  const [preview, setPreview] = useState<PreviewState | null>(null);
  const [previewError, setPreviewError] = useState<ErrorNote | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const fileRef = useRef<HTMLInputElement | null>(null);
  /** Only the newest probe may write state: a slow answer about text the user
   *  has already edited must not overwrite the panel of the text on screen. */
  const previewSeq = useRef(0);

  useEffect(() => {
    if (!open) return;
    previewSeq.current += 1;
    setText('');
    setFileHint(null);
    setCached(false);
    setThreeWay(false);
    setBusy(false);
    setError(null);
    setPreview(null);
    setPreviewError(null);
    setPreviewing(false);
  }, [open]);

  const runPreview = useCallback(
    async (request: { patch: string; cached: boolean; threeWay: boolean }) => {
      if (!repoId) return;
      const seq = previewSeq.current + 1;
      previewSeq.current = seq;
      setPreviewing(true);
      setPreviewError(null);
      try {
        const result = await api.dispatch({ type: 'previewPatch', repoId, request });
        if (previewSeq.current !== seq) return;
        setPreview({ ...request, result });
      } catch (failure) {
        if (previewSeq.current !== seq) return;
        // A preview that cannot be computed is a preview that says nothing, so
        // the previous answer is dropped rather than left standing as if it
        // still applied: Apply stays unreachable until something is known.
        setPreview(null);
        setPreviewError(failureNote(failure));
      } finally {
        if (previewSeq.current === seq) setPreviewing(false);
      }
    },
    [repoId],
  );

  // Preview on settle rather than per keystroke: each answer is a git read
  // inside the repository (see `GIT_INPUT_READ_DEBOUNCE_MS` for the measured
  // cost and the shared 250 ms authority).
  useEffect(() => {
    if (!open || !repoId) return;
    if (!text.trim()) {
      previewSeq.current += 1;
      setPreview(null);
      setPreviewError(null);
      setPreviewing(false);
      return;
    }
    const request = { patch: text, cached, threeWay };
    const timer = window.setTimeout(() => void runPreview(request), GIT_INPUT_READ_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [open, repoId, text, cached, threeWay, runPreview]);

  const stale = preview !== null && (preview.patch !== text || preview.cached !== cached || preview.threeWay !== threeWay);
  const verdict = stale || !preview ? null : preview.result.verdict;
  const canApply = open && Boolean(repoId) && Boolean(text.trim()) && !busy && verdict === 'clean';

  /** Why Apply is unreachable, in one sentence the tooltip can carry. The panel
   *  states what git found; this states the rule, so the two never compete. */
  const applyBlockReason = !text.trim()
    ? note('patch.empty')
    : previewError
      ? note('patch.preview.failed')
      : stale
        ? note('patch.preview.stale')
        : !preview
          ? note('patch.preview.needFresh')
          : !canApply
            ? note('patch.preview.notClean')
            : null;

  const apply = async () => {
    if (!repoId || busy) return;
    if (!text.trim()) {
      setError(note('patch.empty'));
      return;
    }
    if (!canApply) {
      // Keyboard and programmatic paths land here too, so the guard is not only
      // the disabled attribute.
      setError(applyBlockReason ?? note('patch.preview.notClean'));
      return;
    }
    setBusy(true);
    setError(null);
    const target = repoId;
    try {
      const snapshot = await api.dispatch({
        type: 'applyPatch',
        repoId: target,
        request: { patch: text, cached, threeWay },
      });
      useAppStore.getState().applySnapshot(snapshot);
      message.success(t('patch.applied'));
      await refreshRepoState(target, { log: true });
      onClose();
    } catch (failure) {
      setError(failureNote(failure));
      await refreshRepoState(target);
      // Whatever the target looked like when the verdict was computed may no
      // longer be true: `--3way` can leave conflict content behind even though
      // the apply failed, so a verdict about the old state must not survive.
      previewSeq.current += 1;
      setPreview(null);
      setPreviewError(null);
    } finally {
      setBusy(false);
    }
  };

  const onFileChosen = async (file: File | null) => {
    if (!file) return;
    try {
      const content = await file.text();
      setText(content);
      setFileHint(t('patch.fileLoaded', { name: file.name }));
      setError(null);
    } catch {
      setError(note('patch.readFailed'));
    }
  };

  const files = preview && !stale ? preview.result.files : [];
  const summary = preview && !stale ? preview.result.summary : [];
  const conflicted = files.filter((file) => file.status === 'conflict');
  const outside = files.filter((file) => file.status === 'rejected');
  const threeWayNote = verdict === 'needs_three_way' ? t('patch.preview.needsThreeWayHint') : null;
  // Rejection wins over the other notes: the patch never reached git, so
  // explaining git's per-file semantics underneath it would be noise.
  const listNote =
    outside.length > 0
      ? t('patch.preview.outsideNote')
      : verdict === 'conflict' && threeWay
        ? t('patch.preview.threeWayConflictNote')
        : files.some((file) => file.status === 'already_applied')
          ? t('patch.preview.alreadyAppliedNote')
          : null;

  return (
    <Modal
      open={open}
      title={t('patch.title')}
      onCancel={onClose}
      width={640}
      destroyOnHidden
      footer={
        <div className="ag-patch-footer">
          <span className="ag-toolbar-spacer" />
          <Button onClick={onClose}>{t('context.cancel')}</Button>
          <Tooltip
            title={
              canApply || !applyBlockReason
                ? null
                : t(applyBlockReason.key, { defaultValue: applyBlockReason.key })
            }
          >
            <Button type="primary" loading={busy} disabled={!canApply} onClick={() => void apply()}>
              {t('patch.apply')}
            </Button>
          </Tooltip>
        </div>
      }
    >
      <div className="ag-field">
        <div className="ag-field-label">{t('patch.pasteLabel')}</div>
        <Input.TextArea
          className="ag-patch-textarea"
          rows={10}
          spellCheck={false}
          value={text}
          placeholder={t('patch.placeholder')}
          onChange={(event) => setText(event.target.value)}
        />
        <div className="ag-field-hint">
          {fileHint ? <span>{fileHint}</span> : <span>{t('patch.conflictsNote')}</span>}
        </div>
      </div>
      <div className="ag-patch-actions">
        <Button size="small" onClick={() => fileRef.current?.click()}>
          {t('patch.chooseFile')}
        </Button>
        <Button
          size="small"
          loading={previewing}
          disabled={!text.trim() || !repoId}
          onClick={() => void runPreview({ patch: text, cached, threeWay })}
        >
          {t('patch.preview.action')}
        </Button>
        <input
          ref={fileRef}
          type="file"
          accept=".patch,.diff,.txt"
          className="ag-hidden-input"
          onChange={(event) => {
            void onFileChosen(event.target.files?.[0] ?? null);
            event.target.value = '';
          }}
        />
      </div>
      {previewing && !preview && (
        <div className="ag-patch-note" role="status">
          {t('patch.preview.running')}
        </div>
      )}
      {previewError && (
        <div className="ag-patch-preview is-problem" role="alert">
          <div className="ag-patch-verdict">{t('patch.preview.failed')}</div>
          <div className="ag-patch-note">{t(previewError.key, { defaultValue: previewError.key })}</div>
          {previewError.detail ? (
            <div className="ag-form-error-detail">{previewError.detail}</div>
          ) : null}
        </div>
      )}
      {preview && (
        <div className={`ag-patch-preview ${verdict === 'clean' ? 'is-clean' : 'is-problem'}`}>
          <div className="ag-patch-preview-head">
            <div className="ag-patch-verdict" role="status" aria-live="polite">
              {stale
                ? t('patch.preview.stale')
                : verdict === 'clean'
                  ? preview.result.cached
                    ? t('patch.verdict.cleanCached')
                    : t('patch.verdict.clean')
                  : verdict === 'conflict'
                    ? t('patch.verdict.conflict')
                    : verdict === 'rejected'
                      ? t('patch.verdict.rejected')
                      : verdict === 'needs_three_way'
                        ? t('patch.verdict.needsThreeWay')
                        : t('patch.verdict.empty')}
            </div>
            {files.length > 0 && (
              <div className="ag-patch-count">
                {t('patch.preview.files', { count: files.length })}
              </div>
            )}
          </div>
          {files.length > 0 && (
            <ul className="ag-patch-files">
              {files.map((file) => (
                <li key={`${file.oldPath ?? ''}>${file.path}`} className="ag-patch-file">
                  <StatusBadge
                    badge={CHANGE_BADGE[file.kind]}
                    className={badgeClass(file.kind)}
                    title={t(`patch.kind.${file.kind}`)}
                  />
                  <span
                    className="ag-patch-file-path"
                    title={file.oldPath ? `${file.oldPath} → ${file.path}` : file.path}
                  >
                    {file.oldPath && (
                      <>
                        <span className="ag-patch-file-old">{file.oldPath}</span>
                        <span className="ag-patch-file-arrow" aria-hidden>
                          {'→'}
                        </span>
                      </>
                    )}
                    <span className="ag-patch-file-new">{file.path}</span>
                  </span>
                  <span className={`ag-patch-file-status is-${file.status}`}>
                    {t(`patch.fileStatus.${file.status}`)}
                  </span>
                  {file.status === 'rejected' ? null : file.additions === undefined ||
                    file.additions === null ? (
                    <span className="ag-patch-binary">{t('patch.preview.binary')}</span>
                  ) : (
                    <span className="ag-patch-stat">
                      <span className="is-add">+{file.additions}</span>
                      <span className="is-del">-{file.deletions ?? 0}</span>
                    </span>
                  )}
                </li>
              ))}
            </ul>
          )}
          {conflicted.length > 0 && (
            <div className="ag-patch-note">
              {conflicted.map((file) => file.path).join(', ')}
            </div>
          )}
          {threeWayNote && (
            <Button
              size="small"
              className="ag-patch-fix"
              disabled={threeWay || stale}
              onClick={() => setThreeWay(true)}
            >
              {t('patch.preview.threeWayFix')}
            </Button>
          )}
          {listNote && <div className="ag-patch-note">{listNote}</div>}
          {summary.length > 0 && (
            <details className="ag-patch-summary">
              <summary>{t('patch.preview.statLines')}</summary>
              <pre>{summary.join('\n')}</pre>
            </details>
          )}
        </div>
      )}
      <OptionRow
        checked={cached}
        label={t('patch.cached')}
        description={t('patch.cachedDesc')}
        onToggle={setCached}
      />
      <OptionRow
        checked={threeWay}
        label={t('patch.threeWay')}
        description={t('patch.threeWayDesc')}
        onToggle={setThreeWay}
      />
      <DialogError
        text={error ? t(error.key, { defaultValue: error.key }) : null}
        detail={error?.detail}
      />
    </Modal>
  );
}
