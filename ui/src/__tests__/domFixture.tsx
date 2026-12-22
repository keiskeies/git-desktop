/**
 * domFixture.tsx — the single DOM-behaviour test bed for this repository.
 *
 * Why this file exists
 * --------------------
 * Every pre-existing UI test is a non-DOM test: no component is ever rendered, and the
 * "wiring" suites are source-level regex pins over the .tsx text. This fixture boots a real
 * jsdom window, a real React 18 `createRoot`, and a fake Tauri IPC bridge, so suites can
 * mount actual components, fire real events, and assert the exact command objects that reach
 * the IPC seam (`window.__TAURI_INTERNALS__.invoke`, the one `commands.ts::call` goes
 * through). Zero new dependencies: jsdom and react-dom are already in package.json.
 *
 * Provider-tree cost (measured while building this — the honest price of mounting the
 * deepest logic-bearing component instead of App):
 *   CommitPanel needs: jsdom window + antd `<ConfigProvider>` + antd `<App>` (CommitPanel
 *   calls AntApp.useApp) + `<ContextMenuHost>` (the context menu portals to document.body)
 *   + a seeded `useAppStore` (open repo tab + snapshot + selection + drafts) + a hydrated
 *   `useSettingsStore` ({settings: defaultSettings(), loaded: true}) + i18n (self-inits
 *   synchronously at import) + `window.__TAURI_INTERNALS__`. The ops/identity/log stores
 *   tolerate missing state and their refresh errors are swallowed by Promise.allSettled, so
 *   they need no seeding beyond what the invoke router answers. App.tsx is deliberately NOT
 *   mounted — its dataset.theme side effect is noted as a coverage gap instead.
 *
 * Import-order hazard (the one thing this file exists to enforce)
 * ---------------------------------------------------------------
 * `lib/windowRole.ts` runs a cachedRole IIFE at module scope and `ui/src/__tests__/harness.mjs`
 * only assigns globalThis.document/window when they are still undefined. Therefore:
 *   1. the jsdom + bridge install below runs at THIS module's top level, and
 *   2. every app module (stores, components, api) is pulled in through `loadApp()` with
 *      dynamic `await import(...)` — never a static import here, because ES imports are
 *      hoisted and would run store module scope before jsdom exists.
 * Every DOM suite must import this fixture FIRST and only touch app code through `app()`.
 *
 * jsdom quirks handled here: construction needs {url, pretendToBeVisual} (bare construction
 * throws SecurityError for localStorage on opaque origins); matchMedia and ResizeObserver do
 * not exist in jsdom and are stubbed; globalThis.localStorage is re-pointed at the jsdom
 * window's store so lib/storage writes are observable.
 *
 * Accessibility-first queries: suites locate things by role + accessible name (the menu items
 * are button[role=menuitem]/[role=menuitemcheckbox], file rows are [role=treeitem], the commit
 * textarea has class ag-message-input). No data-testid was needed anywhere.
 */
import { JSDOM } from 'jsdom';
import * as React from 'react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';

type InvokeRecord = { command: string; args: Record<string, unknown> };

const dom = new JSDOM('<!doctype html><html><head></head><body></body></html>', {
  url: 'http://localhost/',
  pretendToBeVisual: true,
});

const w = dom.window as unknown as Record<string, any>;
const g = globalThis as Record<string, any>;

g.window = w;
g.document = w.document;
// Mirror every plain data property the jsdom window exposes that Node's
// globalThis lacks (rc-util / antd resolve bare `SVGElement`, `ShadowRoot`,
// … against the global scope, not window). Value-descriptors only, so no
// jsdom getter is evaluated eagerly, and existing Node globals are left
// untouched (localStorage and navigator are the two exceptions Node does
// define — the jsdom versions must win, hence the explicit list below).
const MUST_OVERRIDE = new Set(['localStorage', 'navigator']);
for (const key of Object.getOwnPropertyNames(w)) {
  if (key in g && !MUST_OVERRIDE.has(key)) continue;
  const descriptor = Object.getOwnPropertyDescriptor(w, key);
  if (!descriptor || descriptor.get !== undefined || descriptor.set !== undefined) continue;
  Object.defineProperty(g, key, { value: descriptor.value, writable: true, configurable: true });
}
if (typeof g.self === 'undefined') g.self = w;

// i18n self-inits at import with detectLanguage(): localStorage first, then
// navigator. Pin the stored value NOW (before any app import) so every DOM
// suite renders en-US on any machine, independent of the host locale.
w.localStorage.setItem('ai-git.language', 'en-US');

// jsdom ships neither of these; antd and the app's appearance code call them.
if (typeof w.matchMedia !== 'function') {
  w.matchMedia = (query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => undefined,
    removeListener: () => undefined,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
    dispatchEvent: () => false,
  });
}
if (typeof w.ResizeObserver === 'undefined') {
  w.ResizeObserver = class {
    observe(): void { /* no-op */ }
    unobserve(): void { /* no-op */ }
    disconnect(): void { /* no-op */ }
  };
}
// jsdom has no layout, so it ships no scrollIntoView; CommandPalette's active-row
// effect calls it on every row change and would throw without this no-op.
// Same category as the matchMedia/ResizeObserver stubs above: an environmental
// gap, not behaviour under test.
if (typeof w.Element.prototype.scrollIntoView !== 'function') {
  w.Element.prototype.scrollIntoView = (): void => { /* no layout in jsdom */ };
}
// react-dom is imported (hoisted static import) BEFORE this body runs, so its
// canUseDOM probe saw no window and its ChangeEventPlugin permanently takes the
// legacy path: focusing an input calls element.attachEvent('onpropertychange', …),
// an IE-only method jsdom never had, and the resulting TypeError is reported as an
// uncaught listener error on every focus. The IE-shim no-ops below keep value
// tracking inert without the noise; onChange still fires through the plugin's
// keydown/keyup value-diff path (typeInto + fireKeyDown).
if (typeof w.Element.prototype.attachEvent !== 'function') {
  w.Element.prototype.attachEvent = (): void => { /* IE-only shim */ };
  w.Element.prototype.detachEvent = (): void => { /* IE-only shim */ };
}

g.IS_REACT_ACT_ENVIRONMENT = true;

// ---------------------------------------------------------------------------
// Fake Tauri IPC bridge. `commands.ts::call` is the single seam every command
// crosses; capturing invoke(command, args) here is capturing the dispatch
// boundary itself — the same objects the Rust router receives.
// ---------------------------------------------------------------------------

const invocations: InvokeRecord[] = [];
let replyOverrides: Record<string, () => unknown> = {};
let seededSnapshotProvider: (() => any) | null = null;
let snapshotGeneration = 1000;

function nextGeneration(): number {
  snapshotGeneration += 1;
  return snapshotGeneration;
}

async function routeReply(command: string, args: Record<string, unknown>): Promise<unknown> {
  const override = replyOverrides[command];
  if (override) return override();
  switch (command) {
    case 'settings_load':
      return (await app()).types.defaultSettings();
    case 'settings_save':
      return null;
    case 'repo_refresh':
      return bumpedSeed();
    case 'repo_stage':
      return bumpedSeed();
    case 'repo_commit':
    case 'repo_commit_and_push':
      return { id: 'commitdeadbeef' };
    case 'repo_recent_messages':
      return { messages: [] };
    case 'repo_branch_tree':
      return { head: null, local: [], remotes: [], tags: [] };
    case 'repo_subscribe':
      return null;
    default:
      break;
  }
  if (command === 'repo_dispatch') {
    const type = (args as { command?: { type?: string } }).command?.type;
    switch (type) {
      case 'commitTemplate':
        return { type: 'not_configured' };
      case 'assessEol':
        return { type: 'suppressed' };
      case 'assessSpace':
        return { type: 'silent' };
      case 'identity':
        return {
          effective: { name: null, email: null, complete: false },
          user: { name: null, email: null, complete: false },
        };
      case 'operationState':
        return {
          merge: false, rebase: false, cherryPick: false, revert: false,
          conflicts: false, blocked: false,
          rebasePause: { kind: 'running', editing: false },
        };
      default:
        return bumpedSeed();
    }
  }
  return null;
}

function bumpedSeed(): unknown {
  const seed = seededSnapshotProvider?.();
  return seed ? { ...seed, generation: nextGeneration() } : null;
}

let callbackId = 0;

w.__TAURI_INTERNALS__ = {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown> {
    const record = { command, args: args ?? {} };
    invocations.push(record);
    return new Promise((resolve, reject) => {
      routeReply(record.command, record.args).then(resolve, reject);
    });
  },
  transformCallback(): number {
    callbackId += 1;
    return callbackId;
  },
  unregisterCallback(): void { /* no-op */ },
  metadata: { currentWindow: { label: 'main' } },
};

// ---------------------------------------------------------------------------
// Lazy app bootstrap — AFTER jsdom + bridge exist.
// ---------------------------------------------------------------------------

let appPromise: Promise<AppModules> | null = null;

export interface AppModules {
  appStore: typeof import('../store/appStore');
  settingsStore: typeof import('../store/settingsStore');
  i18n: typeof import('../i18n');
  types: typeof import('../api/types');
  commands: typeof import('../api/commands');
  conflictOps: typeof import('../lib/conflictOps');
  changeTree: typeof import('../lib/changeTree');
  format: typeof import('../lib/format');
  commitPanel: typeof import('../components/commit/CommitPanel');
  titleBar: typeof import('../components/shell/TitleBar');
  contextMenu: typeof import('../components/common/ContextMenu');
  commandPalette: typeof import('../components/shell/CommandPalette');
  uiStore: typeof import('../store/uiStore');
  paletteRecentStore: typeof import('../store/paletteRecentStore');
  diffStore: typeof import('../store/diffStore');
  antd: typeof import('antd');
  icons: typeof import('@ant-design/icons');
  locales: {
    context: typeof import('../i18n/locales/context');
    conflict: typeof import('../i18n/locales/conflict');
    shell: typeof import('../i18n/locales/shell');
    commit: typeof import('../i18n/locales/commit');
    palette: typeof import('../i18n/locales/palette');
  };
}

export function loadApp(): Promise<AppModules> {
  if (!appPromise) {
    appPromise = (async () => {
      const [
        appStore, settingsStore, i18n, types, commands, conflictOps, changeTree, format,
        commitPanel, titleBar, contextMenu, commandPalette, uiStore, paletteRecentStore, diffStore, antd, icons,
        contextLoc, conflictLoc, shellLoc, commitLoc, paletteLoc,
      ] = await Promise.all([
        import('../store/appStore'),
        import('../store/settingsStore'),
        import('../i18n'),
        import('../api/types'),
        import('../api/commands'),
        import('../lib/conflictOps'),
        import('../lib/changeTree'),
        import('../lib/format'),
        import('../components/commit/CommitPanel'),
        import('../components/shell/TitleBar'),
        import('../components/common/ContextMenu'),
        import('../components/shell/CommandPalette'),
        import('../store/uiStore'),
        import('../store/paletteRecentStore'),
        import('../store/diffStore'),
        import('antd'),
        import('@ant-design/icons'),
        import('../i18n/locales/context'),
        import('../i18n/locales/conflict'),
        import('../i18n/locales/shell'),
        import('../i18n/locales/commit'),
        import('../i18n/locales/palette'),
      ]);
      return {
        appStore, settingsStore, i18n, types, commands, conflictOps, changeTree, format,
        commitPanel, titleBar, contextMenu, commandPalette, uiStore, paletteRecentStore, diffStore, antd, icons,
        locales: { context: contextLoc, conflict: conflictLoc, shell: shellLoc, commit: commitLoc, palette: paletteLoc },
      };
    })();
  }
  return appPromise;
}

/** Awaited inside every DOM test body; also guarantees the install ran. */
export async function app(): Promise<AppModules> {
  return loadApp();
}

// ---------------------------------------------------------------------------
// Seeding
// ---------------------------------------------------------------------------

export const TEST_REPO_ID = 'domtestrepo1';
export const TEST_REPO_ROOT = 'D:/domtest/repo';

/**
 * Seeds a repo tab + snapshot (and optional selection/draft) directly into the stores.
 * Deliberately bypasses settingsStore.load(): load() also reads the session document via
 * lib/storage, which is an avoidable coupling for a behavioural seed. localStorage is
 * cleared first so per-test theme/language assertions are exact.
 */
export async function seedState(options?: {
  changes?: Array<Record<string, unknown>>;
  selection?: string[];
  draft?: Record<string, unknown>;
  repoId?: string;
}): Promise<void> {
  const a = await app();
  w.localStorage.clear();
  // i18n is a process-wide singleton: a language-switch test earlier in the
  // same file would otherwise leak zh-CN into every later assertion. Re-pin
  // the stored value after clearing so detectLanguage() (which appearance
  // patches call for language:'system') stays en-US on every machine.
  w.localStorage.setItem('ai-git.language', 'en-US');
  await a.i18n.i18n.changeLanguage('en-US');
  a.appStore.useAppStore.setState({ language: 'en-US' as never });
  const repoId = options?.repoId ?? TEST_REPO_ID;
  const changes = (options?.changes ?? [
    {
      path: 'a.txt', kind: 'modified', stage: 'unstaged',
      additions: 1, deletions: 0, removalAllowed: false,
    },
    {
      path: 'b.txt', kind: 'added', stage: 'unstaged',
      additions: 2, deletions: 0, removalAllowed: false,
    },
  ]) as never;
  const snapshot = {
    schemaVersion: 1,
    repoId,
    repoRoot: TEST_REPO_ROOT,
    // The engine's Snapshot.head is `string | null` (core/src/api/mod.rs
    // `head: Option<String>`, mirrored by api/types.ts `head?: string | null`), and
    // consumers print it through shortHash()/display it as an oid. A commit-shaped
    // object here is the wire type's lie: DiffArea crashed on hash.slice with one.
    head: 'abc123deadbeef',
    headBranch: 'main',
    detached: false,
    generation: 1,
    status: {
      added: 0, modified: 0, deleted: 0, renamed: 0, untracked: 0, conflicted: 0,
      total: (options?.changes ?? []).length,
    },
    changes,
    moduleRoots: [],
    shallow: false,
  };
  seededSnapshotProvider = () => snapshot;
  const tab = {
    kind: 'open',
    path: TEST_REPO_ROOT,
    name: 'repo',
    loading: false,
    error: null,
    repoId,
    root: TEST_REPO_ROOT,
    snapshot,
  };
  a.appStore.useAppStore.setState({
    repos: [tab] as never,
    activeTabId: repoId,
    selection: { [repoId]: (options?.selection ?? []) as string[] },
    drafts: options?.draft
      ? { [repoId]: options.draft } as never
      : {},
  });
  a.settingsStore.useSettingsStore.setState({
    settings: a.types.defaultSettings(),
    loaded: true,
    loading: false,
    saving: false,
    error: null,
  } as never);
}

// ---------------------------------------------------------------------------
// Invocation capture
// ---------------------------------------------------------------------------

export function resetInvocations(): void {
  invocations.length = 0;
  replyOverrides = {};
}

export function getInvocations(): ReadonlyArray<InvokeRecord> {
  return invocations;
}

export function invocationsFor(command: string): InvokeRecord[] {
  return invocations.filter((record) => record.command === command);
}

export function lastInvocation(command: string): InvokeRecord | undefined {
  const list = invocationsFor(command);
  return list[list.length - 1];
}

/** Inject a canned reply (and capture pass-through still records the invoke). */
export function setReplyOverride(command: string, reply: () => unknown): void {
  replyOverrides[command] = reply;
}

// ---------------------------------------------------------------------------
// Mounting
// ---------------------------------------------------------------------------

export interface Mounted {
  container: HTMLElement;
  unmount(): void;
}

export async function mountUi(element: React.ReactElement): Promise<Mounted> {
  const a = await app();
  const doc = w.document as any;
  const container = doc.createElement('div');
  doc.body.appendChild(container);
  const root: Root = createRoot(container);
  const tree = React.createElement(
    a.antd.ConfigProvider,
    null,
    React.createElement(
      a.antd.App,
      null,
      React.createElement(a.contextMenu.ContextMenuHost, null),
      element,
    ),
  );
  await act(async () => {
    root.render(tree);
  });
  return {
    container,
    unmount() {
      act(() => {
        root.unmount();
      });
      container.remove();
    },
  };
}

// ---------------------------------------------------------------------------
// Query + event helpers (hand-written; no testing library)
// ---------------------------------------------------------------------------

/**
 * Menu portals live on document.body, outside the mount container, so text search is
 * document-scoped by design. When `within` is given, results must be descendants of it.
 */
export function queryAll(role: string, options?: { name?: string; within?: HTMLElement }): HTMLElement[] {
  const scope = (options?.within ?? w.document) as HTMLElement;
  const nodes = Array.from(scope.querySelectorAll(`[role="${role}"]`)) as HTMLElement[];
  if (options?.name === undefined) return nodes;
  const wanted = normalize(options.name);
  return nodes.filter((node) => normalize(accessibleName(node)) === wanted);
}

export function queryOne(role: string, options?: { name?: string; within?: HTMLElement }): HTMLElement {
  const found = queryAll(role, options);
  if (found.length !== 1) {
    throw new Error(`expected exactly one [role=${role}] named ${JSON.stringify(options?.name)}, found ${found.length}`);
  }
  return found[0];
}

export function byText(fragment: string, options?: { within?: HTMLElement }): HTMLElement[] {
  const scope = (options?.within ?? w.document) as HTMLElement;
  const wanted = normalize(fragment);
  return Array.from(scope.querySelectorAll('button, [role="menuitem"], [role="menuitemcheckbox"], span, div'))
    .filter((node) => node.childElementCount === 0 || node.hasAttribute('role'))
    .filter((node) => normalize(node.textContent ?? '').includes(wanted)) as HTMLElement[];
}

function normalize(value: string): string {
  return value.replace(/\s+/g, ' ').trim();
}

/**
 * Minimal accessible-name computation good enough for this app's markup:
 * aria-label wins; a menu button's name is its `.ag-menu-label` span (the real
 * accname would exclude the aria-hidden check span, and the shortcut span is a
 * separate visual affordance — including it would make "Stage" fail to match
 * "StageCtrl+Alt+A"); otherwise concatenated text. The menu bakes the disabled
 * hint into the label span, which is exactly what the mark-resolved gate
 * asserts on.
 */
export function accessibleName(node: Element): string {
  const aria = node.getAttribute('aria-label');
  if (aria !== null && aria !== undefined) return aria;
  for (const child of Array.from(node.children)) {
    if (child.classList.contains('ag-menu-label')) return child.textContent ?? '';
  }
  return node.textContent ?? '';
}

export function flush(): Promise<void> {
  return act(async () => {
    await new Promise<void>((resolve) => {
      setTimeout(resolve, 0);
    });
  });
}

function baseEventInit(): Record<string, unknown> {
  return { bubbles: true, cancelable: true, view: w };
}

/** React 18 registers its root listeners on the container, so dispatch on the target. */
export function fireClick(el: HTMLElement): void {
  el.dispatchEvent(new w.MouseEvent('click', baseEventInit()));
}

export function fireContextMenu(el: HTMLElement, clientX = 50, clientY = 60): void {
  const event = new w.MouseEvent('contextmenu', { ...baseEventInit(), clientX, clientY });
  el.dispatchEvent(event);
}

/** Hover a menu item WITHOUT tripping the pointerdown dismiss listener. */
export function firePointerOver(el: HTMLElement): void {
  el.dispatchEvent(new w.MouseEvent('pointerover', baseEventInit()));
}

export function fireKeyDown(el: HTMLElement, init: { key: string; ctrlKey?: boolean; shiftKey?: boolean }): void {
  el.dispatchEvent(new w.KeyboardEvent('keydown', { ...baseEventInit(), cancelable: true, ...init }));
}

/** Controlled-component-safe text entry: native value setter + input event. */
export function typeInto(el: HTMLElement, value: string): void {
  const proto = el instanceof w.HTMLTextAreaElement ? w.HTMLTextAreaElement.prototype : w.HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
  if (setter) setter.call(el, value);
  else (el as any).value = value;
  el.dispatchEvent(new w.Event('input', { bubbles: true }));
}

export async function click(el: HTMLElement): Promise<void> {
  fireClick(el);
  await flush();
}

export async function contextMenuClick(el: HTMLElement): Promise<void> {
  fireContextMenu(el);
  await flush();
}

export const nativeWindow = w;
export const nativeDocument = w.document;
