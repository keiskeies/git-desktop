import { Button, Checkbox, Input, InputNumber, Radio, Select, Tag } from 'antd';
import { useTranslation } from 'react-i18next';
import type { ReactElement } from 'react';
import type {
  AppearanceSettings,
  DiffSettings,
  DiffViewMode,
  GitSettings,
  HighlightLevel,
  PartialDiffSettings,
  RepositoryOverrides,
  Settings,
  SettingsTheme,
  UpdateStrategy,
  WhitespaceStrategy,
} from '../../api/types';
import { CONTEXT_LINES_MAX, CONTEXT_LINES_MIN, DEFAULT_CONTEXT_LINES } from '../../lib/diffContext';
import {
  effectiveAppearance,
  effectiveDiff,
  effectiveGit,
  emptyDiffOverridePatch,
  hasAnyOverride,
  hasDiffBlock,
  hasDiffOverride,
  hasScalarOverride,
  hasScalarSectionOverride,
  sectionScalarKeys,
  type DiffOverrideKey,
  type ScalarOverrideKey,
  type ScalarOverrideSection,
} from '../../lib/settingsScope';
import { UI_SCALE_MAX, UI_SCALE_MIN } from '../../store/appStore';
import { useSettingsStore } from '../../store/settingsStore';
import { Field } from '../common/DialogForm';

/**
 * The per-repository override surface (DESIGN.md 2.13.1 作用域: 全局（用户）→
 * 每仓库覆盖; the settings page shows 「已覆盖」 markers and 「恢复全局」 for
 * overridden items). It is one tab inside the existing SettingsDialog rather
 * than a second dialog, because an override only reads as a deviation from the
 * global value it shadows.
 *
 * The panel never merges anything itself: every displayed value comes from the
 * effective view in ../../lib/settingsScope (the UI mirror of `Settings::
 * effective`), and 恢复全局 asks the store to *remove* the key -- absence *is*
 * the restore, so Rust `normalize`/`effective` fall back. Trust is deliberately
 * absent: it is a security decision with its own row on the Git tab (2.13.2).
 */

/** The slice of the document the effective view resolves; `Settings` is one. */
export type OverrideScopes = Pick<Settings, 'appearance' | 'git' | 'diff'>;

/** The slice of i18next's `t` these formatters need; react-i18next hands a superset. */
type Translate = (key: string, options?: Record<string, unknown>) => string;

/** Option-label keys shared with the global tabs, so a row and its override twin read alike. */
const THEME_KEYS: Record<SettingsTheme, string> = {
  light: 'shell.light',
  dark: 'shell.dark',
  system: 'shell.system',
};
const STRATEGY_KEYS: Record<UpdateStrategy, string> = {
  ask: 'settings.strategyAsk',
  merge: 'sync.strategyMerge',
  rebase: 'sync.strategyRebase',
  reset: 'sync.strategyReset',
};
const WHITESPACE_KEYS: Record<WhitespaceStrategy, string> = {
  do_not_ignore: 'diff.whitespaceDoNotIgnore',
  trim_whitespaces: 'diff.whitespaceTrim',
  ignore_whitespaces: 'diff.whitespaceIgnore',
  ignore_whitespaces_and_empty_lines: 'diff.whitespaceIgnoreAndEmpty',
  ignore_formatting: 'diff.whitespaceFormatting',
};
const HIGHLIGHT_KEYS: Record<HighlightLevel, string> = {
  lines: 'diff.highlightLines',
  words: 'diff.highlightWords',
  split_changes: 'diff.highlightSplit',
  characters: 'diff.highlightCharacters',
  none: 'diff.highlightNone',
};
const VIEW_MODE_KEYS: Record<DiffViewMode, string> = {
  side: 'diff.sideBySide',
  unified: 'diff.unified',
};

function appearanceValueText(
  t: Translate,
  key: Extract<ScalarOverrideKey, 'theme' | 'uiScale'>,
  appearance: AppearanceSettings,
): string {
  // The zoom renders as 80–200% exactly like the global row (4.9).
  return key === 'theme' ? t(THEME_KEYS[appearance.theme]) : `${Math.round(appearance.uiScale * 100)}%`;
}

function gitValueText(
  t: Translate,
  key: Extract<
    ScalarOverrideKey,
    'updateStrategy' | 'pushAutoUpdate' | 'updateStashChanges' | 'updateCleanDeleted' | 'protectedBranches'
  >,
  git: GitSettings,
): string {
  // A switch with no `default` on purpose: a git slot added to the Extract union
  // without a case here makes the function lack a return, which is a compile error
  // (same exhaustive-return guard `scalarRemoval` relies on). The alternative — an
  // if-chain falling through to the protected-branch list — renders a new boolean as
  // "no branches protected", a wrong-but-plausible label no test would notice.
  switch (key) {
    case 'updateStrategy':
      return t(STRATEGY_KEYS[git.updateStrategy]);
    case 'pushAutoUpdate':
      return git.pushAutoUpdate ? t('settings.overrideValueOn') : t('settings.overrideValueOff');
    case 'updateStashChanges':
      return git.updateStashChanges ? t('settings.overrideValueOn') : t('settings.overrideValueOff');
    case 'updateCleanDeleted':
      return git.updateCleanDeleted ? t('settings.overrideValueOn') : t('settings.overrideValueOff');
    case 'protectedBranches':
      return git.protectedBranches.length > 0 ? git.protectedBranches.join(', ') : t('settings.overrideNone');
  }
}

function diffValueText(t: Translate, key: DiffOverrideKey, diff: DiffSettings): string {
  switch (key) {
    case 'viewMode':
      return t(VIEW_MODE_KEYS[diff.viewMode]);
    case 'whitespace':
      return t(WHITESPACE_KEYS[diff.whitespace]);
    case 'highlight':
      return t(HIGHLIGHT_KEYS[diff.highlight]);
    case 'contextLines':
      return String(diff.contextLines);
    default:
      return diff[key] ? t('settings.overrideValueOn') : t('settings.overrideValueOff');
  }
}

/** Translated rendering of one override-controlled field of the passed scopes. */
function overrideValueText(t: Translate, key: ScalarOverrideKey | DiffOverrideKey, scopes: OverrideScopes): string {
  switch (key) {
    case 'theme':
    case 'uiScale':
      return appearanceValueText(t, key, scopes.appearance);
    case 'updateStrategy':
    case 'pushAutoUpdate':
    case 'updateStashChanges':
    case 'updateCleanDeleted':
    case 'protectedBranches':
      return gitValueText(t, key, scopes.git);
    default:
      return diffValueText(t, key, scopes.diff);
  }
}

/**
 * The 已覆盖 affordance of one row (2.13.1): the tag names the action the user
 * took -- the override key is *present*, see the test
 * `override_matching_global_value_still_counts_as_overridden` in
 * core/src/settings.rs -- `label` states the other scope's value for
 * orientation, and the button restores by *removing* the key.
 */
function OverrideMarker({ label, onRestore }: { label: string; onRestore: () => void }) {
  const { t } = useTranslation();
  return (
    <span className="ag-settings-inline">
      <Tag>{t('settings.overrideTag')}</Tag>
      <span className="ag-form-hint">{label}</span>
      <Button size="small" onClick={onRestore}>
        {t('settings.overrideRestore')}
      </Button>
    </span>
  );
}

/**
 * The marker of a scalar row for `overrides`, or `null` while the key is
 * absent. The label states the value of `otherScope`: the repository tab
 * passes the global document (「全局值：…」), the global tabs pass the active
 * repository's effective scopes (「本仓库为：…」-- an effective value equals the
 * override wherever the override key is present).
 */
export function scalarOverrideMarker(
  t: Translate,
  overrides: RepositoryOverrides | undefined,
  key: ScalarOverrideKey,
  otherScope: OverrideScopes,
  labelKey: string,
  onRestore: () => void,
): ReactElement | null {
  if (!hasScalarOverride(overrides, key)) return null;
  return (
    <OverrideMarker label={t(labelKey, { value: overrideValueText(t, key, otherScope) })} onRestore={onRestore} />
  );
}

/** The marker of one diff override field; see `scalarOverrideMarker` for the label rule. */
export function diffOverrideMarker(
  t: Translate,
  overrides: RepositoryOverrides | undefined,
  key: DiffOverrideKey,
  otherScope: OverrideScopes,
  labelKey: string,
  onRestore: () => void,
): ReactElement | null {
  if (!hasDiffOverride(overrides, key)) return null;
  return (
    <OverrideMarker label={t(labelKey, { value: overrideValueText(t, key, otherScope) })} onRestore={onRestore} />
  );
}

/** Removal patch for one scalar key: `undefined` tells the store to delete it (恢复全局). */
export function scalarRemoval(key: ScalarOverrideKey): Partial<RepositoryOverrides> {
  switch (key) {
    case 'theme':
      return { theme: undefined };
    case 'uiScale':
      return { uiScale: undefined };
    case 'updateStrategy':
      return { updateStrategy: undefined };
    case 'pushAutoUpdate':
      return { pushAutoUpdate: undefined };
    case 'updateStashChanges':
      return { updateStashChanges: undefined };
    case 'updateCleanDeleted':
      return { updateCleanDeleted: undefined };
    case 'protectedBranches':
      return { protectedBranches: undefined };
  }
}

/** Removal patch for one diff key: `undefined` tells the store to delete it (恢复全局). */
export function diffRemoval(key: DiffOverrideKey): Partial<PartialDiffSettings> {
  switch (key) {
    case 'viewMode':
      return { viewMode: undefined };
    case 'whitespace':
      return { whitespace: undefined };
    case 'highlight':
      return { highlight: undefined };
    case 'contextLines':
      return { contextLines: undefined };
    case 'showWhitespaces':
      return { showWhitespaces: undefined };
    case 'showLineNumbers':
      return { showLineNumbers: undefined };
    case 'showIndentGuides':
      return { showIndentGuides: undefined };
    case 'softWrap':
      return { softWrap: undefined };
    case 'alignChanges':
      return { alignChanges: undefined };
    case 'showBreadcrumbs':
      return { showBreadcrumbs: undefined };
    case 'collapseUnchanged':
      return { collapseUnchanged: undefined };
    case 'syntaxHighlighting':
      return { syntaxHighlighting: undefined };
  }
}

export interface RepositoryOverridesPanelProps {
  settings: Settings;
  repoRoot: string | null;
  /** Textarea buffer for the protected-branch override, owned by the dialog like the global one. */
  protectedText: string;
  onProtectedChange: (text: string) => void;
  /** Key removal (恢复全局); the dialog also clears the buffer it owns. */
  onRestoreScalar: (key: ScalarOverrideKey) => void;
  onRestoreDiff: (key: DiffOverrideKey) => void;
  /** 恢复全部 for this repository (trust stays; see `clearRepositoryOverrides`). */
  onRestoreAll: () => void;
}

export function RepositoryOverridesPanel({
  settings,
  repoRoot,
  protectedText,
  onProtectedChange,
  onRestoreScalar,
  onRestoreDiff,
  onRestoreAll,
}: RepositoryOverridesPanelProps) {
  const { t } = useTranslation();
  const patchRepositoryOverride = useSettingsStore((state) => state.patchRepositoryOverride);
  const patchRepositoryDiffOverride = useSettingsStore((state) => state.patchRepositoryDiffOverride);

  // 2.13.1 作用域 needs an active repository as the settings key; without one
  // the panel says so rather than silently editing the global document behind
  // the tab's back.
  if (!repoRoot) {
    return (
      <div className="ag-settings-section">
        <div className="ag-dialog-hint">{t('settings.overrideNoRepo')}</div>
      </div>
    );
  }

  const overrides = settings.repositories[repoRoot];
  const appearance = effectiveAppearance(settings, repoRoot);
  const git = effectiveGit(settings, repoRoot);
  const diff = effectiveDiff(settings, repoRoot);

  // On this tab the control edits the override, so the marker states the
  // *global* value the restore returns to.
  const scalarMarker = (key: ScalarOverrideKey) =>
    scalarOverrideMarker(t, overrides, key, settings, 'settings.overrideGlobalValue', () => onRestoreScalar(key));
  const diffMarker = (key: DiffOverrideKey) =>
    diffOverrideMarker(t, overrides, key, settings, 'settings.overrideGlobalValue', () => onRestoreDiff(key));
  // The textarea has no inline row to sit on, so its marker is pre-computed once
  // and wrapped in `ag-field-sub` below.
  const protectedMarker = scalarMarker('protectedBranches');

  // Section-level escape hatch (2.13.1: 每项 + 每节 + 整仓库三层恢复). Rendered
  // only while the section has an override -- no disabled placeholder (D32/D33)
  // -- and driven by `sectionScalarKeys`, so it restores exactly the keys the
  // section owns rather than a hand-listed copy. Scalar restores go through the
  // dialog's per-key callback, which also re-syncs the protected-branch buffer.
  const scalarSectionRestore = (section: ScalarOverrideSection) =>
    hasScalarSectionOverride(overrides, section) ? (
      <div className="ag-settings-inline">
        <Button size="small" onClick={() => sectionScalarKeys(section).forEach(onRestoreScalar)}>
          {t('settings.overrideRestoreSection')}
        </Button>
      </div>
    ) : null;

  // Explicit entries per boolean keep the writes literal-typed; a computed
  // `{ [key]: value }` over the union would widen past `Partial<PartialDiffSettings>`.
  const boolRows: { key: DiffOverrideKey; labelKey: string; checked: boolean; write: (value: boolean) => void }[] = [
    {
      key: 'showWhitespaces',
      labelKey: 'diff.showWhitespaces',
      checked: diff.showWhitespaces,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { showWhitespaces: value }),
    },
    {
      key: 'showLineNumbers',
      labelKey: 'diff.showLineNumbers',
      checked: diff.showLineNumbers,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { showLineNumbers: value }),
    },
    {
      key: 'showIndentGuides',
      labelKey: 'diff.showIndentGuides',
      checked: diff.showIndentGuides,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { showIndentGuides: value }),
    },
    {
      key: 'softWrap',
      labelKey: 'diff.softWrap',
      checked: diff.softWrap,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { softWrap: value }),
    },
    {
      key: 'alignChanges',
      labelKey: 'diff.alignChanges',
      checked: diff.alignChanges,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { alignChanges: value }),
    },
    {
      key: 'showBreadcrumbs',
      labelKey: 'diff.breadcrumbs',
      checked: diff.showBreadcrumbs,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { showBreadcrumbs: value }),
    },
    {
      key: 'collapseUnchanged',
      labelKey: 'diff.collapseUnchanged',
      checked: diff.collapseUnchanged,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { collapseUnchanged: value }),
    },
    {
      key: 'syntaxHighlighting',
      labelKey: 'diff.syntaxHighlighting',
      checked: diff.syntaxHighlighting,
      write: (value) => patchRepositoryDiffOverride(repoRoot, { syntaxHighlighting: value }),
    },
  ];

  return (
    <div className="ag-settings-section">
      <div className="ag-dialog-hint">{t('settings.overrideScopeHint', { path: repoRoot })}</div>
      <Field label={t('settings.theme')}>
        <div className="ag-settings-inline">
          <Radio.Group
            value={appearance.theme}
            onChange={(event) => patchRepositoryOverride(repoRoot, { theme: event.target.value as SettingsTheme })}
          >
            {(Object.keys(THEME_KEYS) as SettingsTheme[]).map((value) => (
              <Radio key={value} value={value}>
                {t(THEME_KEYS[value])}
              </Radio>
            ))}
          </Radio.Group>
          {scalarMarker('theme')}
        </div>
      </Field>
      <Field label={t('settings.uiScale')} hint={t('settings.uiScaleHint')}>
        <div className="ag-settings-inline">
          <InputNumber
            min={UI_SCALE_MIN * 100}
            max={UI_SCALE_MAX * 100}
            step={10}
            size="small"
            value={Math.round(appearance.uiScale * 100)}
            onChange={(value) =>
              patchRepositoryOverride(repoRoot, {
                uiScale: typeof value === 'number' ? Math.min(UI_SCALE_MAX, Math.max(UI_SCALE_MIN, value / 100)) : 1,
              })
            }
            suffix="%"
          />
          {scalarMarker('uiScale')}
        </div>
      </Field>
      {scalarSectionRestore('appearance')}
      <Field label={t('settings.updateStrategy')} hint={t('settings.updateStrategyHint')}>
        <div className="ag-settings-inline">
          <Select
            size="small"
            value={git.updateStrategy}
            onChange={(value) => patchRepositoryOverride(repoRoot, { updateStrategy: value as UpdateStrategy })}
            options={(Object.keys(STRATEGY_KEYS) as UpdateStrategy[]).map((value) => ({
              value,
              label: t(STRATEGY_KEYS[value]),
            }))}
          />
          {scalarMarker('updateStrategy')}
        </div>
      </Field>
      {/* The same switch the global Git tab offers, per repository (2.11.3): a
          repository that rebase-merges onto a shared branch is exactly where the
          user may want -- or never want -- the recovery to run unattended. */}
      <Field label={t('settings.pushAutoUpdate')} hint={t('settings.pushAutoUpdateHint')}>
        <div className="ag-settings-inline">
          <Checkbox
            checked={git.pushAutoUpdate}
            onChange={(event) => patchRepositoryOverride(repoRoot, { pushAutoUpdate: event.target.checked })}
          >
            {t('settings.pushAutoUpdate')}
          </Checkbox>
          {scalarMarker('pushAutoUpdate')}
        </div>
      </Field>
      {/* The two Update Project defaults (DESIGN.md :341). Same shape as the
          switch above -- and deliberately before the protected list, because
          `scalarSectionRestore('git')` is driven by `sectionScalarKeys`, so a row
          added anywhere inside the git block is covered by the section-level
          恢复全局 without this file naming it twice. */}
      <Field label={t('settings.updateStashChanges')} hint={t('settings.updateStashChangesOverrideHint')}>
        <div className="ag-settings-inline">
          <Checkbox
            checked={git.updateStashChanges}
            onChange={(event) => patchRepositoryOverride(repoRoot, { updateStashChanges: event.target.checked })}
          >
            {t('settings.updateStashChanges')}
          </Checkbox>
          {scalarMarker('updateStashChanges')}
        </div>
      </Field>
      <Field label={t('settings.updateCleanDeleted')} hint={t('settings.updateCleanDeletedOverrideHint')}>
        <div className="ag-settings-inline">
          <Checkbox
            checked={git.updateCleanDeleted}
            onChange={(event) => patchRepositoryOverride(repoRoot, { updateCleanDeleted: event.target.checked })}
          >
            {t('settings.updateCleanDeleted')}
          </Checkbox>
          {scalarMarker('updateCleanDeleted')}
        </div>
      </Field>
      {/* Typing always writes the key -- an empty editor is an *override to
          "nothing protected"*, while 恢复全局 removes the key. The asymmetry is
          the presence semantics the Rust side documents. */}
      <Field label={t('settings.protectedBranches')} hint={t('settings.protectedOverrideHint')}>
        <Input.TextArea
          className="ag-settings-textarea"
          value={protectedText}
          rows={3}
          spellCheck={false}
          placeholder={'main\nrelease/*'}
          onChange={(event) => onProtectedChange(event.target.value)}
        />
        {protectedMarker ? <div className="ag-field-sub">{protectedMarker}</div> : null}
      </Field>
      {scalarSectionRestore('git')}
      <Field label={t('diff.whitespace')}>
        <div className="ag-settings-inline">
          <Select
            size="small"
            value={diff.whitespace}
            onChange={(value) => patchRepositoryDiffOverride(repoRoot, { whitespace: value })}
            options={(Object.keys(WHITESPACE_KEYS) as WhitespaceStrategy[]).map((value) => ({
              value,
              label: t(WHITESPACE_KEYS[value]),
            }))}
          />
          {diffMarker('whitespace')}
        </div>
      </Field>
      <Field label={t('diff.highlight')}>
        <div className="ag-settings-inline">
          <Select
            size="small"
            value={diff.highlight}
            onChange={(value) => patchRepositoryDiffOverride(repoRoot, { highlight: value as HighlightLevel })}
            options={(Object.keys(HIGHLIGHT_KEYS) as HighlightLevel[]).map((value) => ({
              value,
              label: t(HIGHLIGHT_KEYS[value]),
            }))}
          />
          {diffMarker('highlight')}
        </div>
      </Field>
      <Field label={t('settings.contextLines')} hint={t('settings.contextLinesHint')}>
        <div className="ag-settings-inline">
          <InputNumber
            size="small"
            min={CONTEXT_LINES_MIN}
            max={CONTEXT_LINES_MAX}
            value={diff.contextLines}
            onChange={(value) =>
              patchRepositoryDiffOverride(repoRoot, {
                contextLines: typeof value === 'number' ? value : DEFAULT_CONTEXT_LINES,
              })
            }
          />
          {diffMarker('contextLines')}
        </div>
      </Field>
      <Field label={t('diff.viewMode')}>
        <div className="ag-settings-inline">
          <Select
            size="small"
            value={diff.viewMode}
            onChange={(value) => patchRepositoryDiffOverride(repoRoot, { viewMode: value as DiffViewMode })}
            options={(Object.keys(VIEW_MODE_KEYS) as DiffViewMode[]).map((value) => ({
              value,
              label: t(VIEW_MODE_KEYS[value]),
            }))}
          />
          {diffMarker('viewMode')}
        </div>
      </Field>
      <Field label={t('settings.diffView')}>
        <div className="ag-settings-checks">
          {boolRows.map((row) => (
            <div className="ag-settings-inline" key={row.key}>
              <Checkbox checked={row.checked} onChange={(event) => row.write(event.target.checked)}>
                {t(row.labelKey)}
              </Checkbox>
              {diffMarker(row.key)}
            </div>
          ))}
        </div>
      </Field>
      {/* The diff section's escape hatch is the whole block -- `emptyDiffOverridePatch`
          clears every slot and the store drops the emptied block, mirroring the
          Rust `restoring_override_removes_keys_and_falls_back` model. Shown only
          while a block exists (presence semantics, D32/D33). */}
      {hasDiffBlock(overrides) ? (
        <div className="ag-settings-inline">
          <Button size="small" onClick={() => patchRepositoryDiffOverride(repoRoot, emptyDiffOverridePatch())}>
            {t('settings.overrideRestoreSection')}
          </Button>
        </div>
      ) : null}
      <div className="ag-settings-inline">
        <Button size="small" disabled={!hasAnyOverride(settings, repoRoot)} onClick={onRestoreAll}>
          {t('settings.overrideRestoreAll')}
        </Button>
      </div>
    </div>
  );
}
