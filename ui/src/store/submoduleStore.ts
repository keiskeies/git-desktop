import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type { RepoCommand, RepoCommandResult, SubmoduleListDto } from '../api/types';

/**
 * Why the read side is not showing rows.
 *
 * There is no `unavailable` state here even though the worktree panel has one:
 * the submodule read lane falls back from the library lane to system git inside
 * the engine (session.rs `submodules`), so every session can answer this read,
 * and a failure is a genuine failed read rather than a missing capability.
 *
 * The write lane does not fall back (`RepoSession::submodule_lane` answers
 * `E_SUBMODULE_UNAVAILABLE` without one), so the panel *can* be looking at a
 * healthy list whose buttons cannot work. That is tracked separately as
 * `writeUnavailable` rather than folded into this union, because putting it here
 * would make a successful read claim something about a lane it never asked
 * about — and the read notice and the disabled buttons need different sentences.
 */
export type SubmodulePanelState = 'loading' | 'ready' | 'failed';

/** Wire code for "this session has no submodule write lane" (ports::E_SUBMODULE_UNAVAILABLE). */
const WRITE_UNAVAILABLE_CODE = 'E_SUBMODULE_UNAVAILABLE';

/** The two writes the panel can run; each answers with the list to adopt. */
type SubmoduleMutationCommand = Extract<
  RepoCommand,
  { type: 'submoduleUpdate'; request: unknown } | { type: 'submoduleSync'; request: unknown }
>;

export interface SubmodulePanel {
  /**
   * Last successful listing. Kept across a failed refresh because an empty list
   * is a positive claim about the repository ("this repo has no submodules") and
   * a spawn failure must not be rendered as one (DESIGN.md D32); the pane labels
   * the kept rows with the failure notice so they are never presented as current.
   */
  list: SubmoduleListDto | null;
  state: SubmodulePanelState;
  /** Engine message key of the last failed read, shown through `t(...)`. */
  error: string | null;
  /**
   * Selected rows, in the order the user picked them.
   *
   * Selection lives here rather than in the component because the dock unmounts
   * this pane whenever the user switches tabs, and losing a considered selection
   * — the rows someone deliberately picked out of a monorepo's list — to a tab
   * switch makes the batch command unusable. Pruned against every fresh listing
   * (see `prune` in `load`), so a path git no longer knows about can never be
   * addressed by a later click.
   */
  selected: string[];
  /**
   * A write is in flight for this repository.
   *
   * Per repository rather than global like the worktree panel's, because this
   * store is keyed: a background tab whose clone is still running must not
   * freeze the rows the user is looking at. Two clicks on the *same* repository
   * are what has to be impossible, and that is exactly what this blocks.
   */
  busy: boolean;
  /**
   * A write answered `E_SUBMODULE_UNAVAILABLE`, so this session has no
   * command-line lane and every submodule write will answer the same.
   *
   * A latch, set by an actual refusal rather than predicted: the read lane
   * falls back to system git but the write lane does not, so nothing the panel
   * can observe *before* the first click distinguishes the two sessions. Guessing
   * would disable working buttons; latching means the first click costs one error
   * and every later click costs none, and the disabled controls then carry the
   * engine's own sentence (`submodule.unavailable`) instead of a silent no-op.
   */
  writeUnavailable: boolean;
  /**
   * The rows the last write was told to touch, for a transient highlight.
   *
   * The DTO documents this field as "highlight rows, never claim success", which
   * is exactly this use: after a batch across a long list the user needs to know
   * *which* rows the answer describes. Cleared by the next plain refresh.
   */
  affected: string[];
}

interface SubmoduleState {
  /**
   * Keyed by repository id, like `identityStore`/`trustStore`, because the
   * listing is a repository-level fact. Keying is also what makes the stale
   * reply impossible by construction: the answer is stored under the id it
   * describes, so a slow reply for a repository the user left can never paint
   * over the one in view, and no request-generation token is needed (the
   * worktree panel needs its token precisely because it keeps *one* slot).
   */
  byRepo: Record<string, SubmodulePanel>;
  load: (repoId: string) => Promise<void>;
  /**
   * Runs an Init/Update/Sync and adopts the listing it answers with.
   *
   * Same reasoning as the worktree panel: the engine re-reads the repository
   * after the write and sends the whole list, so adopting that answer is the only
   * way the panel reports what git now says instead of what this click hoped
   * for. Failures are *not* stored here — the component showing the dialog is the
   * one that must show the refusal, because only it knows whether the next step
   * is a Force confirmation rather than a message.
   */
  mutate: <C extends SubmoduleMutationCommand>(
    repoId: string,
    command: C,
  ) => Promise<RepoCommandResult[C['type']] | null>;
  /** Replaces the selection with an explicit set (pane-level "select all"). */
  setSelected: (repoId: string, paths: string[]) => void;
  /** Toggles one row, keeping click order; Shift-click ranges are the pane's job. */
  toggleSelected: (repoId: string, path: string) => void;
  clearSelected: (repoId: string) => void;
  /**
   * Drops everything belonging to one closed repository.
   *
   * Called from `appStore` wherever `useWorktreeStore.forget` is called — an
   * explicit close and an LRU eviction of a Suspended session. Both matter for a
   * keyed store: the entries themselves are bounded and idempotent (every load
   * overwrites its own key), so the reason to forget is the *selection*, which
   * deliberately survives tab switches and must not survive the repository.
   */
  forget: (repoId: string) => void;
}

const EMPTY_PANEL: SubmodulePanel = {
  list: null,
  state: 'loading',
  error: null,
  selected: [],
  busy: false,
  writeUnavailable: false,
  affected: [],
};

/**
 * The one way this store writes: read the repository's entry, apply a patch, hand
 * back the new `byRepo`. Returning only that slice (rather than the whole state)
 * is what keeps a panel write from having to name the actions it never changes.
 */
function write(
  current: SubmoduleState,
  repoId: string,
  patch: Partial<SubmodulePanel>,
): Pick<SubmoduleState, 'byRepo'> {
  const previous = current.byRepo[repoId] ?? EMPTY_PANEL;
  return { byRepo: { ...current.byRepo, [repoId]: { ...previous, ...patch } } };
}

export const useSubmoduleStore = create<SubmoduleState>((set, get) => ({
  byRepo: {},

  load: async (repoId) => {
    // Re-entrant on purpose: the refresh button, the pane's effect and the pane's
    // post-refusal refresh can overlap, and the read is idempotent, so the later
    // reply simply wins its own key.
    const previous = get().byRepo[repoId];
    set((current) =>
      write(current, repoId, {
        list: previous?.list ?? null,
        state: 'loading',
        error: null,
        // A plain refresh is the user asking "what is true now", which also ends
        // the moment the last write's answer was about.
        affected: [],
      }),
    );
    try {
      const list = await api.dispatch({ type: 'submodules', repoId });
      set((current) => {
        const panel = current.byRepo[repoId] ?? EMPTY_PANEL;
        return write(current, repoId, {
          list,
          state: 'ready',
          error: null,
          // Prune against the fresh rows: a path that is gone (someone removed the
          // gitlink in another window) must not survive in the selection, because
          // the next batch click would address it and git would refuse the whole
          // command over one stale line.
          selected: panel.selected.filter((path) =>
            list.submodules.some((row) => row.path === path),
          ),
        });
      });
    } catch (error) {
      const apiError = toApiError(error);
      set((current) =>
        write(current, repoId, {
          // The keying already scopes the previous rows to this repository, so
          // keeping them here cannot misdescribe another one (contrast the
          // worktree store, which must check `loadedFor` for exactly that).
          list: current.byRepo[repoId]?.list ?? null,
          state: 'failed',
          error: apiError.messageKey,
        }),
      );
    }
  },

  mutate: async (repoId, command) => {
    // Checked and set in one synchronous step, so two clicks in the same frame
    // cannot both pass. `busy` is cleared unconditionally: the panel that started
    // the write is the only one that can be waiting on it, and a repository closed
    // mid-write must not keep its rows frozen.
    if (get().byRepo[repoId]?.busy) return null;
    set((current) => write(current, repoId, { busy: true }));
    try {
      const result = await api.dispatch(command);
      set((current) =>
        write(current, repoId, {
          list: result.submodules,
          state: 'ready',
          error: null,
          busy: false,
          affected: [...result.affected],
          // The write may have deleted a child's only reason to exist (an Init that
          // git refused mid-clone leaves the path unrecorded in a partial
          // checkout), so the selection is pruned the same way a refresh prunes it.
          selected: (current.byRepo[repoId]?.selected ?? []).filter((path) =>
            result.submodules.submodules.some((row) => row.path === path),
          ),
        }),
      );
      return result;
    } catch (error) {
      const apiError = toApiError(error);
      set((current) =>
        write(current, repoId, {
          busy: false,
          writeUnavailable: apiError.code === WRITE_UNAVAILABLE_CODE || current.byRepo[repoId]?.writeUnavailable === true,
        }),
      );
      throw error;
    }
  },

  setSelected: (repoId, paths) =>
    set((current) => {
      // Keep only paths the current listing produced: the pane computes "select
      // all" from what it can see, and this keeps that honest if the list changed
      // between the click and the store write.
      const known = new Set((current.byRepo[repoId]?.list?.submodules ?? []).map((row) => row.path));
      return write(current, repoId, { selected: paths.filter((path) => known.has(path)) });
    }),

  toggleSelected: (repoId, path) =>
    set((current) => {
      const selected = current.byRepo[repoId]?.selected ?? [];
      return write(current, repoId, {
        selected: selected.includes(path)
          ? selected.filter((entry) => entry !== path)
          : [...selected, path],
      });
    }),

  clearSelected: (repoId) => set((current) => write(current, repoId, { selected: [] })),

  forget: (repoId) =>
    set((current) => {
      if (!(repoId in current.byRepo)) return current;
      const next = { ...current.byRepo };
      delete next[repoId];
      return { byRepo: next };
    }),
}));
