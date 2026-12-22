/**
 * One source of truth for the conflict-operation actions shared by the
 * operation banner (DESIGN.md 2.10.2) and the commit panel's Merge-Conflicts
 * node menu (2.12.4): the rebase-step, continue and abort lanes.
 *
 * Two surfaces hand-building the same dispatch is banned outright — the rows
 * must fire the exact same commands with the exact same side order (undo
 * anchor read *before* dispatch, undo gate after the *refreshed* flags, one
 * error lane, one refresh set), so each surface calls the runners here instead
 * of owning a copy. The menu table itself is pure — labels arrive
 * pre-translated through `t` (branchMenu.ts precedent), row actions arrive as
 * closures, and the Continue/Abort wiring stays here because the
 * rebase-versus-everything-else split is engine truth, not surface preference.
 */

import { item, separator, type MenuEntry } from '../components/common/ContextMenu';
import { api } from '../api/commands';
import type { ChangeDto, ConflictContentDto, ConflictDetailDto, ConflictState, GitOpStateDto, RebasePauseDto, RepoCommand, Snapshot } from '../api/types';
import { useAppStore } from '../store/appStore';
import { useOpsStore } from '../store/opsStore';
import { conflictStateHintKey } from './conflictStates';
import { ROW_HINT_SEPARATOR, shortHash } from './format';
// The named-path list of an irreversible confirmation already exists here (and only
// here): this module already cites editGuard as the precedent for a testable confirm
// shape, and reusing its joiner is what keeps two destructive dialogs from joining
// paths two different ways in two different locales.
import { DISCARD_PATHS_NAMED, joinPaths, localeOf } from './editGuard';
import { messageKeyOf, messageParamsOf, refreshRepoState } from './repoOps';
import { offerUndo } from './undo';

/** The `t` of `useTranslation`, narrowed to what these builders need (branchMenu.ts precedent). */
export type ConflictOpsTranslator = (key: string, options?: Record<string, unknown>) => string;

/** The toast lane of `App.useApp().message`, narrowed so runners stay testable. */
export interface ConflictMessageHost {
  error(content: string): void;
  success(content: string): void;
}

/** What a host surface (banner, commit panel) injects into every runner. */
export interface ConflictOpsHost {
  t: ConflictOpsTranslator;
  message: ConflictMessageHost;
  setBusy: (busy: boolean) => void;
}

/** The three rebase-sequencer steps; the command arm decides the undo gate below. */
export type RebaseStepCommand = 'rebaseContinue' | 'rebaseSkip' | 'rebaseAbort';

/** Catalog key of the operation the engine reports. The ladder order is the banner's original ladder. */
export type ConflictOperationKey = 'conflict.rebase' | 'conflict.merge' | 'conflict.cherryPick' | 'conflict.revert' | 'conflict.conflicts';

export function conflictOperationKey(state: Pick<GitOpStateDto, 'rebase' | 'merge' | 'cherryPick' | 'revert'>): ConflictOperationKey {
  return state.rebase
    ? 'conflict.rebase'
    : state.merge
      ? 'conflict.merge'
      : state.cherryPick
        ? 'conflict.cherryPick'
        : state.revert
          ? 'conflict.revert'
          : 'conflict.conflicts';
}

/**
 * Translated name of the in-progress operation — a row or modal must name what
 * it acts on (merge/rebase/cherry-pick/revert), never a hardcoded 'Merge'.
 * No state loaded yet degrades to the generic conflicts word.
 */
export function conflictOperationName(t: ConflictOpsTranslator, state: GitOpStateDto | null | undefined): string {
  return t(conflictOperationKey(state ?? { rebase: false, merge: false, cherryPick: false, revert: false }));
}

/**
 * Whether an operation exists for Continue/Abort to act on. Conflicts-only
 * (markers in the worktree with no sequencer) has nothing to continue — the
 * menu hides those rows on this flag rather than disabling them forever (D112).
 */
export function operationInProgress(state: GitOpStateDto): boolean {
  return state.merge || state.rebase || state.cherryPick || state.revert;
}

/** The shared Continue-modal copy, so the banner and the node menu can never drift. */
export interface ContinueDialogCopy {
  title: string;
  okText: string;
  cancelText: string;
  messageLabel: string;
  placeholder: string;
  hint: string;
}

export function continueDialogCopy(t: ConflictOpsTranslator, operation: string): ContinueDialogCopy {
  return {
    title: t('conflict.continueTitle', { operation }),
    okText: t('conflict.continue'),
    cancelText: t('context.cancel'),
    messageLabel: t('conflict.continueMessage'),
    placeholder: t('conflict.continueMessagePlaceholder'),
    hint: t('conflict.continueHint'),
  };
}

/** The shared abort-confirm copy (the modal asks; only OK dispatches). */
export interface AbortConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  okButtonProps: { danger: true };
}

export function abortConfirmCopy(t: ConflictOpsTranslator, operation: string): AbortConfirmCopy {
  return {
    title: t('conflict.abortTitle', { operation }),
    content: t('conflict.abortBody'),
    okText: t('conflict.abort'),
    cancelText: t('context.cancel'),
    // The loss is real (the whole operation is discarded), so the affirmative button is dangerous.
    okButtonProps: { danger: true },
  };
}

/**
 * The confirm-dialog shape a host must provide. A structural type rather than
 * AntD's `ModalFuncProps` because the module must stay testable without a
 * React tree — the lib/editGuard.ts precedent; AntD's `modal.confirm` accepts
 * this shape (every field it adds is optional, and an async `onOk` is what its
 * own type already allows).
 */
export interface AbortConfirmOptions extends AbortConfirmCopy {
  onOk: () => Promise<void>;
}

/** Options for the pure Merge-Conflicts-node menu builder below. */
export interface ConflictNodeMenuOptions {
  /** Ops state for the active repo; null/undefined while opsStore has not loaded it. */
  state: GitOpStateDto | null | undefined;
  /** Conflicted files the node lists — a non-rebase Continue waits on these (2.10.2). */
  unresolved: number;
  /** Opens the batch-scan panel. The scan reads (one `conflictScanBatch`) and applies nothing (D91). */
  openScan: () => void;
  /** Steps the rebase sequencer directly — no dialog, no confirmation (banner parity). */
  runRebaseContinue: () => void;
  /** Opens the merge-message dialog, then dispatches `continueOperation` (banner parity). */
  openContinueDialog: () => void;
  /** Runs `rebaseAbort` through the pause guard (banner parity): confirms when the
   *  sequencer is in a pause whose staged work the abort would discard. */
  runRebaseAbort: () => void;
  /** Opens the abort confirmation, then dispatches `abortOperation` (banner parity). */
  confirmAbort: () => void;
}

/**
 * The 2.12.4 node menu, in spec order: the candidate scan first, then the
 * operation controls. Which rows exist (and which arm each click takes) is
 * decided here and nowhere else, so the test can pin the whole table without
 * a DOM.
 */
export function conflictNodeMenuEntries(t: ConflictOpsTranslator, o: ConflictNodeMenuOptions): MenuEntry[] {
  // D91: this entry opens the scan-and-preview panel; nothing it shows has been
  // applied, and every adoption still goes through the editor. It must never
  // map onto a write command.
  const scan = item({ id: 'resolve-all-simple', label: t('conflict.resolveAllSimple'), onSelect: o.openScan });
  const state = o.state;
  // D112: Continue/Abort name an operation. Conflicts-only (or no state yet) is
  // not a temporary refusal but a missing operation, so the rows are absent.
  if (!state || !operationInProgress(state)) return [scan];
  const rebase = state.rebase;
  // A rebase Continue steps the sequencer and is legal with conflicts still in
  // it (git says what it says, and the error lane shows it). Everything else
  // edits a merge message first and is blocked while files stay conflicted —
  // a *temporary* refusal, so the row stays visible and says why (2.10.2).
  const continueBlocked = !rebase && o.unresolved > 0;
  return [
    scan,
    separator(),
    item({
      id: 'continue-op',
      label: t('conflict.continue'),
      disabled: continueBlocked,
      hint: continueBlocked ? t('conflict.continueBlocked') : undefined,
      onSelect: () => (rebase ? o.runRebaseContinue() : o.openContinueDialog()),
    }),
    item({
      id: 'abort-op',
      // Honest naming: the row says *which* operation it aborts (state honesty
      // over the spec's literal 'Abort Merge'), on the existing abortTitle key.
      label: t('conflict.abortTitle', { operation: conflictOperationName(t, state) }),
      danger: true,
      // The row says *which* operation it aborts (state honesty over the spec's
      // literal 'Abort Merge'), on the existing abortTitle key. Both arms confirm:
      // merge/cherry-pick/revert discard the whole operation, and a rebase abort
      // discards the staged work of the pause it is offered in (`rebaseStepGuard`).
      onSelect: () => (rebase ? o.runRebaseAbort() : o.confirmAbort()),
    }),
  ];
}

/**
 * One error lane for every runner: the engine's key as a toast, then one plain refresh.
 *
 * The spread is what fills `{{context}}` in the skip/abort refusal — the count the
 * guard actually refused on (`repoOps.messageParamsOf` owns the why, including why
 * passing it to a tokenless key is inert). Without it the sentence renders
 * "throws away  of your uncommitted changes".
 */
async function reportFailure(host: ConflictOpsHost, repoId: string, failure: unknown): Promise<void> {
  const key = messageKeyOf(failure);
  host.message.error(host.t(key, { defaultValue: key, ...messageParamsOf(failure) }));
  await refreshRepoState(repoId);
}

// ── Rebase pause: what the banner says and what Skip costs ───────────────────
//
// Both surfaces that offer a sequencer step (the 2.10.2 banner and the 2.12.4
// Merge-Conflicts node menu) read this section rather than deciding locally, for
// the reason the whole module exists: one dispatch truth. The engine ships the
// pause as data (`RebasePauseDto`), and the two facts it adds beside
// `rebase: true` are exactly the two a surface must not invent — which state the
// user is in, and whether leaving it costs work.

/**
 * The banner's pause sentence and its position in the todo list, or nothing when
 * there is nothing honest to say.
 *
 * Three rules, each because the alternative is a banner that lies:
 * - no rebase, or a pause the engine declines to name (`labelKey` absent),
 *   returns `null`. `Running` covers "no rebase" and "replaying" together
 *   (`RebasePause` documents why no marker can separate them), so inventing a
 *   sentence there would narrate a stop that did not happen.
 * - the engine's key is printed as-is. A UI-side table of kind → copy would
 *   need the same marker measurements the engine is built on, and drift would
 *   show up as a banner describing the wrong state.
 * - the counter appears only when both numbers arrive and agree
 *   (`1 <= done <= total`). The pair is published together by the sequencer, so
 *   a contradicting pair is a torn read — and a progress figure is the one part
 *   of this notice the user may act on. The DTO already refuses to send half a
 *   pair; this check is the same rule re-asserted at the render boundary rather
 *   than a second opinion about git's bytes.
 * - with the counters missing, the number-free body stands beside the title
 *   rather than the title alone: the `.git/rebase-apply` backend names neither a
 *   commit position nor a stop (`RebasePause::Applying`), and an
 *   apply-backend pause is still a pause the user has to understand.
 */
export interface RebasePauseNotice {
  /** Engine-owned state sentence (`rebase.pause.*`, copy in `i18n/engineMessages.ts`). */
  label: string;
  /** `done`/`total`, only when the engine published a pair that holds. */
  progress: string | null;
}

export function rebasePauseNotice(t: ConflictOpsTranslator, state: GitOpStateDto | null | undefined): RebasePauseNotice | null {
  const pause = state?.rebasePause;
  if (!state?.rebase || !pause) return null;
  if (pause.labelKey === undefined || pause.labelKey === null) return null;
  const { done, total } = pause;
  const usable =
    typeof done === 'number' && typeof total === 'number' && Number.isInteger(done) && Number.isInteger(total) && done >= 1 && total >= done;
  return {
    label: t(pause.labelKey),
    // The fraction is a copy key rather than `${done}/${total}`: which of the two
    // numbers a locale puts first, and whether it says "step" at all, is the
    // locale's call (every `{{count}}` sentence in the catalog works this way).
    progress: usable ? t('rebase.pauseProgress', { done, total }) : null,
  };
}

/** What {@link rebaseStepGuard} decided, so a surface renders the decision instead of re-deriving it. */
export type RebaseStepGuard =
  | { mode: 'run' }
  | { mode: 'confirm'; options: { title: string; content: string; okText: string; cancelText: string; okButtonProps: { danger: true } } };

/**
 * The uncommitted paths a sequencer step would destroy *besides* its own business.
 *
 * The UI predicate is the engine's, verbatim: `core/src/app/session.rs`
 * `rebase_step_allows_unrelated_work` refuses the same click when it counts a non-zero
 * number of rows outside these two kinds. That is not imitation for tidiness — the
 * dialog and the guard read the same `merged_changes` rows (the panel's snapshot on
 * this side, the same read on that side), so one vocabulary is the only way the two can
 * be *seen* to agree, and a user who is told the click is safe by a dialog and refused
 * by the engine has learned to distrust both. Measured basis, git 2.56.0.windows.2:
 * - `conflict` rows are exempt (`.tmp/r85-skipfacts.log` S1: at a conflict pause the
 *   unmerged paths print `UU a.txt` in this same read). They are what the rebase is
 *   rewriting, and counting them would call every conflict stop dangerous — Skip is the
 *   ordinary answer there, and a warning on every click is what trains a user to press
 *   OK without reading.
 * - `untracked` rows are exempt (S4: `scratch.txt` survived the skip with its bytes).
 *   Naming them would claim a loss git does not cause, and a dialog that overstates one
 *   loss makes the losses it *does* name easier to dismiss. The hard-reset
 *   confirmation excludes the same kind for the same measured reason
 *   (`resetOps.hardResetRiskPaths`, `.tmp/r84-resetfacts.log` R3).
 * - a *staged* conflict resolution is deliberately **not** exempt: staging one writes an
 *   ordinary row, which both guards count, and S5 plus round 84's B1/B2 show skip also
 *   undoing a staged change the rebase never touched. Exempting "staged" as a stage
 *   would hide the very loss the dialog exists to name.
 *
 * Deliberately not narrowed to the paths the dropped commit touches, even though they
 * are readable: S2 and S3 measured both classes dying, so the narrowing would delete
 * true warnings, and at the `edit` and `--apply` pauses the markers name no commit, so
 * it would silently stop narrowing there — the same argument the engine records at its
 * own guard.
 *
 * Returns paths, in snapshot order: the caller names a single one directly and a longer
 * list through {@link joinPaths} up to {@link DISCARD_PATHS_NAMED}, the same window
 * `resolveByRemovalConfirmCopy` and `resetOps.atRiskSentence` use.
 */
export function rebaseStepRiskPaths(changes: readonly ChangeDto[]): string[] {
  return changes
    .filter((change) => change.kind !== 'conflict' && change.kind !== 'untracked')
    .map((change) => change.path);
}

/** The named tail of a risk body: one path, or a bounded list with the remainder counted. */
function atRiskTail(t: ConflictOpsTranslator, paths: readonly string[]): string {
  if (paths.length === 1) return t('rebase.atRiskOne', { path: paths[0] });
  const named = paths.slice(0, DISCARD_PATHS_NAMED);
  const rest = paths.length - named.length;
  const listed =
    rest > 0
      ? joinPaths(named, localeOf(t)) + ' ' + t('rebase.atRiskMore', { count: rest })
      : joinPaths(named, localeOf(t));
  // `_one` / `_other` live in the copy; the call site passes a number (`discardBodyMany`
  // precedent), because which counts a locale pluralises at is the locale's decision.
  return t('rebase.atRiskMany', { count: paths.length, paths: listed });
}

/**
 * The gate in front of the two sequencer steps that can end the rebase on
 * terms the user did not choose: `rebaseSkip` and `rebaseAbort`.
 *
 * Both were assumed to be safe because both report success. Measured on git
 * 2.56.0.windows.2 with isolated config (probes `.tmp/r77skip`,
 * `.tmp/r77abort.py`, `.tmp/r77abort2.py`, `.tmp/r77abort3.py`, all cited on
 * `RebasePause`), at every pause the banner offers — `edit`, conflict, and the
 * `--apply` backend — they discard what the user staged during the stop while
 * exiting **0**, and what they delete is unrecoverable:
 * - a staged new file is deleted and its blob is referenced by no ref, so
 *   nothing in the repository can name it again;
 * - a staged modification is reverted, and an *unstaged* edit to a conflicted
 *   file is reverted by Abort too (only a never-added untracked file survives);
 * - Skip's case is the worse of the two: git prints
 *   `Successfully rebased and updated refs/heads/main.`, so the engine has nothing
 *   to report and the UI is the only place this step can still be refused.
 *
 * No undo lane exists either. `UndoKind::Rebase` is appended only when the
 * sequencer completes and mid-rebase undo is refused at the router lane
 * (`core/src/app/oplog.rs`), so a step taken inside a pause cannot be taken
 * back. That is the whole argument for putting a confirmation in front of
 * buttons the spec lists beside Continue — the three are peers only while each
 * one costs a patch and nothing more.
 *
 * The two arms need different sentences because they lose different things, and
 * `editing` picks the sentence for both:
 * - **an `edit` stop** (`editing`) is where the user was *told* to change the
 *   commit, so the loss is named as that edit: Skip replays without it, Abort puts
 *   the branch back with it.
 * - **every other pause** is a conflict, `break` or backend stop. Abort there
 *   discards the resolutions and puts the branch back — which is the point of the
 *   button, and exactly why it still has to say so: the measured
 *   `conflict.abortBody` promise ("the branch returns to its previous state")
 *   describes only the ref, and a user who resolved three files reads it as
 *   "nothing of mine is lost".
 *
 * Skip's arm at a non-edit pause is gated as of round 85, reversing the earlier
 * "Skip is the ordinary answer at a conflict stop" ruling. The ruling was about the
 * commit — dropping the patch the sequencer could not apply *is* what the button means,
 * and no dialog should interfere with it. What it did not cover is the collateral, and
 * measuring it (`.tmp/r85-skipfacts.log` S3/S5: an unrelated unstaged edit reverted and
 * a staged deletion undone, both at rc 0) showed the ungated click destroys work the
 * sentence never mentioned. The compromise the measurements support is a **conditional**
 * gate: `risk` empty means the ordinary answer is still one click (the conflict rows are
 * exempt, so a plain conflict stop pays no dialog), and a non-empty `risk` means the
 * click is no longer the ordinary answer — it costs named files, and a confirmation that
 * names them is the opposite of the unread OK this docblock warns about. `risk` is
 * omitted rather than empty at the surfaces' fallback call, and a missing read answers
 * ungated like an empty one: the caller could not name anything either, and blocking a
 * step the engine allows on a store that has not answered would be the guard failing on
 * the user's side. The refusal no longer depends on this dialog existing at all — the
 * engine answers an unacknowledged step with `rebase.skip_drops_unrelated_work`, so the
 * keyboard, palette and JSON lanes get a refusal that names the count and points back
 * here.
 *
 * `Running` is the only arm whose abort uses the neutral sentence, and it is still
 * gated: the node menu offers Abort whenever a rebase exists, including while the
 * sequencer is replaying, and an abort then is the same hard return to `orig-head`
 * with the same unstaged work in it. Its body says "this rebase is not finished"
 * because no commit is named there, so no stop is claimed either.
 *
 * A pause that has not loaded answers `mode: 'run'`: both surfaces render from
 * the store this reads, so `undefined` means "not a rebase pause", and refusing
 * a step on a missing read would block an action the engine allows.
 */
export function rebaseStepGuard(
  t: ConflictOpsTranslator,
  command: RebaseStepCommand,
  pause: RebasePauseDto | null | undefined,
  risk: readonly string[] = [],
): RebaseStepGuard {
  if (!pause) return { mode: 'run' };
  const skip = command === 'rebaseSkip';
  if (!skip && command !== 'rebaseAbort') return { mode: 'run' };
  const editStop = pause.editing === true;
  // Skip at a non-edit stop is the ordinary answer only while nothing else is at
  // stake; `rebaseStepRiskPaths` is the engine's predicate, so the exemption here and
  // the refusal in `rebase_step_allows_unrelated_work` cannot drift apart.
  if (skip && !editStop && risk.length === 0) return { mode: 'run' };
  const titleKey = skip
    ? editStop
      ? 'rebase.skipEditTitle'
      : 'rebase.skipRiskTitle'
    : editStop
      ? 'rebase.abortEditTitle'
      : 'rebase.abortPauseTitle';
  // Literal keys per arm (not a computed `${arm}NoHash`) so check-i18n can read each key
  // and its call site: eight sentences, because the two verbs lose two different things
  // and `RebasePauseDto.commit` is optional on the wire — the `--apply` backend and a
  // replay name nothing, and an empty hash would read as a different commit.
  const bodyKey = skip
    ? pause.commit
      ? editStop
        ? 'rebase.skipEditBody'
        : 'rebase.skipRiskBody'
      : editStop
        ? 'rebase.skipEditBodyNoHash'
        : 'rebase.skipRiskBodyNoHash'
    : pause.commit
      ? editStop
        ? 'rebase.abortEditBody'
        : 'rebase.abortPauseBody'
      : editStop
        ? 'rebase.abortEditBodyNoHash'
        : 'rebase.abortPauseBodyNoHash';
  const tail = risk.length > 0 ? ' ' + atRiskTail(t, risk) : '';
  return {
    mode: 'confirm',
    options: {
      title: t(titleKey),
      // The hash is abbreviated on purpose (`SHORT_HASH_LEN`, the width the
      // engine's own undo summaries use): the dialog is read at a glance, and the
      // commit is identified by being the one the rebase stopped on.
      content:
        pause.commit != null
          ? t(bodyKey, { hash: shortHash(pause.commit) }) + tail
          : t(bodyKey) + tail,
      okText: t(skip ? 'conflict.skip' : 'conflict.abort'),
      cancelText: t('context.cancel'),
      // The loss is real and unrecoverable, so the affirmative button is dangerous
      // — the same rule as abortConfirmCopy and acceptFileSideConfirmCopy.
      okButtonProps: { danger: true },
    },
  };
}

/**
 * Ask, then dispatch: only OK runs the step, and cancelling dispatches nothing.
 * AntD's `modal.confirm` fires `onCancel` for the cancel button, the mask and the
 * X alike, so dismissal is a terminal outcome rather than a pending promise —
 * the contract `AcceptFileSideConfirmOptions` already documents.
 *
 * `changes` is the active snapshot's change list. It decides whether Skip's
 * conditional gate fires and supplies the names in both bodies. A caller that has no
 * snapshot passes nothing — the guard then behaves as if nothing were at risk, which is
 * the honest reading of a missing read (and the engine still refuses an unacknowledged
 * step, so nothing is lost by the fallback except the names). The named set is
 * {@link rebaseStepRiskPaths} for both verbs: for Skip it is exactly what is lost
 * beyond the dropped commit, and for Abort it is the surprising part of a wider loss the
 * body already states in full — naming the conflict rows too would list files the user
 * can see in the panel above the dialog and bury the unrelated one that is the actual
 * news.
 *
 * `run` is the dispatch seam, defaulting to {@link runRebaseStep}: the same reason
 * `confirm` is a parameter rather than a call to AntD here is that this file must
 * be able to answer "what does this click do" without a React tree — and the
 * answer includes *when* the command is allowed to leave the process, which is the
 * whole content of the guard. OK is the only place `ack` becomes true: the flag means
 * "this user read a dialog naming these paths", and the ungated dispatch below is
 * reached only for a step the guard cleared — a `rebaseContinue`, or a Skip whose risk
 * set was empty. Those send `false`, so a guard that ever clears a step it should not
 * produces a visible engine refusal instead of a silent loss.
 */
export function confirmRebaseStep(
  host: ConflictOpsHost,
  repoId: string,
  command: RebaseStepCommand,
  pause: RebasePauseDto | null | undefined,
  confirm: (options: RebaseStepConfirmOptions) => unknown,
  changes: readonly ChangeDto[] = [],
  run: (host: ConflictOpsHost, repoId: string, command: RebaseStepCommand, ack: boolean) => Promise<void> = runRebaseStep,
): void {
  const risk = rebaseStepRiskPaths(changes);
  const guard = rebaseStepGuard(host.t, command, pause, risk);
  if (guard.mode === 'run') {
    void run(host, repoId, command, false);
    return;
  }
  // `runRebaseStep` returns the dispatch's own promise, which is what keeps
  // AntD's OK button in its loading state for the round trip; the pause's busy
  // flag stays the banner's business, so nothing here sets or clears it early.
  confirm({ ...guard.options, onOk: () => run(host, repoId, command, true) });
}

/** Confirm-dialog shape for {@link confirmRebaseStep}. */
export interface RebaseStepConfirmOptions {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  okButtonProps: { danger: true };
  onOk: () => Promise<void> | void;
}

/**
 * One rebase-sequencer step (2.10.2). Surfaces that offer `rebaseSkip` or
 * `rebaseAbort` call {@link confirmRebaseStep} instead of this — measured, both
 * discard work at a pause while reporting success, so the refusal has to happen
 * before this function runs (`rebaseStepGuard`); a runner that confirmed internally
 * could not keep AntD's OK button loading.
 *
 * `ack` is the engine's acknowledgement of that loss and belongs to the confirmation,
 * which is why it is a parameter rather than something read here: {@link
 * confirmRebaseStep} passes `true` only from OK. Continue ignores it (the command has
 * no such field), so the value is passed through per command rather than defaulted.
 */
export async function runRebaseStep(
  host: ConflictOpsHost,
  repoId: string,
  command: RebaseStepCommand,
  ack = false,
): Promise<void> {
  host.setBusy(true);
  // Anchor for the undo offer's freshness gate: the step below is what
  // completes the rebase and appends the record, so read before dispatching.
  const startedAtMs = Date.now();
  try {
    const request: RepoCommand =
      command === 'rebaseContinue'
        ? { type: command, repoId }
        : { type: command, repoId, ack };
    await api.dispatch(request);
    await refreshRepoState(repoId, { log: true, stash: true });
    // 2.9.4: the step that ends the rebase is the one that owes the undo Toast,
    // because the start lane could not record one (a conflict-paused rebase moves
    // no refs). Read the *refreshed* flags rather than any captured state: the
    // caller is still rendering the pre-step snapshot here. Abort is excluded —
    // git restored the branch itself, so there is nothing left to undo.
    if (command !== 'rebaseAbort') {
      const after = useOpsStore.getState().states[repoId];
      if (!after?.rebase) await offerUndo(repoId, ['rebase'], startedAtMs);
    }
  } catch (failure) {
    await reportFailure(host, repoId, failure);
  } finally {
    host.setBusy(false);
  }
}

/** The dialog state {@link runContinueOperation} drives after a successful dispatch. */
export interface ContinueDialogState {
  setOpen: (open: boolean) => void;
  setMessage: (message: string) => void;
}

/**
 * `continueOperation` with the optional merge message folded in (blank sends
 * `null` so the engine keeps its default). The dialog closes only on success —
 * a refusal keeps the typed message on screen for the next attempt.
 */
export async function runContinueOperation(
  host: ConflictOpsHost,
  dialog: ContinueDialogState,
  repoId: string,
  messageText: string,
): Promise<void> {
  host.setBusy(true);
  try {
    await api.dispatch({
      type: 'continueOperation',
      repoId,
      message: messageText.trim() ? messageText.trim() : null,
    });
    dialog.setOpen(false);
    dialog.setMessage('');
    host.message.success(host.t('conflict.resumed'));
    await refreshRepoState(repoId, { log: true, stash: true });
  } catch (failure) {
    await reportFailure(host, repoId, failure);
  } finally {
    host.setBusy(false);
  }
}

/**
 * The abort confirmation for merge / cherry-pick / revert (the rebase sequencer
 * aborts without asking — see {@link runRebaseStep}). Only the dialog's OK
 * dispatches; cancelling touches nothing.
 */
export function confirmAbortOperation(
  host: ConflictOpsHost,
  repoId: string,
  operation: string,
  confirm: (options: AbortConfirmOptions) => unknown,
): void {
  confirm({
    ...abortConfirmCopy(host.t, operation),
    onOk: async () => {
      host.setBusy(true);
      try {
        await api.dispatch({ type: 'abortOperation', repoId });
        host.message.success(host.t('conflict.aborted'));
        await refreshRepoState(repoId, { log: true, stash: true });
      } catch (failure) {
        await reportFailure(host, repoId, failure);
      } finally {
        host.setBusy(false);
      }
    },
  });
}

/** Which whole-file side a file-level Accept takes over from the other side. */
export type ConflictFileSide = 'ours' | 'theirs';

/**
 * What a whole-file Accept of one side can actually DO, decided by the engine's
 * stage facts and nothing else. The classes are derived from the engine's own
 * measured predicates — no UI-side table of "which state feels like what":
 * - stage presence per state is git's stage table as implemented by
 *   `ConflictState::from_stages` (`core/src/domain/change.rs` 406-418): the
 *   chosen side has text to write only when its own stage exists;
 * - "the chosen side deleted the file" is exactly `deletes_ours`
 *   (change.rs 476-478: both-deleted, deleted-by-us) and `deletes_theirs`
 *   (change.rs 481-483: both-deleted, deleted-by-them);
 * - taking such a deletion resolves the path as a removal only where
 *   `removal_policy` answers `RemovesWithWorktreeDelete` (change.rs 513-552:
 *   deleted-by-us for our side, deleted-by-them for theirs — both-deleted is
 *   `NotByRemoval` there, and so are the add-versus-nothing states, which
 *   never enter the removal lane at all).
 * `'none'` is therefore not a refusal invented here: it is the leftover of the
 * engine's own two lanes, and the runner answers it with guidance instead of a
 * content-loss question the write could not honour.
 */
export type AcceptFileSideVerb = 'content' | 'removal' | 'none';

/** Mirror of `ConflictState::deletes_ours` (change.rs 476-478). */
function deletesOurs(state: ConflictState): boolean {
  return state === 'both_deleted' || state === 'deleted_by_us';
}

/** Mirror of `ConflictState::deletes_theirs` (change.rs 481-483). */
function deletesTheirs(state: ConflictState): boolean {
  return state === 'both_deleted' || state === 'deleted_by_them';
}

/** Mirror of `ConflictState::removal_policy`'s removal arm (change.rs 513-552). */
function removalPolicyAllowed(state: ConflictState): boolean {
  return state === 'deleted_by_us' || state === 'deleted_by_them';
}

/**
 * Stage presence read off `from_stages` (change.rs 406-418): the arms whose
 * ours column is 1, respectively whose theirs column is 1.
 */
function sideStageExists(state: ConflictState, side: ConflictFileSide): boolean {
  return side === 'ours'
    ? state === 'added_by_us' || state === 'deleted_by_them' || state === 'both_added' || state === 'both_modified'
    : state === 'added_by_them' || state === 'deleted_by_them' || state === 'deleted_by_us' || state === 'both_added' || state === 'both_modified';
}

export function acceptSideVerb(state: ConflictState, side: ConflictFileSide): AcceptFileSideVerb {
  if (side === 'ours' ? deletesOurs(state) : deletesTheirs(state)) {
    // The chosen side IS the deletion; only the engine's removal lane can
    // take it, and that lane rejects both-deleted.
    return removalPolicyAllowed(state) ? 'removal' : 'none';
  }
  // Not a deletion — but on the add-versus-nothing states the other side has
  // no stage at all (`from_stages`), so there is nothing to write either.
  return sideStageExists(state, side) ? 'content' : 'none';
}

/**
 * Mirror of `ConflictState::from_stages` (change.rs 406-418) on this side of
 * the wire: which state the given (ancestor, ours, theirs) stage presence is.
 * Exported for the gate tests; production reaches it through
 * {@link conflictStateOfContent}, which owns the wire-presence reading.
 */
export function conflictStateOfStages(ancestor: boolean, ours: boolean, theirs: boolean): ConflictState | undefined {
  return STAGE_TABLE[`${ancestor ? 1 : 0}${ours ? 1 : 0}${theirs ? 1 : 0}`];
}

/** The one table `from_stages` implements, keyed by the (ancestor, ours, theirs) stage bits. */
const STAGE_TABLE: Record<string, ConflictState | undefined> = {
  '100': 'both_deleted',
  '010': 'added_by_us',
  '001': 'added_by_them',
  '110': 'deleted_by_them',
  '101': 'deleted_by_us',
  '011': 'both_added',
  '111': 'both_modified',
  // No stage entry at all is "not unmerged", never a state — and it must not
  // be guessed from the other DTOs, because a missing `ours`/`theirs` here is
  // also how a delete/add arm legitimately arrives.
  '000': undefined,
};

/**
 * The engine's stage presence as the content read reports it:
 * `conflict_content` fills `base`/`ours`/`theirs` from the index stages and
 * leaves one out exactly when that stage is absent (core/src/app/session.rs,
 * `conflict_content`), so the three `null`/`undefined` checks below are the
 * same three bits `from_stages` matches on. `undefined` answers for the
 * all-absent shape, which is not a conflict at all.
 */
export function conflictStateOfContent(
  content: { base?: string | null; ours?: string | null; theirs?: string | null }
): ConflictState | undefined {
  return conflictStateOfStages(
    content.base !== undefined && content.base !== null,
    content.ours !== undefined && content.ours !== null,
    content.theirs !== undefined && content.theirs !== null,
  );
}

/**
 * The "Keep the Deletion" confirmation (the delete-versus-edit states `DU`/`UD`).
 *
 * The only conflict action whose result is a deleted working file, so it follows the
 * two rules this codebase applies to an irreversible delete prompt:
 * - the dialog names its targets. One file is named directly; several are named
 *   through {@link joinPaths} up to {@link DISCARD_PATHS_NAMED}, with the remainder
 *   counted — lib/editGuard.ts's close-tabs confirm, and for the same reason: a
 *   confirmation that says only "the selected files" asks the user to agree to a set
 *   they cannot check. The cap is a documented row window (`UPDATE_REPORT_MAX_ROWS`),
 *   not a display preference.
 * - it promises no undo and threatens no permanence. This write lane records nothing
 *   undoable (`DeletePaths`/`SaveResolution` deliberately stay out of the oplog,
 *   `core/src/app/session.rs` `mark_resolved`), so "this cannot be undone" would be
 *   wrong in the other direction: aborting the whole operation does bring the
 *   conflict back. The body states the one certain effect instead.
 *
 * The count in the plural body is the number of files the write will remove, which the
 * caller takes from the rows it hands to the engine — not from the selection size.
 */
export interface ResolveByRemovalConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  okButtonProps: { danger: true };
}

export function resolveByRemovalConfirmCopy(
  t: ConflictOpsTranslator,
  paths: readonly string[]
): ResolveByRemovalConfirmCopy {
  const single = paths.length === 1 ? paths[0] : undefined;
  let content: string;
  if (single !== undefined) {
    content = t('conflict.resolveByRemovalBody', { path: single });
  } else {
    const named = paths.slice(0, DISCARD_PATHS_NAMED);
    const rest = paths.length - named.length;
    const listed =
      rest > 0
        ? joinPaths(named, localeOf(t)) + ' ' + t('conflict.resolveByRemovalMore', { count: rest })
        : joinPaths(named, localeOf(t));
    content = t('conflict.resolveByRemovalBodyMany', { count: paths.length, paths: listed });
  }
  return {
    title: t('conflict.resolveByRemovalTitle'),
    content,
    okText: t('conflict.resolveByRemovalOk'),
    cancelText: t('context.cancel'),
    okButtonProps: { danger: true },
  };
}

/**
 * File-level Accept Yours / Accept Theirs (DESIGN.md 2.10.5 「文件级按钮需确
 * 认」). Every side word rides the KEY CHOICE (`classHint*` /
 * `batchScanSkipDecided*` precedent), never an interpolation — a locale can
 * then phrase its own side word without an English token leaking into the
 * sentence, and the only interpolation left is `{{path}}` (a file name, not
 * copy) and the engine's `{{count}}`.
 */
const ACCEPT_SIDE_KEYS: Record<ConflictFileSide, { title: string; body: string; binaryBody: string; damagedBody: string }> = {
  ours: {
    title: 'conflict.acceptOursTitle',
    body: 'conflict.acceptOursBody',
    binaryBody: 'conflict.acceptBinaryOursBody',
    damagedBody: 'conflict.acceptDamagedOursBody',
  },
  theirs: {
    title: 'conflict.acceptTheirsTitle',
    body: 'conflict.acceptTheirsBody',
    binaryBody: 'conflict.acceptBinaryTheirsBody',
    damagedBody: 'conflict.acceptDamagedTheirsBody',
  },
};

/**
 * The discard-confirm copy, per branch of what the engine says about the file
 * (see {@link runAcceptFileSideResolution} for who computes each input):
 * - `count` is the engine's own parsed block count (`conflictDetail.conflictCount`),
 *   so the dialog names HOW MUCH the other side loses in the unit the engine
 *   actually counts;
 * - binary files have no parseable blocks, so their body is count-free and
 *   says what is actually discarded (the whole other-side file version);
 * - damaged markers carry no trustworthy count, so that body refuses a number
 *   it cannot honour.
 * Every body ends on the undo truth: `saveResolution` is not oplog-recorded
 * (core has no `record_undo` on that path and `UndoKind` has no arm for it),
 * so the dialog must not promise an undo it cannot deliver.
 */
export interface AcceptFileSideConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  okButtonProps: { danger: true };
}

export function acceptFileSideConfirmCopy(
  t: ConflictOpsTranslator,
  side: ConflictFileSide,
  o: { path: string; binary: boolean; count: number; damaged: boolean },
): AcceptFileSideConfirmCopy {
  const keys = ACCEPT_SIDE_KEYS[side];
  const content = o.damaged ? t(keys.damagedBody) : o.binary ? t(keys.binaryBody) : t(keys.body, { count: o.count });
  return {
    title: t(keys.title, { path: o.path }),
    content,
    // The OK text re-words the action, not the loss: `discardOk` ('Discard')
    // would read as a discard-only dialog, while OK here takes the chosen side.
    okText: t(side === 'ours' ? 'conflict.chooseOurs' : 'conflict.chooseTheirs'),
    cancelText: t('context.cancel'),
    // The other side's content is gone for good (no undo lane exists), so the
    // affirmative button is dangerous — same rule as abortConfirmCopy.
    okButtonProps: { danger: true },
  };
}

/**
 * Confirm-dialog shape for the file-level Accept runners. `onCancel` is part
 * of the contract (AntD's `modal.confirm` fires it on the cancel button, the
 * mask and the X alike) because the runner awaits a terminal outcome and must
 * not stay pending after a dismissal.
 */
export interface AcceptFileSideConfirmOptions extends AcceptFileSideConfirmCopy {
  onOk: () => Promise<void>;
  onCancel: () => void;
}

/** The file a file-level Accept acts on. */
export interface ConflictFileSideTarget {
  repoId: string;
  path: string;
  side: ConflictFileSide;
  /**
   * The engine's state for this path, when the surface already knows it (the
   * commit row carries `ChangeDto.conflict`; the editor derives it from the
   * content read with {@link conflictStateOfContent}). Absent/null means
   * unverified — the runner then keeps the pre-gate content flow, with the
   * `sideMissing` refusal as the last-resort race guard it always was.
   */
  state?: ConflictState | null;
}

/**
 * The `'none'` guidance sentence: the engine-state hint says what the index
 * holds, `conflict.manualNeeded` says where the decision actually happens.
 * One composition here, reused by the runner's refusal and by every surface
 * that disables a side button — two surfaces joining the same two sentences
 * differently is exactly the drift this module exists to prevent. The state
 * hint carries no side word and `manualNeeded` is state-free, so this stays
 * honest for all four no-verb pairs without interpolating a side anywhere.
 */
export function acceptSideGuidance(t: ConflictOpsTranslator, state: ConflictState): string {
  return [t(conflictStateHintKey(state)), t('conflict.manualNeeded')].join(ROW_HINT_SEPARATOR);
}

/**
 * The conflict states among these rows for which "Mark resolved" is an
 * ambiguous click — the DU/UD family, and the reason is a measurement rather
 * than a taste. `markResolved` is the engine's `git add -A` lane
 * (`core/src/adapters/git2.rs` 3479-3501), and on a delete-versus-edit row
 * that write is measured to SUCCEED while silently picking the keep
 * direction: `.tmp/rmlane-1212/out4.log`, real merges on both arms —
 * `git add -A -- ':(literal)t.txt'` returns rc 0 with `ls-files -u` empty and
 * the index row `100644 <surviving blob> 0 t.txt`, file still on disk (cited
 * on `RepoSession::resolve_by_removal`, `core/src/app/session.rs` 5761-5777).
 * The user asked "this path is settled"; the engine answered "their edit
 * survives" (DU) or "our edit survives" (UD) without asking. Nothing errors —
 * which is exactly why the UI must gate: the refusal-shaped guards
 * (`conflict.removal_blocked` in `resolve_by_removal`) fence the *other*
 * direction, not this one.
 *
 * "Is this row in the DU/UD family" is NOT re-derived from a UI-side state
 * table here: `ChangeDto.removalAllowed` is the engine's own answer to exactly
 * that question (computed from `removal_policy`, and `types.ts` bans menus
 * testing `conflict` themselves for it), so the gate and the removal entry
 * cannot drift apart into one allowing deletion while the other silently
 * keeps a side. The states are returned, not booleans, because the hint must
 * name which versions survive; a row whose state the producing lane could not
 * name cannot arrive flagged removable (the DTO computes the flag FROM the
 * state, absent ⇒ false), so no named state is ever invented for one.
 *
 * The other five states stay ungated: `both_modified`/`both_added` stage the
 * text the user edited in the worktree (that IS their chosen resolution), and
 * the add-versus-nothing / both-deleted states have no surviving version for
 * `add -A` to silently promote.
 */
export function markResolvedAmbiguousStates(rows: readonly ChangeDto[]): ConflictState[] {
  const states: ConflictState[] = [];
  for (const row of rows) {
    if (row.kind !== 'conflict' || !row.removalAllowed) continue;
    const state = row.conflict;
    if (state === undefined || state === null) continue;
    if (!states.includes(state)) states.push(state);
  }
  return states;
}

/**
 * The disabled-hint sentence for the `mark-resolved` entry, composed the way
 * {@link acceptSideGuidance} composes its guidance — one composition here so
 * no surface joins the same sentences differently, and zero new copy on
 * purpose. The state hints are the words the row tooltip already shows (they
 * name which side deleted and which side survived, so no side word is
 * interpolated); the verbs name what to do instead, the same move
 * `sideEntryHint` makes in this very menu when a disabled side row points at
 * {@link acceptSideVerb}'s real verb. Which verbs are listed is derived from
 * the same table: the content side resolves with the matching
 * `resolveWith*` entry, and the removal direction — the reason the state is
 * ambiguous at all — with `context.resolveByRemoval`. Two ambiguous states in
 * one multi-selection join both hints and the union of verbs, deduped.
 */
export function markResolvedGuidance(t: ConflictOpsTranslator, states: readonly ConflictState[]): string {
  const verbs: string[] = [];
  const push = (key: string): void => {
    if (!verbs.includes(key)) verbs.push(key);
  };
  for (const state of states) {
    if (acceptSideVerb(state, 'ours') === 'content') push('context.resolveWithOurs');
    if (acceptSideVerb(state, 'theirs') === 'content') push('context.resolveWithTheirs');
    // Both gated states carry a removal direction by construction — it is the
    // same table (`removalPolicyAllowed`) that made the predicate select them.
    push('context.resolveByRemoval');
  }
  return [...states.map((state) => t(conflictStateHintKey(state))), ...verbs.map((key) => t(key))].join(ROW_HINT_SEPARATOR);
}

/**
 * Terminal outcome of {@link runAcceptFileSideResolution}: the host needs the
 * two success cases (the editor closes only when the write actually happened,
 * whichever verb it used) and must not invent one for the other four.
 */
export type AcceptFileSideOutcome = 'saved' | 'removed' | 'no-verb' | 'side-missing' | 'cancelled' | 'failed';

/**
 * File-level Accept Yours / Accept Theirs, behind an honest discard
 * confirmation (2.10.5 「文件级按钮需确认」; the per-block one-click buttons
 * deliberately keep no friction step and never route through here).
 *
 * The dialog's numbers come from the engine, never from a UI-side tally: the
 * runner first dispatches the read-only `conflictDetail` and reads
 * `conflictCount` — the blocks the engine parsed from the worktree text — so
 * "the other side loses N blocks" is what the parser actually found. Branches:
 * - damaged markers (`parseError`): the count is untrustworthy (engine truth:
 *   damaged text "used to parse into zero blocks and read as fully resolved"),
 *   so the dialog still asks, with the number-free damaged body;
 * - binary: no blocks exist, so the count-free body says the whole other-side
 *   version is discarded;
 * - zero parsed blocks with readable markers: nothing is discarded, so the
 *   file resolves without asking (a zero-loss dialog would train the user to
 *   click through real warnings);
 * - count > 0: only OK dispatches `saveResolution`; cancelling dispatches
 *   nothing beyond the read.
 *
 * When the target carries a state (see {@link ConflictFileSideTarget.state}),
 * {@link acceptSideVerb} gates the whole flow BEFORE any dialog is built, so
 * this runner can never ask a content-loss question for a state whose chosen
 * side is a deletion:
 * - `removal`: the engine's removal lane, behind
 *   {@link resolveByRemovalConfirmCopy} — the honest "the file will be deleted"
 *   dialog, not a "you lose N blocks" one;
 * - `none`: no dispatch at all; the state hint joined with
 *   `conflict.manualNeeded` says where the decision actually happens;
 * - `content`, and the unverified case: exactly the flow above, with the
 *   `sideMissing` refusal kept as the last-resort race guard it always was
 *   (the state is snapshot data; the file may have moved under it).
 *
 * `dispatch` is the test seam (BatchScanDialog's `runBatchScan` precedent):
 * production passes the real `api.dispatch`; the test spy collects commands
 * and proves a cancel never reaches a write.
 */
export async function runAcceptFileSideResolution(
  host: ConflictOpsHost,
  target: ConflictFileSideTarget,
  confirm: (options: AcceptFileSideConfirmOptions) => unknown,
  dispatch: (command: RepoCommand) => Promise<unknown> = (command) => api.dispatch(command),
): Promise<AcceptFileSideOutcome> {
  const { repoId, path, side, state } = target;
  host.setBusy(true);
  try {
    if (state !== undefined && state !== null) {
      const verb = acceptSideVerb(state, side);
      if (verb === 'none') {
        host.message.error(acceptSideGuidance(host.t, state));
        return 'no-verb';
      }
      if (verb === 'removal') {
        return await new Promise<AcceptFileSideOutcome>((resolve) => {
          let settled = false;
          const settle = (outcome: AcceptFileSideOutcome) => {
            if (!settled) {
              settled = true;
              resolve(outcome);
            }
          };
          // The deletion dialog owns this branch: the same copy and the same
          // danger rule as the menu's batch lane (resolveByRemovalConfirmCopy),
          // narrowed to this one file — which is also why no `conflictDetail`
          // read precedes it. There are no blocks to count when the result is
          // a deleted file.
          confirm({
            ...resolveByRemovalConfirmCopy(host.t, [path]),
            onOk: async () => {
              try {
                const snapshot = (await dispatch({ type: 'resolveByRemoval', repoId, paths: [path] })) as unknown as Snapshot;
                useAppStore.getState().applySnapshot(snapshot);
                host.message.success(host.t('conflict.saved'));
                await refreshRepoState(repoId);
                settle('removed');
              } catch (failure) {
                await reportFailure(host, repoId, failure);
                settle('failed');
              }
            },
            onCancel: () => settle('cancelled'),
          });
        });
      }
    }
    const detail = (await dispatch({ type: 'conflictDetail', repoId, path })) as ConflictDetailDto;
    const damaged = detail.parseError !== undefined && detail.parseError !== null;
    if (!damaged && !detail.binary && detail.conflictCount === 0) {
      return await writeSide(host, dispatch, target);
    }
    return await new Promise<AcceptFileSideOutcome>((resolve) => {
      let settled = false;
      const settle = (outcome: AcceptFileSideOutcome) => {
        if (!settled) {
          settled = true;
          resolve(outcome);
        }
      };
      confirm({
        ...acceptFileSideConfirmCopy(host.t, side, { path, binary: detail.binary, count: detail.conflictCount, damaged }),
        onOk: async () => {
          try {
            settle(await writeSide(host, dispatch, target));
          } catch (failure) {
            await reportFailure(host, repoId, failure);
            settle('failed');
          }
        },
        onCancel: () => settle('cancelled'),
      });
    });
  } catch (failure) {
    await reportFailure(host, repoId, failure);
    return 'failed';
  } finally {
    host.setBusy(false);
  }
}

/**
 * The write half of {@link runAcceptFileSideResolution}: fetch the side
 * content at OK time (the file may have changed since the dialog opened —
 * even a zero-count fast path must re-read, or a stale side would overwrite
 * newer text) and hand it to `saveResolution`, which also stages the file. A
 * missing side (delete/add or add/delete arm of the engine's stage read) is
 * the honest `sideMissing` refusal — same key the editor's binary lane used.
 */
async function writeSide(
  host: ConflictOpsHost,
  dispatch: (command: RepoCommand) => Promise<unknown>,
  target: ConflictFileSideTarget,
): Promise<AcceptFileSideOutcome> {
  const { repoId, path, side } = target;
  const content = (await dispatch({ type: 'conflictContent', repoId, path })) as ConflictContentDto;
  const text = side === 'ours' ? content.ours : content.theirs;
  if (text === undefined || text === null) {
    host.message.error(host.t('conflict.sideMissing'));
    return 'side-missing';
  }
  const snapshot = (await dispatch({ type: 'saveResolution', repoId, path, content: text })) as unknown as Snapshot;
  useAppStore.getState().applySnapshot(snapshot);
  host.message.success(host.t('conflict.saved'));
  await refreshRepoState(repoId);
  return 'saved';
}
