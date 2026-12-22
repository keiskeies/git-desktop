import { shortHash } from '../../lib/format';

/**
 * The user's final answer for a whole merge series, in exactly the three shapes the
 * cherry-pick flow can end in (the revert flow embeds its choice in the scope dialog, so
 * its answer is the `RevertScope`'s mainline field rather than a separate answer object):
 * - `cancelled` — the dialog was dismissed. The series never happens; zero commands.
 * - `no-choice` — the selection contained no merge, so no dialog was opened and the
 *   existing no-mainline dispatch proceeds.
 * - `chosen` — the dialog was confirmed with a specific 1-based parent.
 */
export type CherryPickAnswer =
  | { readonly status: 'cancelled' }
  | { readonly status: 'no-choice' }
  | { readonly status: 'chosen'; readonly mainline: number };

/**
 * The two `RepoCommand` arms that git gives a `-m` to, and therefore the two verbs this
 * module can build commands for. The pair is exhaustive because it is exactly the pair the
 * engine routes through `domain::merge_pick` (`Plan::decide` is called from both
 * `revert_commit` and `cherry_pick`), and the refusal set is shared verbatim — which is why
 * one plan builder and one command builder serve both instead of a second copy per verb.
 */
export type MainlineVerb = 'cherryPick' | 'revert';

/** A commit shape narrowed to exactly what the mainline plan reads. Deliberately structural: the caller can hand over a full `CommitDto` from the log store or a bare fixture in a test, and the plan never silently grows a dependency on log fields it does not need. */
export interface PlanCommit {
  readonly id: string;
  readonly parents: readonly string[];
}

/** One parent row inside the dialog. `index` is the 1-based parent position the wire's `mainline` field expects (`Mainline::new` counts parents from 1 and refuses 0), `id` is the parent's commit id, `label` is what the dialog shows when no subject is known, and `isFirst` marks position 0 — the position the dialog preselects. The row carries NO English text: the translated "Parent {{index}}" prefix is the dialog's job. This builder is the ONLY implementation of the row rule: the engine dropped its dead `parent_options` twin on 2026-12-13 (see `core/src/domain/merge_pick.rs` module header) because dialog text must live where the i18n gate can see it, and the wire already carries one id per row (`CommitDto.parents`). */
export interface MainlineParentRow {
  readonly index: number;
  readonly id: string;
  readonly label: string;
  readonly isFirst: boolean;
}

/** One selected merge as the dialog lists it: one line per merge so the user sees every commit the choice applies to. */
export interface MainlineMergeRow {
  readonly id: string;
  readonly subject: string;
  readonly parents: readonly MainlineParentRow[];
}

/**
 * The result of looking at a cherry-pick selection BEFORE dispatching it. The whole point of D87 is that the refusal for a merge without a mainline is knowable client-side (`parents.length > 1`), so the UI asks first instead of eating the engine error.
 *
 * `runs` preserves the user's oldest→newest selection order as maximal merge/non-merge runs. A single batch cannot mix the two when a choice exists: the engine refuses a NON-merge carrying a mainline (`merge_pick.not_a_merge`) exactly as stubbornly as it refuses a merge without one (`merge_pick.needs_choice`), so each run dispatches as its own `cherryPick` — merge runs carrying the chosen mainline, non-merge runs omitting the key. An all-merge or all-non-merge selection therefore still dispatches exactly ONE command.
 */
export type MainlinePlan =
  | { readonly needsDialog: false; readonly runs: readonly MainlineRun[] }
  | {
      readonly needsDialog: true;
      /** The smallest parent count among the selected merges: every merge must accept the same `mainline`, so an index above this count would blow up the shallowest merge mid-series. */
      readonly maxSelectable: number;
      readonly merges: readonly MainlineMergeRow[];
      readonly runs: readonly MainlineRun[];
    };

/** A maximal same-kind run: either all merges (carries the user's choice) or all non-merges (the `mainline` key is absent, never null — serde skips it on the wire). */
export interface MainlineRun {
  readonly ids: readonly string[];
  readonly isMergeRun: boolean;
}

/**
 * A ready-to-dispatch merge-capable payload for either verb. Structurally assignable to the
 * engine binding's `cherryPick` / `revert` wire variant (types.ts).
 *
 * Shaped by two hard constraints rather than by taste. The `paths` field is what makes the
 * revert arm assignable to `Extract<RepoCommand, { type: 'revert' }>`: TypeScript checks
 * assignability structurally, and a missing required field is exactly the hole that lets a
 * hand-written object silently drift from the wire contract — the field's own type
 * (`paths?: string[]`) stays optional, so an absent key here is still a legal revert command
 * and no `as` cast is needed at either call site. The two fields are mutually exclusive by
 * engine rule (`revert.mainline_with_paths` refuses `mainline` + `paths` together), so no
 * builder here ever fills both, and the cherry-pick arm simply never sees `paths`.
 * Fields are mutable because `api.dispatch` takes the union's mutable arrays, and `mainline`
 * is a plain number only when a merge run carries the user's choice.
 */
export interface MainlineCommand {
  type: MainlineVerb;
  repoId: string;
  ids: string[];
  noCommit: boolean;
  mainline?: number;
  paths?: string[];
}

/** A selected merge commit: two parents is the ordinary merge, more than two is an octopus — both need the user's choice, neither is special-cased. */
export function isMergeCommit(commit: PlanCommit): boolean {
  return commit.parents.length > 1;
}

/**
 * The parent the dialogs preselect. Parent 1 is git's conventional "the branch the merge was
 * made into" (DESIGN D87), so it is the most common answer for both verbs and gets the
 * default — but no copy may call it THE correct one: the user is choosing a side, and the
 * note beside the radio is required to say so. Shared constant because cherry-pick and revert
 * preselect the same side, and two literals would be two things to change if git's
 * convention ever stopped being the common answer.
 */
export const PRESELECTED_MAINLINE = 1;

/**
 * The single decision the dialog exists for: is a mainline choice required? One merge anywhere in the selection is enough — the engine would refuse it, and the dialog is asked once per series, not once per commit.
 */
export function needsMainlineChoice(commits: readonly PlanCommit[]): boolean {
  return commits.some(isMergeCommit);
}

/**
 * Build the dialog rows for one merge from the subjects the caller already knows (the loaded log). `subjectOf` returning undefined, '' or a whitespace-only string falls back to the parent's short id, so the dialog never renders a blank row and never invents a subject. This is the rule's single home — the engine's dead twin (`parent_options`) was deleted 2026-12-13 — and the fallback reuses `shortHash` itself rather than a second hand-copied slice length.
 */
export function parentRowsOf(
  merge: PlanCommit,
  subjectOf: (id: string) => string | undefined,
): MainlineParentRow[] {
  return merge.parents.map((parentId, position) => ({
    // 1-based: `Mainline::new` refuses index 0 and counts parents from 1, so the row index is exactly what the wire expects.
    index: position + 1,
    id: parentId,
    label: subjectLabel(parentId, subjectOf),
    isFirst: position === 0,
  }));
}

/** Subject-or-short-id rule shared by parent rows and the merge row: undefined, '' and whitespace-only subjects all degrade to the short id, so no row is ever blank. `parentRowsOf` and the merge line both route through here — one rule, one implementation. */
function subjectLabel(id: string, subjectOf: (id: string) => string | undefined): string {
  const trimmed = subjectOf(id)?.trim() ?? '';
  return trimmed === '' ? shortHash(id) : trimmed;
}

/**
 * Everything the parent choice needs, computed from the selection alone. Returned by both
 * flows (cherry-pick plan and revert scope) because the three facts are the same
 * computation regardless of verb: which commits are merges, the shallowest parent count, and
 * the run split. Kept as one function rather than three so the min-parent rule below exists
 * in exactly one place — a second copy in the revert scope would be free to drift, and the
 * drift would be an engine refusal (`merge_pick.mainline_out_of_range`) rather than a
 * compile error.
 */
export interface MainlineFacts {
  /** The highest parent index legal for EVERY selected merge (the smallest parent count), or `null` when no merge is selected. `null` rather than `Infinity`/`0` because both callers branch on "is there a radio at all", and a sentinel number would be a value a radio could render. */
  readonly maxSelectable: number | null;
  readonly merges: readonly MainlineMergeRow[];
  readonly runs: readonly MainlineRun[];
}

/**
 * Compute the parent-choice facts for a selection. `subjectOf` is the caller's subject
 * lookup — the log store for the cherry-pick plan, the already-fetched revert details for the
 * scope — which is why this stays I/O-free and takes a function instead of a store.
 */
export function mainlineFacts(
  commits: readonly PlanCommit[],
  subjectOf: (id: string) => string | undefined,
): MainlineFacts {
  const runs = splitRuns(commits);
  if (!needsMainlineChoice(commits)) return { maxSelectable: null, merges: [], runs };
  const merges = commits.filter(isMergeCommit);
  return {
    // The range is set by the SHALLOWEST selected merge: one choice is asked per series, so
    // it must be legal for every merge in it. A selection of a 2-parent and a 3-parent merge
    // therefore offers two rows for both, even though the octopus has a third parent —
    // asking per merge would break the "once per series" rule.
    maxSelectable: Math.min(...merges.map((merge) => merge.parents.length)),
    merges: merges.map((merge) => ({
      id: merge.id,
      // The merge itself is normally in the loaded log too; a subjectless row still shows its
      // short id, never a blank line.
      subject: subjectLabel(merge.id, subjectOf),
      parents: parentRowsOf(merge, subjectOf),
    })),
    runs,
  };
}

/**
 * Inspect the selection the user is about to revert or cherry-pick and decide whether a parent must be chosen before anything is dispatched. `subjectOf` is the caller's lookup for parent subjects (in the pane it comes from the log store; in the revert dialog it comes from the details the dialog already fetched) — the plan itself performs no I/O and knows nothing about stores or commands beyond the two merge-capable verbs.
 */
export function planMainline(
  commits: readonly PlanCommit[],
  subjectOf: (id: string) => string | undefined,
): MainlinePlan {
  const facts = mainlineFacts(commits, subjectOf);
  // No merge anywhere: the engine accepts the batch as-is and the user keeps the old
  // no-dialog flow.
  if (facts.maxSelectable === null) return { needsDialog: false, runs: facts.runs };
  return {
    needsDialog: true,
    maxSelectable: facts.maxSelectable,
    merges: facts.merges,
    // The same run split the dialog-free path uses: the confirmed answer stamps it,
    // the cancelled answer turns it into zero commands. Building it here keeps
    // "cancel dispatches nothing" the only thing the answer changes.
    runs: facts.runs,
  };
}

/**
 * The commands to dispatch for a planned selection once the flow ends. `cancelled`
 * returns zero commands — nothing is dispatched at all, not an empty batch and not a
 * partial one. `no-choice` only happens on a dialog-free (all non-merge) plan, where it
 * keeps every run mainline-free; a `chosen` answer stamps the same mainline on every
 * merge run and still omits the key from every non-merge run.
 *
 * `verb` is a parameter rather than two builders because the two flows are the same
 * algorithm over a different `RepoCommand` arm: same refusal pair (`merge_pick.needs_choice`
 * for a merge without `-m`, `merge_pick.not_a_merge` for a non-merge carrying one), same
 * run split, same stamping rule. Cherry-pick passes `noCommit: false` through this builder
 * exactly as it always has; the revert flow does not use it (its scope answer owns `paths`
 * and `noCommit`), and `revertCommandOf` is what builds that one command.
 */
export function mainlineCommands(
  plan: MainlinePlan,
  repoId: string,
  answer: CherryPickAnswer,
  verb: MainlineVerb = 'cherryPick',
): MainlineCommand[] {
  if (answer.status === 'cancelled') return [];
  const mainline = answer.status === 'chosen' ? answer.mainline : undefined;
  return plan.runs.map((run) => ({
    type: verb,
    repoId,
    ids: [...run.ids],
    noCommit: false,
    // Key absent for non-merge runs: sending `mainline` at all makes the engine refuse a non-merge (merge_pick.not_a_merge), and serde's skip_if_none only fires when the property is missing — never when it is null.
    ...(run.isMergeRun && mainline !== undefined ? { mainline } : {}),
  }));
}

/** Maximal same-kind runs in the caller's order. Order within a run is kept because the engine re-ranks every batch itself (`apply_history_op`: AncestorsFirst for cherry-pick, DescendantsFirst for revert); preserving it client-side just keeps the commands predictable. */
function splitRuns(commits: readonly PlanCommit[]): MainlineRun[] {
  // Local builder keeps `MainlineRun.ids` immutable from the outside while the runs are still growing.
  const growing: { ids: string[]; isMergeRun: boolean }[] = [];
  for (const commit of commits) {
    const isMerge = isMergeCommit(commit);
    const last = growing[growing.length - 1];
    if (last && last.isMergeRun === isMerge) last.ids.push(commit.id);
    else growing.push({ ids: [commit.id], isMergeRun: isMerge });
  }
  return growing;
}
