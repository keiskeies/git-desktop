import { create } from 'zustand';
import { api, isTauri, toApiError } from '../api/commands';
import type { DiscoveryReasonDto, RepoCandidateDto } from '../api/types';
import { useAppStore } from './appStore';

/**
 * The open flow's state machine (DESIGN.md 2.13.4 「打开文件夹」).
 *
 * Everything that turns a dropped/typed path into an *opened repository* goes
 * through here, so the drop handler, the CLI `open-path` event, the folder
 * picker and every "Open repository" button share one routing rule:
 * ask `repo_discover` first, act on the answer. The states mirror the answer
 * one-for-one:
 *
 * - `idle`    — nothing in flight, nothing to show.
 * - `scanning`— `repo_discover` is running (fast — a bounded directory walk —
 *               but long enough that a second drop must supersede the first).
 * - `chooser` — a plain folder holding repositories: show the list and wait.
 *               Nothing opens by itself (「不自动全部打开」); `truncated` is
 *               carried verbatim from the engine and forces the "pick a
 *               narrower folder" hint (the `deviationTruncated` precedent).
 * - `error`   — typed reason for a path that is not openable; the card maps
 *               each reason to its own copy (5.10).
 *
 * The common case — the path *is* a repository — never enters a visible state:
 * the store opens it through `appStore.openRepository` and lands back at
 * `idle`, which is what keeps a normal drop at zero extra clicks.
 *
 * Failure channel: the locator reports user-actionable negatives as
 * `{ type: 'failure' }` values, so the `error` phase normally holds a locator
 * reason. An `ApiError` rejection here means the command itself faulted; the
 * store shows the generic open-failure card for it rather than inventing a
 * reason the engine never gave.
 */
export type OpenFlowPhase = 'idle' | 'scanning' | 'chooser' | 'error';

interface OpenFlowState {
  phase: OpenFlowPhase;
  /** Candidate rows; non-null exactly while `phase === 'chooser'`. */
  candidates: RepoCandidateDto[] | null;
  /** Engine honesty flag: more repositories exist beyond the cap. */
  truncated: boolean;
  /** The path that produced `reason`, echoed on the card (5.10 shows what it examined). */
  failedPath: string;
  reason: DiscoveryReasonDto | null;
  /**
   * Engine message key for a *faulted* `repo_discover` call (the command
   * itself failed — e.g. it is not registered in this build). Mutually
   * exclusive with `reason`: the card shows reason copy when `reason` is
   * set, this translated key when only a fault happened.
   */
  errorKey: string | null;
  /** Bumped per request/cancel so a stale reply cannot repaint a newer flow. */
  token: number;

  /**
   * The one entry point: locate `path`, open it when it *is* a repository,
   * ask when it *contains* repositories, explain when it is neither. Returns
   * the outcome for callers that act on it (the folder-picker dialog closes
   * on `opened`, stays open on `chooser`/`error`).
   */
  openPath: (path: string) => Promise<OpenFlowOutcome>;
  /** Pick one chooser row (single-select by spec; Enter or click). */
  choose: (candidate: RepoCandidateDto) => Promise<OpenFlowOutcome>;
  /** Dismiss the chooser or the error card. */
  cancel: () => void;
}

export type OpenFlowOutcome = 'opened' | 'chooser' | 'error' | 'rejected';

export const useOpenStore = create<OpenFlowState>((set, get) => ({
  phase: 'idle',
  candidates: null,
  truncated: false,
  failedPath: '',
  reason: null,
  errorKey: null,
  token: 0,

  openPath: async (path) => {
    const trimmed = path.trim();
    if (!trimmed) {
      // The engine is never asked about an empty path; appStore owns that
      // input-validation copy and already sets `welcomeError` for it.
      await useAppStore.getState().openRepository(trimmed);
      return 'rejected';
    }
    if (!isTauri()) {
      // Desktop-only decision, documented once: a plain-browser preview has no
      // filesystem to scan — the web platform cannot resolve a dropped folder
      // to a real path at all — so discovery has no meaning there. Hiding the
      // flow behind an "unsupported" card would be worse than delegating: the
      // blind open keeps the old behaviour, and its failure rides the same
      // card as everywhere else (`welcomeError` carries the engine key).
      const ok = await useAppStore.getState().openRepository(trimmed);
      if (ok) return 'opened';
      set({
        phase: 'error',
        reason: null,
        errorKey: useAppStore.getState().welcomeError,
        failedPath: trimmed,
        candidates: null,
        truncated: false,
      });
      return 'error';
    }
    const token = get().token + 1;
    // Reset the previous flow's payload unconditionally: a chooser or card on
    // screen belongs to the path the user abandoned, not the one just dropped.
    set({
      token,
      phase: 'scanning',
      candidates: null,
      truncated: false,
      reason: null,
      errorKey: null,
      failedPath: trimmed,
    });
    let discovery;
    try {
      discovery = await api.repoDiscover(trimmed);
    } catch (error) {
      if (get().token !== token) return 'error';
      // A faulted command (not a typed negative — those are values). Try the
      // legacy blind open anyway: if it succeeds there is nothing to explain
      // (the fault was in the question, not the repository); if it fails, the
      // engine key rides the card so the shell translates what actually went
      // wrong instead of inventing a reason.
      const apiError = toApiError(error);
      const ok = await useAppStore.getState().openRepository(trimmed);
      if (get().token !== token) return 'error';
      if (ok) {
        set({ phase: 'idle', candidates: null, reason: null, errorKey: null, failedPath: '' });
        return 'opened';
      }
      set({ phase: 'error', reason: null, errorKey: apiError.messageKey, failedPath: trimmed });
      return 'error';
    }
    if (get().token !== token) return 'error';
    if (discovery.type === 'repository') {
      // Direct hit — no dialog, exactly one extra round-trip over the old
      // blind `openRepository` (the scan is a shallow walk; see the locator's
      // budget comments).
      const ok = await useAppStore.getState().openRepository(discovery.root);
      if (get().token !== token) return 'error';
      if (ok) {
        set({ phase: 'idle', candidates: null, reason: null, errorKey: null, failedPath: '' });
        return 'opened';
      }
      // The locator vouched for the shape but the engine refused — usually a
      // permission or corrupt-repository fault. `welcomeError` only reaches
      // the open dialog, and a drop has no dialog, so the card carries the
      // engine key here; that is the drop flow's only failure surface.
      set({
        phase: 'error',
        reason: null,
        errorKey: useAppStore.getState().welcomeError,
        failedPath: discovery.root,
        candidates: null,
        truncated: false,
      });
      return 'error';
    }
    if (discovery.type === 'container') {
      set({ phase: 'chooser', candidates: discovery.candidates, truncated: discovery.truncated });
      return 'chooser';
    }
    set({
      phase: 'error',
      reason: discovery.reason,
      errorKey: null,
      failedPath: trimmed,
      candidates: null,
      truncated: false,
    });
    return 'error';
  },

  choose: async (candidate) => {
    // Choosing is the end of the flow: the card/chooser that offered the row
    // is dismissed *before* the open runs, so a slow open reads as the shell's
    // own invalid-tab placeholder rather than a dialog frozen mid-click.
    const token = get().token + 1;
    set({
      token,
      phase: 'idle',
      candidates: null,
      truncated: false,
      reason: null,
      errorKey: null,
      failedPath: '',
    });
    const ok = await useAppStore.getState().openRepository(candidate.path);
    if (ok) return 'opened';
    if (get().token !== token) return 'error';
    // Same card contract as the repository route above: the chooser is gone,
    // so the failed open needs the card as its feedback surface.
    set({
      phase: 'error',
      reason: null,
      errorKey: useAppStore.getState().welcomeError,
      failedPath: candidate.path,
    });
    return 'error';
  },

  cancel: () =>
    set((current) => ({
      // The bump makes an in-flight scan land nowhere: dropping a folder, then
      // dismissing before the answer, must not pop a chooser for an abandoned
      // path.
      token: current.token + 1,
      phase: 'idle',
      candidates: null,
      truncated: false,
      reason: null,
      errorKey: null,
      failedPath: '',
    })),
}));
