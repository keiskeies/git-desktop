import {
  COMMIT_ROW_HEIGHT,
  DOT_RADIUS,
  DOT_RADIUS_BASE,
  EDGE_W_CURVE,
  EDGE_W_THROUGH,
  LANE_GUTTER_W,
  laneColorVar,
  laneX,
  rowEdges,
  type RowLayout,
} from '../../lib/graph';

export interface CommitGraphProps {
  layout: RowLayout;
  current: boolean;
  rowHeight?: number;
  /**
   * Pane gutter width, from `gutterWidth(maxLaneCount(layouts))` in the pane. It is a prop
   * rather than something derived from `layout` because every row of one list has to draw
   * its lanes at the same x — a per-row width would shift the verticals between rows as
   * lanes open and close, which is the one thing DESIGN.md 5.5 forbids.
   */
  gutterW?: number;
}

export function CommitGraph({
  layout,
  current,
  rowHeight = COMMIT_ROW_HEIGHT,
  gutterW = LANE_GUTTER_W,
}: CommitGraphProps) {
  const edges = rowEdges(layout, rowHeight);
  const nodeX = laneX(layout.nodeLane);
  const nodeColor = laneColorVar(layout.nodeLane);
  return (
    <svg
      className="ag-commit-graph"
      width={gutterW}
      height={rowHeight}
      viewBox={`0 0 ${gutterW} ${rowHeight}`}
      aria-hidden="true"
    >
      {edges.map((edge, index) => (
        <path
          key={`${edge.kind}-${edge.lane}-${index}`}
          d={edge.path}
          fill="none"
          stroke={laneColorVar(edge.lane)}
          strokeWidth={edge.kind === 'through' ? EDGE_W_THROUGH : EDGE_W_CURVE}
          strokeLinecap="round"
        />
      ))}
      <circle cx={nodeX} cy={rowHeight / 2} r={current ? DOT_RADIUS : DOT_RADIUS_BASE} fill={nodeColor} />
    </svg>
  );
}
