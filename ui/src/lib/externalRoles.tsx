import { useCallback, useState } from 'react';
import { App as AntApp, Button } from 'antd';
import { useTranslation } from 'react-i18next';
import type { DiffScenarioDto, ToolCheckDto, ToolKindDto, ToolSettings } from '../api/types';
import { api, toApiError } from '../api/commands';
import { useSettingsStore } from '../store/settingsStore';
import { useUiStore } from '../store/uiStore';
import { toolNoticeOf } from './toolErrorNotice';

/**
 * Shared preview-confirm-launch flow for the external diff/merge lane
 * (DESIGN.md 2.14.4, 4.10 「模板命令执行前展示完整命令」).
 *
 * This is `lib/openEditor.tsx` generalised to the role kinds: the editor lane
 * keeps its own hook (its call shape is `(path, line)` and its confirm copy is
 * editor-specific), and everything the two flows genuinely share - the notice
 * that names the broken setting, the command preview modal, the error mapping -
 * lives here so a third kind does not fork a third copy. The engine contract
 * makes the sharing safe: preview and open re-run the same pipeline
 * (gate → plan → stage → resolve), so the line the user confirms is the line
 * that runs, and every template failure arrives as a `tools.*` message key
 * whose `context` is the setting key to fix.
 */

/**
 * One notice key across the whole external-tool surface: an editor notice and
 * a merge notice appearing at once would be two rows telling the same story.
 * Same key as openEditor.tsx uses on purpose.
 */
const NOTICE_KEY = 'external-tool';

/**
 * How long the notice stays up when it offers a button — the same window as
 * openEditor.tsx's ACTION_NOTICE_SECONDS: roughly double AntD's read-only
 * default, because the notice is read *and* acted on.
 */
const ACTION_NOTICE_SECONDS = 10;

/** The settings field a kind edits; the UI-side twin of `ToolKind::settings_key()`. */
const FIELD_BY_KIND: Record<ToolKindDto, keyof ToolSettings> = {
  editor: 'externalEditor',
  diff: 'diffTool',
  merge: 'mergeTool',
  terminal: 'terminal',
};

interface ToolFlow {
  /** Preview → confirm the exact command line → launch. */
  run: (confirmTitle: string, preview: () => Promise<{ command: string }>, launch: () => Promise<unknown>) => void;
  /** The notice that names the broken setting (same shape as openEditor.tsx). */
  report: (error: unknown) => void;
}

function useToolFlow(): ToolFlow {
  const { t } = useTranslation();
  const { modal, message, notification } = AntApp.useApp();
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

  const run = useCallback(
    (
      confirmTitle: string,
      preview: () => Promise<{ command: string }>,
      launch: () => Promise<unknown>,
    ) => {
      void preview()
        .then((result) => {
          modal.confirm({
            title: confirmTitle,
            content: (
              <div className="ag-tool-confirm">
                <div className="ag-field-sub">{t('tools.confirmShowsCommand')}</div>
                <pre className="ag-command-preview">{result.command}</pre>
              </div>
            ),
            okText: t('tools.confirmRun'),
            cancelText: t('context.cancel'),
            onOk: async () => {
              try {
                await launch();
              } catch (error) {
                report(error);
              }
            },
          });
        })
        .catch(report);
    },
    [modal, report, t],
  );

  return { run, report };
}

/**
 * A configured external diff/merge tool, keyed by kind. Unset (or whitespace)
 * means "not configured" exactly like the editor gate: the engine would answer
 * `tools.not_configured`, and reporting that up front skips a round trip while
 * keeping the same notice.
 */
export function useToolConfigured(kind: ToolKindDto): boolean {
  const field = FIELD_BY_KIND[kind];
  return useSettingsStore((state) => Boolean(state.settings.tools[field]?.trim()));
}

/**
 * Open a changed file in the external diff tool (2.14.4): the
 * working-copy-vs-HEAD scenario of one path — the same content the built-in
 * diff pane shows, handed to the user's tool instead.
 */
export function useExternalDiff(): (repoId: string, path: string) => void {
  const { t } = useTranslation();
  const { run, report } = useToolFlow();
  const configured = useToolConfigured('diff');
  return useCallback(
    (repoId: string, path: string) => {
      const scenario: DiffScenarioDto = { kind: 'worktreeVsHead', path };
      if (!configured) {
        // Nothing to preview. Reported, not silently ignored: the user asked
        // for the diff and is owed the reason it did not happen.
        report({ code: 'tools', messageKey: 'tools.not_configured' });
        return;
      }
      run(
        t('tools.confirmDiffTitle'),
        () => api.toolDiffPreview(repoId, scenario),
        () => api.toolDiffOpen(repoId, scenario),
      );
    },
    [configured, report, run, t],
  );
}

/**
 * Open a conflicted file in the external merge tool (2.10.2, 2.14.4). The tool
 * edits its staged copy of the merged file; marking the conflict resolved
 * stays on the dialog's save path — see the write-back note on the Rust
 * `stage()` — so this call never mutates the repository beyond what the tool
 * itself writes to its own staged files.
 */
export function useExternalMerge(): (repoId: string, path: string) => void {
  const { t } = useTranslation();
  const { run, report } = useToolFlow();
  const configured = useToolConfigured('merge');
  return useCallback(
    (repoId: string, path: string) => {
      if (!configured) {
        report({ code: 'tools', messageKey: 'tools.not_configured' });
        return;
      }
      run(
        t('tools.confirmMergeTitle'),
        () => api.toolMergePreview(repoId, path),
        () => api.toolMergeOpen(repoId, path),
      );
    },
    [configured, report, run, t],
  );
}

export interface RoleCheck {
  result: ToolCheckDto | null;
  error: string | null;
  checking: boolean;
  run: (template: string) => Promise<void>;
}

/**
 * Run one kind's settings 「测试」 (`tool_check_kind`): validate the template
 * the panel is editing against sample role files. The verdict shape is the
 * editor check's (command line + program-found tag); only the command differs,
 * and nothing on this path spawns a process or touches disk.
 */
export function useRoleTemplateCheck(kind: ToolKindDto): RoleCheck {
  const { t } = useTranslation();
  const [result, setResult] = useState<ToolCheckDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const run = useCallback(
    async (template: string) => {
      const value = template.trim();
      if (value.length === 0) {
        setResult(null);
        setError(null);
        return;
      }
      setChecking(true);
      try {
        const check = await api.toolCheckKind(value, kind);
        setResult(check);
        setError(null);
      } catch (failure) {
        const apiError = toApiError(failure);
        setResult(null);
        setError(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
      } finally {
        setChecking(false);
      }
    },
    [kind, t],
  );
  return { result, error, checking, run };
}
