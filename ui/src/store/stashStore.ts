import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type { StashDto } from '../api/types';

interface StashState {
  entries: StashDto[];
  loading: boolean;
  error: string | null;
  loadedFor: string | null;
  load: (repoId: string) => Promise<void>;
  reset: () => void;
}

export const useStashStore = create<StashState>((set, get) => ({
  entries: [],
  loading: false,
  error: null,
  loadedFor: null,

  load: async (repoId) => {
    if (get().loading) return;
    set({ loading: true, error: null });
    try {
      const result = await api.dispatch({ type: 'stashList', repoId });
      set({ entries: result.entries, loading: false, loadedFor: repoId });
    } catch (error) {
      const apiError = toApiError(error);
      set({ loading: false, error: apiError.messageKey });
    }
  },

  reset: () => set({ entries: [], loading: false, error: null, loadedFor: null }),
}));
