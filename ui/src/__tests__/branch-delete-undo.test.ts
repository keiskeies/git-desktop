/**
 * Wiring tests for the local branch-delete undo offer (lib/branchOps.ts,
 * DESIGN.md 2.9.4 — the engine lane it tests against appends an oplog record of
 * wire kind `delete_branch`, core/src/app/router.rs `undo_kind_str`).
 * What each assertion falsifies:
 *  - success must leave a `delete_branch` offer in the undo store (regresses if
 *    the offer call is dropped or the kind string drifts);
 *  - the freshness anchor must be read *before* the dispatch: the fake engine
 *    stamps its record at the instant it handles the delete and resolves the
 *    delete only after a delay, so a post-await anchor would be stamped newer
 *    than the record and `offerUndo`'s gate would refuse it (regresses if the
 *    `Date.now()` read is moved after the await);
 *  - a failed delete must reject to the caller's error lane, show no offer, and
 *    not even probe `undoState` (regresses if the offer is moved outside the
 *    success path);
 *  - the offer must arrive only after the state refresh, so no badge appears
 *    over panes still listing the deleted branch (regresses if the offer is
 *    awaited before `refreshRepoState`).
 * The engine boundary is stubbed at `window.__TAURI_INTERNALS__.invoke`, the
 * same seam as undo.test.ts, so the real `api.dispatch` path runs without
 * hand-edited bindings.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { UndoStateDto } from '../api/types';
import { deleteLocalBranch, type DeleteBranchUi } from '../lib/branchOps';
import { useUndoStore } from '../store/undoStore';

type InvokeHandler = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;

const REPO_ID = 'repo';

/**
 * A ui double that records every dialog the ladder tries to open. Real hosts
 * pass their translator + modal (BranchPane/TitleBar); here the identity t
 * proves only which keys the ladder asks for, and `confirms` proves whether a
 * dialog opened at all — the ordinary delete path must never open one.
 */
function quietUi(): DeleteBranchUi & { confirms: unknown[] } {
  const confirms: unknown[] = [];
  return {
    t: (key) => key,
    confirm: (options) => {
      confirms.push(options);
    },
    confirms,
  };
}

/** Routes invokes through `handler`, tracking call order, and resets the store. */
function withInvoke(
  handler: InvokeHandler,
  body: (seen: string[]) => Promise<void>,
): Promise<void> {
  const seen: string[] = [];
  const win = globalThis as unknown as { window: Record<string, unknown> };
  win.window.__TAURI_INTERNALS__ = {
    invoke: (cmd: string, args?: Record<string, unknown>) => {
      seen.push(label(cmd, args ?? {}));
      return handler(cmd, args ?? {});
    },
  };
  return body(seen).finally(() => {
    delete win.window.__TAURI_INTERNALS__;
    useUndoStore.getState().dismiss();
  });
}

/** Identifies one call the way the assertions read it. */
function label(cmd: string, args: Record<string, unknown>): string {
  const command = args.command as { type?: string } | undefined;
  return command?.type ? `dispatch:${command.type}` : cmd;
}

const deleteDelay = () => new Promise((resolve) => setTimeout(resolve, 6));

/** The deleteBranch success payload a real engine answers: a fresh snapshot. */
const snapshotDto = () => ({ repoId: REPO_ID, generation: 1, headBranch: 'main', detached: false });

/** Builds the `undoState` answer as if the delete just appended its record. */
function undoStateForDelete(stampMs: number): UndoStateDto {
  return {
    eligibility: 'allowed',
    record: {
      id: `${stampMs}-nonce`,
      kind: 'delete_branch',
      repoId: REPO_ID,
      timestampMs: stampMs,
      before: { head: 'x', branch: 'main', oid: 'x' },
      after: { head: 'y', branch: 'main', oid: 'y' },
      summary: null,
    },
  } as unknown as UndoStateDto;
}

test('successful delete offers a delete_branch undo, anchored before the dispatch', async () => {
  let stampMs = 0;
  await withInvoke(
    async (cmd, args) => {
      const command = args.command as { type?: string; repoId?: string; name?: string };
      if (cmd === 'repo_refresh') return snapshotDto();
      if (cmd === 'repo_branch_tree') return { head: null, local: [], remotes: [], tags: [] };
      switch (command?.type) {
        case 'deleteBranch': {
          // Engine truth: the record is stamped while the delete runs, and the
          // delete itself takes time — the anchor must already be older.
          stampMs = Date.now();
          await deleteDelay();
          assert.equal(command.repoId, REPO_ID);
          assert.equal(command.name, 'feature/gone');
          return snapshotDto();
        }
        case 'identity':
        case 'operationState':
          return null;
        case 'undoState':
          return undoStateForDelete(stampMs);
        default:
          return null;
      }
    },
    async (seen) => {
      const ui = quietUi();
      await deleteLocalBranch(REPO_ID, 'feature/gone', ui);
      // The ladder stays silent on the ordinary path: a merged branch deletes
      // with zero extra dialogs (requirement (a) at the integration seam).
      assert.equal(ui.confirms.length, 0);
      const offer = useUndoStore.getState().offer;
      assert.equal(offer?.kind, 'delete_branch');
      assert.equal(offer?.repoId, REPO_ID);
      // Refresh-then-offer ordering (the CommitListPane.runAction convention).
      const refreshIdx = seen.indexOf('repo_refresh');
      const offerIdx = seen.indexOf('dispatch:undoState');
      assert.ok(refreshIdx >= 0 && offerIdx > refreshIdx, `expected refresh before undo probe in ${seen}`);
    },
  );
});

test('failed delete rejects to the error lane and offers nothing', async () => {
  let probed = false;
  await withInvoke(
    async (cmd, args) => {
      const command = args.command as { type?: string };
      if (command?.type === 'deleteBranch') {
        return Promise.reject(new Error('branch not merged'));
      }
      if (command?.type === 'undoState') {
        probed = true;
        return null;
      }
      return cmd === 'repo_branch_tree' ? { head: null, local: [], remotes: [], tags: [] } : null;
    },
    async () => {
      const ui = quietUi();
      // The shim types `rejects` Promise-only; the call is made eagerly here,
      // which is exactly the moment the delete dispatch runs. The failure
      // carries an unrelated message key, so the ladder must not fire.
      await assert.rejects(deleteLocalBranch(REPO_ID, 'feature/gone', ui));
      assert.equal(ui.confirms.length, 0);
      assert.equal(useUndoStore.getState().offer, null);
      assert.equal(probed, false);
    },
  );
});

/** The engine refusal for an unmerged branch, as the real boundary surfaces it. */
const notMergedRefusal = () => ({ code: 'E_BRANCH_NOT_MERGED', messageKey: 'branch.not_merged' });

/** Flushes the refusal through the await chain so a pending dialog is observable. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

/**
 * A fake engine that refuses plain deletes and honors forced ones, stamping
 * its undo record exactly like the real one (test 1's convention). Records
 * every deleteBranch command so the force flags are assertable.
 */
function refusalEngine(deletes: { force: unknown }[]) {
  let stampMs = 0;
  return async (cmd: string, args: Record<string, unknown>) => {
    const command = args.command as { type?: string; force?: unknown };
    if (cmd === 'repo_refresh') return snapshotDto();
    if (cmd === 'repo_branch_tree') return { head: null, local: [], remotes: [], tags: [] };
    switch (command?.type) {
      case 'deleteBranch': {
        deletes.push({ force: command.force });
        if (command.force !== true) {
          return Promise.reject(notMergedRefusal());
        }
        stampMs = Date.now();
        await deleteDelay();
        return snapshotDto();
      }
      case 'identity':
      case 'operationState':
        return null;
      case 'undoState':
        return undoStateForDelete(stampMs);
      default:
        return null;
    }
  };
}

test('not_merged refusal opens exactly one danger dialog and dispatches nothing before OK', async () => {
  const deletes: { force: unknown }[] = [];
  await withInvoke(
    refusalEngine(deletes),
    async (seen) => {
      const ui = quietUi();
      const pending = deleteLocalBranch(REPO_ID, 'feature/gone', ui);
      await settle();
      assert.equal(ui.confirms.length, 1);
      // The refusal alone must not cascade: the dialog is the only thing the
      // ladder did after the refused dispatch — no second dispatch, no
      // refresh, no undo probe while the user is still deciding.
      assert.deepEqual(seen, ['dispatch:deleteBranch']);
      const options = ui.confirms[0] as { okButtonProps: unknown; onCancel: () => void };
      assert.deepEqual(options.okButtonProps, { danger: true });
      // Dismissal is terminal and silent: cancel resolves the promise as
      // `cancelled` (the hosts suppress their success toast on that value),
      // dispatches nothing further, and never probes undoState — a refused
      // delete leaves no undo record to find (router.rs short-circuits with_undo).
      options.onCancel();
      assert.deepEqual(await pending, { kind: 'cancelled' });
      assert.deepEqual(seen, ['dispatch:deleteBranch']);
      assert.equal(useUndoStore.getState().offer, null);
    },
  );
});

test('OK on the refusal dialog re-dispatches with force:true, refreshes, then offers undo once', async () => {
  const deletes: { force: unknown }[] = [];
  await withInvoke(
    refusalEngine(deletes),
    async (seen) => {
      const ui = quietUi();
      const pending = deleteLocalBranch(REPO_ID, 'feature/gone', ui);
      await settle();
      assert.equal(ui.confirms.length, 1);
      const options = ui.confirms[0] as { onOk: () => Promise<void> };
      void options.onOk();
      assert.deepEqual(await pending, { kind: 'deleted' });
      // Ladder shape: plain attempt first, forced second — never the reverse,
      // and never a force on the first dispatch.
      assert.deepEqual(deletes, [{ force: false }, { force: true }]);
      assert.equal(ui.confirms.length, 1);
      const offer = useUndoStore.getState().offer;
      assert.equal(offer?.kind, 'delete_branch');
      // The force success still refreshes before the undo probe, so the
      // ordering invariant of test 1 covers the ladder path too.
      const refreshIdx = seen.indexOf('repo_refresh');
      const offerIdx = seen.indexOf('dispatch:undoState');
      assert.ok(refreshIdx >= 0 && offerIdx > refreshIdx, `expected refresh before undo probe in ${seen}`);
      assert.equal(seen.filter((entry) => entry === 'dispatch:undoState').length, 1);
    },
  );
});
