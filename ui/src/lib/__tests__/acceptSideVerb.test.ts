/**
 * Contract guards for the verb gate on file-level Accept Yours / Accept Theirs:
 * the runner in lib/conflictOps.ts must never ask a content-loss question for
 * a state whose chosen side is a deletion, and never dispatch a write for a
 * state where the engine has no verb for the chosen side at all.
 *
 * The rule table is derived from the engine's measured pairs, cited on the
 * function itself (core/src/domain/change.rs `from_stages`/`deletes_ours`/
 * `deletes_theirs`/`removal_policy`), and this test pins the table AS DATA —
 * one entry per (state, side) pair — so a drift between the two sides is a
 * red test rather than a surprise toast:
 * - content: today's flow, unchanged, `sideMissing` still the race guard;
 * - removal: the deletion confirmation (resolveByRemoval* keys, danger OK),
 *   then exactly one `resolveByRemoval` dispatch — never `saveResolution`;
 * - none: no dialog, no dispatch, one guidance line joining the state hint
 *   and `conflict.manualNeeded` (zero new copy on purpose).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  acceptSideGuidance,
  acceptSideVerb,
  conflictStateOfContent,
  conflictStateOfStages,
  runAcceptFileSideResolution,
  type AcceptFileSideConfirmOptions,
  type AcceptFileSideOutcome,
  type ConflictOpsHost,
} from '../conflictOps';
import type { ConflictContentDto, ConflictDetailDto, ConflictState, RepoCommand } from '../../api/types';
import { ROW_HINT_SEPARATOR } from '../format';

/** Identity translator: every string carries the catalog key, plus the interpolated engine values. */
const t = (key: string, options?: Record<string, unknown>): string => {
  if (typeof options?.count === 'number') return `${key}<count=${options.count}>`;
  if (typeof options?.path === 'string') return `${key}<path=${options.path}>`;
  return key;
};

function detail(overrides: Partial<ConflictDetailDto> = {}): ConflictDetailDto {
  return { path: 'src/a.ts', blocks: [], merged: 'x', binary: false, conflictCount: 1, ...overrides };
}

function content(overrides: Partial<ConflictContentDto> = {}): ConflictContentDto {
  return { path: 'src/a.ts', ours: 'OURS', theirs: 'THEIRS', binary: false, ...overrides };
}

interface Harness {
  host: ConflictOpsHost;
  dispatched: RepoCommand[];
  confirms: AcceptFileSideConfirmOptions[];
  busy: boolean[];
  errors: string[];
  successes: string[];
  run(side: 'ours' | 'theirs', state?: ConflictState | null): Promise<AcceptFileSideOutcome>;
}

/**
 * Same seam set as acceptFileSideConfirm.test.ts, plus the `resolveByRemoval`
 * arm the removal lane is allowed to dispatch. Note the removal lane must NOT
 * be asserted through that file's WRITE_COMMANDS regex — it matches
 * 'resolveByRemoval' by spelling, so "cancel dispatched no write" is proven
 * here by the exact dispatched sequence instead.
 */
function harness(responses: { detail?: ConflictDetailDto; content?: ConflictContentDto } = {}): Harness {
  const dispatched: RepoCommand[] = [];
  const confirms: AcceptFileSideConfirmOptions[] = [];
  const busy: boolean[] = [];
  const errors: string[] = [];
  const successes: string[] = [];
  const host: ConflictOpsHost = {
    t,
    message: { error: (c) => errors.push(String(c)), success: (c) => successes.push(String(c)) },
    setBusy: (b) => busy.push(b),
  };
  const dispatch = async (command: RepoCommand): Promise<unknown> => {
    dispatched.push(command);
    if (command.type === 'conflictDetail') return responses.detail ?? detail();
    if (command.type === 'conflictContent') return responses.content ?? content();
    if (command.type === 'saveResolution' || command.type === 'resolveByRemoval') {
      // The store's applySnapshot is generation-guarded but tolerant of unknown
      // repoIds; a minimal shape keeps the spy honest about WHAT was sent.
      return { repoId: command.repoId, generation: 1 };
    }
    throw new Error(`unexpected command in test: ${command.type}`);
  };
  return {
    host,
    dispatched,
    confirms,
    busy,
    errors,
    successes,
    run: (side, state) =>
      runAcceptFileSideResolution(host, { repoId: 'r1', path: 'src/a.ts', side, state }, (options) => confirms.push(options), dispatch),
  };
}

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

/**
 * The whole table, once, cited where it is implemented. Keyed `${state}:${side}`:
 * any pair missing here, or added to the function without a row, fails the
 * `Object.keys` coverage assertion below — the list-of-fourteen problem is the
 * same as the list-of-seven problem conflictStates.test.ts refuses to have.
 */
const VERB_TABLE: Record<string, 'content' | 'removal' | 'none'> = {
  'both_modified:ours': 'content',
  'both_modified:theirs': 'content',
  'both_added:ours': 'content',
  'both_added:theirs': 'content',
  'deleted_by_them:ours': 'content',
  'deleted_by_them:theirs': 'removal',
  'deleted_by_us:ours': 'removal',
  'deleted_by_us:theirs': 'content',
  'added_by_us:ours': 'content',
  'added_by_us:theirs': 'none',
  'added_by_them:ours': 'none',
  'added_by_them:theirs': 'content',
  'both_deleted:ours': 'none',
  'both_deleted:theirs': 'none',
};

test('the (state, side) table is exactly the engine\'s measured pairs', () => {
  for (const [pair, verb] of Object.entries(VERB_TABLE)) {
    const [state, side] = pair.split(':') as [ConflictState, 'ours' | 'theirs'];
    assert.equal(acceptSideVerb(state, side), verb, pair);
  }
  // Full coverage: 7 states × 2 sides, no more, no less.
  assert.equal(Object.keys(VERB_TABLE).length, 14);
});

test('conflictStateOfStages mirrors from_stages, all-absent included', () => {
  const table: Array<[boolean, boolean, boolean, ConflictState | undefined]> = [
    [true, false, false, 'both_deleted'],
    [false, true, false, 'added_by_us'],
    [false, false, true, 'added_by_them'],
    [true, true, false, 'deleted_by_them'],
    [true, false, true, 'deleted_by_us'],
    [false, true, true, 'both_added'],
    [true, true, true, 'both_modified'],
    // Not unmerged is not a state — guessing one from the all-absent shape
    // would be how a clean file gets a conflict verb.
    [false, false, false, undefined],
  ];
  for (const [ancestor, ours, theirs, want] of table) {
    assert.equal(conflictStateOfStages(ancestor, ours, theirs), want, `${ancestor}${ours}${theirs}`);
  }
  // Wire presence is what the content read reports; `null` is as absent as
  // `undefined` (the DTO spells missing optional fields both ways).
  assert.equal(conflictStateOfContent({ base: null, ours: 'x', theirs: undefined }), 'added_by_us');
  assert.equal(conflictStateOfContent({ base: 'b', ours: null, theirs: null }), 'both_deleted');
  assert.equal(conflictStateOfContent({ base: null, ours: null, theirs: null }), undefined);
});

test('a deletion side gets the removal confirmation and exactly one resolveByRemoval dispatch', async () => {
  for (const [state, side] of [
    ['deleted_by_us', 'ours'],
    ['deleted_by_them', 'theirs'],
  ] as const) {
    const h = harness();
    const promise = h.run(side, state);
    await settle();
    assert.equal(h.confirms.length, 1, `${state}:${side}: exactly one dialog`);
    const options = h.confirms[0];
    // The honest deletion copy — NOT a "you lose N blocks" content dialog: the
    // copy builder's own keys, single-file body naming the path, danger OK.
    assert.equal(options.title, 'conflict.resolveByRemovalTitle');
    assert.equal(options.content, 'conflict.resolveByRemovalBody<path=src/a.ts>');
    assert.equal(options.okText, 'conflict.resolveByRemovalOk');
    assert.equal(options.cancelText, 'context.cancel');
    assert.deepEqual(options.okButtonProps, { danger: true });
    // Not even the detail read fires on this lane: a deleted file has no
    // blocks to count, and the engine re-checks removal_policy itself.
    assert.deepEqual(h.dispatched.map((c) => c.type), []);
    await options.onOk();
    assert.equal(await promise, 'removed');
    const removal = h.dispatched[0];
    assert.deepEqual(h.dispatched.map((c) => c.type), ['resolveByRemoval']);
    assert.equal(removal.type === 'resolveByRemoval' && removal.repoId, 'r1');
    assert.deepEqual(removal.type === 'resolveByRemoval' && removal.paths, ['src/a.ts']);
    assert.deepEqual(h.successes, ['conflict.saved']);
    assert.deepEqual(h.errors, []);
    assert.deepEqual(h.busy, [true, false]);
  }
});

test('cancelling the removal dialog dispatches nothing at all', async () => {
  const h = harness();
  const promise = h.run('ours', 'deleted_by_us');
  await settle();
  h.confirms[0].onCancel();
  assert.equal(await promise, 'cancelled');
  assert.deepEqual(h.dispatched, []);
  assert.deepEqual(h.successes, []);
  assert.deepEqual(h.errors, []);
  assert.deepEqual(h.busy, [true, false]);
});

test('a no-verb pair never opens a dialog and never dispatches: guidance toast only', async () => {
  const cases: Array<[ConflictState, 'ours' | 'theirs', string]> = [
    ['both_deleted', 'ours', 'conflict.stateBothDeletedHint'],
    ['both_deleted', 'theirs', 'conflict.stateBothDeletedHint'],
    ['added_by_us', 'theirs', 'conflict.stateAddedByUsHint'],
    ['added_by_them', 'ours', 'conflict.stateAddedByThemHint'],
  ];
  for (const [state, side, hintKey] of cases) {
    const h = harness();
    const outcome = await h.run(side, state);
    assert.equal(outcome, 'no-verb', `${state}:${side}`);
    // The chosen side does not exist to be accepted; there is nothing to
    // confirm and nothing to write, so the ONLY effect is the sentence
    // saying where the decision actually happens — the state hint joined
    // with the manual-guidance line, zero new copy.
    assert.equal(h.confirms.length, 0, `${state}:${side}: no dialog`);
    assert.deepEqual(h.dispatched, [], `${state}:${side}: no dispatch`);
    assert.deepEqual(h.errors, [hintKey + ROW_HINT_SEPARATOR + 'conflict.manualNeeded'], state);
    assert.equal(h.errors[0], acceptSideGuidance(t, state), 'runner and surfaces share one composition');
    assert.deepEqual(h.successes, []);
    assert.deepEqual(h.busy, [true, false]);
  }
});

test('content-class pairs keep the pre-gate flow exactly as it was', async () => {
  // Deletion-pair rows still accept the OTHER side as content (modify/delete
  // keeps its version), and the plain classes keep the engine-count dialog.
  for (const [state, side] of [
    ['deleted_by_us', 'theirs'],
    ['deleted_by_them', 'ours'],
    ['both_modified', 'ours'],
    ['both_added', 'theirs'],
  ] as const) {
    const h = harness();
    const promise = h.run(side, state);
    await settle();
    assert.equal(h.confirms.length, 1, `${state}:${side}`);
    // The per-side content dialog, engine count and all — the gate must not
    // alter the flow it passes through.
    assert.equal(
      h.confirms[0].content,
      `conflict.accept${side === 'ours' ? 'Ours' : 'Theirs'}Body<count=1>`,
      `${state}:${side}`,
    );
    await h.confirms[0].onOk();
    assert.equal(await promise, 'saved', `${state}:${side}`);
    assert.deepEqual(h.dispatched.map((c) => c.type), ['conflictDetail', 'conflictContent', 'saveResolution'], state);
    assert.deepEqual(h.successes, ['conflict.saved']);
  }
});

test('an unverified state keeps today\'s flow; sideMissing stays the race guard', async () => {
  for (const state of [undefined, null] as const) {
    const h = harness();
    const promise = h.run('ours', state);
    await settle();
    assert.equal(h.confirms.length, 1, `state=${String(state)}: ungated content flow`);
    await h.confirms[0].onOk();
    assert.equal(await promise, 'saved');
  }
  // A state the snapshot got wrong (file moved under it) still lands on the
  // honest refusal instead of a silent partial write.
  const h = harness({ content: content({ theirs: undefined }) });
  const promise = h.run('theirs', 'both_modified');
  await settle();
  await h.confirms[0].onOk();
  assert.equal(await promise, 'side-missing');
  assert.deepEqual(h.errors, ['conflict.sideMissing']);
  assert.deepEqual(h.successes, []);
});
