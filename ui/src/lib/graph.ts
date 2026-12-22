/**
 * Commit-graph lane layout: before/after lane state, consumed lanes, node lane and
 * parent lanes. Rendering turns the layout into per-row SVG paths (vertical
 * pass-through, merge elbows into the dot, fork curves to parent lanes).
 *
 * This module is the implementation, not a port: DESIGN.md 4.8 assigns 「泳道算法」
 * to the Canvas/SVG component, and a Rust twin written as M3 Step 16 groundwork
 * (`domain/graph.rs`) had no consumer anywhere in the workspace and was removed rather
 * than kept as a second truth whose parity nothing checked.
 */

/**
 * Lane palette size = the `--ag-graph-lane-0..5` tokens (DESIGN.md 5.9 defines exactly
 * six). Colours rotate: `laneColorVar` maps lane 6 back onto lane 0, which is what
 * DESIGN.md 5.5 「按 `graph-lane-0..5` 轮换配色」 asks for — the palette is six *colours*,
 * not six lanes. Two adjacent same-colour lanes stay distinguishable because they sit
 * 16px apart and a line is 2–2.4px, so the rotation costs readability nothing.
 */
export const LANE_COLORS = 6;
/**
 * Lane state length: how many concurrently open branches the layout can track.
 *
 * Measured, not guessed — `MAX_LANES` used to be the palette size (6), so a 7th
 * concurrent branch overwrote lane 5 and that branch's verticals vanished from the
 * graph (`.tmp/lane-demand-probe.mjs` reproduces the measurement: `git log
 * --pretty=%H%x1f%P` fed through the same row algorithm with a growable state):
 *
 * | history            | scope            | p50 | p99 | max |
 * |--------------------|------------------|-----|-----|-----|
 * | vite               | `main` (10k)     | 0   | 8   | 8   |
 * | next.js            | `--all` (54k)    | 6   | 7   | 9   |
 * | core               | `main` (7k)      | 0   | 2   | 3   |
 * | deno               | `main` (17k)     | 0   | 0   | 2   |
 *
 * Nine is the worst single-view number measured on a real project, and the log view is
 * bounded to one head plus the refs the user selects — `--all` is never added
 * (`core/src/adapters/cli.rs:2609` records why). A multi-head walk (gitgitgadget walks
 * `--branches --remotes --tags`) is a different shape again: kubernetes reaches 288
 * concurrent lanes there, which no gutter can hold, so that shape needs a different
 * answer (cap the ref set) rather than a bigger constant.
 *
 * 12 = the smallest multiple of [`LANE_COLORS`] that is ≥ 9, so the worst repository
 * measured never shares a colour with lane 0 — the palette rotates, and a wrap at lane 9
 * would draw the ninth branch in the current branch's colour.
 *
 * It is also affordable at the design's smallest window, and D228 re-measured what the
 * widened pitch costs instead of re-asserting the old arithmetic. At [`MAX_LANES`] the
 * gutter is [`gutterWidth`](12) = 190px since D232 hugs the lanes; a palette-full pane —
 * the p99 of every measured repository — needs 94px of it. The row’s other costs at
 * DESIGN.md 5.2’s 1100px minimum window (478px left after the 260/340 side columns,
 * their two 6px splitters and one 10px scrollbar) are the message track’s floor
 * `--ag-log-msg-min-w` (120) + the date's fixed `--ag-log-col-w` (120) + the author's
 * nominal `--ag-log-author-w` (88) + 3×`--ag-space-1` gaps (12) + the row’s own 4+12px
 * padding = 356. 94 + 356 = 450 ≤ 478, 28px spare, so a palette-full pane never clips
 * the graph — and a narrower history only shrinks the gutter.
 * Past the palette each lane costs [`LANE_SLOT_W`] and the author track — the one track
 * declared `minmax(0, …)` in `lib/logColumns.ts` — absorbs the difference. Fixed costs
 * other than the two variable columns are 268 (message floor 120 + date 120 + gaps 12 +
 * padding 16), leaving 210 for gutter + author: 84px of author at 8 lanes (gutter 126,
 * above the measured p99), 68 at 9, and 20 at [`MAX_LANES`] (gutter 190): a narrower
 * name, never a negative one, and never a clipped graph. Affordability
 * is not what sets this cap either — the cap is the measurement and the colour rotation,
 * and nothing else.
 *
 * Above the cap the row records `saturated` and folds the extra parents into the node
 * lane — a visibly merged fan beats a silently dropped branch, which is what 6 did.
 */
export const MAX_LANES = 12;
/**
 * 泳道列兜底宽 = 90px (DESIGN.md 5.2 / 提交行解剖; token `--ag-lane-gutter-w`).
 * Since D232 a *fallback*, not the drawn width: the column hugs the lanes a history
 * actually opens ([`gutterWidth`]), and this number only surfaces where no measurement
 * exists yet — the CSS `var(--ag-graph-gutter-w, var(--ag-lane-gutter-w))` fallback and
 * [`CommitGraph`'s] default prop. Six lanes need 94, so the fallback is never wider
 * than what the lanes reserve and cannot push the message mid-row.
 */
export const LANE_GUTTER_W = 90;
/** 提交行高 = 26px (DESIGN.md 5.2「提交行」/ 提交行解剖; token `--ag-commit-row-h`, D240 从 30 收紧). Single source for the row height on the TS side; graph.test pins it to the token. */
export const COMMIT_ROW_HEIGHT = 26;
/**
 * Lane-slot pitch. laneX() = 5px inset + lane·16. D228 widened it 9 → 16 on the
 * reference screenshot (lane centres measured a constant 37.2px apart at 175% DPI =
 * 21.3 CSS px of pitch; 16 is what survives the 12-lane budget above, a rounded-down
 * honest fit rather than the hoped-for 21 — at 21 the worst pane would leave the author
 * column negative, at 16 it floors at 20px and the graph still never clips).
 * The fit bound reads off the hugging gutter (D232) rather than off a fixed 90px
 * column: the widest dot of the widest pane ends at laneX(11) + DOT_RADIUS = 185px,
 * inside the 190px [`gutterWidth`](12) reserves for it — 16 is what the 12-lane budget
 * above affords (the author track floors at 20px there), where 21 would leave it
 * nothing: a rounded-down honest fit, not a hoped-for one. That bound only holds
 * because [`DOT_RADIUS`] is the *drawn* outer radius — the renderer paints every dot at
 * exactly these constants and has no marker radius of its own — so nothing a row paints
 * can escape the box the layout measured. The gutter grows with the history
 * ([`gutterWidth`], DESIGN.md 5.2 「每多一条活动泳道加宽」) instead of the pitch
 * shrinking. Fixed pitch, not divided by live lane count, so verticals never shift as
 * lanes open/close (DESIGN.md 5.5).
 */
export const LANE_SLOT_W = 16;
/**
 * Outer radius of every dot the graph paints, and the radius [`laneX`]/[`gutterWidth`]
 * reserve for it: the current-branch dot is drawn at exactly this size, so the fit bound
 * above is a fact about the pixels actually painted rather than a claim about a number
 * the renderer ignored. 2×4 = 8 < [`LANE_SLOT_W`] = 16, leaving 8px of clearance,
 * so dots on adjacent lanes never touch.
 *
 * (The renderer used to draw the current-branch node at r=3.4 with a 1.4 stroke — outer
 * 4.1 — wider than the reserved radius of its day, i.e. the widest lane’s node was
 * clipped by the column edge. Emphasis now stays inside the reservation instead of
 * escaping it: see [`DOT_RADIUS_BASE`]. D218 grew the reservation past that old outer
 * size honestly — the column grew with it, which is what 「每多一条活动泳道加宽」 is for.)
 */
export const DOT_RADIUS = 4;
/**
 * Stroke weight of a pass-through vertical: the densest element in the column — one per
 * open lane, on a [`LANE_SLOT_W`] pitch — so at 2 the gap between two neighbouring
 * verticals stays 16 − 2 = 14px.
 */
export const EDGE_W_THROUGH = 2;
/**
 * Stroke weight of a merge elbow or fork curve: heavier than [`EDGE_W_THROUGH`] because a
 * curve crosses lanes and has to read as a connection at a glance, and still light enough
 * that two of them on adjacent lanes leave 16 − 2.4 = 13.6px of gutter.
 */
export const EDGE_W_CURVE = 2.4;
/**
 * Radius of an ordinary commit dot: the reserved disc one stroke-weight smaller
 * (4 − 2/2 = 3), so the step from "somebody else’s line" to "the line you are on"
 * is exactly one hairline — the app’s smallest deliberate visual step, and the same
 * step [`EDGE_W_THROUGH`] takes from [`EDGE_W_CURVE`].
 *
 * Emphasis cannot be a ring drawn *around* the dot, which is what this renderer used to do:
 * anything annular around the reserved disc escapes it by definition, and the ring is what
 * clipped. Nor is it worth threading a ring *inside* the disc — at 8px outer, a 1px
 * stroke would leave a solid core smaller than an ordinary dot, inverting the hierarchy
 * the marker exists to state.
 *
 * A ring is also not needed for the job one usually does here, cutting crossing lines away
 * from a dot: [`rowEdges`] ends every edge *at* the node, and the dot is painted after the
 * paths, so no line ever passes behind a dot it does not terminate at.
 */
export const DOT_RADIUS_BASE = DOT_RADIUS - EDGE_W_THROUGH / 2;

export type LaneState = (string | null)[];

export interface RowLayout {
  before: LaneState;
  after: LaneState;
  nodeLane: number;
  consumed: number[];
  parentLanes: number[];
  parents: string[];
  /**
   * More concurrent branches reached this row than [`MAX_LANES`] can track: the parents
   * past the cap share the node lane instead of being written over another lane's
   * occupant. The renderer uses it for the honesty affordance (see `rowEdges`); a row
   * that does not saturate never sets it.
   */
  saturated: boolean;
  /**
   * Bitmask of the lanes this row leaves under a merge's second-parent edge — the
   * open merge spans (D226). A bit is set when a row fans a parent onto a lane other
   * than its node lane, and cleared when that lane empties (the merged branch has
   * been drawn down to where it rejoins). It rides the row beside `after` because
   * the fold continues from cached rows: an incremental advance resumes the spans
   * from this field exactly as it resumes lanes from `after`. D226 introduced it as
   * the source of the message staircase; D235 retired that consumer, and the field
   * stays because the incremental fold chains it beside `after` — replaying from a
   * cached row must resume the same state whether or not anything still reads it.
   */
  mergeArcs: number;
}

function normalize(state: LaneState | undefined): LaneState {
  const out: LaneState = [];
  for (let lane = 0; lane < MAX_LANES; lane += 1) out.push(state?.[lane] ?? null);
  return out;
}

function firstFree(state: LaneState, skip?: number): number | null {
  for (let lane = 0; lane < MAX_LANES; lane += 1) {
    if (lane !== skip && state[lane] === null) return lane;
  }
  return null;
}

/**
 * Advance the lane state by one commit row.
 *
 * The invariant this function exists to keep is stated by the row test as
 * `no_open_branch_is_ever_evicted`: a lane is written only when it is empty or already
 * holds that same id. Every fallback below therefore costs *this row* an edge and never
 * costs a branch that was already drawn. That is the whole reason the overflow path folds
 * instead of writing into a busy lane: evicting an open lane makes a line vanish from the
 * graph, and a vanished line is a wrong answer about other people's work, not a cosmetic
 * defect.
 */
export function layoutRow(
  beforeInput: LaneState,
  id: string,
  parents: string[],
  prevMergeArcs = 0,
): RowLayout {
  const before = normalize(beforeInput);
  const state = normalize(beforeInput);
  const consumed: number[] = [];
  state.forEach((slot, lane) => {
    if (slot === id) consumed.push(lane);
  });

  const nodeLane = consumed[0] ?? firstFree(state) ?? MAX_LANES - 1;
  for (const lane of consumed) state[lane] = null;
  // True when the node owns its lane — it either consumed its own edge or took an empty
  // slot. When it is false the row is untracked (nothing awaited it and every lane is
  // busy), and the borrowed lane is used for drawing only, never written through.
  const ownsNodeLane = state[nodeLane] === null;
  let saturated = !ownsNodeLane;

  const parentLanes: number[] = [];
  parents.forEach((parent, index) => {
    let lane = nodeLane;
    if (index > 0) {
      const existing = state.findIndex((slot) => slot === parent);
      if (existing >= 0) {
        lane = existing;
      } else {
        const free = firstFree(state, nodeLane);
        if (free !== null) {
          lane = free;
        } else {
          // No slot for this parent. The edge is still drawn — a parent that silently
          // disappears from the row is worse than a parent drawn on the wrong lane,
          // because the wrong lane is at least *this commit's* fan — but the state is
          // only written where that write cannot overwrite somebody else.
          saturated = true;
        }
      }
    }
    const target = state[lane];
    if (target === null || target === parent) state[lane] = parent;
    else if (lane === nodeLane && !ownsNodeLane) saturated = true;
    parentLanes.push(lane);
  });

  // Open merge spans, as a bitmask (D226). A parent parked on a lane other than the
  // node lane is a branch whose edge reaches down to where it merges — the span of
  // that merge starts here. A side lane this row empties without re-parking ends its
  // span: the merged branch has been drawn down to its rejoin. Lane 0 is excluded on
  // both ends — the trunk is the ground the history stands on, never one of its
  // spans. Every lane is ≤ MAX_LANES, so one 32-bit word holds the whole state and
  // it chains exactly like `after` does.
  let mergeArcs = prevMergeArcs;
  for (let lane = 1; lane < MAX_LANES; lane += 1) {
    if (before[lane] !== null && state[lane] === null) mergeArcs &= ~(1 << lane);
  }
  for (let index = 1; index < parentLanes.length; index += 1) {
    const lane = parentLanes[index];
    if (lane !== nodeLane) mergeArcs |= 1 << lane;
  }

  return {
    before,
    after: state,
    nodeLane,
    consumed,
    parentLanes,
    parents,
    saturated,
    mergeArcs,
  };
}

export function laneX(lane: number): number {
  return 5 + lane * LANE_SLOT_W;
}

/**
 * How far left a row's message may reach past its column's start — D235.
 *
 * D226 indented the message by merge-block nesting, a staircase of text. The
 * reference does not draw a staircase: measured row by row against its dense
 * merge history, each row's message begins at that row's own graph edge — the
 * trunk row starts at the trunk's right, a row drawing seven lanes starts at the
 * seventh lane, a converging row starts where its last ink stops. One fixed x for
 * the whole column (D175), then one staircase depth (D226), both approximated
 * the same fact: the text follows the ink.
 *
 * So the indent is derived from the row's ink, not from a depth: the gutter is
 * sized by [`gutterWidth`] for the pane's widest row, this row's ink ends at
 * `laneX(laneCount(row) − 1) + DOT_RADIUS`, and the message steps left by exactly
 * the lanes it does not draw. `0` when the row is the widest one; otherwise
 * negative, and it never reaches closer to the row's own ink than the 5px the
 * gutter mirrors on its right edge — the message cannot touch a vertical that
 * belongs to a deeper row. Everything derives from [`laneX`] and [`laneCount`]:
 * widening the pitch moves the text with the lanes for free, and no second
 * constant can drift away from the graph it hugs.
 *
 * The identity that keeps the model honest: a pane whose gutter is sized to this
 * row's own width gets `0` — the row hugs its own edge by construction — and
 * `messageIndent(row, gutterWidth(laneCount(row))) === 0` for every row.
 */
export function messageIndent(layout: RowLayout | undefined, gutterW: number): number {
  if (!layout) return 0;
  // Right edge of the widest ink this row actually paints.
  const inkRight = laneX(laneCount(layout) - 1) + DOT_RADIUS;
  // The message column starts where the widest row's ink ends + 5 (gutterWidth's
  // mirrored inset); stepping left by the lanes this row does not draw lands on its
  // own edge, and the min() keeps that same 5px of air when the row IS the widest.
  return Math.min(0, inkRight + 5 - gutterW);
}

/**
 * Gutter width for a pane whose busiest row uses `laneCount` lanes — it hugs the lanes.
 *
 * Until D232 this clamped *up* from the 90px token, so every history at or below the
 * palette (measured p50 across four real repositories: 0–6 concurrent lanes) paid a flat
 * 90px column while its trunk dot sat at x = 9: the SVG fills the column, so the
 * message started ~81px away from the line its row belongs to. DESIGN.md 5.2 asks for
 * 「每多一条活动泳道加宽」; nothing in it asks lanes that are not there to cost room.
 * The width is now the lanes plus their own margins — the 5px that insets lane 0
 * ([`laneX`]), [`LANE_SLOT_W`] per further lane, the widest dot’s radius, and a right
 * margin mirroring the left inset so the column ends symmetrically around its dots:
 *
 * | lanes | width |
 * |-------|-------|
 * | 1     | 14 (an empty pane still reserves one lane — [`maxLaneCount`] of no rows is 1) |
 * | 6     | 94  |
 * | 7     | 110 |
 * | 9     | 142 |
 * | 12    | 190 (worst case at [`MAX_LANES`]) |
 *
 * The clamp at [`MAX_LANES`] stays — the layout cannot track lanes past the capacity,
 * so the gutter stops growing there too. The column can now also be *narrower* than the
 * token; it is still pane-level (`gutterWidth(maxLaneCount(…))` over the full loaded
 * list), never row-level, so verticals never shift between rows while scrolling (5.5).
 */
export function gutterWidth(laneCount: number): number {
  const lanes = Math.min(MAX_LANES, Math.max(1, laneCount));
  // +5 mirrors laneX's 5px left inset: the dots sit centred in the column they paid for.
  return laneX(lanes - 1) + DOT_RADIUS + 5;
}

/** Highest lane index actually used by a row, for [`gutterWidth`]. */
export function laneCount(layout: RowLayout): number {
  let max = layout.nodeLane + 1;
  for (const lane of layout.parentLanes) max = Math.max(max, lane + 1);
  for (let lane = MAX_LANES - 1; lane >= 0; lane -= 1) {
    if (layout.before[lane] !== null || layout.after[lane] !== null) {
      return Math.max(max, lane + 1);
    }
  }
  return max;
}

export function nodeY(rowHeight = COMMIT_ROW_HEIGHT): number {
  return rowHeight / 2;
}

export interface GraphEdge {
  /** SVG path in a `gutterWidth(...) x rowHeight` viewBox (x from [`laneX`]). */
  path: string;
  lane: number;
  kind: 'through' | 'merge' | 'fork' | 'trunk';
}

/** Builds all edges of one commit row. */
export function rowEdges(layout: RowLayout, rowHeight = COMMIT_ROW_HEIGHT): GraphEdge[] {
  const edges: GraphEdge[] = [];
  const cy = rowHeight / 2;
  const nodeX = laneX(layout.nodeLane);

  layout.before.forEach((slot, lane) => {
    if (slot === null) return;
    const x = laneX(lane);
    if (layout.consumed.includes(lane)) {
      if (lane === layout.nodeLane) {
        edges.push({ path: `M ${x} 0 L ${x} ${cy}`, lane, kind: 'trunk' });
      } else {
        edges.push({
          path: `M ${x} 0 C ${x} ${cy * 0.55} ${nodeX} ${cy * 0.55} ${nodeX} ${cy}`,
          lane,
          kind: 'merge',
        });
      }
      return;
    }
    if (layout.after[lane] === slot) {
      edges.push({ path: `M ${x} 0 L ${x} ${rowHeight}`, lane, kind: 'through' });
    }
  });

  layout.parentLanes.forEach((lane) => {
    const x = laneX(lane);
    if (lane === layout.nodeLane) {
      edges.push({ path: `M ${x} ${cy} L ${x} ${rowHeight}`, lane, kind: 'trunk' });
    } else {
      edges.push({
        path: `M ${nodeX} ${cy} C ${nodeX} ${cy + (rowHeight - cy) * 0.45} ${x} ${cy + (rowHeight - cy) * 0.45} ${x} ${rowHeight}`,
        lane,
        kind: 'fork',
      });
    }
  });

  return edges;
}

/**
 * Lane capacity for a whole pane, for [`gutterWidth`]. Every row of one list must draw
 * its lanes at the same x, so the width is a pane-level constant — derived from the
 * busiest row, not from each row itself.
 */
export function maxLaneCount(layouts: ReadonlyArray<RowLayout>): number {
  let max = 1;
  for (const layout of layouts) max = Math.max(max, laneCount(layout));
  return max;
}

export function layoutCommits(commits: ReadonlyArray<{ id: string; parents: string[] }>): RowLayout[] {
  let state: LaneState = new Array<string | null>(MAX_LANES).fill(null);
  // Open merge spans chain down the fold exactly like the lane state does (D226).
  let mergeArcs = 0;
  const layouts: RowLayout[] = [];
  for (const commit of commits) {
    const layout = layoutRow(state, commit.id, commit.parents, mergeArcs);
    state = layout.after;
    mergeArcs = layout.mergeArcs;
    layouts.push(layout);
  }
  return layouts;
}

/** The only facts about a commit the fold consumes. */
export interface GraphCommit {
  id: string;
  parents: string[];
}

/**
 * A whole loaded history as one fold, plus what it takes to extend it by a page
 * without recomputing the rows it already has — DESIGN.md 4.5
 * 「提交时间线分页：每次 1000 条，滚动续载；泳道计算增量追加，不重算全图」.
 *
 * The two aggregates are exact companions of [`maxLaneCount`] and
 * [`RowLayout.saturated`], not approximations over the newest rows: `maxLaneCount`
 * equals `maxLaneCount(layouts)` and `saturated` equals
 * `layouts.some((row) => row.saturated)`. They ride along because neither can be
 * derived from a freshly appended page — the gutter follows the highest lane any
 * row uses and the honesty flag must outlive the saturated row's page, while the
 * widest or saturating row can sit anywhere in the cached history.
 */
export interface GraphLayout {
  /**
   * The commits `layouts` were folded from, kept by reference so the next advance
   * can re-verify the prefix against real content. This pins the store's own array,
   * not a copy of it — the fold retains one extra reference over data the pane
   * already holds, same rule the layouts themselves follow.
   */
  readonly commits: ReadonlyArray<GraphCommit>;
  readonly layouts: readonly RowLayout[];
  readonly maxLaneCount: number;
  readonly saturated: boolean;
}

/**
 * The fold of an empty pane. `maxLaneCount` is 1 because that is what
 * [`maxLaneCount`] answers for 「no rows」 — an empty pane still reserves one lane —
 * so a fold advanced from here and a pane showing nothing both draw the documented
 * default gutter.
 */
export const EMPTY_GRAPH_LAYOUT: GraphLayout = {
  commits: [],
  layouts: [],
  maxLaneCount: 1,
  saturated: false,
};

function sameCommit(a: GraphCommit, b: GraphCommit): boolean {
  if (a.id !== b.id || a.parents.length !== b.parents.length) return false;
  for (let i = 0; i < a.parents.length; i += 1) {
    if (a.parents[i] !== b.parents[i]) return false;
  }
  return true;
}

/**
 * Advance the fold to `commits`, recomputing nothing that provably did not change —
 * DESIGN.md 4.5 「提交时间线分页：每次 1000 条，滚动续载；泳道计算增量追加，不重算全图」.
 *
 * The fold's structure is what makes the append cheap — each row's `before` is the
 * previous row's `after`, so a longer list continues from the last cached `after` —
 * and also what makes a trusting cache wrong. Array identity proves nothing: the log
 * store (`store/logStore.ts`) rebuilds and re-sorts the row array on every fetch
 * gesture, and a continuation page that re-emits loaded commits hands back fresh DTO
 * objects with unchanged content. Length proves nothing either: a refresh that lands
 * commits at the head keeps every old row but shifts all of them. So the append point
 * is found by walking both lists and comparing `(id, parents)` content, and the fold
 * replays from the first divergence. Scroll continuation — the case the spec names —
 * then costs exactly `commits.length - cached.length` row computations; a head shift
 * diverges at row 0, where the fold starts, and the honest outcome is the full replay
 * [`layoutCommits`] performed anyway. Reused rows are returned as the same objects, so
 * downstream row-level memoization keeps working.
 */
export function advanceGraphLayout(previous: GraphLayout, commits: ReadonlyArray<GraphCommit>): GraphLayout {
  // The array object the fold already pinned, unchanged: nothing can have appended
  // to it. This short-circuit trusts the same thing React's own render loop trusts
  // about store state — `store/logStore.ts` replaces `commits` on every change
  // (`mergeCommits` returns a fresh array), it never mutates one in place — and it
  // exists so a re-render that changed no rows (menu open, hover, filter typing)
  // costs nothing, which is what `useMemo(commits)` cost before. Every *replaced*
  // array runs the full content verification below; identity never decides whether
  // the cached rows are reused, only whether there is anything to verify.
  if (commits === previous.commits) return previous;
  let split = 0;
  while (
    split < previous.commits.length &&
    split < commits.length &&
    sameCommit(previous.commits[split], commits[split])
  ) {
    split += 1;
  }
  if (split === previous.commits.length && commits.length === split) {
    // Content-verified re-delivery: the store rebuilt the array but no row changed,
    // so rows and aggregates carry over untouched — the `layouts` array stays the
    // same object, which is what keeps downstream row-level memoization alive. Only
    // the commit reference swaps, so the fold pins the array the pane holds now
    // rather than the generation it first saw.
    return { ...previous, commits };
  }
  // The prefix above the divergence is content-verified, and [`layoutRow`] is pure,
  // so its rows carry over as the very objects the pane already rendered.
  const layouts = previous.layouts.slice(0, split);
  // Past that point the pane's aggregates must be rebuilt from the reused rows before
  // new ones join them: `previous.maxLaneCount`/`previous.saturated` covered rows the
  // divergence invalidated, and the tail alone cannot say where the widest row was.
  const append = split === previous.commits.length;
  let maxLaneCount = append ? previous.maxLaneCount : 1;
  let saturated = append ? previous.saturated : false;
  if (!append) {
    for (const row of layouts) {
      maxLaneCount = Math.max(maxLaneCount, laneCount(row));
      saturated = saturated || row.saturated;
    }
  }
  let state: LaneState = split === 0 ? new Array<string | null>(MAX_LANES).fill(null) : previous.layouts[split - 1].after;
  // The message staircase resumes where the reused rows stopped, by the same
  // read-the-previous-row rule as the lanes: `mergeArcs` is part of each cached row.
  let mergeArcs = split === 0 ? 0 : previous.layouts[split - 1].mergeArcs;
  for (let i = split; i < commits.length; i += 1) {
    const row = layoutRow(state, commits[i].id, commits[i].parents, mergeArcs);
    state = row.after;
    mergeArcs = row.mergeArcs;
    maxLaneCount = Math.max(maxLaneCount, laneCount(row));
    saturated = saturated || row.saturated;
    layouts.push(row);
  }
  return { commits, layouts, maxLaneCount, saturated };
}

export function laneColorVar(lane: number): string {
  return `var(--ag-graph-lane-${lane % LANE_COLORS})`;
}
