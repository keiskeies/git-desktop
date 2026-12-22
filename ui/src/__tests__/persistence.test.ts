/**
 * Unit tests for the persistence layer and the pure logic around it: the
 * storage primitives, the session document (including the bounded,
 * corruption-tolerant restore trim), the debounced draft store, and the
 * per-repository layout overrides. No zustand, no React, no Tauri IPC —
 * scripts/test-loader.mjs runs these under `node --test` with the DOM shim
 * from ../harness.mjs.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { testStorage } from '../__tests__/harness.mjs';
import { readJson, writeJson, readString, writeString } from '../lib/storage';
import {
  pickRestoreTabs,
  readSession,
  SESSION_SCHEMA_VERSION,
  writeSession,
  type SessionTab,
} from '../lib/session';
import {
  DRAFT_SAVE_DEBOUNCE_MS,
  DRAFT_SCHEMA_VERSION,
  flushDraft,
  hasDraft,
  readDraft,
  scheduleDraftSave,
} from '../lib/drafts';
import {
  clampLayoutSizes,
  normalizeLayoutOverrides,
  removeOverride,
  resolveLayout,
  writeLayoutOverride,
  type LayoutBoundsTable,
} from '../lib/scopeOverrides';

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

test('storage: writeJson/readJson roundtrip, fallbacks, and corrupt payloads', () => {
  writeJson('t.roundtrip', { a: 1, b: [2, 3] });
  assert.deepEqual(readJson('t.roundtrip', null), { a: 1, b: [2, 3] });
  // A key that was never written reads back as the caller's fallback.
  assert.equal(readJson('t.absent', 'fallback'), 'fallback');
  // A hand-corrupted JSON payload must not throw — callers rely on the fallback.
  testStorage.setItem('t.corrupt', '{oops');
  assert.equal(readJson('t.corrupt', 'fallback'), 'fallback');
  writeString('t.plain', 'value');
  assert.equal(readString('t.plain', 'other'), 'value');
  assert.equal(readString('t.missing', 'other'), 'other');
});

test('session: corrupt JSON and wrong-version documents are discarded, not guessed at', () => {
  testStorage.setItem('ai-git.session', '{oops');
  const corrupt = readSession();
  assert.deepEqual(corrupt, { version: SESSION_SCHEMA_VERSION, tabs: [], activePath: null });

  writeJson('ai-git.session', {
    version: SESSION_SCHEMA_VERSION + 99,
    tabs: [{ path: 'C:/ghost', name: 'ghost', lastActive: 1 }],
    activePath: 'C:/ghost',
  });
  const future = readSession();
  assert.equal(future.tabs.length, 0);
  assert.equal(future.activePath, null);
});

test('session: readSession dedupes tabs, derives names, and validates activePath', () => {
  writeJson('ai-git.session', {
    version: SESSION_SCHEMA_VERSION,
    tabs: [
      { path: 'C:/repo/a', name: 'A', lastActive: 5 },
      { path: 'C:/repo/b' },
      { path: 'C:/repo/a', name: 'dup', lastActive: 9 },
      { name: 'no path at all' },
    ],
    activePath: 'C:/not-in-tabs',
  });
  const session = readSession();
  // The duplicate collapses onto the first entry; the nameless path gets a
  // derived label; the entry without a path is dropped entirely.
  assert.deepEqual(session.tabs.map((tab) => tab.path), ['C:/repo/a', 'C:/repo/b']);
  assert.equal(session.tabs[0].name, 'A');
  assert.equal(session.tabs[1].name, 'b');
  assert.equal(session.tabs[1].lastActive, 0);
  // An activePath that names no surviving tab is dropped, never kept as a ghost.
  assert.equal(session.activePath, null);

  writeSession({
    version: SESSION_SCHEMA_VERSION,
    tabs: [{ path: 'C:/repo/c', name: 'C', lastActive: 7 }],
    activePath: 'C:/repo/c',
  });
  const round = readSession();
  assert.equal(round.activePath, 'C:/repo/c');
  assert.equal(round.tabs[0].name, 'C');
});

function tab(path: string, lastActive: number): SessionTab {
  return { path, name: path, lastActive };
}

test('session: pickRestoreTabs enforces the limit and keeps the active tab', () => {
  const tabs = [tab('t1', 1), tab('t2', 2), tab('t3', 3), tab('t4', 4), tab('t5', 5)];
  assert.deepEqual(pickRestoreTabs({ version: 1, tabs, activePath: 't3' }, 0), []);
  assert.deepEqual(pickRestoreTabs({ version: 1, tabs, activePath: 't3' }, -1), []);
  // Under the limit everything survives untouched.
  assert.equal(pickRestoreTabs({ version: 1, tabs, activePath: 't3' }, 5).length, 5);

  // Over the limit: exactly `limit` tabs, the active one always among them,
  // the rest by recency, and the result in original strip order.
  const picked = pickRestoreTabs({ version: 1, tabs, activePath: 't1' }, 3);
  assert.deepEqual(picked.map((entry) => entry.path), ['t1', 't4', 't5']);

  // A stale activePath (no matching tab) still occupies its slot in the keep
  // set, so one budget unit is spent on the ghost: only t4/t5 survive. This is
  // defensive-only — readSession drops a stale activePath before anything
  // reaches this function — but the limit contract (never more than `limit`)
  // holds either way.
  const stale = pickRestoreTabs({ version: 1, tabs, activePath: 'gone' }, 3);
  assert.deepEqual(stale.map((entry) => entry.path), ['t4', 't5']);
  assert.ok(stale.length <= 3);
});

test('drafts: a store from a newer schema version is discarded, corrupt text included', () => {
  testStorage.setItem(
    'ai-git.drafts',
    JSON.stringify({ version: DRAFT_SCHEMA_VERSION + 42, drafts: { '/repo': { message: 'ghost', updatedAt: 1 } } }),
  );
  assert.equal(readDraft('/repo'), '');
  assert.equal(hasDraft('/repo'), false);
  testStorage.setItem('ai-git.drafts', '{oops');
  assert.equal(readDraft('/repo'), '');
});

test('drafts: flush writes through the debounce and the document keeps its schema version', () => {
  scheduleDraftSave('/repo', 'draft A');
  // Pending: the marker is on, but nothing has been written yet.
  assert.equal(hasDraft('/repo'), true);
  assert.equal(readDraft('/repo'), '');
  flushDraft('/repo');
  assert.equal(readDraft('/repo'), 'draft A');
  const raw = testStorage.getItem('ai-git.drafts');
  const parsed = raw ? JSON.parse(raw) : null;
  assert.equal(parsed.version, DRAFT_SCHEMA_VERSION);
  assert.equal(parsed.drafts['/repo'].message, 'draft A');
});

test('drafts: an empty message clears immediately, a re-typed one stores the latest text', async () => {
  // Deliberate clearing cannot be lost inside the debounce window.
  scheduleDraftSave('/repo', '');
  assert.equal(readDraft('/repo'), '');
  assert.equal(hasDraft('/repo'), false);

  // Re-arm the timer mid-debounce: the timer callback must persist the newest
  // queued message, not the one its closure captured (drafts.ts comment
  // "Writing what this closure captured would store an older draft").
  scheduleDraftSave('/other', 'first');
  await sleep(100);
  scheduleDraftSave('/other', 'second');
  await sleep(DRAFT_SAVE_DEBOUNCE_MS + 150);
  assert.equal(readDraft('/other'), 'second');

  // A message equal to what is stored schedules nothing new; hasDraft stays on
  // from the on-disk copy (it counts disk OR pending — the tab marker).
  scheduleDraftSave('/other', 'second');
  assert.equal(hasDraft('/other'), true);
  assert.equal(readDraft('/other'), 'second');
});

const defaults = {
  commitWidth: 360,
  gitLogHeight: 340,
  branchColWidth: 260,
  detailsColWidth: 340,
  messageHeight: 120,
  detailFilesHeight: 140,
};
const bounds: LayoutBoundsTable = {
  commitWidth: { min: 280, max: 560 },
  gitLogHeight: { min: 220, max: 600 },
  branchColWidth: { min: 200, max: 420 },
  detailsColWidth: { min: 280, max: 520 },
  messageHeight: { min: 72, max: 300 },
  detailFilesHeight: { min: 84, max: 480 },
};

test('layout overrides: clampLayoutSizes fixes every hostile value into bounds', () => {
  assert.deepEqual(clampLayoutSizes(null, defaults, bounds), defaults);
  assert.deepEqual(clampLayoutSizes('nonsense', defaults, bounds), defaults);
  const clamped = clampLayoutSizes(
    { commitWidth: 9999, gitLogHeight: 1, branchColWidth: 260.6, detailsColWidth: 'x', messageHeight: Number.NaN, detailFilesHeight: -5 },
    defaults,
    bounds,
  );
  assert.equal(clamped.commitWidth, 560);
  assert.equal(clamped.gitLogHeight, 220);
  assert.equal(clamped.branchColWidth, 261);
  // A non-number stays the default rather than becoming a string in a number slot.
  assert.equal(clamped.detailsColWidth, 340);
  assert.equal(clamped.messageHeight, 120);
  // A negative drag value lands on the floor, not on 0 (the list would vanish).
  assert.equal(clamped.detailFilesHeight, 84);
});

test('layout overrides: malformed documents degrade to no override, and a stale stamp evicts first', () => {
  const map = normalizeLayoutOverrides(
    {
      good: { sizes: { commitWidth: 500 }, touchedAt: 7 },
      noSizes: { touchedAt: 9 },
      'stampless': { sizes: { commitWidth: 300 } },
    },
    defaults,
    bounds,
    10,
  );
  assert.equal(Object.keys(map).length, 2);
  assert.equal(map.good.sizes.commitWidth, 500);
  // An undated entry is the least certain one, so it is dated 0 (first out).
  assert.equal(map.stampless.touchedAt, 0);
  assert.deepEqual(normalizeLayoutOverrides([1, 2], defaults, bounds, 10), {});

  // Cap of 1 must evict the least recently touched entry.
  const capped = normalizeLayoutOverrides(
    { old: { sizes: { commitWidth: 300 }, touchedAt: 1 }, fresh: { sizes: { commitWidth: 310 }, touchedAt: 2 } },
    defaults,
    bounds,
    1,
  );
  assert.deepEqual(Object.keys(capped), ['fresh']);
});

test('layout overrides: equal-to-global writes drop the entry, resolve prefers the override', () => {
  const write = { defaults, bounds, global: defaults, now: 100, cap: 10 };
  let map = writeLayoutOverride({}, 'R', { ...defaults, commitWidth: 500 }, write);
  assert.equal(map.R.sizes.commitWidth, 500);
  assert.equal(map.R.touchedAt, 100);
  // Clamping happens on the write path too.
  map = writeLayoutOverride(map, 'R', { ...defaults, commitWidth: 9999 }, write);
  assert.equal(map.R.sizes.commitWidth, 560);
  // Dragging every value back to the global default removes the entry.
  map = writeLayoutOverride(map, 'R', { ...defaults }, write);
  assert.equal('R' in map, false);

  const withOverride = { Q: { sizes: { ...defaults, commitWidth: 450 }, touchedAt: 1 } };
  assert.equal(resolveLayout(withOverride, 'Q', defaults).commitWidth, 450);
  assert.equal(resolveLayout(withOverride, null, defaults), defaults);
  assert.equal(resolveLayout(withOverride, 'unknown', defaults), defaults);

  // removeOverride answers with the same reference when nothing was there —
  // the store relies on that identity to skip a storage write.
  assert.equal(removeOverride(withOverride, 'absent'), withOverride);
  const removed = removeOverride(withOverride, 'Q');
  assert.deepEqual(removed, {});
});
