/**
 * The collapsed-fragment display model (DESIGN.md 5.4, D216/D225).
 *
 * Collapse-Unchanged-Fragments is a two-state view of ONE question — which
 * file lines take part in the comparison:
 *
 * - COLLAPSED (the default): the engine answers at the user's `contextLines`
 *   and this module turns the aligned rows into a DISPLAY list in which every
 *   unchanged stretch between hunks (head gap, inter-hunk gap, tail gap) is
 *   one placeholder row — only the main change regions and their context show.
 * - EXPANDED: every line of the file participates in the comparison. DiffArea
 *   re-reads the diff with `EXPAND_CONTEXT` context, which spans the whole
 *   file for anything the protocol-sized repository can hold, and this module
 *   renders the answer as a plain row list — placeholders stay only where even
 *   that context could not reach (a middle stretch beyond two 255-line
 *   contexts), stating the truth rather than pretending those lines are shown.
 *
 * There is no per-placeholder expansion any more (D225): clicking ANY
 * placeholder expands the whole view, and the toolbar/menu toggle collapses
 * it back. Nothing here mutates the diff; both states are views of reads.
 *
 * The head/tail gap sizes need the two sides' TOTAL line counts, which the
 * engine states once per text diff (`FileDiffDto.leftLines` / `rightLines`).
 * Absent totals mean the answer stated no line facts (notice/image answers),
 * and the display degrades to the plain row list - collapse needs facts it
 * does not have, so it does not guess them.
 */
import type { AlignedDiff } from './diffLayout';

/**
 * Context lines the EXPANDED state reads with. 255 is the engine's
 * `context` ceiling (the read takes `Option<u8>`), so the expanded read spans
 * every line of any file two such contexts cannot fail to cover; a middle
 * stretch wider than both contexts keeps a residual, non-clickable
 * placeholder for the still-hidden lines (honesty over a false "all shown").
 */
export const EXPAND_CONTEXT = 255;

/**
 * One unchanged stretch between two rendered hunks, inclusive on both sides.
 * `index` is the gap's position: 0 before the first hunk, `hunks.length` after
 * the last one, k between hunks[k-1] and hunks[k].
 */
export interface GapRange {
  index: number;
  leftFrom: number;
  leftTo: number;
  rightFrom: number;
  rightTo: number;
}

export type DisplayItem =
  | { kind: 'row'; rowIndex: number }
  | {
      kind: 'gap';
      /** Placeholder position (GapRange.index). */
      gapIndex: number;
      /** Unchanged lines on each side (they are unchanged, so equal; max is
       *  shown so a malformed answer can never render as zero lines). */
      count: number;
      /** Whether a click has something to do: collapsed placeholders expand
       *  the whole view; an expanded answer keeps only the stretches even
       *  EXPAND_CONTEXT could not reach, and those state their count only. */
      expandable: boolean;
    };

const countOf = (gap: GapRange): number =>
  Math.max(gap.leftTo - gap.leftFrom + 1, gap.rightTo - gap.rightFrom + 1);

/**
 * Every non-empty unchanged stretch around the aligned hunks. The gap between
 * two hunks is bounded by their own engine-stated ranges; the tail gap needs
 * the side totals. Negative widths (an answer whose ranges overlap) clamp to
 * zero and the gap simply does not exist.
 */
export function gapsFor(
  aligned: AlignedDiff,
  leftLines: number | undefined,
  rightLines: number | undefined,
): GapRange[] {
  // The totals arrive as a pair: no pair means the answer stated no line
  // facts, and collapsing would fabricate the tail's size.
  if (leftLines === undefined || rightLines === undefined) return [];
  const gaps: GapRange[] = [];
  const push = (index: number, leftFrom: number, leftTo: number, rightFrom: number, rightTo: number) => {
    if (leftTo >= leftFrom && rightTo >= rightFrom) gaps.push({ index, leftFrom, leftTo, rightFrom, rightTo });
  };
  aligned.hunks.forEach((hunk, position) => {
    const prev = position === 0 ? null : aligned.hunks[position - 1];
    if (!prev) {
      push(position, 1, hunk.leftStart - 1, 1, hunk.rightStart - 1);
    } else {
      push(
        position,
        prev.leftStart + prev.leftCount,
        hunk.leftStart - 1,
        prev.rightStart + prev.rightCount,
        hunk.rightStart - 1,
      );
    }
  });
  const last = aligned.hunks.at(-1);
  if (last) {
    push(
      aligned.hunks.length,
      last.leftStart + last.leftCount,
      leftLines,
      last.rightStart + last.rightCount,
      rightLines,
    );
  }
  return gaps;
}

/**
 * The display list the two views render. Collapsed (`expandAll` false): the
 * row list with one CLICKABLE placeholder per gap - a click means "show every
 * line", not "fetch this stretch" (D225). Expanded: a gap only exists where the
 * wide answer still did not show those lines, and its placeholder is
 * non-clickable because there is no wider read left to ask.
 */
export function buildDisplay(
  aligned: AlignedDiff,
  leftLines: number | undefined,
  rightLines: number | undefined,
  expandAll: boolean,
): DisplayItem[] {
  const gaps = new Map(gapsFor(aligned, leftLines, rightLines).map((gap) => [gap.index, gap]));
  const items: DisplayItem[] = [];
  for (let position = 0; position <= aligned.hunks.length; position += 1) {
    const gap = gaps.get(position);
    if (gap) {
      const count = countOf(gap);
      if (count > 0) items.push({ kind: 'gap', gapIndex: gap.index, count, expandable: !expandAll });
    }
    const hunk = aligned.hunks[position];
    if (!hunk) break;
    for (let offset = 0; offset < hunk.rowCount; offset += 1) {
      items.push({ kind: 'row', rowIndex: hunk.firstRow + offset });
    }
  }
  return items;
}
