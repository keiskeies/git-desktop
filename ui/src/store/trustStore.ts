import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type { TrustReportDto } from '../api/types';
import { useAppStore } from './appStore';
import { useSettingsStore } from './settingsStore';

/**
 * Repository trust (DESIGN.md 2.13.2 / 4.10). A repository with executable Git
 * config or hooks opens restricted until the user decides. `accept` flips the
 * in-memory override and persists `repositories[<root>].trusted = true`.
 */
interface TrustState {
  reports: Record<string, TrustReportDto>;
  /** "Keep restricted" is session-scoped: never persisted. */
  dismissed: Record<string, boolean>;
  loading: Record<string, boolean>;
  errors: Record<string, string>;
  refresh: (repoId: string) => Promise<void>;
  accept: (repoId: string) => Promise<{ ok: boolean; messageKey?: string }>;
  revoke: (repoId: string) => Promise<{ ok: boolean; messageKey?: string }>;
  dismiss: (repoId: string) => void;
  clear: (repoId: string) => void;
}

export const useTrustStore = create<TrustState>((set, get) => ({
  reports: {},
  dismissed: {},
  loading: {},
  errors: {},

  refresh: async (repoId) => {
    if (!repoId) return;
    set((state) => ({ loading: { ...state.loading, [repoId]: true } }));
    try {
      const report = await api.dispatch({ type: 'trustReport', repoId });
      set((state) => ({
        reports: { ...state.reports, [repoId]: report },
        loading: { ...state.loading, [repoId]: false },
      }));
    } catch (error) {
      const apiError = toApiError(error);
      set((state) => ({
        loading: { ...state.loading, [repoId]: false },
        errors: { ...state.errors, [repoId]: apiError.messageKey },
      }));
    }
  },

  accept: async (repoId) => {
    try {
      const report = await api.dispatch({ type: 'acceptTrust', repoId });
      set((state) => ({ reports: { ...state.reports, [repoId]: report } }));
    } catch (error) {
      const apiError = toApiError(error);
      return { ok: false, messageKey: apiError.messageKey };
    }
    const repo = useAppStore.getState().repos.find((entry) => entry.kind === 'open' && entry.repoId === repoId);
    const root = repo?.root;
    if (!root) return { ok: true };
    const settingsStore = useSettingsStore.getState();
    if (!settingsStore.loaded) {
      await useSettingsStore.getState().load();
    }
    useSettingsStore.getState().patch((current) => ({
      ...current,
      repositories: {
        ...current.repositories,
        [root]: { ...current.repositories[root], trusted: true },
      },
    }));
    // `save()` is the guard, not this retry above it: when the read failed again the
    // store is still holding defaults, and writing them would replace the user's
    // present-but-unreadable file -- destroying the trust list this very action is part
    // of. `trust.saveFailed` rather than the load's own key because the surfaces that
    // print this have no interpolation slot, and the over-cap sentence carries its
    // `{{context}}` sizes; the document banner already names the cause on screen.
    const saved = await useSettingsStore.getState().save();
    return saved ? { ok: true } : { ok: false, messageKey: 'trust.saveFailed' };
  },

  /**
   * The mirror of `accept`, and the reason it is not simply `patch(false)`: the
   * document must reach the engine before the UI claims the repository is
   * restricted again, because the engine -- not this store -- decides whether the
   * repository's hooks run. `save()` is the only writer of that authority, so the
   * write is what *is* the revocation; a failed write leaves the grant honestly in
   * place and the checkbox honestly ticked.
   */
  revoke: async (repoId) => {
    const repo = useAppStore.getState().repos.find((entry) => entry.kind === 'open' && entry.repoId === repoId);
    const root = repo?.root;
    if (!root) return { ok: false, messageKey: 'trust.saveFailed' };
    if (!useSettingsStore.getState().loaded) {
      await useSettingsStore.getState().load();
    }
    useSettingsStore.getState().patch((current) => ({
      ...current,
      repositories: {
        ...current.repositories,
        [root]: { ...current.repositories[root], trusted: false },
      },
    }));
    const saved = await useSettingsStore.getState().save();
    if (!saved) return { ok: false, messageKey: 'trust.saveFailed' };
    // The banner has to reappear: `dismissed` was set when the user accepted, and a
    // revocation that left the banner hidden would hide the new state.
    set((state) => {
      const dismissed = { ...state.dismissed };
      delete dismissed[repoId];
      return { dismissed };
    });
    await get().refresh(repoId);
    return { ok: true };
  },

  dismiss: (repoId) => {
    set((state) => ({ dismissed: { ...state.dismissed, [repoId]: true } }));
  },

  clear: (repoId) => {
    set((state) => {
      const reports = { ...state.reports };
      const dismissed = { ...state.dismissed };
      const loading = { ...state.loading };
      const errors = { ...state.errors };
      delete reports[repoId];
      delete dismissed[repoId];
      delete loading[repoId];
      delete errors[repoId];
      return { reports, dismissed, loading, errors };
    });
  },
}));

/** True when the banner should be shown for this repository. */
export function trustBannerVisible(report: TrustReportDto | null, dismissed: boolean): boolean {
  if (!report || dismissed) return false;
  return report.restricted && !report.trusted;
}
