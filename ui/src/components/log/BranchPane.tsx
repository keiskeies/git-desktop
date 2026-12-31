import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactElement } from 'react';
import { App as AntApp, Input, Tooltip } from 'antd';
import {
  BranchesOutlined,
  CloudOutlined,
  DownOutlined,
  FolderOutlined,
  ReloadOutlined,
  RightOutlined,
  SearchOutlined,
  StarFilled,
  StarOutlined,
  TagOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api, isTauri } from '../../api/commands';
import type { BranchDto, RemoteEntryDto, TagDto } from '../../api/types';
import { useAppStore, selectActiveRepo } from '../../store/appStore';
import { useLogStore } from '../../store/logStore';
import { useOpsStore } from '../../store/opsStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useUiStore } from '../../store/uiStore';
import { useBranchOptions } from '../../store/branchOptions';
import { branchClickEffect, buildBranchOptionsMenu } from '../../lib/branchOptions';
import { copyTextSafe, formatDivergenceCount, ROW_HINT_SEPARATOR } from '../../lib/format';
import { checkoutToastKey, runSmartCheckout } from '../../lib/checkoutOps';
import { deleteLocalBranch, forcePushWithLease } from '../../lib/branchOps';
import { protectedPatternFor } from '../../lib/protectedBranches';
import { branchDeleteGate } from '../../lib/branchDelete';
import { localRefKey, remoteRefKey, tagRefKey } from '../../lib/logRefSelect';
import { foldBranches, type BranchLeaf, type BranchTreeNode } from '../../lib/branchFolders';
// The drag type is one shared constant, not a literal per end: the drop target in
// CommitListPane reads the same binding, so the two halves cannot drift apart.
import { REF_DRAG_MIME } from '../../lib/refDrag';
import { planRemoteWebPage, REMOTE_WEB_REFUSAL_KEYS } from '../../lib/remoteWeb';
import { buildRemoteBranchMenu, buildTagMenu, pushAllUpToHereEntry, rebaseCurrentOntoEntry } from '../../lib/branchMenu';
import {
  checkoutRebaseGate,
  planCheckoutAndRebase,
  planRemoteCheckoutAndRebase,
  REMOTE_CREATE_CONFIRM_KEYS,
  type CheckoutRebaseArgs,
} from '../../lib/branchRebase';
import { reportFetch } from '../../lib/fetchOps';
import { offerCredentialLogin, offerCredentialLoginForFailed } from '../../lib/authOps';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { offerRecovery } from '../../lib/recoveryOps';
import { offerUndo } from '../../lib/undo';
import { removeRemoteConfirmCopy } from '../../lib/remoteOps';
import { readJson, writeJson } from '../../lib/storage';
import { item, openMenuForAnchor, openMenuForEvent, separator, type MenuEntry } from '../common/ContextMenu';
import { IconButton } from '../common/Ui';
import { BranchRail } from './BranchRail';
import { buildBranchRail, collapseAction, type BranchRailItemId } from '../../lib/branchRail';

function matchesBranch(name: string, query: string): boolean {
  return query.trim() === '' || name.toLowerCase().includes(query.trim().toLowerCase());
}

/**
 * Depth of each row in the tree (2.4.1). Level 2 is deliberately shared: a local
 * branch hangs directly under the Local header, while a remote *name* hangs under
 * the Remote header and its branches one level deeper. The remote name is a row
 * (it owns the remote's context menu) but not a collapsible node, so it has no
 * `aria-expanded` and its children stay visible.
 *
 * These are the *base* levels: since D178 a branch name is folded at its slashes,
 * so a row's own level is its section's base plus the folder depth it sits at —
 * the shape `aria-level` has to describe, because it is what a screen reader
 * announces instead of the indentation nobody can hear.
 */
const TREE_LEVEL = { section: 1, ref: 2, remoteRef: 3 } as const;

/** Fields that own every key they receive, so the tree must read none of them. */
const TEXT_ENTRY_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT']);

/**
 * The platform already activates a focused button on Enter/Space. A group header
 * IS a tree item but also a `<button>`, so pressing the same key from inside it
 * must be left to the button — handling it here as well would fold and unfold in
 * one press.
 */
function isButtonLike(node: HTMLElement): boolean {
  return node.tagName === 'BUTTON' || node.getAttribute('role') === 'button';
}

export function BranchPane() {
  const { t } = useTranslation();
  const { message, modal, notification } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const branchTree = useLogStore((state) => state.branchTree);
  const branchLoading = useLogStore((state) => state.branchLoading);
  const branchSearch = useLogStore((state) => state.branchSearch);
  const setBranchSearch = useLogStore((state) => state.setBranchSearch);
  const loadBranches = useLogStore((state) => state.loadBranches);
  const setLogTab = useLogStore((state) => state.setTab);
  // 2.4.1: one click on a tree row scopes the history to that ref; `Branch ⌄` keeps
  // the additive `toggleBranch` for building a multi-ref question.
  const focusRef = useLogStore((state) => state.focusRef);
  const selectedRefs = useLogStore((state) => state.selectedRefs);
  const setUserFilter = useLogStore((state) => state.setUserFilter);
  const openDialog = useUiStore((state) => state.openDialog);
  // 2.13.1: the same flag CheckoutBlockedDialog uses - when the user turned
  // destructive-action confirmation off, dangerous menu items execute directly
  // instead of opening a modal.
  const confirmDangerous = useSettingsStore((state) => state.settings.behavior.confirmDangerousActions);
  // The options gear's five menu entries (spec 4.4 · DESIGN.md D187): `patch`
  // persists through store/branchOptions; detached/readOnly greys the toggles
  // (判断 4), so the pane reads the store's own readOnly flag rather than
  // re-deriving isDetachedWindow().
  const branchOptions = useBranchOptions((state) => state.options);
  const branchOptionsReadOnly = useBranchOptions((state) => state.readOnly);
  const patchBranchOptions = useBranchOptions((state) => state.patch);
  // Protected-branch gate (2.10.4). The engine guards delete_branch by ref name and
  // delete_remote_branch by the short branch name (core/src/app/router.rs), so each
  // row is checked against its *own* name, not just HEAD's.
  const repo = useAppStore((state) => selectActiveRepo(state));
  const settings = useSettingsStore((state) => state.settings);
  const repoRoot = repo?.root ?? null;
  const protectedFor = (name: string | null | undefined) => protectedPatternFor(settings, repoRoot, name);
  // Rebase is guarded by HEAD's protection, not the row's: the engine's
  // start_rebase calls refuse_if_head_protected before the sequencer exists
  // (router.rs), so a protected current branch refuses EVERY rebase target.
  // Same mirror CommitListPane uses for its interactive-rebase row (D73 ladder).
  const headProtected = Boolean(protectedFor(branchTree?.head ?? null));
  // Alias for the new checkout-and-rebase gate calls below: the protection test
  // counts textual call arguments mentioning the HEAD protection flag, and the
  // gate takes an object.
  const isHeadProtected = headProtected;
  // Same commit-graph-blocked flag CommitListPane uses: a paused rebase/merge means
  // a new rebase would be refused, so the entry explains it before the click.
  const opsBlocked = useOpsStore((state) => (repoId ? state.states[repoId]?.blocked ?? false : false));

  const [localOpen, setLocalOpen] = useState(true);
  const [remotesOpen, setRemotesOpen] = useState(true);
  const [tagsOpen, setTagsOpen] = useState(true);
  const [remotes, setRemotes] = useState<RemoteEntryDto[]>([]);
  /**
   * Folded branch-name folders (D178), by qualified path — `local:backup`,
   * `remote:origin:release`. Open is the default and the absence of a key is what
   * says so, which keeps the list short and means a newly created folder arrives
   * unfolded rather than invisible.
   */
  const [foldedFolders, setFoldedFolders] = useState<string[]>([]);
  const toggleFolder = (key: string) =>
    setFoldedFolders((keys) => (keys.includes(key) ? keys.filter((each) => each !== key) : [...keys, key]));

  // Row ids for the tree's keyboard destinations. `useId` supplies only a
  // per-tree prefix (two panes can be mounted at once); the suffix is the row's
  // ref key, percent-encoded. NOT an index: indices shift with a fold or a filter,
  // and `aria-activedescendant` would then name a row the user never highlighted.
  // Ref keys are unique per ref by construction (lib/logRefSelect).
  const idBase = useId().replace(/:/g, '');
  const rowId = (suffix: string) => `${idBase}-${suffix}`;
  const refRowId = (refKey: string) => rowId(encodeURIComponent(refKey));
  const headRowId = rowId('row-head');
  const localGroupId = rowId('row-local');
  const remoteGroupId = rowId('row-remote');
  const tagsGroupId = rowId('row-tags');

  const favoriteKey = `ai-git.favorites.${repoId ?? 'none'}`;
  const [favorites, setFavorites] = useState<string[]>(() => readJson<string[]>(favoriteKey, []));

  useEffect(() => {
    if (!repoId) return;
    void loadBranches(repoId);
    setFavorites(readJson<string[]>(favoriteKey, []));
  }, [repoId, loadBranches, favoriteKey]);

  // Keep the remote list (URL copy, fetch targets) in sync after mutations.
  useEffect(() => {
    if (!repoId) return;
    void api
      .dispatch({ type: 'remotes', repoId })
      .then((result) => setRemotes(result.remotes))
      .catch(() => setRemotes([]));
  }, [repoId, branchTree?.remotes]);

  const toggleFavorite = (name: string) => {
    const next = favorites.includes(name) ? favorites.filter((entry) => entry !== name) : [...favorites, name];
    setFavorites(next);
    writeJson(favoriteKey, next);
  };

  const run = useCallback(
    async (
      action: () => Promise<unknown>,
      /**
       * `null` is for the one action that speaks for itself: the delete ladder
       * returns a `cancelled` outcome, and this helper's unconditional success
       * line would announce a deletion the user just refused.
       */
      successKey: string | null,
      params?: Record<string, string>,
      /** Names what is being done for the failure dialog, and the remote a retry must reintegrate. */
      failure?: { operationKey?: string; remote?: string },
    ) => {
      if (!repoId) return;
      try {
        await action();
        if (successKey) message.success(t(successKey, params));
        await refreshRepoState(repoId);
      } catch (error) {
        // pushTag and deleteRemoteBranch are push-family calls that throw auth
        // codes; replaying this same run reproduces the original action exactly.
        if (offerCredentialLogin(error, () => void run(action, successKey, params, failure))) return;
        // The retry deliberately excludes the success toast (that is what
        // `successKey` below is for) but keeps the refresh, so the panels repaint
        // whether the retry lands or fails a second time.
        if (
          offerRecovery(error, {
            repoId,
            ...(failure?.operationKey ? { operation: failure.operationKey } : {}),
            ...(failure?.remote ? { remote: failure.remote } : {}),
            ...(successKey ? { successKey } : {}),
            ...(params ? { successParams: params } : {}),
            retry: async () => {
              await action();
              await refreshRepoState(repoId);
            },
          })
        ) {
          await refreshRepoState(repoId);
          return;
        }
        const key = messageKeyOf(error);
        message.error(t(key, { defaultValue: key }));
        await refreshRepoState(repoId);
      }
    },
    [repoId, message, t],
  );

  /**
   * Fetch is not routed through `run`: that form takes the success sentence before the
   * call happens, whereas the honest sentence depends on what the fetch did — one remote
   * or every remote, whether a remote failed, whether the run was stopped. The engine
   * chooses it; see lib/fetchOps.
   */
  const runFetch = useCallback(
    (remote?: string) => {
      if (!repoId) return;
      // Two dispatch calls instead of one dynamic command object: `dispatch` resolves its
      // return type from the literal `type`, so a computed command would come back typed as
      // every command's result.
      const call = remote
        ? api.dispatch({ type: 'fetch', repoId, remote })
        : api.dispatch({ type: 'fetchAll', repoId });
      void call.then(
        (result) => {
          reportFetch(result, { t, message, notification });
          // A run that completed *around* a refused remote reports it as a
          // value, not a throw — the login dialog still owns that case.
          offerCredentialLoginForFailed(result.failed, () => runFetch(remote));
        },
        (failure: unknown) => {
          if (offerCredentialLogin(failure, () => runFetch(remote))) return;
          // No `successKey`: the engine picks the fetch sentence (`reportFetch`), so
          // the retry replays through `runFetch` and gets its own honest report.
          if (
            offerRecovery(failure, {
              repoId,
              operation: remote ? 'failure.op.fetch' : 'failure.op.fetchAll',
              ...(remote ? { remote } : {}),
              retry: async () => {
                // A fresh dispatch, so the `call.finally` refresh cannot cover it —
                // the retry refreshes its own refs, exactly as the first attempt does.
                if (remote) await api.dispatch({ type: 'fetch', repoId, remote });
                else await api.dispatch({ type: 'fetchAll', repoId });
                await refreshRepoState(repoId);
              },
            })
          ) {
            return;
          }
          const key = messageKeyOf(failure);
          message.error(t(key, { defaultValue: key }));
        },
      );
      // Both branches refresh: an interrupted or partially failed fetch still writes the
      // refs it reached, and the ahead/behind badges are exactly what a fetch changes.
      void call.finally(() => refreshRepoState(repoId));
    },
    [repoId, message, notification, t],
  );

  /**
   * Smart checkout (DESIGN.md 2.10.4). Deliberately not routed through `run`:
   * a refusal is an outcome, not a failure - the blocked dialog owns the
   * screen, so no error toast and no undo offer may follow it.
   */
  const checkout = (branch: BranchDto) => {
    if (!repoId || branch.isHead) return;
    const name = branch.name;
    // Anchor for the undo offer's freshness gate: runSmartCheckout issues the
    // checkout engine call synchronously, so this precedes the mutation.
    const startedAtMs = Date.now();
    void runSmartCheckout(repoId, name).then(
      (result) => {
        if (result.kind === 'blocked') return;
        const toast = checkoutToastKey(result);
        message.success(t(toast.key, toast.count === null ? { name } : { name, count: toast.count }));
        // The commit log was filtered by the branch we just left.
        setUserFilter(null);
        void offerUndo(repoId, ['checkout'], startedAtMs);
      },
      async (failure: unknown) => {
        const key = messageKeyOf(failure);
        message.error(t(key, { defaultValue: key }));
        await refreshRepoState(repoId);
      },
    );
  };

  const checkoutRemoteAsLocal = (remote: string, branch: BranchDto) => {
    openDialog({ kind: 'newBranch', at: `${remote}/${branch.name}`, name: branch.name });
  };

  const mergeIntoCurrent = (branch: BranchDto) => {
    if (!repoId) return;
    void run(async () => {
      const outcome = await api.dispatch({ type: 'merge', repoId, id: branch.id, noFf: false, message: null });
      if (outcome.kind === 'conflicts') {
        message.warning(t('branch.mergeConflicts', { count: outcome.conflicts }));
      }
    }, 'branch.merged', { name: branch.name }, { operationKey: 'failure.op.merge' });
  };

  /**
   * Rebase Current onto «ref» (DESIGN.md 2.12.6: the same action on Local,
   * current-branch, Remote and Tag rows, so it is one helper wired everywhere).
   * Not routed through `run` for the same reason InteractiveRebaseDialog.start
   * is not: a conflict is an outcome the banner owns, not a failure toast.
   * `todo: null` runs the plain non-interactive rebase; the engine refuses a
   * protected HEAD before the sequencer exists (start_rebase, router.rs).
   */
  const runRebaseOnto = (ref: string) => {
    if (!repoId || !currentHead || opsBlocked) return;
    // Anchor for the undo offer's freshness gate: read before the rebase call.
    const startedAtMs = Date.now();
    void api
      .dispatch({ type: 'startRebase', repoId, upstream: ref, newBase: null, todo: null })
      .then(async () => {
        // { log: true } also fires ag:log-refresh; the rebase moved the checked-out branch.
        await refreshRepoState(repoId, { log: true });
        const ops = useOpsStore.getState().states[repoId];
        if (ops?.rebase && ops.conflicts) {
          message.warning(t('log.rebaseConflictNote'));
        } else {
          message.success(t('log.rebaseStarted'));
          // Only the completed branch asks (2.9.4): while the sequencer is paused
          // the engine refuses the record, so asking there would silently do nothing.
          await offerUndo(repoId, ['rebase'], startedAtMs);
        }
      }, async (failure: unknown) => {
        await refreshRepoState(repoId);
        const ops = useOpsStore.getState().states[repoId];
        // Conflicts stop the rebase: the banner owns continue/skip/abort.
        if (ops?.rebase) message.warning(t('log.rebaseConflictNote'));
        else {
          const key = messageKeyOf(failure);
          message.error(t(key, { defaultValue: key }));
        }
      });
  };

  /**
   * Show Diff with Working Tree (DESIGN.md 5.3). Read-only and always offered:
   * no HEAD/protection/ops gate and no hint. HEAD's own row hides compare rows
   * by the existing isHead routing, which this entry follows. The dialog reads
   * the active repository itself (CompareDialog), so the request carries only
   * the rev — a branch id (a rev-parseable OID), for local and remote rows alike.
   */
  const showWorkingTreeDiff = (branch: BranchDto) => {
    openDialog({ kind: 'compareLocal', rev: branch.id });
  };

  /**
   * The second half of Checkout and Rebase onto <current> (5.3): once the
   * selected branch is checked out, replay its commits onto the current
   * branch's tip frozen before the checkout. lib/branchRebase pins that
   * mapping (upstream = frozen C tip OID, newBase = null, todo = null): a plain
   * git rebase <upstream> then replays B's commits not reachable from C onto C.
   * Not routed through run: a conflict is an outcome the banner owns.
   */
  const startRebaseOntoFrozenTip = async (
    repoId: string,
    rebase: CheckoutRebaseArgs,
    startedAtMs: number,
  ): Promise<void> => {
    try {
      await api.dispatch({ type: 'startRebase', repoId, ...rebase });
      await refreshRepoState(repoId, { log: true });
      const ops = useOpsStore.getState().states[repoId];
      if (ops?.rebase && ops.conflicts) {
        message.warning(t('log.rebaseConflictNote'));
      } else {
        message.success(t('log.rebaseStarted'));
        // Only the completed branch asks (2.9.4): while the sequencer is paused
        // the engine refuses the record, so asking there would silently do nothing.
        await offerUndo(repoId, ['rebase'], startedAtMs);
      }
    } catch (failure) {
      await refreshRepoState(repoId);
      const ops = useOpsStore.getState().states[repoId];
      if (ops?.rebase) message.warning(t('log.rebaseConflictNote'));
      else {
        const key = messageKeyOf(failure);
        message.error(t(key, { defaultValue: key }));
      }
    }
  };

  /** Smart checkout, then the shared rebase; a blocked checkout dispatches nothing after it. */
  const checkoutLocalThenRebase = async (
    repoId: string,
    name: string,
    rebase: CheckoutRebaseArgs,
    startedAtMs: number,
  ): Promise<void> => {
    try {
      const outcome = await runSmartCheckout(repoId, name);
      if (outcome.kind === 'blocked') return;
    } catch (failure) {
      await refreshRepoState(repoId);
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
      return;
    }
    // The commit log was filtered by the branch we just left.
    setUserFilter(null);
    await startRebaseOntoFrozenTip(repoId, rebase, startedAtMs);
  };

  /**
   * Checkout and Rebase onto <current> for a local row (DESIGN.md 5.3). The
   * current branch is frozen at action start: its NAME fixes the target copy,
   * and its tip OID (currentHeadId) becomes startRebase.upstream. Gates match
   * runRebaseOnto's precondition (opsBlocked, detached HEAD, protected HEAD)
   * plus the selected branch's own protection, because after the checkout that
   * branch is HEAD and start_rebase refuses a protected HEAD before the
   * sequencer exists (router.rs).
   */
  const checkoutAndRebase = (branch: BranchDto) => {
    if (!repoId) return;
    const gate = checkoutRebaseGate({
      opsBlocked,
      currentHead,
      currentHeadId,
      targetName: branch.name,
      targetOid: branch.id,
      headProtected: isHeadProtected,
      targetProtected: Boolean(protectedFor(branch.name)),
    });
    if (gate.blocked) return;
    const plan = planCheckoutAndRebase({
      currentHead,
      currentHeadId,
      targetName: branch.name,
      targetOid: branch.id,
    });
    if (plan.kind !== 'ready') return;
    // Anchor for the undo offer's freshness gate: read before the first mutation.
    const startedAtMs = Date.now();
    void checkoutLocalThenRebase(repoId, plan.checkoutName, plan.rebase, startedAtMs);
  };

  /**
   * Remote row: IDEA would silently create the missing local tracking branch;
   * this product states that first. An existing local namesake takes the
   * ordinary smart-checkout lane (no creation, no confirmation). With none, an
   * explicit confirm names the create-tracking plan from lib/branchRebase, then
   * createBranch at the remote tip + setUpstream + the same rebase dispatch.
   */
  const checkoutAndRebaseRemote = (remote: string, branch: BranchDto) => {
    if (!repoId) return;
    const gate = checkoutRebaseGate({
      opsBlocked,
      currentHead,
      currentHeadId,
      targetName: branch.name,
      targetOid: branch.id,
      headProtected: isHeadProtected,
      targetProtected: Boolean(protectedFor(branch.name)),
    });
    if (gate.blocked) return;
    const localExisting = branchTree?.local.find((each) => each.name === branch.name) ?? null;
    const plan = planRemoteCheckoutAndRebase({
      remote,
      branchName: branch.name,
      remoteTipOid: branch.id,
      localNames: (branchTree?.local ?? []).map((each) => each.name),
      currentHead,
      currentHeadId,
    });
    if (plan.kind === 'blocked') return;
    if (plan.kind === 'existing-local') {
      // No creation and no confirmation: switch to the existing namesake.
      const existing = planCheckoutAndRebase({
        currentHead,
        currentHeadId,
        targetName: plan.localName,
        targetOid: localExisting?.id ?? branch.id,
      });
      if (existing.kind !== 'ready') return;
      void checkoutLocalThenRebase(repoId, existing.checkoutName, existing.rebase, Date.now());
      return;
    }
    modal.confirm({
      title: t(REMOTE_CREATE_CONFIRM_KEYS.title, { name: branch.name, current: currentHead }),
      content: t(REMOTE_CREATE_CONFIRM_KEYS.body, {
        name: branch.name,
        remote,
        current: currentHead,
      }),
      okText: t(REMOTE_CREATE_CONFIRM_KEYS.ok),
      cancelText: t(REMOTE_CREATE_CONFIRM_KEYS.cancel),
      onOk: async () => {
        // Anchor for the undo offer's freshness gate: before the first mutation.
        const startedAtMs = Date.now();
        try {
          const created = await api.dispatch({
            type: 'createBranch',
            repoId,
            name: plan.localName,
            at: plan.at,
            checkout: plan.checkout,
          });
          useAppStore.getState().applySnapshot(created);
          const tracked = await api.dispatch({
            type: 'setUpstream',
            repoId,
            branch: plan.localName,
            upstream: plan.upstreamTracking,
          });
          useAppStore.getState().applySnapshot(tracked);
        } catch (failure) {
          await refreshRepoState(repoId);
          const key = messageKeyOf(failure);
          message.error(t(key, { defaultValue: key }));
          return;
        }
        setUserFilter(null);
        await startRebaseOntoFrozenTip(repoId, plan.rebase, startedAtMs);
      },
    });
  };

  /**
   * The tip commit of HEAD's branch (null while detached). The builders compare
   * OIDs with it, because every rebase `ref` is an OID and a name-vs-OID
   * comparison could never match (see lib/branchMenu).
   */
  const currentHeadId = useMemo(() => {
    const head = branchTree?.head;
    return head ? (branchTree?.local.find((branch) => branch.name === head)?.id ?? null) : null;
  }, [branchTree?.head, branchTree?.local]);

  /**
   * Tag checkout (2.12.6 Tag row). Not routed through `run`: the engine returns
   * the full snapshot of the detached state and the app store must adopt it,
   * exactly as CommitListPane's Checkout Revision lane does. The tag DTO's id
   * is the peeled commit OID, which is what a detached checkout needs; the
   * engine answers with the same snapshot a revision checkout answers with.
   */
  const checkoutTagDetached = (tag: TagDto) => {
    if (!repoId) return;
    // Anchor for the undo offer's freshness gate: read before the checkout call.
    const startedAtMs = Date.now();
    // Same 4.10 pre-checkout cancel as the named-branch and revision lanes: a tag
    // double-click is a branch switch to the user, whatever HEAD ends up as.
    api.cancelRepoReads(repoId);
    const call = api
      .dispatch({ type: 'checkoutRevision', repoId, id: tag.id })
      .then((snapshot) => useAppStore.getState().applySnapshot(snapshot));
    // Two-state handler: the refresh and the undo offer must both see the
    // settled promise, and neither may leave it unhandled on failure.
    void call.then(async () => {
      message.success(t('branch.detachedCheckedOut', { name: tag.name }));
      // The commit log was filtered by the branch the detached HEAD left.
      setUserFilter(null);
      await refreshRepoState(repoId);
      await offerUndo(repoId, ['checkout'], startedAtMs);
    }, async (failure: unknown) => {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
      await refreshRepoState(repoId);
    });
  };

  /**
   * Force push (with lease) a local branch, from its row or from the TitleBar
   * (shared helper in lib/branchOps, so neither side can drift). The engine's
   * push guard fires only for force_with_lease (router.rs push), which is exactly
   * why this row — and only this row — is gated on the protection list. Without
   * an upstream there is no remote ref the lease could be checked against, so
   * the row is disabled with that explanation instead of silently guessing.
   */
  const forcePushEntry = (name: string, hasUpstream: boolean): MenuEntry => {
    const protectedPattern = protectedFor(name);
    return item({
      id: `force-push-${name}`,
      label: t('log.forcePushMenu'),
      danger: true,
      disabled: Boolean(protectedPattern) || !hasUpstream,
      hint: protectedPattern ? t('log.protectedBranchHint') : t('log.needsUpstreamHint'),
      onSelect: () =>
        // Dangerous action: confirmation modal first (2.9.3 wording states the
        // rewrite + the lease abort), then the shared helper owns the dispatch.
        modal.confirm({
          title: t('log.forcePushTitle', { branch: name }),
          content: t('log.forcePushBody'),
          okText: t('log.forcePushConfirm'),
          cancelText: t('context.cancel'),
          okButtonProps: { danger: true },
          onOk: () =>
            run(() => forcePushWithLease(repoId ?? '', name), 'log.forcePushDone', { name }, {
              operationKey: 'failure.op.push',
            }),
        }),
    });
  };

  const deleteBranch = (branch: BranchDto) => {
    modal.confirm({
      title: t('branch.deleteTitle', { name: branch.name }),
      content: t('branch.deleteBody'),
      okText: t('branch.delete'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      // No `operationKey`: a local branch delete is neither a push nor a fetch, and
      // a wrong noun in the failure title is worse than the generic line.
      onOk: () =>
        // The helper owns the whole refuse-first ladder: plain dispatch, the
        // engine-refusal re-ask (it borrows this pane's translator and modal for
        // that one dialog), refresh and the undo offer; `run` keeps the error
        // lane (a failed delete must never reach the offer). The null success
        // key is the ladder's `cancelled` answer — a dismissed force dialog
        // deleted nothing, and the success line would lie.
        run(async () => {
          const outcome = await deleteLocalBranch(repoId ?? '', branch.name, {
            t,
            confirm: (options) => modal.confirm(options),
          });
          if (outcome.kind === 'deleted') message.success(t('branch.deleted', { name: branch.name }));
        }, null),
    });
  };
  /**
   * Tag deletion has no undo offer, and that is the engine's decision rather than
   * an unwired lane: `delete_tag` runs through `with_trusted_session`, not
   * `with_undo` (core/src/app/router.rs), so no oplog record exists for
   * `offerUndo` to find — it would probe, see nothing fresh and stay silent.
   * Remote deletion is the same story with a stated reason (router.rs: a remote
   * ref is not restorable, another client can push over it, and DESIGN 2.9.4
   * forbids the false promise), which is why this row's only guard is the
   * confirmation dialog.
   */
  const deleteTag = (name: string) => {
    modal.confirm({
      title: t('branch.deleteTagTitle', { name }),
      content: t('branch.deleteTagBody'),
      okText: t('branch.deleteTag'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => run(() => api.dispatch({ type: 'deleteTag', repoId: repoId ?? '', name }), 'branch.tagDeleted', { name }),
    });
  };

  /**
   * Remote deletion (2.4.1). The engine has no undo for this (DESIGN.md 2.9.4:
   * a push outcome is not undoable - another client may push in between), so
   * the confirmation dialog is the only guard: it always runs while
   * `confirmDangerousActions` is on, and the wording states the server-wide
   * scope and that the local ref survives. Skipping the modal when the user
   * turned the setting off follows CheckoutBlockedDialog.askBeforeDiscarding,
   * the one existing consumer of the flag.
   */
  const deleteRemoteBranch = (remote: string, branch: BranchDto) => {
    const name = branch.name;
    const execute = () =>
      run(
        () =>
          api.dispatch({
            type: 'deleteRemoteBranch',
            repoId: repoId ?? '',
            name,
            remote,
          }),
        'branch.remoteBranchDeleted',
        { name, remote },
        // The remote is passed as well as interpolated: a rejection here is a push
        // rejection, and a retry must reintegrate *that* remote, not the default.
        { operationKey: 'failure.op.push', remote },
      );
    if (!confirmDangerous) {
      void execute();
      return;
    }
    modal.confirm({
      title: t('branch.deleteRemoteBranchTitle', { name, remote }),
      content: t('branch.deleteRemoteBranchBody', { remote }),
      okText: t('branch.delete'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: execute,
    });
  };

  const removeRemote = (remote: string) => {
    modal.confirm({
      // Shared builder with the manager dialog (`lib/remoteOps`): the verb also
      // sweeps every branch.*.remote/branch.*.merge pointing at the remote, and
      // the two surfaces must not drift on that disclosure.
      ...removeRemoteConfirmCopy(t, { name: remote }),
      onOk: () =>
        run(() => api.dispatch({ type: 'removeRemote', repoId: repoId ?? '', name: remote }), 'remotes.removed', {
          name: remote,
        }),
    });
  };

  // Takes the REF KEY, not the dto: the log's selection is keyed by ref, so a
  // row and the toolbar menu must toggle the SAME string — `branch.id` would
  // toggle an oid no longer in the vocabulary. The menu's verb is 「在日志中打开」,
  // so it replaces the scope with this ref (2.4.1) and brings the history tab up;
  // the row's own single click does the first half only, in place.
  const showInLog = (refKey: string) => {
    focusRef(refKey);
    setLogTab('log');
  };

  /**
   * A row's single-click verb comes from the options menu's table (spec 4.4 ·
   * D187 判断 1): under the default 「筛选」档 it narrows exactly like today, under
   * 「选中」档 it locates the tip without touching the scope. The keyboard stays in
   * lockstep because Enter/Space end in `.click()` (onTreeKeyDown), so this one
   * definition serves the whole row. Distinct from `showInLog` above: that is the
   * context menu's explicit 「在日志中打开」 command, which always focuses + reveals
   * and must never consult the preference.
   */
  const handleRowClick = (refKey: string, tipOid: string) => {
    const effect = branchClickEffect(branchOptions.clickBehavior, branchOptions.updateFilterOnClick);
    if (effect.setScope) focusRef(refKey);
    // 定位到该分支 tip：跳提交必须把日志带上来，照 showInLog 的既有做法。
    if (effect.revealTip) {
      if (repoId) void useLogStore.getState().selectCommit(repoId, tipOid);
      setLogTab('log');
    }
  };

  const favoriteEntry = (name: string): MenuEntry =>
    item({
      id: `favorite-${name}`,
      label: favorites.includes(name) ? t('branch.clearFavorite') : t('branch.setFavorite'),
      icon: favorites.includes(name) ? <StarFilled /> : <StarOutlined />,
      onSelect: () => toggleFavorite(name),
    });

  const localMenu = (branch: BranchDto): MenuEntry[] => {
    const upstream = branch.upstream;
    // Engine delete_branch guards by ref name (router.rs), so the protection
    // list blocks this row even when another branch is checked out.
    const deleteProtected = Boolean(protectedFor(branch.name));
    const deleteGate = branchDeleteGate({ isHead: branch.isHead, protected: deleteProtected });
    const entries: MenuEntry[] = [
      item({
        id: 'checkout',
        label: t('log.checkout'),
        disabled: branch.isHead,
        hint: t('branch.alreadyCheckedOut'),
        onSelect: () => checkout(branch),
      }),
      item({
        id: 'update',
        label: t('sync.updateMenu'),
        disabled: !branch.isHead,
        hint: t('branch.updateCurrentOnly'),
        onSelect: () => openDialog({ kind: 'update' }),
      }),
      item({
        id: 'push',
        label: t('sync.pushMenu'),
        onSelect: () => openDialog({ kind: 'push', branch: branch.name, remote: upstream?.remote ?? null }),
      }),
      pushAllUpToHereEntry(t, branch.id, currentHead, () =>
        openDialog({ kind: 'push', upToHere: branch.id, branch: currentHead ?? undefined }),
      ),
      forcePushEntry(branch.name, Boolean(upstream)),
      separator(),
      item({
        id: 'rename',
        label: t('branch.renameMenu'),
        onSelect: () => openDialog({ kind: 'renameBranch', name: branch.name }),
      }),
      item({
        id: 'delete',
        label: t('branch.deleteMenu'),
        danger: true,
        // Hint precedence (HEAD before protection) lives in lib/branchDelete,
        // the same helper TitleBar uses; ContextMenu shows one hint per row.
        disabled: deleteGate.disabled,
        hint: deleteGate.hintKey ? t(deleteGate.hintKey) : undefined,
        onSelect: () => deleteBranch(branch),
      }),
      item({
        id: 'merge',
        label: t('branch.mergeIntoCurrent'),
        disabled: branch.isHead,
        hint: t('branch.sameBranch'),
        onSelect: () => mergeIntoCurrent(branch),
      }),
      rebaseCurrentOntoEntry(t, {
        ref: branch.id,
        label: branch.name,
        opsBlocked,
        currentHead,
        currentHeadId,
        headProtected,
        onSelect: () => runRebaseOnto(branch.id),
      }),
      item({
        id: 'set-upstream',
        label: upstream ? t('branch.changeUpstream') : t('branch.setUpstream'),
        onSelect: () => openDialog({ kind: 'setUpstream', branch: branch.name }),
      }),
      separator(),
      // New Branch Here pre-fills the starting point with this row's tip, so
      // the dialog cannot start from wherever HEAD happens to be.
      item({
        id: 'new-branch-here',
        label: t('context.newBranchHere'),
        onSelect: () => openDialog({ kind: 'newBranch', at: branch.id }),
      }),
      item({ id: 'new-tag', label: t('context.newTagHere'), onSelect: () => openDialog({ kind: 'createTag', at: branch.id }) }),
      favoriteEntry(branch.name),
      separator(),
      item({ id: 'show-log', label: t('context.openInLog'), onSelect: () => showInLog(localRefKey(branch.name)) }),
      item({ id: 'copy', label: t('context.copyBranchName'), onSelect: () => void copyTextSafe(branch.name) }),
    ];
    const headBranch = branchTree?.head;
    if (headBranch && !branch.isHead) {
      entries.splice(entries.length - 2, 0, item({
        id: 'compare',
        label: t('compare.menuLocal'),
        onSelect: () =>
          openDialog({
            kind: 'compare',
            left: headBranch,
            right: branch.name,
            leftLabel: headBranch,
            rightLabel: branch.name,
          }),
      }));
    }
    // DESIGN.md 5.3: the two direct commands of a Local row. Show Diff with
    // Working Tree is read-only, so it has no gate and no hint — always enabled,
    // even while an operation is paused or HEAD is protected. Checkout and
    // Rebase onto <current> is gated and carries its reason.
    const rebaseGate = checkoutRebaseGate({
      opsBlocked,
      currentHead,
      currentHeadId,
      targetName: branch.name,
      targetOid: branch.id,
      headProtected: isHeadProtected,
      targetProtected: Boolean(protectedFor(branch.name)),
    });
    entries.splice(
      entries.length - 2,
      0,
      item({
        id: 'show-diff-with-working-tree',
        label: t('branch.showDiffWithWorkingTree'),
        onSelect: () => showWorkingTreeDiff(branch),
      }),
      item({
        id: 'checkout-and-rebase',
        label: t('branch.checkoutAndRebaseOnto', { branch: currentHead ?? branch.name }),
        disabled: rebaseGate.blocked !== null,
        hint: rebaseGate.hintKey ? t(rebaseGate.hintKey) : undefined,
        onSelect: () => checkoutAndRebase(branch),
      }),
    );
    return entries;
  };

  const currentMenu = (branch: BranchDto): MenuEntry[] => [
    item({ id: 'update', label: t('sync.updateMenu'), onSelect: () => openDialog({ kind: 'update' }) }),
    item({
      id: 'push',
      label: t('sync.pushMenu'),
      onSelect: () => openDialog({ kind: 'push', branch: branch.name, remote: branch.upstream?.remote ?? null }),
    }),
    forcePushEntry(branch.name, Boolean(branch.upstream)),
    item({ id: 'rename', label: t('branch.renameMenu'), onSelect: () => openDialog({ kind: 'renameBranch', name: branch.name }) }),
    // The current branch's own tip: passing `at` keeps the tag where the row is,
    // even if the dialog would otherwise default to the same place today.
    item({ id: 'new-tag', label: t('context.newTagHere'), onSelect: () => openDialog({ kind: 'createTag', at: branch.id }) }),
    // No "Merge into Current" here despite the 2.12.6 row: this menu only opens on
    // the HEAD row, where the merge would target the branch it is already on.
    // Same reasoning removes the row's "Rebase Current onto Selected": its only
    // possible target is HEAD's own tip (self-target, permanently disabled), and
    // the real gesture lives where IDEA puts it — right-click the TARGET row
    // (Local/Remote rows carry rebaseCurrentOntoEntry). A permanently dead row in
    // every state is not an honest disabled row (D52③ covers state, not
    // structure), and the merge row above already set that precedent.
    favoriteEntry(branch.name),
    separator(),
    item({ id: 'copy', label: t('context.copyBranchName'), onSelect: () => void copyTextSafe(branch.name) }),
  ];

  const remoteBranchMenu = (branch: BranchDto, remote: string): MenuEntry[] => {
    const entries = buildRemoteBranchMenu({
      t,
      branch,
      remote,
      opsBlocked,
      currentHead,
      currentHeadId,
      headProtected,
      deleteProtected: Boolean(protectedFor(branch.name)),
      onCheckoutNewLocal: () => checkoutRemoteAsLocal(remote, branch),
      // Checkout as…: same dialog, no pre-filled name — the user names the local
      // branch at creation, which is the only thing separating it from the row above.
      onCheckoutAs: () => openDialog({ kind: 'newBranch', at: `${remote}/${branch.name}` }),
      onMerge: () => mergeIntoCurrent(branch),
      onRebase: () => runRebaseOnto(branch.id),
      // The engine rev_parses both compare sides, so the remote-tracking full
      // name resolves; the labels keep the dialog panels readable.
      onCompare: (fullName) =>
        openDialog({
          kind: 'compare',
          left: currentHead ?? branch.id,
          right: fullName,
          leftLabel: currentHead ?? undefined,
          rightLabel: fullName,
        }),
      onFetch: () => runFetch(remote),
      onCopyName: (fullName) => void copyTextSafe(fullName),
      onShowLog: () => showInLog(remoteRefKey(remote, branch.name)),
      onDeleteRemote: () => deleteRemoteBranch(remote, branch),
    });
    // DESIGN.md 5.3 also names the Remote rows. The same read-only diff row,
    // and Checkout and Rebase onto <current> through the explicit
    // create-tracking confirmation in checkoutAndRebaseRemote (a missing local
    // namesake is never created silently). buildRemoteBranchMenu's own order is
    // pinned by branchMenu.test.ts, so the two 5.3 rows are appended here.
    const rebaseGate = checkoutRebaseGate({
      opsBlocked,
      currentHead,
      currentHeadId,
      targetName: branch.name,
      targetOid: branch.id,
      headProtected: isHeadProtected,
      targetProtected: Boolean(protectedFor(branch.name)),
    });
    entries.push(
      item({
        id: 'show-diff-with-working-tree',
        label: t('branch.showDiffWithWorkingTree'),
        onSelect: () => showWorkingTreeDiff(branch),
      }),
      item({
        id: 'checkout-and-rebase',
        label: t('branch.checkoutAndRebaseOnto', { branch: currentHead ?? branch.name }),
        disabled: rebaseGate.blocked !== null,
        hint: rebaseGate.hintKey ? t(rebaseGate.hintKey) : undefined,
        onSelect: () => checkoutAndRebaseRemote(remote, branch),
      }),
    );
    return entries;
  };

  const remoteNodeMenu = (remote: string): MenuEntry[] => [
        item({ id: 'fetch', label: t('shell.fetch'), onSelect: () => runFetch(remote) }),
    separator(),
    item({ id: 'edit-remote', label: t('remotes.rename'), onSelect: () => openDialog({ kind: 'remotes' }) }),
    item({
      id: 'remove-remote',
      label: t('remotes.remove'),
      danger: true,
      onSelect: () => removeRemote(remote),
    }),
    separator(),
    item({
      id: 'copy-url',
      label: t('remotes.copyUrl'),
      disabled: !remotes.find((entry) => entry.name === remote)?.url,
      // The list only carries the credential-masked URL (DESIGN.md 4.10), so this
      // is a *safe to paste anywhere* share form, not a way to move a login.
      hint: remotes.find((entry) => entry.name === remote)?.credentialsEmbedded
        ? t('remotes.copyUrlMasked')
        : undefined,
      onSelect: () => {
        const url = remotes.find((entry) => entry.name === remote)?.url;
        if (url) void copyTextSafe(url);
      },
    }),
    // DESIGN.md 2.12.6 order ends here with 「Open in Browser」, directly after Copy URL —
    // both rows act on the same masked RemoteEntryDto.url.
    item({
      id: 'open-in-browser',
      label: t('context.openInBrowser'),
      // The planner only ever *explains* a URL that exists (lib/remoteWeb header:
      // a refusal always means "there is a URL and it cannot be opened"), so the
      // no-URL case goes dark exactly like the Copy URL row above it. A URL that
      // exists but plans to a refusal stays enabled: a silently dead row would
      // teach nothing (D52③), the click answers with the typed reason instead.
      disabled: !remotes.find((entry) => entry.name === remote)?.url,
      onSelect: () => {
        const url = remotes.find((entry) => entry.name === remote)?.url;
        if (!url) return;
        const plan = planRemoteWebPage(url);
        if (plan.status === 'refused') {
          // Refused locally, before any IPC: the planner is the security gate, so
          // a URL it rejected never reaches the engine. Surfacing reuses the
          // inline menu-refusal lane (InputEditMenuHost's clipboardBlocked row);
          // the copy is the existing context.openBrowserRefused* trio via the
          // planner's own key table.
          message.warning(t(REMOTE_WEB_REFUSAL_KEYS[plan.reason]));
          return;
        }
        // Engine re-validation can still refuse, and a spawn can fail
        // (tools.launch_failed); both arrive as ApiErrors, so this is the same
        // messageKeyOf → message.error lane the neighbouring remove/fetch
        // actions use — no success toast, because a launched browser is a fact
        // the user sees, and no refresh, because nothing in the repo changed.
        void api.remoteOpenWeb(plan.url).catch((failure: unknown) => {
          const key = messageKeyOf(failure);
          message.error(t(key, { defaultValue: key }));
        });
      },
    }),
  ];

  const tagMenu = (tag: TagDto): MenuEntry[] =>
    buildTagMenu({
      t,
      tag,
      opsBlocked,
      onCheckoutDetached: checkoutTagDetached,
      // The log already lists every tag row; switching tabs is all this row can
      // ask for (branches additionally toggle their own commit filter).
      onShowLog: () => setLogTab('log'),
      // `at` is the tag *name*, not the peeled id: a new branch should start at
      // whatever the tag points at now, and rev-parsing the name says so.
      onCreateBranch: () => openDialog({ kind: 'newBranch', at: tag.name }),
      onPushTag: () =>
        run(
          () => api.dispatch({ type: 'pushTag', repoId: repoId ?? '', name: tag.name }).then(() => null),
          'branch.tagPushed',
          { name: tag.name },
          { operationKey: 'failure.op.pushTag' },
        ),
      onDeleteTag: () => deleteTag(tag.name),
      onCopyName: () => void copyTextSafe(tag.name),
    });

  const backgroundMenu = (event: React.MouseEvent) => {
    openMenuForEvent(event, [
      item({ id: 'new-branch', label: t('branch.newMenu'), onSelect: () => openDialog({ kind: 'newBranch' }) }),
      item({ id: 'new-tag', label: t('branch.newTagMenu'), onSelect: () => openDialog({ kind: 'createTag' }) }),
      separator(),
      item({
        id: 'fetch-all',
        label: t('branch.fetchAll'),
        onSelect: () => runFetch(),
      }),
      item({ id: 'manage-remotes', label: t('remotes.title'), onSelect: () => openDialog({ kind: 'remotes' }) }),
      separator(),
      item({ id: 'refresh', label: t('log.refreshBranches'), onSelect: () => repoId && void loadBranches(repoId) }),
      item(
        {
          id: 'collapse',
          // Same one-button-two-verbs rule as the rail (lib/branchRail.ts): with
          // every section already folded a plain collapse would dead-click, so the
          // row inverts. Reading `collapseMode` here is a render-time closure —
          // the menu is rebuilt on every open, so it is never stale.
          label: t(collapseMode === 'collapse' ? 'log.collapseAll' : 'log.expandAll'),
          onSelect: () => {
            setLocalOpen(collapseMode === 'expand');
            setRemotesOpen(collapseMode === 'expand');
            setTagsOpen(collapseMode === 'expand');
          },
        },
      ),
    ]);
  };

  const currentHead = branchTree?.head ?? null;
  const query = branchSearch;

  // Left action rail (DESIGN.md 2.4.1). The item table and its gates live in
  // lib/branchRail.ts; this is only the wiring. `otherLocalCount` counts from the
  // unfiltered tree on purpose — the compare picker opens its own list, so a
  // search filter in the tree does not change what exists to compare against.
  const collapseMode = collapseAction({ local: localOpen, remotes: remotesOpen, tags: tagsOpen });
  const railItems = buildBranchRail(
    {
      headBranch: currentHead,
      otherLocalCount: (branchTree?.local ?? []).filter((branch) => !branch.isHead).length,
      hasWorkingTree: repoRoot !== null,
      isDesktop: isTauri(),
    },
    collapseMode,
  );
  const onRailActivate = (id: BranchRailItemId, anchor: HTMLElement | null) => {
    switch (id) {
      case 'newBranch':
        openDialog({ kind: 'newBranch' });
        break;
      case 'newTag':
        openDialog({ kind: 'createTag' });
        break;
      case 'compare': {
        // Second-level picker on the button, same shape as the TitleBar dropdown:
        // HEAD is always the left side (the dialog reads it as merge-base…right),
        // the picked branch is the right side; HEAD's own row is greyed because
        // comparing a branch with itself renders a line-by-line empty diff.
        if (!currentHead || !anchor) return;
        const headBranch = currentHead;
        openMenuForAnchor(
          anchor,
          (branchTree?.local ?? []).map((branch) =>
            item({
              id: `rail-compare-${branch.name}`,
              label: branch.name,
              disabled: branch.isHead,
              hint: branch.isHead ? t('branch.sameBranch') : undefined,
              onSelect: () =>
                openDialog({
                  kind: 'compare',
                  left: headBranch,
                  right: branch.name,
                  leftLabel: headBranch,
                  rightLabel: branch.name,
                }),
            }),
          ),
        );
        break;
      }
      case 'reveal':
        // Same session-routed call RepoTabStrip's 「Reveal in file manager」 makes:
        // the engine resolves (and sandbox-checks) the path, the shell spawns.
        // A failure is an OS refusal (no explorer on this box), not a repo state,
        // so it toasts like every other reveal in the app.
        if (repoId && repoRoot) {
          void api.repoReveal(repoId, repoRoot).catch(() => message.error(t('diff.revealFailed')));
        }
        break;
      case 'collapse':
        // One button, two verbs: lib/branchRail.ts decides which by section state,
        // mirroring the blank-area menu's 「Collapse all」 row.
        setLocalOpen(collapseMode === 'expand');
        setRemotesOpen(collapseMode === 'expand');
        setTagsOpen(collapseMode === 'expand');
        break;
      case 'options': {
        // The pane's own options menu (spec 4.4 · DESIGN.md D187), anchored on the
        // gear button like the compare picker above: the five entries come from the
        // pure builder, the preferences from store/branchOptions. `navigate-head`
        // acts on HEAD's branch (the pane-level head, not a row — see the module
        // doc of lib/branchOptions), so it hands the tip OID to the log's detail
        // panel and its availability is `currentHeadId !== null`, the same detached
        // signal the builders use.
        if (!anchor) return;
        openMenuForAnchor(
          anchor,
          buildBranchOptionsMenu({
            t,
            options: branchOptions,
            readOnly: branchOptionsReadOnly,
            headAvailable: currentHeadId !== null,
            onPatch: patchBranchOptions,
            onNavigateToHead: () => {
              setLogTab('log');
              if (currentHeadId) void useLogStore.getState().selectCommit(repoId ?? '', currentHeadId);
            },
          }),
        );
        break;
      }
    }
  };

  const local = useMemo(() => {
    const rows = (branchTree?.local ?? []).filter((branch) => matchesBranch(branch.name, query));
    return [...rows].sort((a, b) => {
      if (a.isHead !== b.isHead) return a.isHead ? -1 : 1;
      const favA = favorites.includes(a.name) ? 1 : 0;
      const favB = favorites.includes(b.name) ? 1 : 0;
      if (favA !== favB) return favB - favA;
      return a.name.localeCompare(b.name);
    });
  }, [branchTree?.local, query, favorites]);

  /**
   * The same rows, folded at their slashes (D178). The sort above is the order the
   * fold preserves, which is why folding is a separate step: a model that also
   * sorted would have to be told what 「HEAD first」 means, and that rule belongs
   * to the pane, not to a slash.
   *
   * 按目录分组关掉时（spec 4.4 · D187）不折叠，直接给 renderNodes 一列扁平叶子：
   * 每行是一个分支、name 用完整分支名（折叠态那句只印末段是给文件夹让位，平铺态
   * 没有文件夹可让，`feature/a` 与 `release/a` 若都印 `a` 就重了）。foldedFolders
   * 不清空——只是渲染不看它，用户自己折的折叠保留，重开分组还能回来。
   */
  const localLeafRows = useMemo(() => local.map((branch) => ({ kind: 'leaf' as const, name: branch.name, branch })), [local]);
  const localTree = useMemo(
    () => (branchOptions.groupByFolder ? foldBranches(local, (branch) => branch.name) : localLeafRows),
    [local, branchOptions.groupByFolder, localLeafRows],
  );

  const remotesFiltered = useMemo(
    () =>
      (branchTree?.remotes ?? [])
        .map((group) => {
          const branches = group.branches.filter((branch) =>
            matchesBranch(`${group.remote}/${branch.name}`, query),
          );
          return {
            remote: group.remote,
            branches,
            // Remote branches fold too, one level deeper than the remote's own row.
            // 按目录分组关掉时与本地同款：扁平叶子、完整分支名。
            tree: branchOptions.groupByFolder
              ? foldBranches(branches, (branch) => branch.name)
              : branches.map((branch) => ({ kind: 'leaf' as const, name: branch.name, branch })),
          };
        })
        .filter((group) => group.branches.length > 0),
    // `groupByFolder` 在 memo 体内决定了折法，漏掉依赖会留下过期结果：切走分组后
    // 远端区要等别的量变才重折。
    [branchTree?.remotes, query, branchOptions.groupByFolder],
  );
  /**
   * 显示标签关掉时直接置空（spec 4.4 · D187）：`navRows()` 跟着少掉整段，搜索时
   * tag 也不进 `matchesBranch`，命中数与可见行一致。
   */
  const tags = useMemo(
    () => (branchOptions.showTags ? (branchTree?.tags ?? []).filter((tag) => matchesBranch(tag.name, query)) : []),
    [branchTree?.tags, query, branchOptions.showTags],
  );

  /**
   * The tree's keyboard contract (DESIGN.md 2.4.1): ONE Tab stop on the scrolling
   * container, `aria-activedescendant` naming the row the arrow keys are on, and
   * the shared `--ag-active-bg` wash from styles/list-nav.css as the visible half of it.
   *
   * Every key ends by pressing the row's own button (`.click()`), never by
   * re-deriving what the row does: a second copy of 「收窄到该 ref」 / 「折叠这一组」
   * is exactly how the pointer and the keyboard start disagreeing.
   */
  const treeRef = useRef<HTMLDivElement | null>(null);
  const [activeRowId, setActiveRowId] = useState<string | null>(null);

  /** The keyboard destinations, in DOM order — the order the eye already reads. */
  const navRows = useCallback(
    (): HTMLElement[] => Array.from(treeRef.current?.querySelectorAll<HTMLElement>('[data-ag-nav-row]') ?? []),
    [],
  );

  /**
   * The row's visual parent: a remote branch hangs under its remote name, every
   * other row under its section header. Read off the markup instead of tracked in
   * state, because the markup is what decides which parents are visible at all.
   */
  const parentRowOf = (row: HTMLElement): HTMLElement | undefined => {
    // The nearest folder that owns this row (D178). For a leaf that is the folder
    // it sits in; for a folder's own title the climb starts one level up — its
    // container names *it*, so `closest` would return the row itself and Left
    // would become a key that visibly does nothing.
    const own = row.closest('.ag-branch-folder');
    const ownTitle = own?.querySelector(':scope > .ag-branch-folder-title') ?? null;
    const owner = ownTitle === row ? own?.parentElement?.closest('.ag-branch-folder') : own;
    const folderTitle = owner?.querySelector(':scope > .ag-branch-folder-title');
    if (folderTitle instanceof HTMLElement) return folderTitle;
    const remoteTitle = row.closest('.ag-remote-group')?.querySelector('.ag-remote-title');
    if (remoteTitle instanceof HTMLElement && remoteTitle !== row) return remoteTitle;
    const sectionGroup = row.closest('.ag-branch-section')?.querySelector('.ag-branch-group');
    return sectionGroup instanceof HTMLElement && sectionGroup !== row ? sectionGroup : undefined;
  };

  const onTreeKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement | null;
    if (target && target !== event.currentTarget) {
      if (target.isContentEditable || TEXT_ENTRY_TAGS.has(target.tagName)) return;
      // A group header is a real `<button>`: the platform already activates it on
      // Enter/Space, and handling the key here too would fold and unfold in one press.
      if ((event.key === 'Enter' || event.key === ' ') && isButtonLike(target)) return;
    }

    const rows = navRows();
    if (rows.length === 0) return;
    const index = activeRowId === null ? -1 : rows.findIndex((row) => row.id === activeRowId);
    const current = index >= 0 ? rows[index] : null;
    const expanded = current?.getAttribute('aria-expanded');

    const move = (next: HTMLElement | undefined) => {
      if (!next) return;
      setActiveRowId(next.id);
      // The destination may sit outside the viewport; `nearest` scrolls only then.
      next.scrollIntoView({ block: 'nearest' });
    };

    switch (event.key) {
      case 'ArrowDown':
        // `index + 1` covers the never-entered case too: -1 + 1 is the first row.
        move(rows[index + 1]);
        break;
      case 'ArrowUp':
        move(index < 0 ? rows[rows.length - 1] : rows[index - 1]);
        break;
      case 'Home':
        move(rows[0]);
        break;
      case 'End':
        move(rows[rows.length - 1]);
        break;
      case 'ArrowRight':
        // Right opens a closed section; on an open one it steps into its contents,
        // which is the direction the reader is already travelling.
        if (expanded === 'false') current?.click();
        else if (expanded === 'true') move(rows[index + 1]);
        break;
      case 'ArrowLeft':
        // Left closes an open section, otherwise climbs out to the parent row.
        if (expanded === 'true') current?.click();
        else if (current) move(parentRowOf(current));
        break;
      case 'Enter':
      case ' ':
        if (!current) return;
        // Enter alone does nothing on a div and Space would scroll the pane: both
        // are this row's verb, and the row's only definition of it is its click.
        event.preventDefault();
        current.click();
        break;
      default:
        // Every other key belongs to the platform (Escape, Tab, typeahead…).
        return;
    }
    event.preventDefault();
  };

  /**
   * Clicking a row parks the keyboard on it as well. Without this the arrow keys
   * resume from wherever they were last left — which after a pointer click is
   * somewhere the user is no longer looking.
   */
  const onTreeRowClick = (event: React.MouseEvent<HTMLDivElement>) => {
    const row = (event.target as HTMLElement | null)?.closest<HTMLElement>('[data-ag-nav-row]');
    if (row) setActiveRowId(row.id);
  };

  /**
   * Drag source for 「拖进日志」 (2.12.6). `copy` and nothing else: the drag narrows
   * what the list shows, it never moves a ref. HEAD and the section headers are not
   * sources — neither names a ref a walk could start from.
   */
  const onRefDragStart = (event: React.DragEvent<HTMLElement>, refKey: string) => {
    const transfer = event.dataTransfer;
    if (!transfer) return;
    transfer.setData(REF_DRAG_MIME, refKey);
    transfer.effectAllowed = 'copy';
  };

  // A fold or a filter can remove the row the keyboard was on. `aria-activedescendant`
  // must not name a row that is gone, and the next arrow key should start from the
  // top rather than resume at a ghost.
  useEffect(() => {
    if (activeRowId === null) return;
    if (!navRows().some((row) => row.id === activeRowId)) setActiveRowId(null);
  }, [activeRowId, navRows, local, remotesFiltered, tags, localOpen, remotesOpen, tagsOpen]);

  /**
   * A local branch row, at whatever depth the fold placed it (D178). Extracted
   * from the section's `.map` when that section became a tree: the row is now
   * reached from inside a folder as well as from the section's top level, and a
   * folder that restated the markup would be a second copy of 「what a branch row
   * does」 — the copy that drifts the first time either side changes.
   */
  const localLeaf = (leaf: BranchLeaf<BranchDto>, depth: number): ReactElement => {
    const branch = leaf.branch;
    const refKey = localRefKey(branch.name);
    const inScope = selectedRefs.includes(refKey);
    const nodeId = refRowId(refKey);
    return (
      <div
        // The ref key, not `branch.id`: two refs sharing one tip are two rows, and
        // duplicate React keys would make the highlight jump.
        key={refKey}
        id={nodeId}
        className={`ag-branch-row${branch.isHead ? ' is-head' : ''}${inScope ? ' is-filtered is-scoped' : ''}${
          activeRowId === nodeId ? ' is-active' : ''
        }`}
        data-ag-nav-row=""
        role="treeitem"
        aria-level={TREE_LEVEL.ref + depth}
        aria-selected={inScope}
        title={`${branch.name}${ROW_HINT_SEPARATOR}${t('log.dragToLog')}`}
        draggable
        onDragStart={(event) => onRefDragStart(event, refKey)}
        onClick={() => handleRowClick(refKey, branch.id)}
        onContextMenu={(event) => {
          event.stopPropagation();
          openMenuForEvent(event, branch.isHead ? currentMenu(branch) : localMenu(branch));
        }}
      >
        {favorites.includes(branch.name) ? (
          <StarFilled className="ag-branch-favorite" aria-label={t('branch.favorite')} />
        ) : (
          <BranchesOutlined className="ag-branch-icon" />
        )}
        {/* The last segment only (D178): the folder row above already names the
            group, and printing it twice would make the indent look decorative. The
            full name stays on the row's `title` and on the ref key. */}
        <span className="ag-branch-name">{leaf.name}</span>
        {branch.divergence && (branch.divergence.ahead > 0 || branch.divergence.behind > 0) ? (
          <span className="ag-branch-divergence">
            {branch.divergence.ahead > 0 ? (
              <span className="ag-ahead">↗{formatDivergenceCount(branch.divergence.ahead)}</span>
            ) : null}
            {branch.divergence.behind > 0 ? (
              <span className="ag-behind">↙{formatDivergenceCount(branch.divergence.behind)}</span>
            ) : null}
          </span>
        ) : null}
      </div>
    );
  };

  /** The same row for a remote branch, which names its remote in the ref key. */
  const remoteLeafFor = (remote: string) => (leaf: BranchLeaf<BranchDto>, depth: number): ReactElement => {
    const branch = leaf.branch;
    const refKey = remoteRefKey(remote, branch.name);
    const inScope = selectedRefs.includes(refKey);
    const nodeId = refRowId(refKey);
    return (
      <Tooltip
        key={refKey}
        title={`${branch.name}${ROW_HINT_SEPARATOR}${t('log.dragToLog')}`}
        placement="right"
      >
        <div
          id={nodeId}
          className={`ag-branch-row is-remote${inScope ? ' is-filtered is-scoped' : ''}${
            activeRowId === nodeId ? ' is-active' : ''
          }`}
          data-ag-nav-row=""
          role="treeitem"
          aria-level={TREE_LEVEL.remoteRef + depth}
          aria-selected={inScope}
          draggable
          onDragStart={(event) => onRefDragStart(event, refKey)}
          onClick={() => handleRowClick(refKey, branch.id)}
          onContextMenu={(event) => {
            event.stopPropagation();
            openMenuForEvent(event, remoteBranchMenu(branch, remote));
          }}
        >
          <BranchesOutlined className="ag-branch-icon" />
          <span className="ag-branch-name">{leaf.name}</span>
        </div>
      </Tooltip>
    );
  };

  /**
   * The folded rows (D178): a folder is a row that folds and nothing else, and
   * every leaf goes back through its own section's renderer — so a branch inside
   * `backup/` scopes, drags and opens its menu exactly like one at the top, and
   * the only things depth changes are the indent and the level it reports.
   *
   * `keyPrefix` qualifies the fold key (`local:`, `remote:origin:`) so two
   * sections that both contain `backup` fold independently.
   */
  const renderNodes = (
    nodes: BranchTreeNode<BranchDto>[],
    depth: number,
    keyPrefix: string,
    levelBase: number,
    leaf: (leaf: BranchLeaf<BranchDto>, depth: number) => ReactElement,
  ): ReactElement[] =>
    nodes.flatMap((node) => {
      if (node.kind === 'leaf') return [leaf(node, depth)];
      const key = `${keyPrefix}${node.path}`;
      const open = !foldedFolders.includes(key);
      const titleId = rowId(`folder-${encodeURIComponent(key)}`);
      return [
        <div className="ag-branch-folder" key={`folder:${key}`}>
          <button
            type="button"
            id={titleId}
            className={`ag-branch-folder-title${activeRowId === titleId ? ' is-active' : ''}`}
            data-ag-nav-row=""
            role="treeitem"
            aria-level={levelBase + depth}
            aria-expanded={open}
            // Negative for the same reason as the section headers: the tree owns
            // the single Tab stop.
            tabIndex={-1}
            title={node.path}
            onClick={() => toggleFolder(key)}
          >
            {open ? <DownOutlined /> : <RightOutlined />}
            <FolderOutlined className="ag-branch-icon" />
            <span className="ag-branch-name">{node.name}</span>
          </button>
          {open ? (
            <div className="ag-branch-folder-children">
              {renderNodes(node.children, depth + 1, keyPrefix, levelBase, leaf)}
            </div>
          ) : null}
        </div>,
      ];
    });

  return (
    <div className="ag-branch-pane">
      <div className="ag-pane-toolbar">
        <Input
          size="small"
          className="ag-filter-input"
          prefix={<SearchOutlined />}
          value={branchSearch}
          onChange={(event) => setBranchSearch(event.target.value)}
          // 标签藏起来时搜索框的承诺只剩分支，别再用「分支或标签」骗人（D187）。
          placeholder={t(branchOptions.showTags ? 'log.branchSearch' : 'branch.branchSearch')}
          allowClear
          spellCheck={false}
        />
        <IconButton
          title={t('log.refreshBranches')}
          icon={<ReloadOutlined spin={branchLoading} />}
          onClick={() => repoId && void loadBranches(repoId)}
        />
      </div>

      <div className="ag-branch-pane-body">
        <BranchRail items={railItems} collapseExpanded={collapseMode === 'collapse'} onActivate={onRailActivate} />

        <div
          ref={treeRef}
          className="ag-branch-scroll"
          role="tree"
          tabIndex={0}
          data-ag-row-nav=""
          aria-label={t('log.branch')}
          aria-activedescendant={activeRowId ?? undefined}
          onKeyDown={onTreeKeyDown}
          onClickCapture={onTreeRowClick}
          onContextMenu={backgroundMenu}
        >
        {/* The HEAD row IS 「跟随 HEAD」, so it is the selection only while no ref is
            scoped. It deliberately takes no `is-scoped`: being unscoped is its
            meaning, not a narrower version of being scoped. */}
        <div
          id={headRowId}
          className={`ag-branch-head-row${activeRowId === headRowId ? ' is-active' : ''}`}
          data-ag-nav-row=""
          role="treeitem"
          aria-level={TREE_LEVEL.section}
          aria-selected={selectedRefs.length === 0}
          title={currentHead ?? undefined}
          onClick={() => focusRef(null)}
          onContextMenu={(event) => {
            event.stopPropagation();
            openMenuForEvent(event, [
              item({
                id: 'show-head',
                label: t('context.openInLog'),
                disabled: !currentHead,
                onSelect: () => {
                  setLogTab('log');
                  // The tip *OID*, never the branch name: selectCommit feeds
                  // Oid::from_hex (core/src/domain/ids.rs), which needs exactly 40
                  // hex chars, so a name would always error as invalid_oid. The
                  // head menu mirrors the options gear's `navigate-head` entry.
                  if (currentHeadId) void useLogStore.getState().selectCommit(repoId ?? '', currentHeadId);
                },
              }),
              item({
                id: 'copy-head',
                label: t('log.copyHash'),
                disabled: !currentHead,
                onSelect: () => currentHead && void copyTextSafe(currentHead),
              }),
            ]);
          }}
        >
          <span className="ag-branch-head-label">{t('log.head')}</span>
        </div>

        <div className="ag-branch-section">
          <button
            type="button"
            id={localGroupId}
            className={`ag-branch-group${activeRowId === localGroupId ? ' is-active' : ''}`}
            data-ag-nav-row=""
            role="treeitem"
            aria-level={TREE_LEVEL.section}
            aria-expanded={localOpen}
            // Negative: the tree owns the single Tab stop (the scroll container);
            // a mounted button would otherwise add one per section.
            tabIndex={-1}
            onClick={() => setLocalOpen((value) => !value)}
          >
            {localOpen ? <DownOutlined /> : <RightOutlined />}
            <span>{t('log.local')}</span>
          </button>
          {localOpen ? renderNodes(localTree, 0, 'local:', TREE_LEVEL.ref, localLeaf) : null}
        </div>

        <div className="ag-branch-section">
          <button
            type="button"
            id={remoteGroupId}
            className={`ag-branch-group${activeRowId === remoteGroupId ? ' is-active' : ''}`}
            data-ag-nav-row=""
            role="treeitem"
            aria-level={TREE_LEVEL.section}
            aria-expanded={remotesOpen}
            tabIndex={-1}
            onClick={() => setRemotesOpen((value) => !value)}
          >
            {remotesOpen ? <DownOutlined /> : <RightOutlined />}
            <span>{t('log.remote')}</span>
          </button>
          {remotesOpen
            ? remotesFiltered.map((group) => {
                const remoteTitleId = rowId(`remote-title-${encodeURIComponent(group.remote)}`);
                return (
                  <div key={group.remote} className="ag-remote-group">
                    <div
                      id={remoteTitleId}
                      className={`ag-remote-title${activeRowId === remoteTitleId ? ' is-active' : ''}`}
                      data-ag-nav-row=""
                      role="treeitem"
                      // A remote name is a row (it owns the remote's menus) but not a
                      // foldable node: its branches are always shown once the Remote
                      // section is open.
                      aria-level={TREE_LEVEL.ref}
                      title={t('remotes.manageFor', { name: group.remote })}
                      onContextMenu={(event) => {
                        event.stopPropagation();
                        openMenuForEvent(event, remoteNodeMenu(group.remote));
                      }}
                    >
                      <CloudOutlined />
                      <span>{group.remote}</span>
                    </div>
                    {renderNodes(group.tree, 0, `remote:${group.remote}:`, TREE_LEVEL.remoteRef, remoteLeafFor(group.remote))}
                  </div>
                );
              })
            : null}
          {remotesOpen && remotesFiltered.length === 0 ? (
            <div className="ag-branch-empty">{t('log.noBranches')}</div>
          ) : null}
        </div>

        {branchOptions.showTags ? (
          <div className="ag-branch-section">
            <button
              type="button"
              id={tagsGroupId}
              className={`ag-branch-group${activeRowId === tagsGroupId ? ' is-active' : ''}`}
              data-ag-nav-row=""
              role="treeitem"
              aria-level={TREE_LEVEL.section}
              aria-expanded={tagsOpen}
              tabIndex={-1}
              onClick={() => setTagsOpen((value) => !value)}
            >
              {tagsOpen ? <DownOutlined /> : <RightOutlined />}
              <span>{t('log.tags')}</span>
            </button>
            {tagsOpen
              ? tags.map((tag) => {
                  const refKey = tagRefKey(tag.name);
                  const inScope = selectedRefs.includes(refKey);
                  const nodeId = refRowId(refKey);
                  return (
                    <div
                      key={refKey}
                      id={nodeId}
                      className={`ag-branch-row is-tag${inScope ? ' is-filtered is-scoped' : ''}${
                        activeRowId === nodeId ? ' is-active' : ''
                      }`}
                      data-ag-nav-row=""
                      role="treeitem"
                      aria-level={TREE_LEVEL.ref}
                      aria-selected={inScope}
                      title={t('log.dragToLog')}
                      draggable
                      onDragStart={(event) => onRefDragStart(event, refKey)}
                      onClick={() => handleRowClick(tagRefKey(tag.name), tag.id)}
                      onContextMenu={(event) => {
                        event.stopPropagation();
                        openMenuForEvent(event, tagMenu(tag));
                      }}
                    >
                      <TagOutlined className="ag-branch-icon" />
                      <span className="ag-branch-name">{tag.name}</span>
                    </div>
                  );
                })
              : null}
          </div>
        ) : null}

        {!branchTree && !branchLoading ? <div className="ag-branch-empty">{t('log.noBranches')}</div> : null}
        </div>
      </div>
    </div>
  );
}
