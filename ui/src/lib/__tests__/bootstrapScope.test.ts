/**
 * Bootstrap scope (2.13.3 启动恢复 × 2.13.1 作用域): the *first* appearance
 * push of a run must already resolve against the repository the user left,
 * not paint the global document and repaint when the engine opens the tab
 * (the global-then-override flash). The decision is pure -- live root, else
 * the session document's active path, matched against the document's own
 * `repositories` keys through `samePath` -- so the contract lives here; the
 * two structural assertions pin that settingsStore and App.tsx actually route
 * through it (the house pattern for guarantees the compiler cannot express).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { defaultSettings, type Settings } from '../../api/types';
import { bootstrapAppearanceScope, effectiveAppearance, overrideScopeForPath } from '../settingsScope';
import { readSession, SESSION_SCHEMA_VERSION, writeSession } from '../session';

/** The canonical root as the engine would report it (and key the document with). */
const CANON = 'C:/repos/alpha';

function doc(entries: Settings['repositories']): Settings {
  const base = defaultSettings();
  return { ...base, repositories: entries };
}

test('live root wins: a session left on another repository must not steer the first paint', () => {
  const settings = doc({ [CANON]: { theme: 'dark' }, 'C:/repos/beta': { theme: 'light' } });
  // The engine already answered for alpha (live root); the session names beta.
  assert.equal(bootstrapAppearanceScope(settings, CANON, 'C:/repos/beta'), CANON);
  // Live root wins even without a record: alpha is what the user is looking at.
  const plain = doc({ 'C:/repos/beta': { theme: 'light' } });
  assert.equal(bootstrapAppearanceScope(plain, CANON, 'C:/repos/beta'), null);
});

test('an overridden session path cannot leak its scope to a non-overridden live root', () => {
  // "Open, but not overridden" answers null -- inventing a scope from a stale
  // session document would be a made-up precedence this module forbids.
  const settings = doc({ [CANON]: { uiScale: 1.5 } });
  assert.equal(bootstrapAppearanceScope(settings, 'C:/plain/repo', CANON), null);
});

test('session active path resolves against the document, exact spelling and drifted spelling alike', () => {
  const settings = doc({ [CANON]: { theme: 'dark' } });
  assert.equal(bootstrapAppearanceScope(settings, null, CANON), CANON);
  // The session stores the path as the user's shell spelled it; the document is
  // keyed by the engine's canonical root. 4.6: same folder, four spellings.
  assert.equal(bootstrapAppearanceScope(settings, null, 'c:\\repos\\alpha\\'), CANON);
  assert.equal(overrideScopeForPath(settings, 'C:\\repos\\alpha'), CANON);
});

test('no live root and no session answer is the global document', () => {
  const settings = doc({ [CANON]: { theme: 'dark' } });
  assert.equal(bootstrapAppearanceScope(settings, null, null), null);
  // A session tab the document carries no record for has never been overridden.
  assert.equal(bootstrapAppearanceScope(settings, null, 'C:/repos/never-overridden'), null);
});

test('readSession composes: a seeded session document resolves to the canonical key', () => {
  writeSession({
    version: SESSION_SCHEMA_VERSION,
    tabs: [
      { path: 'c:\\repos\\alpha', name: 'alpha', lastActive: 2 },
      { path: 'C:/repos/beta', name: 'beta', lastActive: 1 },
    ],
    activePath: 'c:\\repos\\alpha',
  });
  const activePath = readSession().activePath;
  assert.equal(activePath, 'c:\\repos\\alpha');
  const scope = bootstrapAppearanceScope(doc({ [CANON]: { theme: 'dark' } }), null, activePath);
  assert.equal(scope, CANON);
  // The point of resolving the scope this early: the scoped resolution at the
  // first push carries the override -- theme and uiScale both.
  const overridden = doc({ [CANON]: { theme: 'dark', uiScale: 1.5 } });
  const resolved = effectiveAppearance(overridden, scope);
  assert.equal(resolved.theme, 'dark');
  assert.equal(resolved.uiScale, 1.5);
});

test('settingsStore source: the bootstrap push derives its scope behind the 会话恢复 gate', () => {
  // Gate parity with App.tsx's restore effect: with restoreSession off nothing
  // opens the session tab, so its override must not be honored at bootstrap.
  const src = fs.readFileSync(path.resolve(import.meta.dirname, '../../store/settingsStore.ts'), 'utf8');
  const code = src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  assert.equal(code.split('bootstrapAppearanceScope(').length - 1, 1);
  assert.match(code, /loaded\.behavior\.restoreSession \? readSession\(\)\.activePath : null/);
});

test('App source: the scope-sync effect waits for the settings document to settle', () => {
  // Pushing the default document before load() answers clobbers the pre-paint
  // cache frame main.tsx applied; the guard is what prevents it.
  const src = fs.readFileSync(path.resolve(import.meta.dirname, '../../App.tsx'), 'utf8');
  const code = src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  const at = code.indexOf('syncAppearanceForScope(');
  assert.ok(at > 0, 'App.tsx keeps exactly one sync call site');
  assert.equal(code.split('syncAppearanceForScope(').length - 1, 1);
  const before = code.slice(Math.max(0, at - 400), at);
  assert.match(before, /if \(!loaded && error === null\) return;/);
});
