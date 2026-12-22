import { useEffect, useState } from 'react';
import { App as AntApp, Input, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { StashDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { messageKeyOf, refreshRepoState, validateRefName } from '../../lib/repoOps';
import { blockedOverflow, stashCreateBranchToast, stashKeptToast, type StashApplyBlocked } from '../../lib/stashOps';
import { NAME_PLACEHOLDER } from '../branch/BranchDialogs';
import { DialogBody, DialogError, Field } from '../common/DialogForm';

export interface StashCreateBranchDialogProps {
  open: boolean;
  entry: StashDto | null;
  onClose: () => void;
}

/**
 * Create Branch from Stash (DESIGN.md 2.14.1 操作). The engine creates the branch
 * at the commit the entry was made on, switches to it, and pops the entry onto it
 * — so this dialog is the one stash action that moves HEAD, and its copy says so
 * before the user commits to it (`stash.createBranchHint`).
 *
 * The failure split is deliberate. A refused switch is an ordinary failure — the
 * engine deleted the ref it had just created and HEAD never moved — so it belongs
 * in the dialog, with the field still editable. A refused *pop* is the opposite:
 * the branch exists and the user is already on it, so keeping the dialog open
 * with an error would imply nothing happened. That case closes the dialog,
 * refreshes, and warns through the toast instead.
 *
 * A blocked apply joins the first group, not the toast lane. The engine refused
 * before creating anything — no branch, no snapshot, entry untouched — so the
 * name field must stay usable for a corrected retry, and the shared dialog slot
 * cannot host the path-list modal without destroying this form (the `failure`
 * variant's note in uiStore). The refusal's path list renders inline through
 * the same `.ag-stash-blocked-*` rows the modal uses, so the two surfaces name
 * the blocking files in one voice.
 */
export function StashCreateBranchDialog({ open, entry, onClose }: StashCreateBranchDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The refusal itself, kept structured: the sentence counts `pathCount` and
  // the list must show the engine's cap-and-count honesty, not a joined blob.
  const [blocked, setBlocked] = useState<StashApplyBlocked | null>(null);

  useEffect(() => {
    if (!open) return;
    setName('');
    setBusy(false);
    setError(null);
    setBlocked(null);
  }, [open]);

  const submit = async () => {
    if (!repoId || !entry || busy) return;
    const next = name.trim();
    const invalid = validateRefName(next);
    if (invalid) {
      setError(t(invalid));
      setBlocked(null);
      return;
    }
    setBusy(true);
    setError(null);
    setBlocked(null);
    try {
      const outcome = await api.dispatch({ type: 'stashCreateBranch', repoId, id: entry.oid, name: next });
      if (outcome.type === 'blocked') {
        // Nothing happened — no branch, no switch, the entry is untouched — so
        // this stays a form problem: no snapshot to apply, no refresh, no
        // close, and the name field keeps what the user typed.
        setError(t('stash.createBranchBlocked', { count: outcome.pathCount }));
        setBlocked(outcome);
        return;
      }
      useAppStore.getState().applySnapshot(outcome.snapshot);
      // Both the entry list (a clean pop consumed it) and HEAD changed.
      await refreshRepoState(repoId, { stash: true, log: true });
      const toast = stashCreateBranchToast(outcome, next, entry.selector);
      if (toast.count === null || toast.count === 0) {
        message.success(t(toast.key, { ...toast.args }));
      } else {
        message.warning(t(toast.key, { count: toast.count, ...toast.args }));
      }
      onClose();
    } catch (failure) {
      const kept = stashKeptToast(failure);
      if (kept) {
        // HEAD moved and the entry survived: report it as a state change, not as
        // a failed form submission.
        await refreshRepoState(repoId, { stash: true, log: true });
        message.warning(t(kept.key, { ...kept.args, defaultValue: kept.key }));
        onClose();
      } else {
        setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
        setBlocked(null);
      }
    } finally {
      setBusy(false);
    }
  };

  if (!entry) return null;

  return (
    <Modal
      open={open}
      title={t('stash.createBranchTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('stash.createBranchAction')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={440}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field
          label={t('stash.createBranchName')}
          hint={t('stash.createBranchHint', { selector: entry.selector })}
        >
          <Input
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={NAME_PLACEHOLDER}
            spellCheck={false}
          />
        </Field>
        <DialogError text={error} />
        {blocked ? (
          <div className="ag-stash-blocked-list">
            {blocked.paths.map((path) => (
              <div key={path} className="ag-stash-blocked-row" title={path}>
                <span className="ag-stash-blocked-path">{path}</span>
              </div>
            ))}
          </div>
        ) : null}
        {blocked && blockedOverflow(blocked) > 0 ? (
          <div className="ag-stash-blocked-more">
            {t('stash.blockedMorePaths', { count: blockedOverflow(blocked) })}
          </div>
        ) : null}
      </DialogBody>
    </Modal>
  );
}
