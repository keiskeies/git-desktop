/**
 * Contract guards for DESIGN.md 2.12.4 「Merge Conflicts 节点」 — the commit
 * panel's Merge-Conflicts context menu, pinned on the pure builder in
 * lib/conflictOps.ts (the blankMenu.test.ts way: no DOM in this harness).
 *
 * What each test defends:
 * 1. the spec's three rows exist in the spec's order (scan, Continue…, Abort…);
 * 2. the scan row can never reach a write command — its onSelect only opens the
 *    candidate panel, and nothing else fires (D91: scan-and-preview applies
 *    nothing; the scan command itself is pinned read-only by
 *    components/conflict/__tests__/batchScan.test.ts);
 * 3. Continue/Abort are absent — not disabled — while no operation is in
 *    progress (D112: absence is state, not a temporary refusal);
 * 4. the abort row names the ACTUAL operation kind (state honesty over the
 *    spec's literal 'Abort Merge'), and the rebase-versus-everything-else arm
 *    each row fires matches the banner's engine truth.
 * Copy is an IDENTITY table: `t` answers with the catalog key (plus the
 * `operation` interpolation), so the test pins WHICH KEY each row prints and
 * WHICH operation key it interpolates without restating prose; check-i18n
 * proves the keys exist in both locales.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  conflictNodeMenuEntries,
  conflictOperationKey,
  operationInProgress,
  type ConflictNodeMenuOptions,
} from '../conflictOps';
import type { GitOpStateDto } from '../../api/types';
import type { MenuEntry, MenuItemEntry } from '../../components/common/ContextMenu';

/** Identity translator: every label carries the catalog key, plus the interpolated operation key. */
const t = (key: string, options?: Record<string, unknown>): string =>
  typeof options?.operation === 'string' ? `${key}<${options.operation}>` : key;

function opState(overrides: Partial<GitOpStateDto> = {}): GitOpStateDto {
  // `rebasePause` defaults to the arm the engine reports when no rebase is
  // running (`kind: 'running'`, `editing: false`): a fixture that left it out
  // would let a menu row look guarded when the code under test only avoided the
  // guard because the field was missing.
  return {
    merge: false,
    rebase: false,
    cherryPick: false,
    revert: false,
    conflicts: false,
    blocked: false,
    rebasePause: { kind: 'running', editing: false },
    ...overrides,
  };
}

/** Tracks which option closures fired, in order, so onSelect wiring is observable. */
function trackedOptions(overrides: Partial<ConflictNodeMenuOptions> = {}) {
  const calls: string[] = [];
  const push = (name: string) => () => {
    calls.push(name);
  };
  const options: ConflictNodeMenuOptions = {
    state: opState(),
    unresolved: 0,
    openScan: push('openScan'),
    runRebaseContinue: push('runRebaseContinue'),
    openContinueDialog: push('openContinueDialog'),
    runRebaseAbort: push('runRebaseAbort'),
    confirmAbort: push('confirmAbort'),
    ...overrides,
  };
  return { options, calls };
}

/** Flattens the table to ids, keeping separators as a marker, so order is pinned. */
function shape(entries: MenuEntry[]): string[] {
  return entries.map((entry) => (entry.type === 'separator' ? '─' : entry.id));
}

function entry(entries: MenuEntry[], id: string): MenuItemEntry {
  const found = entries.find((candidate) => candidate.type === 'item' && candidate.id === id);
  assert.ok(found && found.type === 'item', `expected an item row with id ${id}`);
  return found;
}

test('the node menu carries the spec three rows in spec order (2.12.4)', () => {
  const { options } = trackedOptions({ state: opState({ merge: true, conflicts: true }), unresolved: 2 });
  const entries = conflictNodeMenuEntries(t, options);
  assert.deepEqual(shape(entries), ['resolve-all-simple', '─', 'continue-op', 'abort-op']);
  assert.equal(entry(entries, 'resolve-all-simple').label, 'conflict.resolveAllSimple');
  assert.equal(entry(entries, 'continue-op').label, 'conflict.continue');
  // The ellipses live in the catalog values themselves (context.ts convention),
  // which the identity table cannot show; the keys are the pinned contract.
});

test('the scan row only opens the candidate panel — no write lane is reachable (D91)', () => {
  const { options, calls } = trackedOptions({ state: opState({ merge: true, conflicts: true }), unresolved: 1 });
  const scan = entry(conflictNodeMenuEntries(t, options), 'resolve-all-simple');
  scan.onSelect?.();
  // Exactly the panel-opening closure fired; no dispatch, no apply-all, no
  // second closure. The command the panel later runs is pinned read-only
  // (`conflictScanBatch` only) by batchScan.test.ts, so no write command is
  // reachable from this row at all.
  assert.deepEqual(calls, ['openScan']);
});

test('Continue/Abort are absent when nothing is in progress — D112 absence, not a disabled row', () => {
  // Conflicts-only (markers without a sequencer) and the not-loaded state both
  // have nothing to continue or abort: the rows are not there to disable.
  for (const state of [opState({ conflicts: true }), null, undefined]) {
    const { options, calls } = trackedOptions({ state, unresolved: 3 });
    const entries = conflictNodeMenuEntries(t, options);
    assert.deepEqual(shape(entries), ['resolve-all-simple']);
    entry(entries, 'resolve-all-simple').onSelect?.();
    assert.deepEqual(calls, ['openScan']);
  }
  assert.equal(operationInProgress(opState({ conflicts: true })), false);
  assert.equal(operationInProgress(opState({ merge: true })), true);
});

test('the abort row names the actual operation kind, per state', () => {
  const cases: Array<[Partial<GitOpStateDto>, string]> = [
    [{ merge: true }, 'conflict.merge'],
    [{ rebase: true }, 'conflict.rebase'],
    [{ cherryPick: true }, 'conflict.cherryPick'],
    [{ revert: true }, 'conflict.revert'],
  ];
  for (const [flags, expected] of cases) {
    const { options } = trackedOptions({ state: opState(flags) });
    const abort = entry(conflictNodeMenuEntries(t, options), 'abort-op');
    assert.equal(abort.label, `conflict.abortTitle<${expected}>`);
    assert.equal(abort.danger, true);
  }
  // The ladder itself is exported for the banner's modal copy too, and rebase
  // wins the precedence exactly as the banner always had it.
  assert.equal(conflictOperationKey(opState({ rebase: true, merge: true })), 'conflict.rebase');
});

test('continue/abort arms match the banner engine truth (rebase steps, others dialog/confirm)', () => {
  // Rebase: legal mid-conflict, steps the sequencer directly, aborts without a
  // dialog (git restores the branch itself).
  const rebasing = trackedOptions({ state: opState({ rebase: true, conflicts: true }), unresolved: 2 });
  const rebasingEntries = conflictNodeMenuEntries(t, rebasing.options);
  const rebaseContinue = entry(rebasingEntries, 'continue-op');
  assert.equal(rebaseContinue.disabled, false);
  assert.equal(rebaseContinue.hint, undefined);
  rebaseContinue.onSelect?.();
  entry(rebasingEntries, 'abort-op').onSelect?.();
  assert.deepEqual(rebasing.calls, ['runRebaseContinue', 'runRebaseAbort']);

  // Merge with unresolved files: a *temporary* refusal, so the row stays and
  // says why (conflict.continueBlocked), and both rows go through their dialogs.
  const merging = trackedOptions({ state: opState({ merge: true, conflicts: true }), unresolved: 1 });
  const mergingEntries = conflictNodeMenuEntries(t, merging.options);
  const mergeContinue = entry(mergingEntries, 'continue-op');
  assert.equal(mergeContinue.disabled, true);
  assert.equal(mergeContinue.hint, 'conflict.continueBlocked');
  // A disabled row keeps a wiring anyway (ContextMenu never fires it), so the
  // arm assertion holds for the resolved-files state instead:
  const resolved = trackedOptions({ state: opState({ merge: true }), unresolved: 0 });
  const resolvedEntries = conflictNodeMenuEntries(t, resolved.options);
  const okContinue = entry(resolvedEntries, 'continue-op');
  assert.equal(okContinue.disabled, false);
  okContinue.onSelect?.();
  entry(resolvedEntries, 'abort-op').onSelect?.();
  assert.deepEqual(resolved.calls, ['openContinueDialog', 'confirmAbort']);
});
