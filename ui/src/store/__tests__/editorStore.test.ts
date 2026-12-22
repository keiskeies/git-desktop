/**
 * The tracking contract of editorStore (DESIGN.md 2.3 row ⑨): which diff tabs
 * hold an open inline editor and which of them hold unsaved text.
 *
 * The silent-failure classes this file exists to catch are the ones the store's
 * doc comment calls out, because every one of them makes a *later* surface lie:
 * a re-click of the pencil (or a plain re-render) clearing a dirty flag the user
 * has earned — a close that then discards text without asking; an entry surviving
 * its tab — a stale dirty record that makes the *next* holder of that id, or a
 * repository close, prompt about a file nobody can see; a strip prompt naming
 * files in an order that contradicts the strip; a path compared with two
 * spellings treated as two files, or the engine-canonical spelling silently
 * rewritten on the way to a save; a transition that allocates a fresh `editors`
 * reference when nothing changed, thrashing every zustand subscriber downstream.
 *
 * Store transitions only, against the real diffStore/appStore singletons — no
 * React rendering, no dialogs (the store deliberately owns neither). The store
 * and both cleanup subscriptions are module singletons, so every test resets the
 * three stores through `resetAll()` first and the module is imported exactly
 * ONCE: a `?fresh=1` re-import would stack a second pair of subscriptions on the
 * shared diffStore/appStore and cross-contaminate later cases, which explicit
 * state resets do not.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { CloseTargetTab } from '../../lib/editGuard';
import { emptyNav } from '../../lib/diffNav';
import { useAppStore } from '../appStore';
import { useDiffStore } from '../diffStore';
import {
  dirtyTabs,
  editorForPath,
  editorOf,
  hasDirtyEditor,
  isEditorDirty,
  openEditorTabIds,
  pathKeyOf,
  useEditorStore,
} from '../editorStore';

const REPO_A = 'C:/repo/alpha';
const REPO_B = 'C:/repo/beta';
// One file, two Windows spellings (editorStore `pathKeyOf`): backslash + mixed
// case versus the engine's forward-slash lowercase. One file, not two.
const PATH_WINDOWS = 'dir\\File.TXT';
const PATH_CANONICAL = 'dir/file.txt';

/**
 * Return the three module singletons to a blank slate. Ordering matters: the
 * editorStore cleanups fire synchronously inside these `setState` calls (each
 * passes a fresh array, so the reference checks trip), and whatever they drop is
 * irrelevant because the editor record is emptied last.
 */
function resetAll(): void {
  useDiffStore.setState({ tabs: [], activeTabId: null, nav: emptyNav() });
  useAppStore.setState({ repos: [] });
  useEditorStore.getState().reset();
}

/** Register `repoId` as a live engine session in the real appStore. */
function liveRepo(repoId: string): void {
  useAppStore.setState((state) => ({
    repos: [
      ...state.repos,
      {
        kind: 'open',
        repoId,
        root: repoId,
        path: repoId,
        name: repoId,
        loading: false,
        error: null,
        snapshot: null,
      },
    ],
  }));
}

/** Open a real worktree tab through the real diff lane and return its id. */
function openTab(repoId: string, path: string): string {
  useDiffStore.getState().openWorktreeDiff(repoId, path);
  const tab = useDiffStore.getState().tabs.find((t) => t.repoId === repoId && t.path === path);
  assert.ok(tab, `openWorktreeDiff did not produce a tab for ${repoId}/${path}`);
  return tab.id;
}

test('open: a re-click of the pencil on a dirty, saving tab changes nothing at all', () => {
  // A re-render re-runs open() with the same arguments; if that ever re-created
  // the entry, the dirty flag the user has earned would flip false and the next
  // close lane would discard their text without asking.
  resetAll();
  liveRepo(REPO_A);
  const tabId = openTab(REPO_A, PATH_CANONICAL);
  const store = useEditorStore.getState();
  store.open(tabId, REPO_A, PATH_CANONICAL);
  store.setDirty(tabId, true);
  store.setSaving(tabId, true);
  const before = useEditorStore.getState().editors;
  useEditorStore.getState().open(tabId, REPO_A, PATH_CANONICAL);
  const after = useEditorStore.getState().editors;
  // Same record reference: the early return ran, not a rewrite.
  assert.equal(Object.is(after, before), true);
  assert.equal(Object.keys(after).length, 1);
  assert.equal(after[tabId].dirty, true);
  assert.equal(after[tabId].saving, true);
});

test('open: an existing entry whose repoId/path changed is updated in place, flags kept', () => {
  // The only legit way to reach this branch is close+re-open under a stable id
  // (diffStore `identityOf`), and the entry is kept rather than rebuilt so a
  // dirty panel is never reset by the identity refresh.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const tabId = openTab(REPO_A, 'a.txt');
  useEditorStore.getState().open(tabId, REPO_A, 'a.txt');
  useEditorStore.getState().setDirty(tabId, true);
  useEditorStore.getState().setSaving(tabId, true);
  useEditorStore.getState().open(tabId, REPO_B, PATH_WINDOWS);
  const editors = useEditorStore.getState().editors;
  assert.deepEqual(Object.keys(editors), [tabId]);
  const entry = editors[tabId];
  assert.equal(entry.tabId, tabId);
  assert.equal(entry.repoId, REPO_B);
  // Display path is the caller's spelling verbatim; pathKey is the comparison form.
  assert.equal(entry.path, PATH_WINDOWS);
  assert.equal(entry.pathKey, PATH_CANONICAL);
  assert.equal(entry.dirty, true);
  assert.equal(entry.saving, true);
});

test('pathKeyOf: separators and case fold to the engine spelling; entry.path keeps the caller spelling', () => {
  assert.equal(pathKeyOf(PATH_WINDOWS), pathKeyOf(PATH_CANONICAL));
  assert.equal(pathKeyOf(PATH_WINDOWS), PATH_CANONICAL);
  resetAll();
  liveRepo(REPO_A);
  const tabId = openTab(REPO_A, PATH_WINDOWS);
  useEditorStore.getState().open(tabId, REPO_A, PATH_WINDOWS);
  const entry = editorOf(tabId);
  assert.ok(entry);
  // The save call and the prompt sentence both name the file from `path`: the
  // engine's canonical spelling must survive untouched.
  assert.equal(entry.path, PATH_WINDOWS);
  assert.equal(entry.pathKey, PATH_CANONICAL);
});

test('editorForPath: matches across spellings, never across repositories', () => {
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const tabId = openTab(REPO_A, PATH_WINDOWS);
  useEditorStore.getState().open(tabId, REPO_A, PATH_WINDOWS);
  assert.equal(editorForPath(REPO_A, PATH_CANONICAL)?.tabId, tabId);
  assert.equal(editorForPath(REPO_A, PATH_WINDOWS)?.tabId, tabId);
  // Same file spelling, different repository: two different files.
  assert.equal(editorForPath(REPO_B, PATH_CANONICAL), null);
  assert.equal(editorForPath(REPO_A, 'dir/other.txt'), null);
});

test('dirtyTabs: strip order decides the order, not the record insertion order', () => {
  // The discard prompt names files in the order the user sees them, so the tabs
  // list is the spec. Editors are inserted in the OPPOSITE order here: a sort
  // bug or an Object.keys leak would show up as [betaTab, alphaTab].
  resetAll();
  liveRepo(REPO_A);
  const alphaTab = openTab(REPO_A, 'a.txt');
  const betaTab = openTab(REPO_A, 'b.txt');
  assert.deepEqual(
    useDiffStore.getState().tabs.map((t) => t.id),
    [alphaTab, betaTab],
  );
  useEditorStore.getState().open(betaTab, REPO_A, 'b.txt');
  useEditorStore.getState().open(alphaTab, REPO_A, 'a.txt');
  useEditorStore.getState().setDirty(alphaTab, true);
  useEditorStore.getState().setDirty(betaTab, true);
  assert.deepEqual(Object.keys(useEditorStore.getState().editors), [betaTab, alphaTab]);
  const expected: CloseTargetTab[] = [
    { id: alphaTab, repoId: REPO_A, path: 'a.txt' },
    { id: betaTab, repoId: REPO_A, path: 'b.txt' },
  ];
  assert.deepEqual(dirtyTabs(), expected);
});

test('dirtyTabs: only dirty entries, only tabs still in the strip, only the three guard fields', () => {
  resetAll();
  liveRepo(REPO_A);
  const dirtyTab = openTab(REPO_A, 'dirty.txt');
  const cleanTab = openTab(REPO_A, 'clean.txt');
  useEditorStore.getState().open(dirtyTab, REPO_A, 'dirty.txt');
  useEditorStore.getState().open(cleanTab, REPO_A, 'clean.txt');
  useEditorStore.getState().setDirty(dirtyTab, true);
  // An editor with no tab behind it — seeded while the strip was already its
  // final value, so the cleanup has not run since. dirtyTabs must still skip it:
  // the strip is the whitelist, independently of the cleanup.
  const ghostTab = 'worktree:999999';
  useEditorStore.getState().open(ghostTab, REPO_A, 'ghost.txt');
  useEditorStore.getState().setDirty(ghostTab, true);
  const listed = dirtyTabs();
  // deepEqual on the whole array also proves no entry field beyond
  // {id, repoId, path} leaks into a decision that destroys work.
  assert.deepEqual(listed, [{ id: dirtyTab, repoId: REPO_A, path: 'dirty.txt' }]);
  assert.deepEqual(Object.keys(listed[0]).sort(), ['id', 'path', 'repoId']);
});

test('dirtyTabs: a repoId narrows to that repository; null or undefined lists them all', () => {
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const tabA = openTab(REPO_A, 'a.txt');
  const tabB = openTab(REPO_B, 'b.txt');
  useEditorStore.getState().open(tabA, REPO_A, 'a.txt');
  useEditorStore.getState().open(tabB, REPO_B, 'b.txt');
  useEditorStore.getState().setDirty(tabA, true);
  useEditorStore.getState().setDirty(tabB, true);
  assert.deepEqual(dirtyTabs(REPO_A), [{ id: tabA, repoId: REPO_A, path: 'a.txt' }]);
  assert.deepEqual(dirtyTabs(REPO_B), [{ id: tabB, repoId: REPO_B, path: 'b.txt' }]);
  assert.deepEqual(dirtyTabs(null).map((t) => t.id), [tabA, tabB]);
  assert.equal(dirtyTabs(undefined).length, 2);
});

test('editorOf/isEditorDirty: null ids, unknown ids and clean tabs all answer not-dirty', () => {
  resetAll();
  liveRepo(REPO_A);
  const tabId = openTab(REPO_A, 'a.txt');
  assert.equal(editorOf(null), null);
  assert.equal(isEditorDirty(null), false);
  useEditorStore.getState().open(tabId, REPO_A, 'a.txt');
  assert.equal(editorOf(tabId)?.tabId, tabId);
  assert.equal(isEditorDirty(tabId), false);
  useEditorStore.getState().setDirty(tabId, true);
  assert.equal(isEditorDirty(tabId), true);
  useEditorStore.getState().setDirty(tabId, false);
  assert.equal(isEditorDirty(tabId), false);
  // An id with no entry at all is not dirty — it is nothing.
  assert.equal(editorOf('worktree:424242'), null);
  assert.equal(isEditorDirty('worktree:424242'), false);
});

test('hasDirtyEditor: one dirty tab answers for its repository; a null repo answers no', () => {
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const tabA = openTab(REPO_A, 'a.txt');
  const tabB = openTab(REPO_B, 'b.txt');
  useEditorStore.getState().open(tabA, REPO_A, 'a.txt');
  useEditorStore.getState().open(tabB, REPO_B, 'b.txt');
  assert.equal(hasDirtyEditor(REPO_A), false);
  useEditorStore.getState().setDirty(tabA, true);
  assert.equal(hasDirtyEditor(REPO_A), true);
  // The other repository's clean editor must not borrow the first one's dirt.
  assert.equal(hasDirtyEditor(REPO_B), false);
  // A close with no resolved repository can never be justified by this answer.
  assert.equal(hasDirtyEditor(null), false);
});

test('openEditorTabIds: lists every open editor, dirty or not, scoped by repoId', () => {
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const dirtyA = openTab(REPO_A, 'dirty.txt');
  const cleanA = openTab(REPO_A, 'clean.txt');
  const cleanB = openTab(REPO_B, 'b.txt');
  // Deliberately NOT filtered on dirtiness: an open-but-clean editor is still an
  // open editor, and a toggle that forgot it would appear to un-toggle itself.
  useEditorStore.getState().open(dirtyA, REPO_A, 'dirty.txt');
  useEditorStore.getState().open(cleanA, REPO_A, 'clean.txt');
  useEditorStore.getState().open(cleanB, REPO_B, 'b.txt');
  useEditorStore.getState().setDirty(dirtyA, true);
  assert.deepEqual(openEditorTabIds(REPO_A).sort(), [cleanA, dirtyA].sort());
  assert.deepEqual(openEditorTabIds(REPO_B), [cleanB]);
  assert.equal(openEditorTabIds(null).length, 3);
  assert.equal(openEditorTabIds(undefined).length, 3);
});

test('closed tab: the real closeTab lane drops that tab editor, so dirtyTabs cannot name a closed file', () => {
  resetAll();
  liveRepo(REPO_A);
  const closed = openTab(REPO_A, 'closed.txt');
  const kept = openTab(REPO_A, 'kept.txt');
  useEditorStore.getState().open(closed, REPO_A, 'closed.txt');
  useEditorStore.getState().open(kept, REPO_A, 'kept.txt');
  useEditorStore.getState().setDirty(closed, true);
  useEditorStore.getState().setDirty(kept, true);
  // Through the store action, not hand-set state: the cleanup must follow the
  // lane that actually closes tabs (closeTab/closeOthers/closeAll/closeRepo all
  // shrink `tabs`, the subscription watches that).
  useDiffStore.getState().closeTab(closed);
  assert.equal(editorOf(closed), null);
  assert.equal(isEditorDirty(closed), false);
  assert.deepEqual(Object.keys(useEditorStore.getState().editors), [kept]);
  assert.deepEqual(dirtyTabs(), [{ id: kept, repoId: REPO_A, path: 'kept.txt' }]);
});

test('closed repository: a repos shrink drops its editors even while its diff tabs are still open', () => {
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const tabA = openTab(REPO_A, 'a.txt');
  const tabB = openTab(REPO_B, 'b.txt');
  useEditorStore.getState().open(tabA, REPO_A, 'a.txt');
  useEditorStore.getState().open(tabB, REPO_B, 'b.txt');
  useEditorStore.getState().setDirty(tabA, true);
  useEditorStore.getState().setDirty(tabB, true);
  // The tab is deliberately NOT closed: appStore's own close lane releases the
  // session and shrinks `repos` in an order this store may not depend on, so
  // this cleanup must drop the entries from its own side. With repoA gone from
  // `repos`, a dirty record for it would block every later close of a re-opened
  // repository with a prompt about a file the user cannot see.
  useAppStore.setState((state) => ({ repos: state.repos.filter((t) => t.repoId !== REPO_A) }));
  assert.ok(useDiffStore.getState().tabs.some((t) => t.id === tabA));
  assert.equal(editorOf(tabA), null);
  assert.deepEqual(dirtyTabs(), [{ id: tabB, repoId: REPO_B, path: 'b.txt' }]);
});

test('reset: every editor is forgotten, dirt included', () => {
  resetAll();
  liveRepo(REPO_A);
  const tabId = openTab(REPO_A, 'a.txt');
  useEditorStore.getState().open(tabId, REPO_A, 'a.txt');
  useEditorStore.getState().setDirty(tabId, true);
  useEditorStore.getState().reset();
  assert.deepEqual(useEditorStore.getState().editors, {});
  assert.deepEqual(dirtyTabs(), []);
  assert.deepEqual(openEditorTabIds(null), []);
});

test('no-op transitions: setting a flag to the value it already has keeps the editors reference', () => {
  // zustand subscribers fire on reference change; an allocating no-op would make
  // every keystroke-level setDirty thrash the tab strip and the toggle.
  resetAll();
  liveRepo(REPO_A);
  const tabId = openTab(REPO_A, 'a.txt');
  useEditorStore.getState().open(tabId, REPO_A, 'a.txt');
  let editors = useEditorStore.getState().editors;
  useEditorStore.getState().setDirty(tabId, false);
  assert.equal(Object.is(useEditorStore.getState().editors, editors), true);
  useEditorStore.getState().setSaving(tabId, false);
  assert.equal(Object.is(useEditorStore.getState().editors, editors), true);
  // A real change does allocate — the guard must not swallow the transition.
  useEditorStore.getState().setDirty(tabId, true);
  editors = useEditorStore.getState().editors;
  assert.equal(editors[tabId].dirty, true);
  useEditorStore.getState().setDirty(tabId, true);
  assert.equal(Object.is(useEditorStore.getState().editors, editors), true);
  // A flag for an untracked tab changes nothing and allocates nothing.
  useEditorStore.getState().setDirty('worktree:424242', true);
  assert.equal(Object.is(useEditorStore.getState().editors, editors), true);
});
