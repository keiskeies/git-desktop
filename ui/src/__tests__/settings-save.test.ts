/**
 * P2-3 / P2-4: the settings autosave must fail loudly and be retryable, and 取消 must
 * undo what the debounce already put on disk (not just the in-memory form).
 *
 * These drive the store like the dialog and the appearance writers do: a patch
 * schedules the real 600 ms debounce, and the assertions read what reaches
 * `settings_save` as well as the store state the dialog renders.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { defaultSettings, type Settings } from '../api/types';
import { useAppStore } from '../store/appStore';
import { useSettingsStore } from '../store/settingsStore';

type InvokeHandler = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;
type Call = { cmd: string; args: Record<string, unknown> };

let calls: Call[] = [];

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function waitUntil(check: () => boolean, what: string, timeoutMs = 3000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!check()) {
    if (Date.now() > deadline) throw new Error('timed out waiting for ' + what);
    await sleep(10);
  }
}

function seedLoaded(settings: Settings = defaultSettings()): void {
  useSettingsStore.setState({
    settings,
    loaded: true,
    loading: false,
    saving: false,
    error: null,
    errorContext: null,
    bannerDismissedFor: null,
    saveError: null,
    saveErrorContext: null,
  });
  useAppStore.setState({ repos: [], activeTabId: null, activeRepoId: null });
}

function saveCalls(): Settings[] {
  return calls
    .filter((call) => call.cmd === 'settings_save')
    .map((call) => call.args.settings as Settings);
}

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
    // A test that failed before its timer fired must not leave a debounce behind:
    // `loaded = false` at the timer's read is the guard's own "never write" path.
    useSettingsStore.setState({ loaded: false });
    delete win.window.__TAURI_INTERNALS__;
    useSettingsStore.setState({
      settings: defaultSettings(),
      loaded: false,
      loading: false,
      saving: false,
      error: null,
      errorContext: null,
      bannerDismissedFor: null,
      saveError: null,
      saveErrorContext: null,
    });
    useAppStore.setState({ repos: [], activeTabId: null, activeRepoId: null });
  }
}

const IO_REFUSAL = { code: 'settings.io', messageKey: 'settings.io', context: 'D:/config/settings.json' };

test('a debounced settings_save refusal is visible in saveError, not error, and retrySave sends the current document again', async () => {
  let fail = true;
  await withInvoke(async (cmd) => {
    if (cmd === 'settings_save') {
      if (fail) throw IO_REFUSAL;
      return { ok: true };
    }
    throw new Error('unexpected command: ' + cmd);
  }, async () => {
    seedLoaded();
    useSettingsStore.getState().patch((current) => ({
      ...current,
      appearance: { ...current.appearance, density: 'comfortable' },
    }));
    await waitUntil(() => useSettingsStore.getState().saveError !== null, 'the autosave refusal');

    let state = useSettingsStore.getState();
    assert.equal(state.saveError, 'settings.io', 'the autosave refusal has its own visible key');
    assert.equal(state.saveErrorContext, 'D:/config/settings.json', 'its context rides beside it');
    assert.equal(state.error, null, 'the document-read refusal is not hijacked by a write failure');
    assert.equal(state.errorContext, null);
    assert.equal(state.loaded, true, 'a known-good read is still a known-good read');
    assert.equal(saveCalls().length, 1);

    fail = false;
    assert.equal(await useSettingsStore.getState().retrySave(), true, 'the retry succeeds once the disk accepts it');
    state = useSettingsStore.getState();
    assert.equal(state.saveError, null, 'a successful retry clears the failure');
    assert.equal(state.saveErrorContext, null);
    assert.equal(saveCalls().length, 2, 'the retry re-sent the document');
    assert.equal(saveCalls()[1].appearance.density, 'comfortable', 'the retry sends what the user chose');
  });
});

test('a failed retrySave keeps the failure visible without turning it into a document-read banner', async () => {
  await withInvoke(async (cmd) => {
    if (cmd === 'settings_save') throw IO_REFUSAL;
    throw new Error('unexpected command: ' + cmd);
  }, async () => {
    seedLoaded();
    useSettingsStore.setState({ saveError: 'settings.io', saveErrorContext: 'D:/config/settings.json' });
    assert.equal(await useSettingsStore.getState().retrySave(), false);
    const state = useSettingsStore.getState();
    assert.equal(state.saveError, 'settings.io');
    assert.equal(state.saveErrorContext, 'D:/config/settings.json');
    assert.equal(state.error, null, 'retrySave never writes the read-refusal pair the banner reads');
  });
});

test('cancelling before the debounce fires clears the timer and writes the baseline back instead of the edit', async () => {
  await withInvoke(async (cmd) => {
    if (cmd === 'settings_save') return { ok: true };
    throw new Error('unexpected command: ' + cmd);
  }, async () => {
    const baseline = defaultSettings();
    seedLoaded(baseline);
    useSettingsStore.getState().patch((current) => ({
      ...current,
      appearance: { ...current.appearance, density: 'comfortable' },
    }));
    assert.equal(useAppStore.getState().density, 'comfortable', 'the live look moved before cancel');

    assert.equal(await useSettingsStore.getState().cancelChanges(baseline), true);
    assert.deepEqual(useSettingsStore.getState().settings, baseline, 'the form is back on the baseline');
    assert.equal(useAppStore.getState().density, baseline.appearance.density, 'the look rolled back');
    assert.equal(saveCalls().length, 1, 'cancel writes the baseline back once');
    assert.equal(saveCalls()[0].appearance.density, baseline.appearance.density);

    await sleep(750);
    assert.equal(saveCalls().length, 1, 'the cleared debounce never lands the cancelled edit');
    assert.equal(useSettingsStore.getState().settings.appearance.density, baseline.appearance.density);
  });
});

test('cancelling while a save is in flight waits for it and leaves the baseline as the last write', async () => {
  let releaseFirst: ((value: unknown) => void) | null = null;
  let firstStarted = false;
  await withInvoke(async (cmd) => {
    if (cmd !== 'settings_save') throw new Error('unexpected command: ' + cmd);
    if (!firstStarted) {
      firstStarted = true;
      return await new Promise((_resolve, reject) => {
        releaseFirst = () => reject(IO_REFUSAL);
      });
    }
    return { ok: true };
  }, async () => {
    const baseline = defaultSettings();
    seedLoaded(baseline);
    useSettingsStore.getState().patch((current) => ({
      ...current,
      appearance: { ...current.appearance, density: 'comfortable' },
    }));
    await waitUntil(() => firstStarted, 'the first debounced save');

    // The first request has not answered yet; cancel must not race it. It queues
    // the baseline behind it, and the late refusal of the old edit is ignored.
    const cancel = useSettingsStore.getState().cancelChanges(baseline);
    assert.equal(saveCalls().length, 1, 'the baseline write waits for the in-flight request');
    releaseFirst!(undefined);
    assert.equal(await cancel, true);

    assert.equal(saveCalls().length, 2, 'the baseline write follows the in-flight one');
    assert.equal(saveCalls()[1].appearance.density, baseline.appearance.density, 'last write on the wire is the baseline');
    const state = useSettingsStore.getState();
    assert.equal(state.saveError, null, 'the late refusal of the cancelled edit is not shown');
    assert.equal(state.error, null);
    assert.deepEqual(state.settings, baseline);
  });
});

test('cancelling after a read failure rolls back only memory and look and never writes defaults over the unreadable file', async () => {
  await withInvoke(async (cmd) => {
    throw new Error('unexpected command: ' + cmd);
  }, async () => {
    const baseline = defaultSettings();
    seedLoaded(baseline);
    useSettingsStore.setState({ loaded: false, error: 'settings.over_cap', errorContext: '2.4 MB > 1 MB' });
    useSettingsStore.getState().patch((current) => ({
      ...current,
      appearance: { ...current.appearance, density: 'comfortable' },
    }));
    assert.equal(await useSettingsStore.getState().cancelChanges(baseline), false);
    assert.equal(saveCalls().length, 0, 'no settings_save while the document is unreadable');
    assert.equal(useSettingsStore.getState().settings.appearance.density, baseline.appearance.density);
    assert.equal(useAppStore.getState().density, baseline.appearance.density);
    assert.equal(useSettingsStore.getState().error, 'settings.over_cap', 'the read refusal the banner shows is kept');
    assert.equal(useSettingsStore.getState().errorContext, '2.4 MB > 1 MB');
  });
});
