import test from 'node:test';
import assert from 'node:assert/strict';

import { activeCommitDiffPath } from '../activeDiff';
import type { DiffTab } from '../../store/diffStore';

const REPO = 'repo-a';
const COMMIT = 'c0ffee';

/** A commit-scope tab, the only kind the details pane may highlight. */
function commitTab(id: string, path: string, repoId = REPO, commitId = COMMIT): DiffTab {
  return { id, repoId, kind: 'commit', path, commitId };
}

function worktreeTab(id: string, path: string, repoId = REPO): DiffTab {
  return { id, repoId, kind: 'worktree', path, baseline: { type: 'head' } };
}

function stagedTab(id: string, path: string, repoId = REPO): DiffTab {
  return { id, repoId, kind: 'staged', path };
}

test('the active commit tab reports its own path', () => {
  const tabs = [commitTab('t1', 'src/b.ts'), commitTab('t2', 'src/a.ts')];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 't2', repoId: REPO, commitId: COMMIT }), 'src/a.ts');
});

test('no active tab means nothing is highlighted', () => {
  const tabs = [commitTab('t1', 'src/a.ts')];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: null, repoId: REPO, commitId: COMMIT }), null);
});

test('an active id that names no open tab is not a match', () => {
  const tabs = [commitTab('t1', 'src/a.ts')];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 'gone', repoId: REPO, commitId: COMMIT }), null);
});

test('a worktree tab is never "this commit\'s file"', () => {
  const tabs = [worktreeTab('t1', 'src/a.ts')];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 't1', repoId: REPO, commitId: COMMIT }), null);
});

test('a staged tab is never "this commit\'s file"', () => {
  const tabs = [stagedTab('t1', 'src/a.ts')];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 't1', repoId: REPO, commitId: COMMIT }), null);
});

test('the same path and commit in another repository does not match', () => {
  // Content-addressed hashes can exist in two clones, so the repo half matters
  // even when the commit id and path agree.
  const tabs = [commitTab('t1', 'src/a.ts', 'repo-b')];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 't1', repoId: REPO, commitId: COMMIT }), null);
});

test('another commit of the same repository does not match', () => {
  const tabs = [commitTab('t1', 'src/a.ts', REPO, 'deadbee')];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 't1', repoId: REPO, commitId: COMMIT }), null);
});

test('with several tabs open only the active one counts', () => {
  // The first tab is the same path on another commit, the third the same path in
  // another repo: neither may win just because it shares a path with the active tab.
  const tabs = [
    commitTab('t1', 'src/a.ts', REPO, 'deadbee'),
    commitTab('t2', 'src/b.ts'),
    commitTab('t3', 'src/a.ts', 'repo-b'),
    commitTab('t4', 'src/a.ts'),
  ];
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 't4', repoId: REPO, commitId: COMMIT }), 'src/a.ts');
  assert.equal(activeCommitDiffPath({ tabs, activeTabId: 't2', repoId: REPO, commitId: COMMIT }), 'src/b.ts');
});
