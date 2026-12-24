/**
 * DOM behaviour suite: theme switching and language switching from the
 * TitleBar gear menu (DESIGN.md 4.10 「主题切换、语言切换」).
 *
 * stagingDispatch / markResolvedGate pin file-row commands; this suite closes
 * the two appearance flows the UI E2E line still listed as uncovered. Both
 * controls live in one surface: `TitleBar.tsx:167-199` builds the gear menu —
 * three theme rows carrying `checked` (so `ContextMenu.tsx:330-331` renders
 * them as role=menuitemcheckbox + aria-checked) and a language row without
 * `checked` (plain role=menuitem, labelled `Language: English` per
 * `TitleBar.tsx:192`).
 *
 * What an honest click proves, per the real write paths:
 * - theme: `patchAppearance` → `patch` → `applyEffectiveAppearance` →
 *   `applyAppearance` (settingsStore.ts:132-149) → `appStore.setThemeMode`,
 *   which writes localStorage `ai-git.theme` (appStore.ts:802-805), plus a
 *   600 ms debounced `settings_save` (settingsStore.ts:163-169). The debounce
 *   is proven with REAL timers — no save right after the click, the save
 *   within a generous ceiling — because faking the timer would stop proving
 *   the 600 ms exists.
 * - language: `appStore.setLanguage` (appStore.ts:816-819) →
 *   i18n `changeLanguage` (i18n/index.ts:56-60), which writes localStorage
 *   `ai-git.language`, re-renders through i18next and sets
 *   `document.documentElement.lang`. This path fires NO IPC, and the suite
 *   pins that asymmetry.
 *
 * NOT asserted, on purpose: `document.documentElement.dataset.theme`. Its
 * only writers are App.tsx:152-154 and main.tsx:35, and the fixture does not
 * mount App.tsx — domFixture.tsx:21-22 records that as a known coverage gap.
 * The honest theme observables are the appStore mode, the localStorage key,
 * the aria-checked transition, and the debounced save.
 *
 * Expected strings come from the catalogs the component consumes
 * (`shell_en` / `shell_zh`), never hard-coded prose — with one honest echo:
 * the `中文` / `English` suffix is literal copy inside TitleBar.tsx:192, so
 * the test mirrors the code the same way the component does.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import { act } from 'react';
import * as fx from '../../../__tests__/domFixture';
import { LANGUAGES } from '../../../i18n/languageMeta';

function fxLanguageMeta(code: string) {
  return LANGUAGES.find((entry) => entry.code === code);
}

type App = fx.AppModules;
type Mounted = fx.Mounted;

/**
 * Ceiling for "the debounce eventually fires". Only 600 ms is the product's
 * number (settingsStore.ts:169); this bound is a test-side patience limit,
 * never an asserted timing claim.
 */
const WAIT_CEILING_MS = 2000;
const POLL_STEP_MS = 25;

/** Polls on REAL timers (the debounce under test owns the only real delay). */
async function waitUntil(condition: () => boolean, what: string): Promise<void> {
  const deadline = Date.now() + WAIT_CEILING_MS;
  while (!condition()) {
    assert.ok(Date.now() <= deadline, `timed out waiting for ${what}`);
    await act(async () => {
      await new Promise<void>((resolve) => setTimeout(resolve, POLL_STEP_MS));
    });
  }
}

async function seedTitleBar(): Promise<{ a: App; mounted: Mounted }> {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  a.contextMenu.closeMenu();
  const mounted = await fx.mountUi(<a.titleBar.TitleBar />);
  return { a, mounted };
}

/**
 * Seeds the mode the way the running app holds it — through the same
 * setThemeMode the settings patch calls — so localStorage and the store start
 * from a known, self-consistent state after seedState cleared storage.
 */
async function seedTheme(a: App, mode: 'light' | 'dark' | 'system'): Promise<void> {
  a.appStore.useAppStore.getState().setThemeMode(mode);
  await fx.flush();
}

/** The gear: IconButton renders `aria-label={title}` (Ui.tsx:65) = shell.settings. */
function gearButton(a: App, mounted: Mounted): HTMLElement {
  const label = String(a.i18n.i18n.t('shell.settings'));
  const gear = mounted.container.querySelector(`button[aria-label="${label}"]`);
  assert.ok(gear, `expected the settings gear button labelled ${JSON.stringify(label)}`);
  return gear as HTMLElement;
}

async function openGear(a: App, mounted: Mounted): Promise<void> {
  await fx.click(gearButton(a, mounted));
}

/** The three theme rows as rendered in the (single, open) settings menu. */
function themeRows(): Array<{ name: string; checked: string | null }> {
  return fx.queryAll('menuitemcheckbox').map((row) => ({
    name: fx.accessibleName(row),
    checked: row.getAttribute('aria-checked'),
  }));
}

function assertExactlyOneChecked(rows: Array<{ name: string; checked: string | null }>, expected: string): void {
  assert.equal(rows.length, 3, 'the gear menu lists exactly three theme rows');
  assert.ok(rows.every((row) => row.checked !== null), 'every theme row carries aria-checked');
  const checked = rows.filter((row) => row.checked === 'true');
  assert.equal(checked.length, 1, 'exactly one theme row is checked');
  assert.equal(checked[0].name, expected);
}

/**
 * Mirrors TitleBar's label formulas (TitleBar.tsx, settingsMenu): the parent row is
 * `${t('shell.language')}: <endonym-of-the-current-locale>` and each flyout row is
 * `<endonym> (<code>)`. The endonyms come from the same languageMeta table the
 * component reads, never hard-coded prose.
 */
function languageItemName(a: App, language: string): string {
  const shell = language === 'zh-CN' ? a.locales.shell.shell_zh : a.locales.shell.shell_en;
  const entry = fxLanguageMeta(language);
  return `${shell.language}: ${entry?.endonym ?? language}`;
}

/** One flyout row's accessible name: `English (en-US)`, `简体中文 (zh-CN)`, … */
function languageRowName(code: string): string {
  const entry = fxLanguageMeta(code);
  assert.ok(entry, `the language table must describe ${code}`);
  return `${entry!.endonym} (${entry!.code})`;
}

function buttonTexts(mounted: Mounted): string[] {
  return Array.from(mounted.container.querySelectorAll('button')).map(
    (button) => button.textContent ?? '',
  );
}

/** The title bar's focus-only commit button reads palette.focusCommit, not shell.commit. */
function focusCommitLabel(a: App, language: 'en-US' | 'zh-CN'): string {
  const palette = language === 'zh-CN' ? a.locales.palette.palette_zh : a.locales.palette.palette_en;
  return palette.focusCommit;
}

function showsCommitLabel(mounted: Mounted, label: string): boolean {
  return buttonTexts(mounted).some((text) => text.includes(label));
}

/** Puts the process back on en-US through the real app path (see fixture note on leakage). */
async function restoreEnglish(a: App): Promise<void> {
  a.appStore.useAppStore.getState().setLanguage('en-US');
  await waitUntil(
    () => String(a.i18n.i18n.t('shell.settings')) === a.locales.shell.shell_en.settings,
    'i18n to settle back to en-US',
  );
}

test('opening the gear lists the three theme rows as checkboxes with exactly one checked, matching the stored mode', async () => {
  const { a, mounted } = await seedTitleBar();
  await seedTheme(a, 'system');
  try {
    const shell = a.locales.shell.shell_en;
    await openGear(a, mounted);
    const rows = themeRows();
    assert.deepEqual(
      rows.map((row) => row.name).sort(),
      [shell.light, shell.dark, shell.system].sort(),
      'the menu names every theme mode from the catalog',
    );
    assertExactlyOneChecked(rows, shell.system);
    // The language row is the asymmetry: plain menuitem, never checkable.
    const languageRow = fx.queryOne('menuitem', { name: languageItemName(a, 'en-US') });
    assert.equal(languageRow.getAttribute('aria-checked'), null);
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('clicking Dark moves the check to that row alone, stores the mode and dispatches one debounced settings_save', async () => {
  const { a, mounted } = await seedTitleBar();
  await seedTheme(a, 'light');
  try {
    const shell = a.locales.shell.shell_en;
    await openGear(a, mounted);
    assertExactlyOneChecked(themeRows(), shell.light);
    await fx.click(fx.queryOne('menuitemcheckbox', { name: shell.dark }));

    // run() closes the root menu before onSelect (ContextMenu.tsx:207), so the
    // patch lands on a closed menu.
    assert.equal(fx.queryAll('menuitemcheckbox').length, 0, 'the menu closed on selection');

    // Synchronous half: the store + pre-paint cache moved.
    assert.equal(a.appStore.useAppStore.getState().themeMode, 'dark');
    assert.equal(fx.nativeWindow.localStorage.getItem('ai-git.theme'), 'dark');
    const patched = a.settingsStore.useSettingsStore.getState().settings;
    assert.deepEqual(patched.appearance, { ...a.types.defaultSettings().appearance, theme: 'dark' },
      'the patch merged into the existing appearance block');

    // Debounce proof, part one: no save the instant after the click.
    assert.deepEqual(fx.invocationsFor('settings_save'), [], 'no save before the debounce window');

    // Part two: with real timers left running, exactly one save arrives.
    await waitUntil(() => fx.invocationsFor('settings_save').length > 0, 'the debounced settings_save');
    assert.equal(fx.invocationsFor('settings_save').length, 1, 'one patch schedules one save');
    const save = fx.lastInvocation('settings_save');
    assert.ok(save);
    const { requestId, settings } = save.args as { requestId: string; settings: { appearance: { theme: string } } };
    assert.equal(settings.appearance.theme, 'dark');
    assert.match(String(requestId), /^main-\d+$/);

    // Re-open: the menu was rebuilt from the new state, check moved alone.
    await openGear(a, mounted);
    assertExactlyOneChecked(themeRows(), shell.dark);
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('re-picking the already-active theme keeps every state slot intact and still dispatches one debounced save', async () => {
  const { a, mounted } = await seedTitleBar();
  await seedTheme(a, 'system');
  try {
    const shell = a.locales.shell.shell_en;
    await openGear(a, mounted);
    await fx.click(fx.queryOne('menuitemcheckbox', { name: shell.system }));

    // What actually happens on a no-op re-pick, asserted rather than wished:
    // patchAppearance builds a fresh document object unconditionally, so
    // scheduleSave (settingsStore.ts:263) fires even though nothing changed.
    await waitUntil(() => fx.invocationsFor('settings_save').length > 0, 'the no-op re-pick to still save');
    assert.equal(fx.invocationsFor('settings_save').length, 1);

    assert.equal(a.appStore.useAppStore.getState().themeMode, 'system');
    assert.equal(fx.nativeWindow.localStorage.getItem('ai-git.theme'), 'system');
    assert.deepEqual(a.settingsStore.useSettingsStore.getState().settings.appearance,
      a.types.defaultSettings().appearance,
      'a re-pick must not corrupt the appearance block');
    const save = fx.lastInvocation('settings_save');
    const { settings } = save!.args as { settings: { appearance: Record<string, unknown> } };
    assert.deepEqual(settings.appearance, a.types.defaultSettings().appearance);

    await openGear(a, mounted);
    assertExactlyOneChecked(themeRows(), shell.system);
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('clicking a language flyout row switches to that locale: html lang attribute, storage, store and re-rendered labels', async () => {
  const { a, mounted } = await seedTitleBar();
  try {
    const zh = a.locales.shell.shell_zh;
    const enFocus = focusCommitLabel(a, 'en-US');
    const zhFocus = focusCommitLabel(a, 'zh-CN');
    assert.equal(showsCommitLabel(mounted, enFocus), true, 'the title bar starts in English');

    // The language row is a submenu parent now (9 shipped locales do not fit a
    // flat menu): clicking it opens the flyout instead of switching.
    await openGear(a, mounted);
    await fx.click(fx.queryOne('menuitem', { name: languageItemName(a, 'en-US') }));
    assert.equal(a.appStore.useAppStore.getState().language, 'en-US', 'the parent row itself switches nothing');
    await fx.click(fx.queryOne('menuitemcheckbox', { name: languageRowName('zh-CN') }));

    // The three synchronous writes of i18n/index.ts + appStore.setLanguage.
    assert.equal(fx.nativeDocument.documentElement.lang, 'zh-CN');
    assert.equal(fx.nativeWindow.localStorage.getItem('ai-git.language'), 'zh-CN');
    assert.equal(a.appStore.useAppStore.getState().language, 'zh-CN');

    // The re-render is real, not just stored strings: i18next settles, then
    // both the menu label and an independent visible label come back Chinese.
    await waitUntil(() => showsCommitLabel(mounted, zhFocus), 'the title bar to re-render in Chinese');
    assert.equal(showsCommitLabel(mounted, enFocus), false, 'the English label is gone');
    await openGear(a, mounted);
    const rows = themeRows();
    assert.deepEqual(rows.map((row) => row.name).sort(), [zh.light, zh.dark, zh.system].sort());
    assertExactlyOneChecked(rows, zh.system);
    assert.ok(fx.queryAll('menuitem', { name: languageItemName(a, 'zh-CN') }).length === 1);
  } finally {
    a.contextMenu.closeMenu();
    await restoreEnglish(a);
    mounted.unmount();
  }
});

/**
 * The flyout opens on CLICK only (DESIGN.md D215): hover moved the highlight
 * and a 150ms timer used to open the panel with it, which meant a plain sweep
 * of the pointer across the gear menu sprayed submenus. PointerEnter now must
 * never open a panel, and the ONLY openers are click, Enter/Space and →.
 */
test('the language flyout opens on click only: hover highlights, never opens', async () => {
  const { a, mounted } = await seedTitleBar();
  try {
    await openGear(a, mounted);
    const parent = fx.queryOne('menuitem', { name: languageItemName(a, 'en-US') });

    // Hover: the row is highlighted (aria-expanded stays false) and NO flyout
    // row exists — not even after the old 150ms hover-intent window.
    fx.firePointerOver(parent);
    await fx.flush();
    assert.equal(parent.getAttribute('aria-expanded'), 'false', 'hover only highlights');
    // The highlight really moved (the handler ran): without this, the two
    // negatives below would also pass if the event never reached React.
    assert.ok(parent.className.includes('is-active'), 'hover moved the highlight');
    await new Promise((resolve) => setTimeout(resolve, 220));
    assert.equal(
      fx.queryAll('menuitemcheckbox', { name: languageRowName('zh-CN') }).length,
      0,
      'hover never opens the flyout',
    );

    // Click: opens synchronously.
    await fx.click(parent);
    assert.equal(parent.getAttribute('aria-expanded'), 'true', 'the click opened the flyout');
    assert.equal(fx.queryAll('menuitemcheckbox', { name: languageRowName('zh-CN') }).length, 1);
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('switching the language dispatches no command through the IPC bridge', async () => {
  const { a, mounted } = await seedTitleBar();
  try {
    await openGear(a, mounted);
    const before = fx.getInvocations().length;
    // Even opening the flyout must be IPC-free, so count before BOTH clicks.
    await fx.click(fx.queryOne('menuitem', { name: languageItemName(a, 'en-US') }));
    await fx.click(fx.queryOne('menuitemcheckbox', { name: languageRowName('zh-CN') }));
    await fx.flush();
    // The asymmetry with theme (which schedules settings_save): language is a
    // pure UI-local write. A future refactor adding a silent IPC fails here.
    assert.equal(fx.getInvocations().length, before, 'the language switch touched no command at all');
    assert.deepEqual(fx.invocationsFor('settings_save'), []);
    // And it really did switch — the zero dispatch is not a dead click.
    assert.equal(fx.nativeDocument.documentElement.lang, 'zh-CN');
  } finally {
    a.contextMenu.closeMenu();
    await restoreEnglish(a);
    mounted.unmount();
  }
});

test('switching back restores the en-US lang attribute, storage and English labels', async () => {
  const { a, mounted } = await seedTitleBar();
  try {
    await openGear(a, mounted);
    await fx.click(fx.queryOne('menuitem', { name: languageItemName(a, 'en-US') }));
    await fx.click(fx.queryOne('menuitemcheckbox', { name: languageRowName('zh-CN') }));
    await waitUntil(() => showsCommitLabel(mounted, focusCommitLabel(a, 'zh-CN')), 'the Chinese re-render');

    // Round trip through the Chinese-named parent — the label itself is the handle.
    await openGear(a, mounted);
    await fx.click(fx.queryOne('menuitem', { name: languageItemName(a, 'zh-CN') }));
    // The flyout row names are locale-independent `endonym (code)`, so the
    // English row is found by the same helper under either UI language.
    await fx.click(fx.queryOne('menuitemcheckbox', { name: languageRowName('en-US') }));
    await waitUntil(() => showsCommitLabel(mounted, focusCommitLabel(a, 'en-US')), 'the English re-render');

    assert.equal(fx.nativeDocument.documentElement.lang, 'en-US');
    assert.equal(fx.nativeWindow.localStorage.getItem('ai-git.language'), 'en-US');
    assert.equal(a.appStore.useAppStore.getState().language, 'en-US');
    // The gear is reachable under its English name again — the accessible
    // surface round-tripped, not just the stored strings.
    assert.ok(gearButton(a, mounted));
    await openGear(a, mounted);
    assert.equal(fx.queryAll('menuitem', { name: languageItemName(a, 'en-US') }).length, 1);
    assert.equal(fx.queryAll('menuitem', { name: languageItemName(a, 'zh-CN') }).length, 0);
  } finally {
    a.contextMenu.closeMenu();
    await restoreEnglish(a);
    mounted.unmount();
  }
});