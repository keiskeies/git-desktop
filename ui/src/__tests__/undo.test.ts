/**
 * Gate tests for the post-operation undo offer (lib/undo.ts, DESIGN.md 2.9.4).
 * What each assertion falsifies:
 *  - a record stamped before `startedAtMs` must NOT be offered (would regress
 *    if the `<` comparison were dropped or the bound flipped);
 *  - a record stamped at/after `startedAtMs` MUST be offered (would regress if
 *    the bound were too strict, e.g. `<=`);
 *  - a wrong-kind record must still be refused even when fresh (the kind gate);
 *  - a rejecting `undoState` call must leave the caller unharmed — a failed
 *    undo probe must never turn a successful operation into an error.
 * The engine boundary is stubbed at `window.__TAURI_INTERNALS__.invoke` (read
 * lazily per call by @tauri-apps/api/core), so the tests exercise the real
 * `api.dispatch` path without hand-edited bindings.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { UndoStateDto } from '../api/types';
import { offerUndo } from '../lib/undo';
import { useUndoStore } from '../store/undoStore';

type InvokeHandler = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;

/** Routes every Tauri invoke through `handler` for the duration of one test. */
function withInvoke(handler: InvokeHandler, body: () => Promise<void>): Promise<void> {
  const win = globalThis as unknown as { window: Record<string, unknown> };
  win.window.__TAURI_INTERNALS__ = {
    invoke: (cmd: string, args?: Record<string, unknown>) => handler(cmd, args ?? {}),
  };
  return body().finally(() => {
    delete win.window.__TAURI_INTERNALS__;
    useUndoStore.getState().dismiss();
  });
}

const STARTED_AT = 1_700_000_000_000;

/** Builds the payload `undoState` answers with for one latest record. */
function undoState(kind: string, timestampMs: number, eligibility = 'allowed'): UndoStateDto {
  return {
    eligibility,
    record: {
      id: `${timestampMs}-nonce`,
      kind,
      repoId: 'repo',
      timestampMs,
      before: { head: 'x', branch: 'main', oid: 'x' },
      after: { head: 'y', branch: 'main', oid: 'y' },
      summary: null,
    },
  } as unknown as UndoStateDto;
}

test('offerUndo: refuses a record stamped before the operation started', async () => {
  const state = undoState('checkout', STARTED_AT - 1);
  await withInvoke(async () => state, async () => {
    await offerUndo('repo', ['checkout'], STARTED_AT);
    assert.equal(useUndoStore.getState().offer, null);
  });
});

test('offerUndo: offers a record stamped at or after the operation started', async () => {
  for (const stamp of [STARTED_AT, STARTED_AT + 250]) {
    const state = undoState('checkout', stamp);
    await withInvoke(async () => state, async () => {
      await offerUndo('repo', ['checkout'], STARTED_AT);
      const offer = useUndoStore.getState().offer;
      assert.equal(offer?.kind, 'checkout');
      assert.equal(offer?.repoId, 'repo');
    });
  }
});

test('offerUndo: refuses a fresh record of the wrong kind', async () => {
  const state = undoState('reset', STARTED_AT + 10);
  await withInvoke(async () => state, async () => {
    await offerUndo('repo', ['checkout'], STARTED_AT);
    assert.equal(useUndoStore.getState().offer, null);
  });
});

test('offerUndo: a rejecting undoState probe never throws out of a successful operation', async () => {
  await withInvoke(
    async () => Promise.reject(new Error('engine exploded')),
    async () => {
      await offerUndo('repo', ['checkout'], STARTED_AT);
      assert.equal(useUndoStore.getState().offer, null);
    },
  );
});
