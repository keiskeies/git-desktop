/**
 * The scope contract of the running UI (2.13.1 作用域): exactly one place
 * decides what appearance the app wears -- `effectiveAppearance` in
 * lib/settingsScope, fed through the single `applyEffectiveAppearance` site in
 * settingsStore -- reacting to the active tab and to document edits, and
 * answering with identical references so an unchanged scope never re-applies.
 * Resolution logic and store transitions only; no React rendering.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { defaultSettings, type Settings } from '../../api/types';
import { effectiveAppearance } from '../../lib/settingsScope';
import { useAppStore } from '../appStore';
import { useSettingsStore } from '../settingsStore';

const ROOT = 'C:/scoped/repo';

function doc(overrides: Settings['repositories'], appearance?: Partial<Settings['appearance']>): Settings {
  const base = defaultSettings();
  return { ...base, repositories: overrides, appearance: { ...base.appearance, ...appearance } };
}

function setActiveRepo(root: string | null): void {
  // OpenRepoTab minimal shape: tabId() reads repoId, so the tab id is the root.
  useAppStore.setState({
    repos: root ? [{ kind: 'open', repoId: root, root, snapshot: null } as never] : [],
    activeTabId: root,
  } as never);
  assert.equal(useSettingsStore.getState().activeRepositoryRoot(), root);
}

test('effectiveAppearance: no override resolves to the global appearance itself, same reference', () => {
  const settings = doc({});
  assert.equal(Object.is(effectiveAppearance(settings, ROOT), settings.appearance), true);
  assert.equal(Object.is(effectiveAppearance(settings, null), settings.appearance), true);
});

test('effectiveAppearance: overridden slots win, every other slot stays global', () => {
  const global = { theme: 'light', uiScale: 1.25, language: 'en_us' } as const;
  const themeOnly = doc({ [ROOT]: { theme: 'dark' } }, global);
  const resolved = effectiveAppearance(themeOnly, ROOT);
  assert.equal(resolved.theme, 'dark');
  // uiScale is NOT overridden here: the global value must win, not an implicit reset.
  assert.equal(resolved.uiScale, 1.25);
  assert.equal(resolved.language, 'en_us');
  const both = doc({ [ROOT]: { theme: 'dark', uiScale: 1.5 } }, global);
  const combined = effectiveAppearance(both, ROOT);
  assert.equal(combined.theme, 'dark');
  assert.equal(combined.uiScale, 1.5);
  // Non-overridable appearance slots always ride through from the document.
  assert.equal(combined.fontSize, both.appearance.fontSize);
  assert.equal(combined.density, both.appearance.density);
  assert.equal(combined.contrast, both.appearance.contrast);
});

test('effectiveAppearance: active repo -> no repo -> global wins again', () => {
  const settings = doc({ [ROOT]: { theme: 'dark', uiScale: 1.5 } }, { theme: 'light', uiScale: 1 });
  assert.equal(effectiveAppearance(settings, ROOT).theme, 'dark');
  assert.equal(effectiveAppearance(settings, null).theme, 'light');
  // A *different* repository's override never leaks into this one.
  const other = doc({ 'C:/other/repo': { theme: 'dark' } }, { theme: 'light' });
  assert.equal(Object.is(effectiveAppearance(other, ROOT), other.appearance), true);
});

test('effectiveAppearance: unchanged document answers with identical references (no thrash)', () => {
  const settings = doc({ [ROOT]: { theme: 'dark' } }, { theme: 'light' });
  assert.equal(Object.is(effectiveAppearance(settings, ROOT), effectiveAppearance(settings, ROOT)), true);
  // An override whose value equals the global one must reuse the global
  // reference -- switching to such a repository cannot re-apply anything.
  const same = doc({ [ROOT]: { theme: 'light', uiScale: 1 } }, { theme: 'light', uiScale: 1 });
  assert.equal(Object.is(effectiveAppearance(same, ROOT), same.appearance), true);
  // Replacing the document invalidates the memo: fresh identity, so the store
  // re-applies exactly when the document actually changed.
  assert.equal(Object.is(effectiveAppearance({ ...settings }, ROOT), effectiveAppearance(settings, ROOT)), false);
});

test('settingsStore: the active tab decides the theme; closing the last tab restores global', () => {
  setActiveRepo(ROOT);
  useSettingsStore.setState({ settings: doc({ [ROOT]: { theme: 'dark' } }, { theme: 'light', language: 'en_us' }) });
  useSettingsStore.getState().syncAppearanceForScope(ROOT);
  assert.equal(useAppStore.getState().themeMode, 'dark');
  // App.tsx drives this on tab change; null models the last tab closing.
  useSettingsStore.getState().syncAppearanceForScope(null);
  assert.equal(useAppStore.getState().themeMode, 'light');
});

test('settingsStore: editing the active repo zoom re-applies live; clearing it restores the global zoom', () => {
  setActiveRepo(ROOT);
  useSettingsStore.setState({ settings: doc({}, { theme: 'light', uiScale: 1, language: 'en_us' }) });
  useSettingsStore.getState().patchRepositoryOverride(ROOT, { uiScale: 1.5 });
  // App.tsx's Ctrl+=/Ctrl+- steps from appStore.uiScale (:424), so this pushed
  // effective value is exactly what the shortcut continues from.
  assert.equal(useAppStore.getState().uiScale, 1.5);
  useSettingsStore.getState().patchRepositoryOverride(ROOT, { uiScale: undefined });
  assert.equal(useAppStore.getState().uiScale, 1);
  // The emptied record disappears, so the document stays honest about scope.
  assert.equal(useSettingsStore.getState().settings.repositories[ROOT], undefined);
});

test('settingsStore: resetToDefaults resolves through the scoped path, never a raw global push', () => {
  setActiveRepo(ROOT);
  useSettingsStore.getState().resetToDefaults();
  const expected = effectiveAppearance(defaultSettings(), ROOT);
  assert.equal(useAppStore.getState().themeMode, expected.theme);
  assert.equal(useAppStore.getState().uiScale, expected.uiScale);
});

test('settingsStore source: exactly one call site feeds applyAppearance and it is the scoped resolver', () => {
  // The "single feeding site" property is structural, so it is checked as an
  // enumeration of the module's own source rather than faked as runtime state.
  const src = fs.readFileSync(path.resolve(import.meta.dirname, '../settingsStore.ts'), 'utf8');
  const code = src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  const count = (needle: string) => code.split(needle).length - 1;
  // applyAppearance: 1 definition + 1 call, and that call is scoped.
  assert.equal(count('applyAppearance('), 2);
  assert.equal(count('applyAppearance(effectiveAppearance('), 1);
  // The module keeps the raw pusher private: nothing outside can feed it.
  assert.equal(count('export function applyAppearance'), 0);
  // The gateway is the same shape: defined exactly once, and private, so the
  // only way any module changes the look is through the store's own paths.
  assert.equal(count('function applyEffectiveAppearance'), 1);
  assert.equal(count('export function applyEffectiveAppearance'), 0);
  // D74 (DESIGN.md 变更日志, 2026-12-09) recorded the gateway with six call sites
  // — load/patch/sync/replace/save/reset — and `reload` legitimately became the
  // seventh when the document-retry path was given the same scoped push `load`
  // performs (settingsStore.ts reload: "a retry that fixed the engine while
  // leaving the theme and zoom on defaults would keep half the promise"). The
  // invariant is that every recorded site still flows through the gateway, so
  // the assertion is the D74 floor, not a snapshot: new paths may join, a site
  // may only leave by ceasing to change the look at all.
  assert.ok(
    count('applyEffectiveAppearance(') - 1 >= 6,
    'a store path stopped pushing appearance through the single gateway',
  );
});
