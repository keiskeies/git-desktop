import type { AlignedDiff } from './diffLayout';

/**
 * The mid-band's view of one change block (DESIGN.md 2.3, D183).
 *
 * `alignDiff` emits rows; the band needs *blocks* — where a block starts and
 * ends (so its spine can be capped at both ends and its controls ride the first
 * row) and which sides it touches (so the spine sits on the edge facing the
 * lines, and the adopt arrow can say what adopting the left will actually do).
 * Both questions are answerable from the same walk, and both are answered here
 * rather than in `SideBySideView` because the view has three render paths
 * (split strips, wrap grid) and a per-path re-derivation of "where does this
 * block begin" is how the paths drift apart.
 */
export type BandKind = 'add' | 'del' | 'mod';

export interface BandBlock {
  changeIndex: number;
  /** The engine's write grain for this block's adopt arrow (`revertHunks` /
   *  `unstageHunks` take hunk indices, not block indices). A block is the
   *  user's intent; the hunk is the write — the arrow's copy says so. */
  hunkIndex: number;
  /** Aligned-row indices of the block's first and last row, inclusive. */
  firstRow: number;
  lastRow: number;
  /** `add` = right-only (the left side is empty), `del` = left-only, `mod` =
   *  both sides hold lines. A block is `mod` when ANY of its rows pairs a left
   *  and a right line, so a 3-removed/1-added block is still a replacement
   *  rather than a delete with three stray rows. */
  kind: BandKind;
}

interface Draft extends Omit<BandBlock, 'kind'> {
  hasLeft: boolean;
  hasRight: boolean;
}

/**
 * One entry per change block, keyed by `changeIndex` (the identity the include
 * column, the exclusion set and the block's include checkbox all use).
 *
 * Rows outside a change block (`changeIndex === null` — context lines) contribute
 * nothing, which is what keeps `lastRow` honest: a block ends at its last changed
 * row, never at the next context row.
 */
export function bandBlocks(aligned: AlignedDiff): Map<number, BandBlock> {
  const drafts = new Map<number, Draft>();
  aligned.rows.forEach((row, index) => {
    if (row.changeIndex === null) return;
    const draft = drafts.get(row.changeIndex);
    if (!draft) {
      drafts.set(row.changeIndex, {
        changeIndex: row.changeIndex,
        hunkIndex: row.hunkIndex,
        firstRow: index,
        lastRow: index,
        hasLeft: row.left !== null,
        hasRight: row.right !== null,
      });
      return;
    }
    draft.lastRow = index;
    if (row.left !== null) draft.hasLeft = true;
    if (row.right !== null) draft.hasRight = true;
  });

  const blocks = new Map<number, BandBlock>();
  for (const draft of drafts.values()) {
    const { hasLeft, hasRight, ...rest } = draft;
    // Never `add` for a block the engine did not classify: a block with no lines
    // at all cannot exist (alignDiff only opens one when a hunk has a change),
    // and if it somehow did, `del` would at least name a side instead of
    // inventing an insertion.
    const kind: BandKind = hasLeft && hasRight ? 'mod' : hasRight ? 'add' : 'del';
    blocks.set(draft.changeIndex, { ...rest, kind });
  }
  return blocks;
}
