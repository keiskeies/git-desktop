import { App as AntApp, Button } from 'antd';
import { SafetyOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useTrustStore, trustBannerVisible } from '../../store/trustStore';

/**
 * Repository trust banner (DESIGN.md 2.13.2 / D11). Shown above the workspace
 * while the repository is restricted; write operations already fail with
 * `repo.restricted` until the user trusts it.
 *
 * Two heads, one gate. A repository the audit *read* gets the keys it found, because
 * that is the evidence behind refusing to run it. A repository the audit could not read
 * gets a different sentence and no keys row: `executableKeys` is empty there because the
 * check never ran, and 「Executable keys: —」 reads as a fault report about the user's
 * repository rather than about this window's inability to check it.
 */
export function TrustBanner() {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const repoId = repo?.repoId ?? null;
  const report = useTrustStore((state) => (repoId ? state.reports[repoId] ?? null : null));
  const dismissed = useTrustStore((state) => (repoId ? state.dismissed[repoId] ?? false : false));
  const accept = useTrustStore((state) => state.accept);
  const dismiss = useTrustStore((state) => state.dismiss);

  if (!repoId || !trustBannerVisible(report, dismissed) || !report) return null;

  const acceptTrust = async () => {
    const result = await accept(repoId);
    if (result.ok) message.success(t('trust.accepted'));
    else {
      const key = result.messageKey ?? 'trust.failed';
      message.error(t(key, { defaultValue: key }));
    }
  };

  return (
    <div className="ag-trust-banner" role="alert">
      <SafetyOutlined className="ag-trust-icon" />
      <div className="ag-trust-text">
        <strong>{t(report.auditUnavailable ? 'trust.auditTitle' : 'trust.title')}</strong>
        <span className="ag-trust-body">
          {t(report.auditUnavailable ? 'trust.auditBody' : 'trust.body')}
        </span>
        {!report.auditUnavailable ? (
          <span className="ag-trust-keys">
            {t('trust.keys', { keys: report.executableKeys.join(', ') || '—' })}
            {report.hooksPresent ? ` · ${t('trust.hooks')}` : ''}
            {report.unsafeOwnership ? ` · ${t('trust.ownership')}` : ''}
          </span>
        ) : null}
      </div>
      <div className="ag-trust-actions">
        <Button size="small" type="primary" onClick={() => void acceptTrust()}>
          {t('trust.accept')}
        </Button>
        <Button size="small" onClick={() => dismiss(repoId)}>
          {t('trust.dismiss')}
        </Button>
      </div>
    </div>
  );
}
