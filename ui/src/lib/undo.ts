import { api } from '../api/commands';
import { useUndoStore } from '../store/undoStore';

/**
 * Offers "undo" after a successful mutation (2.9.4). The backend keeps the
 * operation log; the UI asks whether the latest record was produced by the
 * action we just ran, so an unrelated older record is never offered.
 *
 * `startedAtMs` is the instant the caller read *before issuing the mutation*
 * (never after awaiting it — a post-await stamp makes the freshness check
 * vacuous).
 */
export async function offerUndo(
  repoId: string,
  expectedKinds: string[],
  startedAtMs: number,
): Promise<void> {
  if (!repoId) return;
  try {
    const state = await api.dispatch({ type: 'undoState', repoId });
    if (state.eligibility !== 'allowed' || !state.record) return;
    if (expectedKinds.length > 0 && !expectedKinds.includes(state.record.kind)) return;
    // The kind check says the record is of *our* operation type, but not that
    // our operation wrote it: when our write succeeded yet appended no record,
    // an older same-kind record from this session would be offered, and
    // clicking it would roll back an unrelated operation. A record our call
    // appended can never be stamped before our call started — that is the
    // exact bound, so no age constant is needed. No skew tolerance either:
    // both stamps are Unix epoch milliseconds from this machine's clock (the
    // engine writes `SystemTime::now() - UNIX_EPOCH` in ms, core/src/app/
    // router.rs `now_ms()`; the renderer read `Date.now()`), and floor-to-ms
    // rounding is monotone in the right direction — the record write strictly
    // follows the `startedAtMs` read.
    if (state.record.timestampMs < startedAtMs) return;
    useUndoStore.getState().show(repoId, state.record.kind, state.record.summary ?? null);
  } catch {
    // An undo offer must never turn a successful operation into a failure.
  }
}
