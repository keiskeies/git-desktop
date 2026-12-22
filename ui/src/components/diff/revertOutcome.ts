import type { TFunction } from 'i18next';
import type { RevertRegionListDto, RevertRegionsDto } from '../../api/types';

/**
 * Display mapping for the 「还原此 Hunk」 outcomes (DESIGN.md D101).
 *
 * Kept out of `DiffArea.tsx` for the reason every other menu/plan module in this
 * directory exists: the mapping is testable logic, and the component is not
 * mounted by any unit test. The engine owns every *sentence* (`revert.*` in
 * engineMessages); this module only composes the small non-sentence labels —
 * the region `@@ -N,M @@` spelling and the two counter tails — so there is
 * still exactly one authority for what the user reads as a diagnosis.
 */

/**
 * The `@@ … @@` number pair is the only region spelling the pane ever shows —
 * `diff.hunkHeader` renders hunk headers in exactly this format (lib/diffLayout
 * feeds it `leftStart`/`leftCount`). Reusing it for the revert regions is what
 * lets the dialog quote the numbers the user actually read above the rows,
 * instead of a second spelling they would have to mentally convert. `{{start}}`
 * / `{{count}}` are the same names the header template carries, so one
 * interpolation shape serves both surfaces.
 */
export const REGION_FORMAT_KEY = 'diff.revertRegionFormat';

/** The tail when a capped region preview is shorter than the true total. */
export const REGION_MORE_KEY = 'diff.revertRegionMore';

/**
 * The result-line note shown when the index already differs from HEAD inside
 * the reverted ranges — the staged work the revert deliberately left in place.
 * This is the only piece of UI vocabulary in the whole lane: the engine's
 * refusal vocabulary is about *declining* a write, and it has (by design) no
 * sentence for "the write ran, and by the way". The note says plainly that
 * nothing staged was touched, because the alternative reading — that reverting
 * a hunk also unstaged it — would scare users off a write that is safe.
 */
export const STAGED_NOTE_KEY = 'diff.revertStagedNote';

/** The result-line note shown when every hunk was selected. */
export const FULL_REVERT_NOTE_KEY = 'diff.revertFullNote';

/**
 * One engine region rendered the way the hunk header renders its own numbers.
 * The key is the region itself: `cap()` sorts by (start, count) before it
 * truncates, and two regions may share a start (a deletion and an insertion at
 * the same line), so start alone cannot key a rendered list.
 */
export function formatRevertRegion(t: TFunction, start: number, count: number): string {
  return t(REGION_FORMAT_KEY, { start, count });
}

/**
 * The lines of one capped engine preview, in the engine's order (already sorted
 * and capped — re-sorting here would be a second, possibly disagreeing,
 * opinion). Keys match the rendered text for the sharing reason above.
 */
export function revertRegionLines(t: TFunction, list: RevertRegionListDto): { key: string; text: string }[] {
  return list.regions.map((region) => {
    const text = formatRevertRegion(t, region.start, region.count);
    return { key: `${region.start}:${region.count}`, text };
  });
}

/**
 * The honest tail: `total` is the engine's true count, and `truncated` arrives
 * precomputed precisely so a webview comparison cannot hide a truncation. The
 * UI therefore never derives "there are more" from `regions.length` — it asks
 * the flag and quotes the engine's number.
 */
export function revertRegionMoreCount(list: RevertRegionListDto): number {
  return list.truncated ? Math.max(0, list.total - list.regions.length) : 0;
}

/**
 * The rendered tail for one capped preview, or `null` when nothing was left out.
 *
 * A function rather than an inline `count > 0 ? t(...) : null` at each call site
 * because the confirmation dialog renders TWO such previews (the ranges being
 * reverted and the ranges the index disagrees about), and the interpolation shape
 * is part of what the key means: a second call site that passed `total` instead of
 * the remainder would print "and 143 more" under a list that shows 7. `null` rather
 * than an empty string so a caller cannot render an empty line by forgetting the
 * test — there is nothing to branch on wrong.
 */
export function revertRegionMoreText(t: TFunction, list: RevertRegionListDto): string | null {
  const count = revertRegionMoreCount(list);
  return count > 0 ? t(REGION_MORE_KEY, { count }) : null;
}

/**
 * The notes the finished write's result line may need, as pre-rendered
 * sentences. One `RevertRegionsDto` answers BOTH the engine's question and the
 * result line (D101), so both surfaces compose their notes from this same pair
 * of booleans — the alternative is two places deciding independently when the
 * user deserves to know about staged overlap.
 */
export function revertResultNotes(t: TFunction, regions: RevertRegionsDto): string[] {
  const notes: string[] = [];
  if (regions.overlappingStaged.total > 0) notes.push(t(STAGED_NOTE_KEY));
  if (regions.fullRevert) notes.push(t(FULL_REVERT_NOTE_KEY));
  return notes;
}
