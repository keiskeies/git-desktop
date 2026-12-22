import type { BlameLineDto } from '../api/types';
import type { BlameHidden, HiddenRevs } from './annotate';
import { formatRelativeTime, shortHash } from './format';

/** Display model for one blame gutter cell. */
export interface BlameCell {
  hash: string;
  author: string;
  relative: string;
  line: BlameLineDto;
  /** Set when the cell's revision is hidden: the cell renders the folded attribution instead. */
  hidden?: BlameHidden;
}

/** Why the blame history cannot go further back from this line, if it cannot. */
export type BlameStop = 'boundary' | 'unknown';

/**
 * Why the traceback stops at this cell, or null when `previous` proves an
 * older revision exists. A `previous` record is the ONLY proof: boundary
 * lines have none, and a merge-resolved line can have neither `previous` nor
 * `boundary` (measured), so absence must read as "stop here", never as "root
 * reached" — and never as a clickable-but-dead button.
 */
export function blameStopReason(cell: BlameCell): BlameStop | null {
  if (cell.line.previous) return null;
  return cell.line.boundary ? 'boundary' : 'unknown';
}

/** Indexes blame lines by file line number for O(1) gutter lookups. */
export function buildBlameCells(lines: BlameLineDto[], locale: string): Map<number, BlameCell> {
  const cells = new Map<number, BlameCell>();
  for (const line of lines) {
    cells.set(line.line, {
      hash: shortHash(line.id),
      author: line.authorName,
      relative: formatRelativeTime(line.time, locale),
      line,
    });
  }
  return cells;
}

/**
 * Apply the session's hidden-revision set to freshly built cells (never
 * mutated, so a reveal is just a re-apply of the smaller set). A cell folds
 * ONLY when its line carries an earlier attribution (`previous`): the cell
 * then shows that earlier revision — author, date and hash all switch to the
 * fold target, because half-folded cells would misattribute the line. Without
 * a recorded predecessor there is nothing honest to show in its place, so the
 * cell stays as-is and simply carries the `hidden` flag, keeping the count
 * truthful instead of pretending the line vanished.
 */
export function applyHiddenCells(cells: Map<number, BlameCell>, hidden: HiddenRevs): Map<number, BlameCell> {
  const ids = Object.keys(hidden);
  if (ids.length === 0) return cells;
  const next = new Map<number, BlameCell>();
  for (const [lineNo, cell] of cells) {
    if (!(cell.line.id in hidden)) {
      next.set(lineNo, cell);
      continue;
    }
    const label = hidden[cell.line.id];
    const previous = cell.line.previous;
    if (!previous) {
      next.set(lineNo, { ...cell, hidden: { id: cell.line.id, hash: label } });
      continue;
    }
    next.set(lineNo, {
      ...cell,
      hash: shortHash(previous.id),
      hidden: { id: cell.line.id, hash: label, foldTo: { id: previous.id, hash: shortHash(previous.id), path: previous.path } },
    });
  }
  return next;
}
