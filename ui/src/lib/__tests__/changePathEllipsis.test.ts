/**
 * Path middle-ellipsis for the commit tree (design doc §3.14 / §5.7).
 *
 * Only two row kinds are eligible: flat untracked rows (their `name` is the
 * whole path) and compressed single-child directory chains (`a/b/c`). The
 * tracked basename rows must not change. This suite pins the pure helper,
 * the per-kind flags the tree sets, and the detail tree staying flag-free
 * (it renders the same trie without compression).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildChangeSections,
  buildDetailTree,
  middleEllipsisPath,
  type ChangeTreeNode,
} from '../changeTree';
import type { ChangeDto, ChangedFileDto } from '../../api/types';

const change = (over: Partial<ChangeDto> & { path: string; stage: ChangeDto['stage'] }): ChangeDto => ({
  kind: 'modified',
  removalAllowed: false,
  ...over,
});

function walk(nodes: ChangeTreeNode[], visit: (node: ChangeTreeNode) => void): void {
  for (const node of nodes) {
    visit(node);
    walk(node.children, visit);
  }
}

test('middleEllipsisPath keeps the nearest directories and the file name', () => {
  assert.equal(middleEllipsisPath('packages/ui/src/components/Foo.tsx'), '…/src/components/Foo.tsx');
  assert.equal(middleEllipsisPath('ui/src/lib/changeTree.ts'), '…/src/lib/changeTree.ts');
  // Short paths are already readable — returned verbatim, never prefixed.
  assert.equal(middleEllipsisPath('notes.txt'), 'notes.txt');
  assert.equal(middleEllipsisPath('src/App.tsx'), 'src/App.tsx');
  assert.equal(middleEllipsisPath('src/lib/Foo.tsx'), 'src/lib/Foo.tsx');
  assert.equal(middleEllipsisPath(''), '');
  // One ellipsis character (U+2026), not three dots.
  assert.equal(middleEllipsisPath('a/b/c/d').startsWith('…/'), true);
  assert.equal(middleEllipsisPath('a/b/c/d').includes('...'), false);
});

test('untracked flat rows are flagged but keep their full name and path', () => {
  const path = 'packages/ui/src/components/Foo.tsx';
  const [section] = buildChangeSections([change({ path, stage: 'unstaged', kind: 'untracked' })], 'directory', []);
  const [node] = section.nodes;
  assert.equal(node.pathEllipsis, true);
  assert.equal(node.name, path);
  assert.equal(node.path, path);
  assert.equal(node.key, `unstaged:${path}`);
  assert.equal(node.id, `unversioned:f:unstaged:${path}`);
});

test('tracked file rows keep their basename and are not flagged', () => {
  const path = 'packages/ui/src/components/Foo.tsx';
  const [section] = buildChangeSections([change({ path, stage: 'staged' })], 'directory', []);
  const files: ChangeTreeNode[] = [];
  walk(section.nodes, (node) => {
    if (!node.isDir) files.push(node);
  });
  assert.equal(files.length, 1);
  assert.equal(files[0].name, 'Foo.tsx');
  assert.equal(files[0].path, path);
  assert.equal(files[0].pathEllipsis, undefined);
});

test('compressed single-child directory chains are flagged; the full path survives', () => {
  const changes = [
    change({ path: 'packages/ui/src/components/One.tsx', stage: 'staged' }),
    change({ path: 'packages/ui/src/components/Two.tsx', stage: 'staged' }),
  ];
  const [section] = buildChangeSections(changes, 'directory', []);
  const dirs: ChangeTreeNode[] = [];
  walk(section.nodes, (node) => {
    if (node.isDir) dirs.push(node);
  });
  const chain = dirs.find((node) => node.name === 'packages/ui/src/components');
  assert.ok(chain, 'expected a compressed chain node');
  assert.equal(chain.path, 'packages/ui/src/components');
  assert.equal(chain.pathEllipsis, true);
  assert.equal(middleEllipsisPath(chain.name), '…/ui/src/components');
});

test('module roots are labels, not paths: the compressed-chain flag is cleared', () => {
  const changes = [change({ path: 'packages/ui/src/lib/deep/a.ts', stage: 'staged' })];
  const [section] = buildChangeSections(changes, 'module', ['packages/ui']);
  const group = section.nodes[0];
  assert.equal(group.name, 'packages/ui');
  assert.equal(group.path, 'packages/ui');
  assert.equal(group.pathEllipsis, false, 'module label must not be middle-ellipsized');
});

test('the detail tree (no compression) never flags a node for middle ellipsis', () => {
  const files: ChangedFileDto[] = [
    { path: 'packages/ui/src/components/Foo.tsx', kind: 'modified' },
    { path: 'packages/ui/src/components/Bar.tsx', kind: 'added' },
  ];
  const section = buildDetailTree(files);
  let count = 0;
  walk(section.nodes, (node) => {
    assert.equal(node.pathEllipsis, undefined);
    count += 1;
  });
  assert.ok(count > 0);
  const names: string[] = [];
  walk(section.nodes, (node) => names.push(node.name));
  assert.ok(names.includes('components'));
  assert.ok(names.includes('Foo.tsx'));
});