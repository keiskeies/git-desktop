/**
 * Contract guards for the merge mainline choice (engine decision D87), the shared half of
 * cherry-pick and revert.
 *
 * `mainlineChoice.ts` is pinned as a pure table, the revert-scope.test.ts way: no DOM
 * exists in this harness, and every interesting decision is structural — WHEN the
 * dialog opens (any merge in the selection), what range it may offer (the smallest
 * parent count, because one answer is stamped on the whole series), what a row labels
 * when no subject is known (short id, never blank — the rule's single home is
 * `parentRowsOf` itself, since the engine's dead `parent_options` twin was deleted
 * 2026-12-13, and the width it slices at is pinned to the engine below), what the
 * wire payload looks like (the `mainline` KEY is absent on a
 * non-merge run: the engine refuses a non-merge carrying one), and what cancel means
 * (zero commands — "no dispatch at all", not an empty batch). The dialog itself is
 * guarded structurally from source text at the bottom, because its logic is a thin
 * shell over these functions and a second copy of the table would only restate it.
 *
 * The revert side of the same machinery is guarded in
 * `ui/src/__tests__/revert-scope.test.ts` (embeds the radio, splits runs, keeps
 * `paths`/`mainline` mutually exclusive); the verb parameter below is the seam the two
 * share, so it is pinned here too.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  isMergeCommit,
  mainlineCommands,
  needsMainlineChoice,
  parentRowsOf,
  planMainline,
  PRESELECTED_MAINLINE,
  type CherryPickAnswer,
  type PlanCommit,
} from '../mainlineChoice';
import { SHORT_HASH_LEN, shortHash } from '../../../lib/format';

const read = (...parts: string[]) =>
  fs.readFileSync(path.resolve(import.meta.dirname, '../', ...parts), 'utf8');

/** 40-char fixtures so the short-id fallback (first 8) is exercised on realistic shapes. */
const C1 = '1111111111111111111111111111111111111111';
const C2 = '2222222222222222222222222222222222222222';
const C3 = '3333333333333333333333333333333333333333';
const C4 = '4444444444444444444444444444444444444444';
const P1 = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
const P2 = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
const P3 = 'cccccccccccccccccccccccccccccccccccccccc';

const commit = (id: string, parents: string[]): PlanCommit => ({ id, parents });
const merge2 = commit(C1, [P1, P2]);
const merge3 = commit(C2, [P1, P2, P3]);
const plain = commit(C3, [P1]);
const root = commit(C4, []);

/** Subject table for the fixtures: every id known, so fallbacks need explicit entries. */
const known = (subjects: Record<string, string>) => (id: string) => subjects[id];
const ALL = known({
  [C1]: 'Merge branch fix',
  [C2]: 'Octopus merge',
  [C3]: 'Fix it',
  [P1]: 'First side',
  [P2]: 'Second side',
  [P3]: 'Third side',
});

test('a selection without a merge needs no dialog and one run', () => {
  assert.equal(needsMainlineChoice([plain, root]), false);
  const plan = planMainline([plain, root], ALL);
  assert.equal(plan.needsDialog, false);
  assert.deepEqual(plan.runs, [{ ids: [C3, C4], isMergeRun: false }]);
});

test('a root commit and a one-parent commit are not merges', () => {
  assert.equal(isMergeCommit(root), false);
  assert.equal(isMergeCommit(commit('x', ['p'])), false);
  assert.equal(isMergeCommit(merge2), true);
  assert.equal(isMergeCommit(merge3), true);
});

test('one two-parent merge opens the dialog and lists it with both sides', () => {
  const plan = planMainline([plain, merge2], ALL);
  assert.equal(plan.needsDialog, true);
  if (!plan.needsDialog) return;
  assert.equal(plan.maxSelectable, 2);
  assert.deepEqual(plan.merges, [
    {
      id: C1,
      subject: 'Merge branch fix',
      parents: [
        { index: 1, id: P1, label: 'First side', isFirst: true },
        { index: 2, id: P2, label: 'Second side', isFirst: false },
      ],
    },
  ]);
});

test('the offered range is the SMALLEST parent count among the merges', () => {
  // A 2-parent and a 3-parent merge share one answer, so the 3-parent merge must
  // live with two options — offering three would refuse the 2-parent merge mid-series.
  const plan = planMainline([merge3, merge2], ALL);
  assert.equal(plan.needsDialog, true);
  if (!plan.needsDialog) return;
  assert.equal(plan.maxSelectable, 2);
  // The per-merge LIST still shows every parent of every merge (octopus renders
  // fully); only the shared radio range is capped.
  assert.equal(plan.merges.find((m) => m.id === C2)?.parents.length, 3);
});

test('an octopus selection offers all three parents', () => {
  const plan = planMainline([merge3], ALL);
  assert.equal(plan.needsDialog, true);
  if (!plan.needsDialog) return;
  assert.equal(plan.maxSelectable, 3);
  assert.deepEqual(
    plan.merges[0].parents.map((row) => [row.index, row.label, row.isFirst]),
    [
      [1, 'First side', true],
      [2, 'Second side', false],
      [3, 'Third side', false],
    ],
  );
});

test('unknown, empty and whitespace-only subjects fall back to the short id — never blank', () => {
  const subjects = known({ [P2]: '  ', [C1]: '' });
  const rows = parentRowsOf(merge2, subjects);
  // P1 is missing from the table entirely; P2 is whitespace-only; both degrade to 8 chars.
  assert.deepEqual(rows.map((row) => row.label), ['aaaaaaaa', 'bbbbbbbb']);
  assert.ok(rows.every((row) => row.label.trim() !== ''));
  // The merge line itself obeys the same rule: C1's subject is '' here.
  const plan = planMainline([merge2], subjects);
  assert.equal(plan.needsDialog, true);
  if (!plan.needsDialog) return;
  assert.equal(plan.merges[0].subject, '11111111');
});

test('cancel means zero commands — nothing dispatches at all', () => {
  const plan = planMainline([merge2, plain], ALL);
  const cancelled: CherryPickAnswer = { status: 'cancelled' };
  assert.deepEqual(mainlineCommands(plan, 'repo-1', cancelled), []);
});

test('a merge-only selection dispatches ONE command carrying the chosen mainline', () => {
  const plan = planMainline([merge2, merge3], ALL);
  const commands = mainlineCommands(plan, 'repo-1', { status: 'chosen', mainline: 2 });
  assert.equal(commands.length, 1);
  assert.deepEqual(commands[0], {
    type: 'cherryPick',
    repoId: 'repo-1',
    ids: [C1, C2],
    noCommit: false,
    mainline: 2,
  });
});

test('a non-merge-only selection sends no mainline key at all', () => {
  const plan = planMainline([plain, root], ALL);
  const commands = mainlineCommands(plan, 'repo-1', { status: 'no-choice' });
  assert.equal(commands.length, 1);
  // Absent, not null: serde's skip_if_none only fires on a missing property, and the
  // engine refuses a non-merge that carries a mainline (merge_pick.not_a_merge).
  assert.ok(!('mainline' in commands[0]));
  assert.deepEqual(Object.keys(commands[0]).sort(), ['ids', 'noCommit', 'repoId', 'type']);
});

test('a mixed selection splits into runs: merges carry the choice, non-merges never do', () => {
  const plan = planMainline([plain, merge2, root, merge3], ALL);
  assert.equal(plan.needsDialog, true);
  const commands = mainlineCommands(plan, 'repo-1', { status: 'chosen', mainline: 1 });
  // One command per maximal same-kind run, in the caller's order. The engine
  // re-ranks each batch AncestorsFirst on its own (session.rs apply_history_op).
  assert.deepEqual(
    commands.map((command) => [command.ids, 'mainline' in command]),
    [
      [[C3], false],
      [[C1], true],
      [[C4], false],
      [[C2], true],
    ],
  );
  for (const command of commands) {
    if ('mainline' in command) assert.equal(command.mainline, 1);
    else assert.ok(!('mainline' in command));
  }
});

test('adjacent merges and adjacent plain commits each stay in their own single run', () => {
  const plan = planMainline([plain, root, merge2], ALL);
  const commands = mainlineCommands(plan, 'repo-9', { status: 'chosen', mainline: 1 });
  assert.deepEqual(
    commands.map((command) => command.ids),
    [[C3, C4], [C1]],
  );
  assert.ok(!('mainline' in commands[0]));
  assert.equal(commands[1].mainline, 1);
});

test('the pane wires plan → dialog → commands and never reorders or touches revert', () => {
  const pane = read('CommitListPane.tsx');
  // Pre-dispatch decision, then (when needed) the dialog, then per-run dispatch.
  assert.match(pane, /planMainline\(targets/);
  assert.match(pane, /openMainlineDialog\(modal, t, \{/);
  assert.match(pane, /mainlineCommands\(plan,/);
  // The default verb is cherry-pick; the pane must not pass a second argument, which would
  // silently turn a cherry-pick menu entry into a revert.
  assert.match(pane, /mainlineCommands\(plan, repoId, answer\)/);
  // The dialog file exists on the importing side of the same feature directory.
  const dialog = read('MainlineDialog.tsx');
  assert.match(dialog, /PATH_LIST_CONFIRM_WIDTH/);
  assert.match(dialog, /context\.cancel/);
});

test('the same builder stamps a revert verb, so no second command builder exists', () => {
  const plan = planMainline([merge2, plain], ALL);
  const commands = mainlineCommands(plan, 'repo-1', { status: 'chosen', mainline: 2 }, 'revert');
  assert.deepEqual(
    commands.map((command) => [command.type, command.ids, 'mainline' in command]),
    [
      ['revert', [C1], true],
      ['revert', [C3], false],
    ],
  );
  // Cherry-pick stays the default, so an existing call site cannot be quietly retargeted by
  // the parameter's introduction.
  const picked = mainlineCommands(plan, 'repo-1', { status: 'chosen', mainline: 2 });
  assert.deepEqual(picked.map((command) => command.type), ['cherryPick', 'cherryPick']);
  // A revert command builder may not exist a second time in the revert flow: the scope's own
  // `revertCommandsOf` delegates the same exclusion rule rather than restating it.
  const scope = read('revertScope.ts');
  assert.match(scope, /same rule `mainlineCommands` applies for cherry-pick/);
});

test('both dialogs preselect the same parent from one constant', () => {
  // Parent 1 = git's "the branch the merge was made into". Two literals in two files would be
  // two things to change if that convention ever stopped being the common answer.
  assert.equal(PRESELECTED_MAINLINE, 1);
  const dialog = read('MainlineDialog.tsx');
  assert.ok(!/const PRESELECTED_MAINLINE = /.test(dialog), 'the dialog re-declared its own preselection');
  assert.match(dialog, /import \{ PRESELECTED_MAINLINE/);
  const scope = read('revertScope.ts');
  assert.match(scope, /mainline = PRESELECTED_MAINLINE/);
});

test('the revert confirm embeds the radio instead of stacking a second dialog', () => {
  const dialog = read('RevertFileDialog.tsx');
  // One intent, one dialog: the radio is mounted inside the scope confirm...
  assert.match(dialog, /<MainlineField/);
  assert.match(dialog, /MAINLINE_FIELD_REVERT_COPY/);
  // ...behind the flag that hides it when the flow cannot act on the answer (the drop flow).
  assert.match(dialog, /scope\.choosesMainline/);
  // And the revert-scope copy must no longer promise a first-parent whole-commit revert.
  // Separate reader: `read` is anchored at this feature directory, and the locale files are
  // outside it.
  const zh = fs.readFileSync(path.resolve(import.meta.dirname, '../../../i18n/locales/log.ts'), 'utf8');
  assert.match(zh, /revertMainlineLead_one/);
  assert.match(zh, /revertMainlineOption/);
});

/** Reads an engine source file: four levels up reach `ui/`, one more reaches the repo root. */
const readEngine = (name: string) =>
  fs.readFileSync(path.resolve(import.meta.dirname, '../../../../../core/src/domain', name), 'utf8');

/**
 * The engine's stash-message oid width (`core/src/domain/restore.rs` `SHORT_OID_LEN`,
 * consumed by `version_restore_message`). The type name is matched with it on purpose:
 * renaming or retyping the constant is a failed read rather than a false pass —
 * the `shortHashLen.test.ts` reading pattern.
 */
function engineShortOidLen(): number {
  const declared = /pub const SHORT_OID_LEN: usize = ([\d_]+);/.exec(readEngine('restore.rs'))?.[1];
  if (!declared) {
    throw new Error(
      'SHORT_OID_LEN must stay a plain usize digit literal in core/src/domain/restore.rs for this pin to read it',
    );
  }
  const parsed = Number(declared.replaceAll('_', ''));
  if (!Number.isSafeInteger(parsed)) {
    throw new Error(`SHORT_OID_LEN literal ${declared} does not survive Number() faithfully`);
  }
  return parsed;
}

test('the fallback width equals the engine stash-message oid width it mirrors', () => {
  // A fallback row shows `aaaaaaaa`; the engine's stash message names the same commit
  // at `SHORT_OID_LEN`. The deleted `parent_options` was the prose link between the
  // two widths, so the link became this executable one: edit either constant alone
  // and this equality goes red — the gate can actually fail, which a fixture mirroring
  // a deleted engine function could never do.
  assert.equal(SHORT_HASH_LEN, engineShortOidLen());
  const rows = parentRowsOf(merge2, () => undefined);
  // The fallback IS `shortHash`, so the pin governs the rows, not just the constants.
  assert.deepEqual(rows.map((row) => row.label), [shortHash(P1), shortHash(P2)]);
  assert.ok(rows.every((row) => row.label.length === engineShortOidLen()));
});

test('the engine ships no row builder and no refusal classifier (deleted 2026-12-13)', () => {
  // The module header of merge_pick.rs MENTIONS the deleted names in past tense, so the
  // guard matches declarations only: a re-introduced public item means someone rebuilt
  // a second implementation without re-opening this decision.
  const engine = readEngine('merge_pick.rs');
  assert.ok(
    !/pub (fn|struct|enum) (parent_options|ParentOption|MainlineRefusal|classify_mainline_refusal)\b/.test(engine),
    'merge_pick.rs re-declares an item deleted on 2026-12-13; the row rule lives in parentRowsOf and the refusals are pre-empted by Plan::decide',
  );
});
