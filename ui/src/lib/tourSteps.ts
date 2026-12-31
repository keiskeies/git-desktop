/**
 * The guided tour's steps and its card geometry (DESIGN.md 2.13.5 「界面导览」).
 *
 * Data plus arithmetic, with no React and no DOM: what the tour is — which
 * places it visits, in what order, and where its card lands when the place it
 * points at sits against a window edge — is the part that can be wrong silently
 * and the part that can be decided without a browser. The component only draws
 * what this module says, so the geometry is testable as arithmetic.
 *
 * Anchors are stable selectors, not measured positions: an `id` where the element
 * already owns one, a class otherwise. Those survive a layout change; a hardcoded
 * offset does not. A step whose anchor is absent at run time is skipped rather
 * than pointed at nothing (2.13.5 「缺位的步骤跳过而不是指着空气」), so the list
 * may name surfaces a given window does not mount — the detached Diff pane is
 * the real case, which mounts no commit panel (DESIGN.md 缺口二).
 *
 * Each step's copy is a sentence plus two or three concrete points (D246): the
 * body names what the highlighted surface is for, and `pointKeys` names the
 * verbs, shortcuts and menus inside it. The points are the detail the IDEA Git
 * documentation gives its readers — they are the difference between a caption
 * and a tour. Keys, not text, so the table stays language-free for its tests.
 */

/** A rectangle in viewport coordinates, as `getBoundingClientRect` reports it. */
export interface Box {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

/** Which side of the anchor the card sits on; `center` is a card with no anchor. */
export type Placement = 'top' | 'bottom' | 'left' | 'right' | 'center';

export interface TourStep {
  /** Persisted as the place the user stopped at, so it must never be reused. */
  readonly id: string;
  /** CSS selector for the element to spotlight. */
  readonly anchor: string;
  /** Preferred side; the opposite one is tried first when it cannot hold the card. */
  readonly side: Exclude<Placement, 'center'>;
  readonly titleKey: string;
  readonly bodyKey: string;
  /** Two or three concrete, `tour.*`-namespaced points under the body. */
  readonly pointKeys: readonly string[];
}

/**
 * The order a first session meets them: the way in, then left to right and top
 * to bottom across the workspace — the branch, where the work is named; the
 * commit panel, where changes are staged; the diff, where they are read; the
 * graph, where they are remembered; the status bar, where the repository
 * reports itself; then the three deeper surfaces the first six only point at
 * (D246): the log filter bar, the commit list and the title bar's sync area.
 *
 * Appended, never inserted: `ai-git.tourStep` stores an index into this list,
 * so a step added in the middle would silently move every old position to a
 * different step. The original six keep their indices 0–5 for that reason.
 *
 * Copy lives in i18n (`locales/tour.ts`) and only the keys are here, because a
 * test reads this list and must not need a language.
 */
export const TOUR_STEPS: readonly TourStep[] = [
  {
    id: 'welcome',
    anchor: '.ag-welcome-hint',
    side: 'right',
    titleKey: 'tour.welcomeTitle',
    bodyKey: 'tour.welcomeBody',
    pointKeys: ['tour.welcomePointOpen', 'tour.welcomePointClone', 'tour.welcomePointReplay'],
  },
  {
    id: 'branch',
    anchor: '#ag-branch-button',
    side: 'bottom',
    titleKey: 'tour.branchTitle',
    bodyKey: 'tour.branchBody',
    pointKeys: ['tour.branchPointSwitch', 'tour.branchPointCreate', 'tour.branchPointUpstream'],
  },
  {
    id: 'commit',
    anchor: '.ag-commit-panel',
    side: 'right',
    titleKey: 'tour.commitTitle',
    bodyKey: 'tour.commitBody',
    pointKeys: ['tour.commitPointStage', 'tour.commitPointShortcut', 'tour.commitPointOptions'],
  },
  {
    id: 'diff',
    anchor: '.ag-diff-area',
    side: 'top',
    titleKey: 'tour.diffTitle',
    bodyKey: 'tour.diffBody',
    pointKeys: ['tour.diffPointView', 'tour.diffPointBlame', 'tour.diffPointConflict'],
  },
  {
    id: 'graph',
    anchor: '.ag-gitlog-tabs',
    side: 'bottom',
    titleKey: 'tour.graphTitle',
    bodyKey: 'tour.graphBody',
    pointKeys: ['tour.graphPointTabs', 'tour.graphPointStash', 'tour.graphPointWorktree'],
  },
  {
    id: 'status',
    anchor: '.ag-statusbar',
    side: 'top',
    titleKey: 'tour.statusTitle',
    bodyKey: 'tour.statusBody',
    pointKeys: ['tour.statusPointCrumbs', 'tour.statusPointMenu', 'tour.statusPointConflict'],
  },
  {
    id: 'logFilter',
    anchor: '.ag-log-toolbar',
    side: 'bottom',
    titleKey: 'tour.logFilterTitle',
    bodyKey: 'tour.logFilterBody',
    pointKeys: ['tour.logFilterPointSearch', 'tour.logFilterPointNarrow', 'tour.logFilterPointShow'],
  },
  {
    id: 'history',
    anchor: '.ag-log-scroll',
    side: 'top',
    titleKey: 'tour.historyTitle',
    bodyKey: 'tour.historyBody',
    pointKeys: ['tour.historyPointInspect', 'tour.historyPointRewrite', 'tour.historyPointGate'],
  },
  {
    id: 'sync',
    anchor: '.ag-titlebar-actions',
    side: 'bottom',
    titleKey: 'tour.syncTitle',
    bodyKey: 'tour.syncBody',
    pointKeys: ['tour.syncPointFetchUpdate', 'tour.syncPointPush', 'tour.syncPointKeys'],
  },
];

/**
 * Steps whose anchor is live, in declaration order. Pure so the two claims that
 * matter are testable without a DOM: a present step keeps its declared order, and
 * a window mounting none of the anchors yields an empty list — which the caller
 * reads as "nothing to show", never as a dialog pointing at empty space.
 */
export function visibleSteps(present: (selector: string) => boolean): TourStep[] {
  return TOUR_STEPS.filter((step) => present(step.anchor));
}

/** The card's own size, as the renderer measures it after paint. */
export interface CardSize {
  readonly width: number;
  readonly height: number;
}

export interface PlacedCard extends Box {
  readonly placement: Placement;
}

/**
 * Gap between the anchor's ring and the card, and the band the card keeps clear
 * of the window edge. Both are mirrored in tour.css, which draws the arrow that
 * spans the gap; the ring itself arrives as an argument because its width is a
 * token (`--ag-tour-ring`) and this module must not invent a second number for
 * something CSS already owns.
 */
export const CARD_GAP = 12;
export const CARD_MARGIN = 12;

const OPPOSITE: Record<Exclude<Placement, 'center'>, Exclude<Placement, 'center'>> = {
  top: 'bottom',
  bottom: 'top',
  left: 'right',
  right: 'left',
};

/** Preference, then its opposite, then the two remaining sides. */
function sideOrder(preferred: Exclude<Placement, 'center'>): Exclude<Placement, 'center'>[] {
  const rest = (Object.keys(OPPOSITE) as Exclude<Placement, 'center'>[]).filter(
    (side) => side !== preferred && side !== OPPOSITE[preferred],
  );
  return [preferred, OPPOSITE[preferred], ...rest];
}

function roomOn(side: Exclude<Placement, 'center'>, anchor: Box, viewport: { width: number; height: number }): number {
  if (side === 'top') return anchor.y;
  if (side === 'bottom') return viewport.height - (anchor.y + anchor.height);
  if (side === 'left') return anchor.x;
  return viewport.width - (anchor.x + anchor.width);
}

function needOn(side: Exclude<Placement, 'center'>, card: CardSize, ring: number): number {
  const extent = side === 'top' || side === 'bottom' ? card.height : card.width;
  return extent + ring + CARD_GAP + CARD_MARGIN;
}

function clamp(value: number, min: number, max: number): number {
  return max < min ? min : Math.min(Math.max(value, min), max);
}

/**
 * Where the card goes. The gap is measured from the ring rather than from the
 * element, because the spotlight draws its halo outside the anchor and a card
 * that ignores the halo reads as touching the thing it is explaining. A window
 * too small for any side centres the card: a tour nobody can read is worse than a
 * tour whose spotlight sits behind the card. Coordinates are clamped afterwards,
 * so a card never hangs off-screen even when the anchor itself has been scrolled
 * partly out of the window.
 */
export function placeCard(
  anchor: Box,
  card: CardSize,
  viewport: { width: number; height: number },
  preferred: Exclude<Placement, 'center'>,
  ring: number = 0,
): PlacedCard {
  const side = sideOrder(preferred).find(
    (candidate) => roomOn(candidate, anchor, viewport) >= needOn(candidate, card, ring),
  );

  if (!side) {
    return {
      x: clamp((viewport.width - card.width) / 2, CARD_MARGIN, viewport.width - card.width - CARD_MARGIN),
      y: clamp((viewport.height - card.height) / 2, CARD_MARGIN, viewport.height - card.height - CARD_MARGIN),
      width: card.width,
      height: card.height,
      placement: 'center',
    };
  }

  let x: number;
  let y: number;
  if (side === 'left' || side === 'right') {
    x = side === 'left'
      ? anchor.x - ring - CARD_GAP - card.width
      : anchor.x + anchor.width + ring + CARD_GAP;
    y = anchor.y + anchor.height / 2 - card.height / 2;
  } else {
    y = side === 'top'
      ? anchor.y - ring - CARD_GAP - card.height
      : anchor.y + anchor.height + ring + CARD_GAP;
    x = anchor.x + anchor.width / 2 - card.width / 2;
  }

  return {
    x: clamp(x, CARD_MARGIN, viewport.width - card.width - CARD_MARGIN),
    y: clamp(y, CARD_MARGIN, viewport.height - card.height - CARD_MARGIN),
    width: card.width,
    height: card.height,
    placement: side,
  };
}

