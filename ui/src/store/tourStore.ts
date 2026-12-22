import { create } from 'zustand';
import { readString, writeString } from '../lib/storage';
import { TOUR_STEPS } from '../lib/tourSteps';

/**
 * Guided-tour state (DESIGN.md 2.13.5 「界面导览」, 2.13.2 「每一步可跳过，之后可从
 * 设置页重新进入」).
 *
 * Two facts are persisted and nothing else: whether this window has ever run the
 * tour, and where the user left it. Progress is kept because a tour that restarts
 * from step one after an accidental reload is a tour that trains the user to
 * reach for Escape; the *step* is not kept, because a tour whose third step is
 * open on a window that shows a different repository is explaining a screen the
 * user is not looking at.
 *
 * One flag per install rather than one per repository: the tour describes this
 * product's windows, not a repository, so a second repository would replay copy
 * the user already closed — which is the reason 2.13.2 wants a way back through
 * settings instead of a way back through the first run.
 */

/** Namespaced like every other persisted key in the app (`ai-git.*`). */
const SEEN_KEY = 'ai-git.tourSeen';
const STEP_KEY = 'ai-git.tourStep';

/**
 * Read as a flag, not parsed as a number: any non-empty value counts as "seen", so
 * a payload written by a newer build — one that stores a timestamp, say — still
 * spares that user a tour they already closed. `0` is not a special value here
 * for the same reason: it is a non-empty string, and the alternative is a first
 * run showing a tour to someone whose storage says otherwise.
 */
function readSeen(): boolean {
  return readString(SEEN_KEY, '') !== '';
}

/**
 * The stored step index, or the first step. A number outside the step list is
 * read as the first step rather than clamped: a stale index means the step list
 * changed shape between builds, and the step the user stopped on no longer
 * exists, so starting over is the only position that is definitely coherent.
 */
function readStep(): number {
  const raw = Number(readString(STEP_KEY, '0'));
  if (!Number.isInteger(raw) || raw < 0 || raw >= TOUR_STEPS.length) return 0;
  return raw;
}

function persist(step: number): void {
  writeString(SEEN_KEY, '1');
  writeString(STEP_KEY, String(step));
}

export interface TourState {
  /** Open on this surface? Independent of "seen": settings re-opens a seen tour. */
  active: boolean;
  /** Index into `TOUR_STEPS`, clamped to the live list by the renderer. */
  index: number;
  /**
   * True once this install has been *shown* the tour: written by `open`, not only by
   * dismiss and finish. Opening is the event that decides whether to show it again,
   * and a user whose window died halfway through step two did not ask for a replay on
   * next launch — they asked for the app. The way back stays on the welcome card and
   * in settings, which is why those two doors exist at all.
   */
  seen: boolean;
  /** Open at `index`, defaulting to where the user last stopped. */
  open: (index?: number) => void;
  next: () => void;
  back: () => void;
  /** Close without finishing: 2.13.5 「关闭不是承诺」, so the step is kept. */
  dismiss: () => void;
  /** Close after the last step, and forget the position for next time. */
  finish: () => void;
}

export const useTourStore = create<TourState>((set, get) => ({
  active: false,
  index: readStep(),
  seen: readSeen(),
  open: (index) => {
    const at = index ?? get().index;
    persist(at);
    set({ active: true, index: at });
  },
  next: () => {
    const at = get().index + 1;
    if (at >= TOUR_STEPS.length) {
      get().finish();
      return;
    }
    persist(at);
    set({ index: at });
  },
  back: () => {
    const at = Math.max(0, get().index - 1);
    persist(at);
    set({ index: at });
  },
  dismiss: () => {
    writeString(SEEN_KEY, '1');
    set({ active: false, seen: true });
  },
  finish: () => {
    writeString(SEEN_KEY, '1');
    writeString(STEP_KEY, '0');
    set({ active: false, seen: true, index: 0 });
  },
}));

