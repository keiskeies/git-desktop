import type { DiffRow } from './diffLayout';
import type { StageDirection } from './stageScope';
import { isSelectableLine, lineKey } from './lineSelect';

/**
 * Pure helpers for the diff hover line-write floating button (「暂存这些行」 /
 * 「取消暂存这些行」, whichever direction the scope allows; DESIGN.md 2.9.1 行选择
 * 「悬停显示『暂存这些行』浮钮」, brief DD-3).
 *
 * The button is an accelerator, never a second staging implementation: its click
 * handler is DiffArea's existing `stageSelectedLines`, which parses the same
 * `selectedLines` keys and funnels into the single `stageLineRefs` core (same as
 * the toolbar button and the row menu). These functions only answer "may the
 * button show" and "where does it anchor", so the gating is unit-testable
 * without a DOM.
 */

export interface HoverStageGate {
  /** Line-write direction of the active tab's scope (`stageScope(kind).direction`). */
  direction: StageDirection | null;
  /** A write on this file is in flight (every write lane shares one flag). */
  writing: boolean;
  /** The diff is (re)fetching; rows and anchor may not exist any more. */
  loading: boolean;
  /** How many line keys are currently selected. */
  selectedCount: number;
  /** Pointer currently rests over a diff row (container-delegated signal). */
  pointerInRows: boolean;
}

/**
 * Show the button only when a line write is possible from here right now. A
 * commit- or stash-scope diff has no writable direction (`stageScope` gives it
 * `direction: null`; `stageLineRefs` rejects it the same way and the toolbar
 * labels the button with the reason). An empty selection keeps the button hidden
 * as well: hover-to-stage-a-single-line would need its own line-set
 * construction, and DD-3 §2 chose the conservative side (one selection-backed
 * entry point over two semantically different ones).
 */
export function hoverStageVisible(gate: HoverStageGate): boolean {
  return (
    gate.direction !== null &&
    !gate.writing &&
    !gate.loading &&
    gate.selectedCount > 0 &&
    gate.pointerInRows
  );
}

/**
 * Index of the LAST aligned row carrying a selected line — the button anchor
 * (DD-3 brief §2.3: 绝对定位到选中区末行). Selection keys share the
 * `${side}:${line}` shape documented on DiffViewProps.selectedLines. Only
 * selectable cells count, delegated to `lineSelect.isSelectableLine`: a second
 * copy of that rule here once risked the chip anchoring on cells the gutters
 * no longer offer after either side of the rule moved.
 */
export function lastSelectedRow(
  rows: readonly DiffRow[],
  selectedLines: ReadonlySet<string>,
): number | null {
  for (let index = rows.length - 1; index >= 0; index -= 1) {
    const row = rows[index];
    const left = row.left;
    if (left && isSelectableLine('left', left.status, left.line) && selectedLines.has(lineKey({ side: 'left', line: left.line as number }))) {
      return index;
    }
    const right = row.right;
    if (right && isSelectableLine('right', right.status, right.line) && selectedLines.has(lineKey({ side: 'right', line: right.line as number }))) {
      return index;
    }
  }
  return null;
}

/**
 * Wrapper-relative top of the anchor row, or null when the row is not fully
 * inside the wrapper. DD-3 brief: 测不到就不显示 — a button hanging off the top
 * or overhanging the diff area onto the status bar is a wrong button, so an
 * out-of-view anchor hides it instead of being clamped. NaN heights (a detached
 * or zero-box element measure) fall into the same null branch.
 */
export function anchorTopInView(rowTop: number, rowHeight: number, contentHeight: number): number | null {
  if (!(rowTop >= 0) || !(rowTop + rowHeight <= contentHeight)) return null;
  return rowTop;
}
