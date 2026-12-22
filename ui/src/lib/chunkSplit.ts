import type { DiffRow } from './diffLayout';

/**
 * Split Chunks (DESIGN.md 2.11.2, adopted row of 2.11.2 「Split chunks」 P1（Q9）;
 * menu row DESIGN.md 2.12.4 2.12.5).
 *
 * A "chunk" in the IDEA sense is one hunk's block of changed lines; splitting means
 * treating each maximal stretch of changed lines as its own selectable unit, because
 * the unchanged (context) lines around and inside a hunk are the natural seams —
 * they separate change blocks in `alignDiff` too (`DiffRow.changeIndex` is only set
 * on changed rows). Staging selected runs then rides the existing `stageLines`
 * engine command (D24: HEAD→target synthesized patch), so no new wire contract is
 * needed: the selection model itself says so in the task analysis — `stageLines`
 * accepts arbitrary line sets, which makes Split Chunks a UI-granularity feature.
 *
 * Selection keys use the same `${side}:${line}` shape as DiffArea's `selectedLines`
 * state — one model, not two (the view props document it at DiffViewProps).
 */

/** One selectable diff line; mirrors `StageLineDto` without importing the generated types. */
export interface StageLineRef {
  side: 'left' | 'right';
  line: number;
}

export interface ChunkLine extends StageLineRef {
  /** Whether this line carries a user selection (`side:line` key present). */
  selected: boolean;
}

export interface ChunkRun {
  /**
   * Changed lines of this run in diff order. Within one aligned row the removed
   * (left) line precedes its paired added (right) line, matching the engine's
   * reconstruction order in `stage_lines` (removals read old-file numbers,
   * additions read new-file numbers).
   */
  lines: ChunkLine[];
  /** Every line of the run is selected (the run is a fully-checked sub-chunk). */
  selected: boolean;
  /** Some but not all lines selected — the run is half-chosen, not fully staged. */
  partial: boolean;
}

const keyOf = (ref: StageLineRef): string => `${ref.side}:${ref.line}`;

/**
 * Split one chunk's rows into runs of consecutive changed lines. Unchanged
 * (context) rows are cut points; rows whose side has no line number (alignment
 * padding in the side-by-side view) carry nothing selectable and never start a run.
 *
 * `chunk` is normally one hunk's rows (`aligned.rows.slice(hunk.firstRow, …)`), but
 * the split rule is local to the rows handed in, so callers may scope it narrower.
 */
export function splitChunkRuns(chunk: readonly DiffRow[], selectedLines: ReadonlySet<string>): ChunkRun[] {
  const runs: ChunkRun[] = [];
  let current: ChunkLine[] = [];
  const flush = () => {
    if (current.length === 0) return;
    const selectedCount = current.filter((line) => line.selected).length;
    runs.push({
      lines: current,
      selected: selectedCount === current.length,
      partial: selectedCount > 0 && selectedCount < current.length,
    });
    current = [];
  };

  for (const row of chunk) {
    const left = row.left;
    const right = row.right;
    const hasContext = left?.status === 'context' || right?.status === 'context';
    if (hasContext) {
      flush();
      continue;
    }
    if (left && left.status === 'removed' && left.line !== null) {
      const ref: StageLineRef = { side: 'left', line: left.line };
      current.push({ ...ref, selected: selectedLines.has(keyOf(ref)) });
    }
    if (right && right.status === 'added' && right.line !== null) {
      const ref: StageLineRef = { side: 'right', line: right.line };
      current.push({ ...ref, selected: selectedLines.has(keyOf(ref)) });
    }
  }
  flush();
  return runs;
}

/**
 * The exact line set to hand to `stageLines` for "Split Chunks and Include Selected
 * Lines": every individually selected line across the runs, de-duplicated, in run
 * order. A partially selected run contributes only its selected lines — staging them
 * is well defined because `stage_lines` rebuilds the staged file from the arbitrary
 * set it was given (unselected removals keep their old text, unselected additions
 * are simply absent), so partial runs never corrupt the staged content.
 *
 * Fully selected input equals what `stageHunks` would stage for the chunk, but the
 * call still goes through `stageLines` semantics as specified in the design row.
 */
export function linesToStage(runs: readonly ChunkRun[]): StageLineRef[] {
  const seen = new Set<string>();
  const lines: StageLineRef[] = [];
  for (const run of runs) {
    for (const line of run.lines) {
      if (!line.selected) continue;
      const key = keyOf(line);
      if (seen.has(key)) continue;
      seen.add(key);
      lines.push({ side: line.side, line: line.line });
    }
  }
  return lines;
}
