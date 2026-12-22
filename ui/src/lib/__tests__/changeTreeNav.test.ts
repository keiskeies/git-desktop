/**
 * Unit tests for the change tree's keyboard contract (DESIGN.md 2.12.8 「键盘流」),
 * i.e. the part of `ChangeTree.tsx` that decides what a key means.
 *
 * These fail on the specific mistakes that make a tree keyboard-hostile, not on
 * "a handler exists":
 * - arrow keys that reach a `note` row (the truncation footnote has no state to
 *   move), and a Home/End that lands on one at either end of the list;
 * - a Space on an ignored path or an empty Ignored section header — the tree's
 *   selection IS the commit scope, so a navigation key that toggles it is the
 *   expensive direction to be wrong in;
 * - Arrow-Right/Left swallowing a keystroke the tree cannot honour, which is what
 *   breaks 「Tab 在面板间移动焦点」-style panes: an unhandled key must bubble;
 * - a page key that degrades into a single-row step (asserted against the page
 *   length passed in, so the expectation tracks the viewport instead of a literal).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { ChangeDto } from '../../api/types';
import { buildChangeSections, buildIgnoredSection, flattenRows, type FlatRow } from '../changeTree';
import {
  activateRow,
  collapseTargetRow,
  isNavigableRow,
  moveActiveRow,
  rowFromEdge,
  treeRowInfo,
} from '../changeTreeNav';
import { viewportRows } from '../listNav';

function change(path: string, stage: 'staged' | 'unstaged', kind: ChangeDto['kind'] = 'modified'): ChangeDto {
  // No `as ChangeDto`: these fixtures must fail to compile when the mirror grows a
  // required field, which is how the tree tests notice a new engine fact.
  return { path, kind, stage, additions: 1, deletions: 1, removalAllowed: false };
}

/** Staged section with a nested directory plus a plain file, both expanded. */
function fixture(): { rows: FlatRow[]; expanded: Set<string> } {
  const sections = buildChangeSections(
    [change('src/a.ts', 'staged'), change('src/deep/b.ts', 'staged'), change('c.ts', 'unstaged')],
    'directory',
    [],
  );
  const expanded = new Set(sections.flatMap((s) => [`section:${s.id}`, 'staged:d:src', 'staged:d:src/deep']));
  return { rows: flattenRows(sections, expanded), expanded };
}

test('footnote rows are skipped by every row-stepping key', () => {
  const ignored = buildIgnoredSection([{ path: 'build/out.js', rule: { pattern: 'build/' } } as never], 'note text');
  const sections = [...buildChangeSections([change('a.ts', 'staged')], 'directory', []), ignored];
  const expanded = new Set(['section:staged', 'section:ignored']);
  const rows = flattenRows(sections, expanded);
  const noteIndex = rows.findIndex((row) => row.kind === 'note');
  assert.ok(noteIndex > 0, 'the ignored footnote is a real row at the end of the list');
  assert.equal(isNavigableRow(treeRowInfo(rows[noteIndex], expanded)), false);
  // Walking down from the row before the footnote must not stop on it.
  assert.equal(moveActiveRow(rows, expanded, noteIndex - 1, 'down'), noteIndex - 1, 'stays: footnote then end');
  // End is the footnote, so End has to answer with the last row the keys accept.
  assert.equal(rowFromEdge(rows, expanded, 'last-navigable'), noteIndex - 1);
  assert.equal(moveActiveRow(rows, expanded, 0, 'page-down', rows.length), noteIndex - 1);
});

test('a page is the pane height divided by the row height, not a fixed count', () => {
  // The arithmetic itself belongs to `viewportRows` and is tested there; what is
  // worth pinning here is the tree's use of it. 24px is DESIGN.md 5.2
  // (`--ag-change-row-h`, the constant ChangeTree exports as CHANGE_ROW_HEIGHT and
  // the virtualizer estimates with; 24 since D240), so a 240px pane shows ten rows
  // and Page-Down must move ten rows — the height stays an input, which is what
  // stops a pane resize from silently turning Page keys into single-row steps.
  const page = viewportRows(240, 24);
  assert.equal(page, 10);
  const many = Array.from({ length: 30 }, (_, i) => change(`f${String(i).padStart(3, '0')}.ts`, 'staged'));
  const sections = buildChangeSections(many, 'directory', []);
  const rows = flattenRows(sections, new Set(['section:staged']));
  const firstFile = rows.findIndex((row) => row.kind === 'file');
  assert.equal(moveActiveRow(rows, new Set(['section:staged']), firstFile, 'page-down', page), firstFile + page);
  // A shorter pane pages less far, from the same starting row.
  const short = viewportRows(96, 24);
  assert.equal(short, 4, '96px is four 24px rows');
  assert.equal(moveActiveRow(rows, new Set(['section:staged']), firstFile, 'page-down', short), firstFile + short);
});

test('Enter and Space address the row the tree can actually act on', () => {
  const { rows, expanded } = fixture();
  const info = (match: (row: FlatRow) => boolean) => treeRowInfo(rows.find(match)!, expanded);
  const section = info((row) => row.kind === 'section');
  assert.deepEqual(activateRow(section, 'enter'), 'toggle');
  assert.deepEqual(activateRow(section, 'space'), 'check', 'a populated section header selects its section');
  const file = info((row) => row.kind === 'file');
  assert.deepEqual(activateRow(file, 'enter'), 'open');
  assert.deepEqual(activateRow(file, 'space'), 'check');
  // Arrow-Right on a file has no meaning inside the tree: answer null, bubble.
  assert.equal(activateRow(file, 'expand'), null);
  assert.equal(activateRow(file, 'collapse'), null);
});

test('directory arrows only consume the key when a layer changes', () => {
  const { rows, expanded } = fixture();
  const nested = rows.find((row) => row.node?.id === 'staged:d:src/deep')!;
  const collapsed = new Set(expanded);
  collapsed.delete('staged:d:src/deep');
  assert.deepEqual(activateRow(treeRowInfo(nested, collapsed), 'expand'), 'toggle', 'Right opens a closed layer');
  assert.equal(activateRow(treeRowInfo(nested, collapsed), 'collapse'), null, 'Left has nothing to close');
  assert.deepEqual(activateRow(treeRowInfo(nested, expanded), 'collapse'), 'toggle', 'Left closes an open layer');
  assert.equal(activateRow(treeRowInfo(nested, expanded), 'expand'), null, 'Right bubbles when already open');
});

test('ignored paths and empty sections refuse to move the commit scope', () => {
  const ignored = buildIgnoredSection([{ path: 'build/out.js', rule: { pattern: 'build/' } } as never]);
  const emptyStaged = { id: 'staged', kind: 'staged', keys: [], nodes: [], count: 0 } as const;
  const rows = flattenRows([emptyStaged, ignored] as never, new Set(['section:ignored']));
  const ignoredRow = rows.find((row) => row.node?.section === 'ignored')!;
  assert.equal(activateRow(treeRowInfo(ignoredRow, new Set()), 'space'), null);
  assert.equal(activateRow(treeRowInfo(ignoredRow, new Set()), 'enter'), null, 'no diff exists to open');
  const header = rows.find((row) => row.kind === 'section' && row.section?.id === 'staged')!;
  assert.equal(
    activateRow(treeRowInfo(header, new Set()), 'space'),
    null,
    'an empty section would clear the whole selection',
  );
});

test('page keys move a page and clamp at the ends instead of vanishing', () => {
  const page = 6;
  const many = Array.from({ length: page * 3 }, (_, i) => change(`f${String(i).padStart(3, '0')}.ts`, 'staged'));
  const sections = buildChangeSections(many, 'directory', []);
  const expanded = new Set(['section:staged']);
  const rows = flattenRows(sections, expanded);
  const firstFile = rows.findIndex((row) => row.kind === 'file');
  assert.equal(moveActiveRow(rows, expanded, firstFile, 'page-down', page), firstFile + page);
  assert.equal(
    moveActiveRow(rows, expanded, firstFile + 1, 'page-down', page),
    firstFile + 1 + page,
    'a page is a page from any row, not a clamp to a multiple',
  );
  assert.equal(moveActiveRow(rows, expanded, firstFile, 'page-up', page), 0, 'clamps onto the section header');
  const last = rows.length - 1;
  assert.equal(moveActiveRow(rows, expanded, last, 'down', page), last, 'already at the end is an answer');
  assert.equal(moveActiveRow(rows, expanded, last, 'up', page), last - 1);
  // A refresh that shrinks the tree can leave the index past the end.
  assert.equal(moveActiveRow(rows, expanded, rows.length + 40, 'down', page), last);
  // Nothing highlighted yet: the first row key enters at the matching end.
  assert.equal(moveActiveRow(rows, expanded, -1, 'down', page), 0);
  assert.equal(moveActiveRow(rows, expanded, -1, 'up', page), last);
  assert.equal(rowFromEdge(rows, expanded, 'first-navigable'), 0);
  assert.equal(rowFromEdge(rows, expanded, 'last-navigable'), last);
});

test('a page landing on a footnote still moved a page', () => {
  const page = 3;
  const files = Array.from({ length: page * 2 }, (_, i) => change(`f${i}.ts`, 'staged'));
  // Build staged + ignored(expanded, with a footnote) so a note row sits inside
  // one page's span from the top of the list.
  const ignored = buildIgnoredSection([{ path: 'x.js' } as never], 'note');
  const sections = [...buildChangeSections(files, 'directory', []), ignored];
  const expanded = new Set(['section:staged', 'section:ignored']);
  const rows = flattenRows(sections, expanded);
  const noteIndex = rows.findIndex((row) => row.kind === 'note');
  // Start `page` rows before the footnote: the raw target IS the note row, so a
  // page key that merely stepped would report a wrong index instead of this one.
  const from = noteIndex - page;
  assert.ok(from >= 0);
  assert.equal(moveActiveRow(rows, expanded, from, 'page-down', page), noteIndex - 1);
});

test('Escape walks out one layer at a time, innermost first', () => {
  const { rows, expanded } = fixture();
  const indexOf = (id: string) => rows.findIndex((row) => row.id === id);
  const deep = indexOf('staged:d:src/deep');
  const src = indexOf('staged:d:src');
  const section = indexOf('section:staged');
  const leaf = rows.findIndex((row) => row.node?.path === 'src/deep/b.ts');
  assert.ok(leaf > deep && deep > src && src > section, 'fixture nests section > src > deep > b.ts');
  // Standing on a leaf: first press closes the directory the file is inside.
  assert.equal(collapseTargetRow(rows, expanded, leaf), deep);
  // After that layer closes, the same key takes the next one out, then the section.
  const step1 = new Set(expanded);
  step1.delete('staged:d:src/deep');
  assert.equal(collapseTargetRow(rows, step1, leaf), src);
  const step2 = new Set(step1);
  step2.delete('staged:d:src');
  assert.equal(collapseTargetRow(rows, step2, leaf), section);
  // Nothing left to close: the key belongs to whatever sits behind the tree
  // (dialog dismissal), so it must not be reported as handled.
  const step3 = new Set(step2);
  step3.delete('section:staged');
  assert.equal(collapseTargetRow(rows, step3, leaf), null);
  // An expanded row under the highlight collapses before its ancestors.
  assert.equal(collapseTargetRow(rows, expanded, deep), deep);
});

test('an empty tree has no destination for any key', () => {
  assert.equal(moveActiveRow([], new Set(), 0, 'down'), null);
  assert.equal(rowFromEdge([], new Set(), 'first-navigable'), null);
  assert.equal(rowFromEdge([], new Set(), 'last-navigable'), null);
  assert.equal(collapseTargetRow([], new Set(), 0), null);
});
