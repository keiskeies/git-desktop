/**
 * The details pane's flattened tree (DESIGN.md D222) as pure logic:
 * hierarchy, counts, collapse, and the two invariants the pane leans on —
 * every level survives (NO single-child compression, unlike the commit tree)
 * and a collapsed directory hides its whole subtree from the row list, which
 * is what makes the pane's flat row index (useListNav) agree with the DOM.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import { buildDetailTree, detailAllDirIds, flattenDetailRows } from '../changeTree';
import type { ChangedFileDto } from '../../api/types';

const f = (path: string, kind: ChangedFileDto['kind'] = 'modified', oldPath?: string): ChangedFileDto => ({
  path,
  kind,
  ...(oldPath ? { oldPath } : {}),
});

const FILES: ChangedFileDto[] = [
  f('README.md'),
  f('ui/src/App.tsx'),
  f('ui/src/lib/store.ts'),
  f('ui/src/styles/app.css'),
  f('docs/a/b/c/deep.md'),
  f('docs/guide/old.md', 'renamed', 'docs/guide/ancient.md'),
];

test('detail tree keeps every directory level (no chain compression)', () => {
  const section = buildDetailTree(FILES);
  const open = new Set(detailAllDirIds(section));
  const rows = flattenDetailRows(section, open);
  // The chain docs/a/b/c is FOUR rows deep here; compressed it would be one row.
  const deep = rows.find((r) => r.node.path === 'docs/a/b/c/deep.md');
  assert.ok(deep && deep.depth === 4);
  const chain = rows.find((r) => r.node.path === 'docs/a/b/c');
  assert.ok(chain && chain.depth === 3 && chain.node.isDir);
});

test('top level mixes dirs and root files, dirs first; counts recurse', () => {
  const section = buildDetailTree(FILES);
  assert.equal(section.count, FILES.length);
  const roots = section.nodes.map((n) => `${n.isDir ? "d" : "f"}:${n.name}`);
  assert.deepEqual(roots, ['d:docs', 'd:ui', 'f:README.md']);
  const ui = section.nodes.find((n) => n.name === 'ui');
  assert.equal(ui?.fileCount, 3);
  const docs = section.nodes.find((n) => n.name === 'docs');
  assert.equal(docs?.fileCount, 2);
});

test('flatten honours collapse: a closed dir contributes only its own row', () => {
  const section = buildDetailTree(FILES);
  const open = new Set(detailAllDirIds(section));
  const full = flattenDetailRows(section, open);
  const closed = new Set([...open].filter((id) => id !== 'unstaged:d:ui/src'));
  const rows = flattenDetailRows(section, closed);
  // Closing ui/src hides its WHOLE subtree: 3 files + the lib and styles dirs.
  assert.equal(rows.length, full.length - 5);
  assert.ok(!rows.some((r) => r.node.path === 'ui/src/lib/store.ts'));
  const dir = rows.find((r) => r.node.id === 'unstaged:d:ui/src');
  assert.ok(dir, 'the collapsed dir row itself stays visible');
});

test('rename pairing survives the trip through the trie', () => {
  const section = buildDetailTree(FILES);
  const rows = flattenDetailRows(section, new Set(detailAllDirIds(section)));
  const row = rows.find((r) => r.node.path === 'docs/guide/old.md');
  assert.equal(row?.node.kind, 'renamed');
  assert.equal(row?.node.oldPath, 'docs/guide/ancient.md');
});

test('empty file list yields an empty tree, not a crash', () => {
  const section = buildDetailTree([]);
  assert.deepEqual(flattenDetailRows(section, new Set()), []);
  assert.deepEqual(detailAllDirIds(section), []);
});
