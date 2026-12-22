/**
 * Navigation-history stack for the Diff toolbar's 后退/前进 buttons (DESIGN.md
 * 2.3 「← / → | 导航历史 后退 / 前进 | P1」, DESIGN.md 2.3 — distinct from the
 * ↑/↓ change-block walk in that same section).
 *
 * Everything here is a pure function over an immutable stack so the rules
 * (consecutive dedup, redo truncation, cap, cursor repair after a close) are
 * unit-testable without React or the store. The store
 * (store/diffStore.ts) owns only which user actions count as a visit and which
 * closes prune the trail.
 *
 * Entries address a tab by *identity key* (`identityOf` in diffStore.ts), never
 * by tab id: ids are a per-process counter and cannot survive a restart, while
 * "back" in the user's mind means "the file I was just looking at", which is
 * what identity expresses.
 */
import { MAX_RESTORE_DIFF_TABS } from './restoreBounds';
import { DEFAULT_MAX_OPEN_REPOS } from './sessionCapacity';

/** One visited destination: the tab identity plus what the pruning rules need. */
export interface NavEntry<I> {
  /** `identityOf()` output — equality of two entries is equality of keys. */
  key: string;
  /** Cached for `dropRepo`; always `identity.repoId`, kept per-row so pruning never has to open the identity. */
  repoId: string;
  /** What to re-open on back/forward; the UI builds its tooltip label from it. */
  identity: I;
}

/**
 * The trail plus its cursor. `cursor` indexes the entry the user is looking at
 * (−1 only while empty); everything after it is redo tail, reachable by
 * forward and destroyed by the next visit — the browser model, so "back then
 * open something new" behaves the way users already expect.
 */
export interface NavStack<I> {
  entries: NavEntry<I>[];
  cursor: number;
}

export function emptyNav<I>(): NavStack<I> {
  return { entries: [], cursor: -1 };
}
/**
 * Backtrace-depth cap. Derivation (no memory budget presses here — entries are
 * a key, a repo id and a small identity object — the number that bites is how
 * far back the user can still step):
 *
 *   NAV_HISTORY_LIMIT = MAX_RESTORE_DIFF_TABS × DEFAULT_MAX_OPEN_REPOS × 2
 *                     = 5 × 10 × 2 = 100
 *
 * - `MAX_RESTORE_DIFF_TABS` (lib/restoreBounds.ts, the engine-clamped per-repo
 *   diff-tab cap `behavior.restoreDiffTabs`) is the established unit for "how
 *   many files of one repository a user keeps in view at once";
 * - `DEFAULT_MAX_OPEN_REPOS` (lib/sessionCapacity.ts, the default of
 *   `behavior.maxOpenRepos`) is how many repositories the trail may be shared
 *   across at the default workspace size;
 * - the ×2 is the back/forward pair itself (DESIGN.md 2.3): a trail is only
 *   useful if going back still leaves something to go forward to, so the floor
 *   is one *round trip* through every open repository's tab set at defaults.
 *
 * 100 is therefore a *floor* on revisit depth, not an allocation concern;
 * consecutive-identity dedup and close-pruning keep real stacks far smaller.
 */
export const NAV_HISTORY_LIMIT = MAX_RESTORE_DIFF_TABS * DEFAULT_MAX_OPEN_REPOS * 2;

/**
 * Record a visit. Rules, in order:
 * 1. re-visiting what the cursor already sits on adds nothing (otherwise
 *    clicking the same file twice made "back" a no-op);
 * 2. the redo tail after the cursor is destroyed — a new visit invalidates
 *    forward, as in every browser the user already understands;
 * 3. over the cap the *oldest* entries fall off, the cursor stays on the new
 *    visit.
 */
export function pushHistory<I>(stack: NavStack<I>, entry: NavEntry<I>): NavStack<I> {
  const current = stack.entries[stack.cursor];
  if (current !== undefined && current.key === entry.key) return stack;
  const kept = stack.entries.slice(0, stack.cursor + 1);
  kept.push(entry);
  const trimmed =
    kept.length > NAV_HISTORY_LIMIT ? kept.slice(kept.length - NAV_HISTORY_LIMIT) : kept;
  return { entries: trimmed, cursor: trimmed.length - 1 };
}

/** Clamp a possibly-stale index into the stack; −1 is "before the first entry". */
function clampIndex<I>(stack: NavStack<I>, index: number): number {
  return Math.max(-1, Math.min(index, stack.entries.length - 1));
}

/**
 * Where 后退 would land: `null` is the single source of truth for the button's
 * disabled state (and for ignoring the bare ← key), never CSS guesswork.
 */
export function stepBack<I>(
  stack: NavStack<I>,
  index: number = stack.cursor,
): { index: number; entry: NavEntry<I> } | null {
  const from = clampIndex(stack, index);
  return from > 0 ? { index: from - 1, entry: stack.entries[from - 1] } : null;
}

/** Where 前进 would land; `null` when the cursor is already at the frontier. */
export function stepForward<I>(
  stack: NavStack<I>,
  index: number = stack.cursor,
): { index: number; entry: NavEntry<I> } | null {
  const from = clampIndex(stack, index);
  const next = from + 1;
  return next < stack.entries.length ? { index: next, entry: stack.entries[next] } : null;
}

/**
 * 后退 within one repository: the nearest older destination of `repoId`,
 * skipping other repositories' entries instead of stopping at them.
 *
 * Why a filtered walk exists at all: the trail is global (the store sees every
 * repository), but the Diff toolbar — and everything back/forward can focus —
 * is not. The tab strip only lists the active repository's tabs
 * (`DiffArea.visibleTabs`), so a back step into another repository could not
 * land on a rendered tab without the app shell changing the active repository,
 * which diff navigation has no authority to do. Skipping keeps ← working
 * inside the repository the user is browsing; repository switching stays the
 * repo tabs' job (DESIGN.md 2.4), and each repository's segment survives the
 * detour, so returning to it resumes its own trail.
 */
export function stepBackInRepo<I>(
  stack: NavStack<I>,
  repoId: string,
): { index: number; entry: NavEntry<I> } | null {
  for (let index = clampIndex(stack, stack.cursor) - 1; index >= 0; index -= 1) {
    if (stack.entries[index].repoId === repoId) {
      return { index, entry: stack.entries[index] };
    }
  }
  return null;
}

/** 前进 counterpart of `stepBackInRepo`. */
export function stepForwardInRepo<I>(
  stack: NavStack<I>,
  repoId: string,
): { index: number; entry: NavEntry<I> } | null {
  for (let index = clampIndex(stack, stack.cursor) + 1; index < stack.entries.length; index += 1) {
    if (stack.entries[index].repoId === repoId) {
      return { index, entry: stack.entries[index] };
    }
  }
  return null;
}

/**
 * Shared prune: drop every entry `keep` rejects and repair the cursor.
 * The cursor keeps its *position*: entries removed before it shift it left,
 * and if the entry under it dies, the entry that slid into its slot becomes
 * current. That is exactly what the user saw happen — closing a tab lands
 * them on its neighbour — so the store's follow-up push of the landing
 * identity dedups against the cursor instead of faking a new visit.
 */
function prune<I>(stack: NavStack<I>, keep: (entry: NavEntry<I>) => boolean): NavStack<I> {
  const kept: NavEntry<I>[] = [];
  let removedBefore = 0;
  stack.entries.forEach((entry, position) => {
    const live = keep(entry);
    if (live) kept.push(entry);
    else if (position < stack.cursor) removedBefore += 1;
  });
  if (kept.length === stack.entries.length) return stack;
  if (kept.length === 0) return { entries: kept, cursor: -1 };
  const cursor = Math.min(stack.cursor - removedBefore, kept.length - 1);
  return { entries: kept, cursor };
}

/** Forget every visit of a closed repository (closeRepo / closeAll). */
export function dropRepo<I>(stack: NavStack<I>, repoId: string): NavStack<I> {
  return prune(stack, (entry) => entry.repoId !== repoId);
}

/** Forget every visit of one closed tab identity (closeTab / closeOthers). */
export function dropTab<I>(stack: NavStack<I>, identityKey: string): NavStack<I> {
  return prune(stack, (entry) => entry.key !== identityKey);
}
