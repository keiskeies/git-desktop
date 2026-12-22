/**
 * Pure logic for the Annotate row (DESIGN.md 2.11.4 「Annotate | Blame 点击穿透、
 * Annotate Previous Revision、隐藏修订、复制修订号」, DESIGN.md 2.11.4).
 *
 * Three rule sets, all unit-testable without React:
 * - the previous-revision STEP TRAIL: a stack so stepping a line's ancestry
 *   back never loses the starting point, and forward walks the user's own
 *   steps (browser model, same shape as lib/diffNav.ts but scoped to one
 *   annotate session rather than all tab visits);
 * - the HIDDEN-REVISION set: session-only view state (never persisted — a
 *   filter that survives a restart silently hides history the next session
 *   needs), keyed by FULL commit id so short-hash collisions cannot hide the
 *   wrong revision;
 * - the cell→revision mapping and the text-selection guard shared by both
 *   diff views' blame cells.
 */
import type { BlameCell } from './blame';

/** One revision the annotate trail visited, with the path it had there (C3: renames move the file). */
export interface AnnotateStop {
  id: string;
  path: string;
}

/**
 * Where the session started before any step — replayed as-is. Only the two
 * blameable scopes can start a trail (stageScope 2.9.7: worktree and commit;
 * the index and a stash entry are not revisions).
 */
export type AnnotateOrigin =
  | { kind: 'worktree'; path: string }
  | { kind: 'commit'; commitId: string; path: string };

/**
 * `cursor` is the step being looked at; −1 means the annotation sits at the
 * origin. `steps` grow AWAY from the origin, each entry older than the last.
 * Entries after the cursor are the forward tail, destroyed by the next new
 * step — a new step invalidates forward exactly like a new page visit in a
 * browser, so the model needs no explanation.
 */
export interface AnnotateTrail {
  origin: AnnotateOrigin;
  steps: AnnotateStop[];
  cursor: number;
}

/** Where a trail button would land. */
export type AnnotateTarget =
  | { type: 'origin' }
  | { type: 'step'; index: number; stop: AnnotateStop };

/**
 * Record one 「上一个版本」 step. A fresh trail captures `origin` lazily (the
 * caller builds it only on the first step); later pushes keep that origin, so
 * 「返回起点」 always leads back to where the annotation started, not to the
 * second-to-oldest stop.
 */
export function stepIntoAnnotate(
  trail: AnnotateTrail | null,
  origin: () => AnnotateOrigin,
  stop: AnnotateStop,
): AnnotateTrail {
  const base: AnnotateTrail = trail ?? { origin: origin(), steps: [], cursor: -1 };
  const kept = base.steps.slice(0, base.cursor + 1);
  const last = kept[kept.length - 1];
  if (last && last.id === stop.id && last.path === stop.path) return base;
  kept.push(stop);
  return { origin: base.origin, steps: kept, cursor: kept.length - 1 };
}

/**
 * The revision the user came FROM (newer): the previous step, or the origin
 * itself after the first step. `null` at the origin — the disabled button
 * state and the key handler share this single source of truth.
 */
export function annotateBack(trail: AnnotateTrail): AnnotateTarget | null {
  if (trail.cursor < 0) return null;
  if (trail.cursor === 0) return { type: 'origin' };
  const index = trail.cursor - 1;
  return { type: 'step', index, stop: trail.steps[index] };
}

/**
 * The next step TOWARD the frontier (the oldest step already annotated).
 * `null` at the frontier: there is no further-old destination in the trail —
 * continuing deeper is the cell's 「上一个版本」 action, not this button,
 * because only a fresh blame at the current revision can prove an older one.
 */
export function annotateForward(trail: AnnotateTrail): AnnotateTarget | null {
  const index = trail.cursor + 1;
  if (index < 0 || index >= trail.steps.length) return null;
  return { type: 'step', index, stop: trail.steps[index] };
}

/** Move the cursor (−1 = origin); clamped, so a stale button can never index past the chain. */
export function withAnnotateCursor(trail: AnnotateTrail, index: number): AnnotateTrail {
  const cursor = Math.max(-1, Math.min(index, trail.steps.length - 1));
  return { ...trail, cursor };
}

/** Hidden revisions: full commit id → the short label shown when it was hidden. Session-only state, never persisted. */
export type HiddenRevs = Readonly<Record<string, string>>;

/**
 * How one hidden revision renders on a line: the line is FOLDED to the earlier
 * attribution the engine already recorded (`BlamePrevious`), because a line
 * with no recorded earlier version has nothing honest to show in place of the
 * hidden one and is therefore not folded at all (D32: no fake hiding).
 */
export interface BlameHidden {
  /** Full id of the hidden revision, so revealing addresses exactly what was hidden. */
  id: string;
  /** Short label of the hidden revision, as shown when it was hidden. */
  hash: string;
  /** Set when the line folded to its earlier attribution (C3: carries the path it had there). */
  foldTo?: { id: string; hash: string; path: string };
}

export function hideRevision(hidden: HiddenRevs, id: string, label: string): HiddenRevs {
  if (id in hidden) return hidden;
  return { ...hidden, [id]: label };
}

export function revealRevision(hidden: HiddenRevs, id: string): HiddenRevs {
  if (!(id in hidden)) return hidden;
  const next = { ...hidden };
  delete next[id];
  return next;
}

export function revealAllHidden(): HiddenRevs {
  return {};
}

/**
 * Lines the filter took effect on — counted from the rendered cells, so the
 * disclosure count can never drift from what is actually on screen.
 */
export function hiddenLineCount(cells: Iterable<Pick<BlameCell, 'hidden'>>): number {
  let count = 0;
  for (const cell of cells) if (cell.hidden) count += 1;
  return count;
}

/**
 * Which revision a click/copy on this cell acts on. A hidden cell shows its
 * EARLIER recorded attribution (the traceback fold), so its target must be
 * what is on screen, not the revision the user hid. `path: null` means
 * "still the current tab's path" — the traceback names a different path only
 * where a rename moved the file (C3).
 */
export function blameCellTarget(
  cell: Pick<BlameCell, 'line' | 'hash' | 'hidden'>,
): { id: string; hash: string; path: string | null } {
  if (cell.hidden) {
    const fold = cell.hidden.foldTo;
    // A non-folded hidden cell still SHOWS cell.hash, so that is what a click acts on.
    if (fold) return { id: fold.id, hash: fold.hash, path: fold.path };
    return { id: cell.hidden.id, hash: cell.hash, path: null };
  }
  return { id: cell.line.id, hash: cell.hash, path: null };
}

/**
 * A click on a blame cell must not fire while the user is mid-selection —
 * dragging from the code area across the gutter ends on the cell, and opening
 * a commit there would destroy the selection the user was making.
 */
export function selectionBlocksActivate(sel: { isCollapsed: boolean } | null | undefined): boolean {
  return sel !== null && sel !== undefined && !sel.isCollapsed;
}
