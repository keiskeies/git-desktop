import { useEffect, useState } from 'react';
import { App as AntApp, Button } from 'antd';
import { useTranslation } from 'react-i18next';
import type { UpdateStatusDto } from '../../api/types';
import { api, toApiError } from '../../api/commands';
import {
  decideNotice,
  latestUpdateStatus,
  publishUpdateStatus,
  subscribeUpdateStatus,
} from '../../lib/appUpdate';
import { useSettingsStore } from '../../store/settingsStore';

/**
 * The in-window update notice (DESIGN.md 4.11 「有新版本可用（可关，不强制）」),
 * rendered from the App root so it appears over the welcome screen too.
 *
 * Two states, decided by `decideNotice` in lib/appUpdate (asserted there):
 *
 * * An *offer* is dismissible three ways, and the verbs are deliberately not
 *   synonyms: 「下载」 starts the transfer, 「跳过」 is the permanent skip
 *   (`update_dismiss`, engine + settings — mirrored here exactly like
 *   UpdatePanel does through its `onChange`, or settingsStore's debounced save
 *   would clobber the engine's write), and × is *session-local*: it hides this
 *   announcement without touching any setting, so the next start asks again.
 * * A *verified download* has no × at all. 「不强制」 already gave the user the
 *   when-choice (nothing installs without a press); a notice that dismissed a
 *   verified update off screen would strand bytes already on disk, so the
 *   install affordance survives dismissal by decision — and a × that failed to
 *   remove the card would be a lie, so it is not rendered.
 *
 * Stacking: the card reuses `.ag-undo-toast` (the shell's fixed bottom-right
 * slot), and App.tsx renders it *before* `<UndoToast />` so the short-lived
 * undo toast paints on top of this long-lived one instead of being buried by
 * it — the two share one slot on purpose (one card at a time reads as the
 * shell's transient channel) and the undo window is 30 s while this notice is
 * patient.
 *
 * The install press is the one that ends this process (Windows handoff — see
 * UpdatePanel's header); it goes through the same `modal.confirm` gate, and a
 * resolved `update_install` means the window is closing, not that there is a
 * new status to render.
 */
export function UpdateNotice() {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const [status, setStatus] = useState<UpdateStatusDto | null>(() => latestUpdateStatus());
  const [dismissedOffer, setDismissedOffer] = useState<string | null>(null);
  const [busy, setBusy] = useState<'download' | 'skip' | 'install' | null>(null);

  useEffect(() => subscribeUpdateStatus(setStatus), []);

  const view = decideNotice(status, dismissedOffer);
  if (!view) return null;

  const reportError = (cause: unknown) => {
    const apiError = toApiError(cause);
    message.error(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
  };

  const download = async () => {
    setBusy('download');
    try {
      publishUpdateStatus(await api.updateDownload());
    } catch (cause) {
      reportError(cause);
    } finally {
      setBusy(null);
    }
  };

  const skip = async () => {
    if (view.kind !== 'offer') return;
    const version = view.version;
    setBusy('skip');
    // Hide immediately; a slower engine answer re-deriving the same decision
    // would flicker the card back for a beat.
    setDismissedOffer(version);
    try {
      publishUpdateStatus(await api.updateDismiss(version));
      // Mirror the engine's settings.json write into the store (dual-writer
      // rule, UpdatePanel): the debounced save must not resurrect the old copy.
      useSettingsStore.getState().patch((current) => ({
        ...current,
        softwareUpdate: { ...current.softwareUpdate, dismissedVersion: version },
      }));
    } catch (cause) {
      reportError(cause);
    } finally {
      setBusy(null);
    }
  };

  const install = () => {
    if (view.kind !== 'downloaded') return;
    const version = view.version;
    modal.confirm({
      title: t('appUpdate.installNow'),
      content: t('appUpdate.confirmInstall', { version }),
      okText: t('appUpdate.installNow'),
      cancelText: t('context.cancel'),
      onOk: async () => {
        setBusy('install');
        try {
          // Resolves only on the way out: relaunch hands off to the installer.
          await api.updateInstall(version, true);
        } catch (cause) {
          reportError(cause);
        } finally {
          setBusy(null);
        }
      },
    });
  };

  return (
    <div className="ag-undo-toast" role="status" aria-live="polite">
      <div className="ag-undo-toast-text">
        <div>{view.kind === 'downloaded' ? t('appUpdate.downloadedTitle') : t('appUpdate.noticeTitle')}</div>
        <div>
          {view.kind === 'downloaded'
            ? t('appUpdate.downloadedBody', { version: view.version })
            : t('appUpdate.noticeBody', { version: view.version })}
        </div>
      </div>
      {view.kind === 'offer' ? (
        <>
          <Button size="small" type="primary" loading={busy === 'download'} disabled={busy !== null} onClick={() => void download()}>
            {t('appUpdate.downloadVersion', { version: view.version })}
          </Button>
          <Button size="small" disabled={busy !== null} onClick={() => void skip()}>
            {t('appUpdate.skipVersion', { version: view.version })}
          </Button>
          <button
            type="button"
            className="ag-undo-toast-close"
            aria-label={t('appUpdate.closeNotice')}
            title={t('appUpdate.closeNotice')}
            onClick={() => setDismissedOffer(view.version)}
          >
            ×
          </button>
        </>
      ) : (
        <Button size="small" type="primary" loading={busy === 'install'} disabled={busy !== null} onClick={install}>
          {t('appUpdate.installNow')}
        </Button>
      )}
    </div>
  );
}
