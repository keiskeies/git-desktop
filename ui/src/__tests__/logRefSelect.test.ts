/**
 * Contract guards for `lib/logRefSelect` — the ref identity behind the Log's
 * branch selection. Pure functions, no DOM, the branchSelect.test.ts way.
 *
 * These pin the two user-visible lies the ref keys exist to kill:
 *  1. two refs sharing one tip must stay INDEPENDENT selections (distinct keys)
 *     while seeding ONE engine root (deduped oids);
 *  2. a ref that moves (or vanishes) must be detectable through the key: the
 *     key is stable and the resolution re-reads the live tree, so the pane can
 *     tell "moved" (key resolves elsewhere) from "deleted" (key is `missing`).
 * Plus the HEAD rule: attached → the branch's own key; detached → the raw oid,
 * which the resolver answers with itself.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { headRefKey, localRefKey, remoteRefKey, resolveRefKeys, tagRefKey } from '../lib/logRefSelect';
import type { BranchTreeDto } from '../api/types';

/** main and origin/main share a tip (the synced case); dev-notes shares local dev's tip. */
const TREE: BranchTreeDto = {
  head: 'aaaa1111',
  local: [
    { name: 'main', id: 'aaaa1111', isHead: true },
    { name: 'dev', id: 'bbbb2222', isHead: false, upstream: { remote: 'origin', branch: 'dev' } },
  ],
  remotes: [
    {
      remote: 'origin',
      branches: [
        { name: 'main', id: 'aaaa1111', isHead: false },
        { name: 'dev', id: 'cccc3333', isHead: false },
      ],
    },
  ],
  tags: [
    { name: 'v1.0', id: 'eeee5555' },
    { name: 'dev-notes', id: 'bbbb2222' },
  ],
};

test('key shapes: prefixed, distinct per ref, and distinct at a shared tip', () => {
  assert.equal(localRefKey('main'), 'local:main');
  assert.equal(remoteRefKey('origin', 'main'), 'remote:origin/main');
  assert.equal(tagRefKey('v1.0'), 'tag:v1.0');
  // The defect this scheme kills: main and synced origin/main are ONE oid but
  // must be two keys, or one checkbox lights two rows.
  assert.notEqual(localRefKey('main'), remoteRefKey('origin', 'main'));
  // And a local branch vs a tag at the same tip (dev / dev-notes at bbbb2222).
  assert.notEqual(localRefKey('dev'), tagRefKey('dev-notes'));
});

test('resolveRefKeys: every kind resolves through the live tree; order is selection order', () => {
  assert.deepEqual(resolveRefKeys(TREE, ['tag:v1.0', 'local:dev', 'remote:origin/dev']), {
    oids: ['eeee5555', 'bbbb2222', 'cccc3333'],
    missing: [],
  });
});

test('resolveRefKeys: refs sharing a tip seed ONE root, in first-picked order', () => {
  // main + synced origin/main: two keys, one oid — the engine walks once from
  // it; each key stays individually answerable for staleness by the pane.
  assert.deepEqual(resolveRefKeys(TREE, ['local:main', 'remote:origin/main']), {
    oids: ['aaaa1111'],
    missing: [],
  });
  // The reverse selection order puts the SAME oid first — order is the
  // selection's, not the tree's (the engine sorts roots itself).
  assert.deepEqual(resolveRefKeys(TREE, ['remote:origin/main', 'local:main']).oids, ['aaaa1111']);
});

test('resolveRefKeys: a moved ref resolves fresh against the NEW tree — the key never changed', () => {
  const key = 'local:dev';
  const before = resolveRefKeys(TREE, [key]);
  // An app-made commit moves dev. The SELECTION is untouched (same key); the
  // resolution follows the tree, which is what makes `▶` staleness detectable
  // and what keeps the pin alive across the move.
  const after: BranchTreeDto = {
    ...TREE,
    local: TREE.local.map((branch) => (branch.name === 'dev' ? { ...branch, id: '9999dead' } : branch)),
  };
  const moved = resolveRefKeys(after, [key]);
  assert.deepEqual(before.oids, ['bbbb2222']);
  assert.deepEqual(moved.oids, ['9999dead']);
  assert.deepEqual(moved.missing, []);
});

test('resolveRefKeys: a deleted ref lands in `missing`, the survivors still resolve', () => {
  const shrunk: BranchTreeDto = { ...TREE, tags: [] };
  assert.deepEqual(resolveRefKeys(shrunk, ['tag:v1.0', 'local:main']), {
    oids: ['aaaa1111'],
    missing: ['tag:v1.0'],
  });
});

test('resolveRefKeys: a null tree makes every key missing — a statement about knowledge, not deletion', () => {
  const keys = ['local:main', 'tag:v1.0', '1234abcd'];
  const unresolved = resolveRefKeys(null, keys);
  assert.deepEqual(unresolved.oids, []);
  assert.deepEqual(unresolved.missing, keys);
});

test('resolveRefKeys: an unprefixed key is a bare oid and resolves to itself', () => {
  // The detached-HEAD case: no ref could move it, so there is nothing fresher.
  assert.deepEqual(resolveRefKeys(TREE, ['1234abcd']), { oids: ['1234abcd'], missing: [] });
});

test('headRefKey: attached HEAD IS the branch row; detached HEAD is the raw oid', () => {
  // One ref, one key: the HEAD row and the `main` row toggle the SAME string,
  // so they can never show different checks.
  assert.equal(headRefKey('aaaa1111', 'main'), localRefKey('main'));
  assert.equal(headRefKey('1234abcd', null), '1234abcd');
  assert.equal(headRefKey(null, null), null);
  // And the detached key resolves against ANY tree — including an unrelated
  // one — instead of becoming a phantom `missing` row.
  assert.deepEqual(resolveRefKeys(TREE, [headRefKey('1234abcd', null) ?? '']), {
    oids: ['1234abcd'],
    missing: [],
  });
});
