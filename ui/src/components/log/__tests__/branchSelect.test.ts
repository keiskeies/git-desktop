/**
 * Contract guards for the `Select…` dialog behind Branch ⌄ (DESIGN.md 2.4.2).
 *
 * The three pure decisions the dialog makes are pinned here the
 * blankMenu.test.ts way — no DOM, functions only:
 *  1. `buildSelectGroups` — which sections exist, in which order (D52 ③: the
 *     menu/list order must not jump between openings, so the builder mirrors
 *     tree order instead of inventing one);
 *  2. `filterSelectGroups` — the search-box law (trimmed case-insensitive
 *     substring over the DISPLAY label, explicitly not rev-parse), which is
 *     what makes `origin/dev` hit the remote group and miss the local `dev`;
 *  3. `mergeSelection` — what OK writes back: the batch form of
 *     `toggleBranch`'s append-and-dedupe, where an empty result means
 *     「follow HEAD」.
 * Each `deepEqual` below fails with BOTH orders visible, so a regression in
 * ordering, filtering or dedupe names itself in the diff.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { buildSelectGroups, filterSelectGroups, mergeSelection, type SelectTipGroup } from '../BranchSelectDialog';
import { localRefKey, tagRefKey } from '../../../lib/logRefSelect';
import type { BranchTreeDto } from '../../../api/types';

/**
 * The task fixture: 2 local, 1 remote × 2, 3 tags. Oids are distinct hex
 * strings; two refs sharing one oid is covered separately (dedupe tests),
 * because the dialog keys and checks rows by REF KEY — an oid shared by two
 * refs must produce two independently checkable options.
 */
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
        { name: 'dev', id: 'cccc3333', isHead: false },
        { name: 'release', id: 'dddd4444', isHead: false },
      ],
    },
  ],
  tags: [
    { name: 'v1.0', id: 'eeee5555' },
    { name: 'v2.0', id: 'ffff6666' },
    // Named to collide with the `dev` substring: proves tags filter on their
    // own names and that a tag at a selected tip checks together with it.
    { name: 'dev-notes', id: 'bbbb2222' },
  ],
};

function shape(groups: SelectTipGroup[]): string[] {
  return groups.flatMap((group) => [
    group.remote ? `${group.key}|${group.titleKey}:${group.remote}` : `${group.key}|${group.titleKey}`,
    ...group.options.map((option) => `  ${option.label}`),
  ]);
}

test('buildSelectGroups: local → remotes in tree order → tags, nothing re-sorted', () => {
  // The full expected table, in the one order the engine's tree lists it. If a
  // future edit re-sorts (e.g. tags first) or reorders remotes, this diff shows
  // exactly which line moved — the D52 ③ jump this builder must never make.
  assert.deepEqual(shape(buildSelectGroups(TREE)), [
    'local|log.local',
    '  main',
    '  dev',
    'remote:origin|log.remote:origin',
    '  origin/dev',
    '  origin/release',
    'tags|log.tags',
    '  v1.0',
    '  v2.0',
    '  dev-notes',
  ]);
  // Remote options carry the qualified label — the same form BranchPane and the
  // menu rows print — while the key is the `remote:<remote>/<name>` ref key the
  // store selection is made of (never the oid: `origin/dev` and a local branch
  // at the same tip must be distinguishable options).
  const remote = buildSelectGroups(TREE)[1];
  assert.equal(remote?.options[0]?.refKey, 'remote:origin/dev');
  assert.equal(remote?.options[0]?.label, 'origin/dev');
});

test('buildSelectGroups: empty sections produce no header, null tree is empty', () => {
  // Empty groups are dropped so the dialog can never render a header over zero
  // rows (an empty ▸ section is the dead control this codebase refuses).
  const onlyTags: BranchTreeDto = { head: null, local: [], remotes: [{ remote: 'origin', branches: [] }], tags: [{ name: 'v1', id: 'aa' }] };
  assert.deepEqual(
    buildSelectGroups(onlyTags).map((group) => group.key),
    ['tags'],
  );
  assert.deepEqual(buildSelectGroups(null), []);
});

test('filterSelectGroups: name hit, qualified hit, empty query = everything, miss = empty', () => {
  const groups = buildSelectGroups(TREE);

  // Name hit, case-insensitive and trim-tolerant (the matchesBranch law):
  // 'DEV' finds local `dev`, `origin/dev` and the `dev-notes` tag — substring
  // over the DISPLAY label, nothing more clever than that.
  assert.deepEqual(shape(filterSelectGroups(groups, '  DEV ')), [
    'local|log.local',
    '  dev',
    'remote:origin|log.remote:origin',
    '  origin/dev',
    'tags|log.tags',
    '  dev-notes',
  ]);

  // The qualified hit the task pins: `origin/dev` matches ONLY the remote
  // option — the local branch `dev` must not appear, because its label does
  // not contain the query. This is the one assertion that would fail if the
  // filter matched bare names, or if rev-parse semantics resolved
  // `origin/dev` onto the local tracking branch.
  assert.deepEqual(shape(filterSelectGroups(groups, 'origin/dev')), [
    'remote:origin|log.remote:origin',
    '  origin/dev',
  ]);

  // Empty/whitespace query returns the untouched groups — the SAME array
  // objects, so a no-op search cannot re-order or copy-clone anything.
  const all = filterSelectGroups(groups, '   ');
  assert.equal(all.length, groups.length);
  assert.ok(all.every((group, index) => group === groups[index]));

  // A miss is an empty list, not an error: the dialog renders the no-match
  // state from exactly this.
  assert.deepEqual(filterSelectGroups(groups, 'zzz-no-such-ref'), []);
});

test('mergeSelection: stable order, dedupe, and the empty-set = follow-HEAD law', () => {
  // Existing pins keep their first-picked order even when the dialog touched
  // them out of order: y was re-picked first here, x stays first.
  assert.deepEqual(mergeSelection(['x', 'y'], ['y', 'x', 'z']), ['x', 'y', 'z']);

  // Order of NEW picks is dialog click order (z before w below), appended after
  // the kept pins — the batch form of `toggleBranch`'s append rule.
  assert.deepEqual(mergeSelection(['x'], ['x', 'z', 'w']), ['x', 'z', 'w']);

  // Duplicates inside the draft collapse to the first occurrence.
  assert.deepEqual(mergeSelection([], ['z', 'y', 'z']), ['z', 'y']);

  // A pin whose ref was deleted while the dialog was open (its key has no row,
  // e.g. `local:gone` is absent from TREE) cannot survive OK: it is absent from
  // `picked`, so OK drops it — the store never ends up carrying a ref the screen
  // never showed. Under ref keys this drop means exactly "deleted": a ref that
  // merely MOVED keeps its row and its key, and its pin survives OK.
  assert.deepEqual(mergeSelection(['local:gone'], []), []);

  // Unchecking everything → empty set. Empty is a REAL answer: CommitListPane's
  // `starts` falls back to HEAD for the empty selection (`followsHead`), so OK
  // here is exactly 「back to following HEAD」.
  assert.deepEqual(mergeSelection(['a', 'b', 'c'], []), []);

  // Same oid under two labels (local `dev` and tag `dev-notes` at TREE's
  // bbbb2222): the two options carry DIFFERENT keys, so picking one does not
  // check the other, and the merged set carries each key once — dedupe is by
  // ref key, and the oid is whatever the resolver reads off the live tree per
  // fetch (see lib/logRefSelect), not anything this dialog stores.
  assert.notEqual(localRefKey('dev'), tagRefKey('dev-notes'));
  const pickedBothTwinRefs = mergeSelection([localRefKey('dev')], [localRefKey('dev'), tagRefKey('dev-notes')]);
  assert.deepEqual(pickedBothTwinRefs, ['local:dev', 'tag:dev-notes']);
  const pickedTwinOnce = mergeSelection(['local:dev'], ['local:dev', 'local:dev']);
  assert.deepEqual(pickedTwinOnce, ['local:dev']);
});
