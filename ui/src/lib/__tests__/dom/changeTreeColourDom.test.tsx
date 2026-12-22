/**
 * DOM behaviour suite: the COMMIT tree colours file NAMES by git status (DESIGN.md D231).
 *
 * The detail tree got this treatment one round earlier (D230, pinned in
 * `components/log/__tests__/dom/detailTreeDom.test.tsx`); this suite pins the
 * commit-panel half — the tree the user stages from, which is the surface the
 * IDEA screenshot actually showed. What fails if this suite is deleted:
 * 1. A file row's NAME element (not the row, not the badge) loses its status
 *    class — the app.css group then colours nothing and the tree is grey again;
 * 2. A rename colours the SOURCE too: the old path names a file that is gone
 *    and must stay recessive (secondary), only the destination wears the status;
 * 3. Directory rows start inheriting a status from their subtree — a directory
 *    has no git state of its own, and IDEA does not paint them either;
 * 4. The static half: the shared rule group in `styles/app.css` still lists the
 *    commit-tree selectors (`.ag-row-name` / `.ag-change-rename-new`) and each
 *    status reads the SAME token as the detail tree — two trees, one fact,
 *    one colour per status.
 *
 * The tree is mounted directly (ChangeTree is a pure component over
 * `ChangeSection[]`), fed by the REAL `buildChangeSections` so the classes land
 * on the nodes the app actually renders, with every node expanded through the
 * exported `allNodeIds`.
 */
import * as fx from '../../../__tests__/domFixture';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import assert from 'node:assert/strict';

type ChangeDto = import('../../../api/types').ChangeDto;

const CHANGES: ChangeDto[] = [
  { path: 'ui/src/App.tsx', kind: 'modified', stage: 'staged', removalAllowed: false },
  { path: 'ui/src/lib/changeTree.ts', kind: 'added', stage: 'staged', removalAllowed: false },
  { path: 'docs/guide.md', kind: 'deleted', stage: 'staged', removalAllowed: false },
  {
    path: 'docs/new/guide2.md',
    kind: 'renamed',
    stage: 'staged',
    removalAllowed: false,
    oldPath: 'docs/new/old-guide.md',
  },
  { path: 'src/utils/x.ts', kind: 'type_changed', stage: 'staged', removalAllowed: false },
  {
    path: 'merge.txt',
    kind: 'conflict',
    stage: 'staged',
    removalAllowed: false,
    conflict: 'both_modified',
  },
  { path: 'notes.txt', kind: 'untracked', stage: 'unstaged', removalAllowed: false },
];

interface Tree {
  container: HTMLElement;
  unmount(): void;
  /** The checkbox ChangeTree labels with `aria-label={node.path}` -> its row. */
  row(path: string): HTMLElement;
}

async function mountTree(): Promise<Tree> {
  await fx.seedState();
  // fx.app() must resolve before the dynamic imports below — it installs jsdom.
  await fx.app();
  // Dynamic imports only after fx.app() — the fixture installs jsdom first.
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
  const row = (p: string): HTMLElement => {
    const checkbox = mounted.container.querySelector(`input[aria-label="${p}"]`);
    assert.ok(checkbox, `expected a checkbox labelled ${p}`);
    const r = checkbox.closest('[role="treeitem"]');
    assert.ok(r, `expected a treeitem row for ${p}`);
    return r as HTMLElement;
  };
  return { ...mounted, row };
}

/** The name element a status class may ride: plain span or rename destination. */
function nameEl(row: HTMLElement): HTMLElement | null {
  return row.querySelector<HTMLElement>('.ag-row-name, .ag-change-rename-new');
}

test('every file name in the commit tree carries its own status class', async () => {
  const tree = await mountTree();
  try {
    const classes = (p: string) => [...nameEl(tree.row(p))!.classList];
    // Untracked borrows the added colour (badge letter U separates them) —
    // the same adjudication as the detail tree, one mapping for both trees.
    assert.deepEqual(classes('ui/src/App.tsx'), ['ag-row-name', 'is-modified']);
    assert.deepEqual(classes('ui/src/lib/changeTree.ts'), ['ag-row-name', 'is-added']);
    assert.deepEqual(classes('docs/guide.md'), ['ag-row-name', 'is-deleted']);
    assert.deepEqual(classes('src/utils/x.ts'), ['ag-row-name', 'is-type-changed']);
    assert.deepEqual(classes('merge.txt'), ['ag-row-name', 'is-conflict']);
    assert.deepEqual(classes('notes.txt'), ['ag-row-name', 'is-added']);
    // A rename colours the DESTINATION only; the source keeps no status class.
    const renamedRow = tree.row('docs/new/guide2.md');
    const dest = nameEl(renamedRow);
    assert.equal(dest?.textContent, 'guide2.md');
    assert.deepEqual([...dest!.classList], ['ag-change-rename-new', 'is-renamed']);
    const source = renamedRow.querySelector('.ag-change-rename-old');
    assert.equal([...source!.classList].some((c) => c.startsWith('is-')), false,
      'the rename source must stay recessive');
  } finally {
    tree.unmount();
  }
});

test('directory rows carry no status class — the state belongs to the files', async () => {
  const tree = await mountTree();
  try {
    const dirs = [...tree.container.querySelectorAll('.ag-change-row.is-dir .ag-row-name')];
    assert.ok(dirs.length >= 2, 'expected directory rows in this fixture');
    for (const dir of dirs) {
      assert.equal([...dir.classList].some((c) => c.startsWith('is-')), false,
        'directory ' + dir.textContent + ' took a status class');
    }
    // Ignored rows render their own variant; pin that its name span is the
    // static string (no template) so it structurally cannot gain a status.
    const src = fs.readFileSync(
      path.resolve(import.meta.dirname, '../../../components/commit/ChangeTree.tsx'),
      'utf8',
    );
    assert.match(src, /is-file is-ignored[\s\S]*?<span className="ag-row-name">/);
  } finally {
    tree.unmount();
  }
});

test('app.css colours the commit-tree names with the SAME tokens as the detail tree', () => {
  const css = fs.readFileSync(
    path.resolve(import.meta.dirname, '../../../styles/app.css'),
    'utf8',
  );
  // The rules list both trees as one comma group, so the body starts at the
  // first brace AFTER the selector, wherever in the group it sits.
  const rule = (selector: string): string => {
    const at = css.indexOf(selector);
    assert.ok(at >= 0, 'no rule for ' + selector);
    const open = css.indexOf('{', at);
    return css.slice(open, css.indexOf('}', open));
  };
  // Every commit-tree selector exists and reads the role token, not a hue.
  assert.match(rule('.ag-row-name.is-added'), /--ag-status-added-text/);
  assert.match(rule('.ag-row-name.is-modified'), /--ag-status-modified/);
  assert.match(rule('.ag-row-name.is-deleted'), /--ag-text-secondary/);
  assert.match(rule('.ag-row-name.is-deleted'), /line-through/);
  assert.match(rule('.ag-row-name.is-conflict'), /--ag-status-conflict-text/);
  assert.match(rule('.ag-change-rename-new.is-added'), /--ag-status-added-text/);
  assert.match(rule('.ag-change-rename-new.is-modified'), /--ag-status-modified/);
  assert.match(rule('.ag-change-rename-new.is-conflict'), /--ag-status-conflict-text/);
  // Deleted must NOT eat the sub-AA red, in either tree (D230 adjudication).
  assert.doesNotMatch(rule('.ag-row-name.is-deleted'), /--ag-status-deleted/);
  // The selected-row emphasis is font-weight only — colour stays the status's
  // (the row background does the selection job; a repaint here would mute the
  // status colour exactly on the rows the user is about to commit).
  assert.doesNotMatch(rule('.ag-change-row.is-selected .ag-row-name'), /color:/,
    'selected emphasis must not repaint the name');
});
