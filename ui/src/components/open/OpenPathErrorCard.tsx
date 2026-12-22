import { useEffect } from 'react';
import { Button } from 'antd';
import { useTranslation } from 'react-i18next';
import type { DiscoveryReasonDto } from '../../api/types';
import { useOpenStore } from '../../store/openStore';

/**
 * One reason → one message key (DESIGN.md 5.10 「错误态」统一组件). The map is
 * total over `DiscoveryReasonDto`, so a new engine reason is a compile error
 * here rather than a card silently showing the wrong advice.
 */
const REASON_KEYS: Record<DiscoveryReasonDto, string> = {
  not_found: 'open.reasonNotFound',
  not_directory: 'open.reasonNotDirectory',
  permission_denied: 'open.reasonPermissionDenied',
  not_found_below: 'open.reasonNotFoundBelow',
};

export interface OpenPathErrorCardProps {
  path: string;
  reason: DiscoveryReasonDto | null;
  /** Engine key when the *command* faulted (no locator reason). */
  errorKey: string | null;
}

/**
 * The invalid-path card for the open flow (2.13.4 「无效路径给出错误卡片」,
 * 5.10). A centered overlay rather than an inline strip because the flow that
 * produced it — a folder drop, a CLI `open-path`, a button pick — has no
 * surface of its own to host the message: the welcome screen may already be
 * behind it and the workspace has no content region for shell-level errors.
 * The card echoes the examined path (5.10: show what was examined), explains
 * the typed reason, and offers exactly two exits: choose another folder (the
 * same path the command palette uses) or dismiss.
 */
export function OpenPathErrorCard({ path, reason, errorKey }: OpenPathErrorCardProps) {
  const { t } = useTranslation();
  const cancel = useOpenStore((state) => state.cancel);

  // Focus lands on the primary action (autoFocus on mount) so Enter continues
  // the flow in one keystroke and Escape works from the start.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        cancel();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [cancel]);

  const reasonText = reason
    ? t(REASON_KEYS[reason])
    : errorKey
      ? t(errorKey, { defaultValue: errorKey })
      : t('app.openFailed');

  return (
    <div className="ag-open-card-layer" role="alertdialog" aria-label={t('open.cardTitle')}>
      <div className="ag-open-error-card">
        <div className="ag-open-error-title">{t('open.cardTitle')}</div>
        <div className="ag-open-error-path" title={path}>
          {path}
        </div>
        <div className="ag-open-error-reason">{reasonText}</div>
        <div className="ag-open-error-actions">
          <Button
            autoFocus
            type="primary"
            onClick={() => {
              cancel();
              // The command palette's "open repository" entry point: one
              // listener in App opens OpenRepoDialog from anywhere.
              window.dispatchEvent(new CustomEvent('ag:open-repo'));
            }}
          >
            {t('open.openAnother')}
          </Button>
          <Button onClick={cancel}>{t('open.dismiss')}</Button>
        </div>
      </div>
    </div>
  );
}
