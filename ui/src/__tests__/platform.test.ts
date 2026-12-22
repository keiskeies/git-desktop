/**
 * Unit tests for the OS-persona rendering in `lib/platform.ts` (DESIGN.md 2.12.1
 * 「快捷键由命令注册表统一提供并按平台显示（Windows/Linux = Ctrl，macOS = Cmd）」,
 * DESIGN.md 2.12.1, acceptance DESIGN.md 2.12.9).
 *
 * `IS_MAC`/`IS_WINDOWS` are computed at MODULE SCOPE from the bare `navigator`,
 * so one import can only ever report one OS. Every test therefore swaps
 * `navigator` for an OS persona and loads a fresh module instance through the
 * `?fresh=` query buster (the same mechanism stores.test.ts:46 uses for stores)
 * — which is exactly the contract under test: change the OS input, the rendered
 * label changes. A static import would freeze the first persona forever and the
 * assertion could never fail on a hard-coded label.
 *
 * Persona strings are real: the Windows UA is the measured UA of the Chromium 158
 * engine the app ships in (.tmp/lanec-editmenu/engine-probe.log); the others are
 * the standard navigator spellings of those OSes.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

interface PlatformModule {
  IS_MAC: boolean;
  IS_WINDOWS: boolean;
  hostPlatform(): string;
  displayShortcut(shortcut: string): string;
}

interface Persona {
  platform: string;
  userAgent: string;
}

const WINDOWS: Persona = {
  // Measured UA of the shipped engine family (engine-probe.log header).
  platform: 'Win32',
  userAgent:
    'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36',
};

const MACOS: Persona = {
  platform: 'MacIntel',
  userAgent:
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36',
};

const LINUX: Persona = {
  platform: 'Linux x86_64',
  userAgent:
    'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36',
};

const IPHONE: Persona = {
  platform: 'iPhone',
  userAgent:
    'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1',
};

/**
 * Installs `persona` as `globalThis.navigator`, imports a fresh copy of
 * platform.ts under it, and restores whatever Node had before — Node 24 ships a
 * native (configurable) `navigator` getter, and platform.ts must also survive its
 * total absence, hence the `undefined` persona.
 */
async function withPersona(persona: Persona | undefined, run: (platform: PlatformModule) => void): Promise<void> {
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  const g = globalThis as { navigator?: unknown };
  try {
    if (persona === undefined) delete g.navigator;
    else Object.defineProperty(g, 'navigator', { value: persona, configurable: true, writable: true });
    // Template specifier => dynamic import => a distinct URL per call, so the
    // module body (the IS_MAC computation) really re-runs.
    const fresh = (await import(`../lib/platform?fresh=${Date.now()}`)) as PlatformModule;
    run(fresh);
  } finally {
    if (previous) Object.defineProperty(g, 'navigator', previous);
    else delete g.navigator;
  }
}

test('Windows persona: labels stay Ctrl, host platform is windows', async () => {
  await withPersona(WINDOWS, (platform) => {
    assert.equal(platform.IS_MAC, false);
    assert.equal(platform.IS_WINDOWS, true);
    assert.equal(platform.hostPlatform(), 'windows');
    // DESIGN.md 2.12.1 — Windows/Linux render Ctrl.
    assert.equal(platform.displayShortcut('Ctrl+Z'), 'Ctrl+Z');
    assert.equal(platform.displayShortcut('Ctrl+Shift+Z'), 'Ctrl+Shift+Z');
  });
});

test('macOS persona: the SAME input now renders Cmd (labels track the OS, not a literal)', async () => {
  await withPersona(MACOS, (platform) => {
    assert.equal(platform.IS_MAC, true);
    assert.equal(platform.IS_WINDOWS, false);
    assert.equal(platform.hostPlatform(), 'posix');
    // The contract-5 probe: identical call, different OS input, different label.
    assert.equal(platform.displayShortcut('Ctrl+Z'), 'Cmd+Z');
    assert.equal(platform.displayShortcut('Ctrl+Shift+Z'), 'Cmd+Shift+Z');
  });
});

test('Linux persona: Ctrl spelling, posix file-system lane', async () => {
  await withPersona(LINUX, (platform) => {
    assert.equal(platform.IS_MAC, false);
    assert.equal(platform.IS_WINDOWS, false);
    assert.equal(platform.hostPlatform(), 'posix');
    assert.equal(platform.displayShortcut('Ctrl+C'), 'Ctrl+C');
  });
});

test('iOS/iPadOS share the Cmd convention (platform.ts:2 matches iphone|ipad too)', async () => {
  await withPersona(IPHONE, (platform) => {
    assert.equal(platform.IS_MAC, true);
    assert.equal(platform.displayShortcut('Ctrl+A'), 'Cmd+A');
  });
});

test('no navigator at all: nothing is guessed, nothing throws', async () => {
  // platform.ts:1-2 guards with `typeof navigator !== 'undefined'`: a renderer
  // without a navigator reports neither OS and keeps the neutral Ctrl spelling.
  await withPersona(undefined, (platform) => {
    assert.equal(platform.IS_MAC, false);
    assert.equal(platform.IS_WINDOWS, false);
    assert.equal(platform.hostPlatform(), 'posix');
    assert.equal(platform.displayShortcut('Ctrl+Z'), 'Ctrl+Z');
  });
});

test('OS matching is case-insensitive and the Ctrl rewrite is global', async () => {
  await withPersona({ platform: 'MACINTOSH', userAgent: 'SomeBrowser/1.0' }, (platform) => {
    assert.equal(platform.IS_MAC, true);
    // Every `Ctrl` token in a multi-accelerator label becomes Cmd (the /g flag);
    // a non-bounded match is impossible to produce from real accelerators, but
    // the word boundary also keeps words like "Control" untouched.
    assert.equal(platform.displayShortcut('Ctrl+Z, Ctrl+A'), 'Cmd+Z, Cmd+A');
    assert.equal(platform.displayShortcut('Control+Z'), 'Control+Z');
  });
});
