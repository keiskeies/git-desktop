import { useCallback } from 'react';
import { App as AntApp, Button } from 'antd';
import { useTranslation } from 'react-i18next';
import { api, toApiError } from '../api/commands';
import { toolNoticeOf } from './toolErrorNotice';
import { useSettingsStore } from '../store/settingsStore';
import { useUiStore } from '../store/uiStore';

/**
 * One notice key at a time: a user who clicks twice because the first was missed
 * gets one row in the corner rather than a stack of identical warnings.
 */
const NOTICE_KEY = 'external-tool';

/**
 * How long the notice stays up when it offers a button.
 *
 * AntD's default is 4.5s, which is timed for a toast you only read. This notice is
 * read *and* acted on - it names a setting and offers to open it - so it gets
 * roughly double the default before it has to be dismissed by hand.
 */
const ACTION_NOTICE_SECONDS = 10;

/**
 * Opens a repository file in the configured external editor (DESIGN.md 2.14.4,
 * 4.10 "模板命令执行前展示完整命令").
 *
 * The flow is preview, confirm, launch, and it is the only way the app starts a
 * tool: a command template is free-form user input, so the honest consent is to show
 * the exact command line the launcher will pass before it runs. The preview comes
 * from the backend rather than being assembled here, so what the user approves is
 * what the launcher computes, quoting included.
 *
 * Every failure is reported with the thing that caused it. For the template and
 * gate family the engine puts the offending setting key in ApiError.context, so the
 * notice can name it and offer to open the Tools tab, which beats making the user
 * find it. A failed spawn is the other kind — its context is the command line the
 * user just confirmed — and `toolErrorNotice` keeps the two apart.
 *
 * `path` stays repository-relative on purpose: resolution and the trust gate live in
 * the engine (4.10 "绝不在不受信仓库执行"), and the UI must not duplicate them.
 */
export function useExternalEditor(): (repoId: string, path: string, line?: number) => void {
  const { t } = useTranslation();
  const { modal, message, notification } = AntApp.useApp();
  const configured = useSettingsStore((state) => Boolean(state.settings.tools.externalEditor?.trim()));
  const openDialog = useUiStore((state) => state.openDialog);

  const openToolsSettings = useCallback(() => {
    notification.destroy(NOTICE_KEY);
    openDialog({ kind: 'settings', section: 'tools' });
  }, [notification, openDialog]);

  /** Names the broken setting, or reports the refusal as it arrived. */
  const report = useCallback(
    (error: unknown) => {
      const apiError = toApiError(error);
      const notice = toolNoticeOf((key, params) => t(key, { defaultValue: key, ...params }), apiError);
      const sentence = t(apiError.messageKey, {
        defaultValue: apiError.messageKey,
        ...notice.messageParams,
      });
      if (!apiError.messageKey.startsWith('tools.')) {
        message.error(sentence);
        return;
      }
      notification[notice.isWarning ? 'warning' : 'error']({
        key: NOTICE_KEY,
        message: sentence,
        description: notice.description,
        duration: ACTION_NOTICE_SECONDS,
        btn: notice.offersSettings ? (
          <Button type="link" size="small" onClick={openToolsSettings}>
            {t('tools.settingsAction')}
          </Button>
        ) : undefined,
      });
    },
    [message, notification, openToolsSettings, t],
  );

  return useCallback(
    (repoId: string, path: string, line?: number) => {
      if (!configured) {
        // Nothing to preview. Reported, not silently redirected: the user asked to
        // open a file and is owed the reason that did not happen.
        report({ code: 'tools', messageKey: 'tools.not_configured' });
        return;
      }
      void api
        .toolPreview(repoId, path, line)
        .then((preview) => {
          modal.confirm({
            title: t('tools.confirmTitle'),
            content: (
              <div className="ag-tool-confirm">
                <div className="ag-field-sub">{t('tools.confirmShowsCommand')}</div>
                <pre className="ag-command-preview">{preview.command}</pre>
              </div>
            ),
            okText: t('tools.confirmRun'),
            cancelText: t('context.cancel'),
            onOk: async () => {
              try {
                await api.repoOpenExternal(repoId, path, line);
              } catch (error) {
                report(error);
              }
            },
          });
        })
        .catch(report);
    },
    [configured, modal, report, t],
  );
}
