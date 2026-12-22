import { useEffect, useState } from 'react';
import { Input, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { isTauri, pickDirectory } from '../../api/commands';
import { useOpenStore } from '../../store/openStore';
import { IconButton } from './Ui';
import { FolderOpenOutlined } from '@ant-design/icons';
import { useTauriFolderDrop } from '../../lib/tauriDrop';

export interface OpenRepoDialogProps {
  open: boolean;
  onClose: () => void;
}

export function OpenRepoDialog({ open, onClose }: OpenRepoDialogProps) {
  const { t } = useTranslation();
  const [path, setPath] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The open flow (2.13.4) rather than a blind open: a typed/picked path that
  // is a repository opens directly (dialog closes); one that *contains*
  // repositories raises the chooser over this dialog; a dead path gets the
  // flow's error card — the single error surface for every entry point, so
  // the card and an inline strip can never show the same failure twice.
  const openPath = useOpenStore((state) => state.openPath);

  useEffect(() => {
    if (open) {
      setError(null);
      setPath('');
    }
  }, [open]);

  const submit = async (candidate?: string) => {
    const value = candidate ?? path;
    if (!value.trim()) {
      setError(t('app.pathRequired'));
      return;
    }
    setBusy(true);
    const outcome = await openPath(value);
    setBusy(false);
    if (outcome === 'opened') onClose();
    // `chooser` and `error` keep the dialog open underneath: the user can
    // correct the path directly if the chooser or the card is not what they
    // wanted. `rejected` (empty after trim) is already handled above.
  };

  const browse = async () => {
    const directory = await pickDirectory(t('app.openRepository'));
    if (directory) {
      setPath(directory);
      await submit(directory);
    }
  };

  // D209: the dialog's own body is the drop zone, the way every Git client
  // ships it (the whole card is the target, not a hint line under a button).
  // `claim` is what makes this safe to add: every webview drop listener sees
  // every drop (the Tauri event has no stopPropagation), so without a claim a
  // drop here would run `openPath` twice — once through this handler, once
  // through the window-level one in App.tsx — and the global side would open
  // the repository *under* a dialog that was still waiting for input. While
  // this dialog is mounted it owns the drop; the global handler checks
  // `folderDropClaimed()` and stands down (lib/tauriDrop.ts).
  const dragging = useTauriFolderDrop((dropped) => void submit(dropped), {
    when: open,
    claim: true,
  });

  return (
    <Modal
      open={open}
      title={t('app.welcomeTitle')}
      onCancel={onClose}
      destroyOnHidden
      footer={null}
      width={480}
      className="ag-open-dialog"
    >
      <div className="ag-open-dialog-body">
        {!isTauri() ? (
          <div className="ag-tauri-banner">
            <strong>{t('app.runOutsideTauri')}</strong>
            <span>{t('app.runOutsideHint')}</span>
          </div>
        ) : null}
        {/* One control, two ways in — click to browse, or drop (D209). A real
            <button/> so the zone is reachable by Tab and fires on Space/Enter;
            outside Tauri a folder has no resolvable path at all, so the zone
            is disabled rather than promising a drop that cannot be read. */}
        <button
          type="button"
          className={'ag-open-dropzone' + (dragging ? ' is-dragging' : '')}
          onClick={() => void browse()}
          disabled={busy || !isTauri()}
        >
          <FolderOpenOutlined className="ag-open-dropzone-icon" />
          <span className="ag-open-dropzone-title">{t('app.openRepository')}</span>
          <span className="ag-open-dropzone-hint">{t('app.dropHere')}</span>
        </button>
        {/* Secondary path: paste-or-type is the keyboard route to the same
            action, kept as one compact row under the zone rather than as the
            dialog's primary control. */}
        <div className="ag-open-path">
          <Input
            value={path}
            onChange={(event) => setPath(event.target.value)}
            placeholder={t('app.pathPlaceholder')}
            onPressEnter={() => void submit()}
            autoFocus
            spellCheck={false}
          />
          <IconButton
            title={t('app.openPath')}
            icon={<span>↵</span>}
            onClick={() => void submit()}
            disabled={busy}
          />
        </div>
        {error ? <div className="ag-form-error">{error}</div> : null}
      </div>
    </Modal>
  );
}
