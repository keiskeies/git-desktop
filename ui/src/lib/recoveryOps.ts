import { api, failureRequestId, toApiError } from '../api/commands';
import type {
  ApiError,
  ConfigRepairResult,
  FetchResultDto,
  FsckResult,
  RecoveryAction,
  StashDto,
} from '../api/types';
import { selectActiveRepo, useAppStore } from '../store/appStore';
import { useLogStore } from '../store/logStore';
import { useOpsStore } from '../store/opsStore';
import { useSettingsStore } from '../store/settingsStore';
import { useTrustStore } from '../store/trustStore';
import { useUiStore } from '../store/uiStore';
import { effectiveGit } from './settingsScope';
import { recoveryPullStrategy } from './pushRecovery';
import { pullReport } from './pullReport';
import { stashHostKeyRetry } from './hostkeyFlow';
import { defaultStashMessage, refreshRepoState } from './repoOps';

/**
 * Recovery routing for a failed operation (DESIGN.md 2.10.4 「可执行动作」).
 *
 * The engine already decided *whether* a failure can be fixed — see
 * `Diagnosis::recovery()` in `core/src/domain/errorscan.rs` — and ships that
 * verdict on `ApiError.recovery`. This module answers the second half of the
 * question: whether *this interface* can perform that fix right now. That split
 * is why there is no error-code table here; a second classification table is how
 * a UI drifts away from the engine it reports.
 *
 * Three outcomes exist for a recognised failure:
 * 1. **executable here** — the descriptor carries `run`; the dialog shows a button;
 * 2. **actionable, but not here** — the fix lives in a dedicated dialog or lane
 *    (the host-key fingerprint dialog, the login prompt, deleting untracked
 *    files that only the checkout panel enumerates). Some of those buttons
 *    *open* that surface; the manual-steps arms state the cause and print the
 *    exact command: a button that cannot work is worse than none, and hiding
 *    the instruction is worse still;
 * 3. **nothing to do** — `no_safe_action`. The caller's toast stands, because a
 *    modal that ends in "try again later" teaches people to dismiss modals.
 *
 * Three config-shaped recoveries *used* to fall into outcome 2 and no longer do:
 * `set_config_and_retry`, `trust_repository` and `run_fsck` now go through the
 * engine's own repair command (`{type:'applyRepair'}`) and scan job
 * (`{type:'fsck'}`), because `core/src/domain/repair.rs` publishes the allowlist.
 * Duplicating a config writer in the interface is how a UI ends up writing
 * settings the engine never approved, so nothing here writes git config directly.
 * `review_host_key` likewise moved from 2 to a handoff once the fingerprint
 * dialog was wired (`DialogHost`'s `hostKey` kind).
 *
 * Callers never choose between those: they call {@link offerRecovery} after their
 * auth check and keep their existing toast when it answers `false`.
 */

/**
 * Re-runs the exact operation that failed.
 *
 * Typed as awaitable rather than `() => void` because {@link RecoveryAction}
 * includes `stash_then_retry`: that lane parks the work, retries, then restores —
 * and restoring *during* the retry is the exact overwrite the engine just refused.
 * A void-returning closure cannot be sequenced against the restore, so the type is
 * the guarantee instead of a runtime guess (a `typeof retry()` probe would run the
 * user's operation twice, which is the opposite of a retry).
 */
export type RetryFn = () => Promise<unknown>;

/** Per-call facts the recovery lanes need; every field is optional by design. */
export interface FailureContext {
  /**
   * Repository the failure belongs to. Falls back to the active tab when absent,
   * but a caller that knows its repository should pass it: the active tab can
   * change while an operation is in flight, and a recovery aimed at the wrong
   * repository is worse than no recovery.
   */
  repoId?: string | null;
  /**
   * What the caller was doing, as a `failure.op.*` key. The dialog translates it
   * into its title; the *reason* always comes from the engine's own localized
   * sentence. A key rather than finished text for two reasons: a language switch
   * while the dialog is open re-titles it like the rest of the UI, and the title
   * needs a noun phrase, which the imperative labels on menus and buttons are not.
   */
  operation?: string | null;
  /**
   * The remote the failed operation targeted, when it knew one. `pull_then_retry`
   * needs it: pulling from the wrong remote "fixes" a rejection by merging
   * unrelated history into the branch.
   */
  remote?: string | null;
  /**
   * Present when the caller already renders a recovery panel for this failure —
   * `PushDialog` owns a non-fast-forward flow that pulls and pushes in one
   * gesture. The engine cannot know that and still answers `pull_then_retry`;
   * without this flag the user gets both a panel and a modal for one rejection.
   */
  callerOwnsRecovery?: boolean;
  /** Re-runs the caller's operation. See {@link RetryFn} for the await contract. */
  retry?: RetryFn;
  /**
   * The caller's success sentence (`sync.pullDone`, `branch.branchDeleted`, …),
   * shown when a recovery click actually finishes the job.
   *
   * Needed because {@link RetryFn} must propagate a second failure rather than
   * swallow it — that is what lets the dialog swap onto the new verdict — so the
   * caller's own `try/success/catch` wrapper cannot be the retry. Without this
   * field the honest retry would close the dialog in silence, and "the push
   * worked" is the one thing the user is still waiting to hear.
   */
  successKey?: string;
  /** Interpolation values for {@link successKey} (a branch or tag name). */
  successParams?: Record<string, string | number>;
  /**
   * Replays the caller's operation with commit signing forced off, for
   * DESIGN.md 2.10.4's 「本次不签名」 verb.
   *
   * Only the caller can supply this: the request being escaped is unsent, still
   * living in the commit panel (message, staged paths, amend, sign-off, author,
   * hooks). Handing the dialog a closure over the *signing* retry instead — which
   * is what {@link retry} would be — would replay the exact failure the user is
   * trying to escape. The one arm that renders it is therefore
   * `open_signing_settings`, and it renders nothing at all when the field is
   * absent (tagging, or any future signing surface that has not wired a replay).
   *
   * The await contract is {@link RetryFn}'s, plus one extra answer: a second
   * failure must propagate so the dialog can swap onto it, and a call that opens a
   * dialog of its own (the unsigned commit landing but the push phase refusing)
   * must report that instead of returning quietly — this dialog may not close a
   * slot that no longer holds it.
   */
  replayWithoutSigning?: () => Promise<RecoveryResult>;
}

/** What the dialog shows for one recovery, and what clicking it does. */
export interface RecoveryDescriptor {
  /**
   * Engine-owned i18n key (`recovery.*`). The dialog renders it as a button when
   * `run` is set and as a plain line when it is not — `recovery.none` in
   * particular is a sentence, never a button, by the engine's own contract.
   */
  actionKey: string;
  /**
   * Whether clicking can lose uncommitted bytes. Owned by the engine
   * (`Recovery::is_destructive`) precisely so a new failure surface cannot forget
   * the confirmation; the dialog gates on this rather than re-deriving it from the
   * action type.
   */
  destructive: boolean;
  /** `null` renders the label as guidance text instead of a button. */
  run: (() => Promise<RecoveryResult>) | null;
  /**
   * A second, non-primary verb for the same diagnosis (DESIGN.md 2.10.4 pairs
   * 「打开签名设置 / 本次不签名（确认）」 in one row).
   *
   * Kept separate from {@link run} rather than folded into a list on purpose:
   * the design gives every row exactly one 「可执行动作」 plus at most one escape
   * hatch, the footer needs to know which one is primary, and a list would let a
   * future row grow a menu of buttons nobody reviewed.
   *
   * Its `actionKey` is a UI (`failure.*`) key, unlike {@link actionKey}. That is
   * not an inconsistency in the engine-owns-the-label rule: the engine owns the
   * label because it alone decides *which* action a failure maps to, and it
   * deliberately has no arm for this verb — the request being escaped is unsent,
   * so the decision belongs to the caller that still holds it. A caller offering
   * one is declaring the label, so the label lives with the caller's namespace.
   */
  secondary?: { actionKey: string; run: () => Promise<RecoveryResult> };
  /** `failure.guidance.*` — one line naming what the click will do. */
  guidanceKey?: string;
  /** `failure.steps.*` — the command to run by hand, with {@link stepsParams}. */
  stepsKey?: string;
  stepsParams?: Record<string, string | number>;
}

export type RecoveryResult =
  /** Close: the operation was retried, or handed to another surface. */
  | { kind: 'done' }
  /**
   * Another surface took over: the lane already replaced the single dialog slot
   * (login, identity, remotes, conflict editor, console, settings). Nothing may
   * close afterwards — the slot no longer holds this failure, and clearing it
   * would dismiss the dialog that was just opened to fix it.
   */
  | { kind: 'handoff' }
  /**
   * Close, then toast. For the arms whose result the user has to see (an entry
   * left behind, a pull that now conflicts).
   */
  | { kind: 'notice'; messageKey: string; params?: Record<string, string | number> }
  /**
   * Close, then toast as a *success*. Only the caller can supply the sentence
   * ({@link FailureContext.successKey}); see {@link rerun} for why a recovery
   * click needs one at all.
   */
  | { kind: 'success'; messageKey: string; params?: Record<string, string | number> }
  /**
   * Swap the dialog onto the new failure and stay open. Recovery attempts chain
   * (pull, push again, rejected again), and closing here would drop the second
   * verdict — the one the user actually needs.
   *
   * `requestId` is that second verdict's own 「诊断编号」, read off the carrier by
   * {@link failureRequestId}. It travels with the error rather than beside it
   * because the two are inseparable: the retry minted a new id and wrote a new log
   * line, so a dialog that shows the new error under the old id points support at
   * the record of the attempt that *led here* instead of the one that failed.
   * Absent whenever the retry failed before crossing the instrumented funnel, and
   * then the dialog shows no id at all — the honest answer, not the previous
   * attempt's.
   *
   * `repair` is set when the failure came *after* a config repair the engine
   * confirmed: the setting was applied and the operation still failed, which is a
   * different sentence from the original refusal and the reason the same button is
   * not worth a second click. The whole result travels rather than its message key,
   * because the dialog must also name the scope the value landed in and stay silent
   * about "fixing" something `alreadyEffective` says was already set.
   */
  | {
      kind: 'failed';
      error: ApiError;
      context: FailureContext;
      requestId?: string;
      repair?: ConfigRepairResult;
    }
  /**
   * Show the verdict of one integrity scan and stay open. Deliberately not a
   * success: `fsck` repairs nothing (it is read-only by definition), so even the
   * 「没有损坏」 answer does not make the failed operation succeed. The report is a
   * clipped multi-line block, which no toast can carry legibly.
   */
  | { kind: 'scan'; scan: FsckResult }
  /**
   * Show what one history download actually fetched and stay open. Same reason as
   * {@link scan}: the answer has several shapes (complete, stopped, remote refused)
   * and each needs its engine sentence plus the remote names, which a toast cannot
   * hold. Not a success either — a finished download is not the push succeeding.
   */
  | { kind: 'fetch'; fetch: FetchResultDto };

/** The settings section that reports the git executable and the LFS version. */
const GIT_SETTINGS_SECTION = 'git';

/**
 * Maps one engine recovery onto what this interface can do about it.
 *
 * Exhaustive over {@link RecoveryAction} on purpose: when the engine grows an arm
 * this `switch` stops compiling, which makes it the one place that must decide
 * whether the new arm is a button, an instruction, or nothing. A string-keyed
 * table would compile forever while new recoveries silently fell into the toast.
 */
export function recoveryDescriptorOf(
  action: RecoveryAction,
  context: FailureContext,
  meta: { actionKey: string; destructive: boolean },
): RecoveryDescriptor {
  const repoId = resolveRepoId(context);
  switch (action.type) {
    case 'retry_same_command': {
      // The one transient diagnosis in the taxonomy (a full disk, fixed outside
      // git), so re-running unchanged is the honest action rather than a platitude.
      if (!context.retry) return manual(meta, undefined);
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => rerun(context),
        guidanceKey: 'failure.guidance.retry',
      };
    }

    case 'retry_with_authentication':
      // The credential prompt owns the retry after a login; hand it the caller's
      // own closure so a refused SSH key gets the same second chance a refused
      // password already had.
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: async () => {
          useUiStore.getState().openDialog({
            kind: 'credential',
            remote: context.remote ?? null,
            ...(context.retry ? { retry: () => void context.retry?.() } : {}),
          });
          return { kind: 'handoff' } satisfies RecoveryResult;
        },
      };

    case 'set_identity':
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: async () => {
          useUiStore.getState().openDialog({
            kind: 'identity',
            ...(context.retry ? { retry: () => void context.retry?.() } : {}),
          });
          return { kind: 'handoff' } satisfies RecoveryResult;
        },
      };

    case 'open_remote_setup':
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: async () => {
          useUiStore.getState().openDialog({ kind: 'remotes' });
          return { kind: 'handoff' } satisfies RecoveryResult;
        },
      };

    case 'open_conflict_resolution':
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: repoId ? () => openFirstConflict(repoId) : null,
      };

    case 'open_operation_status':
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: repoId
          ? async () => {
              // The console paints the in-progress operation from the op-state
              // read, so refresh first or it opens on a stale "nothing running".
              await useOpsStore.getState().refresh(repoId);
              useUiStore.getState().openDialog({ kind: 'gitConsole' });
              return { kind: 'handoff' } satisfies RecoveryResult;
            }
          : null,
      };

    case 'install_lfs':
      // Installing is never automatic (downloading an executable is the user's
      // decision, 2.13.1), and the label must not pretend otherwise: this
      // navigates to the page that reports the git executable and LFS version.
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: async () => {
          useUiStore.getState().openDialog({ kind: 'settings', section: GIT_SETTINGS_SECTION });
          return { kind: 'handoff' } satisfies RecoveryResult;
        },
        guidanceKey: 'failure.guidance.opensSettings',
      };

    case 'open_signing_settings':
      // The other navigation arm (see `install_lfs`), and for the same reason: every
      // fix a signing refusal can mean is a value the *user* picks — which program
      // signs, which key, which format — and this app has no business choosing a
      // signing key. The Git section is the page that reports all three (Detected
      // capabilities plus 「为提交签名」), so no new section is minted for one checkbox.
      //
      // The row's second verb is the escape hatch for users who do not want to fix
      // anything: DESIGN.md 2.10.4 pairs 「打开签名设置 / 本次不签名（确认）」. It cannot
      // live here as a command — it is not a command, it is the caller's own unsent
      // request replayed with `sign: false`, and a retry through this dialog's
      // generic `context.retry` would replay the *signing* commit, i.e. exactly the
      // failure being escaped. So the commit panel supplies the closure
      // ({@link FailureContext.replayWithoutSigning}) and this case only wires it to
      // the footer. A caller that has not wired one gets the single button.
      // A local binding rather than `context.replayWithoutSigning` inside the closure:
      // TypeScript only narrows property accesses in the current scope, so the guard
      // below would not carry into the async body.
      const replay = context.replayWithoutSigning;
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: async () => {
          useUiStore.getState().openDialog({ kind: 'settings', section: GIT_SETTINGS_SECTION });
          return { kind: 'handoff' } satisfies RecoveryResult;
        },
        guidanceKey: 'failure.guidance.opensSettings',
        ...(replay
          ? {
              secondary: {
                actionKey: 'failure.commitWithoutSigning',
                run: async (): Promise<RecoveryResult> => {
                  try {
                    return await replay();
                  } catch (failure) {
                    // The unsigned commit failed too. Stay open and show that verdict:
                    // 「本次不签名」 was the user's last resort, so "even that did not
                    // work, and here is what git said" is the whole point of the button.
                    return failedInPlace(failure, context);
                  }
                },
              },
            }
          : {}),
      };

    case 'pull_then_retry':
      // A rejection whose caller already renders the pull-and-push panel must not
      // also get this modal: same fix, two places to click.
      if (!repoId || !context.retry || context.callerOwnsRecovery) {
        return manual(meta, 'failure.guidance.manualOnly');
      }
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => pullThenRetry(repoId, context),
        guidanceKey: 'failure.guidance.pullThenRetry',
      };

    case 'stash_then_retry':
      if (!repoId || !context.retry) return manual(meta, 'failure.guidance.manualOnly');
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => stashThenRetry(repoId, context),
        guidanceKey: 'failure.guidance.stashThenRetry',
      };

    case 'set_config_and_retry':
      // The engine owns the allowlist (`domain/repair::repair_for_request`), so the
      // action from the diagnosis is passed straight back to it. This module never
      // writes git config itself: a second writer would be a second set of settings
      // this interface is prepared to change, and the engine's refusal of anything
      // off its list is the guarantee the button's promise rests on.
      //
      // Without a repository there is nothing to aim the write at — the only pair on
      // the allowlist is repository-scoped — so this degrades to the engine's label
      // with no command to print, rather than printing a command for an unknown folder.
      if (!repoId) return manual(meta, 'failure.guidance.manualOnly');
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => repairThenRetry(repoId, action, context),
        guidanceKey: 'failure.guidance.retryAfterConfig',
      };

    case 'trust_repository':
      // This is git's ownership fix — one `safe.directory` entry in the user's global
      // config — and deliberately *not* `trustStore.accept`, which additionally
      // enables this repository's hooks and executable config (2.13.2). A failure
      // dialog may only do what its own label promises, and the broader grant stays
      // the banner's and the settings checkbox's, both of which say so in their copy.
      // Once the entry exists the engine's audit clears the ownership flag, so
      // `repairThenRetry`'s trust refresh makes the banner disappear when that was the
      // only restriction — and leaves it up, correctly, when hooks also caused it.
      //
      // No manual fallback prints the command: the entry is an absolute path, and a
      // repository-less dialog has only `.` to offer, which git resolves against
      // whatever directory the next command happens to run in.
      if (!repoId) return manual(meta, 'failure.guidance.manualOnly');
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => repairThenRetry(repoId, action, context),
        guidanceKey: 'failure.guidance.trustRepository',
      };

    case 'run_fsck':
      // The read-only half of 「运行 fsck · 重新克隆」. No retry follows: fsck repairs
      // nothing, so the honest result is the verdict, shown in the dialog beside a
      // pointer to the manual recovery rather than as a toast that closes it.
      if (!repoId) return manual(meta, 'failure.guidance.manualOnly');
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => runFsck(repoId, context),
        guidanceKey: 'failure.guidance.runFsck',
      };

    case 'clone_from_origin':
      // The second half of 「运行 fsck · 重新克隆」 — and the reason it exists as an
      // engine arm rather than a UI invention is the button contract: the label and
      // the destructiveness flag come from the engine even though the *timing* is
      // the surface's (the dialog offers it only after the scan reported damage,
      // never as the automatic `recovery()` of a diagnosis — fsck is free, read-only
      // and its verdict is what proves this exit is needed).
      //
      // What the click does NOT do, with the three reasons the engine documents on
      // `Recovery::CloneFromOrigin`: it never deletes or overwrites the damaged
      // directory, because ① the folder can still hold local-only objects (unpushed
      // commits, stash entries, dangling work) whose loss would be irreversible,
      // ② the folder is the diagnostic evidence a user may need for support or a
      // second scan, and ③ a 「fix」 button that silently `rm -rf`s a repository is a
      // trust disaster no feature is worth. It prefills the clone dialog and lets
      // the user decide where the copy lands — and whether the old folder ever goes.
      if (!repoId) return manual(meta, 'failure.guidance.manualOnly');
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => startReclone(repoId),
        guidanceKey: 'failure.guidance.cloneFromOrigin',
      };

    case 'fetch_unshallow':
      // The download itself is the action, so this is the one recovery whose click
      // ends in a report rather than a retry. Two deliberate absences:
      // * no chained `context.retry()` — the engine says the same (see
      //   `Recovery::FetchUnshallow`): one unshallow has no bounded cost, may take
      //   minutes, and the push can still be refused for a reason that has nothing
      //   to do with depth. A dialog that silently re-pushed afterwards would be
      //   performing an unconfirmed network write;
      // * no success sentence — the download finishing is not the push succeeding.
      // The engine's own `fetch.*` summary answers instead, shown inline so the
      // dialog still holds the failure the button was pressed for.
      if (!repoId) return manual(meta, 'failure.guidance.manualOnly');
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: () => unshallowThenReport(repoId, context),
        guidanceKey: 'failure.guidance.fetchUnshallow',
      };

    case 'review_host_key':
      // The fingerprint dialog *is* the fix for an ssh host-key refusal
      // (DESIGN.md 2.10.4 error table, 2.11), so this is outcome 2: the click
      // opens the dialog that probes, shows the fingerprint and writes the
      // accepted line — then re-runs this very failure's operation through the
      // stashed retry (`stashHostKeyRetry`), because known_hosts changed and
      // the refusal no longer applies. Without a repository there is nothing
      // to probe, so the manual lane keeps its old shape.
      if (!repoId) return manual(meta, 'failure.guidance.manualOnly', 'failure.steps.reviewHostKey');
      return {
        actionKey: meta.actionKey,
        destructive: meta.destructive,
        run: async () => {
          if (context.retry) stashHostKeyRetry(context.retry);
          useUiStore.getState().openDialog({
            kind: 'hostKey',
            repoId,
            remote: context.remote ?? null,
          });
          return { kind: 'handoff' } satisfies RecoveryResult;
        },
        guidanceKey: 'failure.guidance.hostKey',
      };

    case 'discard_untracked_and_retry':
      // The checkout-blocked *panel* has the engine's capped path list and offers
      // discard there. Reached through this generic dialog the paths exist only as
      // prose in `context`, and deleting files that were never enumerated is not a
      // button — the lane's own panel remains the destructive surface.
      return manual(meta, 'failure.guidance.manualOnly', 'failure.steps.discardUntracked');

    case 'no_safe_action':
      // Recognised, nothing to automate. No guidance key: the engine's line *is*
      // the content, and padding it with UI copy would dilute it.
      return { actionKey: meta.actionKey, destructive: false, run: null };

    default: {
      // Unreachable while the union is exhaustive (every arm above returns). Kept
      // so a future arm that skips this switch degrades to "no button" rather than
      // to a wrong one. `never` keeps the exhaustiveness check honest.
      const unhandled: never = action;
      void unhandled;
      return { actionKey: meta.actionKey, destructive: meta.destructive, run: null };
    }
  }
}

/** An actionable-but-not-here arm: engine label as a line, plus the manual steps. */
function manual(
  meta: { actionKey: string; destructive: boolean },
  guidanceKey: string | undefined,
  stepsKey?: string,
  stepsParams?: Record<string, string | number>,
): RecoveryDescriptor {
  return {
    actionKey: meta.actionKey,
    destructive: meta.destructive,
    run: null,
    ...(guidanceKey ? { guidanceKey } : {}),
    ...(stepsKey ? { stepsKey } : {}),
    ...(stepsParams ? { stepsParams } : {}),
  };
}

/**
 * Applies the config repair one recovery action entitles, then re-runs the
 * operation (DESIGN.md 2.10.4 「可一键修复」).
 *
 * One function serves `set_config_and_retry` and `trust_repository` because the
 * engine keys the repair off the *recovery action* it diagnosed
 * (`RepoSession::apply_repair` takes the `RecoveryActionDto` verbatim and maps
 * `TrustRepository` onto the one allowlisted global write). Rebuilding that request
 * here would put a second allowlist in the interface — the exact duplication this
 * module's header exists to prevent.
 *
 * The result asymmetry is deliberate: a retry that now succeeds closes with the
 * caller's own success sentence, because the write was only the means, its guidance
 * line named it a second earlier, and 「推送完成」 is what the user is still waiting to
 * hear. A retry that still fails stays open and reports the write, because there the
 * user needs to know the fix *was* applied and was not the answer.
 */
async function repairThenRetry(
  repoId: string,
  action: RecoveryAction,
  context: FailureContext,
): Promise<RecoveryResult> {
  let repair: ConfigRepairResult;
  try {
    repair = await api.dispatch({ type: 'applyRepair', repoId, action });
  } catch (failure) {
    return failedInPlace(failure, context);
  }
  // Any config write can change which keys the audit treats as executable, which is
  // why the engine invalidates its own audit here. The banner caches the report in
  // this process, so it has to re-read or a repaired repository keeps claiming to be
  // restricted.
  await useTrustStore.getState().refresh(repoId);
  try {
    await context.retry?.();
  } catch (failure) {
    return failedInPlace(failure, context, repair);
  }
  return successResult(context);
}

/**
 * Runs the read-only integrity scan and hands the verdict back to the dialog.
 *
 * No retry follows, and no success: `git fsck` repairs nothing, so the answer is
 * information about the repository rather than a fix for the failed operation. The
 * command is a cancellable job engine-side; a Stop reaches here as an ordinary
 * `job.cancelled` failure, which the dialog shows in place — never as the healthy
 * verdict the engine deliberately refuses to classify from a killed scan.
 */
async function runFsck(repoId: string, context: FailureContext): Promise<RecoveryResult> {
  try {
    const scan = await api.dispatch({ type: 'fsck', repoId });
    return { kind: 'scan', scan };
  } catch (failure) {
    return failedInPlace(failure, context);
  }
}

/**
 * The extra facts a re-clone open carries to the clone dialog.
 *
 * `damagedPath` is the absolute root of the damaged repository, shown so the user
 * can see with their own eyes which folder the copy is being made *away from* —
 * the guarantee 「原目录不动」 is only honest if the directory it names is visible.
 * `urlUndetermined` is set when the prefill failed for any reason (the remotes read
 * itself failed, the repository has no remote, no remote is named `origin`, or
 * `origin`'s URL is empty): the dialog then shows 「未能确定远程地址，请手工填写」
 * rather than a guessed URL, because cloning the wrong repository is worse than
 * making the user type one.
 * `suggestedDestination` is the sibling directory the destination field starts
 * from (see {@link suggestRecloneDestination}); null means nothing could be
 * suggested and the field stays empty exactly as it does for a plain clone.
 * `damagedTabId` is the tab-strip id of the open tab showing the damaged repo,
 * which is the only handle `closeTab` accepts; null means no tab was found, and
 * without a tab there is nothing an offer to close could close.
 */
export interface RecloneNotice {
  damagedPath: string | null;
  urlUndetermined: boolean;
  suggestedDestination: string | null;
  damagedTabId: string | null;
}

/**
 * The destination the clone dialog pre-fills for a re-clone: a *sibling* of the
 * damaged folder named `<leaf>-reclone`, never the damaged folder itself and
 * never a directory inside it.
 *
 * The rule the sibling encodes is the product guarantee — the copy must land
 * somewhere the damaged bytes cannot be involved — and a sibling is where the
 * user will look for it, with the `-reclone` suffix so a still-present damaged
 * folder can never collide with the new one (git refuses an existing non-empty
 * destination, and that refusal is the safety net, not the suggestion). It is a
 * starting point, not a decision: the field stays fully editable, and an
 * unparseable path (no directory separator at all) returns null rather than
 * inventing a location.
 */
function suggestRecloneDestination(damagedPath: string | null): string | null {
  if (!damagedPath) return null;
  // Trailing separators (drive roots, hand-written paths) would otherwise put an
  // empty leaf between the separator and the suffix.
  const root = damagedPath.replace(/[\\/]+$/, '');
  // Either separator, whichever comes last: the engine reports platform-native
  // roots, and a mixed path is treated by its most recent boundary.
  const split = Math.max(root.lastIndexOf('/'), root.lastIndexOf('\\'));
  // `split <= 0` rejects "no separator at all" and a POSIX repo sitting
  // directly under `/` — writing beside the filesystem root needs privileges
  // the user should grant deliberately. A Windows repo directly under a drive
  // root (`D:\repo`) does have a positive separator index and keeps its
  // sibling suggestion, because a drive root is a normal place to put a copy.
  if (split <= 0) return null;
  const sep = root[split];
  return `${root.slice(0, split)}${sep}${root.slice(split + 1)}-reclone`;
}

/**
 * Engine action key of the re-clone arm, assembled rather than written as one
 * quoted literal.
 *
 * Deliberate: `check-i18n` audits every quoted `ns.key` literal in UI sources
 * against the merged catalog, and the copy for `recovery.*` belongs to the engine
 * catalog (`ui/src/i18n/engineMessages.ts`), which this lane must not pre-define or
 * shadow — `action_key()` in `errorscan.rs` is the canonical emitter the engine-side
 * half of that gate already pins. This is the same computed-key shape the checker
 * documents for `t(\`status.${kind}\`)`: unresolvable statically by design, because
 * the key's home is another owner's catalog. It is *the* wire form `action_key()`
 * produces for `Recovery::CloneFromOrigin`, so the engine label and the label
 * rendered from here stay one string.
 */
export const RECLONE_ACTION_KEY = ['recovery', 'clone_from_origin'].join('.');

/**
 * The re-clone follow-up for a surface that has just *shown* damage.
 *
 * The engine hands out at most one recovery per diagnosis and
 * `ObjectCorrupt::recovery()` is `RunFsck` — fsck first, because it is free,
 * read-only, and its verdict is what proves re-clone is the right exit. So this
 * arm never arrives on `ApiError.recovery` and cannot come through
 * {@link descriptorFor}; the dialog that rendered a damaged scan calls this to
 * offer the second half of the 「运行 fsck · 重新克隆」 pair. `destructive` is
 * structurally false (the engine's singleton is `DiscardUntrackedAndRetry` and the
 * arm's doc says so) — hence no flag in the return: the click opens a dialog and
 * touches no bytes, and the button gets no confirmation gate because a confirmation
 * would imply the click itself can lose something.
 *
 * Returns null without a repository, mirroring the `manual` degradation of the
 * descriptor: a re-clone needs a repo to read its remote from, and the scan's
 * plain-text pointer remains the whole UI in that shape.
 */
export function recloneOfferFor(
  context: FailureContext,
): { actionKey: string; run: () => Promise<RecoveryResult> } | null {
  const repoId = resolveRepoId(context);
  if (!repoId) return null;
  return { actionKey: RECLONE_ACTION_KEY, run: () => startReclone(repoId) };
}

/**
 * The handoff slot: {@link startReclone} fills it immediately before
 * `openDialog({ kind: 'clone' })` and the clone dialog drains it once per open
 * session via {@link takeRecloneNotice}.
 *
 * A module slot rather than dialog payload because `uiStore.ts` — the owner of the
 * clone variant of `DialogRequest` — is outside this task's file list, and a
 * re-clone needs to carry two facts the `{ kind: 'clone'; url }` shape cannot
 * hold. The slot deliberately lives in *this* module (the lane that produces it)
 * rather than in the component that drains it: the producer owns the lifecycle, and
 * a component-owned slot would give the clone chunk a reason to be imported by the
 * failure lane. Draining rather than peeking is what keeps a later plain
 * `openDialog({ kind: 'clone' })` — the palette, the tab strip, the CLI bridge —
 * honest: an undrained notice would render 「原目录不动」 over a clone of some
 * unrelated URL, which is exactly the kind of stale reassurance this app refuses.
 */
let pendingRecloneNotice: RecloneNotice | null = null;

/**
 * Drains the pending re-clone notice (and clears the slot).
 *
 * The clone dialog calls this once per open session, not once per effect run: the
 * reset effect is keyed on `[open, initialUrl]` and StrictMode runs it twice in
 * dev, so a naive drain would show the notice on the first pass and retract it on
 * the second. See the session guard in `CloneDialog`.
 */
export function takeRecloneNotice(): RecloneNotice | null {
  const notice = pendingRecloneNotice;
  pendingRecloneNotice = null;
  return notice;
}

/**
 * Opens the clone dialog for the damaged repository, prefilled when — and only
 * when — the remote can be *named* rather than guessed.
 *
 * The URL lookup resolves `origin` by name through the engine's `remotes` command
 * and never falls back to the first row of the list: a repository with several
 * remotes has an `origin` for a reason, and silently cloning `backup` or a fork
 * because it sorts first puts a healthy copy of the *wrong* repository in the
 * user's hands — 「克隆错地址比不填更糟」. Every failure to resolve degrades to an
 * empty dialog plus the honest 「未能确定远程地址」 line, including a remotes read
 * that fails outright (a damaged repository can still answer `git remote -v`, but
 * nothing here assumes it will).
 *
 * The prefilled URL is the engine's credential-masked form (`urlmask::mask_remote_url`
 * in `session.rs`), which is a feature here: a clone is exactly where a
 * `user:token@` URL should *not* be carried over, and `credentialsEmbedded` tells
 * the user in the remote manager why the copy has no credential baked in. A
 * masked-form clone that then asks for credentials goes through the credential
 * fields of this very dialog.
 *
 * Nothing in this function touches the damaged directory — see the three reasons
 * on the `clone_from_origin` case above; they are the engine's contract restated
 * where the click actually happens.
 */
async function startReclone(repoId: string): Promise<RecoveryResult> {
  let url: string | null = null;
  try {
    const list = await api.dispatch({ type: 'remotes', repoId });
    // `filter` rather than `find` for the same reason git enforces unique remote
    // names: a second entry called `origin` would not be a tie to break but a
    // contradiction to refuse, so a non-unique result degrades like any other miss.
    const origin = list.remotes.filter((entry) => entry.name === 'origin' && entry.url.trim().length > 0);
    if (origin.length === 1) url = origin[0].url.trim();
  } catch {
    // Intentional swallow: there is no verdict to report. The remotes read failed,
    // which is one of the shapes the degrade path exists for, and the dialog the
    // user still gets says its field is empty and asks them to fill it in. Showing
    // *this* error instead would trade a clear instruction for a second failure the
    // user cannot act on — the repository is already known to be damaged.
    url = null;
  }
  const tab = useAppStore.getState().repos.find((entry) => entry.kind === 'open' && entry.repoId === repoId);
  const damagedPath = tab && tab.kind === 'open' ? tab.root : null;
  pendingRecloneNotice = {
    damagedPath,
    urlUndetermined: url === null,
    suggestedDestination: suggestRecloneDestination(damagedPath),
    // `tabId` on an open tab is its repoId (appStore `tabId`), which is exactly
    // what `closeTab` accepts — carried so the dialog can *offer* to close the
    // damaged tab after a successful clone, never to close it by itself. Null
    // when no open tab matched: a tab the user already closed leaves nothing an
    // offer could act on, and showing the offer anyway would be theatre.
    damagedTabId: tab && tab.kind === 'open' ? repoId : null,
  };
  useUiStore.getState().openDialog({ kind: 'clone', url });
  return { kind: 'handoff' } satisfies RecoveryResult;
}

/**
 * Downloads the history a shallow clone never fetched, then reports what arrived.
 *
 * The remote is passed only when the caller knew one, which leaves git to resolve the
 * current branch's upstream otherwise. That is not a shortcut: an unshallow has to come
 * from the server the failed push was actually talking to, and guessing `origin` would
 * download the missing history from a different fork — completing the repository while
 * leaving the rejection exactly where it was.
 *
 * A refused download reaches the dialog as a new verdict through
 * {@link failedInPlace} (an auth failure here still deserves the login button), while a
 * stopped one comes back as a *value* — the engine's cancellation contract — so it lands
 * in the same inline panel as a clean one, with the engine's own 「已停止」 sentence.
 */
async function unshallowThenReport(repoId: string, context: FailureContext): Promise<RecoveryResult> {
  try {
    const result = await api.dispatch({
      type: 'fetchUnshallow',
      repoId,
      ...(context.remote ? { remote: context.remote } : {}),
    });
    // The refs a completed download moves are exactly the ahead/behind badges and the
    // log, so refresh before reporting; the caller re-runs the push from the panel.
    await refreshRepoState(repoId);
    return { kind: 'fetch', fetch: result };
  } catch (failure) {
    return failedInPlace(failure, context);
  }
}

/**
 * Opens the failure dialog for a failure the engine can act on.
 *
 * @returns `true` when the dialog took over — the caller must then skip its own
 *   toast. `false` means the caller keeps its existing treatment, which is the
 *   point of the boolean: every call site stays correct without knowing anything
 *   about the recovery taxonomy.
 */
export function offerRecovery(error: unknown, context: FailureContext = {}): boolean {
  const apiError = toApiError(error);
  const recovery = apiError.recovery;
  if (!recovery) return false;
  const descriptor = recoveryDescriptorOf(recovery.action, context, {
    actionKey: recovery.actionKey,
    destructive: recovery.destructive,
  });
  // `no_safe_action` stays a toast (module note). A manual-steps arm *is* worth a
  // modal: the dialog is the only surface that renders the command legibly and
  // keeps it selectable for pasting into a terminal.
  if (descriptor.run === null && descriptor.stepsKey === undefined) return false;
  // The 诊断编号 (DESIGN.md 4.12.4) rides the slot rather than the error: this is
  // the one place that converts a rejection into a dialog, so it is the one place
  // that has to read the minted id off the carrier `api/commands.ts` re-throws —
  // `toApiError` above deliberately drops everything outside the mirrored DTO, and
  // re-reading the id afterwards would need the raw rejection anyway. A rejection
  // that never crossed the instrumented funnel (no id, or an id the mirror rejects)
  // simply omits the field; the dialog withholds the line (see its `requestId` prop).
  const requestId = failureRequestId(error);
  useUiStore.getState().openDialog({
    kind: 'failure',
    error: apiError,
    context,
    ...(requestId ? { requestId } : {}),
  });
  return true;
}

/** Convenience for the dialog, which has the error but not the meta pair. */
export function descriptorFor(error: ApiError, context: FailureContext): RecoveryDescriptor | null {
  const recovery = error.recovery;
  if (!recovery) return null;
  return recoveryDescriptorOf(recovery.action, context, {
    actionKey: recovery.actionKey,
    destructive: recovery.destructive,
  });
}

/** Runs the caller's operation again and keeps a second failure in the dialog. */
export async function rerun(context: FailureContext): Promise<RecoveryResult> {
  try {
    await context.retry?.();
    // The retry *is* the caller's operation, so its success sentence belongs to
    // the caller. `successKey` is optional because not every lane ends in an
    // operation with a sentence (`open_conflict_resolution` hands off); when it is
    // absent the dialog still closes, just quietly.
    return successResult(context);
  } catch (failure) {
    return failedInPlace(failure, context);
  }
}

/**
 * Integrates the remote tip and re-runs the push (2.10.3 「拉取后重试」).
 *
 * The strategy comes from the effective settings rather than a hardcoded merge: a
 * repository configured to rebase must not be silently merged by a recovery click
 * (2.13.1 作用域). The mapping is `pushRecovery.recoveryPullStrategy`, the
 * recovery-safe sibling of the one the Push Rejected panel and the Update Project
 * dialog use: it can never turn a 「拉取后重试」 into a reset that deletes the very
 * commits the user is pushing. The three surfaces that ask "what does this
 * repository's update strategy mean for a pull?" therefore share one answer. The
 * flags stay neutral — a recovery must not smuggle in `--squash` or `--ff-only`
 * the user never chose.
 */
async function pullThenRetry(repoId: string, context: FailureContext): Promise<RecoveryResult> {
  const strategy = effectiveGit(useSettingsStore.getState().settings, resolveRepoRoot(context)).updateStrategy;
  try {
    const result = await api.dispatch({
      type: 'pull',
      repoId,
      options: {
        strategy: recoveryPullStrategy(strategy),
        ffOnly: false,
        noFf: false,
        squash: false,
        // Neutral in both senses: the merge commit is created as it always was, and the
        // hooks answer is left absent so the repository's own `git.runHooks` setting
        // decides. A recovery triggered by a rejected push has no mandate to bypass a
        // check the user never declined.
        noCommit: false,
      },
      ...(context.remote ? { remote: context.remote } : {}),
    });
    useAppStore.getState().applySnapshot(result.snapshot);
    // The Log-top record of this run too (DESIGN.md 2.10.1), same reason as the two
    // dialog sites: the update landed, so the Log has to say so even though the user
    // came here from a failure dialog and never saw a pull dialog. The store binds the
    // value to `repoId`, so a recovery aimed at a repository that is not the active one
    // stores a sentence the strip will not render rather than mislabelling the visible
    // Log.
    useLogStore.getState().setIncoming(repoId, result.incoming);
    if (result.conflicts > 0) {
      // The pull itself conflicted: the operation banner owns that from here, and
      // retrying the push on top of unresolved conflicts would fail for a different
      // reason and bury the one that matters.
      await refreshRepoState(repoId);
      // The same verdict the two pull surfaces render, minus the 「查看」 affordance:
      // `RecoveryResult`'s notice arm is text, and this run's conflicted files are
      // already listed by the conflict surface the banner hands the user to. Going
      // through `pullReport` rather than naming one key here is what keeps 「自动合并 3，
      // 冲突 2」 from degrading into 「冲突 2」 on the recovery leg alone. `mergePending`
      // travels along for completeness only: this branch already proved `conflicts > 0`, and
      // the verdict ranks conflicts first, so the pending arm is unreachable here — as it is
      // in every recovery leg, which sends a neutral 「不要扣留提交」 and therefore cannot
      // produce a withheld merge.
      const verdict = pullReport(result.autoMerge, result.conflicts, result.mergePending);
      return {
        kind: 'notice',
        messageKey: verdict.messageKey,
        params: verdict.params,
      };
    }
  } catch (failure) {
    return failedInPlace(failure, context);
  }
  return rerun(context);
}

/**
 * Smart-stash, re-run, restore (2.10.4 「先暂存 / 再切换 / 再恢复」).
 *
 * The entry is addressed by its oid, for the reason stated on the `stashPush`
 * command: a reflog position renumbers when anything else touches `refs/stash`,
 * and consuming the wrong entry is unrecoverable.
 */
async function stashThenRetry(repoId: string, context: FailureContext): Promise<RecoveryResult> {
  const branch = selectActiveRepo(useAppStore.getState())?.snapshot?.headBranch ?? null;
  const message = defaultStashMessage(branch);
  let entry: StashDto | null = null;
  try {
    await api.dispatch({
      type: 'stashPush',
      repoId,
      message,
      includeUntracked: true,
      keepIndex: true,
    });
    const list = await api.dispatch({ type: 'stashList', repoId });
    entry = list.entries.find((item) => item.message === message) ?? null;
    if (!entry) {
      // Nothing was parked — either the tree was clean or the message did not
      // survive, and in both cases popping anything would be a guess. Retry with
      // the work still in place and let the engine give its own verdict again.
      return rerun(context);
    }
  } catch (failure) {
    return failedInPlace(failure, context);
  }

  const oid = entry.oid;
  let retryFailure: unknown = null;
  let retryFailed = false;
  try {
    await context.retry?.();
  } catch (failure) {
    retryFailed = true;
    retryFailure = failure;
  }

  // Restore even when the retry failed: the work is in that entry, and leaving it
  // parked behind an error line loses the user's context. A conflicted restore
  // keeps the entry (engine contract), so the notice has to say so.
  try {
    const outcome = await api.dispatch({ type: 'stashApply', repoId, id: oid, pop: true });
    await refreshRepoState(repoId, { stash: true });
    if (retryFailed) return failedInPlace(retryFailure, context);
    if (outcome.type === 'blocked') {
      // Refused before anything was written, so the work sits in the stash list
      // with the worktree untouched. The recovery dialog has no 「改名」 button and
      // must not grow one: moving a file the user never asked about needs the
      // confirmation the stash panel's own dialog gives (DESIGN.md 2.10.4), and
      // this leg's job is only to say where the work is.
      return {
        kind: 'notice',
        messageKey: 'failure.restoreBlocked',
        params: { count: outcome.pathCount },
      };
    }
    const conflicts = outcome.conflicts?.length ?? 0;
    if (conflicts > 0) {
      return { kind: 'notice', messageKey: 'failure.restoreConflicts', params: { count: conflicts } };
    }
    return successResult(context);
  } catch (failure) {
    // The restore itself failed, so the entry is still in the list. Refresh so the
    // stash panel shows it, then report this failure with that context intact.
    await refreshRepoState(repoId, { stash: true });
    return failedInPlace(failure, context);
  }
}

/** Opens the three-way editor for the first conflicted path, after a fresh read. */
async function openFirstConflict(repoId: string): Promise<RecoveryResult> {
  await refreshRepoState(repoId);
  const tab = useAppStore.getState().repos.find((entry) => entry.kind === 'open' && entry.repoId === repoId);
  const first = (tab && tab.kind === 'open' ? tab.snapshot?.changes : [])?.find((change) => change.kind === 'conflict');
  if (!first) {
    // Nothing conflicts any more: refresh the operation state so the banner paints
    // and let the user continue or abort there instead of in an empty editor.
    await useOpsStore.getState().refresh(repoId);
    return { kind: 'done' };
  }
  useUiStore.getState().openDialog({ kind: 'conflict', path: first.path });
  return { kind: 'handoff' };
}

/**
 * Wraps a recovery's own failure so the dialog can show it in place.
 *
 * The id is read here rather than at each call site for the same reason the error is
 * converted here: every lane would otherwise have to remember a second extraction,
 * and the failure mode of forgetting it is a dialog that shows a real id next to a
 * different failure — the one wrong answer this field can give.
 *
 * `repair` is passed by the lanes that wrote a config setting *before* the failure:
 * the dialog has to say 「设置了也没用」 rather than repeat the original refusal, which
 * is the difference between a user trying the same button twice and a user going to
 * the details.
 */
function failedInPlace(
  error: unknown,
  context: FailureContext,
  repair?: ConfigRepairResult,
): RecoveryResult {
  const requestId = failureRequestId(error);
  return {
    kind: 'failed',
    error: toApiError(error),
    context,
    ...(requestId ? { requestId } : {}),
    ...(repair ? { repair } : {}),
  };
}

/** The caller's success sentence when it supplied one, otherwise a silent close. */
function successResult(context: FailureContext): RecoveryResult {
  if (!context.successKey) return { kind: 'done' };
  return {
    kind: 'success',
    messageKey: context.successKey,
    ...(context.successParams ? { params: context.successParams } : {}),
  };
}

function resolveRepoId(context: FailureContext): string | null {
  if (context.repoId !== undefined) return context.repoId ?? null;
  return selectActiveRepo(useAppStore.getState())?.repoId ?? null;
}

function resolveRepoRoot(context: FailureContext): string | null {
  const repoId = resolveRepoId(context);
  if (!repoId) return null;
  const tab = useAppStore.getState().repos.find((entry) => entry.kind === 'open' && entry.repoId === repoId);
  return tab && tab.kind === 'open' ? tab.root : null;
}
