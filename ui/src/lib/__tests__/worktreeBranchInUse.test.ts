/**
 * Contract guards for DESIGN.md 2.11.3 「Open Worktree」 — the offers the Add
 * Worktree dialog builds when git refuses with `E_WORKTREE_BRANCH_IN_USE`, pinned
 * on the pure decision in lib/worktreeBranchInUse.ts (the blankMenu.test.ts way:
 * no DOM in this harness).
 *
 * What each test defends:
 * 1. only the branch-in-use code and a submission that actually named a branch
 *    produce an offer — every other failure, and every detached submission,
 *    leaves the engine's sentence alone (`not-applicable`);
 * 2. the holder is found by exact equality on `row.branch` and by the DTO's flags
 *    only: ref spellings the DTO excludes never match, rows that carry no branch
 *    never hold, and the three holder notes are chosen by `current`/`main`, never
 *    by a path or name comparison;
 * 3. every arm offers only buttons it can honour: the stale arm gets the pane's
 *    refresh and no write, the on-screen holder gets no open button at all, and
 *    the detached retry always carries the refusal's own candidate;
 * 4. the pane relay: while a pane is registered the dialog defers to it and the
 *    cleanup's identity guard survives a StrictMode-style remount; with none, the
 *    dialog is told to fall back.
 * Copy is an IDENTITY table: the module returns catalog keys, so the test pins
 * WHICH KEY each arm names without restating prose; check-i18n proves each key
 * exists in both locales.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  registerWorktreeRowOpener,
  requestWorktreeRowOpen,
  worktreeBranchInUse,
} from '../worktreeBranchInUse';
import type { WorktreeAddTarget, WorktreeDto } from '../../api/types';
import type { BranchInUseDecision } from '../worktreeBranchInUse';

/** The wire code the engine mints for this refusal (`ports::E_WORKTREE_BRANCH_IN_USE`). */
const CODE = 'E_WORKTREE_BRANCH_IN_USE';

/** Narrows to an offer arm so per-field asserts type-check; fails loudly on `not-applicable`. */
function held(decision: BranchInUseDecision) {
  if (decision.kind === 'not-applicable') assert.fail('expected an offer, got not-applicable');
  return decision;
}

/** A linked row on a branch, with the flags each test overrides. */
function row(overrides: Partial<WorktreeDto> & { path: string }): WorktreeDto {
  return {
    branch: 'main',
    detached: false,
    bare: false,
    locked: false,
    prunable: false,
    main: false,
    current: false,
    head: 'a'.repeat(40),
    ...overrides,
  };
}

const checkout = (revision: string): WorktreeAddTarget => ({ type: 'checkout', revision });
const newBranch = (name: string): WorktreeAddTarget => ({ type: 'new_branch', name });

test('other error codes never produce an offer', () => {
  const rows = [row({ path: '/repo', branch: 'feature', main: true })];
  for (const code of ['E_WORKTREE_DIRTY', 'E_WORKTREE_BRANCH_EXISTS', 'E_GENERIC', '']) {
    assert.deepEqual(worktreeBranchInUse(code, checkout('feature'), rows), { kind: 'not-applicable' });
  }
});

test('a detached submission names no branch, even when its revision reads like one', () => {
  // The tempting bug: `revision: 'feature'` looks like the holder's branch, but a
  // detached checkout registers no branch and git cannot refuse it for this code —
  // guessing a holder here would offer to "fix" a collision that cannot exist.
  const rows = [row({ path: '/repo', branch: 'feature', main: true })];
  assert.deepEqual(worktreeBranchInUse(CODE, { type: 'detached', revision: 'feature' }, rows), {
    kind: 'not-applicable',
  });
  assert.deepEqual(worktreeBranchInUse(CODE, { type: 'detached' }, rows), { kind: 'not-applicable' });
});

test('new_branch and checkout submissions both resolve their candidate', () => {
  const holder = row({ path: '/work/feature', branch: 'feature' });
  const rows = [row({ path: '/repo', main: true }), holder];
  // `add -b feature` on a name another copy holds is the same lookup as
  // `add --checkout feature` — the new branch's name is the only collision it can be.
  for (const target of [newBranch('feature'), checkout('feature')]) {
    const decision = worktreeBranchInUse(CODE, target, rows);
    assert.equal(decision.kind, 'linked-holder');
    if (decision.kind !== 'linked-holder') continue;
    assert.equal(decision.row, holder);
    assert.equal(decision.candidate, 'feature');
  }
});

test('the holder is exact equality on row.branch, not a ref-spelling match', () => {
  // The DTO promises the branch without `refs/heads/`; a submission typed as a
  // shorthand or remote ref must fall to the honest stale arm rather than a
  // hand-wavy match that might name the wrong folder.
  const rows = [row({ path: '/repo', branch: 'feature', main: true })];
  for (const revision of ['refs/heads/feature', 'origin/feature', 'feature~1', 'FeAtUrE']) {
    assert.equal(worktreeBranchInUse(CODE, checkout(revision), rows).kind, 'no-holder');
  }
  assert.equal(worktreeBranchInUse(CODE, checkout('feature'), rows).kind, 'main-holder');
});

test('rows that carry no branch can never hold one', () => {
  const rows = [
    row({ path: '/detached', branch: null, detached: true }),
    row({ path: '/bare', branch: undefined, bare: true, head: null }),
    row({ path: '/rebase', branch: null }),
  ];
  assert.equal(worktreeBranchInUse(CODE, checkout('feature'), rows).kind, 'no-holder');
});

test('a linked holder offers 打开该工作区 and the detached retry, never a refresh', () => {
  const holder = row({ path: '/work/feature', branch: 'feature' });
  const decision = worktreeBranchInUse(CODE, checkout('feature'), [
    row({ path: '/repo', branch: 'main', main: true }),
    holder,
  ]);
  assert.deepEqual(decision, {
    kind: 'linked-holder',
    row: holder,
    candidate: 'feature',
    noteKey: 'worktree.inUseLinked',
    openKey: 'worktree.inUseOpen',
    detachKey: 'worktree.inUseDetach',
    refreshKey: null,
  });
});

test('a main holder elsewhere says 主工作副本 and opens that, not the generic row', () => {
  const holder = row({ path: '/repo', branch: 'feature', main: true });
  const decision = held(worktreeBranchInUse(CODE, newBranch('feature'), [
    row({ path: '/work/x', branch: 'x' }),
    holder,
  ]));
  assert.equal(decision.kind, 'main-holder');
  assert.equal(decision.row, holder);
  assert.equal(decision.noteKey, 'worktree.inUseMain');
  assert.equal(decision.openKey, 'worktree.inUseOpenMain');
  assert.equal(decision.detachKey, 'worktree.inUseDetach');
  assert.equal(decision.refreshKey, null);
});

test('a holder that is the folder on screen gets the sentence alone, plus the retry', () => {
  // `current` outranks `main` for the note (the user is standing in that folder), and
  // with no openKey the arm proves the dead-control rule: activating the tab already
  // showing is not an offer. The detached retry stays — the collision is proven here.
  const holder = row({ path: '/repo', branch: 'feature', main: true, current: true });
  const decision = held(worktreeBranchInUse(CODE, checkout('feature'), [holder]));
  assert.equal(decision.kind, 'main-holder');
  assert.equal(decision.noteKey, 'worktree.inUseHere');
  assert.equal(decision.openKey, null);
  assert.equal(decision.detachKey, 'worktree.inUseDetach');
  assert.equal(decision.refreshKey, null);
});

test('a stale list gets refresh only: no open, no write on an unproven candidate', () => {
  const rows = [row({ path: '/repo', branch: 'main', main: true })];
  const decision = worktreeBranchInUse(CODE, checkout('feature'), rows);
  assert.deepEqual(decision, {
    kind: 'no-holder',
    row: null,
    candidate: 'feature',
    // The pane's own refresh label, reused because the button fires the pane's own call.
    noteKey: 'worktree.inUseStale',
    openKey: null,
    detachKey: null,
    refreshKey: 'worktree.refresh',
  });
});

test('the detached retry carries the refusal candidate verbatim', () => {
  // The dialog resubmits `decision.candidate` as the detached revision; this pins that
  // it is the submitted string untouched — a trimmed or transformed candidate would
  // detach at a different revision than the one the user saw refused.
  const stale = worktreeBranchInUse(CODE, checkout('feature '), []);
  assert.equal(stale.kind, 'no-holder');
  assert.equal(stale.kind === 'no-holder' ? stale.candidate : null, 'feature ');
  const held = worktreeBranchInUse(CODE, newBranch('feature/x'), [
    row({ path: '/work/f', branch: 'feature/x' }),
  ]);
  assert.equal(held.kind, 'linked-holder');
  assert.equal(held.kind === 'linked-holder' ? held.candidate : null, 'feature/x');
});

test('the relay defers to a registered pane and falls back when none is listening', () => {
  const openedByA: WorktreeDto[] = [];
  const openerA = (r: WorktreeDto) => {
    openedByA.push(r);
  };
  const openedByB: WorktreeDto[] = [];
  const openerB = (r: WorktreeDto) => {
    openedByB.push(r);
  };
  const target = row({ path: '/work/feature', branch: 'feature' });

  assert.equal(requestWorktreeRowOpen(target), false, 'nothing registered yet → dialog falls back');

  // StrictMode remount order: mount A, cleanup A, mount B — then A's cleanup running
  // late (React can interleave it after B mounted) must not unregister B. Distinct
  // function identities are what the slot's guard compares, so A and B differ.
  const cleanupA = registerWorktreeRowOpener(openerA);
  cleanupA();
  const cleanupB = registerWorktreeRowOpener(openerB);
  cleanupA(); // late cleanup of the replaced handler: the identity guard must ignore it
  assert.equal(requestWorktreeRowOpen(target), true);
  assert.deepEqual(openedByB, [target], 'B owns the slot');
  assert.deepEqual(openedByA, [], 'the stale handler never fires');

  cleanupB();
  assert.equal(requestWorktreeRowOpen(target), false, 'last handler gone → fallback again');
});
