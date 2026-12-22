/**
 * Unit tests for the close resolver (DESIGN.md 2.3 row ⑨, `lib/editClose`).
 *
 * `lib/editGuard.test.ts` proves the pure rule answers correctly *for the set it
 * is handed*. This file exists because that premise is the fragile half: eleven
 * lanes each resolve a set, and a right rule over a wrong set still destroys
 * work. The silent-failure classes this file catches are the two the resolver's
 * own header names, plus the guarantees its internals claim:
 * - the **unmounted-panel bypass**: a bulk close must sweep every tab it really
 *   destroys, so a dirty editor on a tab the caller's widget state omits still
 *   joins the set and still costs a prompt — and a *clean* editor on such a tab
 *   costs nothing, which is what proves the widening is a scope fix rather than
 *   a prompt-everything hack;
 * - **scope parity with `diffStore.closeOthers`**: the set the guard confirms
 *   over must equal what the store action would actually remove, or the prompt
 *   names files nobody is closing (and hides files that are);
 * - **no cross-repository widening**: an editor in another repository may not
 *   join the set, and another repository's unsaved file may not hold this
 *   repository's close hostage;
 * - **single-tab lanes are never widened**: widening 「Close this tab」 into
 *   「Close three tabs」 is a different command than the one the user gave;
 * - the **multi-session refusal**: a lane that destroys several engine sessions
 *   reads unsaved facts across all of them, so 「Close Right」 cannot discard a
 *   file in a repository the caller listed only in `scopeRepos`;
 * - **`guardedRepoClose`'s all-or-nothing** answer, and the toast that makes a
 *   refusal without a dialog readable as an answer rather than a broken control
 *   (DESIGN.md 4.10 honesty rules);
 * - the resolver **never narrows** the ids it is given, and reads dirtiness at
 *   call time, so a lane that resolves wider than the strip keeps resolving
 *   wider and a test (or a user) cannot be answered from a cached snapshot;
 * - **no stale dirty record**: a tab removed through the real store lanes takes
 *   its editor entry with it, so the next close cannot prompt about a file no
 *   screen shows.
 *
 * These are the only tests in `lib/__tests__` that touch the store singletons,
 * because the resolver's whole job is store-aware resolution: setup follows
 * `store/__tests__/editorStore.test.ts` — `resetAll()` puts diffStore/appStore/
 * editorStore back to a blank slate, repositories are registered before their
 * tabs are opened (both editorStore cleanup subscriptions fire inside those
 * `setState` calls, so an editor seeded before its repository exists would be
 * dropped), and the module graph is imported exactly ONCE: a `?fresh=1`
 * re-import would stack a second pair of cleanup subscriptions on the shared
 * diffStore/appStore and cross-contaminate later cases.
 *
 * Copy is asserted as KEYS plus interpolation arguments, exactly as
 * `editGuard.test.ts` does it — the fake `t` records `{ key, options }` and
 * renders them back, so a renamed leaf or a wrong `{{count}}` fails here and no
 * test depends on an English sentence. Which assertion each test breaks is
 * stated beside it.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  guardedClose,
  guardedRepoClose,
  isRepositoryCloseRequest,
  type NotifyHost,
} from '../editClose';
import {
  DISCARD_PATHS_NAMED,
  guardedReasonKey,
  isRepositoryClose,
  type CloseRequest,
  type ConfirmHost,
  type ConfirmOptions,
  type Translate,
} from '../editGuard';
import { emptyNav } from '../diffNav';
import { useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { dirtyTabs, editorOf, useEditorStore } from '../../store/editorStore';

const REPO_A = 'C:/repo/alpha';
const REPO_B = 'C:/repo/beta';
const REPO_C = 'C:/repo/gamma';

/** Translation stub recording every `{ key, options }`; renders them back out. */
function makeT(): { t: Translate; calls: { key: string; options?: Record<string, unknown> }[] } {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>) => {
    calls.push({ key, options });
    return options ? `${key}:${JSON.stringify(options)}` : key;
  }) as Translate & { language?: string };
  // The join inside a multi-file body is locale-dependent; reporting a locale
  // keeps this file's `paths` assertions about *which* paths were named rather
  // than about how this platform joins them (those are pinned in
  // `editGuard.test.ts`).
  t.language = 'en-US';
  return { t, calls };
}

/** Dialog stub: records each `ConfirmOptions` so the test can answer it. */
function makeModal(): { modal: ConfirmHost; prompts: ConfirmOptions[] } {
  const prompts: ConfirmOptions[] = [];
  return {
    prompts,
    modal: {
      confirm: (options) => {
        prompts.push(options);
        return null;
      },
    },
  };
}

/** Toast stub: records what a refusal said, and how many times it said anything. */
function makeNotify(): { notify: NotifyHost; toasts: string[] } {
  const toasts: string[] = [];
  return { toasts, notify: { warning: (content) => void toasts.push(content) } };
}

/**
 * Return the three module singletons to a blank slate. Ordering matters for the
 * same reason it does in `store/__tests__/editorStore.test.ts`: both editorStore
 * cleanup subscriptions fire synchronously inside these `setState` calls (each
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

/** Commit-scope tab, so a parity test covers a strip of more than one kind. */
function openCommitTab(repoId: string, commitId: string, path: string): string {
  useDiffStore.getState().openCommitDiff(repoId, commitId, path);
  const tab = useDiffStore
    .getState()
    .tabs.find((t) => t.repoId === repoId && t.kind === 'commit' && t.path === path);
  assert.ok(tab, `openCommitDiff did not produce a tab for ${repoId}/${path}`);
  return tab.id;
}

/** Open an editor on a real tab, dirty or not — the state a panel leaves behind. */
function openEditor(tabId: string, repoId: string, path: string, dirty: boolean): void {
  useEditorStore.getState().open(tabId, repoId, path);
  useEditorStore.getState().setDirty(tabId, dirty);
}

/** The ids a confirmed close ran over, as recorded by `onConfirmed`. */
/**
 * One resolver decision end to end, with the three hosts stubbed. The inputs
 * keep their real types so a missing field is a type error, not a silent
 * default; a test that needs to *withhold* a host calls `guardedClose` itself
 * (see the repository tests).
 */
function runGuarded(input: Omit<Parameters<typeof guardedClose>[0], 'modal' | 'translate' | 'onConfirmed'>): {
  outcome: ReturnType<typeof guardedClose>;
  calls: { key: string; options?: Record<string, unknown> }[];
  prompts: ConfirmOptions[];
  toasts: string[];
  confirmed: string[][];
} {
  const { t, calls } = makeT();
  const { modal, prompts } = makeModal();
  const { toasts, notify } = makeNotify();
  const confirmed: string[][] = [];
  const { notify: host, ...rest } = input;
  const outcome = guardedClose({
    ...rest,
    notify: host === undefined ? notify : host,
    modal,
    translate: t,
    onConfirmed: (ids) => confirmed.push([...ids]),
  });
  return { outcome, calls, prompts, toasts, confirmed };
}

/** The interpolation arguments the first `key` translate call received. */
function argsOf(
  calls: { key: string; options?: Record<string, unknown> }[],
  key: string
): Record<string, unknown> | undefined {
  return calls.find((call) => call.key === key)?.options;
}

/** The strip, resolved the way the resolver documents its own scope. */
function expectedOthers(subjectId: string): string[] {
  const tabs = useDiffStore.getState().tabs;
  const subject = tabs.find((tab) => tab.id === subjectId);
  assert.ok(subject);
  return tabs.filter((tab) => tab.id !== subject.id && tab.repoId === subject.repoId).map((tab) => tab.id);
}

/* ---------------------------------------------------------------------------
 * Hazard 1: the unmounted-panel bypass.
 * ------------------------------------------------------------------------- */

test('a dirty editor on a tab the lane never resolved still joins a 「Close Other Tabs」 set — and costs the prompt', () => {
  // The user switched away mid-edit, which is exactly when 「Close Other Tabs」
  // happens: the panel is unmounted, the widget's own set does not contain the
  // tab, and a guard that only sees that set closes the file silently. Breaks
  // if `widenWithEditors` is dropped, made dirtiness-filtered, or applied to a
  // lane other than the bulk ones.
  resetAll();
  liveRepo(REPO_A);
  const subject = openTab(REPO_A, 'subject.txt');
  const sibling = openTab(REPO_A, 'sibling.txt');
  const hidden = openTab(REPO_A, 'hidden.txt');
  openEditor(hidden, REPO_A, 'hidden.txt', true);
  // A caller that resolves its own tabs and misses the unmounted one: `hidden`
  // is in no input `ids`.
  const r = runGuarded({
    request: 'tab-others',
    ids: [sibling],
    subjectId: subject,
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'cancelled', 'an unsaved file in the swept set may never close unasked');
  assert.equal(r.prompts.length, 1);
  // One dirty tab in a bulk set takes the sentence that can name it.
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardOneTitle'), { path: 'hidden.txt' });
  assert.equal(r.confirmed.length, 0, 'a prompt on screen is not a close');
  r.prompts[0].onOk();
  assert.ok(r.confirmed[0].includes(hidden), 'the widened tab must be in the set the yes actually closes');
  assert.deepEqual(r.confirmed, [[sibling, hidden]], 'and it joins in strip order, beside the tabs the lane did see');
});

test('a CLEAN editor on such a tab widens the set without widening the ask', () => {
  // The counter-case that keeps the widening honest: an open-but-clean editor
  // is still swept (it is a tab the close destroys) but is not worth a dialog,
  // because a prompt where nothing is at stake trains the reflex that makes the
  // real prompt fail. Breaks if the widening is implemented as "prompt whenever
  // any editor is open".
  resetAll();
  liveRepo(REPO_A);
  const subject = openTab(REPO_A, 'subject.txt');
  const sibling = openTab(REPO_A, 'sibling.txt');
  const clean = openTab(REPO_A, 'clean.txt');
  openEditor(clean, REPO_A, 'clean.txt', false);
  const r = runGuarded({
    request: 'tab-others',
    ids: [sibling],
    subjectId: subject,
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'closed');
  assert.equal(r.prompts.length, 0, 'nothing is at stake, so nothing may be asked');
  assert.deepEqual(r.confirmed, [[sibling, clean]], 'the clean editor tab still closes — widening is scope, not dirtiness');
});

test('unsaved facts are read at call time, never from a snapshot the resolver kept', () => {
  // Two identical calls, one dirty edit between them: a memoised `dirtyTabs`
  // would answer the second call with the first one's facts and close the file.
  resetAll();
  liveRepo(REPO_A);
  const subject = openTab(REPO_A, 'subject.txt');
  const sibling = openTab(REPO_A, 'sibling.txt');
  openEditor(sibling, REPO_A, 'sibling.txt', false);
  const first = runGuarded({
    request: 'tab-others',
    subjectId: subject,
    scopeRepo: REPO_A,
  });
  assert.equal(first.outcome, 'closed');
  assert.equal(first.prompts.length, 0);
  useEditorStore.getState().setDirty(sibling, true);
  const second = runGuarded({
    request: 'tab-others',
    subjectId: subject,
    scopeRepo: REPO_A,
  });
  assert.equal(second.outcome, 'cancelled', 'the same lane one keystroke later is a different decision');
  assert.equal(second.prompts.length, 1);
  assert.deepEqual(argsOf(second.calls, 'inlineEdit.discardOneTitle'), { path: 'sibling.txt' });
});

/* ---------------------------------------------------------------------------
 * Hazard 2: divergent scope — parity with `diffStore.closeOthers`.
 * ------------------------------------------------------------------------- */

test('the widened set equals what `closeOthers` would actually remove, over a mixed strip', () => {
  // The prompt is the only place the user can see the scope, so the resolver and
  // the store action must agree exactly. The strip mixes worktree and commit
  // scopes and a second repository; the resolver is expected to sweep one
  // repository's tabs minus the subject — no more (other repos), no less (the
  // commit-scope tab, the tabs the caller forgot).
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const commitTab = openCommitTab(REPO_A, 'deadbeef', 'from-a-commit.txt');
  const subject = openTab(REPO_A, 'subject.txt');
  const forgotten = openTab(REPO_A, 'forgotten.txt');
  const other = openTab(REPO_B, 'other-repo.txt');
  openEditor(forgotten, REPO_A, 'forgotten.txt', true);
  openEditor(other, REPO_B, 'other-repo.txt', true);

  const expected = expectedOthers(subject);
  assert.deepEqual(expected, [commitTab, forgotten], 'the fixture itself must be repository-scoped');

  const r = runGuarded({
    request: 'tab-others',
    // A lane that resolved its set differently (and wrongly) — parity is with
    // the store action, not with the caller.
    ids: [forgotten],
    subjectId: subject,
  });
  assert.equal(r.outcome, 'cancelled');
  assert.equal(r.prompts.length, 1);
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardOneTitle'), { path: 'forgotten.txt' });
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [expected]);

  // The same state through the action being guarded: removed == confirmed.
  const before = useDiffStore.getState().tabs.map((tab) => tab.id);
  useDiffStore.getState().closeOthers(subject);
  const after = useDiffStore.getState().tabs.map((tab) => tab.id);
  assert.deepEqual(before.filter((id) => !after.includes(id)), r.confirmed[0], 'the prompt named exactly the tabs that close');
});

test('a bulk lane never narrows the ids it is given', () => {
  // `ids` is widened, never filtered: a lane that passes an id the strip no
  // longer has gets it back in `onConfirmed`, because its own follow-up
  // bookkeeping (which tab to activate, which to drop from a local list) is
  // written against the set it passed. Breaks if the resolver starts validating
  // ids against the strip.
  resetAll();
  liveRepo(REPO_A);
  const real = openTab(REPO_A, 'real.txt');
  openEditor(real, REPO_A, 'real.txt', true);
  const r = runGuarded({
    request: 'tab-all',
    ids: ['worktree:999999', real],
  });
  assert.equal(r.outcome, 'cancelled');
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [['worktree:999999', real]]);
});

/* ---------------------------------------------------------------------------
 * No cross-repository widening.
 * ------------------------------------------------------------------------- */

test('another repository may not join the set, and its unsaved file may not hold this close hostage', () => {
  // Widening is repository-scoped: `openEditorTabIds(null)` is deliberately
  // asked unscoped, and the repository filter is what stops it being a global
  // sweep. Breaks if `widenWithEditors` drops the `tab.repoId !== repo` test or
  // if the dirty facts are read globally for a one-repo request.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const subject = openTab(REPO_A, 'subject.txt');
  const sibling = openTab(REPO_A, 'sibling.txt');
  const foreign = openTab(REPO_B, 'foreign.txt');
  openEditor(foreign, REPO_B, 'foreign.txt', true);
  openEditor(sibling, REPO_A, 'sibling.txt', false);
  const r = runGuarded({
    request: 'tab-others',
    subjectId: subject,
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'closed', 'repo B unsaved text is nobody\'s business when repo A is being swept');
  assert.equal(r.prompts.length, 0);
  assert.deepEqual(r.confirmed, [[sibling]], 'the foreign editor tab stays out of the swept set');
  assert.ok(useDiffStore.getState().tabs.some((tab) => tab.id === foreign));
});

test('a bulk lane whose repository cannot resolve stays the no-op its comment promises', () => {
  // The subject is the only tab of its repository: 「Close Other Tabs」 has
  // nothing to close. A dirty editor in ANOTHER repository must not turn that
  // no-op into a prompt — let alone into a confirmed id set naming a foreign
  // tab that `closeOthers` would not even remove.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const subject = openTab(REPO_A, 'only-tab.txt');
  const foreign = openTab(REPO_B, 'foreign.txt');
  openEditor(foreign, REPO_B, 'foreign.txt', true);
  const r = runGuarded({ request: 'tab-others', subjectId: subject });
  assert.equal(r.prompts.length, 0, 'nothing of this repository is being closed, so nothing may be asked');
  assert.equal(r.outcome, 'closed');
  assert.deepEqual(r.confirmed, [[]], 'the confirmed set must equal the empty sweep, not another repository\'s editors');
  assert.ok(!r.confirmed[0].includes(foreign), 'a foreign tab may never join the set');
});

test('a bulk sweep over a named repository reads unsaved facts inside it and nowhere else', () => {
  // `scopeRepo` both widens the set and narrows the facts. Breaks if `spans`
  // logic widens `dirtyTabs` for a one-repository request: the count and names
  // would then include a file this close cannot destroy.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const a1 = openTab(REPO_A, 'a1.txt');
  const a2 = openTab(REPO_A, 'a2.txt');
  const b1 = openTab(REPO_B, 'b1.txt');
  openEditor(a1, REPO_A, 'a1.txt', true);
  openEditor(b1, REPO_B, 'b1.txt', true);
  const r = runGuarded({
    request: 'tab-all',
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'cancelled');
  assert.equal(r.prompts.length, 1);
  // One dirty tab *inside the scope* — the naming sentence, not the counting one.
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardOneTitle'), { path: 'a1.txt' });
  assert.equal(r.calls.some((call) => call.key === 'inlineEdit.discardManyTitle'), false, 'the foreign dirty tab must not push this into the counting sentence');
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [[a1, a2]]);
});

/* ---------------------------------------------------------------------------
 * Single-tab lanes stay the command the user gave.
 * ------------------------------------------------------------------------- */

test('a single-tab lane is never widened: 「Close this tab」 closes that tab and only that tab', () => {
  // Growing one close into three is a different action, and the guard already
  // prompts correctly when the dirty tab *is* the one asked for. Breaks if
  // `BULK_LANES` gains a single lane (or `widenWithEditors` stops checking it).
  resetAll();
  liveRepo(REPO_A);
  const asked = openTab(REPO_A, 'asked.txt');
  const dirtySibling = openTab(REPO_A, 'dirty-sibling.txt');
  openEditor(dirtySibling, REPO_A, 'dirty-sibling.txt', true);
  const r = runGuarded({
    request: 'tab-close-button',
    ids: [asked],
    subjectId: asked,
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'closed');
  assert.equal(r.prompts.length, 0, 'the dirty tab is not in this command, so nothing here is at stake');
  assert.deepEqual(r.confirmed, [[asked]]);
  assert.ok(!r.confirmed[0].includes(dirtySibling));
});

test('a single-tab lane asks for its own file with the engine path off the tab, not off a guess', () => {
  // `subjectOf` reads the diff tab, so the sentence names the canonical path the
  // save would write. Breaks if the subject stops being resolved (the prompt
  // then falls back to the first dirty tab, which is a different file).
  resetAll();
  liveRepo(REPO_A);
  const asked = openTab(REPO_A, 'Ask/File.TXT');
  openEditor(asked, REPO_A, 'Ask/File.TXT', true);
  const r = runGuarded({
    request: 'palette-close-tab',
    ids: [asked],
    subjectId: asked,
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'cancelled');
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardOneTitle'), { path: 'Ask/File.TXT' });
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [[asked]]);
});

/* ---------------------------------------------------------------------------
 * The bulk sentence over a resolved repository strip.
 * ------------------------------------------------------------------------- */

test('「Close All Tabs」 names what fits, counts the rest, and closes the whole strip in strip order', () => {
  // Nine tabs of the repository, seven of them unsaved, past the five-name cap.
  // Breaks if the widened set is capped instead of the *names*, if the remainder
  // is dropped instead of counted, or if an out-of-scope repository's dirty tab
  // borrows the count.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_C);
  const strip: string[] = [];
  const dirtyPaths: string[] = [];
  const seed = [
    ['f0.txt', true],
    ['g0.txt', false],
    ['f1.txt', true],
    ['f2.txt', true],
    ['g1.txt', false],
    ['f3.txt', true],
    ['f4.txt', true],
    ['f5.txt', true],
    ['f6.txt', true],
  ] as const;
  for (const [path, dirty] of seed) {
    const id = openTab(REPO_A, path);
    strip.push(id);
    openEditor(id, REPO_A, path, dirty);
    if (dirty) dirtyPaths.push(path);
  }
  const outside = openTab(REPO_C, 'elsewhere.txt');
  openEditor(outside, REPO_C, 'elsewhere.txt', true);
  assert.equal(dirtyPaths.length, DISCARD_PATHS_NAMED + 2, 'the fixture must straddle the named-path cap');

  const r = runGuarded({
    request: 'tab-all',
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'cancelled');
  assert.equal(r.prompts.length, 1, 'one intent, one dialog, whatever the strip holds');
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardManyTitle'), { count: dirtyPaths.length }, 'the count is the dirty subset, not the strip');
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardMore'), { count: 2 }, 'the names past the cap are counted, not dropped');
  const body = argsOf(r.calls, 'inlineEdit.discardManyBody');
  assert.equal(body?.count, dirtyPaths.length);
  const paths = String(body?.paths);
  const named = paths.match(/\.txt/g)?.length ?? 0;
  assert.equal(named, DISCARD_PATHS_NAMED, 'exactly the cap of names is shown, no more');
  for (const path of dirtyPaths.slice(0, DISCARD_PATHS_NAMED)) {
    assert.ok(paths.includes(path), `${path} is inside the cap and must be named`);
  }
  for (const path of dirtyPaths.slice(DISCARD_PATHS_NAMED)) {
    assert.ok(!paths.includes(path), `${path} is past the cap and may not crowd the dialog`);
  }
  for (const path of ['g0.txt', 'g1.txt', 'elsewhere.txt']) {
    assert.ok(!paths.includes(path), `${path} is not at stake here and must not be on trial`);
  }
  assert.ok(paths.includes('inlineEdit.discardMore'), 'the body admits that names are missing');
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [strip], 'the yes closes every tab of the repository, in strip order, clean ones included');
  assert.ok(!r.confirmed[0].includes(outside), 'and never a tab of another repository');
});

/* ---------------------------------------------------------------------------
 * Repository lanes: refused, and the refusal is explained.
 * ------------------------------------------------------------------------- */

test('a repository lane through the resolver refuses on an unsaved tab it never resolved, and says why once', () => {
  // `guarded` is the one answer with no dialog of its own, so the resolver owns
  // the sentence: one `notify.warning` carrying `guardedReasonKey()`. Breaks if
  // the toast is dropped (a control that silently does nothing reads as broken,
  // DESIGN.md 4.10), double-fired, or reworded per call site.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const a1 = openTab(REPO_A, 'a1.txt');
  const b1 = openTab(REPO_B, 'b1.txt');
  openEditor(b1, REPO_B, 'b1.txt', true);
  const r = runGuarded({
    request: 'repo-close',
    ids: [a1],
    scopeRepo: REPO_B,
  });
  assert.equal(r.outcome, 'guarded', 'the dirty tab is in the session being destroyed even though no caller put it in `ids`');
  assert.equal(r.prompts.length, 0, 'a discard prompt over a repository close would be a lie');
  assert.equal(r.confirmed.length, 0, 'a refusal closes nothing, now or later');
  assert.deepEqual(r.toasts, [guardedReasonKey()], 'exactly one refusal sentence, spelled from the shared key');
  assert.equal(r.calls.filter((call) => call.key === guardedReasonKey()).length, 1, 'the reason is said once, with no interpolation to argue about');

  // Same lane with nothing unsaved: the resolver passes the ids straight through
  // (a repository lane is never widened), and with no `notify` host it still
  // answers rather than throwing — the field is optional by contract.
  const clean = runGuarded({
    request: 'repo-close',
    ids: [a1],
    scopeRepo: REPO_A,
    notify: null,
  });
  assert.equal(clean.outcome, 'closed');
  assert.deepEqual(clean.confirmed, [[a1]]);
});

test('「Close Right」 reads every session it destroys, not just the one it was clicked on', () => {
  // A strip lane over several repositories must be refused on unsaved text in
  // ANY of them — otherwise the refusal sends the user to close the tabs of the
  // repository they did not put at risk. Breaks if `guardedClose` stops passing
  // `scopeRepos` through, or reads `dirtyTabs` for one repository only.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const a1 = openTab(REPO_A, 'a1.txt');
  const a2 = openTab(REPO_A, 'a2.txt');
  const b1 = openTab(REPO_B, 'b1.txt');
  openEditor(b1, REPO_B, 'b1.txt', true);
  const spanning = runGuarded({
    request: 'repo-others',
    ids: [a1, a2, b1],
    scopeRepos: [REPO_A, REPO_B],
  });
  assert.equal(spanning.outcome, 'guarded');
  assert.equal(spanning.prompts.length, 0);
  assert.equal(spanning.confirmed.length, 0);
  assert.deepEqual(spanning.toasts, [guardedReasonKey()]);

  // The same request over the clean repository alone answers honestly the other
  // way: one entry in scope keeps the facts narrowed to it.
  const single = runGuarded({
    request: 'repo-others',
    ids: [a1, a2],
    scopeRepos: [REPO_A],
  });
  assert.equal(single.outcome, 'closed');
  assert.deepEqual(single.confirmed, [[a1, a2]]);
});

test('`guardedRepoClose` is all-or-nothing: one unsaved file in scope is a flat no, with one toast', () => {
  // The repository lanes have no tab set to hand over, so this is the answer
  // `appStore.closeTab` gets before it awaits `api.repoClose`. Breaks if the
  // sweep ever becomes partial (four tabs asked, two closed, a toast naming a
  // file in one that stayed) or if a refusal goes unexplained.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  const a1 = openTab(REPO_A, 'a1.txt');
  // Open diff tab, no editor: repo B is a session the user is looking at but has
  // not touched, which is the case a *partial* sweep would wrongly allow.
  openTab(REPO_B, 'b1.txt');
  openEditor(a1, REPO_A, 'a1.txt', true);
  const { t, calls } = makeT();
  const { toasts, notify } = makeNotify();
  assert.equal(
    guardedRepoClose({ request: 'repo-close', scopeRepo: REPO_A, notify, translate: t }),
    false,
    'a session with unsaved text may not be released',
  );
  assert.deepEqual(toasts, [guardedReasonKey()], 'one sentence per refusal, no more');
  assert.equal(
    guardedRepoClose({ request: 'repo-close', scopeRepo: REPO_A, translate: t }),
    false,
    'and the answer does not depend on a toast host being present',
  );
  assert.equal(toasts.length, 1, 'the second call has no host to speak through');

  // A dirty tab in ANOTHER repository does not hold a clean session hostage:
  // the answer is scoped to what the request destroys.
  assert.equal(
    guardedRepoClose({ request: 'repo-close', scopeRepo: REPO_B, notify, translate: t }),
    true,
    'repo A unsaved text is not repo B\'s problem',
  );
  assert.equal(toasts.length, 1, 'and an accepted close still says nothing');

  // Nothing at stake → proceed, and say nothing. A caller that proceeds is a
  // caller the guard answered "nothing is at stake".
  useEditorStore.getState().setDirty(a1, false);
  assert.equal(
    guardedRepoClose({ request: 'repo-close', scopeRepo: REPO_A, notify, translate: t }),
    true,
  );
  assert.equal(toasts.length, 1, 'an accepted close is silent');
  assert.equal(
    calls.filter((call) => call.key === guardedReasonKey()).length,
    1,
    'the reason is translated only when there is a host to say it to — the refused-but-unspeakable second call costs no copy, the two accepted calls none either',
  );
});

test('`guardedRepoClose` over several sessions refuses if ANY of them holds unsaved text', () => {
  // 「Close Right」/「Close Other Tabs」/「Close All」 over the repository strip.
  // The dirty repository appears only in `scopeRepos`; a refusal aimed at the
  // clicked repository would be the wrong answer for the request as asked.
  // Breaks if the union of `scopeRepo`/`scopeRepos` is not what is checked.
  resetAll();
  liveRepo(REPO_A);
  liveRepo(REPO_B);
  liveRepo(REPO_C);
  // Repo A is the clicked session: clean, and it still loses the sweep, because the
  // answer is about the request as asked, not about the row under the cursor.
  openTab(REPO_A, 'a1.txt');
  const b1 = openTab(REPO_B, 'b1.txt');
  const c1 = openTab(REPO_C, 'c1.txt');
  openEditor(b1, REPO_B, 'b1.txt', true);
  openEditor(c1, REPO_C, 'c1.txt', false);
  const { t, calls } = makeT();
  const { toasts, notify } = makeNotify();
  assert.equal(
    guardedRepoClose({ request: 'repo-others', scopeRepo: REPO_A, scopeRepos: [REPO_A, REPO_B], notify, translate: t }),
    false,
    'the second session blocks the whole sweep — a partial close would be its own lie',
  );
  assert.deepEqual(toasts, [guardedReasonKey()]);

  // `scopeRepo` and `scopeRepos` are read as a union: naming the dirty
  // repository in the singular field alone is enough to be refused.
  assert.equal(
    guardedRepoClose({ request: 'repo-others', scopeRepo: REPO_B, scopeRepos: [REPO_A], notify, translate: t }),
    false,
  );
  assert.equal(toasts.length, 2);

  // A dirty repository outside every scope does not hold the sweep hostage.
  assert.equal(
    guardedRepoClose({ request: 'repo-others', scopeRepos: [REPO_A, REPO_C], notify, translate: t }),
    true,
  );
  assert.equal(toasts.length, 2, 'an accepted sweep says nothing');
  assert.equal(
    calls.filter((call) => call.key === guardedReasonKey()).length,
    2,
    'one reason translation per refusal — the accepted sweep contributes none',
  );
});

/* ---------------------------------------------------------------------------
 * The lane vocabulary, agreed between the two modules.
 * ------------------------------------------------------------------------- */

/**
 * Which lanes destroy an engine session. A `Record<CloseRequest, …>` so a lane
 * added to the union is a *type* error until it is classified here, and the loop
 * below is what catches the subtler drift: the resolver and the pure guard
 * keeping two copies of that list and disagreeing — a lane the resolver refuses
 * while the guard prompts over it is a lane whose answer depends on which entry
 * point a call site happened to pick.
 */
const REPOSITORY_LANES: Record<CloseRequest, boolean> = {
  'tab-close-button': false,
  'tab-middle': false,
  'tab-menu': false,
  'tab-self': false,
  'innermost': false,
  'palette-close-tab': false,
  'tab-others': false,
  'tab-all': false,
  'repo-close': true,
  'repo-others': true,
  'repo-after': true,
  'repo-all': true,
};

test('the resolver and the pure guard classify every lane the same way', () => {
  for (const [request, isRepo] of Object.entries(REPOSITORY_LANES) as [CloseRequest, boolean][]) {
    assert.equal(
      isRepositoryCloseRequest(request),
      isRepo,
      `${request}: the resolver classifies it against the table`,
    );
    assert.equal(
      isRepositoryClose(request),
      isRepositoryCloseRequest(request),
      `${request}: the guard and the resolver disagree about whether this close destroys a session`,
    );
  }
});

/* ---------------------------------------------------------------------------
 * No stale dirty record.
 * ------------------------------------------------------------------------- */

test('a tab closed through the real store lanes takes its dirty entry with it — the next close cannot mourn it', () => {
  // The "no stale dirty record" guarantee, asserted through the lane rather than
  // hand-set state: after the sweep, the strip and the resolver must agree that
  // nothing is unsaved. Breaks if the editorStore cleanup subscription is
  // dropped — a ghost entry would block every later close of the re-opened file
  // with a prompt about a tab nobody can see.
  resetAll();
  liveRepo(REPO_A);
  const subject = openTab(REPO_A, 'subject.txt');
  const swept = openTab(REPO_A, 'swept.txt');
  openEditor(swept, REPO_A, 'swept.txt', true);
  assert.equal(dirtyTabs(REPO_A).length, 1, 'the fixture is dirty before the sweep');
  const r = runGuarded({
    request: 'tab-others',
    subjectId: subject,
    scopeRepo: REPO_A,
  });
  assert.equal(r.outcome, 'cancelled');
  useDiffStore.getState().closeOthers(subject);
  assert.equal(editorOf(swept), null, 'the entry followed the tab out');
  assert.deepEqual(dirtyTabs(REPO_A), []);
  const after = runGuarded({
    request: 'tab-others',
    subjectId: subject,
    scopeRepo: REPO_A,
  });
  assert.equal(after.outcome, 'closed', 'nothing is unsaved any more, so nothing may be asked');
  assert.deepEqual(after.prompts.length, 0);
  assert.deepEqual(after.confirmed, [[]], 'the repository has no other tab left to close');
});
