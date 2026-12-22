/**
 * Contract guards for the Diff header path breadcrumb (DESIGN.md 2.5 / D75
 * 缺口一) — the pure logic only, the blankMenu.test.ts way: import the real
 * modules into a plain Node process (harness.mjs shims `window`) and pin the
 * tables. Three layers:
 *
 * A) `blankAreaMenu`'s breadcrumbs row (diffMenus.ts): a live checkbox for
 *    BOTH settings values — the row used to be honest-disabled, and the whole
 *    point of the engine slot is that it no longer may be.
 * B) `breadcrumbPieces` / `foldBreadcrumb` (breadcrumbs.ts): order, cumulative
 *    prefixes, the engine's `/`-only path contract, and the fold's anchors.
 * C) `diffRemoval('showBreadcrumbs')` (RepositoryOverridesPanel.tsx): 恢复全局
 *    must emit the key with `undefined`, the same shape every sibling key
 *    uses; a missing arm there silently restores nothing.
 *
 * Each assertion says how it fails, because a guard that cannot name its bug
 * cannot be trusted to catch one.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { blankAreaMenu } from '../diffMenus';
import { breadcrumbPieces, foldBreadcrumb, FOLD_MARKER, MAX_VISIBLE_CRUMBS } from '../breadcrumbs';
import { diffRemoval } from '../../settings/RepositoryOverridesPanel';
import type { DiffSettings } from '../../../api/types';
import type { MenuEntry, MenuItemEntry } from '../../common/ContextMenu';

/** Identity translator: the tests pin WHICH key a row carries, not its prose. */
const t = (key: string): string => key;

const baseSettings: DiffSettings = {
  viewMode: 'unified',
  whitespace: 'do_not_ignore',
  highlight: 'words',
  contextLines: 3,
  showWhitespaces: false,
  showLineNumbers: true,
  showIndentGuides: true,
  softWrap: false,
  alignChanges: true,
  showBreadcrumbs: true,
  collapseUnchanged: false,
  syntaxHighlighting: true,
};

const withBreadcrumbs = (value: boolean): DiffSettings => ({ ...baseSettings, showBreadcrumbs: value });

const byId = (entries: MenuEntry[], id: string): MenuItemEntry => {
  const found = entries.filter((entry): entry is MenuItemEntry => entry.type === 'item').find((entry) => entry.id === id);
  assert.ok(found, `menu has no item '${id}'`);
  return found;
};

// ---------- A) the blank-area menu row ----------

test('breadcrumbs row is a live checkbox mirroring settings.showBreadcrumbs (both values)', () => {
  for (const value of [true, false]) {
    const patches: Partial<DiffSettings>[] = [];
    const row = byId(
      blankAreaMenu({ translate: t, settings: withBreadcrumbs(value), patch: (patch) => patches.push(patch) }),
      'breadcrumbs',
    );
    // Fails if the row regresses to `disabled: true` (the D52③ grey-row era)
    // or if `checked` stops reading the setting (a hardcoded checkmark).
    assert.equal(row.disabled, undefined, `row must not be disabled when showBreadcrumbs=${value}`);
    assert.equal(row.hint, undefined, `no hint may survive now that the toggle works (showBreadcrumbs=${value})`);
    assert.equal(row.checked, value, `checkmark must mirror showBreadcrumbs=${value}`);
    // Fails if onSelect flips the wrong value (double negation) or patches a
    // different key than the engine slot.
    assert.ok(row.onSelect, 'live row must carry an onSelect');
    row.onSelect?.();
    assert.deepEqual(patches, [{ showBreadcrumbs: !value }], `click must toggle showBreadcrumbs (was ${value})`);
  }
});

// ---------- B) segmentation and fold ----------

test('breadcrumbPieces preserves order and carries cumulative reveal prefixes', () => {
  const pieces = breadcrumbPieces('src/components/diff/DiffArea.tsx');
  // Fails on a reversed map (breadcrumb reads file→root) or on dropping the
  // prefix join (every button would then reveal the file, not its folder).
  assert.deepEqual(pieces.map((piece) => piece.label), ['src', 'components', 'diff', 'DiffArea.tsx']);
  assert.deepEqual(pieces.map((piece) => piece.revealPath), [
    'src',
    'src/components',
    'src/components/diff',
    'src/components/diff/DiffArea.tsx',
  ]);
  // Fails if `current` marks the root instead of the file (the CSS would then
  // bold the wrong end).
  assert.deepEqual(pieces.map((piece) => piece.current), [false, false, false, true]);
  assert.ok(pieces.every((piece) => !piece.folded));
});

test('breadcrumbPieces of a single-segment path is that one current piece', () => {
  const pieces = breadcrumbPieces('README.md');
  // Fails if a root-level file loses `current` (the common case rendered as a
  // non-anchor) or gains a phantom empty prefix.
  assert.equal(pieces.length, 1);
  assert.equal(pieces[0]?.label, 'README.md');
  assert.equal(pieces[0]?.revealPath, 'README.md');
  assert.equal(pieces[0]?.current, true);
});

test('empty path segments to nothing — the header shows no breadcrumb, not an empty button', () => {
  // Fails if a leading '/' or an empty tab path renders one blank clickable
  // crumb (a reveal of nothing, and an aria-label naming an empty folder).
  assert.deepEqual(breadcrumbPieces(''), []);
  assert.deepEqual(breadcrumbPieces('/'), []);
  assert.deepEqual(breadcrumbPieces('//'), []);
});

test('backslashes are literal filename characters: the engine normalizes every repo path to "/"', () => {
  // Measured contract, not a guess: core/src/adapters/git2.rs `sh_path` and
  // core/src/domain/ids.rs `RepoPath` replace '\\' with '/' before any path
  // crosses IPC, so a UI-side backslash split would disagree with StatusBar
  // (same lib/format.ts pathSegments) about what one path means. Fails if this
  // splitter starts folding on backslashes.
  assert.deepEqual(breadcrumbPieces('docs\\win-notes.md').map((piece) => piece.label), ['docs\\win-notes.md']);
});

test('foldBreadcrumb keeps first and last, collapses the middle into one non-revealable marker', () => {
  const pieces = breadcrumbPieces('a/b/c/d/e/f');
  const folded = foldBreadcrumb(pieces, 5);
  // Fails if the anchors drop out (reader loses the root or the file), if two
  // markers appear, or if middle budget drifts off the documented derivation
  // (first + fold + last are three fixed slots, so 5 renders keep 2 middles).
  assert.deepEqual(folded.map((piece) => piece.label), ['a', FOLD_MARKER, 'd', 'e', 'f']);
  assert.equal(folded.length, 5);
  assert.equal(folded.filter((piece) => piece.folded).length, 1);
  const marker = folded.find((piece) => piece.folded);
  // Fails if the marker gains a reveal target — the elided run has no single
  // honest path, so the marker must stay decorative (D32).
  assert.equal(marker?.revealPath, null);
  assert.equal(folded.at(-1)?.current, true);
});

test('foldBreadcrumb is identity at or below the cap and keeps MAX_VISIBLE_CRUMBS honest', () => {
  const pieces = breadcrumbPieces('a/b/c/d/e');
  assert.equal(pieces.length, MAX_VISIBLE_CRUMBS);
  // Fails if the cap shrinks below what this identity case proves: a path of
  // exactly the cap renders unfolded (no marker for nothing).
  assert.deepEqual(foldBreadcrumb(pieces), pieces);
  assert.deepEqual(foldBreadcrumb(pieces, 4).filter((piece) => piece.folded).length, 1);
});

// ---------- C) repository override removal ----------

test('diffRemoval(showBreadcrumbs) emits the key with undefined (恢复全局 shape)', () => {
  // Fails if the new switch arm is missing (TS would also reject, but this
  // pins the VALUE): `{}` would be a patch that removes nothing while the
  // marker still reads 已覆盖, and `false` would pin the override off instead
  // of restoring the global value.
  assert.deepEqual(diffRemoval('showBreadcrumbs'), { showBreadcrumbs: undefined });
});
