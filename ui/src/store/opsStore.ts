import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type { GitOpStateDto } from '../api/types';

/**
 * Git operation state (merge / rebase / cherry-pick / revert / conflicts) for
 * every open repository. Drives the conflict banner and the Commit block
 * (DESIGN.md 2.10.2 / 4.12.3).
 */
interface OpsState {
  states: Record<string, GitOpStateDto>;
  errors: Record<string, string>;
  refresh: (repoId: string) => Promise<void>;
  clear: (repoId: string) => void;
  stateOf: (repoId: string | null) => GitOpStateDto | null;
}

const inFlight = new Map<string, Promise<void>>();

export const useOpsStore = create<OpsState>((set, get) => ({
  states: {},
  errors: {},

  refresh: (repoId) => {
    const pending = inFlight.get(repoId);
    if (pending) return pending;
    const request = api
      .dispatch({ type: 'operationState', repoId })
      .then((state) => {
        set((current) => ({ states: { ...current.states, [repoId]: state } }));
      })
      .catch((error: unknown) => {
        const apiError = toApiError(error);
        set((current) => ({ errors: { ...current.errors, [repoId]: apiError.messageKey } }));
      })
      .finally(() => {
        inFlight.delete(repoId);
      });
    inFlight.set(repoId, request);
    return request;
  },

  clear: (repoId) => {
    set((current) => {
      const states = { ...current.states };
      const errors = { ...current.errors };
      delete states[repoId];
      delete errors[repoId];
      return { states, errors };
    });
  },

  stateOf: (repoId) => (repoId ? get().states[repoId] ?? null : null),
}));
