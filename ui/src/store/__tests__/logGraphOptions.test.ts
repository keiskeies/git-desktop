/**
 * Graph Options (DESIGN §5.1): firstParent / noMerges are row-set filters that
 * the log walker applies before a page is returned. These tests pin the three
 * UI seams that would silently fail without a type error: the DTO stamp, the
 * filter identity key (which decides whether the fetch effect re-asks), and the
 * store's default/persisted state.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { filterOf } from '../../components/log/CommitListPane';
import { filterKeyOf, useLogStore } from '../logStore';

const NO_RANGE = {} as const;

test('filterOf stamps firstParent/noMerges only when true', () => {
  const plain = filterOf('', null, false, false, NO_RANGE, [], 'committer_time');
  assert.equal(plain.firstParent, undefined);
  assert.equal(plain.noMerges, undefined);
  assert.equal(filterOf('', null, false, false, NO_RANGE, [], 'committer_time', false, false).firstParent, undefined);

  const both = filterOf('fix', null, false, false, NO_RANGE, [], 'topo', true, true);
  assert.equal(both.firstParent, true);
  assert.equal(both.noMerges, true);
  assert.equal(both.sort, 'topo');

  const fpOnly = filterOf('', null, false, false, NO_RANGE, [], 'committer_time', true, false);
  assert.equal(fpOnly.firstParent, true);
  assert.equal(fpOnly.noMerges, undefined);
  const nmOnly = filterOf('', null, false, false, NO_RANGE, [], 'committer_time', false, true);
  assert.equal(nmOnly.firstParent, undefined);
  assert.equal(nmOnly.noMerges, true);
});

test('filterKeyOf separates filters differing only in a graph option', () => {
  const base = filterOf('fix', 'me', false, false, { since: 1, until: 2 }, ['src/a.ts'], 'committer_time');
  assert.notEqual(filterKeyOf({ ...base, firstParent: true }), filterKeyOf(base));
  assert.notEqual(filterKeyOf({ ...base, noMerges: true }), filterKeyOf(base));
  assert.notEqual(
    filterKeyOf({ ...base, firstParent: true, noMerges: true }),
    filterKeyOf({ ...base, firstParent: true }),
  );
  assert.notEqual(filterKeyOf({ ...base, firstParent: true }), filterKeyOf({ ...base, noMerges: true }));
});

test('filterKeyOf normalises a missing/false graph option to the same key', () => {
  const omitted = filterKeyOf({});
  assert.equal(filterKeyOf({ firstParent: false, noMerges: false }), omitted);
  assert.equal(filterKeyOf({ firstParent: false }), omitted);
  const withSort = filterKeyOf({ sort: 'topo' });
  assert.equal(filterKeyOf({ sort: 'topo', firstParent: false, noMerges: false }), withSort);
  assert.notEqual(withSort, omitted);
  // filterOf's default DTO and a legacy DTO lacking both fields share one key.
  assert.equal(filterKeyOf(filterOf('', null, false, false, NO_RANGE, [], 'committer_time')), filterKeyOf({ sort: 'committer_time' }));
});

test('store defaults graph options to false and each setter flips only itself', () => {
  const before = useLogStore.getState();
  const original = window.localStorage.getItem('ai-git.logOptions');
  assert.equal(before.firstParent, false);
  assert.equal(before.noMerges, false);
  try {
    before.setFirstParent(true);
    assert.equal(useLogStore.getState().firstParent, true);
    assert.equal(useLogStore.getState().noMerges, false);
    before.setNoMerges(true);
    assert.equal(useLogStore.getState().firstParent, true);
    assert.equal(useLogStore.getState().noMerges, true);
    before.setFirstParent(false);
    assert.equal(useLogStore.getState().firstParent, false);
    assert.equal(useLogStore.getState().noMerges, true);
    // Persistence: siblings are preserved when one setter writes the document.
    const stored = JSON.parse(window.localStorage.getItem('ai-git.logOptions') ?? '{}');
    assert.equal(stored.noMerges, true);
    assert.equal(stored.firstParent, false);
    assert.ok(stored.show, 'other persisted options survive a graph option write');
    assert.ok(stored.highlight, 'other persisted options survive a graph option write');
  } finally {
    before.setNoMerges(false);
    if (original === null) window.localStorage.removeItem('ai-git.logOptions');
    else window.localStorage.setItem('ai-git.logOptions', original);
  }
  assert.equal(useLogStore.getState().firstParent, false);
  assert.equal(useLogStore.getState().noMerges, false);
});

let probeSeq = 0;

/** A fresh logStore instance whose module body reads the seeded options. */
async function freshLogStore(seed: string | null): Promise<typeof useLogStore> {
  const key = 'ai-git.logOptions';
  if (seed === null) window.localStorage.removeItem(key);
  else window.localStorage.setItem(key, seed);
  probeSeq += 1;
  const mod = await import(`../logStore?graph-options=${probeSeq}`);
  return mod.useLogStore as typeof useLogStore;
}

test('a stored graph option is restored on load, absent fields default false', async () => {
  const original = window.localStorage.getItem('ai-git.logOptions');
  try {
    const restored = await freshLogStore(JSON.stringify({ firstParent: true, noMerges: true }));
    assert.equal(restored.getState().firstParent, true);
    assert.equal(restored.getState().noMerges, true);
    // Old profile documents (pre-Graph Options) still load and default to off.
    const legacy = await freshLogStore(JSON.stringify({ showGraph: false }));
    assert.equal(legacy.getState().firstParent, false);
    assert.equal(legacy.getState().noMerges, false);
    assert.equal(legacy.getState().showGraph, false);
    // A clean profile also defaults both options to off.
    const clean = await freshLogStore(null);
    assert.equal(clean.getState().firstParent, false);
    assert.equal(clean.getState().noMerges, false);
  } finally {
    if (original === null) window.localStorage.removeItem('ai-git.logOptions');
    else window.localStorage.setItem('ai-git.logOptions', original);
  }
});
