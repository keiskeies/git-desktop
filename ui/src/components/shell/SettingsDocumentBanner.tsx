import { App as AntApp, Button } from 'antd';
import { ExclamationCircleOutlined, FolderOpenOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import { messageKeyOf } from '../../lib/repoOps';
import { isOpenTab, useAppStore } from '../../store/appStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useTrustStore } from '../../store/trustStore';
import { useUiStore } from '../../store/uiStore';

/**
 * The refusal the banner reports, or `null` when it occupies no row.
 *
 * Exported for the same reason `trustStore` exports its equivalent: an `auto` row for
 * a banner that returns null is a permanent empty strip, and a rule written twice —
 * once here and once per render branch — is a rule that drifts the first time the
 * dismissal condition changes.
 *
 * It answers with the message key rather than a bare `boolean` because the component
 * needs exactly that string for its body sentence, and a second `error !== null` check
 * inside the component would be a second copy of the visibility rule — one that could
 * disagree with the row `App.tsx` reserved.
 */
export function settingsBannerReason(
  loaded: boolean,
  error: string | null,
  dismissedFor: string | null,
): string | null {
  // `loaded === false && error !== null` is the *load's* answer, not the save's:
  // `save()` clears `error` before it can be set again, and by then `loaded` is true.
  // Reading the pair any other way would tell the user to repair a document that was
  // written successfully a moment ago. The dismissal is per-error, so a second,
  // different refusal re-asks.
  if (loaded || error === null || dismissedFor === error) return null;
  return error;
}

/**
 * Settings-document banner (DESIGN.md 2.13.1 「配置损坏时提示并可重置」 extended to
 * every refusal, D128).
 *
 * The startup read starts the application on defaults when it cannot read
 * `settings.json` — refusing to launch would be worse, because the user then has no
 * way to reach 导入 or 恢复默认, and the settings dialog is exactly where those live.
 * What the read must not do is stay silent, because the defaults it falls back to are
 * not neutral: the trust list and the protected-branch list are both empty, so every
 * repository arrives untrusted *and* unprotected. Trust fails safe, and the trust
 * banner explains it in the repository's own terms — the wrong sentence here, because
 * the cause is this window's unreadable file. Protected branches fail **open**: a
 * force push the user's own settings forbid goes through. That asymmetry is why the
 * cause needs its own row, above the tabs rather than inside one repository's view.
 *
 * Three actions, each present because it still works while the load failed: 重试
 * re-reads *and* re-applies through `settings_reload`, so the promise is the engine's
 * own action rather than a re-render; 导入 puts a readable document in place through
 * the dialog that already owns that flow; 打开文件夹 reveals the folder so the file
 * can be restored from a backup or edited. 恢复默认 is deliberately **not** a banner
 * button — overwriting the user's only copy of a settings file belongs in the dialog
 * that can show what that costs.
 *
 * Dismissible, and the dismissal is stored in the settings store keyed by the error
 * rather than persisted anywhere: the document this banner reports as unreadable is
 * not somewhere a dismissal can be written, and a second, different refusal deserves
 * to ask again.
 */
export function SettingsDocumentBanner() {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const loaded = useSettingsStore((state) => state.loaded);
  const error = useSettingsStore((state) => state.error);
  const errorContext = useSettingsStore((state) => state.errorContext);
  const dismissedFor = useSettingsStore((state) => state.bannerDismissedFor);
  const dismissBanner = useSettingsStore((state) => state.dismissBanner);
  const reload = useSettingsStore((state) => state.reload);
  const openDialog = useUiStore((state) => state.openDialog);

  const reason = settingsBannerReason(loaded, error, dismissedFor);

  if (reason === null) return null;

  const retry = async () => {
    const recovered = await reload();
    if (!recovered) {
      // The banner stays and its sentence becomes whatever the engine answered the
      // second time. Nothing is dismissed on failure: the question is still open, and
      // a banner that disappears because a retry failed is the false all-clear this
      // component exists to prevent.
      const key = useSettingsStore.getState().error ?? reason;
      message.error(t(key, { defaultValue: key, context: useSettingsStore.getState().errorContext ?? undefined }));
      return;
    }
    // A repository opened while the document was unreadable was audited against an
    // empty trust list, and the engine's policy sweep changes what it honours without
    // re-auditing a tab it already reported. Refreshing the open tabs is what stops
    // the trust banner calling a repository the recovered document trusts
    // 「受限」 — the misattribution this component exists to remove.
    const refresh = useTrustStore.getState().refresh;
    await Promise.all(
      useAppStore
        .getState()
        .repos.filter(isOpenTab)
        .map((entry) => refresh(entry.repoId).catch(() => undefined)),
    );
    message.success(t('settings.documentRetried'));
  };

  const openFolder = async () => {
    try {
      await api.settingsOpenDir('config');
    } catch (openError) {
      // Which folder is which, and why one will not open, is the writer's fact
      // (`settings_open_dir`), so the refusal is translated from its key rather than
      // from a string chosen here.
      const key = messageKeyOf(openError);
      message.error(t(key, { defaultValue: key }));
    }
  };

  return (
    <div className="ag-settings-banner" role="alert">
      <ExclamationCircleOutlined className="ag-settings-banner-icon" />
      <div className="ag-settings-banner-text">
        <strong>{t('settings.documentTitle')}</strong>
        {/* The engine's own refusal, including the size it measured. Taken from the
            store instead of restated here so this sentence cannot disagree with the
            one the settings dialog shows for the same failure. `errorContext` is what
            fills the size pair: the over-cap sentence says 「{{context}}」, and without
            it the banner would print the placeholder itself. */}
        <span className="ag-settings-banner-body">
          {t(reason, { defaultValue: reason, context: errorContext ?? undefined })}
        </span>
        <span className="ag-settings-banner-hint">{t('settings.documentHint')}</span>
      </div>
      <div className="ag-settings-banner-actions">
        <Button size="small" type="primary" onClick={() => void retry()}>
          {t('settings.documentRetry')}
        </Button>
        <Button size="small" onClick={() => openDialog({ kind: 'settings' })}>
          {t('settings.documentOpen')}
        </Button>
        <Button size="small" icon={<FolderOpenOutlined />} onClick={() => void openFolder()}>
          {t('settings.documentFolder')}
        </Button>
        <Button size="small" type="text" onClick={dismissBanner}>
          {t('settings.documentDismiss')}
        </Button>
      </div>
    </div>
  );
}
