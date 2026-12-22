/**
 * Row navigation for every scrollable list in the app, as data
 * (DESIGN.md 2.9.3 「键盘流 | 树/列表方向键 + Enter；Esc 逐层退出；
 * Tab 在面板间移动焦点」).
 *
 * This is the shared half of that contract. `changeTreeNav.ts` is the other half:
 * it decides what a key *means* per row kind (toggle / open / check) and which
 * rows the tree refuses to stop on; this module answers the question both it and
 * every flat list ask identically — *which index is next*.
 *
 * Splitting on that seam is what keeps the four keyboard surfaces (the change
 * tree, the repo chooser, the command palette's list half, and the record dialogs:
 * reflog, file history, stash contents, operation history, remotes, credentials)
 * from each re-deriving the stepping rules. Before this module each one had its
 * own hand-written switch, and they had already drifted: the chooser clamps, the
 * context menu wraps (`ContextMenu.tsx` `move`), the palette clamps, and the tree
 * did not step at all (DESIGN.md 2.11.4 ⑧「列表方向键导航缺失」, closed here for the
 * list half).
 *
 * Two rules carry the whole module, and both are product decisions rather than
 * platform habits:
 *
 * - **Clamp, never wrap.** These lists hold the user's own data — commits, stash
 *   entries, remotes — and the keys are for scanning a long listing for one
 *   record. Stepping off the bottom and reappearing at the top loses the place
 *   they were checking. Menus are the opposite surface (short, ephemeral, you
 *   are choosing one thing) and keep their own wrap; that difference is
 *   deliberate, not an inconsistency to reconcile.
 * - **Standing at the end and pressing Down is an answer, not a failure.** The
 *   key returns the index it is already on. `null` is reserved for "this list has
 *   no destinations at all", which lets a caller distinguish *handled, nothing
 *   moved* from *not mine — let the key travel* (see `useRowNav`).
 */

/** A page of rows: the stretch Page-Up/Page-Down advances. */
export type ListStep = number;

/**
 * How many rows fit in the scroll container, i.e. one page.
 *
 * There is deliberately no constant here. Every candidate number was borrowed
 * from a different question: `appStore.ts` `LAYOUT_BOUNDS.gitLogHeight.min = 220`
 * is the *log* pane's floor, not this list's; a virtualizer's `overscan` is a
 * rendering margin, not a viewport; and DESIGN.md 5.2 fixes *row* heights
 * (change-tree row 24, commit row 26, menu row 30) and never a visible-row count.
 * So callers measure the element that actually owns `overflow: auto` and pass its
 * height in — which also makes the page shrink correctly when the user drags a
 * split narrower, something no constant can do.
 *
 * A partial row is not a page you can read, hence the floor. The result is
 * floored at 1 so a collapsed or mid-animation pane still moves one row instead
 * of answering "this key does nothing".
 */
export function viewportRows(scrollClientHeight: number, rowHeight: number): number {
  if (!(scrollClientHeight > 0) || !(rowHeight > 0)) return 1;
  return Math.max(1, Math.floor(scrollClientHeight / rowHeight));
}

/**
 * Which physical key asks for which step. `null` = this list has no answer for
 * the key, so the caller must leave the event un-prevented and let it travel to
 * whatever sits behind the list (pane scrolling, the dialog behind it).
 *
 * Kept separate from the arithmetic so the app has one table for "what a key
 * means" — the change tree reads it too, then layers its own row-kind verbs on top.
 */
export function rowStepFor(key: string, pageRows: number): ListStep | null {
  if (key === 'ArrowDown') return 1;
  if (key === 'ArrowUp') return -1;
  if (key === 'PageDown') return Math.max(1, pageRows);
  if (key === 'PageUp') return -Math.max(1, pageRows);
  return null;
}

/** Which end Home/End ask for, or `null` for any other key. */
export type ListEdge = 'first' | 'last';

export function edgeFor(key: string): ListEdge | null {
  if (key === 'Home') return 'first';
  if (key === 'End') return 'last';
  return null;
}

/**
 * Index of the first / last row the keys may stop on.
 *
 * Scans instead of returning `0` / `count - 1` because an edge row is exactly
 * where a non-destination can sit: the change tree's truncation footnote lands at
 * the end of its section and that section is last, and a menu's trailing
 * separator is its bottom row. An unguarded edge key would then highlight a row
 * nothing can act on.
 */
export function edgeIndex(
  count: number,
  isDestination: (index: number) => boolean,
  edge: ListEdge,
): number | null {
  if (count <= 0) return null;
  if (edge === 'first') {
    for (let index = 0; index < count; index += 1) if (isDestination(index)) return index;
  } else {
    for (let index = count - 1; index >= 0; index -= 1) if (isDestination(index)) return index;
  }
  return null;
}

/**
 * Walk `count` rows from `current` by `step`, skipping rows the keys refuse to
 * land on, clamped at both ends.
 *
 * `isDestination` is a callback rather than a precomputed array so a caller whose
 * rows are expensive to classify (the change tree reads a `Set` of expanded ids
 * per row) can keep that logic lazy and stay a pure view of its own model.
 *
 * Three cases are load-bearing:
 *
 * - **Nothing highlighted yet** (`current < 0`, the state a freshly opened list
 *   starts in): enter at the end the key travels *toward*, so the first Up shows
 *   the bottom of the list instead of jumping to an arbitrary top row. A list
 *   that pre-highlights row 0 never reaches this branch.
 * - **The index is past the end** (the listing shrank under the highlight — a
 *   commit, a refresh, a filter): clamp to the last row before stepping, so the
 *   walk stays continuous in both directions instead of reporting nothing.
 * - **The target row is not a destination**: first try the last destination
 *   *inside* the page (scanning back from the target), so a page key still pages
 *   instead of collapsing into a single-row step. Only then take the first
 *   destination *beyond* the target, which is what keeps a run of skipped rows —
 *   a truncation footnote sitting between two sections, a column header — from
 *   blocking the path. A key that refuses to cross such a row strands the
 *   highlight: the user presses Down forever and never reaches the section under
 *   it, which is the keyboard dead end this module exists to prevent.
 */
export function stepList(
  count: number,
  isDestination: (index: number) => boolean,
  current: number,
  step: ListStep,
): number | null {
  if (count <= 0 || step === 0) return null;
  const last = count - 1;
  const direction = Math.sign(step);
  if (current < 0) return edgeIndex(count, isDestination, direction > 0 ? 'first' : 'last');
  const from = Math.min(current, last);
  const target = Math.min(Math.max(from + step, 0), last);
  for (let index = target; direction > 0 ? index > from : index < from; index -= direction) {
    if (isDestination(index)) return index;
  }
  for (let index = target + direction; index >= 0 && index <= last; index += direction) {
    if (isDestination(index)) return index;
  }
  // Nothing ahead in the direction of travel: the highlight already sits on a
  // destination, and "already at the end" is the answer a clamped list gives.
  if (isDestination(from)) return from;
  // Degenerate case only: the highlight was clamped in from outside the list, or
  // a refresh left it on a row that is no longer a destination. Take the nearest
  // one, searching in the direction the key was pressed first.
  for (const sweep of [direction, -direction]) {
    for (let index = from + sweep; index >= 0 && index <= last; index += sweep) {
      if (isDestination(index)) return index;
    }
  }
  return null;
}
