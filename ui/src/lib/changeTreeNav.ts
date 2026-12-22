/**
 * The change tree's keyboard contract (DESIGN.md 2.9.3 「键盘流 | 树/列表方向键 +
 * Enter；Esc 逐层退出」), as data.
 *
 * Split out of `ChangeTree.tsx` for the same reason `changeTree.ts` exists: the
 * rules below are the part that can be wrong and the part that is expensive to
 * test through a DOM. `ChangeTree` already owns the row geometry (virtualizer,
 * section collapse state), so it keeps the plumbing and calls these four
 * functions instead of growing an inline key switch.
 *
 * Two product rules decide almost every case here, and both are load-bearing:
 *
 * - **Arrow keys never touch the checkboxes.** The tree's selection IS the commit
 *   scope — the set the next commit will contain. Making plain navigation mutate
 *   it would mean a keystroke that looks like looking quietly rewrites what is
 *   about to be committed. Selection changes only on an explicit key (Space).
 *   The same asymmetry is why the palette highlights without executing.
 * - **Keys the tree cannot honour bubble.** Arrow-Right on an already-expanded
 *   directory, Escape on the first row, Page keys in a tree the user is not
 *   scrolling with the keyboard: `activateRow` answers `null` and the component
 *   does not call `preventDefault`, so the app-level bindings keep working.
 *   Swallowing an unhandled key is how a pane becomes a keyboard dead end.
 */
import type { FlatRow } from './changeTree';
import { edgeIndex, stepList } from './listNav';

/**
 * Row kinds as the keyboard sees them — one step coarser than `FlatRow.kind`.
 *
 * `ignored` is separated from `file` on purpose: an ignored path carries no
 * checkbox, no status badge and no diff, so every edit-ish key must answer
 * differently for it even though it renders as a file row. `note` is the
 * truncation footnote, which is text, not a target.
 */
export type TreeRole = 'section' | 'dir' | 'file' | 'ignored' | 'note';

/** The three things a key can ask the tree to do; `null` means "not mine". */
export type TreeAction = 'toggle' | 'open' | 'check';

/** Everything the rules read. Built from a `FlatRow`, so it stays a pure view of it. */
export interface TreeRowInfo {
  role: TreeRole;
  depth: number;
  /** The row's own container is expanded (sections use their `section:` id). */
  expanded: boolean;
  /** Nothing to reveal for an empty section or a childless directory. */
  hasChildren: boolean;
  /** Space is meaningful: the row owns a checkbox that can actually change state. */
  selectable: boolean;
}

/**
 * Keys that step through rows, and how far each one steps.
 *
 * The page length itself is `viewportRows` from `listNav.ts` — the tree measures
 * `.ag-change-tree` (the element with `overflow: auto`) and passes the height in,
 * exactly like every other list does. Keeping a second page-size helper here would
 * be a second answer to one question.
 */
export type RowStep = 'down' | 'up' | 'page-down' | 'page-up';

/** Direction of the jump `rowFromEdge` is asked for. */
export type RowEdge = 'first-navigable' | 'last-navigable';

/**
 * Read a flattened row the way the key rules need it.
 *
 * `expanded.has(row.id)` is correct for every row kind without special cases:
 * `flattenRows` stamps a section row's id as `section:<id>` — the same key the
 * collapse state uses — and a directory's id is its node id.
 */
export function treeRowInfo(row: FlatRow, expanded: ReadonlySet<string>): TreeRowInfo {
  const node = row.node;
  const isIgnored = row.kind === 'file' && node?.section === 'ignored';
  const role: TreeRole =
    row.kind === 'section' ? 'section' : row.kind === 'note' ? 'note' : isIgnored ? 'ignored' : row.kind;
  const expandable = role === 'section' || role === 'dir';
  return {
    role,
    depth: row.depth,
    expanded: expandable && expanded.has(row.id),
    hasChildren:
      row.kind === 'section'
        ? (row.section?.nodes.length ?? 0) > 0 || row.section?.note !== undefined
        : role === 'dir'
          ? (node?.children.length ?? 0) > 0
          : false,
    // Sections gate on `keys`: the Ignored section renders no checkbox, because a
    // checkbox there would clear the commit scope on one click (ChangeTree).
    selectable:
      role === 'file' || role === 'dir' || (role === 'section' && (row.section?.keys.length ?? 0) > 0),
  };
}

/** Rows the arrow keys may stop on: footnotes carry no state and are not destinations. */
export function isNavigableRow(info: TreeRowInfo): boolean {
  return info.role !== 'note';
}

/**
 * Walk the visible rows from `current` by `step`, skipping rows the keys refuse to
 * land on.
 *
 * The stepping itself is `stepList` — the same arithmetic the flat lists use, so
 * clamping, the page-target preference and the refuse-to-be-stranded sweep cannot
 * drift between the tree and a record dialog. What stays here is only the tree's
 * own vocabulary: which physical row is a destination given the collapse set.
 */
export function moveActiveRow(
  rows: readonly FlatRow[],
  expanded: ReadonlySet<string>,
  current: number,
  step: RowStep,
  pageRows = 1,
): number | null {
  const delta =
    step === 'down' ? 1 : step === 'up' ? -1 : step === 'page-down' ? Math.max(1, pageRows) : -Math.max(1, pageRows);
  return stepList(rows.length, (index) => isNavigableRow(treeRowInfo(rows[index], expanded)), current, delta);
}

/**
 * Home / End. The scan lives in `edgeIndex`; a note row can sit at either edge (the
 * ignored-files footnote closes its section, and Ignored is the last section), so an
 * unguarded edge key would highlight a row nothing can act on.
 */
export function rowFromEdge(
  rows: readonly FlatRow[],
  expanded: ReadonlySet<string>,
  edge: RowEdge,
): number | null {
  return edgeIndex(
    rows.length,
    (index) => isNavigableRow(treeRowInfo(rows[index], expanded)),
    edge === 'first-navigable' ? 'first' : 'last',
  );
}

/**
 * Which row Escape should collapse, or `null` to let the key leave the tree.
 *
 * 「Esc 逐层退出」 is one layer per press, so the answer is the *nearest enclosing
 * expandable row*, not the row under the highlight alone: standing on a file three
 * levels deep, the first press closes the directory that file is inside, the
 * second the one above it, and only after the last layer is closed does the key
 * reach the dialog or pane behind the tree. Walking backwards from the highlight
 * finds that ancestor exactly, because `flattenRows` emits a directory before its
 * children and never reuses a depth in between: the first earlier row with a
 * smaller depth is the parent.
 *
 * An expanded row under the highlight wins over its ancestors — collapsing what
 * you are looking at before what contains it is the order that keeps context.
 */
export function collapseTargetRow(
  rows: readonly FlatRow[],
  expanded: ReadonlySet<string>,
  current: number,
): number | null {
  if (rows.length === 0 || current < 0 || current > rows.length - 1) return null;
  const here = treeRowInfo(rows[current], expanded);
  if ((here.role === 'dir' || here.role === 'section') && here.expanded) return current;
  for (let index = current - 1; index >= 0; index -= 1) {
    const info = treeRowInfo(rows[index], expanded);
    if (info.depth < rows[current].depth && info.expanded) return index;
  }
  return null;
}

/**
 * What a key does to the row under it. `null` = the tree has no answer, and the
 * caller must let the event bubble.
 *
 * - **Space → check.** Matches the checkbox the row already shows, and is the
 *   only key that edits the commit scope (see the header rule).
 * - **Enter → the row's own verb.** A directory and a section collapse/expand; a
 *   file opens the diff (the same target as the double click). An ignored path or
 *   footnote answers nothing instead of opening a diff the engine never produced.
 * - **Arrow-Right / Left → expand / collapse only when there is something to
 *   reveal.** When there is not, they return `null` so the keystroke can keep
 *   travelling — Right into the diff pane, Left back out.
 * - **Escape** is not here: it targets an ancestor, not the row under the
 *   highlight, so it has its own `collapseTargetRow`.
 */
export function activateRow(info: TreeRowInfo, key: 'enter' | 'space' | 'expand' | 'collapse'): TreeAction | null {
  const expandable = info.role === 'section' || info.role === 'dir';
  switch (key) {
    case 'space':
      return info.selectable ? 'check' : null;
    case 'enter':
      if (!expandable && info.role !== 'file') return null;
      return expandable ? 'toggle' : 'open';
    case 'expand':
      return expandable && info.hasChildren && !info.expanded ? 'toggle' : null;
    case 'collapse':
      return expandable && info.expanded ? 'toggle' : null;
  }
}
