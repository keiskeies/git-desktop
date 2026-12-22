/**
 * Focused unit guards for the refuse-first force ladder in lib/branchOps.ts
 * (the engine refuses `branch.not_merged` first, and only that refusal may
 * open a danger confirm offering force — the posture of RecoveryDto.
 * destructive, core/src/api/mod.rs). The engine boundary is stubbed at
 * `window.__TAURI_INTERNALS__.invoke` like branch-delete-undo.test.ts, so the
 * real `api.dispatch` + `toApiError` path runs (acceptFileSideConfirm.test.ts
 * style: identity `t`, captured dialog options, explicit onOk/onCancel).
 *
 * What each test falsifies:
 * (a) a plain success never opens a dialog — no pre-emptive force friction;
 * (b) a `branch.not_merged` refusal opens exactly ONE danger confirm, and the
 *     refusal alone dispatches, refreshes and probes nothing while it is open;
 * (c) OK re-dispatches with `force: true` (and nothing else), then refreshes
 *     before offering undo, exactly once;
 * (d) cancel re-dispatches nothing and resolves `{ kind: 'cancelled' }` — the
 *     value both hosts use to suppress their success toast;
 * (e) an unrelated failure (`branch.checked_out`) propagates unchanged, no
 *     dialog, no undo probe;
 * (f) a FAILED force re-dispatch rejects with the force failure's own wording,
 *     not the original refusal's, and never reaches refresh or the offer.
 * Copy is pinned as identity keys (plus the `name` interpolation), so the test
 * proves the dialog names the branch without restating prose; check-i18n
 * proves the keys exist in both locales.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { deleteLocalBranch, type DeleteBranchUi } from '../branchOps';
import { messageKeyOf } from '../repoOps';
import { useUndoStore } from '../../store/undoStore';

/** Identity translator: every string carries the catalog key plus the interpolated name. */
const t = (key: string, options?: Record<string, unknown>): string =>
  typeof options?.name === 'string' ? `${key}<${options.name}>` : key;

type ConfirmOptions = Parameters<DeleteBranchUi['confirm']>[0];

const REPO_ID = 'repo';
const NAME = 'feature/gone';

/** The engine's refusal payloads, shaped as the real boundary rejects (see toApiError). */
const notMerged = { code: 'E_BRANCH_NOT_MERGED', messageKey: 'branch.not_merged' };
const checkedOut = { code: 'E_BRANCH_CHECKED_OUT', messageKey: 'branch.checked_out' };

interface Harness {
  ui: DeleteBranchUi;
  confirms: ConfirmOptions[];
  /** deleteBranch `force` flags in dispatch order. */
  deletes: boolean[];
  /** Every invoke, labelled the way branch-delete-undo.test.ts labels them. */
  seen: string[];
  /** Flushes the refusal through the await chain so a pending dialog is observable. */
  settle(): Promise<void>;
}

/**
 * One seam set: a fake engine plus a capturing modal. The engine refuses
 * plain deletes while `refusePlain` holds, answers `forceFail` to forced
 * ones, and stamps its undo record when a delete succeeds (the record is
 * stamped at handling time, so the freshness gate's "record ≥ startedAtMs"
 * bound is exercised, not bypassed).
 */
function harness(options: { refusePlain?: unknown; forceFail?: unknown } = {}): Harness {
  const confirms: ConfirmOptions[] = [];
  const deletes: boolean[] = [];
  const seen: string[] = [];
  let stampMs = 0;
  const win = globalThis as unknown as { window: Record<string, unknown> };
  win.window.__TAURI_INTERNALS__ = {
    invoke: async (cmd: string, args?: Record<string, unknown>) => {
      const command = (args?.command ?? {}) as { type?: string; force?: unknown };
      seen.push(command.type ? `dispatch:${command.type}` : cmd);
      if (command.type === 'deleteBranch') {
        deletes.push(command.force === true);
        if (command.force !== true && options.refusePlain !== undefined) {
          return Promise.reject(options.refusePlain);
        }
        if (command.force === true && options.forceFail !== undefined) {
          return Promise.reject(options.forceFail);
        }
        stampMs = Date.now();
        return { repoId: REPO_ID, generation: 1, headBranch: 'main', detached: false };
      }
      if (command.type === 'undoState') {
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
        };
      }
      if (cmd === 'repo_refresh') return { repoId: REPO_ID, generation: 1, headBranch: 'main', detached: false };
      if (cmd === 'repo_branch_tree') return { head: null, local: [], remotes: [], tags: [] };
      return null;
    },
  };
  return {
    ui: {
      t,
      confirm: (dialog) => {
        confirms.push(dialog);
      },
    },
    confirms,
    deletes,
    seen,
    settle: () => new Promise((resolve) => setTimeout(resolve, 0)),
  };
}

/** Store + invoke stub teardown, shared by every test. */
const cleanup = () => {
  delete (globalThis as unknown as { window: Record<string, unknown> }).window.__TAURI_INTERNALS__;
  useUndoStore.getState().dismiss();
};

test('ladder (a): a plain successful delete never opens any dialog', async () => {
  const h = harness();
  try {
    const outcome = await deleteLocalBranch(REPO_ID, NAME, h.ui);
    assert.deepEqual(outcome, { kind: 'deleted' });
    assert.deepEqual(h.deletes, [false]);
    assert.equal(h.confirms.length, 0);
    assert.equal(useUndoStore.getState().offer?.kind, 'delete_branch');
  } finally {
    cleanup();
  }
});

test('ladder (b): the refusal opens one danger dialog and nothing else runs before OK', async () => {
  const h = harness({ refusePlain: notMerged });
  try {
    const pending = deleteLocalBranch(REPO_ID, NAME, h.ui);
    await h.settle();
    // Exactly one dialog, and it is the engine-refusal one: named branch,
    // honest body, danger button — pinned by key, not by restated prose.
    assert.equal(h.confirms.length, 1);
    const dialog = h.confirms[0];
    assert.equal(dialog.title, `branch.forceDeleteTitle<${NAME}>`);
    assert.equal(dialog.content, `branch.forceDeleteBody<${NAME}>`);
    assert.equal(dialog.okText, 'branch.forceDeleteOk');
    assert.equal(dialog.cancelText, 'context.cancel');
    assert.deepEqual(dialog.okButtonProps, { danger: true });
    // The refusal alone changed nothing: the dialog is the only event after
    // the refused dispatch — no second dispatch, no refresh, no undo probe.
    assert.deepEqual(h.seen, ['dispatch:deleteBranch']);
    assert.deepEqual(h.deletes, [false]);
    // Dismissal is terminal and silent: AntD fires onCancel for the cancel
    // button, the mask and the X alike, and every one means "delete nothing".
    dialog.onCancel();
    assert.deepEqual(await pending, { kind: 'cancelled' });
    assert.deepEqual(h.seen, ['dispatch:deleteBranch']);
  } finally {
    cleanup();
  }
});

test('ladder (c): OK re-dispatches force:true, refreshes, then offers undo exactly once', async () => {
  const h = harness({ refusePlain: notMerged });
  try {
    const pending = deleteLocalBranch(REPO_ID, NAME, h.ui);
    await h.settle();
    assert.equal(h.confirms.length, 1);
    await h.confirms[0].onOk();
    assert.deepEqual(await pending, { kind: 'deleted' });
    // Plain attempt first, forced second — never the reverse, never two dialogs.
    assert.deepEqual(h.deletes, [false, true]);
    assert.equal(h.confirms.length, 1);
    const offer = useUndoStore.getState().offer;
    assert.equal(offer?.kind, 'delete_branch');
    assert.equal(offer?.repoId, REPO_ID);
    // The force success keeps the refresh-before-offer ordering, and the undo
    // probe runs exactly once across the whole ladder.
    const refreshIdx = h.seen.indexOf('repo_refresh');
    const offerIdx = h.seen.indexOf('dispatch:undoState');
    assert.ok(refreshIdx >= 0 && offerIdx > refreshIdx, `expected refresh before undo probe in ${h.seen}`);
    assert.equal(h.seen.filter((entry) => entry === 'dispatch:undoState').length, 1);
  } finally {
    cleanup();
  }
});

test('ladder (d): cancel re-dispatches nothing and resolves as cancelled', async () => {
  const h = harness({ refusePlain: notMerged });
  try {
    const pending = deleteLocalBranch(REPO_ID, NAME, h.ui);
    await h.settle();
    assert.equal(h.confirms.length, 1);
    h.confirms[0].onCancel();
    assert.deepEqual(await pending, { kind: 'cancelled' });
    assert.deepEqual(h.deletes, [false]);
    assert.deepEqual(h.seen, ['dispatch:deleteBranch']);
    // A refused delete leaves no undo record to find (router.rs short-circuits
    // with_undo), so probing undoState after a cancel would be noise.
    assert.equal(h.seen.includes('dispatch:undoState'), false);
    assert.equal(h.seen.includes('repo_refresh'), false);
    assert.equal(useUndoStore.getState().offer, null);
  } finally {
    cleanup();
  }
});

test('ladder (e): an unrelated failure propagates with no dialog at all', async () => {
  const h = harness({ refusePlain: checkedOut });
  try {
    const error = await deleteLocalBranch(REPO_ID, NAME, h.ui).then(
      () => null,
      (caught: unknown) => caught,
    );
    assert.ok(error, 'the checked_out failure must reject, not resolve');
    // The refusal that is not `branch.not_merged` keeps its own wording all
    // the way to the host error lane — the ladder must not guess about it.
    assert.equal(messageKeyOf(error), 'branch.checked_out');
    assert.equal(h.confirms.length, 0);
    assert.deepEqual(h.deletes, [false]);
    assert.equal(h.seen.includes('dispatch:undoState'), false);
    assert.equal(h.seen.includes('repo_refresh'), false);
    assert.equal(useUndoStore.getState().offer, null);
  } finally {
    cleanup();
  }
});

test('ladder (f): a failed force rejects with the force failure, not the refusal', async () => {
  const h = harness({ refusePlain: notMerged, forceFail: { code: 'E_UNKNOWN', messageKey: 'branch.delete_failed' } });
  try {
    const pending = deleteLocalBranch(REPO_ID, NAME, h.ui);
    await h.settle();
    assert.equal(h.confirms.length, 1);
    // onOk must not reject: a rejected onOk leaves the AntD dialog open with
    // no explanation, so the failure travels through the promise instead.
    await h.confirms[0].onOk();
    const error = await pending.then(
      () => null,
      (caught: unknown) => caught,
    );
    assert.ok(error, 'the failed force must reject to the host error lane');
    assert.equal(messageKeyOf(error), 'branch.delete_failed');
    assert.deepEqual(h.deletes, [false, true]);
    // No success lanes after a failed force: no refresh, no undo probe, no badge.
    assert.equal(h.seen.includes('repo_refresh'), false);
    assert.equal(h.seen.includes('dispatch:undoState'), false);
    assert.equal(useUndoStore.getState().offer, null);
  } finally {
    cleanup();
  }
});
