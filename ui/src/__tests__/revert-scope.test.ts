/**
 * Contract guards for the revert file checklist (DESIGN.md 2.11.4,
 * lane BB).
 *
 * Two layers, both chosen for real falsifiability (brief §4):
 *
 * 1. `revertScope.ts` is pure (no React — the node test loader compiles `ts` only), so
 *    the command-shape rules run as direct behavioural tests: full selection sends a
 *    command without a `paths` key at all (byte-identical to the pre-checklist dialog),
 *    a narrowed selection sends tree-sorted paths that never depend on click order, and
 *    the empty/loading/failed states can never produce an executable OK.
 * 2. The confirm wiring is source-text structural (the same technique as
 *    statusbar-menus.test.ts): the OK button starts disabled and is re-enabled only
 *    through the scope's availability callback, and no pane may bypass
 *    `openRevertScopeConfirm` with a bare revert dispatch again.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import type { ChangeKind, CommitDetailDto } from '../api/types';
import { RevertScope, buildRevertScopeData, revertCommandOf, revertCommandsOf } from '../components/log/revertScope';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const detail = (id: string, parents: number, files: [string, ChangeKind][]): CommitDetailDto => ({
  id,
  parents: Array.from({ length: parents }, (_, i) => `parent-${id}-${i}`),
  authorName: 'a',
  authorEmail: 'a@b.c',
  authorTime: 0,
  committerName: 'a',
  committerEmail: 'a@b.c',
  committerTime: 0,
  message: 'm',
  refs: [],
  changedFiles: files.map(([p, kind]) => ({ path: p, kind })),
});

test('full selection sends a command with no paths key at all', () => {
  const command = revertCommandOf('repo-1', ['a', 'b'], undefined);
  // Not `paths: undefined`, not `paths: []` — the KEY must be absent, so the JSON the
  // engine receives is byte-identical to the pre-checklist dialog's command.
  assert.ok(!('paths' in command), 'full-select command grew a paths key');
  assert.deepEqual(Object.keys(command).sort(), ['ids', 'noCommit', 'repoId', 'type']);
});

test('partial selection sends paths in tree order regardless of click order', () => {
  // `zeta.txt` is the shared file (both commits), so the fixture also pins the union's
  // per-file commit counts: a path one commit touched counts once, not once per listing.
  const data = buildRevertScopeData([
    detail('c1', 1, [
      ['zeta.txt', 'modified'],
      ['alpha.txt', 'added'],
      ['delta.txt', 'modified'],
    ]),
    detail('c2', 1, [
      ['mid.txt', 'modified'],
      ['zeta.txt', 'modified'],
    ]),
  ]);
  const pick = (toggles: string[]) => {
    const scope = new RevertScope();
    scope.loaded(data);
    for (const p of toggles) scope.toggle(p);
    return scope.pathsArg();
  };
  // Two boxes unchecked: the survivors are listed in checklist (tree) order whichever way
  // the user clicked, which is what makes the payload reproducible across machines.
  const expected = ['alpha.txt', 'delta.txt'];
  assert.deepEqual(pick(['zeta.txt', 'mid.txt']), expected);
  assert.deepEqual(pick(['mid.txt', 'zeta.txt']), expected);
  // Union, deduped, sorted; the shared file counts both commits.
  assert.deepEqual(
    data.files.map((f) => [f.path, f.commitCount]),
    [
      ['alpha.txt', 1],
      ['delta.txt', 1],
      ['mid.txt', 1],
      ['zeta.txt', 2],
    ],
  );
});

test('empty, loading and failed scopes can never produce an executable OK', () => {
  const data = buildRevertScopeData([detail('c1', 1, [['a.txt', 'modified'], ['b.txt', 'modified']])]);
  const allOff = new RevertScope();
  allOff.loaded(data);
  for (const f of data.files) allOff.toggle(f.path);
  assert.equal(allOff.canOk, false, 'zero checked files must disable OK');
  // And the scope state itself is unambiguous: narrowed to nothing, not "all".
  assert.deepEqual(allOff.pathsArg(), []);

  const loading = new RevertScope();
  assert.equal(loading.canOk, false, 'unknown scope must disable OK');

  const failed = new RevertScope();
  failed.loaded(data);
  failed.failed('some.engine.key');
  assert.equal(failed.canOk, false, 'a failed load must not fall back to a full revert');
  assert.equal(failed.errorKey, 'some.engine.key');
});

test('merge scopes stay whole-commit executable but refuse checkbox narrowing', () => {
  const scope = new RevertScope();
  scope.loaded(buildRevertScopeData([detail('m1', 2, [['a.txt', 'modified'], ['b.txt', 'modified']])]));
  assert.equal(scope.hasMerge, true);
  // The revert the dialog started as is still exactly what the user asked for.
  assert.equal(scope.canOk, true);
  scope.toggle('a.txt');
  assert.equal(scope.isChecked('a.txt'), true, 'merge checkboxes must not narrow anything');
  assert.equal(scope.pathsArg(), undefined, 'a merge scope must never send paths');
});

test('a merge scope answers a parent and never a path subset', () => {
  const scope = new RevertScope();
  scope.loaded(buildRevertScopeData([detail('m1', 3, [['a.txt', 'modified'], ['b.txt', 'modified']])]));
  // The radio exists, is capped by this merge's own parent count, and starts on the
  // conventional parent so the highlighted row is the dispatched answer.
  assert.equal(scope.choosesMainline, true);
  assert.equal(scope.maxSelectable, 3);
  assert.equal(scope.mainlineArg(), 1);
  assert.equal(scope.mainlineArg(), scope.mainline, 'the answer must be the value the radio shows');
  scope.setMainline(2);
  assert.equal(scope.mainlineArg(), 2);
  // Out-of-range cannot be stored (a stale render racing a re-load must not trade a
  // refusal for a partial revert), and neither can 0 — `Mainline::new` refuses index 0.
  scope.setMainline(9);
  assert.equal(scope.mainlineArg(), 3);
  scope.setMainline(0);
  assert.equal(scope.mainlineArg(), 1);
  // Checkboxes stay inert, so the answer for a merge is a parent and never a path subset.
  scope.toggle('a.txt');
  assert.deepEqual(scope.answer(), { paths: undefined, mainline: 1, runs: [{ ids: ['m1'], isMergeRun: true }] });
});

test('the parent range is set by the shallowest selected merge', () => {
  // One answer serves the whole series, so an index legal only for the octopus would blow up
  // the 2-parent merge mid-dispatch.
  const data = buildRevertScopeData([detail('m1', 3, [['a.txt', 'modified']]), detail('m2', 2, [['b.txt', 'modified']])]);
  assert.equal(data.maxSelectable, 2);
  assert.equal(data.merges.length, 2);
  const scope = new RevertScope();
  scope.loaded(data);
  scope.setMainline(3);
  assert.equal(scope.mainlineArg(), 2);
});

test('a plain selection answers no parent and keeps the pre-checklist command shape', () => {
  const scope = new RevertScope();
  scope.loaded(buildRevertScopeData([detail('c1', 1, [['a.txt', 'modified']])]));
  assert.equal(scope.choosesMainline, false);
  assert.equal(scope.maxSelectable, null);
  assert.equal(scope.mainlineArg(), undefined);
  // Internally the answer stays seeded (the radio is simply not shown), and the command
  // builder is where that becomes an absent key.
  const commands = revertCommandsOf('repo-1', scope.answer());
  assert.equal(commands.length, 1);
  assert.deepEqual(Object.keys(commands[0]).sort(), ['ids', 'noCommit', 'repoId', 'type']);
});

test('the drop flow never grows a parent choice', () => {
  const scope = new RevertScope({ mergeRefuses: true });
  scope.loaded(buildRevertScopeData([detail('m1', 2, [['a.txt', 'modified']])]));
  // A radio here would promise a command the engine refuses, so the control does not exist...
  assert.equal(scope.choosesMainline, false);
  assert.equal(scope.mainlineArg(), undefined);
  // ...and OK is disabled anyway (`drop.merge_in_history`).
  assert.equal(scope.canOk, false);
});

test('re-reading a reloaded scope cannot keep an illegal parent index', () => {
  const scope = new RevertScope();
  scope.loaded(buildRevertScopeData([detail('m1', 3, [['a.txt', 'modified']])]));
  scope.setMainline(3);
  assert.equal(scope.mainlineArg(), 3);
  // A different selection whose shallowest merge has two parents re-clamps on load rather
  // than keeping the stale 3 (`merge_pick.mainline_out_of_range`).
  scope.loaded(buildRevertScopeData([detail('m2', 2, [['b.txt', 'modified']])]));
  assert.equal(scope.mainlineArg(), 2);
});

test('a mixed selection splits into runs so the mainline lands only on merges', () => {
  const data = buildRevertScopeData([
    detail('c1', 1, [['a.txt', 'modified']]),
    detail('m1', 2, [['b.txt', 'modified']]),
    detail('c2', 1, [['c.txt', 'modified']]),
  ]);
  const scope = new RevertScope();
  scope.loaded(data);
  scope.setMainline(2);
  const commands = revertCommandsOf('repo-1', scope.answer());
  // Three commands, each a maximal same-kind run, in selection order.
  assert.deepEqual(
    commands.map((command) => [command.ids, 'mainline' in command]),
    [
      [['c1'], false],
      [['m1'], true],
      [['c2'], false],
    ],
  );
  // A non-merge carrying a mainline is refused (`merge_pick.not_a_merge`), and the refusal
  // would land after the first run already applied — hence the split rather than one batch.
  assert.deepEqual(commands[1].mainline, 2);
  assert.ok(!('mainline' in commands[0]));
  assert.ok(!('mainline' in commands[2]));
});

test('paths and mainline are never both present in any scope state', () => {
  const mixed = buildRevertScopeData([detail('c1', 1, [['a.txt', 'modified'], ['b.txt', 'modified']])]);
  const narrowed = new RevertScope();
  narrowed.loaded(mixed);
  narrowed.toggle('a.txt');
  const answer = narrowed.answer();
  assert.ok(answer.paths && answer.paths.length > 0);
  assert.equal(answer.mainline, undefined, 'a path subset may not carry a parent (revert.mainline_with_paths)');
  // And the builder is the last line of defence: hand it both and `paths` wins, because the
  // subset lane diffs against the first parent by construction.
  const [command] = revertCommandsOf('repo-1', { ...answer, mainline: 2 });
  assert.ok('paths' in command);
  assert.ok(!('mainline' in command));
});

test('a single-run merge selection still dispatches exactly one command', () => {
  const scope = new RevertScope();
  scope.loaded(buildRevertScopeData([detail('m1', 2, [['a.txt', 'modified']])]));
  const commands = revertCommandsOf('repo-1', scope.answer());
  assert.equal(commands.length, 1, 'the run split must not fragment an ordinary merge revert');
  assert.deepEqual(commands[0].mainline, 1);
});

test('partial membership is flagged only for checked files missing from some commits', () => {
  const scope = new RevertScope();
  scope.loaded(
    buildRevertScopeData([
      detail('c1', 1, [
        ['shared.txt', 'modified'],
        ['only-c1.txt', 'added'],
      ]),
      detail('c2', 1, [['shared.txt', 'modified']]),
    ]),
  );
  assert.equal(scope.partialMembership, true);
  for (const f of scope.files) if (f.path === 'only-c1.txt') scope.toggle(f.path);
  assert.equal(scope.partialMembership, false, 'unchecked files must not trigger the note');
});

test('the confirm opens with OK disabled and re-enables only through the scope callback', () => {
  const dialog = read('components', 'log', 'RevertFileDialog.tsx');
  // `danger` rides along in the same object: an update that re-enables OK must not silently
  // drop the destructive styling of the drop flow.
  assert.match(dialog, /okButtonProps: \{ disabled: true, danger: options\.danger === true \}/, 'OK must start disabled while the scope is unknown');
  assert.match(dialog, /instance\.update\(\{ okButtonProps: \{ disabled: !canOk, danger: options\.danger === true \} \}\)/);
  // A failed detail load must not execute: it marks the scope failed (which keeps
  // canOk false) instead of pretending the scope is "everything".
  assert.match(dialog, /\.catch\(\(\) => scope\.failed\(/);
});

test('a merge refuses the file-scoped drop but not the revert', () => {
  const mergeOnly = buildRevertScopeData([detail('m1', 2, [['a.txt', 'modified']])]);
  const revert = new RevertScope();
  revert.loaded(mergeOnly);
  // Revert's whole-commit answer is exactly the request, so OK stays live.
  assert.equal(revert.canOk, true);
  assert.equal(revert.mergeRefuses, false, 'revert must not inherit the drop refusal');

  const drop = new RevertScope({ mergeRefuses: true });
  drop.loaded(mergeOnly);
  assert.equal(drop.canOk, false, 'a merge must never be executable as a file-scoped drop');
  // A non-merge commit is unaffected by the flag — it is a merge rule, not a blanket one.
  const normal = new RevertScope({ mergeRefuses: true });
  normal.loaded(buildRevertScopeData([detail('c1', 1, [['a.txt', 'modified']])]));
  assert.equal(normal.canOk, true);
});

test('the drop entry point uses the shared dialog and never a second confirmation', () => {
  const listPane = read('components', 'log', 'CommitListPane.tsx');
  assert.match(listPane, /copy: DROP_SCOPE_COPY/, 'the drop menu entry bypasses the shared copy table');
  assert.match(listPane, /mergeRefuses: true/, 'the file-scoped drop must refuse a merge in the dialog');
  // An untouched checklist reuses the shipped whole-commit command instead of sending an
  // empty paths list — the engine's `drop.no_paths_selected` refusal stays a caller-bug trip.
  assert.match(listPane, /if \(paths === undefined\) \{\s*const snapshot = await api\.dispatch\(\{ type: 'dropCommit'/);
  assert.match(listPane, /type: 'dropCommitPaths', repoId, id: commit\.id, paths/);
  // The drop-scope outcome sentence comes from the engine's route, so no pane may compose
  // its own "commit dropped" line for the partial lane.
  assert.equal(
    (listPane.match(/message\.success\(t\('log\.dropped'\)/g) ?? []).length,
    0,
    'a pane reports the drop outcome itself instead of through runAction',
  );
});

test('both revert entry points go through the shared scope confirm', () => {
  const listPane = read('components', 'log', 'CommitListPane.tsx');
  const detailsPane = read('components', 'log', 'CommitDetailsPane.tsx');
  for (const [name, source] of [
    ['CommitListPane.tsx', listPane],
    ['CommitDetailsPane.tsx', detailsPane],
  ] as const) {
    assert.match(source, /openRevertScopeConfirm\(/, `${name} bypasses the checklist dialog`);
    // No pane may keep a second, ungated revert dispatch next to the dialog.
    const bare = source.match(/type: 'revert'/g) ?? [];
    assert.deepEqual(bare, [], `${name} kept a bare revert dispatch outside the scope flow`);
    // Both build their command(s) from the scope answer through the one builder that knows
    // the run split and the paths/mainline exclusion — a pane calling `revertCommandOf`
    // directly would be re-deciding that policy locally.
    assert.match(source, /revertCommandsOf\(repoId, answer\)/, `${name} builds the revert command by hand`);
  }
  // One dispatch per intent: no per-file revert loop may appear in either pane.
  const loop = (listPane + detailsPane).match(/for \([^)]*\)[^{]*\{[^}]*type: 'revert'/s);
  assert.equal(loop, null, 'revert is being looped per file');
});

test('the 2.4.3 toolbar ships the restore affordance and no uncapped expand loop', () => {
  const detailsPane = read('components', 'log', 'CommitDetailsPane.tsx');
  assert.match(detailsPane, /restoreFilesFromCommit\(\{ modal, message \}/);
  // Deleted rows carry the engine reason instead of a disabled-forever mystery button.
  assert.match(detailsPane, /hint: file\.kind === 'deleted' \? t\('restore\.missing_in_commit'\)/);
  // No expand-all affordance without a grounded cap; if it ever lands it must come
  // with one (report lane BB), and until then no loop may open tabs per file.
  const tabLoop = detailsPane.match(/for \([^)]*changedFiles[^)]*\)[^{]*\{[^}]*openCommitDiff/s);
  assert.equal(tabLoop, null, 'an uncapped bulk-open loop appeared');
});
