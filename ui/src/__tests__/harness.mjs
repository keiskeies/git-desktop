/**
 * Shared runtime shim for the unit tests (`npm test` = node --test + scripts/test-loader.mjs).
 *
 * The modules under test were written for a browser: they reach for
 * `window.localStorage`, `window.setTimeout` and friends directly. Node has no
 * window, so this installs the exact surface those modules use — nothing else.
 * Tests import this file before (or alongside) any app module; because ESM
 * imports are hoisted, the safe form is `import '../__tests__/harness.mjs'` as
 * the first import of each test file.
 *
 * The browser-only globals here are deliberately *not* shimmed, so a module
 * that touches them at import time fails loudly instead of silently half-working:
 * Tauri IPC in particular (@tauri-apps/api/core reads window.__TAURI_INTERNALS__
 * only when invoke() is *called*, never at import time) is exercised through
 * pure functions, and the tests never trigger a real invoke.
 */

const store = new Map();

const localStorage = {
  getItem: (key) => (store.has(key) ? store.get(key) : null),
  setItem: (key, value) => void store.set(String(key), String(value)),
  removeItem: (key) => void store.delete(key),
  clear: () => store.clear(),
  key: (index) => [...store.keys()][index] ?? null,
  get length() {
    return store.size;
  },
};

/**
 * The media features the shims report. Tests that care about a system preference
 * set the flag before calling the code under test — the browser reports these
 * per query, so the map is keyed by query string and an unknown query reports
 * `false` (a feature the test never asked about is off, never guessed).
 */
const mediaFeatures = new Map();

/**
 * Timers Node already has, boxed the way `window.setTimeout` returns them.
 */
const windowShim = {
  localStorage,
  setTimeout: (fn, ms) => setTimeout(fn, ms),
  clearTimeout: (id) => clearTimeout(id),
  setInterval: (fn, ms) => setInterval(fn, ms),
  clearInterval: (id) => clearInterval(id),
  addEventListener: () => {},
  removeEventListener: () => {},
  dispatchEvent: () => true,
  CustomEvent: class CustomEvent {
    constructor(type, init) {
      this.type = type;
      Object.assign(this, init);
    }
  },
  matchMedia: (query) => ({
    media: query,
    get matches() {
      return mediaFeatures.get(query) === true;
    },
    addEventListener: () => {},
    removeEventListener: () => {},
  }),
  devicePixelRatio: 1,
  innerWidth: 1280,
  innerHeight: 800,
};

const g = globalThis;
if (g.window === undefined) g.window = windowShim;
if (g.self === undefined) g.self = g.window;
if (g.document === undefined) {
  g.document = {
    // `dataset` is a plain object here: the code under test only assigns and
    // deletes single keys (`applyHighContrastAttr`, main.tsx's theme bootstrap),
    // and the DOM's Proxy/attribute reflection is exactly what the tests must
    // not depend on. Deleting a key therefore has to be observable, which a
    // `set: undefined` shim would hide.
    documentElement: {
      lang: '',
      dataset: {},
      style: { setProperty: () => {}, getPropertyValue: () => '' },
    },
    addEventListener: () => {},
    removeEventListener: () => {},
    hidden: false,
    createElement: () => ({ style: {}, setAttribute: () => {} }),
  };
}
if (g.navigator === undefined) g.navigator = { language: 'en-US', platform: 'Win32' };

// `testStorage` is the Storage-shaped facade (getItem/setItem/removeItem),
// not the raw Map — tests seed and assert with Storage call signatures.
export { localStorage as testLocalStorage, localStorage as testStorage };

/** Reports `query` as matched/unmatched to `window.matchMedia`. */
export function setMediaFeature(query, matches) {
  if (matches) mediaFeatures.set(query, true);
  else mediaFeatures.delete(query);
}

