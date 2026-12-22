/**
 * DOM behaviour suite: staging dispatch from the commit panel.
 *
 * What this proves that the existing source-regex pins cannot: that a real
 * contextmenu event on a real rendered file row ends up calling the real
 * `api.repoStage` with the exact `{repoId, paths, stage, requestId}` object the
 * Rust router will receive — and that the post-action store state (selection
 * cleared, snapshot replaced) is what the component actually leaves behind.
 *
 * Queries are accessible-first: rows are located through the checkbox the app
 * already labels with `aria-label={path}`, menu items through
 * role=menuitem + the catalog string. No data-testid was added.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import * as fx from '../../../__tests__/domFixture';

async function fileRow(container: HTMLElement, path: string): Promise<HTMLElement> {
  // The row checkbox is the accessible handle the component itself ships:
  // ChangeTree.tsx renders `<Checkbox aria-label={node.path}>`.
  const checkbox = container.querySelector(`input[aria-label="${path}"]`);
  assert.ok(checkbox, `expected a checkbox labelled ${path}`);
  const row = checkbox.closest('[role="treeitem"]');
  assert.ok(row, `expected a treeitem row for ${path}`);
  return row as HTMLElement;
}

test('right-click seeds the selection with the clicked row before the menu acts', async () => {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  a.contextMenu.closeMenu();
  const mounted = await fx.mountUi(<a.commitPanel.CommitPanel />);
  try {
    assert.deepEqual(a.appStore.useAppStore.getState().selection[fx.TEST_REPO_ID], []);
    await fx.contextMenuClick(await fileRow(mounted.container, 'a.txt'));
    // buildFileContextMenu's documented side effect: an unselected row becomes
    // the selection so every menu verb acts on it.
    assert.deepEqual(a.appStore.useAppStore.getState().selection[fx.TEST_REPO_ID], ['unstaged:a.txt']);
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('Stage dispatches repo_stage {repoId, paths, stage:true} and clears the selection afterwards', async () => {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  a.contextMenu.closeMenu();
  const mounted = await fx.mountUi(<a.commitPanel.CommitPanel />);
  try {
    const ctx = a.locales.context.context_en;
    await fx.contextMenuClick(await fileRow(mounted.container, 'a.txt'));
    await fx.click(fx.queryOne('menuitem', { name: ctx.stage }));
    await fx.flush();

    const stage = fx.lastInvocation('repo_stage');
    assert.ok(stage, 'expected a repo_stage invoke');
    const { requestId, ...rest } = stage.args as Record<string, unknown>;
    assert.deepEqual(rest, { repoId: fx.TEST_REPO_ID, paths: ['a.txt'], stage: true });
    assert.match(String(requestId), /^main-\d+$/);

    // toggleStage → applySnapshotResult: selection is emptied and the tab
    // carries the reply snapshot (the bridge bumps `generation` per reply).
    assert.deepEqual(a.appStore.useAppStore.getState().selection[fx.TEST_REPO_ID], []);
    const repo = a.appStore.selectActiveRepo(a.appStore.useAppStore.getState());
    assert.ok(repo && repo.kind === 'open' && repo.snapshot);
    if (repo.kind === 'open' && repo.snapshot) {
      assert.ok(repo.snapshot.generation > 1, 'expected the replied snapshot to replace the seeded one');
    }
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('a staged row offers Unstage and dispatches repo_stage with stage:false', async () => {
  await fx.seedState({
    changes: [
      {
        path: 'a.txt', kind: 'modified', stage: 'staged',
        additions: 1, deletions: 0, removalAllowed: false,
      },
    ],
  });
  fx.resetInvocations();
  const a = await fx.app();
  a.contextMenu.closeMenu();
  const mounted = await fx.mountUi(<a.commitPanel.CommitPanel />);
  try {
    const ctx = a.locales.context.context_en;
    await fx.contextMenuClick(await fileRow(mounted.container, 'a.txt'));
    await fx.click(fx.queryOne('menuitem', { name: ctx.unstage }));
    await fx.flush();

    const stage = fx.lastInvocation('repo_stage');
    assert.ok(stage, 'expected a repo_stage invoke');
    const { requestId, ...rest } = stage.args as Record<string, unknown>;
    assert.deepEqual(rest, { repoId: fx.TEST_REPO_ID, paths: ['a.txt'], stage: false });
    assert.match(String(requestId), /^main-\d+$/);
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('ticking the row checkbox selects the row without any command dispatch', async () => {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  const mounted = await fx.mountUi(<a.commitPanel.CommitPanel />);
  try {
    const checkbox = mounted.container.querySelector<HTMLInputElement>('input[aria-label="b.txt"]');
    assert.ok(checkbox);
    await fx.click(checkbox);
    assert.deepEqual(a.appStore.useAppStore.getState().selection[fx.TEST_REPO_ID], ['unstaged:b.txt']);
    assert.deepEqual(fx.getInvocations().filter((r) => r.command === 'repo_stage'), []);
  } finally {
    mounted.unmount();
  }
});
