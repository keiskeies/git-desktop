/**
 * DOM half of the path middle-ellipsis (design doc §3.14 / §5.7).
 *
 * Rendered text keeps the last directories + file name for untracked /
 * compressed rows, while the title, checkbox label and `node.path` keep the
 * full path. Tracked basename rows are untouched.
 */
import * as fx from '../../../__tests__/domFixture';
import test from 'node:test';
import assert from 'node:assert/strict';

type ChangeDto = import('../../../api/types').ChangeDto;

const LONG_UNTRACKED = 'packages/ui/src/components/Foo.tsx';
const LONG_TRACKED = 'packages/ui/src/components/Bar.tsx';

const CHANGES: ChangeDto[] = [
  { path: LONG_UNTRACKED, kind: 'untracked', stage: 'unstaged', removalAllowed: false },
  { path: LONG_TRACKED, kind: 'modified', stage: 'staged', removalAllowed: false },
  { path: 'packages/ui/src/components/a.txt', kind: 'modified', stage: 'staged', removalAllowed: false },
];

async function mountTree() {
  await fx.seedState();
  await fx.app();
  const { buildChangeSections, allNodeIds } = await import('../../../lib/changeTree');
  const { ChangeTree } = await import('../../../components/commit/ChangeTree');
  const sections = buildChangeSections(CHANGES, 'directory', []);
  const expanded = new Set(allNodeIds(sections));
  const noop = () => {};
  const mounted = await fx.mountUi(
    <ChangeTree
      sections={sections}
      selected={new Set<string>()}
      expanded={expanded}
      onToggleExpand={noop}
      onSelectKeys={noop}
      onRowContextMenu={noop}
    />,
  );
  return mounted;
}

test('untracked row shows a middle-ellipsized name but keeps the full path in title and aria-label', async () => {
  const tree = await mountTree();
  try {
    const checkbox = tree.container.querySelector(`input[aria-label="${LONG_UNTRACKED}"]`);
    assert.ok(checkbox, 'checkbox aria-label must still be the full path');
    const row = checkbox.closest('[role="treeitem"]') as HTMLElement;
    assert.ok(row);
    const name = row.querySelector('.ag-row-name') as HTMLElement;
    assert.equal(name.textContent, '…/src/components/Foo.tsx');
    assert.match(row.getAttribute('title') ?? '', /packages\/ui\/src\/components\/Foo\.tsx$/);
  } finally {
    tree.unmount();
  }
});

test('tracked basename rows stay unchanged', async () => {
  const tree = await mountTree();
  try {
    const checkbox = tree.container.querySelector(`input[aria-label="${LONG_TRACKED}"]`);
    assert.ok(checkbox);
    const row = checkbox.closest('[role="treeitem"]') as HTMLElement;
    const name = row.querySelector('.ag-row-name') as HTMLElement;
    assert.equal(name.textContent, 'Bar.tsx');
    assert.equal(name.textContent?.includes('…'), false);
  } finally {
    tree.unmount();
  }
});

test('compressed directory chain is middle-ellipsized and carries a full-path title', async () => {
  const tree = await mountTree();
  try {
    const name = [...tree.container.querySelectorAll('.ag-change-row.is-dir .ag-row-name')]
      .find((el) => el.textContent?.includes('components'));
    assert.ok(name, 'expected the compressed chain row');
    assert.equal(name.textContent, '…/ui/src/components');
    const row = name.closest('[role="treeitem"]') as HTMLElement;
    assert.equal(row.getAttribute('title'), 'packages/ui/src/components');
  } finally {
    tree.unmount();
  }
});