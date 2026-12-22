/**
 * Contract guards for the rebase-pause surface (DESIGN.md 2.10.2 / 4.9): the
 * banner's pause notice and the confirmation that stands in front of the two
 * sequencer steps which can end the rebase without the user meaning to.
 *
 * Pinned on the pure builders in lib/conflictOps.ts (the conflictNodeMenu.test.ts
 * way — no DOM in this harness). What each test defends:
 * 1. the notice says nothing rather than something invented: no rebase, and a
 *    pause the engine declines to name, both render no line (`labelKey: null` is
 *    a real answer, not a missing one);
 * 2. the engine's key is printed as-is, so the UI never keeps a second table of
 *    marker → sentence it could get wrong;
 * 3. the position counter appears only when the pair is usable — the sequencer
 *    publishes `msgnum` incrementally, so a half-written pair must not become a
 *    figure the user acts on;
 * 4. the guard asks before Skip at an edit stop, before Skip at any other pause
 *    *when the snapshot holds work outside the conflict*, and before Abort at any
 *    pause — and never before Continue. The measured behaviour those sentences rest
 *    on is cited on `rebaseStepGuard`, and a dialog that appears on the wrong step is
 *    as harmful as one that is missing: an ungated click on the gated arm destroys
 *    named files at exit 0, while a dialog on every conflict stop is what trains a
 *    user to answer without reading;
 * 5. the named tail names the same rows the engine counts and nothing else — the
 *    predicate is pinned against every change kind, so a future exemption cannot be
 *    added on the UI side alone;
 * 6. cancelling dispatches nothing, and only the dialog's OK sets `ack`. The loss is
 *    unrecoverable and there is no undo lane mid-rebase, so a click that runs the
 *    command "just in case" — or an `ack` that travels without a dialog — is the bug
 *    this file exists to prevent.
 * Copy is an IDENTITY table: `t` answers with the catalog key plus its
 * interpolations, so the tests pin WHICH key and WHICH values each surface prints
 * without restating prose; check-i18n proves the keys exist in both locales.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  confirmRebaseStep,
  rebasePauseNotice,
  rebaseStepGuard,
  rebaseStepRiskPaths,
  type ConflictOpsHost,
  type ConflictOpsTranslator,
  type RebaseStepCommand,
  type RebaseStepConfirmOptions,
} from '../conflictOps';
import type { ChangeDto, ChangeKind, GitOpStateDto, RebasePauseDto } from '../../api/types';
// The named-path window the tail cuts to; imported rather than spelled so the
// straddle fixture tracks the same constant the dialog uses.
import { DISCARD_PATHS_NAMED } from '../editGuard';

/**
 * Identity translator: every label carries the catalog key plus its interpolations.
 * `language` is pinned (resetOps.test.ts precedent) because the tail's path list goes
 * through `Intl.ListFormat`, and a machine-locale join would make the assertions below
 * fail on a zh-CN workstation for a reason that has nothing to do with the code.
 */
const t = ((key: string, options?: Record<string, unknown>): string => {
  if (!options) return key;
  const parts = Object.keys(options)
    .sort()
    .map((name) => `${name}=${String(options[name])}`);
  return `${key}{${parts.join(',')}}`;
}) as ConflictOpsTranslator & { language: string };
t.language = 'en-US';

/** The full 40-hex form, because the DTO carries a full oid and the guard abbreviates it. */
const OID = '0123456789abcdef0123456789abcdef01234567';

function opState(pause: RebasePauseDto | null, rebase = pause !== null): GitOpStateDto {
  return {
    merge: false,
    rebase,
    cherryPick: false,
    revert: false,
    conflicts: false,
    blocked: false,
    rebasePause: pause ?? { kind: 'running', editing: false },
  };
}

/** A wire-shaped change row; the risk predicate reads `kind` and `path`, the rest is DTO shape. */
const change = (path: string, kind: ChangeKind = 'modified', stage: 'staged' | 'unstaged' = 'unstaged'): ChangeDto => ({
  path,
  kind,
  stage,
  removalAllowed: kind !== 'untracked',
});

test('pause notice: no rebase and an unnamed pause render no line', () => {
  assert.equal(rebasePauseNotice(t, null), null);
  assert.equal(rebasePauseNotice(t, undefined), null);
  // A replay in flight: `Running` covers "no rebase" and "replaying" together
  // (no marker separates them), so a sentence here would narrate a stop that did
  // not happen.
  assert.equal(rebasePauseNotice(t, opState({ kind: 'running', editing: false }, true)), null);
  // The engine shipped a labelKey of null: "render nothing" is its answer.
  assert.equal(rebasePauseNotice(t, opState({ kind: 'stopped', editing: false, labelKey: null }, true)), null);
});

test('pause notice: prints the engine key and keeps the counter with it', () => {
  const notice = rebasePauseNotice(
    t,
    opState({ kind: 'stopped', editing: true, commit: OID, done: 2, total: 5, labelKey: 'rebase.pause.editing' }, true),
  );
  assert.equal(notice?.label, 'rebase.pause.editing');
  assert.equal(notice?.progress, 'rebase.pauseProgress{done=2,total=5}');
});

test('pause notice: an unusable counter pair is dropped, the sentence is not', () => {
  const pair = (done: number | null, total: number | null) =>
    rebasePauseNotice(t, opState({ kind: 'stopped', editing: false, done, total, labelKey: 'rebase.pause.awaiting' }, true));
  // The sequencer writes `msgnum` before `end` (measured, cited on `RebasePause`),
  // so a missing or contradicting half is a torn read, not a state to display.
  assert.equal(pair(null, null)?.progress, null);
  assert.equal(pair(2, null)?.progress, null);
  assert.equal(pair(null, 5)?.progress, null);
  assert.equal(pair(0, 5)?.progress, null);
  assert.equal(pair(6, 5)?.progress, null);
  assert.equal(pair(1.5, 5)?.progress, null);
  // …while the number-free body still stands: the `--apply` backend names neither
  // a commit nor a position, and an apply pause is still a pause to understand.
  assert.equal(pair(null, null)?.label, 'rebase.pause.awaiting');
  assert.equal(pair(1, 1)?.progress, 'rebase.pauseProgress{done=1,total=1}');
});

test('guard: Continue never confirms, at any pause, however dirty the snapshot', () => {
  // `risk` is passed to all three commands by `confirmRebaseStep`, so Continue has to
  // ignore it: every row at a pause is a conflict resolution in progress, and a dialog
  // in front of the one step the user is *supposed* to press would train the reflex
  // this whole lane is trying to un-learn.
  for (const pause of [
    undefined,
    null,
    { kind: 'running', editing: false } as RebasePauseDto,
    { kind: 'applying', editing: false, labelKey: 'rebase.pause.applying' } as RebasePauseDto,
    { kind: 'stopped', editing: true, commit: OID, labelKey: 'rebase.pause.editing' } as RebasePauseDto,
  ]) {
    assert.deepEqual(rebaseStepGuard(t, 'rebaseContinue', pause), { mode: 'run' });
    assert.deepEqual(rebaseStepGuard(t, 'rebaseContinue', pause, ['src/a.ts', 'src/b.ts']), { mode: 'run' });
  }
});

test('risk predicate: conflict and untracked rows are exempt, every tracked kind is not', () => {
  // The two exemptions are measurements, not tidiness (cited on `rebaseStepRiskPaths`):
  // `.tmp/r85-skipfacts.log` S1 prints the unmerged path as `UU a.txt` in the very read
  // the guard counts, and S4 shows `scratch.txt` surviving a skip with its bytes.
  // Everything else is tracked content, and S3/S5 plus `.tmp/r84-guardfacts.log` B1/B2
  // show skip destroying both staged and unstaged shapes of it.
  const rows = [
    change('a.txt', 'modified', 'unstaged'),
    change('b.txt', 'added', 'staged'),
    change('c.txt', 'deleted', 'staged'),
    change('d.txt', 'renamed', 'staged'),
    change('e.txt', 'type_changed', 'unstaged'),
    change('scratch.txt', 'untracked', 'unstaged'),
    change('a.txt', 'conflict', 'unstaged'),
  ];
  assert.deepEqual(rebaseStepRiskPaths(rows), ['a.txt', 'b.txt', 'c.txt', 'd.txt', 'e.txt']);
  // A *staged conflict resolution* writes an ordinary row, so it stays counted: S5
  // measured skip undoing a staged change the dropped commit never mentioned. The
  // sixth row above is a `conflict` row (the pause itself), not that resolution —
  // which is why the list has five entries and not four.
  assert.deepEqual(rebaseStepRiskPaths([]), []);
  assert.deepEqual(
    rebaseStepRiskPaths([change('scratch.txt', 'untracked'), change('a.txt', 'conflict')]),
    [],
    'a plain conflict stop must come back empty — that is what keeps it one click',
  );
});

test('guard: Skip at an edit stop always confirms, dirty or not', () => {
  const editStop: RebasePauseDto = { kind: 'stopped', editing: true, commit: OID, labelKey: 'rebase.pause.editing' };
  const editGuard = rebaseStepGuard(t, 'rebaseSkip', editStop);
  assert.equal(editGuard.mode, 'confirm');
  if (editGuard.mode === 'confirm') {
    assert.equal(editGuard.options.title, 'rebase.skipEditTitle');
    // Abbreviated to the width the engine's own undo summaries use (SHORT_HASH_LEN).
    assert.equal(editGuard.options.content, 'rebase.skipEditBody{hash=01234567}');
    assert.equal(editGuard.options.okText, 'conflict.skip');
    assert.deepEqual(editGuard.options.okButtonProps, { danger: true });
  }
  // The apply backend names no commit; the warning must still be a full sentence,
  // because an empty hash would read as a different commit.
  const applyStop: RebasePauseDto = { kind: 'applying', editing: true, labelKey: 'rebase.pause.applying' };
  const applyGuard = rebaseStepGuard(t, 'rebaseSkip', applyStop);
  assert.equal(applyGuard.mode === 'confirm' && applyGuard.options.content, 'rebase.skipEditBodyNoHash');
  // An edit stop is gated on the stop alone: `editing` means the user was *told* to
  // put work there, so the loss exists even when the snapshot has already been read as
  // clean (the read may lag, the way `resetOps` documents for the hard reset).
  const clean = rebaseStepGuard(t, 'rebaseSkip', editStop, []);
  assert.equal(clean.mode === 'confirm' && clean.options.title, 'rebase.skipEditTitle');
});

test('guard: Skip at a clean conflict stop stays one click', () => {
  // Skip drops the commit the sequencer could not apply, which is what the word means,
  // and the conflict rows are the pause rather than collateral. `.tmp/r85-skipfacts.log`
  // S1/S4: at such a stop the only dirty rows are `UU`-class unmerged paths and
  // untracked files, and neither is destroyed — so the ordinary answer must not pay a
  // dialog, or the dialogs that do carry news stop being read.
  assert.deepEqual(
    rebaseStepGuard(t, 'rebaseSkip', { kind: 'stopped', editing: false, commit: OID, labelKey: 'rebase.pause.conflicts' }, []),
    { mode: 'run' },
  );
  // Nothing loaded at all: a missing read must not block a step the engine allows, and
  // the surfaces fall back to no snapshot rather than guessing one.
  assert.deepEqual(rebaseStepGuard(t, 'rebaseSkip', undefined), { mode: 'run' });
  assert.deepEqual(rebaseStepGuard(t, 'rebaseSkip', { kind: 'running', editing: false }, []), { mode: 'run' });
});

test('guard: Skip confirms wherever it would destroy work the button never mentions', () => {
  // The round-85 reversal, measured in `.tmp/r85-skipfacts.log`: S3 reverts an
  // *unstaged* edit to a file the dropped commit never names and S5 undoes a *staged*
  // deletion — both while git prints `Successfully rebased and updated
  // refs/heads/main.` The click is no longer the ordinary answer, so it is named first.
  const conflictStop: RebasePauseDto = { kind: 'stopped', editing: false, commit: OID, labelKey: 'rebase.pause.conflicts' };
  const risky = rebaseStepGuard(t, 'rebaseSkip', conflictStop, ['notes.md']);
  assert.equal(risky.mode, 'confirm');
  if (risky.mode === 'confirm') {
    assert.equal(risky.options.title, 'rebase.skipRiskTitle');
    // Not `skipEditBody`: that sentence claims the user is editing a commit, which is
    // false at a conflict stop. The body names the one true thing — a commit is dropped
    // and other work goes with it — and the tail adds the path.
    assert.equal(risky.options.content, 'rebase.skipRiskBody{hash=01234567} rebase.atRiskOne{path=notes.md}');
    assert.equal(risky.options.okText, 'conflict.skip');
    assert.deepEqual(risky.options.okButtonProps, { danger: true });
  }
  // A state that names no commit still gets the full warning, and the tail rides with it.
  for (const pause of [
    { kind: 'applying', editing: false, labelKey: 'rebase.pause.applying' } as RebasePauseDto,
    { kind: 'running', editing: false } as RebasePauseDto,
  ]) {
    const guard = rebaseStepGuard(t, 'rebaseSkip', pause, ['notes.md']);
    assert.equal(
      guard.mode === 'confirm' && guard.options.content,
      'rebase.skipRiskBodyNoHash rebase.atRiskOne{path=notes.md}',
      `pause kind ${pause.kind} must not lose the warning because no commit is named`,
    );
  }
});

test('guard: Abort confirms at every pause, with the sentence for that pause', () => {
  const editStop: RebasePauseDto = { kind: 'stopped', editing: true, commit: OID, labelKey: 'rebase.pause.editing' };
  const edit = rebaseStepGuard(t, 'rebaseAbort', editStop);
  assert.equal(edit.mode === 'confirm' && edit.options.title, 'rebase.abortEditTitle');
  assert.equal(edit.mode === 'confirm' && edit.options.content, 'rebase.abortEditBody{hash=01234567}');
  assert.equal(edit.mode === 'confirm' && edit.options.okText, 'conflict.abort');

  // A conflict stop loses resolutions rather than an edit, and the generic
  // `conflict.abortBody` promise ("the branch returns") describes only the ref.
  const conflictStop: RebasePauseDto = { kind: 'stopped', editing: false, commit: OID, labelKey: 'rebase.pause.conflicts' };
  const conflict = rebaseStepGuard(t, 'rebaseAbort', conflictStop);
  assert.equal(conflict.mode === 'confirm' && conflict.options.title, 'rebase.abortPauseTitle');
  assert.equal(conflict.mode === 'confirm' && conflict.options.content, 'rebase.abortPauseBody{hash=01234567}');

  const applyStop: RebasePauseDto = { kind: 'applying', editing: false, labelKey: 'rebase.pause.applying' };
  const apply = rebaseStepGuard(t, 'rebaseAbort', applyStop);
  assert.equal(apply.mode === 'confirm' && apply.options.content, 'rebase.abortPauseBodyNoHash');

  // A replay in flight is gated too: the node menu offers Abort whenever a rebase
  // exists, and an abort then is the same hard return to `orig-head` with the same
  // uncommitted work in it (measured). The sentence cannot claim a stop, because no
  // commit is named.
  const running = rebaseStepGuard(t, 'rebaseAbort', { kind: 'running', editing: false });
  assert.equal(running.mode === 'confirm' && running.options.title, 'rebase.abortPauseTitle');
  assert.equal(running.mode === 'confirm' && running.options.content, 'rebase.abortPauseBodyNoHash');

  // Nothing loaded at all is not a pause: it means no rebase state exists yet.
  assert.deepEqual(rebaseStepGuard(t, 'rebaseAbort', undefined), { mode: 'run' });

  // Dirty rows ride the abort too, even though its body already states the full scope:
  // the body says "every uncommitted change to a tracked file", and S6 plus
  // `.tmp/r84-guardfacts.log` B2 show the unrelated file in that set is the one a user
  // does not expect. `rebaseStepRiskPaths` excludes the conflict rows, so the list names
  // the surprise rather than the files already on screen above the dialog.
  const atRisk = rebaseStepGuard(t, 'rebaseAbort', conflictStop, ['notes.md', 'src/b.ts']);
  assert.equal(
    atRisk.mode === 'confirm' && atRisk.options.content,
    'rebase.abortPauseBody{hash=01234567} rebase.atRiskMany{count=2,paths=notes.md and src/b.ts}',
  );
});

test('risk tail: one path, the joined list, and the named-window straddle', () => {
  const at = (risk: string[]) => {
    const guard = rebaseStepGuard(t, 'rebaseSkip', { kind: 'stopped', editing: false, commit: OID }, risk);
    assert.equal(guard.mode, 'confirm');
    if (guard.mode !== 'confirm') throw new Error('unreachable');
    return guard.options.content;
  };
  // Two paths: both named, counted, no remainder clause.
  assert.match(at(['a.ts', 'b.ts']), /rebase\.atRiskMany\{count=2,paths=a\.ts and b\.ts\}$/);
  // Exactly the cap: every name fits, so nothing is counted as missing.
  const capped = Array.from({ length: DISCARD_PATHS_NAMED }, (_, i) => `g${i}.txt`);
  assert.match(at(capped), new RegExp(`rebase\\.atRiskMany\\{count=${DISCARD_PATHS_NAMED},paths=`));
  // The straddle: past the cap the count is the whole set, the names are the window, and
  // the remainder is counted rather than dropped. A confirm dialog does not scroll, but a
  // body that says "these files" while hiding some is the lie the cap exists to avoid.
  const over = [...capped, 'past-1.txt', 'past-2.txt'];
  const body = at(over);
  assert.match(body, new RegExp(`rebase\\.atRiskMany\\{count=${over.length},paths=`));
  assert.match(body, /rebase\.atRiskMore\{count=2\}/);
  assert.ok(!body.includes('past-1.txt'), 'a path past the cap may not crowd the dialog');
  for (const path of capped) assert.ok(body.includes(path), `${path} is inside the cap and must be named`);
});

/** Host + runner double: records every dispatch *and its ack*, so the guard's contract is observable. */
function trackingHost() {
  const dispatched: { command: RebaseStepCommand; ack: boolean }[] = [];
  const busy: boolean[] = [];
  const host: ConflictOpsHost = {
    t,
    message: { error: () => {}, success: () => {} },
    setBusy: (value) => busy.push(value),
  };
  const run = async (_host: ConflictOpsHost, _repoId: string, command: RebaseStepCommand, ack: boolean) => {
    dispatched.push({ command, ack });
  };
  return { host, run, dispatched, busy };
}

test('confirm: ungated steps dispatch immediately, with no dialog and no acknowledgement', async () => {
  const { host, run, dispatched } = trackingHost();
  const dialogs: RebaseStepConfirmOptions[] = [];
  const confirm = (options: RebaseStepConfirmOptions) => {
    dialogs.push(options);
  };
  confirmRebaseStep(host, 'r1', 'rebaseContinue', { kind: 'stopped', editing: true, commit: OID }, confirm, [], run);
  confirmRebaseStep(
    host,
    'r1',
    'rebaseSkip',
    { kind: 'stopped', editing: false, commit: OID },
    confirm,
    [change('scratch.txt', 'untracked'), change('a.txt', 'conflict')],
    run,
  );
  await Promise.resolve();
  // `ack: false` on both: the flag means "a user read a dialog naming these paths", and
  // nothing above showed one. If the gate ever clears a step it should not, the engine
  // answers with a refusal instead of the silent loss — which is the reason the ungated
  // lane is not allowed to send `true` for convenience.
  assert.deepEqual(dispatched, [
    { command: 'rebaseContinue', ack: false },
    { command: 'rebaseSkip', ack: false },
  ]);
  assert.equal(dialogs.length, 0);
});

test('confirm: a risk set turns the ungated Skip into a dialog', async () => {
  // The same call as the previous test with one non-conflict row added — the whole
  // conditional gate in one diff. This is the pair that proves the gate is driven by the
  // snapshot rows and not by the pause kind alone.
  const { host, run, dispatched } = trackingHost();
  let dialog: RebaseStepConfirmOptions | null = null;
  confirmRebaseStep(
    host,
    'r1',
    'rebaseSkip',
    { kind: 'stopped', editing: false, commit: OID, labelKey: 'rebase.pause.conflicts' },
    (options) => {
      dialog = options;
    },
    [change('a.txt', 'conflict'), change('notes.md')],
    run,
  );
  await Promise.resolve();
  assert.deepEqual(dispatched, [], 'the dirty snapshot must stop the click before the engine sees it');
  const opened = dialog as unknown as RebaseStepConfirmOptions;
  assert.equal(opened.title, 'rebase.skipRiskTitle');
  assert.equal(opened.content, 'rebase.skipRiskBody{hash=01234567} rebase.atRiskOne{path=notes.md}');
  await opened.onOk();
  assert.deepEqual(dispatched, [{ command: 'rebaseSkip', ack: true }]);
});

test('confirm: the command leaves the process only through OK, carrying the acknowledgement', async () => {
  const { host, run, dispatched } = trackingHost();
  let dialog: RebaseStepConfirmOptions | null = null;
  confirmRebaseStep(
    host,
    'r1',
    'rebaseAbort',
    { kind: 'stopped', editing: true, commit: OID, labelKey: 'rebase.pause.editing' },
    (options) => {
      dialog = options;
    },
    [],
    run,
  );
  await Promise.resolve();
  assert.ok(dialog, 'the guarded step must open a dialog');
  // Dismissal — cancel button, mask, or X — is terminal: AntD fires onCancel for
  // all three, and nothing here listens for it, so no dispatch can follow.
  assert.deepEqual(dispatched, []);
  const opened = dialog as unknown as RebaseStepConfirmOptions;
  assert.equal(typeof opened.onOk, 'function');
  await opened.onOk();
  assert.deepEqual(dispatched, [{ command: 'rebaseAbort', ack: true }]);
});

test('confirm: a guarded step returns the runner promise so OK stays loading', async () => {
  const { host } = trackingHost();
  let resolveDispatch: () => void = () => {};
  const pending = new Promise<void>((resolve) => {
    resolveDispatch = resolve;
  });
  let dialog: RebaseStepConfirmOptions | null = null;
  confirmRebaseStep(
    host,
    'r1',
    'rebaseSkip',
    { kind: 'stopped', editing: true, commit: OID, labelKey: 'rebase.pause.editing' },
    (options) => {
      dialog = options;
    },
    [],
    () => pending,
  );
  const returned = (dialog as unknown as RebaseStepConfirmOptions).onOk();
  // AntD keeps the OK button in its loading state while the promise it was handed
  // is pending, which is why the runner's own promise is passed through untouched.
  assert.ok(returned instanceof Promise);
  resolveDispatch();
  await returned;
});
