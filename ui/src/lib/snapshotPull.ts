import type { Snapshot } from '../api/types';

/**
 * Decides *when* the shell asks the engine for a change list, and tracks which rows
 * it is entitled to skip (DESIGN.md 4.10 「大对象不随事件推：事件只带 oid / 路径，UI
 * 按需拉取」).
 *
 * The pushed `snapshot` event is a notice: head, counters, generation, no rows. Every
 * notice therefore implies exactly one question — "which rows?" — and the obvious
 * shell (fetch per notice) is wrong in three ways, one per method below.
 *
 * 1. **Bursts.** One IDE save-all can produce several notices before the watcher's
 *    debounce settles, and each fetch is a framed transfer. Only the newest answer
 *    matters, so at most one fetch runs per repository and a question arriving during
 *    it is merged into the single follow-up rather than queueing behind it.
 * 2. **Out-of-order answers.** Two concurrent fetches can land newest-first, letting
 *    an older reply overwrite newer rows. One fetch at a time removes the race, and
 *    {@link SnapshotPullCoordinator.remember} is what makes the skip check honest.
 * 3. **The wake case.** Returning to a parked tab shows rows the engine released when
 *    it suspended the session (4.7 「切回先渲染快照再后台刷新」), and no notice is
 *    coming for that — the shell has to ask. That is
 *    {@link SnapshotPullCoordinator.pull}, and because it carries no generation it is
 *    kept as its own flag inside [`PendingPull`] instead of being encoded as "some
 *    fetch is wanted".
 *
 * The coordinator owns one number per repository — the generation of the change rows
 * currently on screen — and that number is deliberately *not* read back from the
 * store. A notice patches head and counters on arrival (4.10 lets the badges settle
 * without the payload), so a watermark read from the same field would say "already
 * painted" the moment a notice landed and the rows would never be fetched. Advancing
 * only when rows actually move is the difference between a cache and a lie.
 *
 * It holds no state of its own beyond that map, so it is testable without a store;
 * the applier stays the single authority on whether rows are kept (the store's
 * generation guard), which keeps that rule from growing a second copy here.
 */

/**
 * What the next fetch still has to satisfy, per repository.
 *
 * Two independent questions travel together because they are asked by different
 * callers while a fetch is already running, and either one alone would be a lie
 * about the other: `wake` is somebody's verdict that the rows on screen cannot be
 * trusted (an activation, no generation attached), `generation` is the newest
 * notice whose rows nobody has fetched yet.
 *
 * They cannot collapse into one field. An activation arriving while a notice-driven
 * fetch is in flight used to overwrite the queued generation, and the run that
 * answered the wake then discharged it as though it had also answered the notice —
 * leaving the repository showing rows older than a notice it had *already painted
 * the counters from*, with no further notice coming to correct it. The reverse
 * collapse loses the wake the same way, and a wake is the one question no later
 * notice is obliged to ask.
 */
interface PendingPull {
  wake: boolean;
  generation: number | null;
}

export class SnapshotPullCoordinator {
  private inFlight = new Set<string>();

  private pending = new Map<string, PendingPull>();

  /** Generation of the rows last handed to `apply`, per repository. */
  private painted = new Map<string, number>();

  constructor(
    private readonly fetch: (repoId: string) => Promise<Snapshot>,
    private readonly apply: (snapshot: Snapshot) => void,
    private readonly report: (repoId: string, error: unknown) => void = () => undefined,
  ) {}

  /**
   * Rows at `generation` are on screen — called after every lane that replaces them,
   * including the ones that answer a command rather than a pull (open, stage, undo).
   * Monotonic: a reply the store rejected as stale cannot lower the watermark and
   * re-arm a pull for state that is already visible.
   */
  remember(repoId: string, generation: number): void {
    const known = this.painted.get(repoId);
    if (known === undefined || generation > known) this.painted.set(repoId, generation);
  }

  /** The generation of the rows currently painted; `-1` when nothing has been applied. */
  paintedGeneration(repoId: string): number {
    return this.painted.get(repoId) ?? -1;
  }

  /**
   * A notice arrived. Fetch only if it says something the painted rows do not already
   * cover: a notice and the rows it describes share a generation, so a notice at or
   * below what is on screen is a notice about state already visible.
   */
  note(repoId: string, generation: number): void {
    if (generation <= this.paintedGeneration(repoId)) return;
    this.request(repoId, { wake: false, generation });
  }

  /**
   * Ask unconditionally: the caller knows the rows on screen cannot be trusted and no
   * notice will say so. Used when a tab becomes visible again, where the engine may
   * have released the rows it published (4.7 挂起 releases the status engine).
   */
  pull(repoId: string): void {
    this.request(repoId, { wake: true, generation: null });
  }

  /** Forget a repository whose tab is gone; a later id must not inherit its state. */
  forget(repoId: string): void {
    this.pending.delete(repoId);
    this.inFlight.delete(repoId);
    this.painted.delete(repoId);
  }

  /** Test/diagnostic seam: is a fetch or a queued follow-up outstanding? */
  isBusy(repoId: string): boolean {
    return this.inFlight.has(repoId) || this.pending.has(repoId);
  }

  private request(repoId: string, question: PendingPull): void {
    if (this.inFlight.has(repoId)) {
      const queued = this.pending.get(repoId);
      this.pending.set(repoId, queued ? mergePending(queued, question) : question);
      return;
    }
    void this.run(repoId);
  }

  private async run(repoId: string): Promise<void> {
    this.inFlight.add(repoId);
    try {
      const snapshot = await this.fetch(repoId);
      // Watermark before applying so a re-entrant notice arriving inside `apply` sees
      // the rows it is about to describe as already on screen. The answer comes from a
      // live session, so it is never behind what is painted — the store's own staleness
      // guard stays the authority on whether the rows land.
      this.remember(repoId, snapshot.generation);
      this.apply(snapshot);
    } catch (error) {
      // The rows on screen stay as they are. A background pull must not rewrite a
      // workspace into an error pane: the next notice retries, and a failure the user
      // can act on reaches them through the command that failed (5.10 不重复打扰已经恢
      // 复的错误).
      this.report(repoId, error);
    } finally {
      this.inFlight.delete(repoId);
    }
    const next = this.pending.get(repoId);
    if (next === undefined) return;
    // Drained before re-issuing, which is what bounds the retry: this fetch answers the
    // questions asked during it and nothing more, so a repository that keeps refusing
    // settles after one follow-up instead of spinning. Recovery from there is the next
    // notice (a real new state) or the next activation.
    this.pending.delete(repoId);
    // A wake asked *during* this fetch cannot have been answered by it — the answer was
    // read before the question existed — so it always owes one more fetch. A queued
    // generation may have been answered: this fetch, or rows a concurrent command
    // applied inside it, can already be at or past it.
    if (next.wake) {
      void this.run(repoId);
      return;
    }
    if (next.generation !== null && next.generation > this.paintedGeneration(repoId)) {
      void this.run(repoId);
    }
  }
}

/**
 * Newest generation wins, and a wake survives the merge whichever way it arrived.
 * "The caller does not trust these rows" has no generation to lose, and a generation
 * has no bearing on that verdict — so the two are carried side by side rather than
 * traded against each other. See [`PendingPull`] for what collapsing them costs.
 */
function mergePending(current: PendingPull, next: PendingPull): PendingPull {
  return {
    wake: current.wake || next.wake,
    generation:
      current.generation === null
        ? next.generation
        : next.generation === null
          ? current.generation
          : Math.max(current.generation, next.generation),
  };
}
