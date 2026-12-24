/**
 * DOM behaviour suite: the COMMIT half of the DESIGN.md 4.10 「暂存与提交」 flow.
 *
 * stagingDispatch.test.tsx pins the staging half (contextmenu → repo_stage).
 * This lane pins the commit half: a real click on the real toolbar button must
 * reach the real `api.repoCommit` / `api.repoCommitAndPush` with the exact
 * argument envelope `commands.ts:526-561` hands the Rust router, and the
 * post-commit bookkeeping (`finalizeCommit`'s draft clear / selection clear /
 * snapshot replace, CommitPanel.tsx:1481) must be what the component actually
 * leaves behind. Plus one honest negative per gate that can stop a click
 * before any command leaves the process.
 *
 * Where the on-disk implementation differs from intuition (implementation wins):
 *
 * - `paths` is SELECTION-driven, not "everything staged": runCommit passes
 *   `selectedPaths` (:1529), i.e. the paths of the ticked rows. The 2.10.1
 *   「只提交暂存行」 calibre holds because the selection carries only the staged
 *   row; the seed gives 1 staged (a.txt) + 1 unstaged (b.txt) and ticks only
 *   a.txt, so `paths: ['a.txt']` pins both the inclusion and the unstaged
 *   row's absence.
 * - The identity gate is NOT a pre-dispatch check. Nothing reads identity
 *   before the click; the fixture router's `complete:false` answer therefore
 *   never blocks a commit. The gate lives in `executeCommit`'s catch (:1616):
 *   the engine REJECTS with E_AUTHOR_IDENTITY and only then the identity
 *   dialog opens. That lane is driven here with an EXISTING handle — a
 *   `setReplyOverride` callback that throws — so domFixture.tsx was not
 *   touched.
 * - Guard chain traversed on every click: assessEol then assessSpace
 *   (fixture router answers `{suppressed}` / `{silent}`, so
 *   shouldShowEolDialog/shouldShowSpaceDialog stay false and no dialog
 *   interrupts), then `executeCommit` → `issueCommit` → exactly ONE command.
 *
 * Selector handles (no data-testid anywhere, none needed):
 * - message textarea: class `.ag-message-input` (CommitPanel.tsx:1884) — the
 *   fixture's accessibleName computes no name for a childless textarea, so the
 *   class is the only handle available (the fixture's own header names it too).
 * - toolbar buttons: antd Button renders a native <button> with NO role
 *   attribute, so the fixture's role-based queryAll structurally cannot see
 *   them. Handle = class `.ag-commit-btn` / `.ag-commit-push-btn`, paired with
 *   a textContent equality pin against the catalog strings — never English
 *   prose typed into this file.
 * - row checkbox: `input[aria-label="<path>"]`, the checkbox ChangeTree itself
 *   renders (same handle as stagingDispatch's fileRow).
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import { act } from 'react';
import * as fx from '../../../__tests__/domFixture';

// finalizeCommit announces every landed commit with
// `window.dispatchEvent(new CustomEvent('ag:log-refresh'))` (CommitPanel.tsx:1484),
// and jsdom's dispatchEvent only accepts events built by ITS realm's class —
// un-pinned, that line throws a TypeError INSIDE executeCommit's try and a
// green commit would be reported as a commit failure. Same fix, same reason as
// the pin documented in commandPaletteDom.test.tsx.
globalThis.CustomEvent = fx.nativeWindow.CustomEvent;

type App = fx.AppModules;

const MSG = 'dom lane: pin the commit dispatch';

/** One staged row and one unstaged row; the selection starts EMPTY on purpose. */
const CHANGES = [
  { path: 'a.txt', kind: 'modified', stage: 'staged', additions: 3, deletions: 1, removalAllowed: false },
  { path: 'b.txt', kind: 'added', stage: 'unstaged', additions: 1, deletions: 0, removalAllowed: false },
];

/** The engine envelope minus requestId/channel, for the two commands alike. */
const EXPECTED_TAIL = {
  amend: false,
  // defaultDraft()'s amendOptions reaches the wire as-is; commands.ts:540
  // collapses only null/undefined, never a present object.
  amendOptions: { keepMessage: true, keepAuthor: true, keepCommitter: false },
  // commitOptions() tri-state passthrough (CommitPanel.tsx:1271): null means
  // "ask the engine/settings default", deliberately NOT false.
  // D1: the only ticked row is the STAGED a.txt (unstaged b.txt is unticked), so
  // the request carries `stagedOnly: ['a.txt']`: the engine must take the index
  // entry as-is and never re-stage the work tree for that path.
  options: { signOff: false, author: null, runHooks: null, sign: null, stagedOnly: ['a.txt'] },
};

interface Harness {
  a: App;
  mounted: fx.Mounted;
  messageInput: HTMLTextAreaElement;
  commitBtn: HTMLButtonElement;
  pushBtn: HTMLButtonElement;
  /** Types MSG through the legacy ChangeEventPlugin path the fixture documents. */
  typeMessage(): Promise<void>;
  /** Ticks the staged row's `aria-label={path}` checkbox; pins the key form. */
  tickStagedRow(): Promise<void>;
}

async function mountCommitPanel(options?: {
  changes?: Array<Record<string, unknown>>;
  selection?: string[];
}): Promise<Harness> {
  await fx.seedState({ changes: options?.changes ?? CHANGES, selection: options?.selection });
  fx.resetInvocations();
  const a = await fx.app();
  // The stores are module singletons: scrub whatever sibling lanes recorded.
  a.contextMenu.closeMenu();
  a.uiStore.useUiStore.setState({ dialog: null });
  const mounted = await fx.mountUi(<a.commitPanel.CommitPanel />);
  const messageInput = mounted.container.querySelector<HTMLTextAreaElement>('.ag-message-input');
  const commitBtn = mounted.container.querySelector<HTMLButtonElement>('button.ag-commit-btn');
  const pushBtn = mounted.container.querySelector<HTMLButtonElement>('button.ag-commit-push-btn');
  assert.ok(messageInput, 'expected the .ag-message-input textarea');
  assert.ok(commitBtn && pushBtn, 'expected the two toolbar commit buttons');
  // The class handles are only honest while they carry the catalog names.
  const en = a.locales.commit.commit_en;
  assert.equal(commitBtn.textContent, en.commit);
  assert.equal(pushBtn.textContent, en.commitAndPush);
  return {
    a,
    mounted,
    messageInput,
    commitBtn,
    pushBtn,
    typeMessage: async () => {
      // react-dom was hoisted-imported before jsdom existed, so onChange fires
      // through the legacy keydown value-diff path: act-wrapped focus, native
      // value set, one spare keydown (documented in commandPaletteDom +
      // domFixture). The panel's own onKeyDown only claims Ctrl/Cmd+Enter, so
      // this 'x' passes through inert.
      act(() => { messageInput.focus(); });
      fx.typeInto(messageInput, MSG);
      act(() => { fx.fireKeyDown(messageInput, { key: 'x' }); });
      await fx.flush();
      // Precondition pin: the draft really moved through the store onChange.
      assert.equal(a.appStore.useAppStore.getState().drafts[fx.TEST_REPO_ID]?.message, MSG);
    },
    tickStagedRow: async () => {
      const checkbox = mounted.container.querySelector<HTMLInputElement>('input[aria-label="a.txt"]');
      assert.ok(checkbox, 'expected the a.txt row checkbox');
      await fx.click(checkbox);
      // changeKey form is `${stage}:${path}` (changeTree.ts:65) — the exact
      // key whose path must be the ONLY one in the commit's `paths`.
      assert.deepEqual(a.appStore.useAppStore.getState().selection[fx.TEST_REPO_ID], ['staged:a.txt']);
    },
  };
}

test('clicking Commit dispatches exactly one repo_commit with the full engine envelope', async () => {
  const h = await mountCommitPanel();
  try {
    await h.typeMessage();
    await h.tickStagedRow();
    assert.equal(h.commitBtn.disabled, false, 'a message plus a selection must enable the button');
    await fx.click(h.commitBtn);

    const commits = fx.invocationsFor('repo_commit');
    assert.equal(commits.length, 1, 'exactly one repo_commit per click');
    assert.equal(fx.invocationsFor('repo_commit_and_push').length, 0);

    const { requestId, channel, ...rest } = commits[0].args as Record<string, unknown>;
    assert.deepEqual(rest, {
      repoId: fx.TEST_REPO_ID,
      message: MSG,
      // 2.10.1 calibre: the ticked staged row rides and the unstaged row does
      // not — b.txt exists in the snapshot but was never selected.
      paths: ['a.txt'],
      ...EXPECTED_TAIL,
    });
    assert.match(String(requestId), /^main-\d+$/);
    // The channel argument is the ShellEventHub's Channel object as the fake
    // bridge sees it before serialisation (commands.ts currentChannel, :156);
    // the honest pin is that it IS that very class, not a lookalike.
    const { Channel } = await import('@tauri-apps/api/core');
    assert.ok(channel instanceof Channel, 'the channel argument must be the ShellEventHub Channel');
  } finally {
    h.mounted.unmount();
  }
});

test('a landed commit clears the draft, empties the selection and replaces the snapshot', async () => {
  const h = await mountCommitPanel();
  try {
    await h.typeMessage();
    await h.tickStagedRow();
    await fx.click(h.commitBtn);
    assert.equal(fx.invocationsFor('repo_commit').length, 1, 'precondition: the commit landed');

    const state = h.a.appStore.useAppStore.getState();
    // finalizeCommit's correctness checklist (:1481-1483): draft first, then
    // selection — a stale tick would commit the same content twice.
    assert.equal(state.drafts[fx.TEST_REPO_ID]?.message, '');
    assert.equal(state.drafts[fx.TEST_REPO_ID]?.amend, false);
    assert.deepEqual(state.selection[fx.TEST_REPO_ID], []);
    // The tab carries the finalizeCommit repo_refresh answer; the bridge bumps
    // `generation` on every reply it hands out.
    const repo = h.a.appStore.selectActiveRepo(state);
    assert.ok(repo && repo.kind === 'open' && repo.snapshot);
    if (repo.kind === 'open' && repo.snapshot) {
      assert.ok(repo.snapshot.generation > 1, 'expected the replied snapshot to replace the seeded one');
    }
  } finally {
    h.mounted.unmount();
  }
});

test('Commit and Push dispatches repo_commit_and_push and never repo_commit', async () => {
  const h = await mountCommitPanel();
  try {
    // The fixture's default reply for BOTH commit commands is the bare-commit
    // shape {id}; issueCommit reads `result.commit.id` (:1425), so this lane
    // must answer with the real CommitAndPushResultDto shape ({commit, push,
    // pushError?}, types.ts:768) and PushStatus 'pushed' (types.ts:761).
    fx.setReplyOverride('repo_commit_and_push', () => ({
      commit: { id: 'commitfeedface' },
      push: 'pushed',
      pushError: null,
    }));
    await h.typeMessage();
    await h.tickStagedRow();
    assert.equal(h.pushBtn.disabled, false, 'a message plus a selection must enable the push button');
    await fx.click(h.pushBtn);

    assert.deepEqual(fx.invocationsFor('repo_commit'), [], 'the push button must not smuggle a plain commit');
    const pushes = fx.invocationsFor('repo_commit_and_push');
    assert.equal(pushes.length, 1, 'exactly one repo_commit_and_push per click');

    const { requestId, channel, ...rest } = pushes[0].args as Record<string, unknown>;
    assert.deepEqual(rest, {
      repoId: fx.TEST_REPO_ID,
      message: MSG,
      paths: ['a.txt'],
      ...EXPECTED_TAIL,
    });
    assert.match(String(requestId), /^main-\d+$/);
    const { Channel } = await import('@tauri-apps/api/core');
    assert.ok(channel instanceof Channel, 'the channel argument must be the ShellEventHub Channel');
  } finally {
    h.mounted.unmount();
  }
});

test('with no selection the Commit button is disabled and a click dispatches nothing', async () => {
  const h = await mountCommitPanel();
  try {
    await h.typeMessage();
    // canCommit (:410) requires hasSelection — a message alone never arms it.
    assert.equal(h.commitBtn.disabled, true, 'no selection must keep the button disabled');
    // jsdom fires listeners on a disabled element under a synthetic dispatch,
    // so this also exercises runCommit's belt-and-braces `!canCommit` guard
    // (:1527): no repo_commit, no repo_commit_and_push, not even a refused one.
    await fx.click(h.commitBtn);
    assert.deepEqual(fx.invocationsFor('repo_commit'), []);
    assert.deepEqual(fx.invocationsFor('repo_commit_and_push'), []);
    // The disabled state tracks the selection, it is not a dead constant:
    // ticking the staged row arms the very same button.
    await h.tickStagedRow();
    assert.equal(h.commitBtn.disabled, false, 'ticking a row must enable the button');
  } finally {
    h.mounted.unmount();
  }
});

test('an engine identity refusal opens the identity dialog without replaying or losing the draft', async () => {
  const h = await mountCommitPanel();
  try {
    // The honest negative of the identity gate (header note): it reacts to the
    // engine REJECTION, it does not pre-gate the dispatch. The pin is that the
    // catch lane (:1616) opens the dialog, hands the replay to the dialog as a
    // closure, and NEVER re-issues the commit on its own.
    fx.setReplyOverride('repo_commit', () => {
      throw { code: 'E_AUTHOR_IDENTITY', messageKey: 'identity.missing' };
    });
    await h.typeMessage();
    await h.tickStagedRow();
    await fx.click(h.commitBtn);

    const dialog = h.a.uiStore.useUiStore.getState().dialog;
    assert.equal(dialog?.kind, 'identity', `expected the identity dialog, got ${JSON.stringify(dialog?.kind)}`);
    assert.equal(
      typeof (dialog as { retry?: unknown }).retry,
      'function',
      'the commit replay must stay a dialog-owned closure (uiStore keeps closures out of the slot)',
    );
    // Exactly one dispatch: the refusal is not silently retried on the click.
    assert.equal(fx.invocationsFor('repo_commit').length, 1);
    assert.equal(fx.invocationsFor('repo_commit_and_push').length, 0);
    // finalizeCommit must NOT have run: a commit that failed keeps its draft
    // and its selection, or the user loses the message they typed.
    const state = h.a.appStore.useAppStore.getState();
    assert.equal(state.drafts[fx.TEST_REPO_ID]?.message, MSG);
    assert.deepEqual(state.selection[fx.TEST_REPO_ID], ['staged:a.txt']);
  } finally {
    h.mounted.unmount();
  }
});

test('a path with a staged and an unstaged row sends stagedOnly for the staged tick only (D1)', async () => {
  const MM_CHANGES = [
    { path: 'a.txt', kind: 'modified', stage: 'staged', additions: 1, deletions: 0, removalAllowed: false },
    { path: 'a.txt', kind: 'modified', stage: 'unstaged', additions: 1, deletions: 0, removalAllowed: false },
  ];
  const h = await mountCommitPanel({ changes: MM_CHANGES, selection: ['staged:a.txt'] });
  try {
    await h.typeMessage();
    await fx.click(h.commitBtn);
    const commits = fx.invocationsFor('repo_commit');
    assert.equal(commits.length, 1);
    const args = commits[0].args as { paths: string[]; options: Record<string, unknown> };
    assert.deepEqual(args.paths, ['a.txt']);
    assert.deepEqual(args.options.stagedOnly, ['a.txt'], 'the staged-only marker must reach the engine');
  } finally {
    h.mounted.unmount();
  }
});

test('ticking the unstaged sibling row as well sends no stagedOnly (legacy stage-then-commit)', async () => {
  const MM_CHANGES = [
    { path: 'a.txt', kind: 'modified', stage: 'staged', additions: 1, deletions: 0, removalAllowed: false },
    { path: 'a.txt', kind: 'modified', stage: 'unstaged', additions: 1, deletions: 0, removalAllowed: false },
  ];
  const h = await mountCommitPanel({ changes: MM_CHANGES, selection: ['staged:a.txt', 'unstaged:a.txt'] });
  try {
    await h.typeMessage();
    await fx.click(h.commitBtn);
    const commits = fx.invocationsFor('repo_commit');
    assert.equal(commits.length, 1);
    const args = commits[0].args as { paths: string[]; options: Record<string, unknown> };
    assert.deepEqual(args.paths, ['a.txt']);
    assert.equal(args.options.stagedOnly, undefined, 'both rows ticked means the work tree is staged as before');
  } finally {
    h.mounted.unmount();
  }
});
