/**
 * Unit tests for per-file +/- count pass-through in the change tree
 * (TASK-linecounts §4: `None` rows carry no numbers, `Some(0)` rows render 0).
 *
 * The engine sends `additions`/`deletions` as `Option<u64>`; the DTO drops the
 * key for `None` (`skip_serializing_if`) and renders `0` for `Some(0)` (the
 * adapter tests in core/src/api/mod.rs pin that half). These tests pin the UI
 * half in ui/src/lib/changeTree.ts:
 * - they fail if `null`/absent ever becomes `0` — `0` claims "this file does
 *   not change", the lying posture ChangeTreeNode documents, while binary and
 *   count-less lanes must render NO badge (ChangeTree.tsx hides the badge when
 *   both counts are nullish);
 * - they fail if `Some(0)` collapses to `undefined` on the way in — a genuine
 *   pure-addition row (`0 deleted`) would silently lose its `-0`;
 * - they fail if counts are lost when nodes are rebuilt: directory nesting
 *   with single-child compression, module grouping, and the flat unversioned
 *   section each construct file nodes separately, so each gets its own test.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { buildChangeSections, renameSourceOf, type ChangeTreeNode } from '../changeTree';
import type { ChangeDto, ChangedFileDto } from '../../api/types';

const src = path.resolve(import.meta.dirname, '..', '..');

const change = (over: Partial<ChangeDto> & { path: string; stage: ChangeDto['stage'] }): ChangeDto => ({
  kind: 'modified',
  removalAllowed: false,
  ...over,
});

function fileNodeOf(nodes: ChangeTreeNode[], path: string): ChangeTreeNode | null {
  for (const node of nodes) {
    if (!node.isDir && node.path === path) return node;
    const hit = fileNodeOf(node.children, path);
    if (hit) return hit;
  }
  return null;
}

function fileNode(changes: ChangeDto[], path: string, mode: 'directory' | 'module' = 'directory', roots: string[] = []): ChangeTreeNode {
  const sections = buildChangeSections(changes, mode, roots);
  const found = sections
    .map((section) => fileNodeOf(section.nodes, path))
    .filter((node): node is ChangeTreeNode => node !== null);
  assert.equal(found.length, 1, `expected exactly one file node for ${path}`);
  const node = found[0];
  assert.ok(node, `expected a file node for ${path}`);
  return node;
}

test('absent counts stay absent: missing DTO fields never become 0', () => {
  const node = fileNode([change({ path: 'a.rs', stage: 'staged' })], 'a.rs');
  assert.equal(node.adds, undefined);
  assert.equal(node.dels, undefined);
  // Both nullish is exactly the predicate ChangeTree.tsx uses to hide the
  // badge; pin it here so a `?? 0` regression on either side is caught twice.
  assert.equal(node.adds == null && node.dels == null, true);
});

test('explicit null from the wire behaves like absent, not like 0', () => {
  const node = fileNode(
    [change({ path: 'a.rs', stage: 'staged', additions: null, deletions: null })],
    'a.rs',
  );
  assert.equal(node.adds, undefined);
  assert.equal(node.dels, undefined);
});

test('Some(0) survives as the number 0 so a pure change still renders its zero', () => {
  const node = fileNode(
    [change({ path: 'a.rs', stage: 'staged', kind: 'deleted', additions: 0, deletions: 12 })],
    'a.rs',
  );
  assert.equal(node.adds, 0);
  assert.equal(node.dels, 12);
  assert.equal(node.adds == null && node.dels == null, false);
});

test('counts ride through directory nesting and single-child compression', () => {
  const changes = [
    change({ path: 'core/src/deep/mod.rs', stage: 'staged', additions: 4, deletions: 1 }),
    change({ path: 'core/src/deep/other.rs', stage: 'staged', additions: 2, deletions: 0 }),
    // Rename rows are keyed on the NEW path by the engine (probe72 §Q2); the
    // tree only mirrors whatever path the DTO carries.
    change({ path: 'docs/readme.md', stage: 'staged', kind: 'renamed', additions: 7, deletions: 7 }),
  ];
  assert.equal(fileNode(changes, 'core/src/deep/mod.rs')?.adds, 4);
  assert.equal(fileNode(changes, 'core/src/deep/mod.rs')?.dels, 1);
  assert.equal(fileNode(changes, 'core/src/deep/other.rs')?.adds, 2);
  assert.equal(fileNode(changes, 'core/src/deep/other.rs')?.dels, 0);
  assert.equal(fileNode(changes, 'docs/readme.md')?.adds, 7);
  assert.equal(fileNode(changes, 'docs/readme.md')?.dels, 7);
});

test('module grouping keeps counts on the rebuilt file nodes', () => {
  const changes = [
    change({ path: 'core/src/lib.rs', stage: 'unstaged', additions: 9, deletions: 3 }),
    change({ path: 'ui/src/main.ts', stage: 'unstaged' }),
  ];
  const withCounts = fileNode(changes, 'core/src/lib.rs', 'module', ['core', 'ui']);
  assert.equal(withCounts.adds, 9);
  assert.equal(withCounts.dels, 3);
  const plain = fileNode(changes, 'ui/src/main.ts', 'module', ['core', 'ui']);
  assert.equal(plain.adds, undefined);
  assert.equal(plain.dels, undefined);
});

test('unversioned rows pass counts through instead of hard-coding absence', () => {
  // Probe72 §Q3: no numstat variant lists untracked files, so today every
  // untracked DTO arrives without counts. changeTree.ts still forwards the
  // DTO — pin both halves of that posture.
  const changes = [
    change({ path: 'loose.txt', stage: 'unstaged', kind: 'untracked' }),
    change({ path: 'future.bin', stage: 'unstaged', kind: 'untracked', additions: 3, deletions: 0 }),
  ];
  const loose = fileNode(changes, 'loose.txt');
  assert.equal(loose.kind, 'untracked');
  assert.equal(loose.section, 'unversioned');
  assert.equal(loose.adds, undefined);
  assert.equal(loose.dels, undefined);
  const future = fileNode(changes, 'future.bin');
  assert.equal(future.adds, 3);
  assert.equal(future.dels, 0);
});

test('rename source rides along on every construction path, absent stays absent', () => {
  const changes = [
    // nested + single-child-compressed directory construction
    change({ path: 'core/src/new.rs', stage: 'staged', kind: 'renamed', oldPath: 'core/src/old.rs' }),
    // root-level file construction
    change({ path: 'top.md', stage: 'staged', kind: 'renamed', oldPath: 'legacy.md' }),
    // wire null behaves like absent, like additions/deletions above
    change({ path: 'silent.rs', stage: 'staged', kind: 'renamed', oldPath: null }),
    // a plain row carries no source: never an empty string either
    change({ path: 'plain.rs', stage: 'staged' }),
  ];
  assert.equal(renameSourceOf(fileNode(changes, 'core/src/new.rs')), 'core/src/old.rs');
  assert.equal(renameSourceOf(fileNode(changes, 'top.md')), 'legacy.md');
  assert.equal(renameSourceOf(fileNode(changes, 'silent.rs')), undefined);
  assert.equal(renameSourceOf(fileNode(changes, 'plain.rs')), undefined);
  // module grouping rebuilds the nodes a second way; the field must survive it
  const modular = fileNode(changes, 'core/src/new.rs', 'module', ['core']);
  assert.equal(renameSourceOf(modular), 'core/src/old.rs');
});

test('rename source never enters the row key or node id', () => {
  // Selection, diff loading and keyboard nav all address rows through
  // `changeKey` = `stage:path`; a rename row is the SAME address as before the
  // rename display existed, or staging a rename would break the moment the
  // chip renders.
  const node = fileNode(
    [change({ path: 'new/name.rs', stage: 'staged', kind: 'renamed', oldPath: 'old/name.rs' })],
    'new/name.rs',
  );
  assert.equal(node.key, 'staged:new/name.rs');
  assert.equal(node.id, 'staged:f:staged:new/name.rs');
  assert.equal(node.oldPath, 'old/name.rs');
});

test('renameSourceOf renders from the field and refuses malformed pairings', () => {
  // Field-driven: the engine guarantees only staged renamed rows carry a
  // source; the helper adds the one guard the UI owns — a non-rename kind must
  // never surface one, and empty/nullish never renders as a placeholder arrow.
  const source = (over: Partial<ChangeTreeNode> & { kind?: ChangeTreeNode['kind'] }) =>
    renameSourceOf({ ...over } as ChangeTreeNode);
  assert.equal(source({ kind: 'renamed', oldPath: 'a' }), 'a');
  assert.equal(source({ kind: 'renamed' }), undefined);
  assert.equal(source({ kind: 'renamed', oldPath: undefined }), undefined);
  assert.equal(source({ kind: 'modified', oldPath: 'ghost' }), undefined, 'malformed payload must not render');
  assert.equal(source({ kind: 'renamed', oldPath: '' }), undefined, 'empty is no source, not an arrow');
});

test('renameSourceOf guards the commit-detail rows with the same predicate', () => {
  // ChangedFileDto (api/types.ts) is total on `kind` but its `oldPath` doc
  // warns that a `copy` row arrives with a source too — the model has no
  // `Copied` kind — so the details pane must refuse exactly the shapes the
  // commit-tree tests already pin: absent, empty and stray-source rows render
  // nothing, only kind 'renamed' with a non-empty source renders.
  const row = (over: Partial<ChangedFileDto> & { path: string; kind: ChangedFileDto['kind'] }) =>
    renameSourceOf({ ...over });
  assert.equal(row({ path: 'new.rs', kind: 'renamed', oldPath: 'old.rs' }), 'old.rs');
  assert.equal(row({ path: 'new.rs', kind: 'renamed', oldPath: undefined }), undefined);
  assert.equal(row({ path: 'new.rs', kind: 'renamed', oldPath: '' }), undefined, 'empty is no source, not an arrow');
  assert.equal(row({ path: 'x.rs', kind: 'modified', oldPath: 'ghost' }), undefined, 'malformed payload must not render');
  // The copy posture: a `copy` shares kind 'added' here, but ANY non-renamed
  // kind carrying a source must stay silent, or the pane claims a deletion
  // that never happened (ChangedFileDto::oldPath doc, core ports ChangedFile).
  assert.equal(row({ path: 'c.rs', kind: 'added', oldPath: 'src.rs' }), undefined);
});

test('structural: the rename chip renders only in the file arm and the copy lives in both locales', () => {
  const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');
  // Strip both comment forms (the `(^|[\s;{])//` guard is the check-styles.mjs
  // idiom so `https://` survives): comments legitimately talk about `old → new`
  // in prose, and only code may count toward the one-definition rule.
  const strip = (text: string) =>
    text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[\s;{])\/\/[^\n]*/g, '$1');
  const tree = read('components', 'commit', 'ChangeTree.tsx');
  const pane = read('components', 'log', 'CommitDetailsPane.tsx');
  const format = read('lib', 'format.ts');
  const fileArm = tree.slice(tree.indexOf('const isSelected = node.key'));
  assert.match(fileArm, /renameSourceOf\(node\)/, 'render-time derivation lost');
  assert.match(fileArm, /className="ag-change-rename"/);
  // The arrow has ONE definition and it lives in the shared formatting module;
  // a second literal in a consumer would let the rename surfaces drift.
  // Comments legitimately talk about `old → new`, so only code counts: after
  // comment-stripping the single remaining `→` is the constant definition.
  assert.match(format, /export const RENAME_ARROW = '→';/, 'the arrow constant must live in lib/format.ts');
  assert.equal(strip(format).match(/→/g)!.length, 1, 'format.ts carries the arrow exactly once (its definition)');
  // Both consumers import the constant and keep zero own arrow literals.
  assert.equal(tree.match(/RENAME_ARROW/g)!.length, 2, 'one import + one render site');
  assert.equal(strip(tree).match(/→/g), null, 'ChangeTree.tsx must not carry its own arrow literal');
  assert.equal(pane.match(/RENAME_ARROW/g)!.length, 2, 'one import + one render site');
  assert.equal(strip(pane).match(/→/g), null, 'CommitDetailsPane.tsx must not carry its own arrow literal');
  // The details pane gates on the shared predicate, renders the pair in its
  // rename trio, and puts `diff.renameFrom` (not the action-promising
  // `commit.renameFrom`) in the tooltip composed with the path.
  assert.match(pane, /renameSourceOf\(file\)/, 'details pane re-derives the rename gate');
  assert.match(pane, /className="ag-detail-file-rename"/);
  assert.match(pane, /t\('diff\.renameFrom', \{ oldPath: renameOld \}\)/);
  assert.equal(pane.includes("t('commit.renameFrom'"), false, 'the log row must not promise the commit-tree checkbox action');
  // The dir arm and the pre-dir arms (section/note/ignored) stay chip-free:
  // only file rows have a DTO to carry a source.
  const preDir = tree.slice(tree.indexOf('const renderRow'), tree.indexOf('if (node.isDir) {'));
  assert.equal(preDir.match(/renameSourceOf|ag-change-rename/g), null);
  // i18n: the tooltip sentence interpolates the path and exists exactly once
  // per locale (the check-i18n gate pins identical key sets; this pins shape).
  // 9 locales since the locale sweep; each carries the key exactly once.
  const locale = read('i18n', 'locales', ['commit', 'ts'].join('.'));
  const lines = locale.split('\n').filter((line) => line.includes('renameFrom:'));
  assert.equal(lines.length, 9, 'renameFrom must appear exactly once per locale');
  for (const line of lines) assert.match(line, /\{\{oldPath\}\}/, 'the source path arrives as a parameter');
});
