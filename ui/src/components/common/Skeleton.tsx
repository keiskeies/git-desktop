import type { CSSProperties } from 'react';

/**
 * Loading placeholders for DESIGN.md 5.10 「空态 / 加载态 / 错误态」.
 *
 * The styling lives in `ui/src/styles/loading.css`; this module only carries the
 * counts the spec pins and the row anatomy. 5.10 assigns exactly one scenario to
 * a skeleton — 「仓库首开（无快照）」 — while its other loading rows keep their
 * prescribed signal (Log pagination is the bottom spinner row `.ag-log-more`;
 * parked repositories deliberately replay the last snapshot behind a veil, see
 * suspend.css). Sprinkling skeletons across those surfaces would contradict the
 * spec, so this file stays deliberately small.
 */

/**
 * DESIGN.md 5.10 「仓库首开（无快照）」: the first-open skeleton shows 10 rows.
 * The count is a spec number, not a fit measurement. Overflow behaviour (the
 * UX requirement behind it): when the pane is shorter than 10 rows the surplus
 * must be clipped, never scrolled — a scrollbar that appears during loading and
 * disappears when a smaller real result lands is itself a layout shift. The
 * clip is inherited from `.ag-commit-tree-wrap` (`overflow: hidden`,
 * app.css:921) and restated on `.ag-skeleton-rows` — see loading.css.
 */
export const SKELETON_ROW_COUNT = 10;

/**
 * Ragged right edge for the name bars: real rows carry ellipsized file paths
 * (`.ag-row-name`, app.css:1026), so ten identical bars would read as a table
 * and promise a structure the real list does not have. 45–85 % keeps the width
 * inside the flex name slot while producing a deterministic (no flicker on
 * re-render) descending ragged edge.
 */
function nameWidth(index: number): string {
  return `${45 + ((index * 37) % 41)}%`;
}

/**
 * N placeholder change-tree rows. Each row reproduces the real
 * `.ag-change-row` anatomy slot for slot (checkbox / icon / name /
 * status badge, ChangeTree.tsx `renderRow`), with every metric taken from the
 * live selectors — see loading.css for the per-slot citations — so the swap
 * from skeleton to real rows shifts nothing. The container is aria-hidden:
 * these are decoration; the loading state belongs to the accessible name and
 * `aria-busy` of the region that hosts them.
 */
export function SkeletonRows({ rows = SKELETON_ROW_COUNT }: { rows?: number }) {
  return (
    <div className="ag-skeleton-rows" aria-hidden="true">
      {Array.from({ length: rows }, (_, index) => (
        <div
          key={index}
          className="ag-skeleton-row"
          style={{ '--ag-skeleton-name-w': nameWidth(index) } as CSSProperties}
        >
          {/* Slots mirror `renderRow`: checkbox spacer (a real
              checkbox is an outline, not an ink block), icon, name, badge. */}
          <span className="ag-skeleton-check" />
          <span className="ag-skeleton-icon ag-skeleton-block" />
          <span className="ag-skeleton-name ag-skeleton-block" />
          <span className="ag-skeleton-spacer" />
          <span className="ag-skeleton-badge ag-skeleton-block" />
        </div>
      ))}
    </div>
  );
}

/**
 * DESIGN.md 5.10 「顶部 2px 进度条」 for the first-snapshot fetch. Indeterminate
 * on purpose: the engine answers `repo_refresh` with one complete Snapshot and
 * no event carries a scan percentage, so any determinate fill would invent
 * progress that does not exist. Purely decorative — height, placement and the
 * transform-only animation are in loading.css; the real state is announced by
 * the labelled, `aria-busy` host (see the no-snapshot branch of CommitPanel).
 */
export function LoadingBar() {
  return (
    <div className="ag-loading-bar" aria-hidden="true">
      <div className="ag-loading-bar-fill" />
    </div>
  );
}
