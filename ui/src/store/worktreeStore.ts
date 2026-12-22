import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type {
  RepoCommand,
  RepoCommandResult,
  WorktreeDirtiesDto,
  WorktreeListDto,
} from '../api/types';
import type { WorktreeDirtyRefusal } from '../lib/worktreeDirty';
import { worktreeDirtyFailure } from '../lib/worktreeDirty';

/**
 * Why the panel is not showing rows.
 *
 * `unavailable` is a state rather than an error string because it needs different copy and
 * different controls: the command-line lane is what implements `git worktree`, so a session
 * built on the library lane cannot list worktrees at all. Rendering that as an empty list
 * would tell the user their repository has no worktrees — a false statement about their
 * data, which is the worst kind of thing a Git client can say.
 */
export type WorktreePanelState = 'idle' | 'loading' | 'ready' | 'failed' | 'unavailable';

/** Wire code that means "this session has no worktree lane", not "the listing failed". */
const UNAVAILABLE_CODE = 'E_WORKTREE_UNAVAILABLE';

/**
 * Why the dirty column is or is not showing badges.
 *
 * Kept separate from {@link WorktreePanelState} on purpose: the listing and the scan are two
 * commands with two very different failure modes, and the panel must keep working when only
 * one of them answers. `blocked` is the refusal case — the engine will not run `git status`
 * in an untrusted repository (it can execute the repository's own clean/smudge filters), and
 * an adapter without a scan lane answers the same way. Both are capability facts, so they
 * get neutral copy and no retry affordance, exactly like `unavailable` does for the listing.
 */
export type WorktreeDirtyColumnState = 'idle' | 'loading' | 'ready' | 'blocked' | 'failed';

/** The three writes the panel can run; each answers with the list to adopt. */
type WorktreeMutationCommand = Extract<
  RepoCommand,
  { type: 'worktreeAdd' | 'worktreeRemove' | 'worktreePrune' }
>;

interface WorktreeState {
  list: WorktreeListDto | null;
  state: WorktreePanelState;
  /** Engine message key for the last failure, or for the unavailability notice. */
  error: string | null;
  loadedFor: string | null;
  /** A write is in flight; the panel freezes row controls so two removals cannot race. */
  busy: boolean;
  /** Incremented per load/reset so a slow reply cannot overwrite a newer repository's rows. */
  token: number;

  /** The dirty column, joined onto `list` by path. `null` until the first scan answers. */
  dirties: WorktreeDirtiesDto | null;
  dirtyState: WorktreeDirtyColumnState;
  /**
   * Which refusal the column is reporting, when `dirtyState` is `blocked`.
   *
   * Not folded into the engine's `dirtyError` key, because the two refusals need different
   * sentences *and* different exits: an untrusted repository can be trusted (the app owns
   * that action), a session whose lane cannot scan cannot be fixed by anyone. The engine's
   * own copy for `repo.restricted` also describes *writes*; a refused read needs to explain
   * why a read is dangerous, which is column-specific copy, not engine copy.
   */
  dirtyBlocked: WorktreeDirtyRefusal | null;
  /** Engine message key for the dirty-column failure, shown only when the column needs it. */
  dirtyError: string | null;

  load: (repoId: string) => Promise<void>;
  /**
   * Fills the dirty column for the rows currently listed.
   *
   * A separate action from {@link load} because the two commands answer independently: the
   * listing is one cheap `worktree list --porcelain`, while the column is up to N status
   * scans that the engine refuses outright in an untrusted repository. Failing here must
   * therefore leave the rows on screen — the opposite of what a failed listing means.
   */
  loadDirties: (repoId: string) => Promise<void>;
  /**
   * Runs a worktree write and adopts the list it returns. Every worktree mutation answers
   * with a refreshed listing (the engine's stated reason: `prune` has no machine-readable
   * output, so a re-list would report a different set than the operation touched), so
   * adopting that list is the only way the panel can be honest about what changed.
   */
  mutate: <C extends WorktreeMutationCommand>(
    command: C,
  ) => Promise<RepoCommandResult[C['type']] | null>;
  /**
   * Drops the data belonging to one closed repository.
   *
   * The token is bumped unconditionally: a listing or write that is still in flight belongs
   * to a session that no longer exists, so letting it land would paint a dead repository's
   * rows over whatever is displayed now. The rows themselves are only cleared when they are
   * that repository's — closing a background tab must not blank the panel of the one in view.
   */
  forget: (repoId: string) => void;
}

/**
 * Scan sequence, deliberately outside the store.
 *
 * It orders one kind of event that nothing may render, so keeping it out of state keeps it
 * out of every selector and every re-render. Monotonic for the life of the process, which is
 * all the "latest wins" test needs; `forget` already bumps the listing token, so a closed
 * repository's scan is rejected on two independent grounds rather than one.
 */
let scanSeq = 0;

export const useWorktreeStore = create<WorktreeState>((set, get) => ({
  list: null,
  state: 'idle',
  error: null,
  loadedFor: null,
  busy: false,
  token: 0,
  dirties: null,
  dirtyState: 'idle',
  dirtyBlocked: null,
  dirtyError: null,

  load: async (repoId) => {
    // Re-entrant on purpose: the row controls call `load` after a failed write to find out
    // what git actually did (see the pane), and a guard here would drop that refresh
    // silently. The token in `mutate`/`forget` is what keeps a superseded reply from landing.
    const token = get().token + 1;
    set({ token, state: 'loading', error: null });
    try {
      const list = await api.dispatch({ type: 'worktrees', repoId });
      if (get().token !== token) return;
      set({ list, state: 'ready', loadedFor: repoId });
      // The badges describe the rows that just landed, so the listing is their trigger. Not
      // awaited: the toolbar spinner reports the listing, and a scan priced in hundreds of
      // milliseconds must not hold it. `loadDirties` re-reads the token, so a refresh
      // started while the scan was in flight still wins.
      void get().loadDirties(repoId);
    } catch (error) {
      if (get().token !== token) return;
      const apiError = toApiError(error);
      set({
        // A failed read keeps the previous rows only when they belong to this repository;
        // rows from another project would misdescribe the one now open.
        list: get().loadedFor === repoId ? get().list : null,
        state: apiError.code === UNAVAILABLE_CODE ? 'unavailable' : 'failed',
        error: apiError.messageKey,
        loadedFor: repoId,
        // No rows means no subject for the badges, and badges held for a listing this
        // repository no longer has would be claims about directories the panel cannot see.
        dirties: null,
        dirtyState: 'idle',
        dirtyError: null,
      });
    }
  },

  loadDirties: async (repoId) => {
    // The listing token is read, never bumped. The scan belongs to the listing generation
    // that triggered it; claiming a new generation here would discard an in-flight write's
    // answer to "what does git's registry hold now" — the one reply the panel cannot afford
    // to lose, because it is what the result message quotes.
    const token = get().token;
    // Scans have their own sequence for the same reason the listing has one: four things can
    // start one (a load, a mutation, a trust change, the refresh button) and they cost up to
    // five status spawns each, so the slow one can easily answer after the fast one. Last
    // writer wins by *start* order, not by arrival order, or a stale scan can repaint a
    // fresher column.
    const scan = ++scanSeq;
    set({ dirtyState: 'loading', dirtyError: null, dirtyBlocked: null });
    try {
      const dirties = await api.dispatch({ type: 'worktreeDirties', repoId });
      if (get().token !== token || scanSeq !== scan) return;
      set({ dirties, dirtyState: 'ready', dirtyError: null, dirtyBlocked: null });
    } catch (error) {
      if (get().token !== token || scanSeq !== scan) return;
      const apiError = toApiError(error);
      const outcome = worktreeDirtyFailure(apiError.code);
      set({
        // Stale badges are dropped even though the rows stay. A badge is a claim about the
        // working copy *now*; leaving the last good answer up after the engine stopped
        // answering would let a "clean" chip sit next to a Remove button that destroys work.
        dirties: null,
        dirtyState: outcome.blocked ? 'blocked' : outcome.failed ? 'failed' : 'ready',
        dirtyBlocked: outcome.blocked,
        dirtyError: apiError.messageKey,
      });
    }
  },

  mutate: async (command) => {
    if (get().busy) return null;
    // The token is re-read at completion, not captured at entry: a removal that finishes
    // after the user switched repositories still clears `busy` but must not write rows
    // belonging to the repository that is no longer displayed. A failure is left to the
    // caller, which is the component showing the message — storing it here would put the
    // same text in a second place where it could mislabel a healthy listing.
    const token = get().token;
    set({ busy: true });
    try {
      const result = await api.dispatch(command);
      if (get().token === token) {
        set({ list: result.worktrees, state: 'ready' });
        // The adopted listing may hold a row that did not exist a moment ago (add) or one
        // fewer (remove/prune), and the new working copy's dirtiness is exactly what the
        // user is about to decide about. The engine's cost cap prices the scan.
        void get().loadDirties(command.repoId);
      }
      return result;
    } finally {
      set({ busy: false });
    }
  },

  forget: (repoId) =>
    set((current) => {
      const owns = current.loadedFor === repoId;
      return {
        // `busy` is left alone on purpose: the write that set it clears it in its own
        // completion handler, and clearing it here would unlock the controls while that
        // call is still running.
        token: current.token + 1,
        list: owns ? null : current.list,
        state: owns ? 'idle' : current.state,
        error: owns ? null : current.error,
        loadedFor: owns ? null : current.loadedFor,
        // Same ownership test as the rows: badges are per working copy, and a closed tab's
        // badges would badge another project's rows if the paths happened to overlap.
        dirties: owns ? null : current.dirties,
        dirtyState: owns ? 'idle' : current.dirtyState,
        dirtyBlocked: owns ? null : current.dirtyBlocked,
        dirtyError: owns ? null : current.dirtyError,
      };
    }),
}));
