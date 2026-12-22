import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, Input, Tag } from 'antd';
import { FolderOpenOutlined, ThunderboltOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { ToolCandidateDto, ToolCheckDto, ToolKindDto, ToolSettings } from '../../api/types';
import { api, isTauri, pickFile, toApiError } from '../../api/commands';
import { hostPlatform } from '../../lib/platform';
import { useRoleTemplateCheck } from '../../lib/externalRoles';
import { Field } from '../common/DialogForm';

/**
 * Autosave lands 600ms after the last keystroke (settingsStore.scheduleSave); a
 * check issued sooner would validate the previous template, so the debounced test
 * waits for that window plus a 300ms margin. The 测试 button itself checks
 * immediately. Same 600+300 debounce as PROBE_AFTER_EDIT_MS in settings/GitEnvironment.tsx.
 */
const CHECK_AFTER_EDIT_MS = 900;

/**
 * What Browse appends after the picked program path so the value is a complete
 * template for its kind. The placeholder sets are `ToolKind::required_roles()`
 * from the pure lane (core/src/domain/tools.rs): diff needs {local}/{remote},
 * merge additionally {merged}; {base} rides along because optional placeholders
 * drop cleanly when a scenario cannot supply them (the engine's own detection
 * table ships templates in exactly this shape).
 */
const SUFFIX_BY_KIND: Record<ToolKindDto, string> = {
  editor: '{file}',
  diff: '{local} {remote}',
  merge: '{local} {remote} {base} {merged}',
  terminal: '',
};

/** Explicit per-kind adoption patch — the settings field a candidate's kind fills. */
function patchFor(kind: ToolKindDto, template: string): Partial<ToolSettings> {
  switch (kind) {
    case 'editor':
      return { externalEditor: template };
    case 'diff':
      return { diffTool: template };
    case 'merge':
      return { mergeTool: template };
    case 'terminal':
      return { terminal: template };
  }
}

export interface ToolsPanelProps {
  tools: ToolSettings;
  onChange: (patch: Partial<ToolSettings>) => void;
}

/**
 * External tool settings (DESIGN.md 2.14.4): editor/diff/merge templates,
 * auto-detection, and a check that shows the exact command line a template
 * produces.
 *
 * The editor row keeps its live check while typing; the diff and merge rows got
 * their milestone (P2) and test against `tool_check_kind`, which validates the
 * template against sample role files of the same shape a real request stages —
 * nothing spawns, so the button is always safe to press. The terminal row
 * stays disabled with its M5 hint: no command reads that field yet, and a
 * switch that accepts a value nothing reads would be a lie in the UI.
 *
 * Detection never writes settings by itself: the user picks a row. A detected
 * template is a starting point, not an install decision made on the user's behalf.
 */
export function ToolsPanel({ tools, onChange }: ToolsPanelProps) {
  const { t } = useTranslation();
  const [candidates, setCandidates] = useState<ToolCandidateDto[] | null>(null);
  const [detecting, setDetecting] = useState(false);
  const [check, setCheck] = useState<ToolCheckDto | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const editor = tools.externalEditor ?? '';
  const typed = useRef(true);
  const diffCheck = useRoleTemplateCheck('diff');
  const mergeCheck = useRoleTemplateCheck('merge');

  const report = useCallback(
    (error: unknown) => {
      const apiError = toApiError(error);
      setCheckError(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
      setCheck(null);
    },
    [t],
  );

  const runCheck = useCallback(
    async (template: string) => {
      if (!isTauri()) return;
      const value = template.trim();
      if (value.length === 0) {
        setCheck(null);
        setCheckError(null);
        return;
      }
      setChecking(true);
      try {
        const result = await api.toolsCheck(value);
        setCheck(result);
        setCheckError(null);
      } catch (error) {
        report(error);
      } finally {
        setChecking(false);
      }
    },
    [report],
  );

  // Live feedback while typing, once autosave has caught up. First mount is the
  // stored value, which is worth checking once so a stale template is visible
  // without the user having to press anything.
  useEffect(() => {
    const delay = typed.current ? 0 : CHECK_AFTER_EDIT_MS;
    typed.current = false;
    const timer = window.setTimeout(() => void runCheck(editor), delay);
    return () => window.clearTimeout(timer);
  }, [editor, runCheck]);

  const detect = async () => {
    setDetecting(true);
    try {
      const found = await api.toolsDetect();
      // Every kind is on the table now that diff and merge settings are live
      // (2.14.4 P2 landed): an editor-only filter used to be honest, today it
      // would silently throw away the entries the user wants most.
      setCandidates(found);
    } catch (error) {
      report(error);
    } finally {
      setDetecting(false);
    }
  };

  const browse = async (kind: ToolKindDto) => {
    const selected = await pickFile({
      title: t(`tools.${kind === 'editor' ? 'external_editor' : `${kind}_tool`}`),
      filterName: t(`tools.${kind === 'editor' ? 'external_editor' : `${kind}_tool`}`),
      // A POSIX dev host has no .exe; no filter there rather than a wrong one.
      extensions: hostPlatform() === 'windows' ? ['exe', 'cmd', 'bat'] : [],
    });
    if (!selected) return;
    // The placeholder suffix is what makes the value a template rather than a
    // program path; the detection table's rows already carry theirs.
    const suffix = SUFFIX_BY_KIND[kind];
    onChange(patchFor(kind, [selected, suffix].join(' ').trim()));
  };

  const current = editor.trim();
  const fieldFor = (kind: ToolKindDto) => tools[patchKey(kind)] ?? '';
  return (
    <div className="ag-settings-block">
      <div className="ag-field-sub">{t('tools.intro')}</div>
      <Field label={t('tools.external_editor')} hint={t('tools.editorHint')} error={checkError}>
        <div className="ag-settings-inline">
          <Input
            size="small"
            className="ag-settings-gitpath"
            value={editor}
            placeholder={t('tools.editorPlaceholder')}
            spellCheck={false}
            onChange={(event) => {
              typed.current = true;
              const next = event.target.value;
              onChange({ externalEditor: next.trim().length > 0 ? next : null });
            }}
          />
          <Button size="small" icon={<FolderOpenOutlined />} disabled={!isTauri()} onClick={() => void browse('editor')}>
            {t('settings.gitPathBrowse')}
          </Button>
          <Button
            size="small"
            icon={<ThunderboltOutlined />}
            loading={checking}
            disabled={!isTauri() || current.length === 0}
            onClick={() => void runCheck(current)}
          >
            {t('tools.test')}
          </Button>
        </div>
        {check ? (
          <div className="ag-settings-probe">
            <div className="ag-settings-probe-line">
              <Tag color={check.programFound ? 'green' : 'red'}>{t('tools.testOk')}</Tag>
              {check.programFound ? null : (
                <span className="ag-settings-probe-note">{t('tools.testProgramMissing')}</span>
              )}
            </div>
            <pre className="ag-command-preview">{check.command}</pre>
          </div>
        ) : null}
      </Field>
      <Field label={t('tools.detect')} hint={candidates && candidates.length === 0 ? t('tools.detectEmpty') : undefined}>
        <div className="ag-settings-inline">
          <Button size="small" loading={detecting} disabled={!isTauri()} onClick={() => void detect()}>
            {t('tools.detect')}
          </Button>
        </div>
        {candidates && candidates.length > 0 ? (
          <div className="ag-tool-candidates">
            {candidates.map((candidate) => {
              const target = fieldFor(candidate.kind);
              return (
                <div className="ag-tool-candidate" key={candidate.kind + candidate.program}>
                  <div className="ag-tool-candidate-text">
                    <span className="ag-tool-candidate-name">{candidate.name}</span>
                    <span className="ag-field-sub">{t('tools.detectedAt', { program: candidate.program })}</span>
                    <code className="ag-tool-candidate-template">{candidate.template}</code>
                  </div>
                  <Button
                    size="small"
                    type={candidate.template === target ? 'primary' : 'default'}
                    disabled={candidate.template === target}
                    onClick={() => {
                      typed.current = true;
                      onChange(patchFor(candidate.kind, candidate.template));
                    }}
                  >
                    {t('tools.use')}
                  </Button>
                </div>
              );
            })}
          </div>
        ) : null}
      </Field>
      <RoleField
        label={t('tools.diff_tool')}
        hint={t('tools.diffHint')}
        value={tools.diffTool ?? ''}
        placeholder={t('tools.diffPlaceholder')}
        onChange={(next) => onChange({ diffTool: next.trim().length > 0 ? next : null })}
        onBrowse={() => void browse('diff')}
        onTest={(value) => void diffCheck.run(value)}
        check={diffCheck}
      />
      <RoleField
        label={t('tools.merge_tool')}
        hint={t('tools.mergeHint')}
        value={tools.mergeTool ?? ''}
        placeholder={t('tools.mergePlaceholder')}
        onChange={(next) => onChange({ mergeTool: next.trim().length > 0 ? next : null })}
        onBrowse={() => void browse('merge')}
        onTest={(value) => void mergeCheck.run(value)}
        check={mergeCheck}
      />
      <Field label={t('tools.terminal')} hint={t('tools.milestoneTerminal')}>
        <Input size="small" value={tools.terminal ?? ''} disabled placeholder={t('tools.terminalPlaceholder')} />
      </Field>
    </div>
  );
}

/** The settings key of a kind, as the explicit switch that patchFor implies. */
function patchKey(kind: ToolKindDto): keyof ToolSettings {
  switch (kind) {
    case 'editor':
      return 'externalEditor';
    case 'diff':
      return 'diffTool';
    case 'merge':
      return 'mergeTool';
    case 'terminal':
      return 'terminal';
  }
}

interface RoleFieldProps {
  label: string;
  hint: string;
  value: string;
  placeholder: string;
  onChange: (next: string) => void;
  onBrowse: () => void;
  onTest: (template: string) => void;
  check: ReturnType<typeof useRoleTemplateCheck>;
}

/**
 * One editable role template row (diff/merge): input, Browse, and the kind's
 * Test button with the same verdict display as the editor row. The check runs
 * only on press — the live-while-typing loop is editor-only, so two more
 * debounced IPC calls per keystroke would be noise, not feedback.
 */
function RoleField({ label, hint, value, placeholder, onChange, onBrowse, onTest, check }: RoleFieldProps) {
  const { t } = useTranslation();
  return (
    <Field label={label} hint={hint} error={check.error}>
      <div className="ag-settings-inline">
        <Input
          size="small"
          className="ag-settings-gitpath"
          value={value}
          placeholder={placeholder}
          spellCheck={false}
          onChange={(event) => onChange(event.target.value)}
        />
        <Button size="small" icon={<FolderOpenOutlined />} disabled={!isTauri()} onClick={onBrowse}>
          {t('settings.gitPathBrowse')}
        </Button>
        <Button
          size="small"
          icon={<ThunderboltOutlined />}
          loading={check.checking}
          disabled={!isTauri() || value.trim().length === 0}
          onClick={() => onTest(value)}
        >
          {t('tools.test')}
        </Button>
      </div>
      {check.result ? (
        <div className="ag-settings-probe">
          <div className="ag-settings-probe-line">
            <Tag color={check.result.programFound ? 'green' : 'red'}>{t('tools.testOk')}</Tag>
            {check.result.programFound ? null : (
              <span className="ag-settings-probe-note">{t('tools.testProgramMissing')}</span>
            )}
          </div>
          <pre className="ag-command-preview">{check.result.command}</pre>
        </div>
      ) : null}
    </Field>
  );
}
