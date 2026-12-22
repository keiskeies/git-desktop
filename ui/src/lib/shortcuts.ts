/**
 * The keyboard binding table (DESIGN.md 2.3 「? | 帮助 / 快捷键参考」 and
 * 572 「快捷键：由命令注册表统一提供并按平台显示」).
 *
 * One table owns every key the app answers to anywhere on the window. It exists
 * because prose labels drift: the palette registry used to advertise `Ctrl+O`
 * for "Open repository" while the app's key handler bound `Ctrl+O` to the
 * commit-options button, and the palette's own `Ctrl+Shift+P` was bound but
 * listed nowhere. The table is the source of truth — the App.tsx hub dispatches
 * on it, `lib/commandRegistry` derives its displayed shortcut by command id,
 * and `components/shell/ShortcutsDialog` renders it verbatim — so a binding can
 * only exist once and a label can no longer contradict a handler.
 *
 * Deliberately pure (the same contract as commandRegistry.ts, which it feeds):
 * no React, no stores, no DOM globals, no AntD. The matcher takes a
 * KeyboardEvent-SHAPED object (`ShortcutKeyEvent`) so plain-node tests in
 * `__tests__/shortcuts.test.ts` run without a DOM shim, and the formatter takes
 * an explicit `isMac` flag (defaulting from lib/platform) so the glyph
 * rendering is testable there too.
 *
 * Data, not strings: a combo is `{ ctrl?, shift?, alt?, key }` so the matcher
 * can reason about each modifier independently — a pre-formatted `'Ctrl+X'`
 * string is what let the registry drift in the first place.
 */
import { IS_MAC } from './platform';

/** Dialog sections; the ShortcutsDialog renders them in this order. */
export type ShortcutGroup = 'global' | 'view' | 'zoom' | 'diff' | 'commit';

const GROUP_ORDER: readonly ShortcutGroup[] = ['global', 'view', 'zoom', 'diff', 'commit'];

/**
 * Which listener answers the row. This is the table's other half: a row only
 * documents a binding that genuinely fires, so the dialog never advertises a
 * dead key, and every global listener dispatches on its own rows here instead
 * of re-spelling the combo in an `if` chain.
 * - `hub`: the App.tsx window keydown hub (the historical global map).
 * - `window`: a second window-level listener owns the key (the zoom handler,
 *   the tab strip's reopen binding — each carries the reason it lives there).
 * - `component`: a React handler scoped to one element owns it (diff arrows,
 *   the commit box); it fires only while that area has focus.
 */
export type ShortcutScope = 'hub' | 'window' | 'component';

/**
 * A chord as data. `key` is the lowercase DOM `KeyboardEvent.key` value
 * ('k', 'f5', 'arrowleft', '+', '?'), so the matcher matches against
 * `event.key.toLowerCase()` and every keyboard layout is covered by whatever
 * the layout actually delivers (Shift+= arrives as '+').
 *
 * Modifier fields are three-valued by design — the old hub's branches were not
 * uniform, and folding that into booleans would silently change behaviour:
 * - `true`: the modifier must be held (`shift: true` is what makes
 *   Ctrl+Shift+P win over the permissive Ctrl+P below).
 * - `false`: the modifier must be ABSENT (Ctrl+K is `shift: false`; with
 *   Shift held it is Ctrl+Shift+K = push instead. The diff arrows pin every
 *   modifier false, so Ctrl+ArrowLeft still belongs to the browser).
 * - `undefined`: do not check (Ctrl+P, Ctrl+W — the old branches tested only
 *   `ctrlKey`, and the first-match order below reproduces the old
 *   if/else-if precedence exactly).
 */
export interface ShortcutCombo {
  readonly ctrl?: boolean;
  readonly shift?: boolean;
  readonly alt?: boolean;
  /** Lowercase DOM `KeyboardEvent.key`. */
  readonly key: string;
  /**
   * Extra lowercase `KeyboardEvent.key` values that mean the SAME chord. Only
   * the primary `key` renders in the reference; the aliases exist because
   * layouts hand the listener different values for one physical intent ('+'
   * unshifted is '=' on US layouts — the zoom handler has always taken both).
   */
  readonly alsoMatches?: readonly string[];
}

/** What the owner does when the row fires; the hub switches on `kind`. */
export type ShortcutAction =
  | { kind: 'toggle-palette' }
  | { kind: 'open-shortcuts' }
  | { kind: 'focus-commit' }
  | { kind: 'push-dialog' }
  | { kind: 'pull-dialog' }
  | { kind: 'focus-log-search' }
  | { kind: 'refresh' }
  | { kind: 'group'; mode: 'directory' | 'module' }
  | { kind: 'commit-options' }
  | { kind: 'close-innermost' }
  | { kind: 'reopen-tab' }
  | { kind: 'zoom'; direction: 'in' | 'out' | 'reset' }
  | { kind: 'diff-nav'; direction: 'back' | 'forward' }
  | { kind: 'commit-message-submit' }
  | { kind: 'save-file' };

export interface ShortcutBinding {
  /** Stable id, referenced by tests and this module's own docs; never renamed casually. */
  readonly id: string;
  /** i18n KEY (purity rule: resolved at render time, never a captured string). */
  readonly labelKey: string;
  readonly group: ShortcutGroup;
  readonly combo: ShortcutCombo;
  readonly scope: ShortcutScope;
  readonly action: ShortcutAction;
  /**
   * The palette command this key runs, when there is one. This is the edge the
   * drift fix rides on: `commandRegistry` looks up display by this field
   * (`shortcutForCommand`), so a palette row can only show a shortcut the app
   * actually binds. Absent for keys with no palette twin (`?`, zoom, arrows).
   */
  readonly commandId?: string;
}

/**
 * The table. Hub rows keep the historical App.tsx branch order, which IS the
 * precedence (the matcher returns the first match): Ctrl+Shift+P must be tried
 * before the modifier-permissive Ctrl+P, or the palette would never open.
 * Row order outside the hub block is presentation (the dialog follows it).
 */
export const SHORTCUTS: readonly ShortcutBinding[] = [
  {
    id: 'focus-commit',
    labelKey: 'palette.focusCommit',
    group: 'view',
    combo: { ctrl: true, shift: false, key: 'k' },
    scope: 'hub',
    action: { kind: 'focus-commit' },
    commandId: 'focus-commit',
  },
  {
    id: 'open-palette',
    labelKey: 'palette.open',
    group: 'global',
    combo: { ctrl: true, shift: true, key: 'p' },
    scope: 'hub',
    action: { kind: 'toggle-palette' },
    commandId: 'open-palette',
  },
  {
    id: 'push',
    labelKey: 'palette.push',
    group: 'global',
    combo: { ctrl: true, shift: true, key: 'k' },
    scope: 'hub',
    action: { kind: 'push-dialog' },
    commandId: 'push',
  },
  {
    id: 'pull',
    labelKey: 'palette.pull',
    group: 'global',
    combo: { ctrl: true, shift: false, key: 't' },
    scope: 'hub',
    action: { kind: 'pull-dialog' },
    commandId: 'pull',
  },
  {
    id: 'focus-search',
    labelKey: 'palette.focusSearch',
    group: 'view',
    combo: { ctrl: true, shift: false, key: 'f' },
    scope: 'hub',
    action: { kind: 'focus-log-search' },
    commandId: 'focus-search',
  },
  {
    id: 'refresh',
    labelKey: 'palette.refresh',
    group: 'global',
    combo: { key: 'f5' },
    scope: 'hub',
    action: { kind: 'refresh' },
    commandId: 'refresh',
  },
  {
    id: 'group-dir',
    labelKey: 'palette.groupDirectory',
    group: 'view',
    combo: { ctrl: true, key: 'p' },
    scope: 'hub',
    action: { kind: 'group', mode: 'directory' },
    commandId: 'group-dir',
  },
  {
    id: 'group-module',
    labelKey: 'palette.groupModule',
    group: 'view',
    combo: { ctrl: true, key: 'm' },
    scope: 'hub',
    action: { kind: 'group', mode: 'module' },
    commandId: 'group-module',
  },
  {
    id: 'commit-options',
    labelKey: 'commit.commitOptionsTitle',
    group: 'commit',
    // The row the old registry's drifted 'Ctrl+O' label was really describing:
    // the key opens the commit-options menu (the palette's 'Open repository…'
    // has no binding and now displays none).
    combo: { ctrl: true, key: 'o' },
    scope: 'hub',
    action: { kind: 'commit-options' },
    commandId: 'open-commit-options',
  },
  {
    id: 'close-innermost',
    labelKey: 'shortcuts.closeInnermost',
    group: 'global',
    combo: { ctrl: true, key: 'w' },
    scope: 'hub',
    action: { kind: 'close-innermost' },
    commandId: 'close-diff',
  },
  {
    id: 'show-shortcuts',
    labelKey: 'shortcuts.showReference',
    group: 'global',
    // The only modifier-less printable binding — which is exactly why the
    // matcher's typing/modal guard below exists: `?` is a character a user
    // types into a commit message.
    combo: { key: '?' },
    scope: 'hub',
    action: { kind: 'open-shortcuts' },
  },
  {
    id: 'reopen-tab',
    labelKey: 'shell.reopenClosedTab',
    group: 'global',
    combo: { ctrl: true, shift: true, key: 't' },
    // The tab strip owns tab actions (2.12.2), so its handler lives in
    // RepoTabStrip rather than the app hub; the row lives here so the
    // reference dialog lists it and no second table can drift from it.
    scope: 'window',
    action: { kind: 'reopen-tab' },
  },
  {
    id: 'zoom-in',
    labelKey: 'shortcuts.zoomIn',
    group: 'zoom',
    combo: { ctrl: true, key: '+', alsoMatches: ['='] },
    // The zoom handler deliberately answers even while the user is typing
    // (a browser zooms while you type, and 2.12.1 makes the app zoom the only
    // zoom there is), so the handler — and only the handler — stays outside
    // the printable guard. The bare '=' is the same binding on US layouts
    // (unshifted + is Shift+=); it is not a row of its own.
    scope: 'window',
    action: { kind: 'zoom', direction: 'in' },
  },
  {
    id: 'zoom-out',
    labelKey: 'shortcuts.zoomOut',
    group: 'zoom',
    combo: { ctrl: true, key: '-' },
    scope: 'window',
    action: { kind: 'zoom', direction: 'out' },
  },
  {
    id: 'zoom-reset',
    labelKey: 'shortcuts.zoomReset',
    group: 'zoom',
    combo: { ctrl: true, key: '0' },
    scope: 'window',
    action: { kind: 'zoom', direction: 'reset' },
  },
  {
    id: 'diff-back',
    labelKey: 'diff.navBack',
    group: 'diff',
    // Every modifier pinned false reproduces the element handler's old
    // bail-out: any chord on an arrow falls through to the browser.
    combo: { ctrl: false, shift: false, alt: false, key: 'arrowleft' },
    // Owned by the diff section element (DiffArea.onNavKeyDown) so every other
    // input keeps its caret keys; the row is here because the dialog lists
    // every real binding, and hub rows must not intercept it (scope filter).
    scope: 'component',
    action: { kind: 'diff-nav', direction: 'back' },
  },
  {
    id: 'diff-forward',
    labelKey: 'diff.navForward',
    group: 'diff',
    combo: { ctrl: false, shift: false, alt: false, key: 'arrowright' },
    scope: 'component',
    action: { kind: 'diff-nav', direction: 'forward' },
  },
  {
    id: 'save-file',
    labelKey: 'shortcuts.saveFile',
    group: 'diff',
    combo: { ctrl: true, key: 's' },
    // Owned by the inline editor's textarea (InlineEditSurface), which also checks
    // `isComposing` — an IME's keystroke belongs to the composition, and a save
    // mid-composition would write half-entered text (the same reason CommitPanel
    // checks it for Ctrl+Enter). It is NOT a hub row on purpose: `ctrl: true` keeps
    // it outside the printable guard, so a hub-level Ctrl+S would fire inside every
    // textarea in the app — including the commit message, where the user is typing
    // a message and there is no file to save. Scope 'component' is what makes the
    // chord mean "save the text in front of me", which is the only honest reading.
    scope: 'component',
    action: { kind: 'save-file' },
  },
  {
    id: 'commit-now',
    labelKey: 'shortcuts.commitNow',
    group: 'commit',
    combo: { ctrl: true, key: 'enter' },
    // Owned by the commit textarea (CommitPanel), which also checks
    // `isComposing` — an IME's Enter commits the composition, not the repo.
    // The conflict editor answers the same chord while it is open; one row
    // documents the intent ("commit what is in front of me"), not two rows.
    scope: 'component',
    action: { kind: 'commit-message-submit' },
  },
];

/** The KeyboardEvent facts the matcher needs, shaped so node tests can build it literally. */
export interface ShortcutKeyEvent {
  readonly key: string;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
  readonly shiftKey: boolean;
  readonly altKey: boolean;
  readonly target: unknown;
}

export interface ShortcutGuard {
  /** True while any modal/overlay is on screen (App computes it from the stores at event time). */
  readonly overlayOpen: boolean;
}

const TYPING_TAGS: ReadonlySet<string> = new Set(['INPUT', 'TEXTAREA', 'SELECT']);

/**
 * Caret check, shape-only so the table module stays DOM-free: DOM tag names are
 * uppercase, and the test literal passes a plain object.
 */
export function isTypingTarget(target: unknown): boolean {
  if (typeof target !== 'object' || target === null) return false;
  const node = target as { tagName?: unknown; isContentEditable?: unknown };
  if (typeof node.tagName === 'string' && TYPING_TAGS.has(node.tagName.toUpperCase())) return true;
  return node.isContentEditable === true;
}

/**
 * A printable single character typed WITHOUT modifiers — `?` today. Such a
 * keystroke belongs to the caret first: while focus sits in an input/textarea/
 * select/contenteditable, or a modal is open, the matcher reports no binding
 * rather than returning it for the hub to second-guess. The guard lives here
 * (not in a component `if`) so every present and future printable row inherits
 * it by construction. Modifier chords are exempt: Ctrl+F inside a search box is
 * wanted, and only modifier-less characters are ambiguous with typing.
 */
function isPrintableCombo(combo: ShortcutCombo): boolean {
  return combo.ctrl !== true && combo.shift !== true && combo.alt !== true && combo.key.length === 1;
}

/**
 * First-match lookup (table order = precedence; see SHORTCUTS). `ctrl` matches
 * `ctrlKey || metaKey`, the equivalence the hub has always used so one table
 * row covers Ctrl on Windows/Linux and Cmd on macOS.
 */
export function matchShortcut(event: ShortcutKeyEvent, guard: ShortcutGuard): ShortcutBinding | undefined {
  const key = event.key.toLowerCase();
  const typing = isTypingTarget(event.target);
  for (const binding of SHORTCUTS) {
    const combo = binding.combo;
    if (combo.ctrl === true && !(event.ctrlKey || event.metaKey)) continue;
    if (combo.ctrl === false && (event.ctrlKey || event.metaKey)) continue;
    if (combo.shift === true && !event.shiftKey) continue;
    if (combo.shift === false && event.shiftKey) continue;
    if (combo.alt === true && !event.altKey) continue;
    if (combo.alt === false && event.altKey) continue;
    if (key !== combo.key && !combo.alsoMatches?.includes(key)) continue;
    // Return, not continue: no second row may claim a guarded keystroke — a
    // caret key that falls through would fire whatever row was added later.
    if (isPrintableCombo(combo) && (typing || guard.overlayOpen)) return undefined;
    return binding;
  }
  return undefined;
}

/**
 * Key label outside the modifier block. The arrow glyphs are the same ones the
 * diff toolbar tooltips already show (`shortcut="←"` / `"→"` in DiffArea), and
 * `↵` is the macOS rendering of Enter; elsewhere the word "Enter" matches how
 * every menu in this app spells it.
 */
function keyLabel(key: string, isMac: boolean): string {
  if (key === 'arrowleft') return '←';
  if (key === 'arrowright') return '→';
  if (key === 'enter') return isMac ? '↵' : 'Enter';
  return key.toUpperCase();
}

/**
 * Render one combo for display (DESIGN.md 2.12.1 「按平台显示」). macOS follows
 * Apple's modifier order — Option ⌥, Shift ⇧, Command ⌘ — and shows ⌘ because
 * the matcher folds `metaKey` into `ctrl` (Cmd is the chord users press); every
 * other platform gets the house `Ctrl+…` text form, the same string
 * platform.displayShortcut feeds to tooltips. The `isMac` parameter (defaulting
 * from lib/platform) is what makes the output assertable in plain node.
 */
export function formatCombo(combo: ShortcutCombo, isMac: boolean = IS_MAC): string {
  const key = keyLabel(combo.key, isMac);
  if (isMac) {
    const glyphs = `${combo.alt === true ? '⌥' : ''}${combo.shift === true ? '⇧' : ''}${combo.ctrl === true ? '⌘' : ''}`;
    return `${glyphs}${key}`;
  }
  const parts: string[] = [];
  if (combo.ctrl === true) parts.push('Ctrl');
  if (combo.shift === true) parts.push('Shift');
  if (combo.alt === true) parts.push('Alt');
  parts.push(key);
  return parts.join('+');
}

/**
 * The platform-neutral display (`Ctrl+Shift+P`) the palette registry shows for
 * one command id — the single place a palette shortcut comes from. `isMac:
 * false` is on purpose: the registry stores the neutral spelling and each
 * surface renders it (lib/platform on macOS), exactly as the pre-table registry
 * did; only the source of the string changed.
 */
export function shortcutForCommand(commandId: string): string | undefined {
  const binding = SHORTCUTS.find((entry) => entry.commandId === commandId);
  return binding ? formatCombo(binding.combo, false) : undefined;
}

/** Rows grouped for the dialog, in GROUP_ORDER; every binding appears exactly once. */
export function shortcutGroups(): readonly { group: ShortcutGroup; bindings: readonly ShortcutBinding[] }[] {
  return GROUP_ORDER.map((group) => ({ group, bindings: SHORTCUTS.filter((binding) => binding.group === group) })).filter(
    (section) => section.bindings.length > 0,
  );
}
