/**
 * The commit list's column geometry, shared by every data row.
 *
 * Why a template instead of per-cell CSS widths: the rows must agree with each
 * other. The rows used to be a flex line whose middle was "refs chips, then the
 * message", and the chips are content-sized — so the message column started at a
 * different x on every row (`fix:` rows had no refs, release rows had three), and
 * nothing could align with it, neither a header nor the row above. One
 * `grid-template-columns` string, handed to the scroller as `--ag-log-columns`,
 * makes every row the same grid by construction; adding a column is one edit.
 *
 * Refs are **not** a track (D173): they render inside the subject cell, at its
 * tail (D175), the way the reference draws them. A dedicated refs track had to be
 * budgeted in advance (a `1fr` message track is sized after every definite one,
 * so a fixed refs budget either ate the subject or collapsed to 0 on a narrow
 * pane, where the refs then existed but painted nothing). Inside the subject cell
 * there is no budget to get wrong: the labels take what they need, cap
 * themselves, and the subject ellipsizes in whatever is left — at every pane
 * width, without a second alignment contract.
 *
 * Widths come from tokens only: the graph gutter (`--ag-graph-gutter-w`, set per
 * history by `gutterWidth`), the date (`--ag-log-col-w`, which the timestamp's own
 * width justified), the author (`--ag-log-author-w`, its own since D228 — sharing the
 * date's 120 put the name 128px from where the reference puts it, 95) and the message,
 * which takes what is left.
 */
import type { LogShowOptions } from '../store/logStore';

/** The subject track's floor. One fixed column's worth (tokens.css records the
 * measurement and why two was too much): a subject narrower than the metadata
 * printed beside it cannot be read, and a larger floor made the four tracks
 * overflow the pane — the date was then clipped at the window edge instead
 * of the author column giving way. */
export const MESSAGE_TRACK = 'minmax(var(--ag-log-msg-min-w), 1fr)';

/**
 * The author track: its own width, but allow to shrink.
 *
 * A name is the first thing a narrow log can afford to truncate — it is one
 * word, every row repeats the same few of them, and the cell carries the full
 * `Name <mail>` in its title. The date has no such luxury (a truncated
 * timestamp is not a timestamp), so it stays fixed and the author yields first.
 */
export const AUTHOR_TRACK = 'minmax(0, var(--ag-log-author-w))';

export interface LogColumnFlags {
  showGraph: boolean;
  show: LogShowOptions;
}

/**
 * Track list for `.ag-log-header` and `.ag-commit-row`.
 *
 * Order mirrors the row markup: graph, subject (refs live inside it), then the
 * optional author and date. A disabled column is omitted rather than
 * zero-width, so the remaining tracks divide the full width instead of leaving a
 * gap.
 */
export function logColumnTemplate({ showGraph, show }: LogColumnFlags): string {
  const tracks: string[] = [];
  if (showGraph) tracks.push('var(--ag-graph-gutter-w)');
  tracks.push(MESSAGE_TRACK);
  if (show.author) tracks.push(AUTHOR_TRACK);
  if (show.commitTimestamp) tracks.push('var(--ag-log-col-w)');
  return tracks.join(' ');
}
