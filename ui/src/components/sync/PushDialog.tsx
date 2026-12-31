import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Button, Dropdown, Input, Modal, Radio, Select, Spin, Tag } from 'antd';
import type { MenuProps } from 'antd';
import { DownOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type {
  PushOptionsDto,
  PushPreviewDto,
  PushResultDto,
  RemoteEntryDto,
  TagPushMode,
  UpdateStrategy,
} from '../../api/types';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useLogStore } from '../../store/logStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useUiStore } from '../../store/uiStore';
import { effectiveGit, hasScalarOverride, repositoryOverrides } from '../../lib/settingsScope';
import {
  autoUpdateAction,
  preselectedAction,
  pullStrategyOf,
  rememberScope,
  type IntegratingAction,
  type RejectedAction,
} from '../../lib/pushRecovery';
import { offerCredentialLogin, offerCredentialLoginFor } from '../../lib/authOps';
import { messageKeyOf, refreshRepoState, validateRefName } from '../../lib/repoOps';
import { foreignAuthorIds, PUSH_PREVIEW_LIMIT } from '../../lib/pushPreview';
import { shortHash } from '../../lib/format';
import { meFilterOf, useIdentityStore } from '../../store/identityStore';
import { offerRecovery } from '../../lib/recoveryOps';
import { pullMessageApi, reportPull } from '../../lib/pullReport';
import { protectedPatternFor } from '../../lib/protectedBranches';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';
import { PushCommitFiles } from './PushCommitFiles';

export interface PushDialogProps {
  open: boolean;
  branch: string | null;
  remote: string | null;
  upToHere: string | null;
  onClose: () => void;
}

/** The strategy 「记住此选择」 stores for a recovery arm (`force` is not an update strategy). */
const REMEMBERED_STRATEGY: Record<'rebase' | 'merge', UpdateStrategy> = {
  rebase: 'rebase',
  merge: 'merge',
};

/**
 * How one integrate-then-push attempt ended. `stopped` means another surface already
 * has the user's attention (the rejected panel, a credential prompt, the error line),
 * so the caller must not close the dialog or report success; `conflicts` means the
 * update landed and the conflict editor is the next step.
 */
type RecoveryOutcome = 'pushed' | 'conflicts' | 'stopped';

/** The strategy words of a recovery arm, reusing the Update dialog's own labels. */
const STRATEGY_LABEL_KEY: Record<'rebase' | 'merge', string> = {
  rebase: 'sync.strategyRebase',
  merge: 'sync.strategyMerge',
};

export function PushDialog({ open, branch, remote, upToHere, onClose }: PushDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const openDialog = useUiStore((state) => state.openDialog);
  const branchTree = useLogStore((state) => state.branchTree);
  const localBranches = branchTree?.local ?? [];

  // 2.13.1 作用域 + 2.11.3 「记住选择」: the rejected panel's pre-selection is
  // the *effective* update strategy of this repository, and the scope a
  // remembered choice lands in depends on whether this repository already
  // overrides it. Both read through the one resolved view, never a raw
  // `override ?? global` here.
  const repoRoot = useAppStore((state) => selectActiveRepo(state)?.root ?? null);
  const updateStrategy = useSettingsStore((state) => effectiveGit(state.settings, repoRoot).updateStrategy);
  const pushAutoUpdate = useSettingsStore((state) => effectiveGit(state.settings, repoRoot).pushAutoUpdate);
  const overridesAutoUpdate = useSettingsStore(
    (state) => hasScalarOverride(repositoryOverrides(state.settings, repoRoot), 'pushAutoUpdate'),
  );
  const overridesStrategy = useSettingsStore(
    (state) => hasScalarOverride(repositoryOverrides(state.settings, repoRoot), 'updateStrategy'),
  );
  // D245 ②: force push is disabled up-front for a protected branch, naming the
  // pattern the rule matched. The engine still enforces this on its side.
  const settings = useSettingsStore((state) => state.settings);

  const [remotes, setRemotes] = useState<RemoteEntryDto[]>([]);
  const [selectedBranch, setSelectedBranch] = useState('');
  const [selectedRemote, setSelectedRemote] = useState<string | null>(null);
  // D245 ①: the destination branch is its own field, initialised from the
  // selected branch's upstream and editable inline. The local source branch
  // above stays untouched; only the remote refspec changes.
  const [targetBranch, setTargetBranch] = useState('');
  const [targetEditing, setTargetEditing] = useState(false);
  // D245 ②: `force` is an armed modifier for ONE push, not a persistent switch.
  // Arming it from the split-button menu shows it on the main button; the next
  // ordinary push (or reopening the dialog) starts from the ordinary state.
  const [force, setForce] = useState(false);
  // D245 ⑤: which preview commit, if any, has its changed files unfolded below.
  const [selectedCommitId, setSelectedCommitId] = useState<string | null>(null);
  const [tags, setTags] = useState<TagPushMode>('none');
  const [preview, setPreview] = useState<PushPreviewDto | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [rejected, setRejected] = useState<PushResultDto | null>(null);
  const [rejectedAction, setRejectedAction] = useState<RejectedAction>(() => preselectedAction(updateStrategy, false));
  const [rejectedBusy, setRejectedBusy] = useState(false);
  const [rememberStrategy, setRememberStrategy] = useState(false);
  // 2.11.3 「或设置自动更新」: the panel is where the setting becomes worth having, so
  // it is offered here rather than only on the settings page.
  const [rememberAutoUpdate, setRememberAutoUpdate] = useState(false);
  // 「Push 被拒后自动更新」 in flight: the arm it chose, or `null`. The main dialog
  // stays open and says what it is doing, because the setting's whole promise is
  // that no question is asked — so the announcement is the only thing the user sees.
  // Holding the action rather than a flag keeps the label from drifting if the user
  // flips 「带租约强制推送」 while the recovery is running (the dialog stays editable).
  const [autoRecovering, setAutoRecovering] = useState<IntegratingAction | null>(null);

  const headName = useMemo(
    () => branchTree?.local.find((entry) => entry.isHead)?.name ?? branch ?? '',
    [branchTree, branch],
  );

  // 2.11.3 「预览提交（作者不同标 `*`）」: the preview's job is to let the user
  // recognise what they are about to publish, and the commits they did not write
  // are the ones that need a second look (a picked-up colleague's work, a
  // squashed branch, a bot). "Mine" is the repository's own effective identity,
  // the same answer the Log's `User ▸ me` uses; unreadable identity marks nothing.
  // `meFilterOf` derives a fresh object, so it runs in a `useMemo` over the stable
  // identity slice — the same reading as the Log's `User ▸ me` (CommitListPane).
  // Calling it inside the selector instead would hand `useSyncExternalStore` a new
  // snapshot on every render: React then loops (#185) and unmounts the tree.
  const identity = useIdentityStore((state) => (repoId ? state.identities[repoId] ?? null : null));
  const me = useMemo(() => meFilterOf(identity), [identity]);

  const foreignAuthors = useMemo(
    () => new Set(foreignAuthorIds(me, preview?.commits ?? [])),
    [me, preview],
  );

  const selectedLocal = branchTree?.local.find((entry) => entry.name === selectedBranch);
  const hasUpstream = Boolean(selectedLocal?.upstream);
  const upstreamBranch = selectedLocal?.upstream?.branch ?? selectedBranch;
  const targetTrim = targetBranch.trim();
  const targetError = selectedBranch ? validateRefName(targetTrim) : null;
  const forceBlockedPattern = protectedPatternFor(settings, repoRoot, selectedBranch);
  const forceActive = force && !forceBlockedPattern;

  useEffect(() => {
    if (!open || !repoId) return;
    setBusy(false);
    setError(null);
    setRejected(null);
    setRejectedAction(preselectedAction(updateStrategy, false));
    setRememberStrategy(false);
    setRememberAutoUpdate(false);
    setAutoRecovering(null);
    const initialBranch = branch ?? headName;
    setSelectedBranch(initialBranch);
    setSelectedRemote(remote);
    setForce(false);
    setTargetEditing(false);
    setTags('none');
    const local = branchTree?.local.find((entry) => entry.name === initialBranch);
    setTargetBranch(local?.upstream?.branch ?? initialBranch);
    setSelectedCommitId(null);
    void api
      .dispatch({ type: 'remotes', repoId })
      .then((result) => {
        setRemotes(result.remotes);
        setSelectedRemote((current) => current ?? result.remotes[0]?.name ?? null);
      })
      .catch((failure: unknown) => setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) })));
    // Only reset when the dialog opens or its payload changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, repoId]);

  const onBranchChange = (value: string) => {
    setSelectedBranch(value);
    const local = branchTree?.local.find((entry) => entry.name === value);
    setTargetBranch(local?.upstream?.branch ?? value);
    setTargetEditing(false);
    setSelectedCommitId(null);
    setForce(false);
  };

  const options = (force: boolean): PushOptionsDto => ({
    remote: selectedRemote,
    branch: selectedBranch,
    // D245 ④: with no upstream the main button promises to establish tracking,
    // so that promise IS the option; with an upstream nothing is written.
    setUpstream: !hasUpstream,
    // D245 ①/⑥: omit an identical target so the wire request is unchanged from
    // before the target field existed.
    remoteBranch: targetTrim !== selectedBranch ? targetTrim : undefined,
    forceWithLease: force,
    tags: upToHere ? 'none' : tags,
    ...(upToHere ? { upToHere } : {}),
  });

  useEffect(() => {
    if (!open || !repoId || !selectedBranch) {
      setPreview(null);
      return;
    }
    let cancelled = false;
    setPreviewLoading(true);
    void api
      .dispatch({ type: 'pushPreview', repoId, branch: selectedBranch, limit: PUSH_PREVIEW_LIMIT })
      .then((result) => {
        if (!cancelled) setPreview(result);
      })
      .catch(() => {
        if (!cancelled) setPreview(null);
      })
      .finally(() => {
        if (!cancelled) setPreviewLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, repoId, selectedBranch]);

  // D245 ⑤: a commit that vanished from a refreshed preview must not keep its
  // file list open under a list that no longer contains it.
  useEffect(() => {
    if (selectedCommitId && !preview?.commits.some((commit) => commit.id === selectedCommitId)) {
      setSelectedCommitId(null);
    }
  }, [preview, selectedCommitId]);

  const applyResult = async (
    result: PushResultDto,
    force: boolean,
    retry: () => void,
    // 「Push 被拒后自动更新」 (2.11.3): only a push the user asked for may take the
    // automatic arm, and `autoUpdateAction` decides whether this rejection is the
    // kind it was set for. A recovery's own push always passes `false`, which is
    // what bounds the whole flow at one unattended update — a second refusal lands
    // on the panel instead of looping.
    allowAuto: boolean,
  ): Promise<boolean> => {
    if (result.push === 'pushed') {
      message.success(t('sync.pushDone', { branch: selectedBranch }));
      if (repoId) await refreshRepoState(repoId);
      return true;
    }
    if (result.push === 'skipped_no_upstream') {
      const hintRemote = result.pushHint?.remote ?? selectedRemote ?? 'origin';
      const hintBranch = result.pushHint?.branch ?? selectedBranch;
      message.warning(t('sync.pushNoUpstream', { command: `git push -u ${hintRemote} ${hintBranch}` }));
      return false;
    }
    // No message key with a failed push is an engine bug, not an unknown remote
    // answer: report it with the engine key that says exactly that.
    const key = result.pushError?.messageKey ?? 'error.internal';
    if (key === 'push.rejected') {
      if (allowAuto && pushAutoUpdate) {
        const auto = autoUpdateAction(updateStrategy, force);
        if (auto) return autoRecover(auto);
      }
      setRejected(result);
      setRejectedAction(preselectedAction(updateStrategy, force));
      setRememberStrategy(false);
      setRememberAutoUpdate(false);
      return false;
    }
    // The single dialog slot swaps itself for the login prompt, so no manual
    // close is needed; the component stays mounted, keeping the selections the
    // retry replays with.
    if (result.pushError && offerCredentialLoginFor({ messageKey: key, remote: result.pushError.remote }, retry)) {
      return false;
    }
    // A refusal this panel does not own gets the failure dialog before the plain
    // error line. The engine decides which refusals deserve one — a shallow
    // rejection arrives here with `recovery: fetch_unshallow`, and the one action
    // that can fix it (download the missing history) has no other surface in the
    // app. `push.rejected` is unreachable at this point because the panel above
    // claims it, so no rejection ever gets both a panel and a modal for one click.
    //
    // A repository is required because every action the dialog can offer is
    // repo-scoped (fetch the missing history, pull then retry); without one the
    // refusal still gets reported, just without a button.
    //
    // `callerOwnsRecovery` is deliberately absent: the panel that would own the
    // recovery is the non-fast-forward one, and this branch is not it.
    if (result.pushError && repoId) {
      const targetRemote = result.pushError.remote ?? selectedRemote;
      if (
        offerRecovery(result.pushError, {
          repoId,
          operation: 'failure.op.push',
          ...(targetRemote ? { remote: targetRemote } : {}),
          successKey: 'sync.pushDone',
          successParams: { branch: selectedBranch },
          // Awaited, and any second refusal propagates: that is what lets the dialog
          // swap onto the new verdict instead of closing over a push that failed
          // again. Deliberately *not* a re-entry into `applyResult` — a refusal that
          // arrived from inside the dialog stays in the dialog, because handing the
          // same refusal to the non-fast-forward panel as well would put two surfaces
          // on one click. The panel still owns the first refusal; the dialog owns the
          // conversation once it has opened.
          retry: async () => {
            const again = await api.dispatch({ type: 'push', repoId, options: options(force) });
            if (again.push !== 'pushed') {
              throw again.pushError ?? { code: 'E_PUSH_FAILED', messageKey: 'push.failed' };
            }
            await refreshRepoState(repoId);
          },
        })
      ) {
        return false;
      }
    }
    setError(t(key, { defaultValue: key }));
    message.error(t(key, { defaultValue: key }));
    return false;
  };

  const submit = async () => {
    if (!repoId || busy || autoRecovering !== null || !selectedBranch || targetError) return;
    setBusy(true);
    setError(null);
    try {
      const requestedForce = forceActive;
      const result = await api.dispatch({ type: 'push', repoId, options: options(requestedForce) });
      const ok = await applyResult(result, requestedForce, () => void submit(), true);
      if (ok) {
        // A push landed: it consumed the armed modifier, so the next main-button
        // press is an ordinary push again (the open effect also resets this).
        setForce(false);
        onClose();
      }
    } catch (failure) {
      if (offerCredentialLogin(failure, () => void submit())) return;
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  /**
   * 「记住此选择」 (DESIGN.md 2.11.3, 2.11.3 「Push 被拒」): persist what the user just accepted — the recovery as
   * their update strategy and, when they ticked it, the shortcut that would have
   * skipped the question altogether. Only a push that actually landed may retrain
   * either default: a recovery that ended in conflicts or a second refusal taught
   * nothing, and storing it would make the next rejection worse. `force` retrains
   * neither — rewriting remote history is an act, not a strategy the app defaults to.
   */
  const rememberChoices = (action: RejectedAction) => {
    if (action === 'force') return;
    const store = useSettingsStore.getState();
    if (rememberStrategy) {
      const strategy = REMEMBERED_STRATEGY[action];
      if (rememberScope(overridesStrategy) === 'repository' && repoRoot) {
        store.patchRepositoryOverride(repoRoot, { updateStrategy: strategy });
      } else {
        store.patch((current) => ({ ...current, git: { ...current.git, updateStrategy: strategy } }));
      }
    }
    // Ticking the shortcut after watching a recovery land *is* the opt-in 2.11.3
    // asks for. Its document follows the same presence rule as the strategy above,
    // so a repository that only overrides one of the two keeps the other memory
    // where the effective value that produced this panel actually lives.
    if (rememberAutoUpdate) {
      if (rememberScope(overridesAutoUpdate) === 'repository' && repoRoot) {
        store.patchRepositoryOverride(repoRoot, { pushAutoUpdate: true });
      } else {
        store.patch((current) => ({ ...current, git: { ...current.git, pushAutoUpdate: true } }));
      }
    }
  };

  /**
   * The recovery body, shared by the rejected panel's 「更新并推送」 and the automatic
   * arm of 「Push 被拒后自动更新」 — one implementation, so the shortcut can never run
   * a slightly different recovery than the one the user would have clicked.
   *
   * `allowAuto` is deliberately absent here: every path through this function is a
   * recovery, and a recovery's own push never takes the automatic arm again. That is
   * what bounds the flow at one unattended update per push the user asked for.
   */
  const integrateAndPush = async (action: RejectedAction, retry: () => void): Promise<RecoveryOutcome> => {
    if (!repoId) return 'stopped';
    if (action === 'force') {
      const result = await api.dispatch({ type: 'push', repoId, options: options(true) });
      return (await applyResult(result, true, retry, false)) ? 'pushed' : 'stopped';
    }
    const pull = await api.dispatch({
      type: 'pull',
      repoId,
      options: {
        strategy: pullStrategyOf(action),
        ffOnly: false,
        noFf: false,
        squash: false,
        // Same neutrality as the flags: 「更新并推送」 is one click whose promise is that the
        // push happens, so it cannot also withhold the merge commit it is about to push, and
        // it leaves the hooks question to the repository's setting.
        noCommit: false,
      },
      remote: selectedRemote,
      branch: null,
    });
    useAppStore.getState().applySnapshot(pull.snapshot);
    // The Log-top record of the same run (DESIGN.md 2.10.1). Set before the refresh so
    // the sentence is already in place when the reloaded rows arrive — a strip that
    // appeared a frame after its own commits would read as a comment on whatever the
    // list happened to show. `null` clears rather than leaves the previous run's line
    // standing under a newer run.
    useLogStore.getState().setIncoming(repoId, pull.incoming);
    await refreshRepoState(repoId);
    // The pull half of 「更新并推送」 reports through the same lane as the Update Project
    // dialog: the conflicts sentence, and :387's 「已自动合并 N」 + 「查看」 when the
    // inbound merge resolved files on its own. The push cannot go out while the index is
    // unmerged, and the conflict surface (Change List / editor) owns the next step, not
    // this dialog.
    reportPull(pull.autoMerge, pull.conflicts, pull.mergePending, { t, message: pullMessageApi(message) });
    if (pull.conflicts > 0) return 'conflicts';
    const result = await api.dispatch({ type: 'push', repoId, options: options(false) });
    return (await applyResult(result, false, retry, false)) ? 'pushed' : 'stopped';
  };

  /**
   * 「Push 被拒后自动更新」 (2.11.3 「或设置自动更新」): run {@link integrateAndPush}
   * without opening the panel. Nothing here asks; the main dialog stays open and
   * reports the work (2.13.1: an unattended action is announced, never silent). A
   * second refusal, a conflict or an error ends the shortcut in the panel or the
   * conflict surface — the automatic arm gets exactly one attempt.
   */
  const autoRecover = async (action: IntegratingAction): Promise<boolean> => {
    setAutoRecovering(action);
    setError(null);
    try {
      const outcome = await integrateAndPush(action, () => {
        void autoRecover(action);
      });
      if (outcome === 'pushed') return true;
      if (outcome === 'conflicts') onClose();
      return false;
    } catch (failure) {
      if (offerCredentialLogin(failure, () => void autoRecover(action))) return false;
      const key = messageKeyOf(failure);
      setError(t(key, { defaultValue: key }));
      return false;
    } finally {
      setAutoRecovering(null);
    }
  };

  const runRejected = async () => {
    if (!repoId || rejectedBusy) return;
    setRejectedBusy(true);
    setError(null);
    // An auth refusal inside this flow re-runs the whole recovery (pull then
    // push); the rejected-dialog state survives the login prompt because only
    // the dialog slot swaps, not this component.
    const retry = () => void runRejected();
    try {
      const outcome = await integrateAndPush(rejectedAction, retry);
      if (outcome === 'pushed') {
        rememberChoices(rejectedAction);
        onClose();
      } else if (outcome === 'conflicts') {
        setRejected(null);
        onClose();
      }
    } catch (failure) {
      if (offerCredentialLogin(failure, retry)) return;
      const key = messageKeyOf(failure);
      setError(t(key, { defaultValue: key }));
    } finally {
      setRejectedBusy(false);
    }
  };

  // D245 ②: one item only. A protected branch names the pattern that blocked it
  // instead of hiding the item, so 「why can't I force push」 has an answer here.
  const forceMenu: MenuProps = {
    items: [
      {
        key: 'force',
        disabled: Boolean(forceBlockedPattern),
        label: (
          <div className="ag-push-force-item">
            <span>{t('sync.forcePush')}</span>
            {forceBlockedPattern ? (
              <span className="ag-push-force-item-hint is-blocked">
                {t('sync.forcePushProtected', { pattern: forceBlockedPattern })}
              </span>
            ) : null}
            <span className="ag-push-force-item-hint">{t('sync.forcePushHint')}</span>
          </div>
        ),
      },
    ],
    onClick: ({ key }) => {
      if (key === 'force' && !forceBlockedPattern) setForce(true);
    },
  };

  return (
    <>
      <Modal
        open={open && rejected === null}
        title={t('sync.pushTitle')}
        onCancel={onClose}
        width={480}
        destroyOnHidden
        className="ag-sync-dialog"
        footer={
          <div className="ag-push-footer">
            <Button onClick={onClose}>{t('context.cancel')}</Button>
            <div className="ag-push-split">
              <Button
                type="primary"
                loading={busy || autoRecovering !== null}
                disabled={!selectedBranch || busy || autoRecovering !== null || Boolean(targetError)}
                onClick={() => void submit()}
              >
                <span>{hasUpstream ? t('shell.push') : t('sync.pushWithUpstream')}</span>
                {forceActive ? (
                  <span className="ag-push-force-state">{t('sync.pushForceEnabled')}</span>
                ) : null}
              </Button>
              <Dropdown
                menu={forceMenu}
                trigger={['click']}
                disabled={!selectedBranch || busy || autoRecovering !== null || Boolean(targetError)}
              >
                <Button
                  className="ag-push-caret"
                  aria-label={t('sync.forcePush')}
                  aria-haspopup="menu"
                  disabled={!selectedBranch || busy || autoRecovering !== null || Boolean(targetError)}
                >
                  <DownOutlined />
                </Button>
              </Dropdown>
            </div>
          </div>
        }
      >
        <DialogBody onSubmit={() => void submit()}>
          <Field
            label={t('sync.pushTargetLabel')}
            hint={
              remotes.length === 0
                ? t('sync.noRemotes')
                : t('sync.pushTargetHint', { branch: selectedBranch })
            }
            error={targetError ? t(targetError) : undefined}
          >
            {/* D245 ①: the whole target is one line — local branch → remote/target.
                Both names are the control that changes them; the target name is a
                button that turns into an Input in place. The local branch is never
                edited here: only the refspec's remote side changes. */}
            <div className="ag-push-target-row" data-enter-skip>
              <Select
                className="ag-push-branch-select"
                variant="borderless"
                size="small"
                style={{ width: 'auto' }}
                aria-label={t('sync.branchLabel')}
                value={selectedBranch || undefined}
                onChange={onBranchChange}
                options={localBranches.map((entry) => ({ value: entry.name, label: entry.name }))}
                placeholder={t('sync.branchLabel')}
                showSearch
                popupMatchSelectWidth={false}
              />
              <span className="ag-push-target-arrow" aria-hidden="true">
                →
              </span>
              {remotes.length === 0 ? null : (
                <>
                  <Select
                    className="ag-push-remote-select"
                    variant="borderless"
                    size="small"
                    style={{ width: 'auto' }}
                    aria-label={t('sync.remoteLabel')}
                    value={selectedRemote ?? undefined}
                    onChange={(value) => setSelectedRemote(value)}
                    options={remotes.map((entry) => ({ value: entry.name, label: entry.name, url: entry.url }))}
                    optionRender={(option) => (
                      <span className="ag-push-remote-option">
                        <span>{option.data.label}</span>
                        <span className="ag-push-remote-url">{option.data.url}</span>
                      </span>
                    )}
                    placeholder={t('sync.noRemotes')}
                    showSearch
                    popupMatchSelectWidth={false}
                  />
                  <span className="ag-push-target-slash" aria-hidden="true">
                    /
                  </span>
                </>
              )}
              {targetEditing ? (
                <Input
                  size="small"
                  className="ag-push-target-input"
                  data-enter-skip
                  autoFocus
                  value={targetBranch}
                  aria-label={t('sync.pushTargetLabel')}
                  status={targetError ? 'error' : undefined}
                  onChange={(event) => setTargetBranch(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === 'Escape') {
                      event.stopPropagation();
                      setTargetBranch(upstreamBranch);
                      setTargetEditing(false);
                    } else if (event.key === 'Enter') {
                      event.stopPropagation();
                      setTargetEditing(false);
                    }
                  }}
                  onBlur={() => setTargetEditing(false)}
                />
              ) : (
                <button
                  type="button"
                  className="ag-push-target-name"
                  aria-label={t('sync.pushTargetEdit')}
                  title={t('sync.pushTargetEdit')}
                  onClick={() => setTargetEditing(true)}
                >
                  {targetTrim || selectedBranch}
                </button>
              )}
              {hasUpstream && targetTrim !== upstreamBranch ? (
                <Button
                  size="small"
                  type="link"
                  onClick={() => {
                    setTargetBranch(upstreamBranch);
                    setTargetEditing(false);
                  }}
                >
                  {t('sync.pushTargetReset')}
                </Button>
              ) : null}
            </div>
            {remotes.length === 0 ? (
              <div data-enter-skip>
                <Button size="small" type="primary" onClick={() => openDialog({ kind: 'remotes' })}>
                  {t('sync.configureRemote')}
                </Button>
              </div>
            ) : null}
          </Field>

          {upToHere ? (
            <Field label={t('sync.pushUpToHere')}>
              <Tag color="blue">{shortHash(upToHere)}</Tag>
            </Field>
          ) : null}

          <Field
            label={t('sync.pushPreview')}
            hint={preview?.hasMore ? t('sync.pushPreviewMore', { count: PUSH_PREVIEW_LIMIT }) : undefined}
          >
            <div className="ag-push-preview" aria-live="polite">
              {previewLoading ? (
                <span className="ag-secondary">{t('common.loading')}</span>
              ) : preview && preview.commits.length > 0 ? (
                preview.commits.map((commit) => (
                  <button
                    key={commit.id}
                    type="button"
                    className={`ag-push-preview-row${selectedCommitId === commit.id ? ' is-selected' : ''}`}
                    aria-pressed={selectedCommitId === commit.id}
                    onClick={() =>
                      setSelectedCommitId((current) => (current === commit.id ? null : commit.id))
                    }
                  >
                    <code>{shortHash(commit.id)}</code>
                    <span>{commit.summary}</span>
                    {foreignAuthors.has(commit.id) ? (
                      <span
                        className="ag-push-preview-foreign"
                        title={t('sync.pushPreviewForeignMark', { name: commit.authorName })}
                      >
                        *
                      </span>
                    ) : null}
                  </button>
                ))
              ) : (
                <span className="ag-secondary">{t('sync.pushPreviewEmpty')}</span>
              )}
            </div>
            {foreignAuthors.size > 0 ? (
              <span className="ag-secondary">{t('sync.pushPreviewForeignLegend')}</span>
            ) : null}
            {selectedCommitId ? <PushCommitFiles repoId={repoId} commitId={selectedCommitId} /> : null}
          </Field>

          <Field label={t('sync.tagsLabel')}>
            <div className="ag-push-tags">
              <OptionRow
                checked={!upToHere && tags !== 'none'}
                disabled={Boolean(upToHere)}
                disabledReason={upToHere ? t('sync.pushTagsUpToHereDisabled') : undefined}
                label={t('sync.pushTagsChoice')}
                onToggle={(checked) => setTags(checked ? 'all' : 'none')}
              />
              {!upToHere && tags !== 'none' ? (
                <Radio.Group
                  aria-label={t('sync.pushTagsChoice')}
                  value={tags}
                  onChange={(event) => setTags(event.target.value as TagPushMode)}
                >
                  <Radio value="all">{t('sync.tagsAll')}</Radio>
                  <Radio value="current_branch">{t('sync.tagsCurrent')}</Radio>
                </Radio.Group>
              ) : null}
            </div>
          </Field>

          {autoRecovering ? (
            // 2.13.1 「不静默执行」: the shortcut asks no question, so it states the work
            // instead. The strategy word is the one the Update dialog uses, and it names
            // the arm the rejected push was actually answered with — including merge when
            // the repository is set to reset, which is exactly the case the label has to
            // be honest about (`pushRecovery.autoUpdateAction`).
            <div className="ag-settings-inline" role="status">
              <Spin size="small" />
              <span>{t('sync.pushAutoUpdating', { strategy: t(STRATEGY_LABEL_KEY[autoRecovering]) })}</span>
            </div>
          ) : null}

          <DialogError text={error} />
        </DialogBody>
      </Modal>

      <Modal
        open={open && rejected !== null}
        title={t('sync.pushRejectedTitle')}
        onCancel={() => setRejected(null)}
        onOk={() => void runRejected()}
        okText={t('sync.pushRejectedApply')}
        cancelText={t('context.cancel')}
        confirmLoading={rejectedBusy}
        width={460}
        className="ag-sync-dialog"
      >
        <DialogBody onSubmit={() => void runRejected()}>
          <p className="ag-dialog-text">{t('sync.pushRejectedBody')}</p>
          <Radio.Group
            value={rejectedAction}
            onChange={(event) => setRejectedAction(event.target.value as RejectedAction)}
            className="ag-dialog-radio-list"
          >
            <Radio value="rebase">{t('sync.pushRejectedRebase')}</Radio>
            <Radio value="merge">{t('sync.pushRejectedMerge')}</Radio>
            <Radio value="force" disabled={!forceActive}>
              {forceActive
                ? t('sync.pushRejectedForce')
                : `${t('sync.pushRejectedForce')} — ${t('sync.pushRejectedForceDisabled')}`}
            </Radio>
          </Radio.Group>
          {!forceActive ? (
            <span className="ag-dialog-hint">{t('sync.pushRejectedForceHow')}</span>
          ) : null}
          <div className="ag-option-list" role="group" aria-label={t('sync.pushRejectedRememberGroup')}>
            <OptionRow
              checked={rememberStrategy && rejectedAction !== 'force'}
              disabled={rejectedAction === 'force'}
              disabledReason={t('sync.pushRejectedRememberNoForce')}
              label={t('sync.pushRejectedRemember')}
              description={t(
                overridesStrategy && repoRoot ? 'sync.pushRejectedRememberRepo' : 'sync.pushRejectedRememberGlobal',
              )}
              onToggle={setRememberStrategy}
            />
            {/* 2.11.3 「或设置自动更新」: the panel is where the shortcut is worth
                offering, because the user has just watched the recovery it would
                automate. Rendered only while it is off (D32/D33: no disabled
                placeholder for a state with no action), never for a force rejection —
                the same reason the strategy above is not, plus this being the only
                place a force refusal is ever explained. */}
            {pushAutoUpdate ? null : (
              <OptionRow
                checked={rememberAutoUpdate && rejectedAction !== 'force'}
                disabled={rejectedAction === 'force'}
                disabledReason={t('sync.pushRejectedRememberNoForce')}
                label={t('sync.pushRejectedAutoUpdate')}
                description={t(
                  overridesAutoUpdate && repoRoot
                    ? 'sync.pushRejectedAutoUpdateRepo'
                    : 'sync.pushRejectedAutoUpdateGlobal',
                )}
                onToggle={setRememberAutoUpdate}
              />
            )}
          </div>
          <DialogError text={error} />
        </DialogBody>
      </Modal>
    </>
  );
}
