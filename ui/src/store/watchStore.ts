import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type { WatchMode, WatchNotice, WatchStatusEvent } from '../api/types';

/**
 * How each open repository's changes are currently detected (DESIGN.md 4.4).
 *
 * The engine pushes a notice on every mode *transition* (`ShellEvent.watchChanged`)
 * and answers the current one on request (`watchStatus`). Both land here, so the
 * strip reads one map regardless of whether this window opened the repository,
 * attached to it later, or shares it with a second window (4.12.3: 事件与查询双通道,
 * because a push alone cannot reach a subscriber that did not exist yet).
 *
 * Nothing in here is a change list. The change list is correct in every mode;
 * only its *lateness* differs, which is why the notice is a status-strip concern
 * and never a snapshot field.
 */
interface WatchState {
  notices: Record<string, WatchNotice>;
  /**
   * Keyed read failures, kept for the console/log path. A notice that could not
   * be read is deliberately *not* rendered: "we do not know" is not a claim that
   * updates are lagging, and the strip must not assert one (5.10 错误要说明发生了什么).
   */
  errors: Record<string, string>;
  /** Records a pushed transition. */
  apply: (event: WatchStatusEvent) => void;
  /** Records the mode an open already reported, before any event can arrive. */
  seed: (repoId: string, notice: WatchNotice) => void;
  refresh: (repoId: string) => Promise<void>;
  clear: (repoId: string) => void;
}

/**
 * One in-flight read per repository, so a tab switch that overlaps a pushed
 * transition cannot issue the same query twice (same shape as `opsStore`).
 */
const inFlight = new Map<string, Promise<void>>();

/**
 * Per-repository count of pushed transitions. A read answers with the mode as of
 * the moment it ran, which may be *before* a transition that already reached this
 * window over the event channel; without this counter a slower reply would repaint
 * a recovered repository as still degraded. The counter is bumped by `apply` and
 * compared before a reply is stored, so the push always wins.
 */
const pushed = new Map<string, number>();

export const useWatchStore = create<WatchState>((set) => ({
  notices: {},
  errors: {},

  apply: (event) => {
    pushed.set(event.repoId, (pushed.get(event.repoId) ?? 0) + 1);
    set((state) => ({ notices: { ...state.notices, [event.repoId]: event.notice } }));
  },

  seed: (repoId, notice) => {
    set((state) => ({ notices: { ...state.notices, [repoId]: notice } }));
  },

  refresh: (repoId) => {
    const pending = inFlight.get(repoId);
    if (pending) return pending;
    const seen = pushed.get(repoId) ?? 0;
    const request = api
      .dispatch({ type: 'watchStatus', repoId })
      .then((notice) => {
        if ((pushed.get(repoId) ?? 0) !== seen) return;
        set((state) => ({ notices: { ...state.notices, [repoId]: notice } }));
      })
      .catch((error: unknown) => {
        const apiError = toApiError(error);
        set((state) => ({ errors: { ...state.errors, [repoId]: apiError.messageKey } }));
      })
      .finally(() => {
        inFlight.delete(repoId);
      });
    inFlight.set(repoId, request);
    return request;
  },

  clear: (repoId) => {
    inFlight.delete(repoId);
    pushed.delete(repoId);
    set((state) => {
      const notices = { ...state.notices };
      const errors = { ...state.errors };
      delete notices[repoId];
      delete errors[repoId];
      return { notices, errors };
    });
  },
}));

/**
 * Whether a mode deserves a strip indicator.
 *
 * `native` is excluded for the same reason as `WatchMode::is_degraded`
 * (core/src/app/watcher.rs): the engine's default is native watching, and an
 * indicator for it would put a warning mark on every healthy repository — the
 * strip is reserved for states the user has to know about (2.5).
 *
 * `parked` is excluded for a reason the engine does not share, which is why this
 * is not simply `is_degraded` translated. The engine reports parked because the
 * shell has to know a watcher stopped (4.7); the strip is the wrong place to say
 * it, because a parked repository is never the one in the foreground, so the
 * notice would be painted for a repo the user is not looking at. The tab badge
 * owns that fact instead (`RepoTabStrip`). Keep the two predicates separate
 * unless the strip gains a per-tab scope.
 */
export function isWatchDegraded(mode: WatchMode): boolean {
  return mode !== 'native' && mode !== 'parked';
}
