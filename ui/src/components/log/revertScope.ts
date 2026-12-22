import type { ChangeKind, CommitDetailDto, RepoCommand } from '../../api/types';
import { shortHash } from '../../lib/format';
import {
  mainlineFacts,
  PRESELECTED_MAINLINE,
  type MainlineMergeRow,
  type MainlineRun,
} from './mainlineChoice';

/**
 * Scope state for the revert confirm dialog (DESIGN.md 2.11.4 「可取消勾选文件」/
 * 「只回滚某提交中选中的文件」), plus the merge parent answer (engine decision D87's
 * revert half).
 *
 * Kept free of React so the command-shape invariants the brief pins (full selection sends
 * no `paths` key at all; partial selection sends a tree-sorted list; zero selection can
 * never produce a command) are unit-testable without a DOM. The checklist component is a
 * thin renderer over one instance of `RevertScope`, and the confirm dialog reads
 * `pathsArg()` / `mainlineArg()` exactly once inside `onOk`.
 */

/** One row of the checklist: a file plus how many of the selected commits touched it. */
export interface RevertScopeFile {
  path: string;
  /** Change kind shown as the row badge. First (oldest) commit that touched the path wins. */
  kind: ChangeKind;
  /** How many of the selected commits touched this path. */
  commitCount: number;
}

/** What the fetched commit details say about one revert request. */
export interface RevertScopeData {
  files: RevertScopeFile[];
  /** True when any selected commit has more than one parent (first-parent diff, not narrowable). */
  hasMerge: boolean;
  /** Number of selected commits — `commitCount < commits` marks a partial-membership file. */
  commits: number;
  /**
   * The selected merges, as the parent-choice rows list them (one entry per merge, octopus
   * included). Empty unless `hasMerge`. Produced by the shared `mainlineFacts`, so a parent
   * row is labelled in the revert dialog exactly as in the cherry-pick dialog — same 1-based
   * index, same short-id fallback, no second copy of either rule.
   */
  merges: readonly MainlineMergeRow[];
  /**
   * The highest parent index legal for *every* selected merge — the smallest parent count.
   * `null` when nothing in scope is a merge: "no radio at all", never "range zero".
   */
  maxSelectable: number | null;
  /**
   * Maximal merge / non-merge runs in the caller's (oldest→newest) id order. Revert dispatches
   * these as separate commands whenever a merge is in scope: the engine stamps one `mainline`
   * on a whole batch and refuses a non-merge carrying it (`merge_pick.not_a_merge`), and a
   * refusal mid-batch aborts the apply loop *after* the earlier commits already landed — a
   * user-visible partial revert. Splitting is what keeps "the UI never sends a command the
   * engine refuses" true for multi-selection.
   */
  runs: readonly MainlineRun[];
}

/**
 * Union of the commits' changed files, tree-sorted, plus the parent-choice facts the same
 * details already carry (no second fetch: `repoLogDetail` returns `parents` and the message).
 *
 * `details` keeps the caller's order (oldest commit first, the log pane's selection order),
 * which decides both which commit's change kind a shared path shows and the run order —
 * `splitRuns` is order-preserving and the engine re-ranks each dispatched batch itself
 * (`apply_history_op`: DescendantsFirst for revert), so dispatching the runs in this order
 * reproduces the sequence git would have used for one batch.
 *
 * The path sort is the flat-path sibling of `lib/changeTree.ts`'s row order
 * (`a.path.localeCompare(b.path)`), so the checklist and the commit tree list files the
 * same way — and the `paths` payload never depends on the order the user clicked boxes.
 */
export function buildRevertScopeData(details: CommitDetailDto[]): RevertScopeData {
  const byPath = new Map<string, RevertScopeFile>();
  // Parent subjects come from these same details when the parent happens to be one of the
  // selected commits; anything else falls back to its short id inside `parentRowsOf`, the
  // rule's single home (the engine's dead `parent_options` twin was deleted 2026-12-13),
  // and needs no log window.
  const subjectOf = (id: string) => subjectById.get(id);
  const subjectById = new Map(details.map((detail) => [detail.id, subjectOfDetail(detail)] as const));
  const facts = mainlineFacts(
    details.map((detail) => ({ id: detail.id, parents: detail.parents })),
    subjectOf,
  );
  for (const detail of details) {
    // One path is one row even if a detail ever listed it twice.
    for (const file of new Map(detail.changedFiles.map((f) => [f.path, f] as const)).values()) {
      const row = byPath.get(file.path);
      if (row) row.commitCount += 1;
      else byPath.set(file.path, { path: file.path, kind: file.kind, commitCount: 1 });
    }
  }
  return {
    files: [...byPath.values()].sort((a, b) => a.path.localeCompare(b.path)),
    hasMerge: facts.maxSelectable !== null,
    commits: details.length,
    merges: facts.merges,
    maxSelectable: facts.maxSelectable,
    runs: facts.runs,
  };
}

/** A commit subject is its message's first line; git's own revert line is built the same way. */
function subjectOfDetail(detail: CommitDetailDto): string {
  const firstLine = detail.message.split('\n', 1)[0] ?? '';
  return subjectOrId(firstLine, detail.id);
}

/** Subject-or-short-id rule for the scope's own rows: blank or whitespace-only messages degrade to the short id, never to a blank line. */
function subjectOrId(subject: string | undefined, id: string): string {
  const trimmed = subject?.trim() ?? '';
  return trimmed === '' ? shortHash(id) : trimmed;
}

/**
 * The revert command for one scope answer.
 *
 * `paths === undefined` (nothing was unchecked) must produce a byte-identical copy of the
 * command the pre-checklist dialog sent — so the key is absent, not empty and not null:
 * the whole-commit lane in the engine stays the single implementation of "revert", and a
 * user who changes nothing cannot end up on the path-scoped lane by accident.
 *
 * `mainline` is the answer to "which parent is the mainline" (engine decision D87). It is
 * stamped only on a whole-commit revert and a merge run, never together with `paths`: the
 * engine refuses the pair (`revert.mainline_with_paths`) because the subset lane diffs
 * against the first parent by construction (`domain::revert` hard-codes `--first-parent`),
 * so a `mainline: 2` there would answer the dialog and then apply parent 1. Callers get that
 * for free — `RevertScope.mainlineArg()` answers `undefined` in every state where
 * `pathsArg()` can be defined, and a non-merge run is built by
 * `mainlineCommands(…, 'revert')`, which omits the key for non-merge runs.
 */
export function revertCommandOf(
  repoId: string,
  ids: string[],
  paths: string[] | undefined,
  mainline?: number,
): Extract<RepoCommand, { type: 'revert' }> {
  if (paths !== undefined) return { type: 'revert', repoId, ids, noCommit: false, paths };
  // Absent, not null: `mainline: null` is a value the engine reads as "no choice" and then
  // refuses for a merge (`merge_pick.needs_choice`), and serde's skip only fires on a
  // missing property — an explicit null would change the wire bytes for a plain revert.
  if (mainline !== undefined) return { type: 'revert', repoId, ids, noCommit: false, mainline };
  return { type: 'revert', repoId, ids, noCommit: false };
}

/**
 * The complete answer one open revert dialog produces when OK is pressed, read once inside
 * `onOk`. An object rather than positional arguments because two of its fields are the same
 * type (`string[] | undefined` and `MainlineRun[]`-adjacent optionals), and a swapped pair of
 * `string[] | undefined` parameters is the kind of bug the compiler cannot catch.
 */
export interface RevertScopeAnswer {
  /** Checked paths, or `undefined` when the checklist was never narrowed. */
  paths: string[] | undefined;
  /**
   * The parent index for a merge scope, `undefined` when no merge is in scope, the flow cannot
   * act on a parent, or a subset was chosen (`revert.mainline_with_paths`). Never paired with
   * `paths` — see `RevertScope.mainlineArg`.
   */
  mainline: number | undefined;
  /**
   * Merge / non-merge runs in selection order. Always present (a plain selection answers one
   * run) so the drop flow can ignore it and still be correct: it refuses merges, so its run
   * list has one non-merge entry whenever OK is enabled.
   */
  runs: readonly MainlineRun[];
}

/**
 * Mutable checklist state behind one open confirm dialog.
 *
 * The dialog lifecycle owns one instance (created per click), so "all selected" starts as
 * `null` (never narrowed → no `paths` key) and only a real uncheck materializes a Set.
 * `onChange` re-renders the checklist component; `onAvailabilityChange` is what the dialog
 * wires to `instance.update({ okButtonProps })` so the OK button follows the scope.
 */
export class RevertScope {
  /**
   * Whether a merge in scope makes the operation unexecutable rather than merely
   * not-narrowable. Revert leaves OK enabled for a merge: with a parent answer the whole-commit
   * revert is exactly what the user asked for. Drop Selected Changes cannot offer that answer —
   * the engine diffs a merge against its first parent, so "this merge's changes to these files"
   * is not something the sequencer can replay (`drop.merge_in_history`). A property of the flow,
   * not of the data, so it arrives through the constructor and never changes with the fetched
   * files.
   */
  readonly mergeRefuses: boolean;

  constructor(options: { mergeRefuses?: boolean } = {}) {
    this.mergeRefuses = options.mergeRefuses ?? false;
  }

  files: RevertScopeFile[] = [];
  hasMerge = false;
  commits = 0;
  loading = true;
  /** Selected merges, in the caller's order; empty unless `hasMerge`. */
  merges: readonly MainlineMergeRow[] = [];
  /** Highest legal parent index, `null` while no merge is in scope (or before load). */
  maxSelectable: number | null = null;
  /** Merge / non-merge runs; the revert dispatcher sends these as separate commands. */
  runs: readonly MainlineRun[] = [];
  /** Engine message key of the detail-load failure; non-null disables the OK forever. */
  errorKey: string | null = null;
  onChange?: () => void;
  onAvailabilityChange?: (canOk: boolean) => void;

  /** `null` = untouched (all selected); a Set = narrowed to exactly these paths. */
  private selected: Set<string> | null = null;

  /**
   * The parent the user picked, 1-based. Seeded with the shared preselection (git's
   * conventional "the branch the merge was made into") rather than left unset: the radio shows
   * a highlighted default, so an answer that silently differs from what is highlighted would
   * be the worst possible mismatch — the command would revert against a parent the user never
   * looked at.
   */
  mainline = PRESELECTED_MAINLINE;

  loaded(data: RevertScopeData): void {
    this.files = data.files;
    this.hasMerge = data.hasMerge;
    this.commits = data.commits;
    this.merges = data.merges;
    this.maxSelectable = data.maxSelectable;
    this.runs = data.runs;
    // A stale answer cannot survive a re-load: the scope can be re-fetched for a different
    // selection, and the previous selection's parent index may exceed the new shallowest
    // merge's parent count (`merge_pick.mainline_out_of_range`).
    this.mainline = clampMainline(this.mainline, data.maxSelectable);
    this.loading = false;
    this.notify();
  }

  failed(key: string): void {
    this.errorKey = key;
    this.loading = false;
    this.notify();
  }

  isChecked(path: string): boolean {
    return this.selected === null || this.selected.has(path);
  }

  get selectedCount(): number {
    return this.selected === null ? this.files.length : this.selected.size;
  }

  /**
   * Whether this dialog shows a parent choice at all: a merge is in scope and the flow has a
   * whole-commit answer to attach it to. False for a plain commit selection (nothing to choose)
   * and for a flow whose merge answer is a refusal (`mergeRefuses`), where a radio would promise
   * an executable command that the engine rejects anyway. `hasMerge` alone is the range test —
   * `mainlineFacts` answers a non-null `maxSelectable` exactly when a merge exists.
   */
  get choosesMainline(): boolean {
    return this.hasMerge && !this.mergeRefuses;
  }

  /** Clicks are inert until the scope is known and forever inert for merges. */
  toggle(path: string): void {
    if (this.loading || this.errorKey || this.hasMerge) return;
    if (!this.files.some((file) => file.path === path)) return;
    const next = new Set(this.selected ?? this.files.map((file) => file.path));
    if (next.has(path)) next.delete(path);
    else next.add(path);
    this.selected = next;
    this.notify();
  }

  /**
   * Pick a parent. Out-of-range clicks are clamped instead of stored: the radio is generated
   * from `maxSelectable`, so an out-of-range value can only come from a stale render racing a
   * re-load, and clamping keeps the dialog on a legal answer rather than trading a
   * half-applied revert for an engine refusal.
   */
  setMainline(index: number): void {
    this.mainline = clampMainline(index, this.maxSelectable);
    this.notify();
  }

  /**
   * OK availability. Disabled while loading or after a failed load (an unknown scope must
   * never execute as a full revert), and with zero checked files. A merge selection keeps
   * OK enabled on purpose: the checkboxes cannot narrow it, but the whole-commit revert the
   * dialog started as — now with the parent the radio settled on — is still exactly what the
   * user asked for. Same for a commit set that touched no files at all: there is nothing to
   * narrow and cancelling would be the only way out of a dialog that could never have opened a
   * scope.
   */
  get canOk(): boolean {
    if (this.loading || this.errorKey) return false;
    if (this.hasMerge && this.mergeRefuses) return false;
    return this.hasMerge || this.files.length === 0 || this.selectedCount > 0;
  }

  /** True when some *checked* file was touched by fewer than all selected commits. */
  get partialMembership(): boolean {
    return this.commits > 1 && this.files.some((f) => f.commitCount < this.commits && this.isChecked(f.path));
  }

  /**
   * The `paths` argument for the command. An untouched checklist answers `undefined` (the
   * no-`paths`-key command); a narrowed one answers the checked paths in checklist order,
   * which is the tree sort, never the click order. An empty selection stays an empty list
   * — the OK button is disabled there, so this can never be mistaken for `undefined`.
   */
  pathsArg(): string[] | undefined {
    const chosen = this.selected;
    if (chosen === null) return undefined;
    return this.files.filter((file) => chosen.has(file.path)).map((file) => file.path);
  }

  /**
   * The `mainline` argument for the command, or `undefined` when no `mainline` may be sent.
   * Deliberately derived from the same two states that decide `pathsArg()`: a scoped revert must
   * never carry a parent (`revert.mainline_with_paths`), and a selection with no merge must
   * never carry one either (`merge_pick.not_a_merge`). Because a merge selection leaves the
   * checklist inert, the two arguments are mutually exclusive by construction rather than by a
   * check that could be forgotten — which is the property the engine's own refusal pair enforces
   * and the reason the dialog needs no "you cannot do both" error state.
   */
  mainlineArg(): number | undefined {
    if (!this.choosesMainline) return undefined;
    if (this.pathsArg() !== undefined) return undefined;
    return clampMainline(this.mainline, this.maxSelectable);
  }

  /**
   * The answer the confirm dialog hands its caller. Reading everything through the three
   * accessors here (rather than exposing the fields) is what guarantees the pair the engine
   * refuses — `paths` plus `mainline` — is not constructible from a `RevertScopeAnswer`.
   */
  answer(): RevertScopeAnswer {
    return { paths: this.pathsArg(), mainline: this.mainlineArg(), runs: this.runs };
  }

  private notify(): void {
    this.onChange?.();
    this.onAvailabilityChange?.(this.canOk);
  }
}

/**
 * Keep a parent index inside the range every selected merge accepts. The lower bound is
 * `PRESELECTED_MAINLINE`, which is also the engine's floor: `Mainline::new` refuses index 0
 * (`merge_pick.mainline_not_positive`). With no merge in scope (`maxSelectable === null`) there
 * is no range to satisfy, so the preselection is returned unchanged and `mainlineArg()` is the
 * place that decides it must not be sent.
 */
function clampMainline(index: number, maxSelectable: number | null): number {
  if (maxSelectable === null) return PRESELECTED_MAINLINE;
  if (index < PRESELECTED_MAINLINE) return PRESELECTED_MAINLINE;
  return index > maxSelectable ? maxSelectable : index;
}

/**
 * The revert commands for one scope answer, split into merge / non-merge runs.
 *
 * One command whenever the selection is a single run — which includes the ordinary "revert
 * these plain commits" case, so that command stays byte-identical to what the dialog sent
 * before the parent choice existed (the test contract on the untouched key set holds). It
 * splits only when a merge is actually in scope, because that is exactly when a `mainline`
 * exists and a non-merge sharing the batch would be refused (`merge_pick.not_a_merge`) — and a
 * refusal aborts the apply loop part-way, after the earlier commits already landed, leaving a
 * partial revert with no undo. Taking the whole `RevertScopeAnswer` rather than its fields is
 * what keeps the `paths`/`mainline` pair un-swappable and un-combinable here.
 *
 * Runs keep the caller's (oldest→newest) order, so the sequence across commands matches the
 * order the engine re-ranks a single batch into (`apply_history_op`: DescendantsFirst for
 * revert) — dispatching in run order cannot produce a different history than one command would.
 */
export function revertCommandsOf(
  repoId: string,
  answer: RevertScopeAnswer,
): Extract<RepoCommand, { type: 'revert' }>[] {
  // A mainline only exists on a merge run: a non-merge run must not carry it even when the
  // answer is a number, which is the same rule `mainlineCommands` applies for cherry-pick.
  return answer.runs.map((run) =>
    revertCommandOf(repoId, [...run.ids], answer.paths, run.isMergeRun ? answer.mainline : undefined),
  );
}
