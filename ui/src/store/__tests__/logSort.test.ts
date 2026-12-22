/**
 * The Sort ▸ contract (ledger ④), the three seams the menu itself cannot pin:
 *
 * (a) `filterOf` must stamp the chosen arm onto every LogFilterDto — the DTO is
 *     the only thing the engine sees, and an arm that never reaches it is a
 *     menu label, not a sort.
 * (b) `filterKeyOf` must separate filters that differ ONLY in sort: the key is
 *     what decides whether the fetch effect re-asks or silently keeps the old
 *     rows, so a key collision here would keep showing committer-time rows
 *     under a topo pick with no error anywhere.
 * (c) a garbage `ai-git.logSort` value must degrade to the engine default, the
 *     same whitelist-read paradigm as the other string preferences.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { filterOf } from '../../components/log/CommitListPane';
import { filterKeyOf } from '../logStore';
import { DEFAULT_LOG_SORT, loadLogSort } from '../appStore';
import type { LogSortDto } from '../../api/types';

const NO_RANGE = {} as const;

test('filterOf stamps the sort onto the DTO, default arm included', () => {
  for (const sort of ['committer_time', 'author_time', 'topo'] as LogSortDto[]) {
    const filter = filterOf('', null, false, false, NO_RANGE, [], sort);
    assert.equal(filter.sort, sort);
  }
  // With the DTO field optional (`#[serde(default)]`), "absent" and
  // "committer_time" fetch identically — but the UI pins it explicitly so the
  // key and the request always agree (filterOf's doc).
  assert.equal(filterOf('fix', null, false, false, NO_RANGE, [], 'topo').sort, 'topo');
});

test('filterKeyOf separates filters differing only in sort', () => {
  // The regression this guards: sort left out of the key means picking another
  // arm changes nothing observable to the fetch effect — stale rows stay.
  const base = filterOf('fix', 'me', false, false, { since: 1, until: 2 }, ['src/a.ts'], 'committer_time');
  const keys = (['committer_time', 'author_time', 'topo'] as LogSortDto[]).map((sort) =>
    filterKeyOf({ ...base, sort }),
  );
  assert.equal(new Set(keys).size, 3, 'three arms, three keys');
  // And the reverse half of one-to-one: same sort keeps the key stable.
  assert.equal(filterKeyOf({ ...base }), filterKeyOf({ ...base }));
  // An absent sort (a DTO not built by filterOf) is its own key, not silently
  // equal to any named arm's.
  const { sort: _dropped, ...noSort } = base;
  assert.notEqual(filterKeyOf(noSort), filterKeyOf(base));
});

test('an invalid persisted sort falls back to the engine default', () => {
  const key = 'ai-git.logSort';
  const original = window.localStorage.getItem(key);
  try {
    window.localStorage.setItem(key, 'reverse-chronological');
    assert.equal(loadLogSort(), DEFAULT_LOG_SORT);
    window.localStorage.setItem(key, '');
    assert.equal(loadLogSort(), DEFAULT_LOG_SORT);
    for (const arm of ['committer_time', 'author_time', 'topo'] as LogSortDto[]) {
      window.localStorage.setItem(key, arm);
      assert.equal(loadLogSort(), arm);
    }
  } finally {
    if (original === null) window.localStorage.removeItem(key);
    else window.localStorage.setItem(key, original);
  }
});
