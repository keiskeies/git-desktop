import { useEffect, useState } from 'react';
import { App as AntApp, Button, Input, Modal } from 'antd';
import { FolderOpenOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api, isTauri, pickDirectory } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { offerRecovery } from '../../lib/recoveryOps';
import { messageKeyOf } from '../../lib/repoOps';
import { DialogBody, DialogError, Field } from '../common/DialogForm';

export interface InitRepoDialogProps {
  open: boolean;
  onClose: () => void;
}

/**
 * The initialize-repository dialog (DESIGN.md 2.10.4 「不是 Git 仓库 → 初始化仓库」):
 * turns an existing folder into a new repository through the engine's `init`
 * command, from the same entry points that open one (Welcome, tab-strip plus menu,
 * palette).
 *
 * The folder choice *is* the confirmation (2.10.4): asking "are you sure?" after the
 * user has already navigated the OS folder picker would interrogate a decision just
 * made through the shell itself. The consequence therefore lives on the confirm
 * button — it says 「初始化仓库」, not "OK" — and the chosen path stays on screen, so
 * there is nothing hidden that a second dialog could reveal.
 *
 * Nothing here pre-checks whether the folder already holds a repository. The engine
 * owns that classification — `init_repository` runs git and then opens, so "already
 * a repo", "no permission" and "not a directory" all come back as one classified
 * `ApiError` — and a TypeScript guess would be a second classification table able to
 * drift from it, the exact failure `recoveryOps`' module note documents. The refusal
 * is handed to `offerRecovery` first, so the engine's own reason and recovery action
 * render in the failure dialog unchanged; only a verdict with nothing to act on
 * stays here as the inline line, which is also what keeps the picked path alive for
 * the retry the user can still start from the field.
 *
 * Success runs through `adoptSnapshot` — the same adoption path `open` and `clone`
 * take — so recents, tab pinning and watcher seeding cannot drift from an ordinary
 * open. This is the pattern CloneDialog established: dispatch, adopt, report.
 */
export function InitRepoDialog({ open, onClose }: InitRepoDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const adoptSnapshot = useAppStore((state) => state.adoptSnapshot);

  const [path, setPath] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setPath('');
    setBusy(false);
    setError(null);
  }, [open]);

  const copy = (key: string) => t(key, { defaultValue: key });

  const browse = async () => {
    const directory = await pickDirectory(copy('app.initPickTitle'));
    if (directory) setPath(directory);
  };

  /** The whole engine half of the operation; the failure dialog's retry re-runs exactly this. */
  const runInit = async (target: string) => {
    const result = await api.dispatch({ type: 'init', path: target });
    adoptSnapshot(result);
    return result;
  };

  const submit = async () => {
    if (busy) return;
    const target = path.trim();
    // Form completeness only — "which folder" is the one thing the engine cannot
    // guess. Whether the folder *can* hold a repository is the engine's question.
    if (!target) {
      setError(copy('app.initRequired'));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await runInit(target);
      message.success(t('app.initDone', { path: target }));
      onClose();
    } catch (failure) {
      // 2.10.4 「可执行动作」: when the engine says the failure can be acted on,
      // the failure dialog shows its reason and recovery verbatim — the same
      // surface every other command failure gets. `offerRecovery` returns false
      // only for the arms with nothing to act on, and those stay the dialog's
      // own inline line so the form (and the picked path) survives.
      if (
        offerRecovery(failure, {
          operation: 'failure.op.init',
          successKey: 'app.initDone',
          successParams: { path: target },
          retry: () => runInit(target),
        })
      ) {
        return;
      }
      setError(copy(messageKeyOf(failure)));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('app.initRepository')}
      onCancel={onClose}
      onOk={() => void submit()}
      // The button names the consequence, because there is no second confirmation
      // step to name it in (see module note).
      okText={t('app.initRepository')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={520}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field label={t('app.initPathLabel')} hint={t('app.initHint')}>
          <div className="ag-open-path">
            <Input
              autoFocus
              value={path}
              onChange={(event) => setPath(event.target.value)}
              placeholder={t('app.pathPlaceholder')}
              spellCheck={false}
            />
            <Button icon={<FolderOpenOutlined />} onClick={() => void browse()} disabled={!isTauri()}>
              {t('app.initBrowse')}
            </Button>
          </div>
        </Field>
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}
