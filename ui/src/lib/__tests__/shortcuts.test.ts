/**
 * Contract tests for lib/shortcuts.ts — the keyboard binding table.
 *
 * What each assertion falsifies:
 * - the precedence tests fail if table order stops encoding precedence: removing
 *   the Ctrl+Shift+P row (or reordering it below Ctrl+P) would make the palette
 *   key open the directory-group command instead, and dropping `shift: false`
 *   from Ctrl+K/Ctrl+T/Ctrl+F would let Shift chords steal the plain bindings
 *   (Ctrl+Shift+K is push, not focus-commit);
 * - the printable-guard tests fail if the typing/modal guard is weakened or
 *   moved out of the matcher — `?` typing into a commit message must never open
 *   the reference dialog, and the guard must swallow the keystroke outright
 *   (undefined) rather than let a later row claim it;
 * - the formatter tests fail if the platform glyph rendering drifts from the
 *   house convention (Apple modifier order, `Ctrl+…` elsewhere) or if
 *   `shortcutForCommand` bakes a Cmd spelling into the registry — lib/platform
 *   does that translation at render time and would double-translate;
 * - the registry-agreement test fails when a palette command shows a shortcut
 *   the app does not bind — the exact drift that created this module (the
 *   registry advertised Ctrl+O for "Open repository" while the hub bound
 *   Ctrl+O to the commit-options button);
 * - the table-invariant tests fail on a duplicate id, a duplicate commandId
 *   (which would make `shortcutForCommand` ambiguous), or a group orphan that
 *   the dialog would never render.
 *
 * No `harness.mjs` import on purpose: shortcuts.ts must import cleanly in plain
 * node with no window shim — its purity contract, same as commandRegistry's.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  SHORTCUTS,
  formatCombo,
  isTypingTarget,
  matchShortcut,
  shortcutForCommand,
  shortcutGroups,
  type ShortcutCombo,
  type ShortcutKeyEvent,
} from '../shortcuts';

/** Event literal factory; defaults are "nothing held, focus on the body". */
function event(partial: Partial<ShortcutKeyEvent> & { key: string }): ShortcutKeyEvent {
  return { ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, target: { tagName: 'BODY' }, ...partial };
}

const NO_OVERLAY = { overlayOpen: false };
const OVERLAY = { overlayOpen: true };

/** Match and report just the id, so expectations read as table rows. */
function matchId(partial: Partial<ShortcutKeyEvent> & { key: string }, guard = NO_OVERLAY): string | undefined {
  return matchShortcut(event(partial), guard)?.id;
}

test('table order is precedence: Ctrl+Shift+P opens the palette, Ctrl+P groups by directory', () => {
  // Both rows accept ctrl+p; only the row ORDER decides. The old hub's
  // if/else-if chain had Ctrl+Shift+P first — this pins that.
  assert.equal(matchId({ key: 'p', ctrlKey: true, shiftKey: true }), 'open-palette');
  assert.equal(matchId({ key: 'P', ctrlKey: true, shiftKey: true }), 'open-palette', 'matcher lowercases the key');
  assert.equal(matchId({ key: 'p', ctrlKey: true }), 'group-dir');
  assert.equal(matchId({ key: 'm', ctrlKey: true }), 'group-module');
});

test('shift-false rows exclude Shift chords (Ctrl+K is focus, Ctrl+Shift+K is push)', () => {
  assert.equal(matchId({ key: 'k', ctrlKey: true }), 'focus-commit');
  assert.equal(matchId({ key: 'k', ctrlKey: true, shiftKey: true }), 'push');
  assert.equal(matchId({ key: 't', ctrlKey: true }), 'pull');
  assert.equal(matchId({ key: 't', ctrlKey: true, shiftKey: true }), 'reopen-tab', 'the strip row, not pull');
  assert.equal(matchId({ key: 'f', ctrlKey: true }), 'focus-search');
  assert.equal(matchId({ key: 'f', ctrlKey: true, shiftKey: true }), undefined, 'Ctrl+Shift+F binds nothing');
});

test('metaKey is equivalent to ctrlKey (one row covers Cmd on macOS)', () => {
  assert.equal(matchId({ key: 'f', metaKey: true }), 'focus-search');
  assert.equal(matchId({ key: 'k', metaKey: true, shiftKey: true }), 'push');
  // Alt is only pinned by alt:true rows; carrying alt must not block chords
  // the hub has always answered with ctrl alone.
  assert.equal(matchId({ key: 'o', ctrlKey: true, altKey: true }), 'commit-options');
});

test('modifier-less functional keys match unguarded (F5 refreshes even while typing)', () => {
  assert.equal(matchId({ key: 'F5' }), 'refresh');
  assert.equal(matchId({ key: 'F5' }, OVERLAY), 'refresh');
  assert.equal(matchId({ key: 'f5', target: { tagName: 'TEXTAREA' } }), 'refresh');
});

test('? opens the reference only outside typing and overlays', () => {
  assert.equal(matchId({ key: '?' }), 'show-shortcuts');
  // Typing contexts: the character must reach the caret instead.
  for (const tag of ['INPUT', 'TEXTAREA', 'SELECT', 'input']) {
    assert.equal(matchId({ key: '?', target: { tagName: tag } }), undefined, `${tag} keeps its keystroke`);
  }
  assert.equal(matchId({ key: '?', target: { isContentEditable: true } }), undefined, 'contenteditable keeps it');
  // An open modal owns the keystroke too (it may hold a text field).
  assert.equal(matchId({ key: '?' }, OVERLAY), undefined);
});

test('the printable guard swallows the keystroke instead of falling through', () => {
  // Falsifies `continue` in place of `return` inside the guard: a guarded `?`
  // must not be handed to any other row even in principle. The strongest check
  // is that the guard applies to the ONLY printable row and yields undefined —
  // and that modifier chords over the same target still fire (the guard is
  // printable-only; Ctrl+F inside a search box is wanted).
  assert.equal(matchId({ key: '?', target: { tagName: 'INPUT' } }), undefined);
  assert.equal(matchId({ key: 'f', ctrlKey: true, target: { tagName: 'INPUT' } }), 'focus-search');
  assert.equal(matchId({ key: 'w', ctrlKey: true, target: { tagName: 'INPUT' } }), 'close-innermost');
});

test("bare '=' is an alias of Ctrl++ (zoom in), not a binding of its own", () => {
  assert.equal(matchId({ key: '+', ctrlKey: true, shiftKey: true }), 'zoom-in', 'Shift+= arrives as +');
  assert.equal(matchId({ key: '=', ctrlKey: true }), 'zoom-in', 'US layouts deliver = for the unshifted key');
  assert.equal(matchId({ key: '=', ctrlKey: true, shiftKey: true }), 'zoom-in', 'the table does not pin Shift for zoom');
  assert.equal(matchId({ key: '-', ctrlKey: true }), 'zoom-out');
  assert.equal(matchId({ key: '0', ctrlKey: true }), 'zoom-reset');
  assert.equal(matchId({ key: '=' }), undefined, 'bare = with no modifier binds nothing');
});

test('unbound keys fall through to the browser/components', () => {
  for (const key of ['a', 'c', 'x', 'Escape', 'ArrowUp', 'arrowleft', 'arrowright']) {
    // arrows belong to the diff element (scope component) — the matcher still
    // reports them so their owner can dispatch; unmodified non-table keys do not.
    if (key === 'arrowleft' || key === 'arrowright') continue;
    assert.equal(matchId({ key }), undefined, `${key} is not bound`);
  }
});

test('component-scope rows match too (their owners filter by scope, the matcher does not)', () => {
  assert.equal(matchId({ key: 'ArrowLeft' }), 'diff-back');
  assert.equal(matchId({ key: 'ArrowRight' }), 'diff-forward');
  assert.equal(matchId({ key: 'Enter', ctrlKey: true }), 'commit-now');
  assert.equal(matchId({ key: 'Enter', ctrlKey: true, shiftKey: true }), 'commit-now', 'ctrl:true rows ignore shift');
});

test('isTypingTarget accepts DOM-uppercase tags, plain-object shapes, and contenteditable only when true', () => {
  assert.equal(isTypingTarget({ tagName: 'INPUT' }), true);
  assert.equal(isTypingTarget({ tagName: 'input' }), true, 'lowercase tolerated (tests build literals)');
  assert.equal(isTypingTarget({ tagName: 'BODY' }), false);
  assert.equal(isTypingTarget({ isContentEditable: true }), true);
  assert.equal(isTypingTarget({ isContentEditable: false }), false);
  assert.equal(isTypingTarget('a string'), false);
  assert.equal(isTypingTarget(null), false);
});

test('formatCombo renders the house form per platform', () => {
  const palette: ShortcutCombo = { ctrl: true, shift: true, key: 'p' };
  assert.equal(formatCombo(palette, false), 'Ctrl+Shift+P');
  assert.equal(formatCombo(palette, true), '⇧⌘P', 'Apple order puts ⌘ last');
  assert.equal(formatCombo({ ctrl: true, key: 'k' }, false), 'Ctrl+K');
  assert.equal(formatCombo({ ctrl: true, key: 'k' }, true), '⌘K');
  assert.equal(formatCombo({ key: 'f5' }, false), 'F5');
  assert.equal(formatCombo({ key: '?' }, true), '?', 'a bare printable has no modifier block');
  assert.equal(formatCombo({ key: 'arrowleft' }, false), '←', 'same glyphs the diff toolbar tooltips show');
  assert.equal(formatCombo({ key: 'enter' }, false), 'Enter');
  assert.equal(formatCombo({ key: 'enter' }, true), '↵');
});

test('shortcutForCommand: every displayed palette shortcut comes from the table (the drift fix)', () => {
  // The registry used to hand-write these strings; `open` claimed Ctrl+O while
  // the hub bound Ctrl+O to commit-options. Each expectation below is the REAL
  // binding as the old hub spelled it.
  assert.equal(shortcutForCommand('pull'), 'Ctrl+T');
  assert.equal(shortcutForCommand('push'), 'Ctrl+Shift+K');
  assert.equal(shortcutForCommand('refresh'), 'F5');
  assert.equal(shortcutForCommand('group-dir'), 'Ctrl+P');
  assert.equal(shortcutForCommand('group-module'), 'Ctrl+M');
  assert.equal(shortcutForCommand('focus-commit'), 'Ctrl+K');
  assert.equal(shortcutForCommand('focus-search'), 'Ctrl+F');
  assert.equal(shortcutForCommand('close-diff'), 'Ctrl+W');
  assert.equal(shortcutForCommand('open-palette'), 'Ctrl+Shift+P', 'the palette key now has a registry entry');
  assert.equal(shortcutForCommand('open-commit-options'), 'Ctrl+O', 'the binding Ctrl+O always really ran');
  // And commands with no binding display none — `open` included.
  assert.equal(shortcutForCommand('open'), undefined);
  assert.equal(shortcutForCommand('close-repo'), undefined);
  assert.equal(shortcutForCommand('not-a-command'), undefined);
});

test('table invariants: unique ids, unique commandIds, every row in a rendered group', () => {
  const ids = SHORTCUTS.map((b) => b.id);
  assert.equal(new Set(ids).size, ids.length, 'ids are unique');
  const commandIds = SHORTCUTS.map((b) => b.commandId).filter((id): id is string => id !== undefined);
  assert.equal(new Set(commandIds).size, commandIds.length, 'one row per palette command (shortcutForCommand is single-valued)');
  const groups = shortcutGroups();
  const groupNames = groups.map((section) => section.group);
  for (const binding of SHORTCUTS) {
    assert.ok(groupNames.includes(binding.group), `${binding.id}: group "${binding.group}" renders`);
  }
  const listed = groups.flatMap((section) => section.bindings.map((b) => b.id));
  assert.deepEqual([...listed].sort(), [...ids].sort(), 'shortcutGroups lists every binding exactly once');
  assert.deepEqual(
    groupNames,
    ['global', 'view', 'zoom', 'diff', 'commit'],
    'groups render in GROUP_ORDER; every group is non-empty',
  );
});

test('every hub row is a distinct chord (the hub switch cannot fire two actions)', () => {
  const hubCombos = SHORTCUTS.filter((b) => b.scope === 'hub').map((b) => `${b.combo.ctrl}/${b.combo.shift}/${b.combo.alt}/${b.combo.key}`);
  assert.equal(new Set(hubCombos).size, hubCombos.length);
});

/** Build the keystroke a combo means: held where the row pins true, absent elsewhere. */
function keystrokeFor(combo: ShortcutCombo): { key: string; ctrlKey: boolean; shiftKey: boolean; altKey: boolean } {
  return {
    key: combo.key,
    ctrlKey: combo.ctrl === true,
    shiftKey: combo.shift === true,
    altKey: combo.alt === true,
  };
}

test('table coverage: every row resolves back to itself, and every action kind is reachable', () => {
  // The App.tsx hub dispatcher and the component owners are only testable as
  // far as `matchShortcut` handing them the row; this pins the prerequisite —
  // a live listener pressing a row's own chord (no modifiers beyond the row's,
  // focus on the body, no overlay) gets that row back, not an earlier row.
  // Precedence makes this a real risk: a reordered table would silently retarget
  // a row without changing any single-row test above.
  for (const binding of SHORTCUTS) {
    assert.equal(matchId(keystrokeFor(binding.combo)), binding.id, `${binding.id} resolves to itself`);
  }
  // The union in shortcuts.ts has 15 kinds; a kind with no row is dead code the
  // hub's exhaustive switch would still have to arm, and a new union member
  // without a row fails the set comparison below.
  const kinds = new Set(SHORTCUTS.map((binding) => binding.action.kind));
  assert.deepEqual(
    [...kinds].sort(),
    [
      'close-innermost',
      'commit-message-submit',
      'commit-options',
      'diff-nav',
      'focus-commit',
      'focus-log-search',
      'group',
      'open-shortcuts',
      'pull-dialog',
      'push-dialog',
      'refresh',
      'reopen-tab',
      'save-file',
      'toggle-palette',
      'zoom',
    ].sort(),
    'every ShortcutAction kind has at least one resolvable row',
  );
});
