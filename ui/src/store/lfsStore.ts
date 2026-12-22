import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type {
  LfsInstallPreviewDto,
  LfsRunReportDto,
  LfsStatusDto,
} from '../api/types';

/**
 * Why the status list is or is not showing rows.
 *
 * No `unavailable` arm, unlike the worktree panel: when the LFS lane is missing
 * the STATUS READ ITSELF fails (`E_LFS_UNAVAILABLE` rides back as an ApiError),
 * so lane absence is the `failed` state with the engine's `lfs.unavailable` key
 * — there is no healthy read to pair a dead write lane with (the opposite of
 * the submodule panel's latch). `canClaimNoLfsFiles` in lib/lfsPanel.ts is what
 * stops the failed+empty combination from rendering as "no LFS files".
 */
export type LfsPanelState = 'loading' | 'ready' | 'failed';

export interface LfsPanel {
  /**
   * Last successful status. Kept across a failed refresh for the D32 reason the
   * submodule store spells out: an empty list is a positive claim, and a spawn
   * failure must not be rendered as one — the pane labels kept rows as stale.
   */
  status: LfsStatusDto | null;
  state: LfsPanelState;
  /** Engine message key of the last failed read, shown through `t(...)`. */
  error: string | null;
  /**
   * The install preview, with its own loaded flag because `null` IS an answer
   * (nothing to install ⇒ the install button hides). Undefined means "not read
   * yet" — an unknown must not hide the button the way a proven-null does.
   */
  preview: LfsInstallPreviewDto | null;
  previewLoaded: boolean;
  /**
   * Selected rows, in click order. Store-side for the submodule reason: the
   * dock unmounts this pane on every tab switch, and a selection that dies with
   * the tab makes the per-selection plan unusable. Pruned against fresh rows.
   */
  selected: string[];
  /**
   * A plan/preview/install/run is in flight for this repository. Per-repo keyed
   * like the submodule store's: two clicks on the SAME repository are what must
   * be impossible; a background tab's transfer must not freeze these rows.
   */
  busy: boolean;
  /**
   * The last finished run's report, kept until superseded or dismissed.
   *
   * Kept across refreshes deliberately: a run's truth ("3 of 4 objects moved")
   * is about the run, not about the current rows, and a status reload right
   * after the run must not erase the only evidence the user has that the
   * transfer came up short.
   */
  report: LfsRunReportDto | null;
}

interface LfsState {
  /** Keyed by repository id like the submodule store; answers land under the id they describe. */
  byRepo: Record<string, LfsPanel>;
  /**
   * Reads status and the install preview together.
   *
   * The preview rides along because the toolbar's install button needs it at
   * the same moment the rows do, and one loading gesture should not pay two
   * round trips. Each half fails independently: a preview failure leaves the
   * rows' state untouched — only the STATUS failure flips the panel to `failed`,
   * because the rows are the panel's subject and the button is an accessory.
   */
  load: (repoId: string) => Promise<void>;
  setBusy: (repoId: string, busy: boolean) => void;
  setSelected: (repoId: string, paths: string[]) => void;
  toggleSelected: (repoId: string, path: string) => void;
  clearSelected: (repoId: string) => void;
  /** Store a finished run so the banner survives the status reload that follows. */
  setReport: (repoId: string, report: LfsRunReportDto | null) => void;
  /** Replace the preview after an install answered (a fresh preview, or the engine's `null`). */
  setPreview: (repoId: string, preview: LfsInstallPreviewDto | null) => void;
  /** Drops one closed repository's entry, including its surviving selection. */
  forget: (repoId: string) => void;
}

const EMPTY_PANEL: LfsPanel = {
  status: null,
  state: 'loading',
  error: null,
  preview: null,
  previewLoaded: false,
  selected: [],
  busy: false,
  report: null,
};

/** The single write path, shaped exactly like the submodule store's `write`. */
function write(
  current: LfsState,
  repoId: string,
  patch: Partial<LfsPanel>,
): Pick<LfsState, 'byRepo'> {
  const previous = current.byRepo[repoId] ?? EMPTY_PANEL;
  return { byRepo: { ...current.byRepo, [repoId]: { ...previous, ...patch } } };
}

export const useLfsStore = create<LfsState>((set, get) => ({
  byRepo: {},

  load: async (repoId) => {
    const previous = get().byRepo[repoId];
    set((current) =>
      write(current, repoId, {
        // Keep the previous rows while reloading — the refresh must never blank
        // the table into an implied "no LFS files".
        status: previous?.status ?? null,
        state: 'loading',
        error: null,
      }),
    );
    // Status first, awaited: it is the panel's subject and the empty-list
    // predicate depends on it being true before it is rendered.
    try {
      const status = await api.lfsStatus(repoId);
      set((current) => {
        const panel = current.byRepo[repoId] ?? EMPTY_PANEL;
        return write(current, repoId, {
          status,
          state: 'ready',
          error: null,
          // A path the engine no longer lists must not ride into the next plan.
          selected: panel.selected.filter((path) =>
            status.paths.some((row) => row.path === path),
          ),
        });
      });
    } catch (error) {
      const apiError = toApiError(error);
      set((current) =>
        write(current, repoId, {
          status: current.byRepo[repoId]?.status ?? null,
          state: 'failed',
          error: apiError.messageKey,
        }),
      );
    }
    // Preview second and fire-and-forget at this level: its own failure leaves
    // `previewLoaded` false, which keeps the install button hidden rather than
    // inventing a green "nothing to install" from an unread answer.
    try {
      const preview = await api.lfsInstallPreview(repoId);
      set((current) => write(current, repoId, { preview, previewLoaded: true }));
    } catch {
      set((current) => write(current, repoId, { previewLoaded: false }));
    }
  },

  setBusy: (repoId, busy) => set((current) => write(current, repoId, { busy })),

  setSelected: (repoId, paths) =>
    set((current) => {
      // Only paths the current listing produced: "select all" is computed from
      // what the user can see, and this keeps that honest across a refresh.
      const known = new Set((current.byRepo[repoId]?.status?.paths ?? []).map((row) => row.path));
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

  setReport: (repoId, report) => set((current) => write(current, repoId, { report })),

  setPreview: (repoId, preview) =>
    set((current) => write(current, repoId, { preview, previewLoaded: true })),

  forget: (repoId) =>
    set((current) => {
      if (!(repoId in current.byRepo)) return current;
      const next = { ...current.byRepo };
      delete next[repoId];
      return { byRepo: next };
    }),
}));
