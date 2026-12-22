import { create } from 'zustand';
import { api } from '../api/commands';
import { refreshRepoState } from '../lib/repoOps';
import { useAppStore } from './appStore';

/**
 * Safe-undo offer (DESIGN.md 2.9.4). The backend records eligible operations;
 * this store only surfaces the latest one for 30 seconds and consumes it with
 * `undoLast`. Push/fetch results are never offered.
 */

export interface UndoOffer {
  repoId: string;
  /** Backend `UndoKind` (snake_case): checkout / reset / drop_commit / … */
  kind: string;
  summary: string | null;
  expiresAt: number;
}

/**
 * Undo offer lifetime: the "撤销" Toast window (DESIGN.md 2.9.4). The authority
 * for the number is `UNDO_TOAST_TTL_MS` in `core/src/app/oplog.rs`, enforced by
 * the engine's undo-eligibility check; `undoToastTtl.test.ts` pins this mirror
 * to it, because a silent drift lets the Toast offer 撤销 after the engine has
 * started refusing it.
 */
export const UNDO_TOAST_MS = 30_000;

let timer: number | null = null;

interface UndoState {
  offer: UndoOffer | null;
  busy: boolean;
  show: (repoId: string, kind: string, summary: string | null) => void;
  dismiss: () => void;
  undo: () => Promise<{ ok: boolean; messageKey?: string }>;
}

function clearTimer(): void {
  if (timer !== null) {
    window.clearTimeout(timer);
    timer = null;
  }
}

export const useUndoStore = create<UndoState>((set, get) => ({
  offer: null,
  busy: false,

  show: (repoId, kind, summary) => {
    clearTimer();
    set({ offer: { repoId, kind, summary, expiresAt: Date.now() + UNDO_TOAST_MS } });
    timer = window.setTimeout(() => {
      timer = null;
      if (get().offer) set({ offer: null });
    }, UNDO_TOAST_MS);
  },

  dismiss: () => {
    clearTimer();
    set({ offer: null });
  },

  undo: async () => {
    const offer = get().offer;
    if (!offer) return { ok: false, messageKey: 'undo.nothing' };
    set({ busy: true });
    try {
      const snapshot = await api.dispatch({ type: 'undoLast', repoId: offer.repoId });
      useAppStore.getState().applySnapshot(snapshot);
      clearTimer();
      set({ offer: null, busy: false });
      await refreshRepoState(offer.repoId);
      return { ok: true };
    } catch (error) {
      set({ busy: false });
      const candidate = error as { messageKey?: unknown } | null;
      const messageKey =
        candidate && typeof candidate.messageKey === 'string' ? candidate.messageKey : 'undo.failed';
      return { ok: false, messageKey };
    }
  },
}));
