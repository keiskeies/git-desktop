/**
 * Property gate for the Push-Rejected decision module (DESIGN.md 2.11.3 「Push 被拒」).
 *
 * Why exhaustive matrices instead of examples: a single flipped ternary here
 * decides whether a recovery deletes the user's local commits (`reset`) or
 * replaces the remote (`force`), and the E2E suite can realistically never
 * stage "push rejected + repository configured reset". The module's header
 * claims reset is never executed unattended and force is never the answer these
 * functions give — those claims are only worth anything if they hold for every
 * point of the wire enums, so every property below loops the full cross product.
 *
 * The matrices are generated from `satisfies Record<…>` tables: a new Rust
 * variant in `UpdateStrategy`/`PullStrategy` fails `npm run typecheck` here
 * instead of silently shrinking the matrix (a hand-copied list would).
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  autoUpdateAction,
  concreteStrategy,
  preselectedAction,
  pullStrategyOf,
  recoveryPullStrategy,
  rememberScope,
  type IntegratingAction,
  type RejectedAction,
} from '../lib/pushRecovery';
import type { PullStrategy, UpdateStrategy } from '../api/types';

const UPDATE_TABLE = { ask: true, merge: true, rebase: true, reset: true } satisfies Record<UpdateStrategy, true>;
const PULL_TABLE = { merge: true, rebase: true, reset: true } satisfies Record<PullStrategy, true>;
const REJECTED_TABLE = { rebase: true, merge: true, force: true } satisfies Record<RejectedAction, true>;
const INTEGRATING_TABLE = { rebase: true, merge: true } satisfies Record<IntegratingAction, true>;

const UPDATE_STRATEGIES = Object.keys(UPDATE_TABLE) as UpdateStrategy[];
const REJECTED_ACTIONS = Object.keys(REJECTED_TABLE) as RejectedAction[];
const FORCE_FLAGS: boolean[] = [true, false];

const inPull = (x: string): boolean => (PULL_TABLE as Partial<Record<string, true>>)[x] === true;
const inIntegrating = (x: string): boolean => (INTEGRATING_TABLE as Partial<Record<string, true>>)[x] === true;

test('concreteStrategy is total: every configured preference narrows to a PullStrategy the wire accepts', () => {
  for (const strategy of UPDATE_STRATEGIES) {
    const got = concreteStrategy(strategy);
    assert.ok(inPull(got), `pushRecovery.concreteStrategy(${strategy}) must be a PullStrategy, got ${got}`);
  }
});

test('concreteStrategy and recoveryPullStrategy differ on exactly one arm (reset), so ask never splits the two surfaces', () => {
  // The module header claims the two functions are "identical except reset→merge".
  // If `ask` ever mapped differently, the Update dialog and 「拉取后重试」 would show
  // and run different histories for the same preference — the exact drift this
  // module was extracted to kill (pushRecovery.ts header).
  for (const strategy of UPDATE_STRATEGIES) {
    const shown = concreteStrategy(strategy);
    const unattended = recoveryPullStrategy(strategy);
    if (strategy === 'reset') {
      assert.equal(shown, 'reset', `concreteStrategy must keep reset visible in the dialog (it is the interactive surface), got ${shown}`);
      assert.equal(unattended, 'merge', `recoveryPullStrategy(${strategy}) must demote reset to merge, got ${unattended}`);
    } else {
      assert.equal(unattended, shown, `recoveryPullStrategy(${strategy}) must equal concreteStrategy(${strategy}), got ${unattended} vs ${shown}`);
    }
  }
});

test('nothing an unattended surface may run is ever reset: recoveryPullStrategy, pullStrategyOf and autoUpdateAction never return it', () => {
  // recoveryPullStrategy feeds `pullThenRetry` (recoveryOps.ts:900) with no strategy
  // on screen; reset there would delete the very commits the user was pushing.
  for (const strategy of UPDATE_STRATEGIES) {
    const got = recoveryPullStrategy(strategy);
    assert.notEqual(got, 'reset', `recoveryPullStrategy(${strategy}) reached an unattended pull as reset`);
  }
  for (const action of REJECTED_ACTIONS) {
    const got = pullStrategyOf(action);
    assert.notEqual(got, 'reset', `pullStrategyOf(${action}) reached a pull as reset`);
  }
  for (const strategy of UPDATE_STRATEGIES) {
    for (const force of FORCE_FLAGS) {
      const got = autoUpdateAction(strategy, force);
      if (got !== null) {
        assert.notEqual(got, 'reset', `autoUpdateAction(${strategy}, force=${force}) ran reset unattended`);
      }
    }
  }
});

test('a rejected force push never auto-recovers: autoUpdateAction is null for every strategy when force was requested', () => {
  // 2.11.3: 「自动更新」 promises "stop asking how to integrate", not "overwrite
  // the remote a second time"; a refused --force-with-lease means the remote moved
  // unseen, and the automatic arm has no panel to show that escalation in.
  for (const strategy of UPDATE_STRATEGIES) {
    assert.equal(autoUpdateAction(strategy, true), null, `autoUpdateAction(${strategy}, force=true) must keep the panel open`);
  }
});

test('autoUpdateAction without a force request is always an IntegratingAction and exactly what the panel would pre-select', () => {
  // The module comment asserts equality with `preselectedAction(update, false)`;
  // a drift would mean the automatic recovery is "a slightly different recovery
  // than the one the user would have clicked" (PushDialog.tsx:330 comment).
  for (const strategy of UPDATE_STRATEGIES) {
    const auto = autoUpdateAction(strategy, false);
    assert.ok(auto !== null, `autoUpdateAction(${strategy}, false) must pick an arm — only force keeps the panel`);
    assert.ok(inIntegrating(auto), `autoUpdateAction(${strategy}, false) must be an IntegratingAction the label table covers, got ${auto}`);
    assert.equal(auto, preselectedAction(strategy, false), `automatic arm drifted from the panel pre-selection for ${strategy}`);
  }
});

test('preselectedAction: a force request always pre-selects force; every other rejection pre-selects only an integrating arm', () => {
  // The user armed --force-with-lease in the Push dialog; a panel quietly
  // pre-selecting rebase would rewrite the history they were replacing.
  for (const strategy of UPDATE_STRATEGIES) {
    assert.equal(preselectedAction(strategy, true), 'force', `preselectedAction(${strategy}, force=true) must honour the armed force`);
    const chosen = preselectedAction(strategy, false);
    assert.ok(chosen === 'rebase' || chosen === 'merge', `preselectedAction(${strategy}, false) must offer an integrating recovery, got ${chosen}`);
    // pushRecovery.ts:84: the pre-selection is rebase exactly when the recovery
    // strategy is rebase; ask/reset both land on the least surprising merge.
    assert.equal(chosen, strategy === 'rebase' ? 'rebase' : 'merge', `preselectedAction(${strategy}, false) drifted from the recoveryPullStrategy mapping`);
  }
});

test('pullStrategyOf maps the integrating arms faithfully and never yields reset; force never reaches it at the only call site', () => {
  assert.equal(pullStrategyOf('rebase'), 'rebase', 'the rebase arm must pull with rebase');
  assert.equal(pullStrategyOf('merge'), 'merge', 'the merge arm must pull with merge');
  // DISCLOSURE (reported, not asserted as a promise): the doc says 「force never
  // reaches this」, but the function accepts RejectedAction and returns 'merge'
  // for force. Safety today rests on PushDialog.tsx:340 short-circuiting force
  // before line 347. What IS a hard invariant is that force can never map to a
  // destructive strategy, so the call-site guard forgetting itself would still
  // not lose commits — pinned above via never-reset, pinned here for the value.
  assert.equal(pullStrategyOf('force'), 'merge', 'the force arm, if ever reached, must degrade to the least destructive pull');
});

test('rememberScope direction: an existing override keeps the memory in that repository; with none, the global default is what gets corrected', () => {
  // Reversed, each direction has a concrete user cost: writing the global when a
  // repository override exists retunes every other repository behind the user's
  // back; writing a per-repository override when none exists leaves the global
  // default wrong so the next repository hits the same surprise (pushRecovery.ts:99-104).
  assert.equal(rememberScope(true), 'repository', 'with an override the memory must stay local');
  assert.equal(rememberScope(false), 'global', 'without an override the memory must fix the global default');
});
