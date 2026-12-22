import { useEffect, useState } from 'react';
import { Input, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../store/appStore';
import { useUiStore } from '../../store/uiStore';
import { DialogBody, Field } from '../common/DialogForm';

const EMAIL_PATTERN = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

/**
 * Per-commit author override (DESIGN.md 2.11.2 "Author…"): committing someone
 * else's changes keeps the committer as the configured identity, so git history
 * still records who ran the commit.
 */
export function CommitAuthorDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { t } = useTranslation();
  const repoId = useAppStore((state) => state.activeRepoId);
  const draft = useAppStore((state) => (repoId ? state.drafts[repoId] : undefined));
  const setDraft = useAppStore((state) => state.setDraft);
  const [name, setName] = useState('');
  const [email, setEmail] = useState('');
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setName(draft?.author?.name ?? '');
    setEmail(draft?.author?.email ?? '');
    setError(null);
    // Seed once per opening; typing must not be overwritten by the draft.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const submit = () => {
    if (!repoId) return;
    const trimmedName = name.trim();
    const trimmedEmail = email.trim();
    if (!trimmedName || !trimmedEmail) {
      setError(t('commit.authorRequired'));
      return;
    }
    if (!EMAIL_PATTERN.test(trimmedEmail)) {
      setError(t('commit.authorEmailInvalid'));
      return;
    }
    setDraft(repoId, { author: { name: trimmedName, email: trimmedEmail } });
    useUiStore.getState().closeDialog();
  };

  return (
    <Modal
      open={open}
      title={t('commit.authorDialogTitle')}
      onCancel={onClose}
      onOk={submit}
      okText={t('context.ok')}
      cancelText={t('context.cancel')}
      okButtonProps={{ disabled: !repoId }}
      width={460}
      destroyOnHidden
    >
      <DialogBody onSubmit={submit}>
        <div className="ag-dialog-hint">{t('commit.authorDialogHint')}</div>
        <Field label={t('identity.name')}>
          <Input
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={t('identity.namePlaceholder')}
          />
        </Field>
        <Field label={t('identity.email')}>
          <Input
            value={email}
            onChange={(event) => setEmail(event.target.value)}
            placeholder={t('identity.emailPlaceholder')}
            spellCheck={false}
          />
        </Field>
        {error ? <div className="ag-form-error">{error}</div> : null}
      </DialogBody>
    </Modal>
  );
}