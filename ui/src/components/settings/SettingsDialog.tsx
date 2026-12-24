import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent } from 'react';
import { App as AntApp, Button, Checkbox, Input, InputNumber, Modal, Radio, Select, Spin } from 'antd';
import { useTranslation } from 'react-i18next';
import { FolderOpenOutlined } from '@ant-design/icons';
import { useTourStore } from '../../store/tourStore';
import type {
  AppDirDto,
  AppDirKind,
  BehaviorSettings,
  CredentialMode,
  DiffSettings,
  DiffViewMode,
  GitSettings,
  Settings,
  SoftwareUpdateSettings,
  ToolSettings,
  UpdateStrategy,
} from '../../api/types';
import type { DoubleClickAction, AppearanceSettings, Density, HighlightLevel, LanguageMode, SettingsTheme } from '../../api/types';
import { api, isTauri, pickFile, pickSaveFile } from '../../api/commands';
import { CONTEXT_LINES_MAX, CONTEXT_LINES_MIN, DEFAULT_CONTEXT_LINES } from '../../lib/diffContext';
import {
  DEFAULT_RESTORE_DIFF_TABS,
  DEFAULT_RESTORE_OPEN_TABS,
  MAX_RESTORE_DIFF_TABS,
  MAX_RESTORE_TABS,
} from '../../lib/restoreBounds';
import {
  DEFAULT_MAX_OPEN_REPOS,
  MAX_OPEN_REPOS_MAX,
  MAX_OPEN_REPOS_MIN,
} from '../../lib/sessionCapacity';
import { messageKeyOf } from '../../lib/repoOps';
import {
  effectiveAppearance,
  effectiveDiff,
  effectiveGit,
  repositoryOverrides,
  type DiffOverrideKey,
  type ScalarOverrideKey,
} from '../../lib/settingsScope';
import { IconButton } from '../common/Ui';
import {
  UI_SCALE_MAX,
  UI_SCALE_MIN,
  FONT_SIZE_DEFAULT,
  FONT_SIZE_MAX,
  FONT_SIZE_MIN,
  selectActiveRepo,
  useAppStore,
} from '../../store/appStore';
import { useSettingsStore } from '../../store/settingsStore';
import { LANGUAGES } from '../../i18n/languageMeta';
import type { ContrastMode } from '../../lib/contrast';
import { useUiStore, type SettingsSection } from '../../store/uiStore';
import { useTrustStore } from '../../store/trustStore';
import { DialogError, Field } from '../common/DialogForm';
import { CredentialsPanel } from './CredentialsPanel';
import { GitEnvironment } from './GitEnvironment';
import {
  diffOverrideMarker,
  diffRemoval,
  RepositoryOverridesPanel,
  scalarOverrideMarker,
  scalarRemoval,
} from './RepositoryOverridesPanel';
import { ToolsPanel } from './ToolsPanel';
import { UpdatePanel } from './UpdatePanel';

/**
 * Lazy on purpose, and not for this file's own code size: `ThirdPartyNotices`
 * dynamic-imports the ~478 KB generated manifests, so it must not be statically
 * reachable from this chunk — a plain import here would pull the JSON into the
 * settings chunk and defeat the split (the panel keeps its own loading state for
 * the fetch this triggers).
 */
const ThirdPartyNotices = lazy(() =>
  import('./ThirdPartyNotices').then((m) => ({ default: m.ThirdPartyNotices })),
);

/**
 * File name the save dialog suggests. The base matches the settings document on
 * disk so an export is recognisable next to the live file, and the extension
 * list is what that document actually is (DESIGN.md 2.13.1 支持 "导入/导出").
 */
const SETTINGS_EXPORT_BASE = 'settings';
const SETTINGS_EXTENSIONS = ['json'];

export interface SettingsDialogProps {
  open: boolean;
  section: SettingsSection;
  onClose: () => void;
}

export function SettingsDialog({ open, section, onClose }: SettingsDialogProps) {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const repoRoot = useAppStore(
    (state) => selectActiveRepo(state)?.root ?? null,
  );
  /* High contrast (O6) is an ordinary appearance field now: `appearance.contrast`
     is the three-state stance the engine persists (ContrastMode in settings.rs),
     so the radio edits the settings document like theme/density do — which is
     also what makes 取消 roll it back. The pre-paint localStorage mirror is
     written downstream by appStore.setContrastMode, never from here. */
  const trustReport = useTrustStore((state) => (repoId ? state.reports[repoId] ?? null : null));
  const settings = useSettingsStore((state) => state.settings);
  const loaded = useSettingsStore((state) => state.loaded);
  const loading = useSettingsStore((state) => state.loading);
  const saving = useSettingsStore((state) => state.saving);
  const error = useSettingsStore((state) => state.error);
  // The refusal's unlocalisable half (`refusalOf` in the store). `settings.over_cap`
  // interpolates it — the `<actual> > <limit>` pair — and the sibling banner already
  // renders the same store state with it (SettingsDocumentBanner's retry toast), so
  // the dialog reading the key without it would say 「larger than this version
  // reads ()」 where the banner says the two numbers.
  const errorContext = useSettingsStore((state) => state.errorContext);
  const saveError = useSettingsStore((state) => state.saveError);
  const saveErrorContext = useSettingsStore((state) => state.saveErrorContext);
  const load = useSettingsStore((state) => state.load);
  const patch = useSettingsStore((state) => state.patch);
  const patchRepositoryOverride = useSettingsStore((state) => state.patchRepositoryOverride);
  const patchRepositoryDiffOverride = useSettingsStore((state) => state.patchRepositoryDiffOverride);
  const clearRepositoryOverrides = useSettingsStore((state) => state.clearRepositoryOverrides);
  const replace = useSettingsStore((state) => state.replace);
  const save = useSettingsStore((state) => state.save);
  const retrySave = useSettingsStore((state) => state.retrySave);
  const cancelChanges = useSettingsStore((state) => state.cancelChanges);
  const resetToDefaults = useSettingsStore((state) => state.resetToDefaults);
  const openDialog = useUiStore((state) => state.openDialog);

  const [activeKey, setActiveKey] = useState<SettingsSection>(section);
  /** Sections opened in this dialog session; a pane mounts on first visit, then stays
   *  mounted so in-page edits survive navigating away and back. */
  const [visitedKeys, setVisitedKeys] = useState<SettingsSection[]>([section]);
  const [baseline, setBaseline] = useState<Settings | null>(null);
  const [protectedText, setProtectedText] = useState('');
  /** The repository tab's buffer for the protected-branch *override* (2.13.1 作用域). */
  const [overrideProtectedText, setOverrideProtectedText] = useState('');
  /** Folders shown on the privacy tab; resolved by the backend on demand. */
  const [privacyDirs, setPrivacyDirs] = useState<AppDirDto[]>([]);
  const [privacyLoading, setPrivacyLoading] = useState(false);
  const [privacyError, setPrivacyError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setActiveKey(section);
    setVisitedKeys([section]);
    setProtectedText(settings.git.protectedBranches.join('\n'));
    // The override buffer mirrors the *override*, not the effective list: an
    // absent key is an empty editor, and 恢复全局 empties it again (2.13.1).
    setOverrideProtectedText(repoRoot ? (settings.repositories[repoRoot]?.protectedBranches ?? []).join('\n') : '');
    // Baseline is captured once per open; live edits must not reset the form. A
    // dialog opened before the startup read finished has no baseline yet: the
    // effect below fills it in when the document arrives, instead of this one
    // re-running on `loaded` and throwing away edits and the chosen section.
    if (loaded) setBaseline(settings);
    else {
      setBaseline(null);
      void load();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  // Requesting another section while the dialog is open moves to it (and mounts
  // its pane once); in-dialog tab clicks use the local setter and never re-seed.
  useEffect(() => {
    if (!open) return;
    setActiveKey(section);
    setVisitedKeys((visited) => (visited.includes(section) ? visited : [...visited, section]));
  }, [open, section]);

  // The startup read was still running when the dialog opened: adopt its
  // document as the baseline the moment it lands, before any edit was made.
  useEffect(() => {
    if (!open || baseline !== null || loading) return;
    // A read still starting (error null, not loaded) must not be mistaken for
    // its answer; a refused read leaves `loaded` false for good and still has
    // to seed the defaults the form is showing, so 取消 can restore them.
    if (!loaded && error === null) return;
    setBaseline(settings);
    setProtectedText(settings.git.protectedBranches.join('\n'));
    setOverrideProtectedText(repoRoot ? (settings.repositories[repoRoot]?.protectedBranches ?? []).join('\n') : '');
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, loaded, loading, error, baseline]);

  const patchAppearance = (next: Partial<AppearanceSettings>) =>
    patch((current) => ({ ...current, appearance: { ...current.appearance, ...next } }));
  const patchGit = (next: Partial<GitSettings>) => patch((current) => ({ ...current, git: { ...current.git, ...next } }));
/** Renderer options (5.4 toolbar, 2.13.1 Diff); mirrors `DiffViewMode`. */
const VIEW_MODE_OPTIONS: { value: DiffViewMode; key: string }[] = [
  { value: 'side', key: 'diff.sideBySide' },
  { value: 'unified', key: 'diff.unified' },
];

  const patchDiff = (next: Partial<DiffSettings>) => patch((current) => ({ ...current, diff: { ...current.diff, ...next } }));
  const patchBehavior = (next: Partial<BehaviorSettings>) =>
    patch((current) => ({ ...current, behavior: { ...current.behavior, ...next } }));
  const patchTools = (next: Partial<ToolSettings>) =>
    patch((current) => ({ ...current, tools: { ...current.tools, ...next } }));
  // The update tab is a second writer for `dismissedVersion`: `update_dismiss`
  // writes settings.json engine-side, so the panel re-applies the value here to
  // keep this store's copy (and its debounced save) from clobbering it.
  const patchSoftwareUpdate = (next: Partial<SoftwareUpdateSettings>) =>
    patch((current) => ({ ...current, softwareUpdate: { ...current.softwareUpdate, ...next } }));

  const commitProtected = (text: string) => {
    setProtectedText(text);
    patchGit({
      protectedBranches: text
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean),
    });
  };

  // Scope resolution for the override markers (2.13.1 作用域). These helpers are
  // the single mirror of Rust `Settings::effective()` (see settingsScope.ts), so
  // the dialog never re-implements a fallback chain of its own.
  const overrideRecord = repositoryOverrides(settings, repoRoot);
  /** What the active repository actually resolves to; the marker's "other side". */
  const effectiveScopes = {
    appearance: effectiveAppearance(settings, repoRoot),
    git: effectiveGit(settings, repoRoot),
    diff: effectiveDiff(settings, repoRoot),
  };

  /** Typing always writes the key: an empty editor overrides to "nothing protected". */
  const commitOverrideProtected = (text: string) => {
    setOverrideProtectedText(text);
    if (!repoRoot) return;
    patchRepositoryOverride(repoRoot, {
      protectedBranches: text
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean),
    });
  };

  /** 恢复全局 = remove the key (2.13.1); the store drops it and the fallback returns. */
  const restoreOverrideScalar = (key: ScalarOverrideKey) => {
    if (!repoRoot) return;
    if (key === 'protectedBranches') setOverrideProtectedText('');
    patchRepositoryOverride(repoRoot, scalarRemoval(key));
  };

  const restoreOverrideDiff = (key: DiffOverrideKey) => {
    if (!repoRoot) return;
    patchRepositoryDiffOverride(repoRoot, diffRemoval(key));
  };

  const restoreOverrideAll = () => {
    if (!repoRoot) return;
    setOverrideProtectedText('');
    clearRepositoryOverrides(repoRoot);
  };

  // The privacy tab is read-only and its paths only matter while it is open, so
  // the folders are resolved when the tab is reached: never at startup, where the
  // cost would be paid for a panel almost nobody looks at.
  useEffect(() => {
    if (!open || activeKey !== 'privacy') return;
    let cancelled = false;
    setPrivacyLoading(true);
    setPrivacyError(null);
    void api
      .settingsAppDirs()
      .then((dirs) => {
        if (!cancelled) setPrivacyDirs(dirs);
      })
      .catch((error: unknown) => {
        if (!cancelled) setPrivacyError(messageKeyOf(error));
      })
      .finally(() => {
        if (!cancelled) setPrivacyLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, activeKey]);

  /** Surfaces an engine error as a translated toast, falling back to its code. */
  const reportError = (error: unknown) => {
    const key = messageKeyOf(error);
    message.error(t(key, { defaultValue: key }));
  };

  const revealDir = async (kind: AppDirKind) => {
    try {
      await api.settingsOpenDir(kind);
    } catch (error) {
      reportError(error);
    }
  };

  /**
   * Exports exactly what the dialog is showing, unsaved edits included: a file
   * written from disk behind the user's back would not match the form on screen.
   */
  const exportSettings = async () => {
    if (!isTauri()) {
      // The browser shell has neither a file dialog nor a settings document;
      // saying so beats a button that quietly does nothing.
      message.warning(t('settings.needDesktop'));
      return;
    }
    const path = await pickSaveFile({
      title: t('settings.exportTitle'),
      filterName: t('settings.settingsFilter'),
      extensions: SETTINGS_EXTENSIONS,
      defaultName: SETTINGS_EXPORT_BASE + ".json",
    });
    if (!path) return;
    try {
      await api.settingsExport(settings, path);
      message.success(t('settings.exported'));
    } catch (error) {
      reportError(error);
    }
  };

  /**
   * Imports into the form only. Nothing reaches disk until Save, so the schema
   * gate can reject a newer file, or the user can change their mind, without a
   * working configuration having already been overwritten.
   */
  const importSettings = async () => {
    if (!isTauri()) {
      message.warning(t('settings.needDesktop'));
      return;
    }
    const path = await pickFile({
      title: t('settings.importTitle'),
      filterName: t('settings.settingsFilter'),
      extensions: SETTINGS_EXTENSIONS,
    });
    if (!path) return;
    try {
      const imported = await api.settingsImport(path);
      replace(imported);
      // The protected-branch textareas mirror the document and would otherwise
      // go on showing the previous values. The override buffer re-seeds from the
      // imported record of the *active* repository (2.13.1).
      setProtectedText(imported.git.protectedBranches.join('\n'));
      setOverrideProtectedText(
        repoRoot ? (imported.repositories[repoRoot]?.protectedBranches ?? []).join('\n') : '',
      );
      message.success(t('settings.imported'));
    } catch (error) {
      reportError(error);
    }
  };

  const appearanceItems = useMemo(() => {
    // Markers on the global tabs (2.13.1): only where the active repository has
    // the override *key*, stating what the repository actually resolves to
    // (`settings.overrideEffectiveValue` -- an effective value equals the
    // override wherever the key is present) and restoring it by removing the
    // key. The global controls themselves keep editing the global values.
    const globalScalarMarker = (key: ScalarOverrideKey) =>
      scalarOverrideMarker(t, overrideRecord, key, effectiveScopes, 'settings.overrideEffectiveValue', () =>
        restoreOverrideScalar(key),
      );
    const globalDiffMarker = (key: DiffOverrideKey) =>
      diffOverrideMarker(t, overrideRecord, key, effectiveScopes, 'settings.overrideEffectiveValue', () =>
        restoreOverrideDiff(key),
      );
    const globalProtectedMarker = globalScalarMarker('protectedBranches');
    return [
      {
        key: 'appearance',
        label: t('settings.appearance'),
        children: (
          <div className="ag-settings-section">
            <section className="ag-settings-group">
              <h3 className="ag-settings-group-title">{t('settings.displayGroup')}</h3>
              <Field label={t('settings.uiScale')} hint={t('settings.uiScaleHint')}>
                <div className="ag-settings-inline">
                  <InputNumber
                    className="ag-settings-number"
                    min={UI_SCALE_MIN * 100}
                    max={UI_SCALE_MAX * 100}
                    step={10}
                    size="small"
                    value={Math.round(settings.appearance.uiScale * 100)}
                    onChange={(value) =>
                      patchAppearance({
                        uiScale:
                          typeof value === 'number'
                            ? Math.min(UI_SCALE_MAX, Math.max(UI_SCALE_MIN, value / 100))
                            : 1,
                      })
                    }
                    suffix="%"
                  />
                  {globalScalarMarker('uiScale')}
                </div>
              </Field>
              <Field label={t('settings.fontSize')} hint={t('settings.fontSizeHint')}>
                <div className="ag-settings-inline">
                  <InputNumber
                    className="ag-settings-number"
                    min={FONT_SIZE_MIN}
                    max={FONT_SIZE_MAX}
                    step={1}
                    size="small"
                    value={settings.appearance.fontSize}
                    onChange={(value) =>
                      patchAppearance({
                        fontSize:
                          typeof value === 'number' ? value : FONT_SIZE_DEFAULT,
                      })
                    }
                    suffix="px"
                  />
                </div>
              </Field>
            </section>
            <section className="ag-settings-group">
              <h3 className="ag-settings-group-title">{t('settings.theme')}</h3>
              <Field label={t('settings.theme')}>
                <div className="ag-settings-inline">
                  <Radio.Group
                    value={settings.appearance.theme}
                    onChange={(event) => patchAppearance({ theme: event.target.value as SettingsTheme })}
                  >
                    <Radio value="light">{t('shell.light')}</Radio>
                    <Radio value="dark">{t('shell.dark')}</Radio>
                    <Radio value="system">{t('shell.system')}</Radio>
                  </Radio.Group>
                  {globalScalarMarker('theme')}
                </div>
              </Field>
              <Field label={t('settings.language')}>
                <Select
                  value={settings.appearance.language}
                  onChange={(value) => patchAppearance({ language: value as LanguageMode })}
                  // System first, then every catalog language by its endonym —
                  // 9 options no longer fit a radio row (the endonym is deliberate:
                  // a user lost in unreadable copy still recognises their own
                  // language's name in its own script).
                  options={[
                    { value: 'system', label: t('shell.system') },
                    ...LANGUAGES.map((entry) => ({ value: entry.mode, label: `${entry.endonym} (${entry.code})` })),
                  ]}
                />
              </Field>
              <Field label={t('settings.contrast')} hint={t('settings.contrastHint')}>
                <Radio.Group
                  value={settings.appearance.contrast}
                  onChange={(event) => {
                    // A plain appearance write (2.13.1): settingsStore.patch →
                    // applyAppearance → appStore.setContrastMode, which writes the
                    // ai-git.contrast pre-paint cache and repaints this session.
                    // `system` withdraws the choice, so prefers-contrast decides
                    // again live and at next startup; 取消 rolls it back with the
                    // rest of the form because the value now lives in the document.
                    patchAppearance({ contrast: event.target.value as ContrastMode });
                  }}
                >
                  <Radio value="system">{t('settings.contrastSystem')}</Radio>
                  <Radio value="standard">{t('settings.contrastStandard')}</Radio>
                  <Radio value="high">{t('settings.contrastHigh')}</Radio>
                </Radio.Group>
              </Field>
            </section>
            <section className="ag-settings-group">
              <h3 className="ag-settings-group-title">{t('settings.density')}</h3>
              <Field label={t('settings.density')}>
                <Select
                  size="small"
                  value={settings.appearance.density}
                  onChange={(value) => patchAppearance({ density: value as Density })}
                  options={[
                    { value: 'compact', label: t('settings.densityCompact') },
                    { value: 'comfortable', label: t('settings.densityComfortable') },
                  ]}
                />
              </Field>
            </section>
            {/* 2.13.2 「之后可从设置页重新进入」: the tour's real door. Closing first is
                not politeness — the tour points at the interface this dialog covers, so
                a tour launched over a closed settings window would spotlight a modal. */}
            <Field hint={t('settings.tourHint')} label={t('settings.tour')}>
              <Button
                onClick={() => {
                  onClose();
                  useTourStore.getState().open(0);
                }}
                size="small"
              >
                {t('tour.launch')}
              </Button>
            </Field>
          </div>
        ),
      },
      {
        key: 'git',
        label: t('settings.git'),
        children: (
          <div className="ag-settings-section">
            <GitEnvironment
              gitPath={settings.git.gitPath}
              onChange={(gitPath) => patchGit({ gitPath })}
            />
            <Field label={t('settings.autoFetch')}>
              <div className="ag-settings-inline">
                <Checkbox
                  checked={settings.git.autoFetchEnabled}
                  onChange={(event) => patchGit({ autoFetchEnabled: event.target.checked })}
                >
                  {t('settings.autoFetchEnabled')}
                </Checkbox>
                <InputNumber
                  size="small"
                  min={1}
                  max={1440}
                  value={settings.git.autoFetchMinutes}
                  disabled={!settings.git.autoFetchEnabled}
                  onChange={(value) => patchGit({ autoFetchMinutes: typeof value === 'number' ? value : 20 })}
                  suffix={t('settings.minutes')}
                />
              </div>
            </Field>
            <Field label={t('settings.updateStrategy')} hint={t('settings.updateStrategyHint')}>
              <div className="ag-settings-inline">
                <Select
                  size="small"
                  value={settings.git.updateStrategy}
                  onChange={(value) => patchGit({ updateStrategy: value as UpdateStrategy })}
                  options={[
                    { value: 'ask', label: t('settings.strategyAsk') },
                    { value: 'merge', label: t('sync.strategyMerge') },
                    { value: 'rebase', label: t('sync.strategyRebase') },
                    { value: 'reset', label: t('sync.strategyReset') },
                  ]}
                />
                {globalScalarMarker('updateStrategy')}
              </div>
            </Field>
            {/* 2.11.3 「或设置自动更新」: the shortcut the Push Rejected panel's
                「记住此选择」 can also turn on, exposed here so the user can find it
                before their first rejection instead of only from inside one. The
                guardrails live in `pushRecovery.autoUpdateAction`, so this row states
                them rather than the call site having to remember them. */}
            <Field label={t('settings.pushAutoUpdate')} hint={t('settings.pushAutoUpdateHint')}>
              <div className="ag-settings-inline">
                <Checkbox
                  checked={settings.git.pushAutoUpdate}
                  onChange={(event) => patchGit({ pushAutoUpdate: event.target.checked })}
                >
                  {t('settings.pushAutoUpdate')}
                </Checkbox>
                {globalScalarMarker('pushAutoUpdate')}
              </div>
            </Field>
            {/* 2.11.3 audit gap ②: the Update dialog's two IDEA checkboxes gain
                remembered defaults. These rows preselect the dialog only -- the
                destructive tier of an update (parking uncommitted work in an
                invisible stash entry; deleting a local branch that may be a
                commit's only record) still needs the click in the dialog on
                every run unless the user turns the default on (D48). */}
            <Field label={t('settings.updateStashChanges')} hint={t('settings.updateStashChangesHint')}>
              <div className="ag-settings-inline">
                <Checkbox
                  checked={settings.git.updateStashChanges}
                  onChange={(event) => patchGit({ updateStashChanges: event.target.checked })}
                >
                  {t('settings.updateStashChanges')}
                </Checkbox>
                {globalScalarMarker('updateStashChanges')}
              </div>
            </Field>
            <Field label={t('settings.updateCleanDeleted')} hint={t('settings.updateCleanDeletedHint')}>
              <div className="ag-settings-inline">
                <Checkbox
                  checked={settings.git.updateCleanDeleted}
                  onChange={(event) => patchGit({ updateCleanDeleted: event.target.checked })}
                >
                  {t('settings.updateCleanDeleted')}
                </Checkbox>
                {globalScalarMarker('updateCleanDeleted')}
              </div>
            </Field>
            <Field label={t('settings.protectedBranches')} hint={t('settings.protectedHint')}>
              <Input.TextArea
                className="ag-settings-textarea"
                value={protectedText}
                rows={3}
                spellCheck={false}
                placeholder={'main\nrelease/*'}
                onChange={(event) => commitProtected(event.target.value)}
              />
              {globalProtectedMarker ? <div className="ag-field-sub">{globalProtectedMarker}</div> : null}
            </Field>
            <Field label={t('settings.hooks')} hint={t('settings.runHooksHint')}>
              <Checkbox
                checked={settings.git.runHooks}
                onChange={(event) => patchGit({ runHooks: event.target.checked })}
              >
                {t('settings.runHooks')}
              </Checkbox>
            </Field>
            <Field label={t('settings.fileWatch')} hint={t('settings.fileWatchHint')}>
              <Checkbox
                checked={settings.git.fileWatch}
                onChange={(event) => patchGit({ fileWatch: event.target.checked })}
              >
                {t('settings.fileWatch')}
              </Checkbox>
            </Field>
            {/* 2.10.3 「自动应用非冲突更改」 is live: the conflict editor runs a
                Both-scoped automatic pass on open while this is on, and the
                engine's classification decides what it may take (an ancestor
                section is the proof; plain-style files get nothing and are told
                why). The pass never writes — the editor shows the result and the
                user saves or reverts. Same honesty rule as signing below: a control
                the engine ignores stays disabled; both of these are wired. */}
            <Field label={t('settings.autoApply')} hint={t('settings.autoApplyHint')}>
              <Checkbox
                checked={settings.git.autoApplyNonConflicting}
                onChange={(event) => patchGit({ autoApplyNonConflicting: event.target.checked })}
              >
                {t('settings.autoApply')}
              </Checkbox>
            </Field>
            {/* Signature and credential policy (DESIGN.md 2.13.1 Git: 签名、
                凭据策略). Signing is live end-to-end: `settings_save` pushes the
                flag (`set_sign_commits`), the router materialises the per-commit
                tri-state from it, and the write lane produces the signature through
                the system tool rather than handling key material itself (4.10). The
                hint therefore states the *precondition* the app cannot satisfy for
                the user — a tool and a key — and points at the page above that
                reports whether both are actually there, instead of the old milestone
                note. That page is also what 「打开签名设置」 from a signing refusal
                navigates to, so a disabled box here would land that recovery on a
                control it just told the user to change.
                The credential policy is live too: `settings_save` pushes it to every
                open repository at once, which is what makes the login dialog and the
                credential list below answer to it. */}
            <Field label={t('settings.signing')} hint={t('settings.signingHint')}>
              <Checkbox
                checked={settings.git.signCommits}
                onChange={(event) => patchGit({ signCommits: event.target.checked })}
              >
                {t('settings.signCommits')}
              </Checkbox>
            </Field>
            <Field label={t('settings.credential')}>
              <Select
                size="small"
                value={settings.git.credentialMode}
                onChange={(value) => patchGit({ credentialMode: value as CredentialMode })}
                options={[
                  { value: 'keyring', label: t('settings.credentialKeyring') },
                  { value: 'session', label: t('settings.credentialSession') },
                ]}
              />
            </Field>
            <Field label={t('settings.credentialList')} hint={t('credentials.scopeHint')}>
              <CredentialsPanel open={open} credentialMode={settings.git.credentialMode} />
            </Field>
            <Field
              label={t('settings.repositoryTrust')}
              hint={repoRoot ? t('settings.repositoryTrustHint') : t('settings.identityNoRepo')}
            >
              <Checkbox
                checked={repoRoot ? settings.repositories[repoRoot]?.trusted === true : false}
                disabled={!repoRoot || !repoId}
                onChange={(event) => {
                  if (!repoId) return;
                  // Both directions go through the trust store, which persists *and*
                  // pushes to the engine. Writing the document here instead would give
                  // the box a second, lazier write path -- exactly how un-ticking it
                  // ended up cosmetic for open tabs (2.13.2).
                  const decide = event.target.checked
                    ? useTrustStore.getState().accept(repoId)
                    : useTrustStore.getState().revoke(repoId);
                  void decide.then((result) => {
                    if (!result.ok && result.messageKey) {
                      message.error(t(result.messageKey, { defaultValue: result.messageKey }));
                    }
                  });
                }}
              >
                {t('settings.repositoryTrustOn')}
              </Checkbox>
              {trustReport?.restricted ? (
                <div className="ag-field-sub ag-form-hint">
                  {t(
                    trustReport.auditUnavailable
                      ? 'settings.repositoryTrustNotChecked'
                      : 'settings.repositoryTrustRestricted',
                  )}
                </div>
              ) : null}
            </Field>
            <Field
              label={t('settings.identity')}
              hint={repoId ? t('settings.identityHint') : t('settings.identityNoRepo')}
            >
              <Button size="small" disabled={!repoId} onClick={() => openDialog({ kind: 'identity' })}>
                {t('settings.identityAction')}
              </Button>
            </Field>
          </div>
        ),
      },
      {
        key: 'diff',
        label: t('settings.diff'),
        children: (
          <div className="ag-settings-section">
            <Field label={t('diff.whitespace')}>
              <div className="ag-settings-inline">
                <Select
                  size="small"
                  value={settings.diff.whitespace}
                  onChange={(value) => patchDiff({ whitespace: value })}
                  options={[
                    { value: 'do_not_ignore', label: t('diff.whitespaceDoNotIgnore') },
                    { value: 'trim_whitespaces', label: t('diff.whitespaceTrim') },
                    { value: 'ignore_whitespaces', label: t('diff.whitespaceIgnore') },
                    { value: 'ignore_whitespaces_and_empty_lines', label: t('diff.whitespaceIgnoreAndEmpty') },
                    { value: 'ignore_formatting', label: t('diff.whitespaceFormatting') },
                  ]}
                />
                {globalDiffMarker('whitespace')}
              </div>
            </Field>
            <Field label={t('diff.highlight')}>
              <div className="ag-settings-inline">
                <Select
                  size="small"
                  value={settings.diff.highlight}
                  onChange={(value) => patchDiff({ highlight: value as HighlightLevel })}
                  options={[
                    { value: 'lines', label: t('diff.highlightLines') },
                    { value: 'words', label: t('diff.highlightWords') },
                    { value: 'split_changes', label: t('diff.highlightSplit') },
                    { value: 'characters', label: t('diff.highlightCharacters') },
                    { value: 'none', label: t('diff.highlightNone') },
                  ]}
                />
                {globalDiffMarker('highlight')}
              </div>
            </Field>
            <Field label={t('settings.contextLines')} hint={t('settings.contextLinesHint')}>
              <div className="ag-settings-inline">
                <InputNumber
                  size="small"
                  min={CONTEXT_LINES_MIN}
                  max={CONTEXT_LINES_MAX}
                  value={settings.diff.contextLines}
                  onChange={(value) => patchDiff({ contextLines: typeof value === 'number' ? value : DEFAULT_CONTEXT_LINES })}
                />
                {globalDiffMarker('contextLines')}
              </div>
            </Field>
            <Field label={t('diff.viewMode')}>
              <div className="ag-settings-inline">
                <Select
                  size="small"
                  value={settings.diff.viewMode}
                  onChange={(value) => patchDiff({ viewMode: value as DiffViewMode })}
                  options={VIEW_MODE_OPTIONS.map((option) => ({ value: option.value, label: t(option.key) }))}
                />
                {globalDiffMarker('viewMode')}
              </div>
            </Field>
            <Field label={t('settings.diffView')}>
              <div className="ag-settings-checks">
                <div className="ag-settings-inline">
                  <Checkbox
                    checked={settings.diff.showWhitespaces}
                    onChange={(event) => patchDiff({ showWhitespaces: event.target.checked })}
                  >
                    {t('diff.showWhitespaces')}
                  </Checkbox>
                  {globalDiffMarker('showWhitespaces')}
                </div>
                <div className="ag-settings-inline">
                  <Checkbox
                    checked={settings.diff.showLineNumbers}
                    onChange={(event) => patchDiff({ showLineNumbers: event.target.checked })}
                  >
                    {t('diff.showLineNumbers')}
                  </Checkbox>
                  {globalDiffMarker('showLineNumbers')}
                </div>
                <div className="ag-settings-inline">
                  <Checkbox
                    checked={settings.diff.showIndentGuides}
                    onChange={(event) => patchDiff({ showIndentGuides: event.target.checked })}
                  >
                    {t('diff.showIndentGuides')}
                  </Checkbox>
                  {globalDiffMarker('showIndentGuides')}
                </div>
                <div className="ag-settings-inline">
                  <Checkbox
                    checked={settings.diff.softWrap}
                    onChange={(event) => patchDiff({ softWrap: event.target.checked })}
                  >
                    {t('diff.softWrap')}
                  </Checkbox>
                  {globalDiffMarker('softWrap')}
                </div>
                <div className="ag-settings-inline">
                  <Checkbox
                    checked={settings.diff.alignChanges}
                    onChange={(event) => patchDiff({ alignChanges: event.target.checked })}
                  >
                    {t('diff.alignChanges')}
                  </Checkbox>
                  {globalDiffMarker('alignChanges')}
                </div>
                <div className="ag-settings-inline">
                  <Checkbox
                    checked={settings.diff.collapseUnchanged}
                    onChange={(event) => patchDiff({ collapseUnchanged: event.target.checked })}
                  >
                    {t('diff.collapseUnchanged')}
                  </Checkbox>
                  {globalDiffMarker('collapseUnchanged')}
                </div>
                <div className="ag-settings-inline">
                  <Checkbox
                    checked={settings.diff.syntaxHighlighting}
                    onChange={(event) => patchDiff({ syntaxHighlighting: event.target.checked })}
                  >
                    {t('diff.syntaxHighlighting')}
                  </Checkbox>
                  {globalDiffMarker('syntaxHighlighting')}
                </div>
              </div>
            </Field>
          </div>
        ),
      },
      {
        key: 'tools',
        label: t('tools.title'),
        children: <ToolsPanel tools={settings.tools} onChange={patchTools} />,
      },
      {
        key: 'behavior',
        label: t('settings.behavior'),
        children: (
          <div className="ag-settings-section">
            <Field label={t('settings.dangerous')}>
              <Checkbox
                checked={settings.behavior.confirmDangerousActions}
                onChange={(event) => patchBehavior({ confirmDangerousActions: event.target.checked })}
              >
                {t('settings.confirmDangerous')}
              </Checkbox>
            </Field>
            <Field label={t('settings.doubleClick')} hint={t('settings.doubleClickHint')}>
              <Radio.Group
                value={settings.behavior.doubleClick}
                onChange={(event) => patchBehavior({ doubleClick: event.target.value as DoubleClickAction })}
              >
                <Radio value="show_diff">{t('settings.doubleClickDiff')}</Radio>
                <Radio value="open_source">{t('settings.doubleClickSource')}</Radio>
              </Radio.Group>
            </Field>
            <Field label={t('settings.restoreTabs')} hint={t('settings.restoreTabsHint', { max: MAX_RESTORE_DIFF_TABS })}>
              <InputNumber
                size="small"
                min={0}
                max={MAX_RESTORE_DIFF_TABS}
                value={settings.behavior.restoreDiffTabs}
                onChange={(value) =>
                  patchBehavior({
                    restoreDiffTabs: typeof value === 'number' ? value : DEFAULT_RESTORE_DIFF_TABS,
                  })
                }
              />
            </Field>
            {/* Session restore (2.13.3). Off by default is not an option -- DESIGN
                makes the session continuous -- but the switch exists because a
                shared or CI machine must not reopen somebody else's checkouts, and
                the count is exposed because every restored tab costs a live watcher
                until 挂起 lands (4.6). The tab count stays editable while the switch
                is off rather than greying out: the value is then simply unused, and
                disabling it would drop the user's preference the moment they switch
                restore back on. */}
            <Field label={t('settings.restoreSession')} hint={t('settings.restoreSessionHint')}>
              <Checkbox
                checked={settings.behavior.restoreSession}
                onChange={(event) => patchBehavior({ restoreSession: event.target.checked })}
              >
                {t('settings.restoreSession')}
              </Checkbox>
            </Field>
            <Field label={t('settings.restoreOpenTabs')} hint={t('settings.restoreOpenTabsHint', { max: MAX_RESTORE_TABS })}>
              <InputNumber
                size="small"
                min={0}
                max={MAX_RESTORE_TABS}
                value={settings.behavior.restoreOpenTabs}
                onChange={(value) =>
                  patchBehavior({
                    restoreOpenTabs: typeof value === 'number' ? value : DEFAULT_RESTORE_OPEN_TABS,
                  })
                }
              />
            </Field>
            <Field
              label={t('settings.maxOpenRepos')}
              hint={t('settings.maxOpenReposHint', { min: MAX_OPEN_REPOS_MIN, max: MAX_OPEN_REPOS_MAX })}
            >
              <InputNumber
                size="small"
                min={MAX_OPEN_REPOS_MIN}
                max={MAX_OPEN_REPOS_MAX}
                value={settings.behavior.maxOpenRepos}
                onChange={(value) =>
                  patchBehavior({
                    maxOpenRepos: typeof value === 'number' ? value : DEFAULT_MAX_OPEN_REPOS,
                  })
                }
              />
            </Field>
            {/* 2.10.5 「设置可关闭」. Three states, so a radio group rather than a
                switch: "never chose" (跟随仓库) and "明确关闭" are different answers, and
                collapsing them into one boolean would either silence a repository that
                git itself warns about, or nag a user who asked not to be nagged. The
                switch never writes the repository's own core.safecrlf -- that key is
                shared with everyone who clones, so a local UI switch must not change
                their commits (BehaviorSettings::crlf_guard). */}
            <Field label={t('settings.crlfGuard')} hint={t('settings.crlfGuardHint')}>
              <Radio.Group
                className="ag-dialog-radio-list"
                value={
                  settings.behavior.crlfGuard === null || settings.behavior.crlfGuard === undefined
                    ? 'follow'
                    : settings.behavior.crlfGuard
                      ? 'always'
                      : 'off'
                }
                onChange={(event) =>
                  patchBehavior({
                    crlfGuard: event.target.value === 'follow' ? null : event.target.value === 'always',
                  })
                }
              >
                <Radio value="follow">{t('settings.crlfGuardFollow')}</Radio>
                <Radio value="always">{t('settings.crlfGuardAlways')}</Radio>
                <Radio value="off">{t('settings.crlfGuardOff')}</Radio>
              </Radio.Group>
            </Field>
            {/* 2.7 「磁盘空间 → 预检提示」 (D119). A plain checkbox, not crlfGuard's
                three-state radio above: there is no repository-side git key for free
                disk space, so "follow the repository" has no answer to follow — the
                setting is app-local by construction (BehaviorSettings::space_guard). */}
            <Field label={t('settings.spaceGuard')} hint={t('settings.spaceGuardHint')}>
              <Checkbox
                checked={settings.behavior.spaceGuard}
                onChange={(event) => patchBehavior({ spaceGuard: event.target.checked })}
              >
                {t('settings.spaceGuard')}
              </Checkbox>
            </Field>
          </div>
        ),
      },
      {
        key: 'updates',
        label: t('appUpdate.sectionTitle'),
        children: <UpdatePanel settings={settings.softwareUpdate} onChange={patchSoftwareUpdate} />,
      },
      {
        key: 'privacy',
        label: t('settings.privacy'),
        children: (
          <div className="ag-settings-section">
            <Field label={t('settings.privacy')} hint={t('settings.privacyStatement')}>
              <Checkbox checked disabled>
                {t('settings.telemetryOff')}
              </Checkbox>
            </Field>
            <Field label={t('settings.privacyDirs')} hint={t('settings.privacyDirsHint')}>
              {privacyLoading ? (
                <Spin size="small" />
              ) : (
                <div className="ag-privacy-dirs">
                  {privacyDirs.map((dir) => (
                    <div className="ag-privacy-dir" key={dir.kind}>
                      <span className="ag-privacy-dir-label">
                        {t(dir.labelKey, { defaultValue: dir.kind })}
                      </span>
                      <span className="ag-privacy-dir-path" title={dir.path}>
                        {dir.path}
                      </span>
                      <IconButton
                        title={t('settings.openDir')}
                        ariaLabel={t('settings.openDir')}
                        icon={<FolderOpenOutlined />}
                        onClick={() => void revealDir(dir.kind)}
                      />
                    </div>
                  ))}
                </div>
              )}
              <DialogError text={privacyError ? t(privacyError, { defaultValue: privacyError }) : null} />
            </Field>
          </div>
        ),
      },
      {
        key: 'repository',
        label: t('settings.overrideScopeTitle'),
        children: (
          <RepositoryOverridesPanel
            settings={settings}
            repoRoot={repoRoot}
            protectedText={overrideProtectedText}
            onProtectedChange={commitOverrideProtected}
            onRestoreScalar={restoreOverrideScalar}
            onRestoreDiff={restoreOverrideDiff}
            onRestoreAll={restoreOverrideAll}
          />
        ),
      },
      {
        key: 'licenses',
        label: t('licenses.title'),
        children: (
          <Suspense
            fallback={
              <div className="ag-3p-state" role="status">
                <Spin size="small" />
              </div>
            }
          >
            <ThirdPartyNotices />
          </Suspense>
        ),
      },
    ];
    // The whole form re-renders from `settings`; helpers are recreated each render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settings, t, protectedText, overrideProtectedText, repoId, repoRoot, trustReport, privacyDirs, privacyLoading, privacyError]);

  /** Selecting a section mounts its pane on first visit and keeps it mounted afterwards. */
  const selectSection = (next: SettingsSection) => {
    setActiveKey(next);
    setVisitedKeys((visited) => (visited.includes(next) ? visited : [...visited, next]));
  };

  /** Vertical tablist keyboard model: arrows wrap, Home/End jump, focus follows selection. */
  const handleNavKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const keys = appearanceItems.map((item) => item.key as SettingsSection);
    const index = keys.indexOf(activeKey);
    let nextIndex: number | null = null;
    if (event.key === 'ArrowDown') nextIndex = (index + 1) % keys.length;
    else if (event.key === 'ArrowUp') nextIndex = (index - 1 + keys.length) % keys.length;
    else if (event.key === 'Home') nextIndex = 0;
    else if (event.key === 'End') nextIndex = keys.length - 1;
    if (nextIndex === null) return;
    event.preventDefault();
    const next = keys[nextIndex];
    selectSection(next);
    document.getElementById(`ag-settings-tab-${next}`)?.focus();
  };

  const cancel = () => {
    // 取消 must undo what the 600 ms debounce already put on disk, not just the
    // form: the store clears the pending timer and writes the baseline back.
    if (baseline) {
      void cancelChanges(baseline).then((restored) => {
        // The dialog closes here, so its error line is gone before a failed
        // write-back could be read: tell the user in the toast the rest of the
        // app uses for a settings write refusal. A failed startup read is not
        // this case — the banner already says the document is unreadable.
        if (restored || !loaded) return;
        const state = useSettingsStore.getState();
        const key = state.saveError ?? 'settings.saveFailed';
        message.error(
          t(key, {
            defaultValue: key,
            ...(state.saveErrorContext ? { context: state.saveErrorContext } : {}),
          }),
        );
      });
    }
    onClose();
  };

  const submit = async () => {
    // The one place that may write over an unreadable document, and only after the user
    // agrees to it in words. This dialog is the documented recovery path (2.13.1
    // 「配置损坏时提示并可重置」): a file the engine would not read — truncated, invalid
    // UTF-8, or bigger than the read ceiling — is repaired by putting a good document in
    // place, and that document is usually the export the user took last week, now
    // re-imported here. Refusing every write while the read failed would leave 导入
    // filling a form that can never reach disk, turning the banner's 导入 button into a
    // dead end.
    //
    // So the guard is intent, not call site: a side-effect write of one checkbox stays
    // refused (see `settingsStore.save`), and an explicit Save from the dialog that shows
    // the whole document gets told exactly what it costs. `loaded === false` here always
    // means a *refused* read — the footer button is in its spinner state while the read
    // is still running, and a first run answers 「缺失」 as a loaded default document.
    if (!loaded) {
      const confirmed = await new Promise<boolean>((resolve) => {
        modal.confirm({
          title: t('settings.overwriteUnreadableTitle'),
          content: t('settings.overwriteUnreadableBody'),
          okText: t('settings.overwriteUnreadableOk'),
          cancelText: t('context.cancel'),
          okButtonProps: { danger: true },
          onOk: () => resolve(true),
          onCancel: () => resolve(false),
        });
      });
      if (!confirmed) return;
    }
    if (await save({ replaceUnreadable: !loaded })) {
      message.success(t('settings.saved'));
      onClose();
    } else {
      const { error: key, errorContext: context } = useSettingsStore.getState();
      message.error(
        t(key ?? 'settings.saveFailed', {
          defaultValue: key ?? 'settings.saveFailed',
          ...(context ? { context } : {}),
        }),
      );
    }
  };

  return (
    <Modal
      open={open}
      title={t('settings.title')}
      onCancel={cancel}
      /* 固定百分比尺寸：宽度 72% 窗口宽，高度 82vh（.ag-settings-modal）；
         正文在左导航右侧的内容区内部滚动，底部按钮行钉在弹窗底部。 */
      centered
      className="ag-settings-modal"
      width="72%"
      destroyOnHidden
      footer={
        <div className="ag-settings-footer">
          <Button
            onClick={() => {
              resetToDefaults();
              setProtectedText('');
              // Reset drops the whole document, override records included (2.13.1).
              setOverrideProtectedText('');
            }}
          >
            {t('settings.reset')}
          </Button>
          <Button onClick={() => void importSettings()}>
            {t('settings.import')}
          </Button>
          <Button onClick={() => void exportSettings()}>
            {t('settings.export')}
          </Button>
          <span className="ag-toolbar-spacer" />
          <Button onClick={cancel}>{t('context.cancel')}</Button>
          <Button type="primary" loading={saving || loading} onClick={() => void submit()}>
            {t('settings.save')}
          </Button>
        </div>
      }
    >
      <div className="ag-settings-layout">
        <div
          className="ag-settings-nav"
          role="tablist"
          aria-orientation="vertical"
          aria-label={t("settings.title")}
          onKeyDown={handleNavKeyDown}
        >
          {appearanceItems.map((item) => (
            <button
              key={item.key}
              id={`ag-settings-tab-${item.key}`}
              type="button"
              role="tab"
              aria-selected={activeKey === item.key}
              aria-controls={
                visitedKeys.includes(item.key as SettingsSection)
                  ? `ag-settings-panel-${item.key}`
                  : undefined
              }
              tabIndex={activeKey === item.key ? 0 : -1}
              className={`ag-settings-nav-item${activeKey === item.key ? ' is-active' : ''}`}
              onClick={() => selectSection(item.key as SettingsSection)}
            >
              {item.label}
            </button>
          ))}
        </div>
        <div className="ag-settings-content">
          {appearanceItems.map((item) =>
            visitedKeys.includes(item.key as SettingsSection) ? (
              <div
                key={item.key}
                id={`ag-settings-panel-${item.key}`}
                role="tabpanel"
                aria-labelledby={`ag-settings-tab-${item.key}`}
                className="ag-settings-pane"
                hidden={activeKey !== item.key}
              >
                {item.children}
              </div>
            ) : null,
          )}
        </div>
      </div>
      {/* `errorContext` rides the interpolation for the refusals that carry a
          number — `settings.over_cap` names the cap the document was held to,
          and without it this line renders the copy's placeholder verbatim.
          Same store state, same params as `SettingsDocumentBanner` renders. */}
      <DialogError
        text={error ? t(error, { defaultValue: error, ...(errorContext ? { context: errorContext } : {}) }) : null}
      />
      {/* A debounced write that failed is shown here, beside 重试. It is a separate
          store field from `error` so an unreadable document is still only the
          banner's concern. */}
      {saveError ? (
        <div className="ag-settings-save-error">
          <DialogError
            text={t(saveError, {
              defaultValue: saveError,
              ...(saveErrorContext ? { context: saveErrorContext } : {}),
            })}
            detail={saveErrorContext}
          />
          <Button size="small" onClick={() => void retrySave()}>
            {t('settings.documentRetry')}
          </Button>
        </div>
      ) : null}
      <div className="ag-dialog-hint">{t('settings.scopeHint')}</div>
    </Modal>
  );
}
