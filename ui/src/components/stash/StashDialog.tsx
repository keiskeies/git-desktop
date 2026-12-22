import { useEffect, useState } from 'react';
import { App as AntApp, Input, Modal, Radio } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { defaultStashMessage, messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';

export interface StashDialogProps {
  open: boolean;
  initialMessage: string | null;
  /** The caller's current selection in the changes list, empty when nothing is selected. */
  selectedPaths: string[] | null;
  /** Scope the entry point meant: the toolbar parks everything, a file context menu means the click. */
  initialScope: 'all' | 'selected';
  onClose: () => void;
}

/**
 * Stash dialog (DESIGN.md 2.14.1 创建 + 进阶「Stash 选中文件 / Keep index」).
 *
 * Scope is an explicit radio rather than "paths if the selection happens to be
 * non-empty": a right-click on two files must not silently become a whole-tree
 * stash the moment the user edits the form, and a toolbar click with a stale
 * selection must not silently park only those files. The count under the option
 * states what the user is about to do in their own terms.
 *
 * `Keep staged changes` and the selected-files scope are constrained by the
 * engine, not by this form: measured on git 2.56.0.windows.2, `--keep-index
 * --include-untracked` *with* a pathspec exits 128 after already creating the
 * entry and clearing the files, so the engine refuses the triple up front
 * (`StashPushRequest::validate`, 2.10.3 预检失败不发命令). The form mirrors that
 * exact rule — every pairwise combination is legal, so none of them is
 * restricted here — and disables the keep-index row with the engine's own
 * sentence as the reason, rather than letting the user discover the partial
 * state by submitting.
 */
export function StashDialog({
  open,
  initialMessage,
  selectedPaths,
  initialScope,
  onClose,
}: StashDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const headBranch = useAppStore((state) => selectActiveRepo(state)?.snapshot?.headBranch ?? null);

  const [stashMessage, setStashMessage] = useState('');
  const [includeUntracked, setIncludeUntracked] = useState(false);
  const [keepIndex, setKeepIndex] = useState(false);
  const [scope, setScope] = useState<'all' | 'selected'>('all');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const paths = selectedPaths ?? [];
  const keepIndexBlocked = scope === 'selected' && includeUntracked;

  useEffect(() => {
    if (!open) return;
    setStashMessage(initialMessage ?? defaultStashMessage(headBranch));
    setIncludeUntracked(false);
    setKeepIndex(false);
    // Only offer the scope the entry point can actually mean: with nothing
    // selected there is no "selected files" to stash, so the radio would be a
    // dead option that produces `stash.empty_scope`.
    setScope(initialScope === 'selected' && paths.length > 0 ? 'selected' : 'all');
    setBusy(false);
    setError(null);
  }, [open, initialMessage, headBranch, initialScope, paths.length]);

  // The engine's refusal order is what the user sees: when the combination turns
  // illegal, keep-index releases rather than sitting checked-but-inert, because a
  // checked box the user believes will apply is exactly the surprise the engine
  // refuses to produce at command level.
  useEffect(() => {
    if (keepIndexBlocked) setKeepIndex(false);
  }, [keepIndexBlocked]);

  const submit = async () => {
    if (!repoId || busy) return;
    const scoped = scope === 'selected';
    setBusy(true);
    setError(null);
    try {
      const snapshot = await api.dispatch({
        type: 'stashPush',
        repoId,
        message: stashMessage.trim() ? stashMessage.trim() : null,
        includeUntracked,
        paths: scoped ? paths : [],
        keepIndex: scoped ? false : keepIndex,
      });
      useAppStore.getState().applySnapshot(snapshot);
      message.success(t('stash.created'));
      await refreshRepoState(repoId, { stash: true });
      onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  const scoped = scope === 'selected';

  return (
    <Modal
      open={open}
      title={t('stash.createTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('stash.action')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={460}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field label={t('stash.messageLabel')} hint={t('stash.messageHint')}>
          <Input
            autoFocus
            value={stashMessage}
            onChange={(event) => setStashMessage(event.target.value)}
            placeholder={defaultStashMessage(headBranch)}
          />
        </Field>
        {paths.length > 0 ? (
          <Field label={t('stash.scopeLabel')}>
            <Radio.Group
              value={scope}
              onChange={(event) => setScope(event.target.value as 'all' | 'selected')}
            >
              <Radio value="all">{t('stash.scopeAll')}</Radio>
              <Radio value="selected">{t('stash.scopeSelected')}</Radio>
            </Radio.Group>
            <div className="ag-field-hint">
              {scoped
                ? t('stash.scopeSelectedCount', { count: paths.length })
                : t('stash.scopeAllDesc')}
            </div>
          </Field>
        ) : null}
        <OptionRow
          checked={includeUntracked}
          label={t('stash.includeUntracked')}
          description={t('stash.includeUntrackedDesc')}
          onToggle={setIncludeUntracked}
        />
        <OptionRow
          checked={keepIndex}
          label={t('stash.keepIndex')}
          description={t('stash.keepIndexDesc')}
          disabled={keepIndexBlocked}
          disabledReason={t('stash.keep_index_conflict', {
            defaultValue: 'stash.keep_index_conflict',
          })}
          onToggle={setKeepIndex}
        />
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}
