/**
 * Branch-chip contract (DESIGN.md 2.4.2 / D177): the chip must name the ref the
 * list is actually answering for, and the folded tail must stay reachable rather
 * than vanish (D32).
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import { splitScopeCrumbs, scopeCrumbLabel, MAX_VISIBLE_SCOPE_CRUMBS } from '../logScope';
import { localRefKey, remoteRefKey, tagRefKey } from '../logRefSelect';

test('labels are the names the tree shows, not the wire prefixes', () => {
  assert.equal(scopeCrumbLabel(localRefKey('main')), 'main');
  assert.equal(scopeCrumbLabel(remoteRefKey('origin', 'feature/x')), 'origin/feature/x');
  assert.equal(scopeCrumbLabel(tagRefKey('v1.0')), 'v1.0');
});

test('a detached HEAD selection is a bare oid, and the chip shortens it like the details pane', () => {
  const oid = '0123456789abcdef0123456789abcdef01234567';
  const label = scopeCrumbLabel(oid);
  assert.equal(label.length < oid.length, true);
  assert.equal(oid.startsWith(label), true);
});

test('one pin is named and every other folds into a counted tail', () => {
  const keys = ['local:main', 'local:release', 'tag:v1.0', 'remote:origin/dev'];
  const { shown, hidden } = splitScopeCrumbs(keys);
  assert.deepEqual(
    shown.map((crumb) => crumb.label),
    ['main'],
  );
  // The count has to be the number of *leftover* refs, not the number the chip
  // could not fit on one line: `+2` beside three scoped refs is the kind of
  // arithmetic the reader is entitled to check.
  assert.deepEqual(
    hidden.map((crumb) => crumb.key),
    ['local:release', 'tag:v1.0', 'remote:origin/dev'],
  );
  assert.equal(shown.length, MAX_VISIBLE_SCOPE_CRUMBS);
});

test('the full key survives on the crumb, so the tooltip and the React key never lose the wire form', () => {
  const { shown } = splitScopeCrumbs(['remote:origin/main']);
  assert.equal(shown[0]?.key, 'remote:origin/main');
});

test('an empty scope renders nothing rather than an empty chip', () => {
  const { shown, hidden } = splitScopeCrumbs([]);
  assert.deepEqual(shown, []);
  assert.deepEqual(hidden, []);
});
