import test from 'node:test';
import assert from 'node:assert/strict';

import {
  autoUpdateAction,
  concreteStrategy,
  preselectedAction,
  pullStrategyOf,
  recoveryPullStrategy,
  rememberScope,
  type RejectedAction,
} from '../pushRecovery';
import type { PullStrategy, UpdateStrategy } from '../../api/types';

/**
 * The contract these tests protect is the one the old code broke three times:
 * the user's update-strategy preference has to arrive at the Push Rejected panel
 * unchanged. A repository configured to merge must not be rebased because some
 * dialog hardcoded a default (DESIGN.md 2.11.3, 2.11.3 「Push 被拒」).
 */

/** Every arm of the wire enum, so a new Rust variant fails here rather than silently mapping to merge. */
const UPDATE_STRATEGIES: UpdateStrategy[] = ['ask', 'merge', 'rebase', 'reset'];

test('every update strategy maps to a strategy the pull command accepts', () => {
  const accepted: PullStrategy[] = ['merge', 'rebase', 'reset'];
  for (const strategy of UPDATE_STRATEGIES) {
    assert.ok(accepted.includes(concreteStrategy(strategy)), `${strategy} must narrow to a pull strategy`);
  }
});

test('an explicit preference survives the mapping', () => {
  assert.equal(concreteStrategy('merge'), 'merge');
  assert.equal(concreteStrategy('rebase'), 'rebase');
  // Update Project still offers reset, so the mapping keeps it available.
  assert.equal(concreteStrategy('reset'), 'reset');
});

test('no recorded preference falls back to what plain git pull does', () => {
  assert.equal(concreteStrategy('ask'), 'merge');
});

test('a recovery never runs a reset, whatever the repository is configured to do', () => {
  // The unsafe case these two functions exist for: the repository is set to reset,
  // a push is rejected, and the user clicks 「拉取后重试」. Reset would drop the very
  // commits they are pushing and then push a branch without them.
  assert.equal(recoveryPullStrategy('reset'), 'merge');
  for (const strategy of UPDATE_STRATEGIES) {
    assert.notEqual(recoveryPullStrategy(strategy), 'reset', `${strategy} must not reach a recovery as reset`);
  }
});

test('the recovery mapping differs from the visible one only on reset', () => {
  // Pinning the *only* difference keeps the two honest: a future arm added to one
  // has to be decided for the other rather than silently inherit a merge.
  for (const strategy of UPDATE_STRATEGIES) {
    const expected = strategy === 'reset' ? 'merge' : concreteStrategy(strategy);
    assert.equal(recoveryPullStrategy(strategy), expected, strategy);
  }
});

test('an explicit rebase survives into the recovery', () => {
  // The point of reading the setting at all: a rebase repository stays a rebase.
  assert.equal(recoveryPullStrategy('rebase'), 'rebase');
  assert.equal(recoveryPullStrategy('merge'), 'merge');
});

test('a non-force rejection pre-selects the configured strategy', () => {
  assert.equal(preselectedAction('rebase', false), 'rebase');
  assert.equal(preselectedAction('merge', false), 'merge');
  // Reset never pre-selects: the panel cannot offer it, so the "no history
  // rewrite chosen by the user" arm takes over. See pushRecovery.recoveryPullStrategy.
  assert.equal(preselectedAction('reset', false), 'merge');
  assert.equal(preselectedAction('ask', false), 'merge');
});

test('a rejected force push pre-selects force again, whatever the strategy says', () => {
  for (const strategy of UPDATE_STRATEGIES) {
    assert.equal(preselectedAction(strategy, true), 'force');
  }
});

test('only the two integrating arms name a pull strategy', () => {
  assert.equal(pullStrategyOf('rebase'), 'rebase');
  assert.equal(pullStrategyOf('merge'), 'merge');
  // `force` integrates nothing. It reaches this function only through a bug, so
  // the documented answer is merge (the least surprising) rather than a throw a
  // dialog would have to catch on the user's behalf.
  assert.equal(pullStrategyOf('force'), 'merge');
});

test('every panel arm resolves to a pull strategy or force', () => {
  const actions: RejectedAction[] = ['rebase', 'merge', 'force'];
  assert.deepEqual(actions.map(pullStrategyOf), ['rebase', 'merge', 'merge']);
});

test('a repository that already deviates keeps the remembered choice local', () => {
  assert.equal(rememberScope(true), 'repository');
});

test('without an override the global default is the one being corrected', () => {
  assert.equal(rememberScope(false), 'global');
});

/**
 * 「Push 被拒后自动更新」 (2.11.3 「或设置自动更新」). The setting is a promise about
 * who answers the question, so the two cases where answering it unattended would be
 * a different decision than the user made are the whole contract.
 */
test('the automatic arm matches what the panel would have pre-selected', () => {
  // A shortcut that ran something other than the pre-selected arm would surprise a
  // user who had just watched the panel and ticked 「下次自动」.
  for (const strategy of UPDATE_STRATEGIES) {
    assert.equal(autoUpdateAction(strategy, false), preselectedAction(strategy, false), strategy);
  }
});

test('a rejected force push is never answered automatically', () => {
  // The setting means "stop asking how to integrate", not "overwrite the remote a
  // second time". Refusing here is what keeps the shortcut from escalating.
  for (const strategy of UPDATE_STRATEGIES) {
    assert.equal(autoUpdateAction(strategy, true), null, strategy);
  }
});

test('the automatic arm is always one of the two integrating recoveries', () => {
  // `reset` must not reach an unattended pull (it would delete the commits being
  // pushed), and `force` pushes without integrating at all. Neither is possible by
  // construction, which is what the return type promises the caller.
  const integrating: RejectedAction[] = ['rebase', 'merge'];
  for (const strategy of UPDATE_STRATEGIES) {
    const action = autoUpdateAction(strategy, false);
    assert.ok(action !== null && integrating.includes(action), `${strategy} -> ${String(action)}`);
  }
});

test('a configured reset still updates by merge rather than discarding', () => {
  assert.equal(autoUpdateAction('reset', false), 'merge');
  assert.equal(autoUpdateAction('rebase', false), 'rebase');
});
