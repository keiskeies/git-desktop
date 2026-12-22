/**
 * Contract guards for DESIGN.md 2.10.5 「文件级按钮需确认」 — the file-level
 * Accept Yours / Accept Theirs lane (commit-panel node menu rows + the
 * editor's binary side buttons), pinned on the runner in lib/conflictOps.ts
 * (the conflictNodeMenu.test.ts way: no DOM, identity `t`, spy dispatch).
 *
 * What each test defends:
 * 1. the dialog names the discarded side per button — the side rides the KEY
 *    CHOICE, so the test pins WHICH key fires for ours vs theirs;
 * 2. the discard amount is the engine's own count: the dialog body receives
 *    exactly `conflictDetail.conflictCount` (zero/one/many), never a UI tally;
 * 3. nothing to discard (zero parsed blocks, readable, not binary) ⇒ no dialog
 *    at all, the write proceeds directly;
 * 4. cancelling dispatches no write command — only the read-only
 *    `conflictDetail` may have been dispatched when the dialog closes;
 * 5. damaged markers must NOT read as "zero blocks, nothing to discard" — the
 *    engine's own comment says damaged text used to parse into zero and be
 *    mistaken for fully resolved, so the runner still asks, number-free.
 * Copy is an IDENTITY table (plus the `count`/`path` interpolations), so the
 * test pins WHICH KEY and WHICH engine number each branch prints without
 * restating prose; check-i18n proves the keys exist in both locales.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  runAcceptFileSideResolution,
  type AcceptFileSideConfirmOptions,
  type AcceptFileSideOutcome,
  type ConflictOpsHost,
} from '../conflictOps';
import type { ConflictContentDto, ConflictDetailDto, RepoCommand } from '../../api/types';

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
  run(side: 'ours' | 'theirs'): Promise<AcceptFileSideOutcome>;
}

/**
 * The whole seam set: `dispatch` answers the three commands the runner may
 * send (spy records every one), `confirm` captures the dialog options without
 * ever invoking onOk itself (tests invoke it explicitly — a real modal only
 * does), and host.toasts/busy make the side effects observable.
 */
function harness(responses: { detail?: ConflictDetailDto; content?: ConflictContentDto; fail?: 'detail' | 'content' | 'save' } = {}): Harness {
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
    if (command.type === 'conflictDetail') {
      if (responses.fail === 'detail') throw new Error('read refused');
      return responses.detail ?? detail();
    }
    if (command.type === 'conflictContent') {
      if (responses.fail === 'content') throw new Error('read refused');
      return responses.content ?? content();
    }
    if (command.type === 'saveResolution') {
      if (responses.fail === 'save') throw new Error('write refused');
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
    run: (side) =>
      runAcceptFileSideResolution(host, { repoId: 'r1', path: 'src/a.ts', side }, (options) => confirms.push(options), dispatch),
  };
}

const WRITE_COMMANDS = /save|stage|add|commit|edit|resolve|abort|continue/i;

/**
 * Flush the microtask chain: the runner reaches `confirm` only after awaiting
 * its read-only detail dispatch, so a synchronous test body must yield one
 * macrotask turn before the captured dialog options exist.
 */
const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

test('each button names its own side through its own key pair, danger OK, cancel reuses context.cancel', async () => {
  for (const [side, title, body, ok] of [
    ['ours', 'conflict.acceptOursTitle', 'conflict.acceptOursBody', 'conflict.chooseOurs'],
    ['theirs', 'conflict.acceptTheirsTitle', 'conflict.acceptTheirsBody', 'conflict.chooseTheirs'],
  ] as const) {
    const h = harness();
    const promise = h.run(side);
    await settle();
    assert.equal(h.confirms.length, 1, `${side}: exactly one dialog`);
    const options = h.confirms[0];
    // The side is named by the KEY (a locale words its own side names); the
    // title interpolates the path so the dialog says WHICH file.
    assert.equal(options.title, title + '<path=src/a.ts>');
    assert.equal(options.content, body + '<count=1>');
    assert.equal(options.okText, ok);
    assert.equal(options.cancelText, 'context.cancel');
    // The loss is real and not undoable, so OK is the dangerous button.
    assert.deepEqual(options.okButtonProps, { danger: true });
    // Cancel the dialog; nothing else may have been dispatched than the read.
    options.onCancel();
    assert.equal(await promise, 'cancelled');
  }
});

test('the body count is exactly the engine conflictCount (one / many), never a UI tally', async () => {
  for (const count of [1, 7]) {
    const h = harness({ detail: detail({ conflictCount: count }) });
    const promise = h.run('ours');
    await settle();
    assert.equal(h.confirms[0].content, `conflict.acceptOursBody<count=${count}>`);
    h.confirms[0].onCancel();
    assert.equal(await promise, 'cancelled');
  }
});

test('zero parsed blocks with readable markers: no dialog, the file resolves directly', async () => {
  const h = harness({ detail: detail({ conflictCount: 0 }) });
  const outcome = await h.run('theirs');
  // Nothing of the other side exists to lose, so asking would train the user
  // to click through real warnings (2.10.5 gates LOSS, not ceremony).
  assert.equal(h.confirms.length, 0);
  assert.equal(outcome, 'saved');
  assert.deepEqual(h.dispatched.map((c) => c.type), ['conflictDetail', 'conflictContent', 'saveResolution']);
  assert.deepEqual(h.successes, ['conflict.saved']);
});

test('cancel dispatches no write command — only the read-only detail read happened', async () => {
  const h = harness({ detail: detail({ conflictCount: 4 }) });
  const promise = h.run('ours');
  await settle();
  const options = h.confirms[0];
  // A real modal also closes on mask/X without a dedicated onCancel click;
  // not invoking either terminal callback is the "still open" case, so the
  // test cancels the way AntD does.
  options.onCancel();
  assert.equal(await promise, 'cancelled');
  assert.deepEqual(h.dispatched.map((c) => c.type), ['conflictDetail']);
  assert.equal(h.dispatched.some((c) => WRITE_COMMANDS.test(c.type)), false);
  assert.deepEqual(h.successes, []);
  assert.deepEqual(h.errors, []);
  // Busy is always released, even on cancel.
  assert.deepEqual(h.busy, [true, false]);
});

test('binary conflict: the dialog still asks, with a count-free body', async () => {
  // Binary files carry no parseable blocks, so a {{count}} body would print
  // "0 conflict block(s)" as a lie; the branch keys say what is actually lost.
  for (const [side, body] of [
    ['ours', 'conflict.acceptBinaryOursBody'],
    ['theirs', 'conflict.acceptBinaryTheirsBody'],
  ] as const) {
    const h = harness({ detail: detail({ binary: true, conflictCount: 0 }) });
    const promise = h.run(side);
    await settle();
    assert.equal(h.confirms.length, 1);
    assert.equal(h.confirms[0].content, body);
    h.confirms[0].onCancel();
    assert.equal(await promise, 'cancelled');
  }
});

test('damaged markers never read as zero-loss: the dialog asks with the number-free damaged body', async () => {
  // Engine truth (conflict_detail): damaged text "used to parse into zero
  // blocks and read as fully resolved" — the runner must not repeat that bug.
  for (const [side, body] of [
    ['ours', 'conflict.acceptDamagedOursBody'],
    ['theirs', 'conflict.acceptDamagedTheirsBody'],
  ] as const) {
    // The token is opaque to the runner; a namespace-free value keeps
    // check-i18n's broad literal scan out of it (the runner must not care
    // WHICH damage key the engine carried, only that one is present).
    const h = harness({ detail: detail({ conflictCount: 0, parseError: 'markers damaged beyond parsing' }) });
    const promise = h.run(side);
    await settle();
    assert.equal(h.confirms.length, 1, `${side}: damaged ≠ nothing to discard`);
    assert.equal(h.confirms[0].content, body);
    h.confirms[0].onCancel();
    assert.equal(await promise, 'cancelled');
  }
});

test('OK writes exactly conflictDetail → conflictContent → saveResolution with the chosen side', async () => {
  const h = harness({ detail: detail({ conflictCount: 2 }) });
  const promise = h.run('theirs');
  await settle();
  await h.confirms[0].onOk();
  assert.equal(await promise, 'saved');
  assert.deepEqual(h.dispatched.map((c) => c.type), ['conflictDetail', 'conflictContent', 'saveResolution']);
  const save = h.dispatched[2];
  assert.equal(save.type === 'saveResolution' && save.content, 'THEIRS');
  assert.deepEqual(h.successes, ['conflict.saved']);
  assert.deepEqual(h.busy, [true, false]);
});

test('a missing side refuses honestly: sideMissing toast, no save, no success', async () => {
  // Delete/add arms have no theirs (or no ours) in the index; the old lane's
  // honest refusal survives the gate (same key the editor already used).
  const h = harness({ detail: detail({ conflictCount: 1 }), content: content({ theirs: undefined }) });
  const promise = h.run('theirs');
  await settle();
  await h.confirms[0].onOk();
  assert.equal(await promise, 'side-missing');
  assert.deepEqual(h.errors, ['conflict.sideMissing']);
  assert.deepEqual(h.successes, []);
  assert.equal(h.dispatched.some((c) => c.type === 'saveResolution'), false);
});

test('a failing read or write goes through the single error lane, and busy is released', async () => {
  for (const fail of ['detail', 'save'] as const) {
    const h = harness({ fail });
    const promise = h.run('ours');
    await settle();
    if (h.confirms.length > 0) await h.confirms[0].onOk();
    assert.equal(await promise, 'failed');
    assert.equal(h.errors.length, 1);
    assert.deepEqual(h.successes, []);
    assert.deepEqual(h.busy, [true, false]);
    if (fail === 'detail') assert.equal(h.confirms.length, 0);
  }
});
