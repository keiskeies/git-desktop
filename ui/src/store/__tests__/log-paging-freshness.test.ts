/**
 * Paging-progress contract: a page's row count is not evidence that the list grew.
 *
 * The engine's default sort arm restarts its visited set at every page boundary and
 * its cursor carries only the unreached frontier (logwalk.rs
 * `default_sort_arm_is_the_legacy_walk_exactly` locks that behaviour), so on a
 * merge-heavy history a deeper page can return commits an earlier page already
 * delivered. `mergeCommits` keeps the list correct by id — which is precisely why the
 * list does not visibly repeat rows, and why a round that lands entirely on
 * re-emitted commits changes nothing on screen.
 *
 * The shipped defect this pins is the user-visible half: measuring progress against
 * the response size made such a round look like a successful load, so "load more"
 * became a button that does nothing with no explanation anywhere. Progress is now
 * measured against what the user already sees, and the footer says so.
 *
 * Style follows hunk-check-layout.test.ts: the helper is called directly, the wiring
 * is asserted against the source text (the harness never reaches the IPC boundary, so
 * the loop itself cannot be executed here).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { freshRowCount } from '../logStore';

const STORE = fs.readFileSync(path.resolve(import.meta.dirname, '../logStore.ts'), 'utf8');
const PANE = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/log/CommitListPane.tsx'),
  'utf8',
);
const LOCALES = fs.readFileSync(path.resolve(import.meta.dirname, '../../i18n/locales/log.ts'), 'utf8');

test('freshRowCount: nothing known means every distinct id counts', () => {
  assert.equal(freshRowCount(['a', 'b', 'c'], new Set()), 3);
  assert.equal(freshRowCount([], new Set(['a'])), 0);
});

test('freshRowCount: ids the list already shows are not progress', () => {
  assert.equal(freshRowCount(['a', 'b'], new Set(['a', 'b'])), 0);
  assert.equal(freshRowCount(['a', 'b', 'c'], new Set(['b'])), 2);
});

test('freshRowCount: counts distinct ids, because one round merges several tip streams', () => {
  // Two selected tips both reaching commit `x` grows the list by one row, not two;
  // a count of occurrences would disagree with the merged list's growth.
  assert.equal(freshRowCount(['x', 'x', 'y'], new Set()), 2);
  assert.equal(freshRowCount(['x', 'x'], new Set(['x'])), 0);
});

test('the hunt is ended by delivery, not by response size', () => {
  // The regression this file exists for: `added.length > 0` is true for re-emitted
  // rows, which is what stopped the loop early and left the list unmoved.
  assert.ok(
    !/if \(added\.length > 0 \|\| !hasMore\) break;/.test(STORE),
    'the paging loop must not treat a page of re-emitted rows as progress',
  );
  assert.match(
    STORE,
    /const addedFresh = freshRowCount\(page\.commits\.map\(\(commit\) => commit\.id\), known\);/,
  );
  assert.match(STORE, /if \(addedFresh > 0 \|\| !hasMore\) break;/);
  // An endless repeat must still terminate: the round bound stays in place. It counts
  // rounds against `LOG_ROW_BUDGET` rather than the caller's `rows` argument because
  // this loop asks for that budget on every round (`limit: LOG_ROW_BUDGET`), so the
  // bound and the request size can no longer drift apart.
  assert.match(STORE, /if \(round >= huntRounds\(LOG_ROW_BUDGET\)\) break;/);
});

test('both gestures supply a yardstick, and only a continuation can report a repeat', () => {
  // A fresh page shows nothing yet, so its yardstick is empty — which is also what
  // keeps the repeat sentence off a first page. It names that state explicitly rather
  // than passing `null` inline: `NO_CURSOR` is "a walk that has not fetched a page
  // yet", and a bare `{}`/`null` in the call site reads like a missing argument.
  assert.match(STORE, /fetchPaging\(repoId, starts, NO_CURSOR, filter, new Set\(\), isStale\)/);
  assert.match(STORE, /new Set\(commits\.map\(\(commit\) => commit\.id\)\),\n\s+isStale,\n\s+\);/);
  // `repeat` requires the gesture to have brought rows that were all already shown.
  assert.match(STORE, /repeat: hasMore && fresh === 0 && repeat,/);
});

test('the repeat is disclosed with the answer, not with the scan-older invitation', () => {
  // Re-pressing "scan older history" re-emits the same rows, so the repeat branch has
  // to sit ahead of it and offer the arm whose pages join exactly (topological).
  const repeatAt = PANE.indexOf('scanRepeat &&');
  const stalledAt = PANE.indexOf(') : scanStalled ? (');
  assert.ok(repeatAt > 0, 'the footer must render a repeat branch');
  assert.ok(stalledAt > repeatAt, 'the repeat branch must be tested before the stalled one');
  assert.match(PANE, /scanRepeat && logSort !== 'topo'/);
  assert.match(PANE, /onClick=\{\(\) => setLogSort\('topo'\)\}/);
  // Every locale carries both strings (9 locales); check-i18n.mjs pins
  // completeness, this pins that the footer's two keys are the ones the copy
  // was written for.
  for (const key of ['scanRepeats', 'scanUseTopo']) {
    assert.equal(LOCALES.split(`${key}:`).length - 1, 9, `${key} needs an entry in every locale`);
  }
});
