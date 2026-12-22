/**
 * Shell-style command-line recall for the Git console input (DESIGN.md 2.12.7
 * 「Git 控制台」). Extracted from the dialog so the walk is unit-testable without
 * React — the same reason `consoleOutput.ts` exists.
 *
 * The walk has `history.length + 1` positions. Index `-1` (`DRAFT_INDEX`) is the
 * bottom: the line the user was typing. `0` is the newest run and larger indices
 * go back in time. ↑ moves toward the oldest run and stops there; ↓ moves toward
 * the draft and stops there, which is what makes ↓ a *cancel* — the escape hatch
 * that returns the half-typed command instead of walking it away. Everything else
 * in this file exists to keep those two invariants true.
 *
 * Parity note: this matches readline/zsh (`↑` older, `↓` newer, bottom = the line
 * you were on). Readline also drops any edit made *during* a walk when the next
 * history line is loaded; this walker does the same, because keeping the edit would
 * mean either committing an unrun command to history or resurrecting it on
 * `↓`, and both are worse than the shell behaviour users already expect.
 */

/** The draft position: the bottom of the walk, i.e. the user's own line. */
export const DRAFT_INDEX = -1;

/** A single keypress direction; spelled out because `-1`/`1` reads as an index delta. */
export type RecallStep = 'older' | 'newer';

export interface RecallState {
  /** Index into `recallSequence`, or `DRAFT_INDEX` while the draft shows. */
  readonly index: number;
  /** The line captured when the walk left the draft, restored by `newer`. */
  readonly draft: string;
}

/** Where every recall walk starts: no entry shown, nothing captured. */
export const INITIAL_RECALL: RecallState = { index: DRAFT_INDEX, draft: '' };

export interface RecallOutcome extends RecallState {
  /** The exact text the input must display after this step. */
  readonly command: string;
  /** False when the walk is already at its end, so the input must not be rewritten. */
  readonly moved: boolean;
}

/**
 * Collapse runs the user stepped through twice in a row out of the walk.
 *
 * `history` is newest-first, so adjacency here means "this run repeated the run
 * immediately before it". Leaving them in makes ↑ cost one keystroke per repeat —
 * five identical `git status --short` lines swallow five presses to reach anything
 * older — while the history dropdown still numbers every run (`#1…#n`), so nothing
 * is lost by skipping them here: the walk navigates, the list records. Only
 * *adjacent* duplicates collapse, which is what bash's `hist_ignore_dups` does;
 * a command re-used after intervening work is a different step in a thought
 * process and stays reachable.
 */
export function recallSequence(commands: readonly string[]): string[] {
  const out: string[] = [];
  for (const command of commands) {
    if (out[out.length - 1] !== command) out.push(command);
  }
  return out;
}

/**
 * Advance the walk one step.
 *
 * `typed` is the input's current text: it becomes the captured draft on the first
 * ↑ and the displayed line whenever the walk is already at the draft. A step that
 * cannot move (`older` at the oldest run, `newer` at the draft, or no history at
 * all) reports `moved: false` and returns the state untouched, so the caller never
 * overwrites a line the user is editing with a repeat of a neighbour.
 */
export function recallStep(
  state: RecallState,
  step: RecallStep,
  sequence: readonly string[],
  typed: string,
): RecallOutcome {
  if (sequence.length === 0) {
    return { ...state, command: typed, moved: false };
  }
  if (step === 'older') {
    // Leaving the draft: capture it first, or it is gone for good.
    if (state.index === DRAFT_INDEX) {
      return { index: 0, draft: typed, command: sequence[0], moved: true };
    }
    const oldest = sequence.length - 1;
    if (state.index >= oldest) {
      return { ...state, command: typed, moved: false };
    }
    const index = state.index + 1;
    return { index, draft: state.draft, command: sequence[index], moved: true };
  }
  if (state.index === DRAFT_INDEX) {
    return { ...state, command: typed, moved: false };
  }
  // The draft survives the round trip, so ↓ ↓ is idempotent at the bottom.
  if (state.index === 0) {
    return { index: DRAFT_INDEX, draft: state.draft, command: state.draft, moved: true };
  }
  const index = state.index - 1;
  return { index, draft: state.draft, command: sequence[index], moved: true };
}

/**
 * The walk's position after a run completes. The line stays in the input (the
 * console is a workbench, not a REPL prompt — re-running with one edit is the
 * common case), so the state must sit at the draft with that line as the draft:
 * the new run is now the newest sequence entry, and ↑ from here reproduces it.
 */
export function recallAfterRun(typed: string): RecallState {
  return { index: DRAFT_INDEX, draft: typed };
}
