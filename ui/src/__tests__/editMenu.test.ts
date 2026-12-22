/**
 * The per-context menu snapshot test DESIGN.md 2.12.9 asks for (DESIGN.md 2.12.8 「每个上下文的
 * 菜单快照（项、顺序、禁用原因）」) over the pure builder `lib/editMenu.ts` —
 * the contract editMenu.ts:6-10 claims and no test used to cover.
 *
 * Shape contract, pinned per context with one projection per row
 * `[id, label, disabled, hint]` (never a whole-object snapshot: `onSelect`
 * closures and future ReactNode icons must not make a label change "invisible"
 * or a rendering change "red"):
 *   normal+selection · normal/no-selection · readonly · password.
 *
 * Contract 1 (密码框不提供 Copy): the implementation choice, pinned as-is, is the
 * DISABLED-WITH-REASON row, not an omitted row — DESIGN.md 2.12.1 「不可用项禁用并给
 * 原因」 (screen reader reads the reason) and D52③ (禁用并给原因，不隐藏：
 * 隐藏会让菜单长度随状态跳动) all demand the row stay and say why. The engine
 * side is inherited: Chromium 158 answers cut/copy false even with the value
 * highlighted (.tmp/lanec-editmenu/engine-probe.log EXP4), so the row can never
 * be enabled here.
 *
 * Contract 5 (shortcuts render per OS, never hard-coded): this file pins the
 * neutral `Ctrl+` table, the absence of any `Cmd` string in editMenu.ts, and the
 * render path `displayShortcut(entry.shortcut)` (ContextMenu.tsx:366). The OS
 * swap itself (change navigator => Cmd appears) is pinned in platform.test.ts.
 *
 * Why the loader dance below: editMenu.ts imports ContextMenu.tsx, and
 * scripts/test-loader.mjs compiles every .ts* with esbuild `loader: 'ts'`, which
 * chokes on JSX. Node chains hooks in reverse registration order, so this file
 * registers a `.tsx`-capable load hook first and only THEN dynamic-imports the
 * builder; everything else still flows to the stock loader via nextLoad.
 * Fixing the stock loader is out of this lane (scripts/ is read-only) and is
 * reported upstream instead.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { transformSync } from 'esbuild';
// @ts-ignore -- no @types/node; node:module's registerHooks exists at runtime, and
// extending node-test-shim.d.ts belongs to another lane's file ownership.
import hooks from 'node:module';

import { displayShortcut } from '../lib/platform';
import type { EditAvailability, EditCommand, EditTarget, PasteProbe } from '../lib/editCommands';
import type { MenuEntry, MenuItemEntry } from '../components/common/ContextMenu';

type HooksBag = {
  registerHooks(hooks: {
    load(url: string, context: unknown, nextLoad: (url: string, context: unknown) => unknown): unknown;
  }): void;
};

interface TransformResult {
  code: string;
}

const TSX_ONLY = /\.tsx(?=($|\?))/;
(hooks as HooksBag).registerHooks({
  load(url, context, nextLoad) {
    if (typeof url === 'string' && url.startsWith('file:') && TSX_ONLY.test(url)) {
      const parsed = new URL(url);
      // Windows: pathname is "/D:/x/y" — strip the leading slash, keep the drive.
      const file = decodeURIComponent(parsed.pathname).replace(/^\/([A-Za-z]:)/, '$1');
      const { code } = transformSync(fs.readFileSync(file, 'utf8'), {
        loader: 'tsx',
        format: 'esm',
        jsx: 'automatic',
        sourcefile: file,
      }) as TransformResult;
      return { format: 'module', source: code, shortCircuit: true };
    }
    return nextLoad(url, context);
  },
});

const editMenu = (await import('../lib/editMenu')) as typeof import('../lib/editMenu');
const { buildEditMenu, EDIT_SHORTCUTS } = editMenu;

const readSource = (...parts: string[]) =>
  fs.readFileSync(path.resolve(import.meta.dirname, ...parts), 'utf8');
const editMenuSrc = readSource('..', 'lib', 'editMenu.ts');
const contextMenuSrc = readSource('..', 'components', 'common', 'ContextMenu.tsx');

type Row = [id: string, label: string, disabled: boolean, hint: string | null];

const shape = (entries: MenuEntry[]): string[] => entries.map((e) => (e.type === 'item' ? e.id : '---'));
const rows = (entries: MenuEntry[]): Row[] =>
  entries
    .filter((e): e is MenuItemEntry => e.type === 'item')
    .map((e) => [e.id, e.label, e.disabled === true, e.hint ?? null]);

/** Identity `t`, recording the keys: labels/hints then read AS translation keys. */
function spyTranslate(): { t: (key: string) => string; keys: string[] } {
  const keys: string[] = [];
  return {
    t: (key: string) => {
      keys.push(key);
      return key;
    },
    keys,
  };
}

const targetOf = (flags: { read_only?: boolean; masked?: boolean }): EditTarget => ({
  // buildEditMenu is documented pure (editMenu.ts:6 「no DOM, no store, no IPC」)
  // and never touches `element` — the empty object only satisfies its type.
  element: {} as unknown as HTMLInputElement,
  read_only: flags.read_only === true,
  masked: flags.masked === true,
});

function menuOf(
  flags: { read_only?: boolean; masked?: boolean },
  availability: EditAvailability,
  paste: PasteProbe = { enabled: true },
): { entries: MenuEntry[]; keys: string[]; run: EditCommand[] } {
  const spy = spyTranslate();
  const run: EditCommand[] = [];
  const entries = buildEditMenu(
    { target: targetOf(flags), availability, paste },
    { t: spy.t, run: (command) => run.push(command) },
  );
  return { entries, keys: spy.keys, run };
}

const ALL_ON: EditAvailability = { undo: true, redo: true, cut: true, copy: true, paste: true, selectAll: true };

test('menu shape: six rows and exactly two inner separators, in spec order, in every live context', () => {
  // Group contract editMenu.ts:36-41 (history | clipboard | selection) and
  // :123-125 (a separator only *between* groups). Same for all four contexts.
  const expected = ['undo', 'redo', '---', 'cut', 'copy', 'paste', '---', 'selectAll'];
  const contexts: [string, Parameters<typeof menuOf>[0], EditAvailability][] = [
    ['normal+selection', {}, ALL_ON],
    ['normal/no-selection', {}, { ...ALL_ON, undo: false, redo: false, cut: false, copy: false }],
    ['readonly', { read_only: true }, { ...ALL_ON, undo: false, redo: false, cut: false, paste: false }],
    ['password', { masked: true }, { ...ALL_ON, redo: false, cut: false, copy: false }],
  ];
  for (const [name, flags, availability] of contexts) {
    assert.deepEqual(shape(menuOf(flags, availability).entries), expected, `context "${name}"`);
  }
});

test('context normal+selection: every row live, every row silent (nothing to explain)', () => {
  const { entries, keys } = menuOf({}, ALL_ON);
  assert.deepEqual(rows(entries), [
    ['undo', 'edit.undo', false, null],
    ['redo', 'edit.redo', false, null],
    ['cut', 'edit.cut', false, null],
    ['copy', 'edit.copy', false, null],
    ['paste', 'edit.paste', false, null],
    ['selectAll', 'edit.selectAll', false, null],
  ]);
  // Only the six label keys were requested — no reason keys, no invented copy.
  assert.deepEqual(keys, ['edit.undo', 'edit.redo', 'edit.cut', 'edit.copy', 'edit.paste', 'edit.selectAll']);
});

test('context normal/no-selection: cut/copy grey with 「select text first」, undo/redo grey in silence', () => {
  // The reason line editMenu.ts:61-70 draws: a dead Copy reads as a bug without
  // a footnote, a dead Undo is self-evident. Selection-shaped causes get reasons;
  // history-shaped ones do not.
  const { entries } = menuOf({}, { ...ALL_ON, undo: false, redo: false, cut: false, copy: false });
  assert.deepEqual(rows(entries), [
    ['undo', 'edit.undo', true, null],
    ['redo', 'edit.redo', true, null],
    ['cut', 'edit.cut', true, 'edit.needSelection'],
    ['copy', 'edit.copy', true, 'edit.needSelection'],
    ['paste', 'edit.paste', false, null],
    ['selectAll', 'edit.selectAll', false, null],
  ]);
});

test('context readonly: copy and selectAll stay live; the four write-ish rows explain 「read-only」', () => {
  // Engine side measured (engine-probe.log EXP3 + EXP5): with a selection a
  // readonly field answers cut FALSE / copy TRUE / selectAll TRUE, and — the
  // part the app overrides — undo TRUE from the DOCUMENT-wide stack, which
  // measured to rewrite *another* field when executed. The app gates undo/redo
  // and paste behind `editable`, lets the engine own copy/selectAll.
  const { entries } = menuOf(
    { read_only: true },
    { undo: false, redo: false, cut: false, copy: true, paste: false, selectAll: true },
  );
  assert.deepEqual(rows(entries), [
    ['undo', 'edit.undo', true, 'edit.readOnly'],
    ['redo', 'edit.redo', true, 'edit.readOnly'],
    ['cut', 'edit.cut', true, 'edit.readOnly'],
    ['copy', 'edit.copy', false, null],
    ['paste', 'edit.paste', true, 'edit.readOnly'],
    ['selectAll', 'edit.selectAll', false, null],
  ]);
});

test('context password: Copy/Cut exist but are disabled with the security reason (never hidden)', () => {
  // The pinned implementation choice for 「密码框不提供 Copy」 (DESIGN.md 2.12.1):
  // the row EXISTS, DISABLED, with reason 「密码不会被复制」 (catalog
  // src/i18n/locales/edit.ts:17,31). Rationale for not hiding: DESIGN.md 2.12.1
  // 「不可用项禁用并给原因」 screen-reader reason, and D52③ — hiding makes
  // the menu length jump per state, killing the muscle memory the row positions
  // give. The engine already refuses clipboard writes from masked fields
  // (engine-probe.log EXP4: cut/copy false even after trusted Ctrl+A), so the
  // only enabled-with-a-lie scenario cannot be built even by a buggy caller
  // passing copy:true — see the next test for what that renders.
  const { entries } = menuOf({ masked: true }, { undo: true, redo: false, cut: false, copy: false, paste: true, selectAll: true });
  assert.deepEqual(rows(entries), [
    ['undo', 'edit.undo', false, null],
    ['redo', 'edit.redo', true, null],
    ['cut', 'edit.cut', true, 'edit.passwordNoClipboard'],
    ['copy', 'edit.copy', true, 'edit.passwordNoClipboard'],
    ['paste', 'edit.paste', false, null],
    ['selectAll', 'edit.selectAll', false, null],
  ]);
});

test('password reason wins over the read-only reason on both rows', () => {
  // editMenu.ts:76-80 orders the causes: the field-level security answer beats
  // the generic one; a readonly *password* must not explain 「read-only」 where
  // 「passwords are never copied」 is the stronger truth for cut/copy — and the
  // remaining rows still fall through to the read-only reason.
  const { entries } = menuOf(
    { masked: true, read_only: true },
    { undo: false, redo: false, cut: false, copy: false, paste: false, selectAll: true },
  );
  assert.deepEqual(rows(entries), [
    ['undo', 'edit.undo', true, 'edit.readOnly'],
    ['redo', 'edit.redo', true, 'edit.readOnly'],
    ['cut', 'edit.cut', true, 'edit.passwordNoClipboard'],
    ['copy', 'edit.copy', true, 'edit.passwordNoClipboard'],
    ['paste', 'edit.paste', true, 'edit.readOnly'],
    ['selectAll', 'edit.selectAll', false, null],
  ]);
});

test('paste explains empty vs blocked differently; only one of them is the app at fault', () => {
  const empty = menuOf({}, { ...ALL_ON, paste: false }, { enabled: false, reason: 'empty' });
  assert.deepEqual(rows(empty.entries)[4], ['paste', 'edit.paste', true, 'edit.clipboardEmpty']);
  const blocked = menuOf({}, { ...ALL_ON, paste: false }, { enabled: false, reason: 'blocked' });
  assert.deepEqual(rows(blocked.entries)[4], ['paste', 'edit.paste', true, 'edit.clipboardBlocked']);
});

test('all six dead => no menu at all (six grey rows would read as a broken feature)', () => {
  // D39⑨: only a *disabled* field produces this (readonly still answers
  // copy/selectAll). openMenuAt ignores the empty list (ContextMenu.tsx:66).
  const dead: EditAvailability = { undo: false, redo: false, cut: false, copy: false, paste: false, selectAll: false };
  assert.deepEqual(menuOf({}, dead).entries, []);
  assert.deepEqual(menuOf({}, dead, { enabled: false, reason: 'blocked' }).entries, []);
});

test('onSelect dispatches exactly its own command for every row', () => {
  const { entries, run } = menuOf({}, ALL_ON);
  for (const entry of entries) {
    if (entry.type === 'item') entry.onSelect?.();
  }
  assert.deepEqual(run, ['undo', 'redo', 'cut', 'copy', 'paste', 'selectAll']);
});

test('shortcut labels: neutral Ctrl table in the data, OS rendering lives in platform.ts only', () => {
  // 2.12.1 「菜单只展示，不重复注册」 + 2.12.9 「Ctrl/Cmd」 — three halves:
  // 1) the data table carries the platform-neutral Ctrl spelling (the same
  //    strings the engine natively answers, D39②; nothing here registers keys);
  for (const command of ['undo', 'redo', 'cut', 'copy', 'paste', 'selectAll'] as const) {
    assert.match(EDIT_SHORTCUTS[command], /^Ctrl\+/);
  }
  assert.deepEqual(Object.entries(EDIT_SHORTCUTS).map(([k, v]) => `${k}=${v}`).sort(), [
    'copy=Ctrl+C',
    'cut=Ctrl+X',
    'paste=Ctrl+V',
    'redo=Ctrl+Shift+Z',
    'selectAll=Ctrl+A',
    'undo=Ctrl+Z',
  ]);
  // 2) editMenu.ts itself never hard-codes the macOS spelling — a Cmd literal
  //    here would freeze one OS into a supposedly pure module;
  assert.ok(!editMenuSrc.includes('Cmd'), 'editMenu.ts hard-codes Cmd instead of delegating to displayShortcut');
  // ...and registers no key bindings either:
  assert.ok(!/addEventListener|onKeyDown|keydown/.test(editMenuSrc), 'editMenu.ts registers keys, violating 「菜单只展示，不重复注册」');
  // 3) the renderer pipes every row through displayShortcut, which is what
  //    renders Cmd on macOS (persona swap pinned in platform.test.ts). Under
  //    this harness's navigator (platform 'Win32', harness.mjs:91) Ctrl must
  //    survive verbatim — including the built rows' own shortcuts:
  assert.match(contextMenuSrc, /displayShortcut\(entry\.shortcut\)/);
  const { entries } = menuOf({}, ALL_ON);
  const shortcuts = entries
    .filter((e): e is MenuItemEntry => e.type === 'item')
    .map((e) => `${e.id}:${displayShortcut(e.shortcut ?? '')}`);
  assert.deepEqual(shortcuts, ['undo:Ctrl+Z', 'redo:Ctrl+Shift+Z', 'cut:Ctrl+X', 'copy:Ctrl+C', 'paste:Ctrl+V', 'selectAll:Ctrl+A']);
});
