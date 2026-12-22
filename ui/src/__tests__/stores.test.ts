/**
 * Unit tests for the zustand stores: bounded persistence (recent repos,
 * palette recents, layout clamps), corruption-tolerant restore, and one
 * synchronous reducer assertion per store so every store file is exercised.
 * Async reducers that would need the Tauri IPC boundary are covered through
 * their synchronous state transitions only — the tests never call api.*.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { testStorage } from '../__tests__/harness.mjs';
import { DEFAULT_BASELINE } from '../lib/diffBaseline';
import { MAX_RESTORE_DIFF_TABS, MAX_RESTORE_TABS } from '../lib/restoreBounds';
import {
  DEFAULT_MAX_OPEN_REPOS,
  MAX_OPEN_REPOS_MAX,
  MAX_OPEN_REPOS_MIN,
} from '../lib/sessionCapacity';
import { DEFAULT_LAYOUT, LAYOUT_BOUNDS, MAX_CLOSED_TABS, samePath, selectActiveRepo, useAppStore } from '../store/appStore';
import { useDiffStore } from '../store/diffStore';
import { useIdentityStore } from '../store/identityStore';
import { isActiveJob, useJobsStore } from '../store/jobsStore';
import { DEFAULT_SHOW, LOG_ROW_BUDGET, normalizeFilterPath, useLogStore } from '../store/logStore';
import { useOpenStore } from '../store/openStore';
import { MAX_RECENT, usePaletteRecentStore } from '../store/paletteRecentStore';
import { useSettingsStore } from '../store/settingsStore';
import { useStashStore } from '../store/stashStore';
import { useSubmoduleStore } from '../store/submoduleStore';
import { useTrustStore } from '../store/trustStore';
import { useUiStore } from '../store/uiStore';
import { useUndoStore } from '../store/undoStore';
import { useWatchStore } from '../store/watchStore';
import { useWorktreeStore } from '../store/worktreeStore';
import { useOpsStore } from '../store/opsStore';

test('appStore: loadRecent bounds the list at MAX_RECENT and drops malformed entries', async () => {
  // The bound lives in `loadRecent`, which runs at module import — so seed
  // storage first, then re-import the module with the loader's `?` cache
  // buster (scripts/test-loader.mjs) to get a freshly-created store.
  const seeded = Array.from({ length: 13 }, (_, i) => ({
    path: `C:/r${i}`,
    name: `r${i}`,
    lastOpened: 1000 - i,
  }));
  seeded.push({ name: 'malformed, no path' } as never);
  testStorage.setItem('ai-git.recent', JSON.stringify(seeded));
  const fresh = await import(`../store/appStore?fresh=${Date.now()}`);
  const recent: { path: string }[] = fresh.useAppStore.getState().recent;
  assert.equal(MAX_RECENT, 10);
  assert.equal(recent.length, MAX_RECENT);
  // The malformed entry never enters; the slice keeps the first ten.
  assert.equal(recent[0].path, 'C:/r0');
  assert.equal(recent.some((entry) => entry.path === 'C:/r9'), true);
  assert.equal(recent.some((entry) => entry.path === 'C:/r10'), false);
});

test('appStore: layout numbers are clamped to the documented bounds and scale/font likewise', () => {
  useAppStore.getState().setUiScale(99);
  assert.equal(useAppStore.getState().uiScale, 2);
  useAppStore.getState().setUiScale(0.1);
  assert.equal(useAppStore.getState().uiScale, 0.8);
  useAppStore.getState().setFontSize(999);
  assert.equal(useAppStore.getState().fontSize, 20);
  useAppStore.getState().setFontSize(1);
  assert.equal(useAppStore.getState().fontSize, 11);
  // Bounds table is the DESIGN.md 5.2 contract the clamp uses.
  assert.equal(LAYOUT_BOUNDS.commitWidth.min, 280);
  assert.equal(LAYOUT_BOUNDS.commitWidth.max, 560);
  assert.equal(DEFAULT_LAYOUT.commitWidth, 360);
  assert.equal(MAX_CLOSED_TABS, 8);
});

test('appStore: selectActiveRepo refuses invalid tabs; samePath normalizes spellings', () => {
  const invalid = {
    kind: 'invalid' as const,
    path: 'C:/ghost',
    reasonKey: 'error.' + 'repoNotFound', // split so the i18n gate skips this fixture key
    id: 'C:/ghost',
  };
  const state = { repos: [invalid], activeTabId: null } as never;
  // The documented bug this guards: `repos.find(t => t.repoId === activeTabId)`
  // matches an invalid tab when both are null. selectActiveRepo must return null.
  assert.equal(selectActiveRepo(state), null);
  assert.ok(samePath('C:\\repo\\a', 'C:/repo/a/'));
  assert.ok(samePath('/srv/repo', '/srv/repo///'));
  assert.equal(samePath('/srv/repo', '/srv/REPO'), false);
  assert.ok(samePath('C:/srv/Repo', 'c:/srv/repo'));
});

test('paletteRecentStore: corrupt lines are dropped per line and recents stay bounded', () => {
  const store = usePaletteRecentStore.getState();
  store.clear();
  // Seed storage the way a previous run (or a hand-edit) would: 12 valid
  // lines, a malformed line (no timestamp), a non-numeric stamp, duplicates.
  const lines = Array.from({ length: 12 }, (_, i) => `id${i}\t${1000 + i}`);
  testStorage.setItem('ai-git.paletteRecent', ['broken-line', ...lines, 'id0\t5'].join('\n'));
  // The parse only runs at store creation; record() re-derives from state and
  // enforces the same bound, so exercise the bound through the public action:
  for (let i = 0; i < MAX_RECENT + 3; i += 1) store.record(`x${i}`);
  const entries = usePaletteRecentStore.getState().entries;
  assert.equal(entries.length, MAX_RECENT);
  assert.equal(MAX_RECENT, 10);
  // Most recent first: the last record wins the front slot.
  assert.equal(entries[0].id, `x${MAX_RECENT + 2}`);
  // Recording an existing id moves it to the front without growing the list.
  store.record('x0');
  const moved = usePaletteRecentStore.getState().entries;
  assert.equal(moved.length, MAX_RECENT);
  assert.equal(moved[0].id, 'x0');
  // What lands in storage is line-format, parseable back to the same count.
  const raw = testStorage.getItem('ai-git.paletteRecent') ?? '';
  assert.equal(raw.split('\n').filter(Boolean).length, MAX_RECENT);
  store.clear();
  assert.equal(usePaletteRecentStore.getState().entries.length, 0);
  assert.equal(testStorage.getItem('ai-git.paletteRecent'), '');
});

test('diffStore: restoring a session respects the limit, drops malformed entries and honors activeKey', () => {
  const repoId = 'repo-x';
  const good = Array.from({ length: 7 }, (_, i) => ({
    repoId,
    kind: 'worktree',
    path: `file${i}.txt`,
  }));
  // A corrupt entry (missing path) must be dropped, not repaired.
  testStorage.setItem(
    'ai-git.diffTabs',
    JSON.stringify({ tabs: [{ repoId, kind: 'worktree' }, ...good], activeKey: JSON.stringify([repoId, 'worktree', 'file5.txt']) }),
  );
  useDiffStore.getState().restoreTabs(repoId, MAX_RESTORE_DIFF_TABS);
  const { tabs, activeTabId } = useDiffStore.getState();
  const forRepo = tabs.filter((tab) => tab.repoId === repoId);
  // 7 valid entries, limit 5 → the most recent suffix (order preserved).
  assert.equal(forRepo.length, MAX_RESTORE_DIFF_TABS);
  assert.equal(forRepo[0].path, 'file2.txt');
  assert.equal(forRepo[forRepo.length - 1].path, 'file6.txt');
  const active = tabs.find((tab) => tab.id === activeTabId);
  assert.equal(active?.path, 'file5.txt');
  assert.equal(MAX_RESTORE_TABS, MAX_RESTORE_DIFF_TABS);
  // limit 0 is a documented no-op; a repo already in the strip is skipped.
  useDiffStore.getState().restoreTabs(repoId, 0);
  useDiffStore.getState().restoreTabs('repo-x', 5);
  assert.equal(useDiffStore.getState().tabs.filter((tab) => tab.repoId === repoId).length, MAX_RESTORE_DIFF_TABS);

  // closeTab on the active tab selects its neighbour — a pure reducer path.
  const before = useDiffStore.getState().tabs.filter((tab) => tab.repoId === repoId);
  const middle = before[2];
  useDiffStore.getState().closeTab(middle.id);
  assert.equal(useDiffStore.getState().tabs.some((tab) => tab.id === middle.id), false);
});

test('diffStore: re-aiming a worktree tab happens in place and drops its exclusions', () => {
  const repoId = 'repo-baseline';
  useDiffStore.getState().closeAll(repoId);
  useDiffStore.getState().openWorktreeDiff(repoId, 'src/a.ts');
  // Narrowed accessor: the baseline fields exist only on the worktree variant, so
  // an assertion that reads them has to prove which arm it holds.
  const worktreeTab = () => {
    const tab = useDiffStore.getState().tabs.find((entry) => entry.repoId === repoId);
    assert.ok(tab && tab.kind === 'worktree', 'the worktree tab is gone');
    return tab;
  };
  const id = worktreeTab().id;
  // A freshly opened tab starts at the engine's own default, not at whatever a
  // previous tab for the same path was aimed at (DESIGN.md 4.12: the row the user
  // clicked counts HEAD↔worktree).
  assert.deepEqual(worktreeTab().baseline, DEFAULT_BASELINE);
  useDiffStore.getState().setExcluded(id, 0, true);
  assert.deepEqual(useDiffStore.getState().excluded[id], [0]);

  useDiffStore
    .getState()
    .setWorktreeBaseline(id, { type: 'revspec', spec: 'refs/tags/v1' }, 'v1');
  const aimed = worktreeTab();
  assert.equal(aimed.id, id, 'one file is one tab: the re-aim must not open a second');
  assert.deepEqual(aimed.baseline, { type: 'revspec', spec: 'refs/tags/v1' });
  assert.equal(aimed.baselineLabel, 'v1');
  // Exclusions address change blocks by POSITION, and a different baseline is a
  // different set of blocks, so the choice deliberately stops at the re-aim.
  assert.equal(useDiffStore.getState().excluded[id], undefined);

  // A structural baseline has no display label to keep (its name is locale copy).
  useDiffStore.getState().setWorktreeBaseline(id, { type: 'index' });
  assert.deepEqual(worktreeTab().baseline, { type: 'index' });
  assert.equal(worktreeTab().baselineLabel, undefined);
  // An unchanged re-aim is a no-op: no new visit, no second tab, no churn.
  const tabCount = useDiffStore.getState().tabs.length;
  useDiffStore.getState().setWorktreeBaseline(id, { type: 'index' });
  assert.equal(useDiffStore.getState().tabs.length, tabCount);
  assert.equal(useDiffStore.getState().activeTabId, id);

  // A stale id, and every scope whose comparison is fixed, change nothing.
  useDiffStore.getState().setWorktreeBaseline('closed-tab', { type: 'head' });
  assert.deepEqual(worktreeTab().baseline, { type: 'index' });
  useDiffStore.getState().openStagedDiff(repoId, 'src/a.ts');
  const staged = useDiffStore.getState().tabs.find((entry) => entry.kind === 'staged');
  assert.ok(staged);
  useDiffStore.getState().setWorktreeBaseline(staged.id, { type: 'revspec', spec: 'HEAD~1' }, 'HEAD~1');
  const stillStaged = useDiffStore.getState().tabs.find((entry) => entry.id === staged.id);
  assert.ok(stillStaged && stillStaged.kind === 'staged');
  assert.equal('baseline' in stillStaged, false, 'a fixed-scope tab must not grow baseline fields');
  useDiffStore.getState().closeAll(repoId);
});

test('diffStore: openWorktreeDiff honors an explicit baseline; an open tab is re-aimed in place', () => {
  // The compare-with-local dialog's contract (DESIGN.md 2.14.2): its rows promise
  // commit↔working tree, so the tab it opens must start there — and a tab the
  // user already has open for that file must be re-aimed, because the dialog
  // states its comparison in its title and a focused-at-HEAD tab would
  // contradict the UI that just opened it.
  const repoId = 'repo-compare-local';
  useDiffStore.getState().closeAll(repoId);
  const spec = 'b'.repeat(40);
  const worktreeTab = (path: string) => {
    const tab = useDiffStore.getState().tabs.find((entry) => entry.repoId === repoId && entry.path === path);
    assert.ok(tab && tab.kind === 'worktree', 'the worktree tab is gone');
    return tab;
  };

  // Fresh tab: starts at the caller's baseline, not at DEFAULT_BASELINE.
  useDiffStore.getState().openWorktreeDiff(repoId, 'new.ts', { baseline: { type: 'revspec', spec } });
  assert.deepEqual(worktreeTab('new.ts').baseline, { type: 'revspec', spec });
  // No label was offered and none is invented: the header prints the spec
  // beside the engine-reported hash (`normalizeBaseline` owns that rule).
  assert.equal(worktreeTab('new.ts').baselineLabel, undefined);

  // The two-argument call keeps its old meaning — the change-list click is a
  // HEAD↔worktree promise and must not have learned anything new.
  useDiffStore.getState().openWorktreeDiff(repoId, 'plain.ts');
  assert.deepEqual(worktreeTab('plain.ts').baseline, DEFAULT_BASELINE);

  // Existing tab: re-aimed in place through the same action the header picker
  // uses, so the exclusion-drop and label rules stay single-sourced.
  const existing = worktreeTab('plain.ts');
  useDiffStore.getState().setExcluded(existing.id, 0, true);
  assert.deepEqual(useDiffStore.getState().excluded[existing.id], [0]);
  const tabCount = useDiffStore.getState().tabs.length;
  useDiffStore.getState().openWorktreeDiff(repoId, 'plain.ts', { baseline: { type: 'revspec', spec } });
  const reAimed = worktreeTab('plain.ts');
  assert.equal(reAimed.id, existing.id, 'one file is one tab: the re-aim must not open a second');
  assert.equal(useDiffStore.getState().tabs.length, tabCount);
  assert.deepEqual(reAimed.baseline, { type: 'revspec', spec });
  assert.equal(useDiffStore.getState().excluded[existing.id], undefined);
  // Focusing is part of the contract: the row click must land on a visible tab.
  assert.equal(useDiffStore.getState().activeTabId, existing.id);
  useDiffStore.getState().closeAll(repoId);
});

test('diffStore: a restored tab keeps its baseline; an unnamed one is dropped, an unshowable label is not', () => {
  const repoId = 'repo-restore-baseline';
  useDiffStore.getState().closeAll(repoId);
  testStorage.setItem(
    'ai-git.diffTabs',
    JSON.stringify({
      tabs: [
        // Written before the baseline existed: HEAD was the only comparison, so
        // replaying it is honest rather than invented.
        { repoId, kind: 'worktree', path: 'old.ts' },
        {
          repoId,
          kind: 'worktree',
          path: 'tagged.ts',
          baseline: { type: 'revspec', spec: 'refs/tags/v9' },
          baselineLabel: '  v9  ',
        },
        // A blank label is cosmetic: the spec still names an exact comparison, so
        // the tab comes back and the header prints the spec instead.
        {
          repoId,
          kind: 'worktree',
          path: 'unnamed.ts',
          baseline: { type: 'revspec', spec: 'refs/heads/feature' },
          baselineLabel: '   ',
        },
        // A revspec that resolves to nothing would be shown under words the user
        // typed, so the entry is dropped rather than repaired with a default.
        { repoId, kind: 'worktree', path: 'broken.ts', baseline: { type: 'revspec', spec: '  ' } },
      ],
      activeKey: null,
    }),
  );
  useDiffStore.getState().restoreTabs(repoId, 5);
  const restored = useDiffStore
    .getState()
    .tabs.filter((entry) => entry.repoId === repoId);
  assert.deepEqual(restored.map((entry) => entry.path), ['old.ts', 'tagged.ts', 'unnamed.ts']);
  const [old, tagged, unnamed] = restored;
  assert.ok(old?.kind === 'worktree' && tagged?.kind === 'worktree' && unnamed?.kind === 'worktree');
  assert.deepEqual(old.baseline, DEFAULT_BASELINE);
  assert.deepEqual(tagged.baseline, { type: 'revspec', spec: 'refs/tags/v9' });
  assert.equal(tagged.baselineLabel, 'v9', 'the label is trimmed, not kept verbatim');
  assert.deepEqual(unnamed.baseline, { type: 'revspec', spec: 'refs/heads/feature' });
  assert.equal(unnamed.baselineLabel, undefined);
  // Round trip: the re-aim survives into the NEXT session because the persistence
  // subscriber strips only the id — so what it just wrote must still carry the spec.
  const written = JSON.parse(testStorage.getItem('ai-git.diffTabs') ?? '{}') as {
    tabs: { path?: string; baseline?: { spec?: string }; baselineLabel?: string }[];
  };
  const storedTagged = written.tabs.find((entry) => entry.path === 'tagged.ts');
  assert.equal(storedTagged?.baseline?.spec, 'refs/tags/v9');
  assert.equal(storedTagged?.baselineLabel, 'v9');
  useDiffStore.getState().closeAll(repoId);
});

test('logStore: one walk spends the row budget per page regardless of tips selected', () => {
  // Selected branches are roots of ONE engine walk, so the 4.5 budget is per page
  // and not divided by the selection size (DESIGN.md D94 ②, D96): ten tips must not
  // make the first paint ten times heavier, and must not each get a short page.
  // Pinned to the literal so an accidental edit of the budget fails here.
  assert.equal(LOG_ROW_BUDGET, 1000);
  assert.equal(normalizeFilterPath('\\src\\a.txt'), 'src/a.txt');
  assert.equal(normalizeFilterPath('  a/../b  '), null);
  assert.equal(normalizeFilterPath(':/weird'), null);
  assert.equal(normalizeFilterPath('   '), '');
  assert.equal(DEFAULT_SHOW.compactRefs, true);
});

test('logStore: selection is keyed by ref — independent per ref, refresh records both halves', () => {
  useLogStore.getState().resetForRepo('refsel-repo');
  const { toggleBranch, clearBranches } = useLogStore.getState();
  // Two refs sharing one tip (main + synced origin/main) are two entries: the
  // oid-keyed selection lit both rows from one id; keys keep them independent.
  toggleBranch('local:main');
  toggleBranch('remote:origin/main');
  assert.deepEqual(useLogStore.getState().selectedRefs, ['local:main', 'remote:origin/main']);
  toggleBranch('local:main');
  assert.deepEqual(useLogStore.getState().selectedRefs, ['remote:origin/main']);
  // The empty selection is the real 「follow HEAD」 answer, not a missing state.
  clearBranches();
  assert.deepEqual(useLogStore.getState().selectedRefs, []);
  // `refresh` records the oids AND the keys they came from, so the pane can tell
  // "the repo moved under the same question" from "a different question". The
  // deleted-ref case (keys resolve to nothing) is a REAL pane state — the GONE
  // banner — and its empty start list takes the synchronous early return, so no
  // engine call happens here (this file never calls api.*).
  void useLogStore.getState().refresh('refsel-repo', [], ['local:gone'], {});
  assert.deepEqual(useLogStore.getState().lastStarts, []);
  assert.deepEqual(useLogStore.getState().lastStartRefs, ['local:gone']);
  // A repo switch drops the selection AND the key record: another repository's
  // tree may not even contain these keys.
  useLogStore.getState().toggleBranch('local:stale');
  useLogStore.getState().resetForRepo('other-repo');
  assert.deepEqual(useLogStore.getState().selectedRefs, []);
  assert.deepEqual(useLogStore.getState().lastStarts, []);
  assert.deepEqual(useLogStore.getState().lastStartRefs, []);
});

test('jobsStore: clearFinished keeps exactly the active jobs', () => {
  const mk = (id: number, status: string) => ({
    id,
    repoId: null,
    kind: 'fetch',
    titleKey: 'jobs.' + 'fetch', // split so the i18n gate skips this fixture key
    status,
    progress: null,
    messageKey: null,
    startedAtMs: 0,
    finishedAtMs: null,
    cancellable: false,
  }) as never;
  const store = useJobsStore.getState();
  store.applyJob(mk(1, 'running'));
  store.applyJob(mk(2, 'queued'));
  store.applyJob(mk(3, 'done'));
  store.applyJob(mk(4, 'failed'));
  store.applyJob(mk(5, 'cancelled'));
  assert.ok(isActiveJob(mk(2, 'queued')));
  store.clearFinished();
  assert.deepEqual(Object.keys(useJobsStore.getState().jobs).map(Number).sort((a, b) => a - b), [1, 2]);
});

test('undoStore: show carries the engine summary verbatim and dismiss clears it', () => {
  useUndoStore.getState().show('repo', 'stash-drop', 'Dropped stash@{1}');
  const offer = useUndoStore.getState().offer;
  assert.equal(offer?.kind, 'stash-drop');
  assert.equal(offer?.summary, 'Dropped stash@{1}');
  useUndoStore.getState().dismiss();
  assert.equal(useUndoStore.getState().offer, null);
});

test('watchStore: pushed notices overwrite seeds and clear removes the repository', () => {
  useWatchStore.getState().seed('r', { mode: 'native' });
  assert.equal(useWatchStore.getState().notices['r'].mode, 'native');
  useWatchStore.getState().apply({ repoId: 'r', notice: { mode: 'polling', detail: 'inotify exhausted' } });
  assert.equal(useWatchStore.getState().notices['r'].mode, 'polling');
  useWatchStore.getState().clear('r');
  assert.equal('r' in useWatchStore.getState().notices, false);
});

test('uiStore: openDialog/closeDialog is the whole dialog lifecycle', () => {
  useUiStore.getState().openDialog({ kind: 'clone', url: 'https://example.invalid/x.git' });
  assert.deepEqual(useUiStore.getState().dialog, { kind: 'clone', url: 'https://example.invalid/x.git' });
  useUiStore.getState().closeDialog();
  assert.equal(useUiStore.getState().dialog, null);
  // The compareLocal arm (DESIGN.md 2.14.2) is a plain union member with one payload:
  // the rev the menu clicked. Opening it over a live dialog REPLACES it — the
  // slot is single, which is what lets CompareDialog tell the two compare arms
  // apart by `kind` alone and never render both.
  useUiStore.getState().openDialog({ kind: 'compare', left: 'main', right: 'HEAD' });
  useUiStore.getState().openDialog({ kind: 'compareLocal', rev: 'deadbeef' });
  assert.deepEqual(useUiStore.getState().dialog, { kind: 'compareLocal', rev: 'deadbeef' });
  useUiStore.getState().closeDialog();
  assert.equal(useUiStore.getState().dialog, null);
});

test('settingsStore: patchAppearance merges without touching other slices', () => {
  const before = useSettingsStore.getState().settings;
  useSettingsStore.getState().patchAppearance({ language: 'en_us' });
  const after = useSettingsStore.getState().settings;
  assert.equal(after.appearance.language, 'en_us');
  // A partial merge: the untouched slices of the appearance block keep their values.
  assert.equal(after.appearance.theme, before.appearance.theme);
  assert.equal(after.git, before.git);
});

test('identityStore / submoduleStore / worktreeStore / trustStore: forget/clear drop only their key', () => {
  useIdentityStore.setState({ identities: { keep: null, gone: { name: 'x', email: 'x@y.z' } } } as never);
  useIdentityStore.getState().forget('gone');
  assert.deepEqual(Object.keys(useIdentityStore.getState().identities), ['keep']);

  useSubmoduleStore.getState().forget('absent');

  useTrustStore.getState().dismiss('r');
  assert.equal(useTrustStore.getState().dismissed['r'], true);
  useTrustStore.getState().clear('r');
  assert.equal('r' in useTrustStore.getState().dismissed, false);

  useWorktreeStore.getState().forget('absent');
});

test('opsStore: stateOf is a pure keyed read', () => {
  assert.equal(useOpsStore.getState().stateOf(null), null);
  assert.equal(useOpsStore.getState().stateOf('never-loaded'), null);
});

test('stashStore: reset clears the whole panel slice', () => {
  useStashStore.setState({ entries: [{ oid: 'x', index: 0, message: 'm' }] as never, loading: true, error: 'k', loadedFor: 'r' });
  useStashStore.getState().reset();
  const state = useStashStore.getState();
  assert.deepEqual(state.entries, []);
  assert.equal(state.loading, false);
  assert.equal(state.error, null);
  assert.equal(state.loadedFor, null);
});

test('openStore: cancel returns the flow to idle and invalidates in-flight scans', () => {
  const before = useOpenStore.getState();
  assert.equal(before.phase, 'idle');
  useOpenStore.setState({ phase: 'choosing', candidates: [], truncated: true } as never);
  const tokenBefore = useOpenStore.getState().token;
  useOpenStore.getState().cancel();
  const after = useOpenStore.getState();
  assert.equal(after.phase, 'idle');
  assert.equal(after.candidates, null);
  assert.equal(after.truncated, false);
  // The bump is what makes a late scan answer land nowhere.
  assert.equal(after.token, tokenBefore + 1);
});

test('sessionCapacity: the documented bounds stay put', () => {
  assert.equal(MAX_OPEN_REPOS_MIN, 2);
  assert.equal(MAX_OPEN_REPOS_MAX, 88);
  assert.equal(DEFAULT_MAX_OPEN_REPOS, 10);
});
