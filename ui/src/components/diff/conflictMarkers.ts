/**
 * Conflict-marker scan for the diff view (DESIGN.md D52, the §2 gap scan).
 *
 * Why this exists on the UI side at all: the wire DTO (`FileDiffDto`) carries no
 * "is conflicted" flag on purpose — the engine answers nothing about marker state
 * here, and a server-side claim the UI could not re-verify would be worse than no
 * claim. So the banner says exactly what it can see: markers in the diff lines the
 * user is looking at. Pure module, no DOM, no React — unit-tested in
 * `src/__tests__/conflict-markers.test.ts`.
 *
 * ---------------------------------------------------------------------------
 * The marker grammar this accepts, and why (measured, not assumed)
 * ---------------------------------------------------------------------------
 * Git emits the four marker lines as exactly seven ASCII characters followed by
 * a single space and a free-form label, or by nothing at all. Measured on this
 * machine (git 2.56.0.windows.2) with `cat -A` so every byte of the line end is
 * visible; isolated config per .tmp/AGENT-RULES.md §4:
 * - `.tmp/cmb-probe-x9/merge-markers.log` — `git merge` under conflictStyle
 *   merge (the default), diff3 and zdiff3: open `<<<<<<< HEAD$`, split is the
 *   bare token `=======$` (no trailing space with an empty label), close
 *   `>>>>>>> side$`; diff3/zdiff3 additionally emit `||||||| <abbrev>$`
 *   between the ours side and the split line.
 * - `.tmp/cmb-probe-x9/merge-file-markers.log` — `git merge-file`: same shapes;
 *   with `-L '' -L '' -L ''` the open/close lines are bare `<<<<<<<$` /
 *   `>>>>>>>$` with no trailing space, so the bare-token form must be accepted.
 *
 * A line counts as a marker iff it is exactly one of the seven-char tokens or
 * starts with that token plus one space (the label head) — except the split
 * line, which must be exactly the bare token `=======` (git never labels it;
 * see `isSplit`). This grammar is NOT an independent reinvention: it mirrors,
 * line for line, the engine's single definition in `core/src/domain/conflict.rs`
 * — `is_marker` (token, then end-of-line or one label-space; `isMarker` here)
 * and `is_split` (bare `=======` only; `isSplit` here). Rust is the authority:
 * it parses the worktree bytes for the conflict editor, and the only input-side
 * difference is a trailing CR, which the Rust side tolerates (CRLF worktrees,
 * measured in .tmp/cfmk-align/crlf-probe.log) and this side never sees because
 * `core/src/domain/diff.rs` `split_lines` strips it before the DTO is built —
 * over the stream this scanner receives the two predicates accept the same
 * language. If either grammar changes, change the other in the same pass and
 * extend both test files (here: `src/__tests__/conflict-markers.test.ts`;
 * there: `core/src/domain/conflict.rs` tests). Why the strict token-exact
 * shape in both: a marker-shaped line that git never emits — 8+ token
 * characters, a non-space byte glued to the token, a decorated `=========` —
 * is content the user committed (Markdown setext underlines, ASCII rules,
 * banner comments), and a banner that fires on it teaches the user to ignore
 * the banner; an engine that reads it as a boundary loses the ancestor
 * witness next to it (both measured; see the citations above and on
 * `is_marker` there). What this refuses, with the false positive each
 * arm kills:
 * - `=======` as Markdown setext underline or ASCII separator: a split marker is
 *   only ever *paired* — the scan state machine records it between an open and a
 *   close; a `=======` with no open marker above it proves nothing and is ignored.
 * - `========= ` (9+ equals, decorated separators), `<<<<`, `<<<<<<<<`,
 *   `<<<<<<<x` (token not followed by space/EOL): not marker shapes git emits.
 * - prose containing a marker mid-line: only line-initial tokens count;
 *   `FileDiffLineDto.text` is the raw line content — verified in
 *   `core/src/domain/diff.rs` (`split_lines` strips only CR, and
 *   group_hunks stores `old_lines/new_lines[...]` unchanged: no `+`/`-`/` `
 *   status prefix is ever added).
 * - a `<<<<<<<` in the left (old) version paired with a `>>>>>>>` in the right
 *   (new) version: they are different files' contents. The scan runs on the
 *   right stream only (see below).
 *
 * What this cannot refuse, and why the banner is still honest: a documentation
 * or test-fixture file that *intentionally reproduces* a full conflict block is
 * byte-identical to a real one. The banner's claim is then still literally true
 * — the visible version of the file contains those exact marker lines — so the
 * copy phrases the claim about the content ("these markers are file content"),
 * never about a merge state the UI cannot see.
 *
 * ---------------------------------------------------------------------------
 * Which stream gets scanned
 * ---------------------------------------------------------------------------
 * Right stream only: the lines the new side of the diff shows (context lines,
 * which carry a `rightLine`, plus added lines). That is the version the user
 * could stage or commit next, and it is the version the banner's "staging this
 * writes the markers into history" warning is about. A triple living only in
 * removed lines describes the old version — commonly the user *deleted* the
 * markers — and flagging it would call a clean file conflicted.
 *
 * ---------------------------------------------------------------------------
 * Pairing scope: one hunk at a time
 * ---------------------------------------------------------------------------
 * Hunk lines are contiguous in the file; consecutive hunks are separated by at
 * least one elided line because the engine clamps context to at least 1
 * (`core/src/domain/diff.rs:190`, `context.max(1)`). Pairing across hunks could
 * splice an open marker from one region to a close marker of a region whose
 * middle was never sent, so each hunk runs its own state machine. A region split
 * by a hunk boundary is a deliberate conservative miss — the file is visible
 * elsewhere, and the banner stays silent rather than half-claiming.
 */
import type { FileDiffDto, FileDiffHunkDto } from '../../api/types';

/** Seven characters, measured; see the header probe citations. */
const OPEN = '<<<<<<<';
const BASE = '|||||||';
const SPLIT = '=======';
const CLOSE = '>>>>>>>';

/** Exactly the token (bare `merge-file -L ''` form) or token + space + label. */
const isMarker = (text: string, token: string): boolean =>
  text === token || text.startsWith(`${token} `);

/**
 * The split line is the exception: exactly the bare token, no label form. Both
 * probe logs show git emitting `=======$` with nothing after it, and unlike the
 * open/close tokens git never appends a label here — so the stricter equality
 * costs nothing real and additionally refuses decorated rules such as
 * `======= Section ========` even inside an open region.
 */
const isSplit = (text: string): boolean => text === SPLIT;

/**
 * One detected conflict region. `line` is the right-side (new version) line
 * number of its `<<<<<<<` marker — the number the banner names so the user can
 * jump straight to it; `hasBase` records a `|||||||` ancestor section, i.e. the
 * diff3/zdiff3 shape (both measured in the probe logs above).
 */
export interface ConflictRegion {
  line: number;
  hasBase: boolean;
}

/**
 * Scan an already-loaded diff for structural conflict regions. Returns one entry
 * per `<<<<<<<`/`=======`/`>>>>>>>` triple found in the right stream of a hunk,
 * in document order; an empty array means "this view shows nothing conflicted"
 * (including every non-text status, which has no lines to speak for it).
 *
 * A nested or repeated `<<<<<<<` while a region is open restarts pairing at the
 * newer marker: git never nests, so the outer marker is prose or hand damage and
 * the innermost open…split…close run is the one the claim can stand behind.
 * A `>>>>>>>` with no recorded split closes nothing (git always emits the split
 * line, measured) and resets the machine, refusing half-patterns.
 */
export function detectConflictMarkers(diff: FileDiffDto): ConflictRegion[] {
  if (diff.status !== 'text') return [];
  const regions: ConflictRegion[] = [];
  for (const hunk of diff.hunks) {
    collectFromHunk(hunk, regions);
  }
  return regions;
}

function collectFromHunk(hunk: FileDiffHunkDto, regions: ConflictRegion[]): void {
  // null = no open marker seen; the only number it holds is the open line, so
  // no region can ever report a marker line it did not literally match.
  let openLine: number | null = null;
  let split = false;
  let hasBase = false;
  for (const line of hunk.lines) {
    if (typeof line.rightLine !== 'number') continue; // removed-only: old file
    if (isMarker(line.text, OPEN)) {
      openLine = line.rightLine;
      split = false;
      hasBase = false;
      continue;
    }
    if (openLine === null) continue; // before any open: `=======` prose lives here
    if (isMarker(line.text, BASE)) {
      hasBase = true;
    } else if (isSplit(line.text)) {
      split = true;
    } else if (isMarker(line.text, CLOSE)) {
      if (split) regions.push({ line: openLine, hasBase });
      openLine = null;
      split = false;
      hasBase = false;
    }
  }
}
