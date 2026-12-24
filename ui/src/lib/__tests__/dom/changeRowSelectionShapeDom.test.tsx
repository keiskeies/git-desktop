/**
 * DOM half of design doc §3.12 / §5.6: selected vs keyboard-focus are separate
 * states on the commit-tree rows. Selected is a checkbox-membership fact
 * (is-selected), focus is where the arrow keys are (is-active). A row can be
 * neither, either, or both — and the two class names let CSS paint the two
 * different shapes independently.
 */
import * as fx from '../../../__tests__/domFixture';
import test from 'node:test';
import assert from 'node:assert/strict';

type ChangeDto = import('../../../api/types').ChangeDto;

const CHANGES: ChangeDto[] = [
  { path: 'alpha.txt', kind: 'modified', stage: 'staged', removalAllowed: false },
  { path: 'beta.txt', kind: 'modified', stage: 'staged', removalAllowed: false },
  { path: 'gamma.txt', kind: 'untracked', stage: 'unstaged', removalAllowed: false },
];

async function mountTree(selected: Set<string>) {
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
      selected={selected}
      expanded={expanded}
      onToggleExpand={noop}
      onSelectKeys={noop}
      onRowContextMenu={noop}
    />,
  );
  const tree = mounted.container.querySelector('[role="tree"]') as HTMLElement;
  assert.ok(tree, 'expected the tree container');
  const rowOf = (path: string): HTMLElement => {
    const checkbox = mounted.container.querySelector(`input[aria-label="${path}"]`);
    assert.ok(checkbox, `expected a checkbox for ${path}`);
    return checkbox.closest('[role="treeitem"]') as HTMLElement;
  };
  return { ...mounted, tree, rowOf };
}

async function pressArrow(tree: HTMLElement) {
  const React = await import('react');
  await React.act(async () => {
    tree.dispatchEvent(new fx.nativeWindow.KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
  });
  await fx.flush();
}

test('a selected row is not the keyboard focus; focusing a different row leaves selection alone', async () => {
  const tree = await mountTree(new Set(['staged:alpha.txt']));
  try {
    const alpha = tree.rowOf('alpha.txt');
    assert.equal(alpha.classList.contains('is-selected'), true);
    assert.equal(alpha.classList.contains('is-active'), false, 'selection must not imply focus');
    assert.equal(alpha.getAttribute('aria-selected'), 'true');

    // Walk the roving focus until it lands on beta (a non-selected row).
    for (let i = 0; i < 12; i += 1) {
      if (tree.rowOf('beta.txt').classList.contains('is-active')) break;
      await pressArrow(tree.tree);
    }
    const beta = tree.rowOf('beta.txt');
    assert.equal(beta.classList.contains('is-active'), true, 'arrow key moved the focus to beta');
    assert.equal(beta.classList.contains('is-selected'), false);
    assert.equal(beta.getAttribute('aria-selected'), 'false');
    assert.equal(alpha.classList.contains('is-selected'), true, 'the selection did not move');
    assert.equal(alpha.classList.contains('is-active'), false);
  } finally {
    tree.unmount();
  }
});

test('a row that is selected and focused carries both classes at once', async () => {
  const tree = await mountTree(new Set(['staged:alpha.txt']));
  try {
    for (let i = 0; i < 12; i += 1) {
      if (tree.rowOf('alpha.txt').classList.contains('is-active')) break;
      await pressArrow(tree.tree);
    }
    const alpha = tree.rowOf('alpha.txt');
    assert.equal(alpha.classList.contains('is-active'), true);
    assert.equal(alpha.classList.contains('is-selected'), true);
    assert.equal(alpha.getAttribute('aria-selected'), 'true');
  } finally {
    tree.unmount();
  }
});

test('without a selection, an arrow-key focused row is focus only', async () => {
  const tree = await mountTree(new Set());
  try {
    await pressArrow(tree.tree);
    const active = tree.container.querySelector('.ag-change-row.is-active') as HTMLElement | null;
    assert.ok(active, 'expected an active row after ArrowDown');
    assert.equal(active.classList.contains('is-selected'), false);
    assert.equal(tree.container.querySelectorAll('.ag-change-row.is-selected').length, 0);
  } finally {
    tree.unmount();
  }
});
