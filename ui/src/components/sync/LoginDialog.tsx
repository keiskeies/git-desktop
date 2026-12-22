import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Input, Modal, Select } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { CredentialTargetsDto, RemoteCredentialDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { credentialHasNewline } from '../../lib/authOps';
import { messageKeyOf } from '../../lib/repoOps';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';

export interface LoginDialogProps {
  open: boolean;
  /** The remote the failed operation named (`ApiError.remote`), when it named one. */
  remote: string | null;
  onClose: () => void;
  /** Re-runs the operation that asked for this login, following the identity precedent. */
  onSaved?: () => void;
}

/**
 * HTTPS login after an auth failure (DESIGN.md 2.10.4 / 4.10).
 *
 * Everything the dialog reports about the credential situation comes from the
 * engine's `credentialTargets` read — never inferred here — because the three
 * save outcomes ("a helper saved it", "git accepted it and nothing saved it",
 * "we could not check") must survive to the user as three distinct notices.
 * The result copy is the engine's `messageKey` for exactly that reason.
 */
export function LoginDialog({ open, remote, onClose, onSaved }: LoginDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);

  const [targets, setTargets] = useState<CredentialTargetsDto | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [keep, setKeep] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setUsername('');
    setPassword('');
    setKeep(false);
    setBusy(false);
    setError(null);
    setTargets(null);
    if (!repoId) return;
    void api
      .dispatch({ type: 'credentialTargets', repoId })
      .then((result) => {
        setTargets(result);
        // The failed operation's remote wins over any default: a repository can
        // have several https remotes and guessing which one refused the login
        // risks saving a credential to the wrong host.
        setSelected((current) => {
          if (current) return current;
          const named = remote ? result.remotes.find((entry) => entry.name === remote) : null;
          return (named ?? result.remotes.find((entry) => entry.target) ?? result.remotes[0])?.name ?? null;
        });
      })
      .catch((failure: unknown) =>
        setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) })),
      );
    // `remote` is fixed for the lifetime of the dialog request; the read runs once per open.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, repoId]);

  const selectedEntry: RemoteCredentialDto | null = useMemo(
    () => targets?.remotes.find((entry) => entry.name === selected) ?? null,
    [targets, selected],
  );
  // A non-http(s) remote has no credential protocol to speak to; the engine's
  // explanation is the honest label for why the form cannot be used on it.
  const unsupported = selectedEntry !== null && !selectedEntry.target;

  const submit = async () => {
    if (!repoId || !selected) return;
    if (!username.trim() || !password) {
      setError(t('credential.incomplete'));
      return;
    }
    if (credentialHasNewline(username, password)) {
      setError(t('login.newlineRejected'));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const result = await api.dispatch({
        type: 'credentialSave',
        repoId,
        remote: selected,
        credential: { username: username.trim(), password },
        keep,
      });
      // `stored === true` is the only outcome that may read as a success: the
      // engine's other two save keys say "session only" and "nothing persisted",
      // and rendering those in green would claim a persistence that did not happen.
      const text = t(result.messageKey, { defaultValue: result.messageKey });
      if (result.stored) message.success(text);
      else message.warning(text);
      onSaved?.();
      onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  const dismiss = () => {
    // Secrets must not outlive the dialog: the component itself stays mounted
    // here, so clearing on close is what keeps a typed password off-screen.
    setUsername('');
    setPassword('');
    setError(null);
    onClose();
  };

  return (
    <Modal
      open={open}
      title={t('login.title')}
      onCancel={dismiss}
      onOk={() => void submit()}
      okText={t('login.submit')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      okButtonProps={{ disabled: !repoId || !targets || !selectedEntry || unsupported }}
      width={460}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <div className="ag-dialog-hint">{t('login.intro')}</div>
        <Field label={t('sync.remoteLabel')} hint={targets && targets.remotes.length === 0 ? t('sync.noRemotes') : undefined}>
          <div data-enter-skip>
            <Select
              size="small"
              value={selected ?? undefined}
              onChange={(value) => setSelected(value)}
              options={(targets?.remotes ?? []).map((entry) => ({
                value: entry.name,
                label: `${entry.name}  ${entry.url}`,
                disabled: !entry.target,
              }))}
              placeholder={t('sync.noRemotes')}
              disabled={!targets || (targets?.remotes.length ?? 0) === 0}
              showSearch
            />
          </div>
        </Field>
        {selectedEntry ? (
          <Field
            label={t('login.host')}
            hint={
              selectedEntry.target
                ? t('login.hostHint')
                : t('credential.protocol_unsupported')
            }
          >
            <Input readOnly value={selectedEntry.target ?? ''} disabled={!selectedEntry.target} />
          </Field>
        ) : null}
        <Field label={t('login.username')}>
          <Input
            autoFocus
            value={username}
            onChange={(event) => setUsername(event.target.value)}
            autoComplete="off"
            spellCheck={false}
            disabled={!selectedEntry || unsupported}
          />
        </Field>
        <Field label={t('login.password')}>
          <Input.Password
            value={password}
            onChange={(event) => setPassword(event.target.value)}
            autoComplete="off"
            disabled={!selectedEntry || unsupported}
          />
        </Field>
        <OptionRow
          checked={keep}
          label={t('login.keep')}
          description={t('login.keepDesc')}
          disabled={targets !== null && !targets.helperAvailable}
          disabledReason={targets !== null && !targets.helperAvailable ? t('login.keepNoHelper') : undefined}
          onToggle={setKeep}
        />
        {targets?.sessionMode ? (
          <div className="ag-field-hint">{t('login.keepSessionIgnored')}</div>
        ) : null}
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}
