import { useEffect, useRef, useState } from 'react';
import { App as AntApp, Button, Modal, Radio } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { PullOptions, PullStrategy, UpdateOptionsDto, UpdatePreviewDto, UpdateResultDto } from '../../api/types';
import { useAppStore, selectActiveRepo } from '../../store/appStore';
import { useLogStore } from '../../store/logStore';
import { useSettingsStore } from '../../store/settingsStore';
import { effectiveGit } from '../../lib/settingsScope';
import { concreteStrategy } from '../../lib/pushRecovery';
import { offerCredentialLogin } from '../../lib/authOps';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { offerRecovery } from '../../lib/recoveryOps';
import { pullMessageApi } from '../../lib/pullReport';
import { reportUpdate, selectableCandidateBranches, updateExceptList } from '../../lib/updateReport';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';

export interface UpdateProjectDialogProps {
  open: boolean;
  remote: string | null;
  branch: string | null;
  onClose: () => void;
}

/**
 * Update Project (DESIGN.md 2.9.7): a pull plus two questions — 「是否 stash 本地变更」 and
 * 「是否清理已删除分支」.
 *
 * Both extra answers are driven by `updatePreview` rather than by the stores the dialog opened
 * with, because both decide what gets destroyed: the park moves uncommitted work somewhere the
 * user cannot see, and the cleanup deletes branches. The engine reads both halves from one
 * snapshot, so the numbers cannot disagree with the change tree, and the candidate rows carry the
 * engine's own refusals (protected, checked-out) instead of a second implementation of the
 * protected-branch rule (D34: the plan is computed once, consumers render it).
 *
 * The preview is a read, not a job: it needs no progress surface and cannot be cancelled.
 *
 * When a pull is impossible, the preview's failure disables the two extra checkboxes and offers a
 * retry — it never disables the pull itself. Blocking the core action because an optional check
 * could not be answered would turn a network stall into "Update does nothing", and the refused
 * prune (`pruneError`) is exactly the case where the user still needs this dialog.
 */
export function UpdateProjectDialog({ open, remote, branch, onClose }: UpdateProjectDialogProps) {
  const { t } = useTranslation();
  const { message, notification } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const branchTree = useLogStore((state) => state.branchTree);
  // 2.13.1 作用域: the pull-strategy default and the two checkbox defaults come from the one
  // effective view (global value unless the active repository overrides it).
  const repoRoot = useAppStore((state) => selectActiveRepo(state)?.root ?? null);
  const settings = useSettingsStore((state) => state.settings);
  const defaultStrategy = effectiveGit(settings, repoRoot).updateStrategy;

  const [strategy, setStrategy] = useState<PullStrategy>('merge');
  const [ffOnly, setFfOnly] = useState(false);
  const [noFf, setNoFf] = useState(false);
  const [squash, setSquash] = useState(false);
  const [noCommit, setNoCommit] = useState(false);
  // Two states, not three: `null` (follow `git.runHooks`) is the resting value and the
  // checkbox is the one exception the user can tick, exactly like the commit panel's
  // hooks pair. `Some(true)` stays expressible on the wire — it is what 「run them anyway
  // although my setting says off」 means, and a lane that can only *skip* would be unable
  // to honour that setting once a user turns it off globally — but it has no row here
  // because a checkbox labelled 「跳过」 cannot tick it. It belongs to a lane where the
  // default is visibly wrong, not to a dialog whose default is already the safe answer.
  const [skipHooks, setSkipHooks] = useState(false);
  const [stashChanges, setStashChanges] = useState(true);
  const [cleanDeleted, setCleanDeleted] = useState(false);
  const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());
  const [preview, setPreview] = useState<UpdatePreviewDto | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Guards against a slow answer from a superseded open writing over a newer one: the dialog
  // re-reads on every open and on every retry, so two previews can be in flight.
  const epoch = useRef(0);

  const loadPreview = () => {
    if (!repoId) return;
    const attempt = epoch.current + 1;
    epoch.current = attempt;
    setLoading(true);
    setPreviewError(null);
    void api
      .dispatch({ type: 'updatePreview', repoId })
      .then((result) => {
        if (epoch.current !== attempt) return;
        setPreview(result.preview);
        // An untouched list means "the engine's rule", which is every row the engine is willing to
        // act on. Seeding it empty would invert 「untouched」 into 「keep everything」.
        setChecked(new Set(selectableCandidateBranches(result.preview)));
      })
      .catch((failure: unknown) => {
        if (epoch.current !== attempt) return;
        // Only the key is kept: the sentence is re-translated at render so a language switch while
        // the dialog sits open re-localises this line like the rest of the UI.
        const key = messageKeyOf(failure);
        setPreviewError(key);
      })
      .finally(() => {
        if (epoch.current === attempt) setLoading(false);
      });
  };

  useEffect(() => {
    if (!open) return;
    setStrategy(concreteStrategy(defaultStrategy));
    setFfOnly(false);
    setNoFf(false);
    setSquash(false);
    setNoCommit(false);
    setSkipHooks(false);
    setBusy(false);
    setError(null);
    setPreview(null);
    setPreviewError(null);
    const git = effectiveGit(useSettingsStore.getState().settings, repoRoot);
    setStashChanges(git.updateStashChanges);
    setCleanDeleted(git.updateCleanDeleted);
    setChecked(new Set());
    loadPreview();
    // `repoRoot` is the preview's only setting input and `defaultStrategy` is read from the same
    // snapshot; re-running on every settings change would re-read the repository for no new answer.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, defaultStrategy, repoRoot, repoId]);

  const head = branchTree?.local.find((entry) => entry.isHead);
  const targetRemote = remote ?? head?.upstream?.remote ?? null;
  const targetBranch = branch ?? head?.upstream?.branch ?? head?.name ?? null;

  const mergeStrategy = strategy === 'merge';
  // Reset is `fetch` + `reset --hard`, and that leg was measured to fire only the plumbing
  // pair (`post-index-change`, `reference-transaction`) which the hooks switch does not
  // silence (`domain::hooks`' `HOOK_EXEMPT_VERBS`, out5.log X7a/X7b) — the engine returns
  // before the splice for it. Merge and rebase both have a hook surface the answer travels
  // on (`.tmp/pullhooks-1212/out.log`: P1 against P3 on the merge arm, the eleven-marker
  // roster of P4 against P6 on the rebase arm).
  const resetStrategy = strategy === 'reset';
  const flags: PullOptions = {
    strategy,
    ffOnly: mergeStrategy && ffOnly,
    noFf: mergeStrategy && noFf,
    squash: mergeStrategy && squash,
    noCommit: mergeStrategy && noCommit,
    // Absent rather than `true` when the box is off: the settings page owns the default
    // (2.13.1), and the same "disabled forces the answer off" rule that governs
    // `doStash`/`doClean` below applies here — a greyed box must not still send a
    // preference, so the tick travels on merge and rebase only. It used to be gated on
    // `mergeStrategy` because the engine emitted `--no-verify`, which the rebase arm
    // ignored marker-for-marker (P4 ≡ P5); the engine now splices the hooks-path option on
    // both arms (P6), so gating on merge would silently discard a rebase update's skip.
    runHooks: !resetStrategy && skipHooks ? false : undefined,
  };

  const willStash = preview?.willStash ?? false;
  const candidates = preview?.candidates ?? [];
  const pruneFailed = (preview?.pruneError ?? null) !== null;
  // Rows the *engine* left out (`truncated` / `candidateTotal`, its own cap). The list this dialog
  // draws scrolls, so a UI-side window would not hide anything and needs no line here.
  const moreCount = preview?.truncated ? Math.max(preview.candidateTotal - candidates.length, 0) : 0;
  const extrasDisabled = loading || previewError !== null;
  const extrasDisabledReason = previewError !== null ? t('sync.updatePreviewUnavailable') : t('common.loading');

  // What the run will actually do, computed once so a checkbox and the command it represents cannot
  // disagree. `extrasDisabled` therefore *forces the answer off* rather than only greying the box:
  // a ticked, untouchable cleanup box would delete branches the user has no way to decline. The
  // user's own choice stays in `stashChanges` / `cleanDeleted`, so a successful retry restores the
  // intent instead of silently leaving both options off for the rest of the session.
  const doStash = stashChanges && willStash && !extrasDisabled;
  const doClean = cleanDeleted && preview !== null && !extrasDisabled;

  const submit = async () => {
    if (!repoId || busy) return;
    setBusy(true);
    setError(null);
    // Built once, above the `try`, because the recovery dialog re-runs this exact
    // option set: while that dialog is open the modal behind it is closed and its
    // checkboxes untouchable, so the answers the user ticked are the answers the retry
    // owes them — including after a tab switch, which is also why the repository is
    // captured rather than re-resolved (see `FailureContext.repoId`).
    const options: UpdateOptionsDto = {
      pull: flags,
      stashChanges: doStash,
      // 「off」 rather than 「allGone with an empty list」 when the box is off: the mode is a
      // mode precisely so "I did not look" cannot read as "delete everything".
      clean: doClean ? { type: 'allGone', except: updateExceptList(preview, checked) } : { type: 'off' },
    };
    // The run itself, split out so the failure dialog can re-run it. Deliberately not
    // `() => submit()`: `submit` reports a second refusal into *this* modal's error
    // line, and a refusal reached from inside the dialog has to propagate so the dialog
    // can swap onto it — the rule `PushDialog`'s retry states for the same reason.
    // Deliberately not touching `busy` either: this modal is closed behind the failure
    // dialog, which owns the only spinner the user can see.
    const runUpdate = async (): Promise<UpdateResultDto> => {
      const result = await api.dispatch({
        type: 'updateProject',
        repoId,
        options,
        remote: targetRemote,
        branch: targetBranch,
      });
      useAppStore.getState().applySnapshot(result.snapshot);
      // Set before the dialog closes and before the refresh, for the reason given at the
      // pull site in PushDialog: the sentence belongs with the rows it names, not one
      // frame after them. Placed above the `restoreRefused` early return because the
      // inbound half landed in that leg too — the parked work is what failed to come
      // back, and the record of what arrived stays true.
      useLogStore.getState().setIncoming(repoId, result.incoming);
      return result;
    };
    // The success sentence of a retry that lands. `successKey` is deliberately absent:
    // this run's report is multi-line (cleanup rows, the parked-work sentence, :387's
    // 「查看」), which `RecoveryResult.success` cannot carry, so the retry prints it
    // through the same `reportUpdate` this dialog uses. And no `onClose()` here: the
    // slot still holds the failure dialog at this moment, and a click whose *restore*
    // half then fails must stay open to take that verdict — `finish` closes it once the
    // whole recovery answers.
    const reportRetriedUpdate = async (): Promise<void> => {
      const again = await runUpdate();
      reportUpdate(again, { t, message: pullMessageApi(message), notification });
      await refreshRepoState(repoId, { stash: again.stashed || again.stashFailed });
    };
    try {
      const result = await runUpdate();
      // Closing before the report: `uiStore.dialog` is one slot, so a recovery dialog or a
      // credential prompt opened from here would otherwise mount behind this modal's mask. It also
      // removes the chance of a second submit of a pull that already landed.
      onClose();
      const restoreRefused = result.stashFailed && result.stashError !== null;
      if (restoreRefused && offerRecovery(result.stashError, { repoId, operation: 'failure.op.pull', remote: targetRemote })) {
        // The FailureDialog owns the next step. No `retry`: the pull already succeeded, so re-running
        // the update would re-pull rather than re-attempt the restore that failed — and an
        // unmerged-index refusal reproduces identically on a second attempt.
        await refreshRepoState(repoId, { stash: true });
        return;
      }
      reportUpdate(result, { t, message: pullMessageApi(message), notification });
      await refreshRepoState(repoId, { stash: result.stashed || result.stashFailed });
    } catch (failure) {
      // The single dialog slot swaps to the login prompt while this component
      // stays mounted; the reset-on-open effect early-returns while closed, so
      // the configured strategy survives and the retry re-runs this exact update.
      if (offerCredentialLogin(failure, () => void submit())) return;
      // Then the engine's own action, before this modal's one-line error. The update flow
      // refuses for the same two states a branch switch does — 「你的未提交改动会被本次更新
      // 覆盖」 and 「此处的未跟踪文件会被本次更新覆盖」 — and the ladder answers both with a
      // recovery, so without this call the refusal arrives with an action attached and no
      // surface to put it on. `detached` comes back `no_safe_action` and a refusal the
      // ladder does not know carries no recovery at all, so in both of those cases
      // `offerRecovery` answers `false` and the line below still speaks — the dialog never
      // replaces the error, only upgrades it (module note in `lib/recoveryOps.ts`).
      //
      // The retry is the whole command again, which is safe *because* the failed update
      // rolled itself back: `update_project` restores the parked work before returning the
      // pull's error, so the repository is exactly as it was and re-running is the same
      // operation, not a second one. `stash_then_retry` needs a `retry` to be a button at
      // all, and this is the awaitable one its restore-leg requires.
      //
      // `operation` reuses `failure.op.pull`: zh 「更新」 is the same two characters the
      // dialog is titled with, and the app has no separate noun for Update Project —
      // inventing 「更新项目」 for one title would name one flow two ways.
      if (offerRecovery(failure, { repoId, operation: 'failure.op.pull', remote: targetRemote, retry: reportRetriedUpdate })) {
        return;
      }
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('sync.updateTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('shell.update')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={460}
      destroyOnHidden
      className="ag-sync-dialog"
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field
          label={t('sync.target')}
          hint={
            targetRemote && targetBranch
              ? `${targetRemote}/${targetBranch}`
              : t('sync.noUpstreamHint')
          }
        >
          <Radio.Group
            value={strategy}
            onChange={(event) => setStrategy(event.target.value as PullStrategy)}
            optionType="button"
            buttonStyle="solid"
            size="small"
          >
            <Radio.Button value="merge">{t('sync.strategyMerge')}</Radio.Button>
            <Radio.Button value="rebase">{t('sync.strategyRebase')}</Radio.Button>
            <Radio.Button value="reset">{t('sync.strategyReset')}</Radio.Button>
          </Radio.Group>
        </Field>

        <div className="ag-option-list" role="group" aria-label={t('sync.updateOptions')}>
          <OptionRow
            checked={flags.ffOnly}
            label={t('sync.ffOnly')}
            description={t('sync.ffOnlyDesc')}
            disabled={!mergeStrategy}
            disabledReason={t('sync.flagsMergeOnly')}
            onToggle={(next) => {
              setFfOnly(next);
              if (next) {
                setNoFf(false);
                // A run that forbids a merge commit cannot also be a run that withholds
                // one: `--ff-only` never reaches the state 「先看一眼」 describes (engine
                // refuses the pair, domain::sync).
                setNoCommit(false);
              }
            }}
          />
          <OptionRow
            checked={flags.noFf}
            label={t('sync.noFf')}
            description={t('sync.noFfDesc')}
            disabled={!mergeStrategy}
            disabledReason={t('sync.flagsMergeOnly')}
            onToggle={(next) => {
              setNoFf(next);
              if (next) {
                setFfOnly(false);
                // git refuses `--squash --no-ff` outright (measured, see
                // domain::sync), so the pair must never leave this dialog.
                setSquash(false);
              }
            }}
          />
          <OptionRow
            checked={flags.squash}
            label={t('sync.squash')}
            description={t('sync.squashDesc')}
            disabled={!mergeStrategy}
            disabledReason={t('sync.flagsMergeOnly')}
            onToggle={(next) => {
              setSquash(next);
              if (next) {
                setNoFf(false);
                // Squash leaves no `MERGE_HEAD` behind (measured, domain::sync), so a
                // withheld squash merge is a staged tree with neither Continue nor Abort.
                setNoCommit(false);
              }
            }}
          />
          <OptionRow
            checked={flags.noCommit}
            label={t('sync.noCommit')}
            description={t('sync.noCommitDesc')}
            disabled={!mergeStrategy}
            disabledReason={t('sync.flagsMergeOnly')}
            onToggle={(next) => {
              setNoCommit(next);
              if (next) {
                setFfOnly(false);
                setSquash(false);
                // `skipHooks` deliberately survives this tick: the old clearing was the
                // engine's drop rule (a withheld commit cancels the skip), and
                // `.tmp/pullhooks-1212/out4.log` overturned it — `--ff --no-commit` on an
                // ff-able branch fast-forwards anyway and fires `post-merge` (T1) which the
                // option silences (T2), while the divergent shape fires nothing on both
                // legs (T3 ≡ T4), so the rule guarded nothing where it was written.
              }
            }}
          />
          {/* Outside 「仅快进」's and 「提交前先检查」's reach: the skip rides the
              subcommand itself, so it applies to a fast-forward (`post-merge`,
              `.tmp/pullhooks-1212/out3.log` S4 against S5) and to a withheld commit
              (out4.log T1 against T2) exactly as to a merge commit. Only the strategy
              with no hook surface greys it, and its tooltip says so; see
              `sync.skipHooksDesc` for what the row promises and `sync.skipHooksReset`
              for the one case it withholds. */}
          <OptionRow
            checked={flags.runHooks === false}
            label={t('sync.skipHooks')}
            description={t('sync.skipHooksDesc')}
            disabled={resetStrategy}
            disabledReason={t('sync.skipHooksReset')}
            onToggle={setSkipHooks}
          />
        </div>

        <OptionRow
          checked={stashChanges && willStash}
          label={t('sync.updateStashChanges')}
          description={t('sync.updateStashChangesDesc')}
          disabled={!willStash || extrasDisabled}
          disabledReason={!willStash ? t('sync.updateStashNothing') : extrasDisabledReason}
          onToggle={setStashChanges}
        />
        {/* The two counts are separate sentences, not one total: 「将放置 2 个已跟踪文件」 and
            「3 个未跟踪文件保持原位」 are different promises, and merging them into "5 files" would
            describe the checkbox as covering paths it deliberately leaves alone. */}
        {willStash && (preview?.localChanges ?? 0) > 0 ? (
          <div className="ag-field-hint">{t('sync.updateStashTracked', { count: preview?.localChanges ?? 0 })}</div>
        ) : null}
        {willStash && (preview?.untracked ?? 0) > 0 ? (
          <>
            <div className="ag-field-hint">{t('sync.updateStashUntracked', { count: preview?.untracked ?? 0 })}</div>
            <div className="ag-field-hint">{t('sync.updateStashUntrackedNote')}</div>
          </>
        ) : null}

        <OptionRow
          checked={cleanDeleted}
          label={t('sync.updateCleanDeleted')}
          description={t('sync.updateCleanDeletedDesc')}
          disabled={extrasDisabled}
          disabledReason={extrasDisabled ? extrasDisabledReason : undefined}
          onToggle={setCleanDeleted}
        />
        {/* A refused prune says 「此列表可能不完整」 and stays visible: hiding the option on a network
            failure would let the user believe the repository has nothing to clean. */}
        {pruneFailed ? <div className="ag-dialog-warning">{t('sync.updateCleanPruneWarning')}</div> : null}
        {cleanDeleted ? (
          <>
            {candidates.length > 0 ? (
              <div className="ag-option-list ag-update-candidates" role="group" aria-label={t('sync.updateCleanDeleted')}>
                {candidates.map((candidate) => (
                  <OptionRow
                    key={candidate.branch}
                    checked={checked.has(candidate.branch)}
                    label={candidate.branch}
                    description={candidate.upstream}
                    // Refused rows stay visible and untickable (2.10.4 「列表解释自己的缺口」) — the
                    // engine re-checks protection at delete time, so hiding them would only remove
                    // an explanation the user needs when the list is shorter than expected.
                    disabled={candidate.isCurrent || candidate.protectedRefused}
                    disabledReason={
                      candidate.isCurrent
                        ? t('sync.updateCleanRowCurrent')
                        : candidate.protectedRefused
                          ? t('sync.updateCleanRowProtected')
                          : undefined
                    }
                    onToggle={(next) =>
                      setChecked((prev) => {
                        const next2 = new Set(prev);
                        if (next) next2.add(candidate.branch);
                        else next2.delete(candidate.branch);
                        return next2;
                      })
                    }
                  />
                ))}
              </div>
            ) : pruneFailed ? null : (
              // With a refused prune the emptiness is unknown, not empty, so only the warning above
              // is printed — 「没有本地分支的远程分支已被删除」 would be a claim this run cannot make.
              <div className="ag-update-candidates-empty">{t('sync.updateCleanEmpty')}</div>
            )}
            {moreCount > 0 ? <div className="ag-update-candidates-more">{t('sync.updateCleanMore', { count: moreCount })}</div> : null}
          </>
        ) : null}

        {previewError ? (
          <div className="ag-update-preview">
            {/* The engine's own sentence plus the way out of it: the pull stays runnable, so this
                line explains what is missing rather than blocking the dialog. */}
            <span className="ag-dialog-warning">{t(previewError, { defaultValue: previewError })}</span>
            <Button size="small" onClick={loadPreview}>
              {t('empty.retry')}
            </Button>
          </div>
        ) : null}

        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}
