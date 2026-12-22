/**
 * The trust decision is a settings write (DESIGN.md 2.13.2), and a settings write is
 * refused while the settings document is unreadable (D128). These tests pin the
 * interaction of those two rules, which neither the trust gate nor the settings gate
 * can see alone.
 *
 * The hole they exist for: after a refused startup read the store holds the built-in
 * defaults, `patch()`'s debounced save is correctly refused — and then `accept`'s and
 * `revoke`'s explicit `save()` wrote that defaults document over the user's
 * present-but-unreadable `settings.json`, destroying the very trust list and
 * protected-branch list the banner had just promised were untouched. The one written
 * flag was never persisted; everything else in the file was gone.
 *
 * What each test falsifies:
 *  1. **`accept` never reaches `settings_save` while the read failed.** The grant is
 *     still made in the engine — hooks run for this session — so the refusal has to
 *     come from the write side, and an honest `{ ok: false }` is what tells the banner
 *     not to toast 「已信任」.
 *  2. **The refusal carries the load's own key.** `save()` must not invent a
 *     "cannot write" sentence over the one that says *why*; the over-cap sizes stay
 *     beside the key they explain.
 *  3. **The normal path still persists.** A guard that refuses everything is as broken
 *     as no guard — this asserts the real command fires and the flag reaches the
 *     document.
 *  4. **`replaceUnreadable` is the only way past the guard** — the settings dialog's
 *     confirmed Save — and `loaded` recovers with a successful write.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { defaultSettings, type Settings, type TrustReportDto } from '../api/types';
import { useAppStore } from '../store/appStore';
import { useSettingsStore } from '../store/settingsStore';
import { useTrustStore } from '../store/trustStore';

type InvokeHandler = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;

const REPO_ID = 'repo-1';
const REPO_ROOT = 'D:/repos/demo';

/** Commands seen during one test, with their arguments. */
let calls: { cmd: string; args: Record<string, unknown> }[] = [];

/** Routes every Tauri invoke through `handler` (read lazily by @tauri-apps/api/core). */
async function withInvoke(handler: InvokeHandler, body: () => Promise<void>): Promise<void> {
  const win = globalThis as unknown as { window: Record<string, unknown> };
  calls = [];
  win.window.__TAURI_INTERNALS__ = {
    invoke: (cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args: args ?? {} });
      return handler(cmd, args ?? {});
    },
  };
  try {
    await body();
  } finally {
    delete win.window.__TAURI_INTERNALS__;
    useSettingsStore.setState({
      settings: defaultSettings(),
      loaded: false,
      loading: false,
      saving: false,
      error: null,
      errorContext: null,
      bannerDismissedFor: null,
    });
    useAppStore.setState({ repos: [], activeTabId: null, activeRepoId: null });
    useTrustStore.setState({ reports: {}, dismissed: {} });
  }
}

/** An open tab, which is what `accept` resolves a `repoId` into a root through. */
function seedTab(): void {
  useAppStore.setState({
    repos: [
      {
        kind: 'open',
        repoId: REPO_ID,
        path: REPO_ROOT,
        root: REPO_ROOT,
        name: 'demo',
        loading: false,
        error: null,
        snapshot: null,
      },
    ],
    activeTabId: REPO_ID,
    activeRepoId: REPO_ID,
  });
}

/** The refusal the shell answers a startup read with when the file is over the cap. */
const OVER_CAP = {
  code: 'settings.over_cap',
  messageKey: 'settings.over_cap',
  context: '2.4 MB > 1 MB',
};

function seedUnreadable(): void {
  useSettingsStore.setState({ loaded: false, error: OVER_CAP.messageKey, errorContext: OVER_CAP.context });
}

/** What `repo_dispatch` answers an `acceptTrust` command with. */
function acceptTrustAnswer(): TrustReportDto {
  return {
    executableKeys: [],
    hooksPresent: false,
    unsafeOwnership: false,
    restricted: false,
    trusted: true,
    auditUnavailable: true,
  };
}

test('accept: refuses to write over an unreadable settings document', async () => {
  seedTab();
  seedUnreadable();
  await withInvoke(async (cmd) => {
    if (cmd === 'repo_dispatch') return acceptTrustAnswer();
    // `accept` retries the read before it touches the document, and the honest answer
    // is the same refusal as at startup — the file did not get more readable because a
    // button was pressed. Answering it (rather than throwing) keeps the state the guard
    // actually reads.
    throw OVER_CAP;
  }, async () => {
    const result = await useTrustStore.getState().accept(REPO_ID);
    assert.equal(result.ok, false, 'a trust decision that never persisted is not a success');
    assert.equal(
      calls.some((call) => call.cmd === 'settings_save'),
      false,
      'settings_save must not run: the in-memory document is the built-in defaults plus one flag',
    );
    assert.equal(useSettingsStore.getState().settings.repositories[REPO_ROOT]?.trusted, true);
    // The in-memory flag staying set is the honest state, not a leak: the engine did
    // grant the session (`acceptTrust` ran), and the banner says the document is not in
    // effect. What must not happen is the *file* changing.
  });
});

test('the guard keeps the load’s refusal instead of inventing a write error', async () => {
  seedUnreadable();
  await withInvoke(async () => {
    throw new Error('nothing should be invoked');
  }, async () => {
    const saved = await useSettingsStore.getState().save();
    assert.equal(saved, false);
    const state = useSettingsStore.getState();
    // The banner reads exactly these two fields; overwriting the key with a generic
    // "cannot save" would replace the sentence that explains the whole situation.
    assert.equal(state.error, OVER_CAP.messageKey);
    assert.equal(state.errorContext, OVER_CAP.context, 'the size pair belongs with the key it fills');
  });
});

test('accept with a readable document still writes the flag to disk', async () => {
  seedTab();
  await withInvoke(async (cmd) => {
    if (cmd === 'repo_dispatch') return acceptTrustAnswer();
    if (cmd === 'settings_load') return defaultSettings();
    if (cmd === 'settings_save') return { ok: true };
    throw new Error(`unexpected command: ${cmd}`);
  }, async () => {
    // `accept` retries the load itself when the store never loaded — the ordinary
    // "first run, no document yet" path, which must keep working.
    useSettingsStore.setState({ loaded: false });
    const result = await useTrustStore.getState().accept(REPO_ID);
    assert.equal(result.ok, true);
    const save = calls.find((call) => call.cmd === 'settings_save');
    assert.ok(save, 'a readable session must persist the decision');
    const written = save!.args.settings as Settings;
    assert.equal(written.repositories[REPO_ROOT]?.trusted, true);
    // A successful write proves the document is writable *and* readable now, which is
    // what clears the banner for a session that started without a read.
    assert.equal(useSettingsStore.getState().loaded, true);
  });
});

test('replaceUnreadable is the escape hatch, and it is not the default', async () => {
  seedUnreadable();
  await withInvoke(async (cmd, args) => {
    if (cmd === 'settings_save') {
      assert.deepEqual((args.settings as Settings).appearance.theme, 'system');
      return { ok: true };
    }
    throw new Error(`unexpected command: ${cmd}`);
  }, async () => {
    const store = useSettingsStore.getState();
    assert.equal(await store.save(), false, 'a plain save stays guarded');
    assert.equal(await useSettingsStore.getState().save({ replaceUnreadable: true }), true);

    const state = useSettingsStore.getState();
    assert.equal(state.loaded, true, 'a document that was just written is a document that can be read');
    assert.equal(state.error, null);
    assert.equal(state.errorContext, null);
    assert.equal(calls.filter((call) => call.cmd === 'settings_save').length, 1, 'only the confirmed write ran');
  });
});

test('a write refusal from the engine keeps its key and interpolation', async () => {
  await withInvoke(async () => {
    throw { code: 'settings.io', messageKey: 'settings.io', context: 'D:/config/settings.json' };
  }, async () => {
    useSettingsStore.setState({ loaded: true });
    assert.equal(await useSettingsStore.getState().save(), false);
    const state = useSettingsStore.getState();
    assert.equal(state.error, 'settings.io');
    assert.equal(state.errorContext, 'D:/config/settings.json', 'the path is the sentence’s {{context}}');
    assert.equal(state.loaded, true, 'a failed write does not undo a known-good read');
  });
});
