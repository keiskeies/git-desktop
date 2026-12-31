/**
 * Unit tests for the Push dialog's per-commit file rows (DESIGN.md D245 ⑤).
 *
 * What each assertion falsifies:
 * - an empty answer producing a placeholder row instead of an empty list;
 * - a rename losing its source arrow, or an arrow being invented for a plain
 *   path (including a `copy`, which carries `oldPath` but is not a rename);
 * - a key that repeats when git reports the same path twice, which would make
 *   React silently drop a row;
 * - rows reordered or mutated while being mapped.
 *
 * No DOM here: the derivation is pure and the component that renders it is
 * covered by its own list-nav contract.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import type { ChangedFileDto } from '../../api/types';
import { RENAME_ARROW } from '../format';
import { buildPushCommitFileRows } from '../pushCommitPreview';

test('pushCommitPreview: an empty answer has no rows', () => {
  assert.deepEqual(buildPushCommitFileRows([]), []);
});

test('pushCommitPreview: ordinary changes keep path, kind and input order', () => {
  const files: ChangedFileDto[] = [
    { path: 'src/new.ts', kind: 'added' },
    { path: 'README.md', kind: 'modified' },
    { path: 'src/old.ts', kind: 'deleted' },
    { path: 'notes.txt', kind: 'type_changed' },
  ];
  const rows = buildPushCommitFileRows(files);
  assert.deepEqual(
    rows.map((row) => [row.path, row.label, row.kind]),
    files.map((file) => [file.path, file.path, file.kind]),
  );
});

test('pushCommitPreview: a rename labels old → new with the shared arrow', () => {
  const rows = buildPushCommitFileRows([
    { path: 'core/src/new.rs', kind: 'renamed', oldPath: 'core/src/old.rs' },
  ]);
  assert.equal(rows.length, 1);
  assert.equal(rows[0].label, `core/src/old.rs ${RENAME_ARROW} core/src/new.rs`);
  assert.equal(rows[0].label, 'core/src/old.rs → core/src/new.rs');
  // The row's action path is the destination, never the source.
  assert.equal(rows[0].path, 'core/src/new.rs');
  assert.equal(rows[0].kind, 'renamed');
});

test('pushCommitPreview: a rename without a source, and a plain path with one, stay plain', () => {
  const rows = buildPushCommitFileRows([
    { path: 'a.rs', kind: 'renamed' },
    { path: 'b.rs', kind: 'renamed', oldPath: '' },
    // A copy reaches the wire with oldPath and no copied kind; it is not a rename.
    { path: 'copied.rs', kind: 'added', oldPath: 'origin.rs' },
    { path: 'moved-old.rs', kind: 'deleted', oldPath: 'stale.rs' },
  ]);
  assert.deepEqual(
    rows.map((row) => row.label),
    ['a.rs', 'b.rs', 'copied.rs', 'moved-old.rs'],
  );
  for (const row of rows) assert.equal(row.label.includes(RENAME_ARROW), false);
});

test('pushCommitPreview: keys are unique even for duplicate path and kind', () => {
  const rows = buildPushCommitFileRows([
    { path: 'src/a.ts', kind: 'modified' },
    { path: 'src/a.ts', kind: 'modified' },
    { path: 'src/b.ts', kind: 'deleted' },
    { path: 'src/b.ts', kind: 'renamed', oldPath: 'src/c.ts' },
  ]);
  assert.equal(new Set(rows.map((row) => row.key)).size, rows.length);
  assert.deepEqual(
    rows.map((row) => row.path),
    ['src/a.ts', 'src/a.ts', 'src/b.ts', 'src/b.ts'],
  );
});

test('pushCommitPreview: many rows preserve order and never mutate the input', () => {
  const files: ChangedFileDto[] = [
    { path: 'z.ts', kind: 'modified' },
    { path: 'a.ts', kind: 'added' },
    { path: 'm.ts', kind: 'renamed', oldPath: 'o.ts' },
    { path: 'b.ts', kind: 'deleted' },
  ];
  const snapshot = JSON.stringify(files);
  const rows = buildPushCommitFileRows(files);
  assert.deepEqual(
    rows.map((row) => row.path),
    ['z.ts', 'a.ts', 'm.ts', 'b.ts'],
  );
  assert.equal(JSON.stringify(files), snapshot, 'the DTOs must be read, not rewritten');
  assert.equal(new Set(rows.map((row) => row.key)).size, rows.length);
});
