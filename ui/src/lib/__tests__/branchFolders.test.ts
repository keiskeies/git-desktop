/**
 * Branch-name folding (DESIGN.md 2.4.1 / D178).
 *
 * The rule being pinned: the tree draws `backup/pre-scrub-main` as a `backup`
 * folder with a `pre-scrub-main` branch inside it, the way the reference does,
 * and it draws it without moving a row the caller had already ordered — HEAD
 * stays first because its folder is inserted where the head branch stood.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import { foldBranches, type BranchFolder, type BranchLeaf, type BranchTreeNode } from '../branchFolders';

interface Row {
  name: string;
}

const rows = (...names: string[]): Row[] => names.map((name) => ({ name }));
const nameOf = (row: Row) => row.name;

/** The displayed text of a level, in order: folders as `dir/`, leaves bare. */
function outline(nodes: BranchTreeNode<Row>[]): string[] {
  return nodes.flatMap((node) =>
    node.kind === 'leaf' ? [node.name] : [`${node.name}/`, ...outline(node.children).map((line) => `  ${line}`)],
  );
}

function folder(node: BranchTreeNode<Row>): BranchFolder<Row> {
  assert.equal(node.kind, 'folder');
  return node as BranchFolder<Row>;
}

function leaf(node: BranchTreeNode<Row>): BranchLeaf<Row> {
  assert.equal(node.kind, 'leaf');
  return node as BranchLeaf<Row>;
}

test('a slashed name becomes a folder with the branch inside it', () => {
  const tree = foldBranches(rows('main', 'backup/pre-scrub-main'), nameOf);
  assert.deepEqual(outline(tree), ['main', 'backup/', '  pre-scrub-main']);
  const backup = folder(tree[1]);
  assert.equal(backup.path, 'backup');
  assert.equal(leaf(backup.children[0]).branch.name, 'backup/pre-scrub-main');
});

test('a folder with one child is still a folder', () => {
  // No path compression: `backup` → `pre-scrub-main` alone would hide the group
  // the branch is in, which is the only reason the row exists.
  const tree = foldBranches(rows('backup/pre-scrub-main'), nameOf);
  assert.equal(tree.length, 1);
  assert.equal(folder(tree[0]).name, 'backup');
  assert.equal(folder(tree[0]).children.length, 1);
});

test('the caller order survives: a folder lands where its first branch stood', () => {
  // `main` is HEAD and the pane sorts it first; the folder must not jump over it.
  const tree = foldBranches(rows('main', 'backup/a', 'zzz'), nameOf);
  assert.deepEqual(
    tree.map((node) => node.name),
    ['main', 'backup', 'zzz'],
  );
  // Two branches of one folder stay in the order they arrived, not alphabetically.
  const ordered = foldBranches(rows('feat/b', 'feat/a'), nameOf);
  assert.deepEqual(
    folder(ordered[0]).children.map((node) => node.name),
    ['b', 'a'],
  );
});

test('depth is unlimited, and the path is the folder’s identity', () => {
  const tree = foldBranches(rows('a/b/c'), nameOf);
  const a = folder(tree[0]);
  const b = folder(a.children[0]);
  const c = leaf(b.children[0]);
  assert.deepEqual([a.path, b.path], ['a', 'a/b']);
  assert.equal(c.name, 'c');
  assert.equal(c.branch.name, 'a/b/c');

  // `x/shared` and `y/shared` are two different folders with one name; the path is
  // what keeps a fold key from collapsing both at once.
  const twins = foldBranches(rows('x/shared', 'y/shared'), nameOf);
  assert.deepEqual(
    twins.map((node) => folder(node).path),
    ['x', 'y'],
  );
});

test('the leaf prints the last segment, and only the leaf knows the full name', () => {
  const tree = foldBranches(rows('feature/very/long/name'), nameOf);
  const deep = folder(folder(folder(tree[0]).children[0]).children[0]).children[0];
  assert.equal(leaf(deep).name, 'name');
  assert.equal(leaf(deep).branch.name, 'feature/very/long/name');
});

test('odd names produce no empty rows', () => {
  // Empty segments collapse, an all-slash name produces nothing at all, and an
  // empty input is an empty tree — a folder row with no glyph would be a row the
  // user cannot click and a fold key that points at nothing.
  assert.deepEqual(outline(foldBranches(rows('a//b'), nameOf)), ['a/', '  b']);
  assert.deepEqual(foldBranches(rows('/', '//'), nameOf), []);
  assert.deepEqual(foldBranches([], nameOf), []);
});

test('a flat list folds into a flat tree', () => {
  // The common repo: no slashes, no folders, no rows gained or lost.
  const tree = foldBranches(rows('main', 'dev', 'release'), nameOf);
  assert.deepEqual(
    tree.map((node) => node.kind),
    ['leaf', 'leaf', 'leaf'],
  );
});
