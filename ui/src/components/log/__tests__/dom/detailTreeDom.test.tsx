/**
 * DOM behaviour suite: the commit-details changed-file TREE (DESIGN.md D222).
 *
 * What this pins, row by row:
 * 1. The flat `changedFiles` list renders as a hierarchy — every directory level
 *    kept (the detail tree deliberately does NOT compress single-child chains),
 *    directory rows carrying their recursive file count, file rows printing only
 *    their base name, indentation stepping with depth.
 * 2. A directory row's verb is fold/unfold: clicking it hides its own subtree and
 *    nothing else, and `aria-expanded` tracks the state.
 * 3. The toolbar pair (Expand all / Collapse all) drives every directory at once
 *    and is disabled when the commit has no directories at all.
 * 4. The keyboard contract rides the shared useListNav: Enter on a directory folds
 *    it, Enter on a file opens that file's commit diff tab.
 * 5. A renamed row prints base names in the body and keeps BOTH full paths in the
 *    tooltip (the title is the only full-path surface since D222).
 * 6. The file NAME wears the row's status class, so the stylesheet can colour it
 *    the way IDEA does (D230) — while the directory rows and the SOURCE half of a
 *    rename stay uncoloured. Plus the static side of the same decision: the rules
 *    exist in `styles/app.css`, deleted names take a strike instead of the sub-AA
 *    red, and the tree reads its own `--ag-detail-row-h` instead of the commit
 *    tree's own row height.
 *
 * The detail is seeded straight into logStore — the pane reads `detail` and
 * nothing else for the tree, and the fetch path belongs to selectCommit's own
 * suite. Opening a diff is asserted on diffStore state (openCommitDiff is a pure
 * store action; no IPC involved).
 */
import * as fx from '../../../../__tests__/domFixture';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import assert from 'node:assert/strict';
import * as React from 'react';
import { act } from 'react';

type CommitDetailDto = import('../../../../api/types').CommitDetailDto;

const DETAIL_ID = 'f0e1d2c3b4a5968778695a4b3c2d1e0f0e1d2c3b';

function detailWith(files: CommitDetailDto['changedFiles'], id = DETAIL_ID): CommitDetailDto {
  return {
    id,
    parents: ['a'.repeat(40)],
    authorName: 'Test Author',
    authorEmail: 'test@example.com',
    authorTime: 1734600000,
    committerName: 'Test Author',
    committerEmail: 'test@example.com',
    committerTime: 1734600000,
    message: 'tree fixture commit',
    refs: [],
    changedFiles: files,
  };
}

const FILES: CommitDetailDto['changedFiles'] = [
  { path: 'ui/src/App.tsx', kind: 'modified' },
  { path: 'ui/src/lib/changeTree.ts', kind: 'added' },
  { path: 'README.md', kind: 'modified' },
  { path: 'docs/guide.md', kind: 'deleted' },
  { path: 'docs/new/guide2.md', kind: 'renamed', oldPath: 'docs/new/old-guide.md' },
];

/**
 * Fully-expanded row order the trie guarantees: dirs before files at every level,
 * siblings name-ascending, root files after root dirs (changeTree.ts sortNodes).
 */
const FULL_ORDER = ['docs', 'new', 'guide2.md', 'guide.md', 'ui', 'src', 'lib', 'changeTree.ts', 'App.tsx', 'README.md'];

interface Pane {
  container: HTMLElement;
  unmount(): void;
  tree(): HTMLElement;
  rows(): HTMLElement[];
  /** The visible row NAMES, in document order — the flattened tree. */
  names(): string[];
}

async function mountDetail(files: CommitDetailDto['changedFiles'], id = DETAIL_ID): Promise<Pane> {
  await fx.seedState();
  const a = await fx.app();
  a.diffStore.useDiffStore.setState({ tabs: [], activeTabId: null });
  const log = await import('../../../../store/logStore');
  log.useLogStore.setState({ detail: detailWith(files, id), detailLoading: false, detailError: null });
  // Dynamic import only after fx.app() — the fixture installs jsdom first.
  const { CommitDetailsPane } = await import('../../CommitDetailsPane');
  const mounted = await fx.mountUi(React.createElement(CommitDetailsPane));
  const tree = () => fx.queryOne('tree', { within: mounted.container });
  const rows = () => fx.queryAll('treeitem', { within: tree() });
  const names = () =>
    rows().map((row) => (row.querySelector('.ag-row-name, .ag-detail-file-path, .ag-detail-file-rename-new')?.textContent ?? '').trim());
  return { ...mounted, tree, rows, names };
}

test('the changed files render as a directory tree with counts and base names', async () => {
  const pane = await mountDetail(FILES);
  try {
    assert.deepEqual(pane.names(), FULL_ORDER);
    const rows = pane.rows();
    // Directory rows announce themselves to AT: level, expanded state, file tally.
    const docs = rows[0];
    assert.equal(docs.getAttribute('aria-expanded'), 'true');
    assert.equal(docs.getAttribute('aria-level'), '1');
    assert.match(docs.textContent ?? '', /2 files/);
    assert.equal(rows[1].getAttribute('aria-level'), '2'); // docs/new
    // A deep file prints only its base name and steps with depth (D222 indent calc).
    const guide2 = rows[2];
    assert.equal(guide2.querySelector('.ag-detail-file-rename-new')?.textContent, 'guide2.md'); // renamed: the rename chip replaces the path span
    assert.equal(guide2.getAttribute('aria-level'), '3');
    // jsdom parses the calc() through cssstyle; assert the step term survived.
    assert.match(`${guide2.style.paddingLeft} ${guide2.getAttribute('style') ?? ''}`, /2 \* var\(--ag-tree-indent-step\)/);
    // The root file sits at level one — no directory above it.
    assert.equal(rows[9].getAttribute('aria-level'), '1');
    assert.match(pane.tree().getAttribute('aria-label') ?? '', /Changed files \(5\)/);
  } finally {
    pane.unmount();
  }
});

test('clicking a directory row folds its own subtree and nothing else', async () => {
  const pane = await mountDetail(FILES);
  try {
    await act(async () => {
      fx.fireClick(pane.rows()[0]);
    });
    // docs held new/guide2.md/guide.md — exactly those three leave the flattening.
    assert.deepEqual(pane.names(), ['docs', 'ui', 'src', 'lib', 'changeTree.ts', 'App.tsx', 'README.md']);
    assert.equal(pane.rows()[0].getAttribute('aria-expanded'), 'false');
    // Re-open: the subtree returns in full (expansion is a reading gesture, per-commit state).
    await act(async () => {
      fx.fireClick(pane.rows()[0]);
    });
    assert.deepEqual(pane.names(), FULL_ORDER);
  } finally {
    pane.unmount();
  }
});

test('the toolbar pair collapses and expands every directory at once', async () => {
  const pane = await mountDetail(FILES);
  try {
    const button = (label: string): HTMLButtonElement => {
      const found = pane.container.querySelector(`button[aria-label=\"${label}\"]`);
      assert.ok(found, `toolbar button ${label} is missing`);
      return found as HTMLButtonElement;
    };
    await act(async () => {
      fx.fireClick(button('Collapse all'));
    });
    // Collapsed: only the top level survives — both dirs (folded) and the root file.
    assert.deepEqual(pane.names(), ['docs', 'ui', 'README.md']);
    assert.equal(pane.rows()[0].getAttribute('aria-expanded'), 'false');
    await act(async () => {
      fx.fireClick(button('Expand all'));
    });
    assert.deepEqual(pane.names(), FULL_ORDER);
  } finally {
    pane.unmount();
  }
});

test('a commit with no directories disables the expand/collapse pair', async () => {
  const pane = await mountDetail([{ path: 'README.md', kind: 'modified' }]);
  try {
    assert.deepEqual(pane.names(), ['README.md']);
    for (const label of ['Expand all', 'Collapse all']) {
      const button = pane.container.querySelector(`button[aria-label=\"${label}\"]`) as HTMLButtonElement;
      assert.ok(button.disabled, `${label} must be disabled without directories`);
    }
  } finally {
    pane.unmount();
  }
});

test('Enter folds a highlighted directory and opens a highlighted file', async () => {
  const pane = await mountDetail(FILES);
  try {
    const tree = pane.tree();
    // Arrow keys walk the flattening; Enter takes the highlighted row's verb.
    await act(async () => {
      fx.fireKeyDown(tree, { key: 'ArrowDown' });
    });
    assert.equal(tree.querySelector('.ag-detail-file.is-active'), pane.rows()[0]);
    await act(async () => {
      fx.fireKeyDown(tree, { key: 'Enter' });
    });
    assert.equal(pane.rows().length, 7); // docs folded
    // From the folded docs row, six more steps land on the last row (README.md).
    for (let step = 0; step < 6; step += 1) {
      await act(async () => {
        fx.fireKeyDown(tree, { key: 'ArrowDown' });
      });
    }
    await act(async () => {
      fx.fireKeyDown(tree, { key: 'Enter' });
    });
    const a = await fx.app();
    const state = a.diffStore.useDiffStore.getState();
    assert.equal(state.tabs.length, 1);
    const tab = state.tabs[0] as { kind?: string; path?: string; commitId?: string; id?: string };
    assert.deepEqual([tab.kind, tab.path, tab.commitId], ['commit', 'README.md', DETAIL_ID]);
    assert.equal(state.activeTabId, tab.id);
    // The row whose diff is on screen announces it (aria-current) and marks itself open.
    const rows = pane.rows();
    const readmeRow = rows[rows.length - 1];
    assert.equal(readmeRow.getAttribute('aria-current'), 'true');
    assert.match(readmeRow.className, /is-open/);
  } finally {
    pane.unmount();
  }
});

test('a renamed row prints base names and keeps the full paths in the tooltip', async () => {
  const pane = await mountDetail(FILES);
  try {
    // docs/new/guide2.md is the renamed file — the third row of the full tree.
    const row = pane.rows()[2];
    assert.equal(row.querySelector('.ag-detail-file-rename-old')?.textContent, 'old-guide.md');
    assert.equal(row.querySelector('.ag-detail-file-rename-new')?.textContent, 'guide2.md');
    const title = row.getAttribute('title') ?? '';
    assert.match(title, /Renamed from docs\/new\/old-guide\.md/);
    assert.match(title, /docs\/new\/guide2\.md/);
    // A plain file row keeps the bare full path as its tooltip.
    assert.equal(pane.rows()[9].getAttribute('title'), 'README.md');
  } finally {
    pane.unmount();
  }
});


/* ------------------------------------------------------------------ D230 -- */

const NAMED: CommitDetailDto['changedFiles'] = [
  { path: 'ui/src/App.tsx', kind: 'modified' },
  { path: 'ui/src/lib/changeTree.ts', kind: 'added' },
  { path: 'docs/guide.md', kind: 'deleted' },
  { path: 'docs/new/guide2.md', kind: 'renamed', oldPath: 'docs/new/old-guide.md' },
  { path: 'docs/new/guide3.md', kind: 'type_changed' },
  { path: 'docs/new/guide4.md', kind: 'untracked' },
  { path: 'docs/new/guide5.md', kind: 'conflict' },
];

test('each file name carries its own status class, and nothing else does', async () => {
  const pane = await mountDetail(NAMED);
  try {
    // The NAME element — not the row, not the badge — is what the colour rules
    // target: the row background is a translucent wash, and only the glyphs need
    // to clear the text floor, so the pair worth measuring is name-on-wash.
    const nameEl = (row: HTMLElement) =>
      row.querySelector<HTMLElement>('.ag-detail-file-path, .ag-detail-file-rename-new');
    const classes = new Map<string, string[]>();
    for (const row of pane.rows()) {
      const el = nameEl(row);
      if (el) classes.set((el.textContent ?? '').trim(), [...el.classList]);
    }
    assert.deepEqual(classes.get('App.tsx'), ['ag-detail-file-path', 'is-modified']);
    assert.deepEqual(classes.get('changeTree.ts'), ['ag-detail-file-path', 'is-added']);
    assert.deepEqual(classes.get('guide.md'), ['ag-detail-file-path', 'is-deleted']);
    assert.deepEqual(classes.get('guide3.md'), ['ag-detail-file-path', 'is-type-changed']);
    // Untracked borrows the added colour on purpose — IDEA does the same, and the
    // badge letter (U vs A) is what separates them; a seventh hue for a state
    // nobody can name would cost a full palette adjudication.
    assert.deepEqual(classes.get('guide4.md'), ['ag-detail-file-path', 'is-added']);
    assert.deepEqual(classes.get('guide5.md'), ['ag-detail-file-path', 'is-conflict']);
    // A rename colours the DESTINATION only: the source names a path that is gone.
    const renamedRow = pane.rows().find((row) => row.querySelector('.ag-detail-file-rename'));
    assert.ok(renamedRow, 'the renamed row is missing');
    const renamed = nameEl(renamedRow);
    assert.equal(renamed?.textContent, 'guide2.md');
    assert.deepEqual([...renamed!.classList], ['ag-detail-file-rename-new', 'is-renamed']);
    const source = pane.container.querySelector('.ag-detail-file-rename-old')!;
    assert.equal([...source.classList].some((c) => c.startsWith('is-')), false, 'the rename source must stay recessive');
    // Directory rows carry no status: the state belongs to the files below them.
    const dirs = pane.container.querySelectorAll('.ag-row-name');
    assert.ok(dirs.length >= 2, 'expected directory rows in this fixture');
    for (const dir of dirs) {
      assert.equal([...dir.classList].some((c) => c.startsWith('is-')), false, 'directory ' + dir.textContent + ' took a status class');
    }
  } finally {
    pane.unmount();
  }
});

test('the colour rules and the 22px detail row live in the stylesheets (D230)', () => {
  const css = fs.readFileSync(path.resolve(import.meta.dirname, '../../../../styles/app.css'), 'utf8');
  const tokens = fs.readFileSync(path.resolve(import.meta.dirname, '../../../../theme/tokens.css'), 'utf8');
  // The rules list both name elements as a comma group, so the body starts at the
  // first brace AFTER the selector, wherever in the group it sits.
  const rule = (selector: string): string => {
    const at = css.indexOf(selector);
    assert.ok(at >= 0, 'no rule for ' + selector);
    const open = css.indexOf('{', at);
    return css.slice(open, css.indexOf('}', open));
  };
  // One colour per status, reading the SAME role token the badge already used.
  assert.match(rule('.ag-detail-file-path.is-added'), /color: var\(--ag-status-added-text\)/);
  assert.match(rule('.ag-detail-file-path.is-modified'), /color: var\(--ag-status-modified\)/);
  assert.match(rule('.ag-detail-file-path.is-conflict'), /color: var\(--ag-status-conflict-text\)/);
  // Deleted takes the second channel — the red that fails SC 1.4.3 as text (4.37
  // light / 3.44 dark, both registered in STD_SHORTFALL) stays off the glyphs.
  const deleted = rule('.ag-detail-file-path.is-deleted');
  assert.match(deleted, /color: var\(--ag-text-secondary\)/);
  assert.match(deleted, /text-decoration: line-through/);
  assert.equal(/var\(--ag-status-deleted\)/.test(deleted), false, 'deleted names must not take the sub-AA red');
  // The rename destination pairs with its own element (the two name spans never
  // share a rule body, so each is listed with every status).
  assert.match(rule('.ag-detail-file-rename-new.is-renamed'), /color: var\(--ag-status-modified\)/);
  // Density: the detail tree answers to its own metric; the commit tree keeps its
  // own (24px since D240), which its virtualizer measures in TS.
  assert.match(css, /\.ag-detail-file \{[^}]*height: var\(--ag-detail-row-h\);/s);
  assert.match(tokens, /--ag-detail-row-h: 22px;/);
  assert.match(tokens, /--ag-change-row-h: 24px;/);
});
