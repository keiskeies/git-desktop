import { useEffect, useState } from 'react';
import { App as AntApp, Input, Modal, Radio } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { IdentityScope } from '../../api/types';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { personIdentityOf, useIdentityStore } from '../../store/identityStore';
import { messageKeyOf } from '../../lib/repoOps';
import { DialogBody, DialogError, Field } from '../common/DialogForm';

export interface IdentityDialogProps {
  open: boolean;
  onClose: () => void;
  onSaved?: () => void;
}

/**
 * Commit identity onboarding and editing (DESIGN.md 2.10.3 / 2.11.1).
 *
 * The form prefills the *person* identity (`IdentityDto.user`: system + global
 * layers only), never the *effective* one. Effective is "what git would sign
 * with here", which can be a value the repository itself pinned or that a build
 * bot provisioned; writing that back into config would pin a stranger's address
 * as the user's own identity. The repository-level pin is therefore shown as a
 * separate, explicit fact (`identity.repoPinned`) rather than silently becoming
 * the default value.
 */
export function IdentityDialog({ open, onClose, onSaved }: IdentityDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const repoName = useAppStore(
    (state) => selectActiveRepo(state)?.name ?? null,
  );
  const identity = useIdentityStore((state) => (repoId ? state.identities[repoId] ?? null : null));
  const person = personIdentityOf(identity);

  const [name, setName] = useState('');
  const [email, setEmail] = useState('');
  const [scope, setScope] = useState<IdentityScope>('repository');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // A repository can pin its own identity. It is a pin only when it *differs*
  // from the person identity: if both agree there is nothing to explain, and
  // showing the warning on every normal repository would train people to ignore
  // it — which is worse than not showing it, because they would then dismiss the
  // case where a bot address really is about to sign their work.
  const pinned =
    identity !== null &&
    identity.effective.complete &&
    (!person?.complete ||
      identity.effective.name?.value !== person.name?.value ||
      identity.effective.email?.value !== person.email?.value);
  const pinnedIdentity = [identity?.effective.name?.value, identity?.effective.email?.value]
    .filter((part): part is string => Boolean(part))
    .join(' <');

  useEffect(() => {
    if (!open) return;
    setName(person?.name?.value ?? '');
    setEmail(person?.email?.value ?? '');
    // The scope default follows what is missing: a machine without an identity is
    // onboarding (write globally, once), while an already-configured machine is
    // an exception being made for this repository. Guessing "repository" for the
    // first case is what left people with a global identity unset forever.
    setScope(person?.complete ? 'repository' : 'global');
    setBusy(false);
    setError(null);
    // `identity` is deliberately not a dependency: refilling the fields because a
    // background read landed would discard what the user is typing.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const submit = async () => {
    if (!repoId) {
      setError(t('identity.noRepo'));
      return;
    }
    if (!name.trim() || !email.trim()) {
      setError(t('identity.required'));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.dispatch({ type: 'setIdentity', repoId, name: name.trim(), email: email.trim(), scope });
      message.success(t('identity.saved'));
      // The write changes the repository's effective identity, so the store must
      // re-read it or `User ▸ me` keeps the pre-write answer until the next
      // refresh (a stale filter that hides the user's own new commits).
      await useIdentityStore.getState().load(repoId);
      onSaved?.();
      onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('identity.title')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('identity.save')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      okButtonProps={{ disabled: !repoId }}
      width={460}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <div className="ag-dialog-hint">
          {repoId ? t('identity.body', { name: repoName ?? '' }) : t('identity.noRepo')}
        </div>
        {person?.complete ? <div className="ag-dialog-hint">{t('identity.prefilled')}</div> : null}
        {pinned ? (
          <div className="ag-dialog-warning">
            {t('identity.repoPinned', {
              identity: pinnedIdentity ? `${pinnedIdentity}>` : '',
            })}
          </div>
        ) : null}
        <Field label={t('identity.name')}>
          <Input
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={t('identity.namePlaceholder')}
            disabled={!repoId}
          />
        </Field>
        <Field label={t('identity.email')}>
          <Input
            value={email}
            onChange={(event) => setEmail(event.target.value)}
            placeholder={t('identity.emailPlaceholder')}
            disabled={!repoId}
            spellCheck={false}
          />
        </Field>
        <Field
          label={t('identity.scope')}
          hint={
            scope === 'global'
              ? t('identity.scopeGlobalHint')
              : t('identity.scopeRepositoryHint', { name: repoName ?? '' })
          }
        >
          <Radio.Group value={scope} onChange={(event) => setScope(event.target.value as IdentityScope)}>
            <Radio value="repository" disabled={!repoId}>
              {t('identity.scopeRepository')}
            </Radio>
            <Radio value="global" disabled={!repoId}>
              {t('identity.scopeGlobal')}
            </Radio>
          </Radio.Group>
        </Field>
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}
