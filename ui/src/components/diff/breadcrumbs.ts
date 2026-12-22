/**
 * Pure segmentation for the Diff header's path breadcrumb (DESIGN.md 2.5 /
 * D75 缺口一, gated on `DiffSettings.showBreadcrumbs`).
 *
 * The splitter reuses `lib/format.ts pathSegments` — the same function the
 * StatusBar breadcrumb already uses — because the engine's path contract makes
 * `/` the ONLY separator a repo-relative path can carry: every crossing point
 * normalizes first (core/src/adapters/git2.rs `sh_path` replaces `\\` with
 * `/`; core/src/domain/ids.rs `RepoPath::new` normalizes on construction).
 * A backslash inside a segment is therefore a literal filename character on
 * Windows-compatible filesystems, not a separator — splitting on it here would
 * disagree with StatusBar about what one path means. The pin lives in
 * `__tests__/breadcrumbs.test.ts`.
 */
import { pathSegments } from '../../lib/format';

/** One rendered piece of the breadcrumb: a folder/file segment or a fold marker. */
export interface CrumbPiece {
  /** Segment text; the fold marker renders `FOLD_MARKER` instead. */
  label: string;
  /**
   * Repo-relative path of the deepest point this piece covers (`a/b` for
   * segment `b` of `a/b/c`), i.e. the prefix a Reveal action takes. `null`
   * for the fold marker: an elided run has no single honest target, so the
   * marker must not pretend to be a button.
   */
  revealPath: string | null;
  /** True for the last segment — the file itself, styled as current. */
  current: boolean;
  /** True for the fold marker (decorative, `aria-hidden` in the render). */
  folded: boolean;
}

/** What the middle-collapse marker prints when segments are elided. */
export const FOLD_MARKER = '…';

/**
 * Default {@link foldBreadcrumb} cap. Five is derived, not tuned: first + fold
 * marker + last are three fixed slots, and the 32px context bar already
 * carries a hash, a badge and the baseline control, so at most two directory
 * segments can claim the remaining middle budget before the row reads as
 * clutter rather than location.
 */
export const MAX_VISIBLE_CRUMBS = 5;

/**
 * Segments of `path` (order preserved), each carrying its cumulative prefix.
 * Delegates the split to {@link pathSegments}; empty-ish input yields `[]`,
 * which the header renders as "no breadcrumb at all" rather than one empty
 * button.
 */
export function breadcrumbPieces(path: string): CrumbPiece[] {
  const segments = pathSegments(path);
  return segments.map((label, index) => ({
    label,
    revealPath: segments.slice(0, index + 1).join('/'),
    current: index === segments.length - 1,
    folded: false,
  }));
}

/**
 * Fold `pieces` so at most `maxShown` are rendered: first and last segment
 * always survive (the repo-relative root and the file are the two anchors a
 * reader checks), the middle collapses into ONE {@link FOLD_MARKER} piece.
 *
 * The cap is a count, not a pixel measurement: the exact width that fits the
 * context bar is a layout fact only CSS knows (the new stylesheet shrinks
 * middle segments first), and inventing a pixel constant here would be a
 * number with no derivation. A path with `maxShown` or fewer segments folds
 * to itself; with `maxShown <= 1` there is no sane first+last pair, so the
 * input is returned unchanged and CSS does the clipping.
 */
export function foldBreadcrumb(pieces: CrumbPiece[], maxShown: number = MAX_VISIBLE_CRUMBS): CrumbPiece[] {
  if (pieces.length <= maxShown || maxShown <= 1) {
    return pieces;
  }
  // maxShown >= 2: budget after first + marker + last is maxShown - 3 middles.
  const keepMiddle = Math.max(0, maxShown - 3);
  const head = pieces.slice(0, 1);
  const tail = pieces.slice(-1);
  const middle = keepMiddle > 0 ? pieces.slice(1, -1).slice(-keepMiddle) : [];
  return [...head, { label: FOLD_MARKER, revealPath: null, current: false, folded: true }, ...middle, ...tail];
}
