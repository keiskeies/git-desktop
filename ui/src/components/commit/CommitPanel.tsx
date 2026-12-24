import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { App as AntApp, Button, Checkbox, Input, Modal } from 'antd';
import {
  AppstoreOutlined,
  DownOutlined,
  ExportOutlined,
  EyeOutlined,
  HistoryOutlined,
  InboxOutlined,
  MenuFoldOutlined,
  MenuUnfoldOutlined,
  MoreOutlined,
  ReloadOutlined,
  RollbackOutlined,
  SettingOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { ApiError, ChangeDto, CommitOptionsDto, CommitTemplate, ConflictState, EolAssessmentDto, SpaceAdviceDto } from '../../api/types';
import { api, isTauri, shellEvents, toApiError } from '../../api/commands';
import { insertAtCaret, templateAffordance } from '../../lib/commitTemplate';
import { ruleAddress, worktreeAddress } from '../../lib/ignoreAddress';
import { protectedPatternFor } from '../../lib/protectedBranches';
import { useExternalEditor } from '../../lib/openEditor';
import { useExternalDiff, useExternalMerge } from '../../lib/externalRoles';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { useOpsStore } from '../../store/opsStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useUiStore } from '../../store/uiStore';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { offerCredentialLogin, offerCredentialLoginFor } from '../../lib/authOps';
import { offerRecovery, type RecoveryResult } from '../../lib/recoveryOps';
import { offerUndo } from '../../lib/undo';
import { deleteUntrackedConfirmCopy } from '../../lib/deleteUntrackedOps';
import {
  allNodeIds,
  buildChangeSections,
  buildIgnoredSection,
  changeKey,
  collectKeys,
  parseChangeKey,
  type ChangeTreeNode,
} from '../../lib/changeTree';
// Partial-staging index (TASK-dual-counts §2.3): built from the snapshot's own
// `changes` below — never from keys recovered off the rendered tree (the test
// file pins this structurally; §5.6), and this stays the ONE stage-state lane
// (D52③: no second stage/unstage pipeline just for a badge).
import { indexPartialPaths } from '../../lib/changeTreePartial';
import { openMenuForAnchor, openMenuForEvent, item, separator, type MenuEntry } from '../common/ContextMenu';
import { detachItem, threeWayItem } from '../diff/diffMenus';
import { detachMenuState } from '../../lib/diffDetach';
import { stageScope } from '../../lib/stageScope';
import { changesPatchCommands, changesPatchFileName, joinChangesPatch } from '../../lib/changesPatch';
import { pickSavePath, saveTextFile } from '../../lib/patch';
import { effectiveDiff } from '../../lib/settingsScope';
import { HEAD_MESSAGE_DEPTH, RECENT_MESSAGES_LIMIT } from '../../lib/recentMessages';
import { IconButton, StatusBadge } from '../common/Ui';
import { ResizeHandle } from '../common/ResizeHandle';
import { LoadingBar, SkeletonRows } from '../common/Skeleton';
import { DEFAULT_LAYOUT, LAYOUT_BOUNDS, defaultDraft, type CommitDraft } from '../../store/appStore';
import { ChangeTree, initialExpanded } from './ChangeTree';
import { RollbackDialog } from './RollbackDialog';
import { EolGuardDialog, shouldShowEolDialog } from './EolGuardDialog';
import { SpaceGuardDialog, shouldShowSpaceDialog } from './SpaceGuardDialog';
import { BatchScanDialog } from '../conflict/BatchScanDialog';
import {
  acceptSideGuidance,
  acceptSideVerb,
  conflictNodeMenuEntries,
  conflictOperationName,
  confirmAbortOperation,
  confirmRebaseStep,
  continueDialogCopy,
  markResolvedAmbiguousStates,
  markResolvedGuidance,
  runAcceptFileSideResolution,
  runContinueOperation,
  runRebaseStep,
  resolveByRemovalConfirmCopy,
  type ConflictFileSide,
} from '../../lib/conflictOps';
import { CHANGE_BADGE, ROW_HINT_SEPARATOR, badgeClass, copyTextSafe, shortHash } from '../../lib/format';
import { conflictStateHintKey, conflictStateLabelKey } from '../../lib/conflictStates';

const EMPTY_CHANGES: ChangeDto[] = [];

function firstLeafPath(node: ChangeTreeNode): string | null {
  if (!node.isDir) return node.path;
  for (const child of node.children) {
    const path = firstLeafPath(child);
    if (path) return path;
  }
  return null;
}

function uniquePaths(keys: string[], changes: ChangeDto[]): string[] {
  const byKey = new Map(changes.map((change) => [changeKey(change), change]));
  const paths = new Set<string>();
  for (const key of keys) {
    const parsed = parseChangeKey(key);
    const change = byKey.get(key);
    paths.add(change?.path ?? parsed.path);
  }
  return [...paths];
}

/**
 * The engine's module-ownership law (`core/src/adapters/modules.rs`: "the caller
 * assigns files to the longest matching root") restated for the untracked lane:
 * `changeTree.ts`'s `moduleOf` is private and module sections exclude untracked
 * files by construction, so the group-row menu re-derives ownership here.
 * `null` is what the `(root)` sentinel owns: paths no module root claims.
 */
function longestModuleRoot(path: string, roots: string[]): string | null {
  let best: string | null = null;
  for (const root of roots) {
    if (path === root || path.startsWith(`${root}/`)) {
      if (!best || root.length > best.length) best = root;
    }
  }
  return best;
}

/**
 * The untracked changes one module group row owns (DESIGN gap ④, the module
 * arm of the change-row menu). A module row's subtree keys are structurally
 * empty of untracked files -- the unversioned section is flat and never merges
 * into module grouping -- so the scope must come from the snapshot instead of
 * `collectKeys`, and the longest-root rule keeps a child module's files out of
 * its parent row's scope. `nodePath === ''` is the `(root)` sentinel row
 * (`moduleNodes`), owning exactly the paths no module root owns.
 */
function moduleUntrackedChanges(nodePath: string, changes: ChangeDto[], roots: string[]): ChangeDto[] {
  const owner = nodePath === '' ? null : nodePath;
  return changes.filter(
    (change) => change.kind === 'untracked' && longestModuleRoot(change.path, roots) === owner,
  );
}

export function CommitPanel() {
  const { t, i18n } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const groupMode = useAppStore((state) => state.groupMode);
  const setGroupMode = useAppStore((state) => state.setGroupMode);
  const layout = useAppStore((state) => state.layout);
  const setLayout = useAppStore((state) => state.setLayout);
  const selectionMap = useAppStore((state) => state.selection);
  const setSelection = useAppStore((state) => state.setSelection);
  const drafts = useAppStore((state) => state.drafts);
  const setDraft = useAppStore((state) => state.setDraft);
  const applySnapshot = useAppStore((state) => state.applySnapshot);
  const refreshActive = useAppStore((state) => state.refreshActive);
  const openWorktreeDiff = useDiffStore((state) => state.openWorktreeDiff);
  // Staged rows open a HEAD → index diff, not the worktree comparison (2.9.1).
  const openStagedDiff = useDiffStore((state) => state.openStagedDiff);
  const openExternal = useExternalEditor();
  const openDiffTool = useExternalDiff();
  const openMergeTool = useExternalMerge();
  // Behaviour setting 2.13.1: what a double click on a file means.
  const doubleClick = useSettingsStore((state) => state.settings.behavior.doubleClick);
  // 2.13.1 提交签名: the repository-level default the commit panel's `sign: null`
  // tri-state defers to. Read here so the ⚙ menu can say what "follow the
  // settings default" would actually do *right now* — the same reason the hooks
  // pair exists next to `runHooks`.
  const signCommits = useSettingsStore((state) => state.settings.git.signCommits);
  // 5.3 Show Ignored Files: persisted view option, fetched lazily per repository.
  const showIgnored = useAppStore((state) => state.showIgnored);
  const setShowIgnored = useAppStore((state) => state.setShowIgnored);
  const ignoredState = useAppStore((state) => (state.activeRepoId ? state.ignored[state.activeRepoId] : undefined));
  const refreshIgnored = useAppStore((state) => state.refreshIgnored);
  const openDialog = useUiStore((state) => state.openDialog);
  const opBlocked = useOpsStore((state) => (repo?.repoId ? state.states[repo.repoId]?.blocked ?? false : false));
  // Full op state for the Merge-Conflicts node menu (2.12.4): the menu names
  // the operation actually in progress and hides Continue/Abort when there is
  // none (D112), which the `blocked` flag above cannot answer.
  const opState = useOpsStore((state) => (repo?.repoId ? state.states[repo.repoId] ?? null : null));

  const repoId = repo?.repoId ?? '';
  const snapshot = repo?.snapshot ?? null;
  const changes = snapshot?.changes ?? EMPTY_CHANGES;
  // Snapshot changes -> per-path "rows on both stages" facts (TASK-dual-counts
  // §2.3). Keyed on `changes` so a stage/unstage refresh recomputes it; the
  // tree then looks paths up at RENDER time, so collapse/expand and
  // virtualization can never serve a stale marker.
  const partialSides = useMemo(() => indexPartialPaths(changes), [changes]);
  // Protected-branch pre-flight (DESIGN.md 2.10.4): amend rewrites HEAD, so it is
  // guarded by the engine -- the *plain* commit stays available, because appending
  // to a protected branch is legal by design and `canCommit` must not learn
  // otherwise. HEAD's branch comes from the snapshot `applyNotice` keeps fresh and the
  // root from `selectActiveRepo`, the same pair the log pane gates on; the answer
  // resolves through `effectiveGit`, so a repository override is honored as the
  // engine honors it. Detached HEAD guards nothing (the router only refuses a named HEAD).
  const repoRoot = repo?.root ?? null;
  const protectedPattern = useSettingsStore((state) =>
    protectedPatternFor(state.settings, repoRoot, snapshot?.headBranch ?? null),
  );
  const protectedReason = protectedPattern ? t('log.protectedBranchHint') : undefined;

  // Snapshot carries no revision counter, so HEAD plus the status counters is the
  // cheapest signature that moves when the worktree moves (generation increments on
  // every refresh, which would refetch even when nothing changed).
  const worktreeSignature = useMemo(() => {
    if (!snapshot) return null;
    const s = snapshot.status;
    return [
      snapshot.head,
      snapshot.headBranch,
      snapshot.detached,
      s.conflicted,
      s.added,
      s.modified,
      s.deleted,
      s.renamed,
      s.untracked,
    ].join('|');
  }, [snapshot]);
  // `defaultDraft()` rather than an inline literal: `drafts[repoId]` types as a present
  // `CommitDraft` (the project does not enable `noUncheckedIndexedAccess`), so a literal
  // fallback here is never checked against the interface — a field added to `CommitDraft`
  // would arrive as `undefined` instead of its documented default.
  const draft: CommitDraft = drafts[repoId] ?? defaultDraft();
  // The checkbox turns off only what it can still turn on: once amend is already
  // on -- protection configured after the check, or a restored draft -- the user
  // must be able to uncheck it, so only the false→true edge is blocked.
  const amendProtected = Boolean(protectedReason) && !draft.amend;

  const sections = useMemo(() => {
    const built = buildChangeSections(changes, groupMode, snapshot?.moduleRoots ?? []);
    if (!showIgnored) return built;
    // Section-level states the tree cannot express alone: a failure replaces the
    // listing, an empty result says so, and a capped list says the engine dropped
    // more (DESIGN.md 2.11.1: a filtered view must never look like a clean tree).
    // Only a listing read for the current signature may be shown: stale entries
    // would pair old paths with new state.
    const fetched = ignoredState && ignoredState.signature === worktreeSignature ? ignoredState : null;
    const error = fetched?.error ?? null;
    const entries = fetched?.entries ?? [];
    const note = error
      ? t('commit.ignoredError', { reason: t(error, { defaultValue: error }) })
      : fetched?.truncated
        ? t('commit.ignoredTruncated', { max: entries.length })
        : !fetched || fetched.loading
          ? t('commit.ignoredLoading')
          : entries.length === 0
            ? t('commit.ignoredEmpty')
            : undefined;
    built.push(buildIgnoredSection(entries, note));
    return built;
  }, [changes, groupMode, snapshot?.moduleRoots, showIgnored, ignoredState, worktreeSignature, t]);
  const selectedList = selectionMap[repoId] ?? [];
  const selected = useMemo(() => new Set(selectedList), [selectedList]);
  const allKeys = useMemo(() => sections.flatMap((section) => section.keys), [sections]);
  const allIds = useMemo(() => allNodeIds(sections), [sections]);

  const [expanded, setExpanded] = useState<Set<string>>(() => initialExpanded(sections));
  const knownIds = useRef<Set<string>>(new Set(allIds));
  const [rollbackOpen, setRollbackOpen] = useState(false);
  const [rollbackPreset, setRollbackPreset] = useState<string[] | null>(null);
  // Merge-Conflicts node menu (2.12.4) lanes. The scan panel is local state
  // rather than a `DialogRequest` kind on purpose, for the banner's own two
  // reasons: uiStore's single `dialog` slot would evict whichever dialog is
  // open, and the panel hands off *to* the editor (closing itself and opening
  // the editor in one click), which a slot swap could never express.
  const [conflictScanOpen, setConflictScanOpen] = useState(false);
  const [conflictContinueOpen, setConflictContinueOpen] = useState(false);
  const [conflictContinueMessage, setConflictContinueMessage] = useState('');
  const [conflictBusy, setConflictBusy] = useState(false);
  const [recentMessages, setRecentMessages] = useState<string[]>([]);
  /**
   * The engine's answer for `commit.template`, `null` while unloaded. Kept as the
   * full four-state answer rather than a `text | null` because the refusals carry
   * the copy the ✎ tooltip needs — collapsing them here is how a broken template
   * becomes a silent no-op (2.13.1).
   */
  const [commitTemplate, setCommitTemplate] = useState<CommitTemplate | null>(null);
  /**
   * Caret position to restore once the spliced message has been committed to the DOM.
   * A controlled `value` reset moves the caret to the end, so without this an insert
   * at the caret would leave the cursor in the wrong place and the next keystroke
   * would land at the end of the message.
   */
  const pendingCaretRef = useRef<number | null>(null);
  const [committing, setCommitting] = useState(false);
  /**
   * The pending 「CRLF 警告」 (2.10.4). Kept as data rather than a boolean because the
   * dialog must render the verdict the engine produced for the exact scope being
   * committed, and because the commit it interrupts has to survive the dialog —
   * including which button the user originally pressed, so 「提交并推送」 cannot quietly
   * become a plain commit after a fix.
   */
  const [eolGuard, setEolGuard] = useState<{
    assessment: EolAssessmentDto;
    paths: string[];
    push: boolean;
    stagedOnly: string[];
  } | null>(null);
  /**
   * The pending 「磁盘空间预检」 (DESIGN.md 2.7, D119). Held as data exactly like
   * `eolGuard` above: the interrupted commit — including which button was originally
   * pressed, so 「提交并推送」 cannot quietly become a plain commit behind a disk
   * warning — must survive the dialog, and the figures must describe the exact path
   * scope the commit will carry, not whatever is checked when the user answers.
   */
  const [spaceGuard, setSpaceGuard] = useState<{
    advice: SpaceAdviceDto;
    paths: string[];
    push: boolean;
    stagedOnly: string[];
  } | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  /**
   * Ask the engine what `commit.template` says for one repository. One function for
   * both entry points (tab switch and the toolbar refresh) so the ✎ can never be
   * populated by one path and left stale by the other — the D52③ "second entry point,
   * same code path" rule, applied to a read.
   */
  const loadCommitTemplate = (id: string) => {
    if (!id) {
      setCommitTemplate(null);
      return;
    }
    void api
      .dispatch({ type: 'commitTemplate', repoId: id })
      .then(setCommitTemplate)
      // A config the engine could not read at all (no git executable, an unreadable
      // include) is not this control's diagnosis to make: hide the affordance rather
      // than refuse with a reason the engine never gave.
      .catch(() => setCommitTemplate(null));
  };

  useEffect(() => {
    // A pending warning belongs to the repository it was asked about. The panel
    // survives a tab switch, so without this the dialog could commit the tab the
    // user switched to using a verdict the previous tab produced.
    setEolGuard(null);
  }, [repoId]);

  useEffect(() => {
    if (!repoId) return;
    setExpanded(initialExpanded(sections));
    setRollbackOpen(false);
    setRecentMessages([]);
    // Clear before fetching: the fetch is asynchronous, and leaving the previous
    // repository's answer in state would offer its template under this repository's
    // message box for as long as the request takes.
    setCommitTemplate(null);
    loadCommitTemplate(repoId);
    void api
      .repoRecentMessages(repoId, RECENT_MESSAGES_LIMIT)
      .then((result) => setRecentMessages(result.messages))
      .catch(() => setRecentMessages([]));
    // Re-initialise per repository; sections intentionally read once here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [repoId]);

  useEffect(() => {
    // Restore the caret a template insert asked for. This must run after the new
    // `value` reaches the DOM — setting the selection from the click handler is undone
    // by React's controlled-value write, which drops the caret at the end.
    const caret = pendingCaretRef.current;
    if (caret === null) return;
    pendingCaretRef.current = null;
    const field = textareaRef.current;
    if (field) field.setSelectionRange(caret, caret);
  }, [draft.message]);

  useEffect(() => {
    const known = knownIds.current;
    const added = allIds.filter((id) => !known.has(id));
    knownIds.current = new Set(allIds);
    if (added.length > 0) {
      setExpanded((previous) => new Set([...previous, ...added]));
    }
  }, [allIds]);

  useEffect(() => {
    const valid = new Set(changes.map(changeKey));
    const filtered = selectedList.filter((key) => valid.has(key));
    if (filtered.length !== selectedList.length || filtered.some((key, index) => key !== selectedList[index])) {
      setSelection(repoId, filtered);
    }
  }, [changes, repoId, selectedList, setSelection]);

  // Read on demand only: while the option is off the engine is never asked. The
  // store caches by signature, so this issues at most one request per worktree
  // state, and a failure stays on screen until the worktree moves or the user
  // toggles the option again -- never a silent retry loop.
  useEffect(() => {
    if (!repoId || !showIgnored || !worktreeSignature) return;
    if (ignoredState?.loading || ignoredState?.signature === worktreeSignature) return;
    void refreshIgnored(repoId, worktreeSignature);
  }, [repoId, showIgnored, worktreeSignature, ignoredState, refreshIgnored]);

  const toggleExpanded = useCallback((id: string) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const selectKeys = useCallback(
    (keys: string[], select: boolean) => {
      setSelection(
        repoId,
        select ? [...new Set([...selectedList, ...keys])] : selectedList.filter((key) => !keys.includes(key)),
      );
    },
    [repoId, selectedList, setSelection],
  );

  const selectedChanges = useMemo(() => changes.filter((change) => selected.has(changeKey(change))), [changes, selected]);
  const selectedPaths = useMemo(() => uniquePaths([...selected], changes), [selected, changes]);
  // D1: paths whose ticked row is the STAGED row and whose unstaged sibling is NOT
  // ticked. Those paths must be committed from the index as-is and never re-staged
  // from the working tree, or an `MM a.txt` commit would fold the unstaged half in
  // (and erase it from status). Any path with its unstaged row ticked keeps the
  // legacy "stage then commit" behaviour.
  const stagedOnlyPaths = useMemo(() => {
    const unstaged = new Set(
      selectedChanges.filter((change) => change.stage === 'unstaged').map((change) => change.path),
    );
    return selectedChanges
      .filter((change) => change.stage === 'staged' && !unstaged.has(change.path))
      .map((change) => change.path);
  }, [selectedChanges]);
  const hasSelection = selectedChanges.length > 0;
  const selectedConflict = selectedChanges.some((change) => change.kind === 'conflict');
  const messageEmpty = draft.message.trim().length === 0;
  const amendAllowsEmpty = draft.amend && draft.amendOptions.keepMessage;
  const canCommit =
    hasSelection && !selectedConflict && (!messageEmpty || amendAllowsEmpty) && !committing && !opBlocked;

  const changeCount = changes.length;
  // The engine refuses a stash while merge/rebase/cherry-pick/revert is paused
  // (`ensure_no_stash_blocking`), so the affordance is disabled with that reason
  // rather than offering an action that can only be declined (2.10.3).
  const stashDisabled = changeCount === 0 || opBlocked;
  const stashHint = changeCount === 0 ? t('commit.stashDisabled') : t('stash.in_progress');
  // Whole-changeset 「导出补丁」(DESIGN.md 2.14.3 创建「从提交/工作区变更生成
  // `.patch`」): ONE entry exporting the staged half AND the unstaged half as
  // one file. All judgement lives in lib/changesPatch.ts (payload shape, join,
  // name); this block is only the gate and the save ceremony. The effective
  // whitespace of *this* repository (2.13.1 作用域) rides along on both
  // dispatches, exactly as DiffArea's per-file patch calls do (DiffArea.tsx:1146),
  // so the exported hunks match what the user sees.
  const patchWhitespace = useSettingsStore((state) => effectiveDiff(state.settings, repoRoot).whitespace);
  // Honest gate, same posture as stashDisabled above: the entry needs a repo
  // (commands are addressed by id), a snapshot (without one the change rows are
  // unknowable — the panel is mid-refresh), and at least one row patch text can
  // carry. Untracked-only is disabled-on-purpose, not a false negative: the
  // engine's own wire type says untracked and conflict states "cannot be
  // produced by patch text" (PatchChangeKindDto doc, api/bindings.ts), so an
  // untracked-only tree would open a dialog that can only answer empty. The
  // engine's empty answer (case 'empty') stays the final arbiter either way.
  const exportPatchDisabled =
    repoId === '' || snapshot === null || !changes.some((change) => change.kind !== 'untracked');
  const runExportPatch = () => {
    void (async () => {
      try {
        const [stagedCommand, worktreeCommand] = changesPatchCommands(repoId, patchWhitespace);
        // Sequential on purpose: Promise.all would reject the whole batch at
        // the first failed half, and a half that already answered would be
        // thrown away while the other rejection still reports — one failure
        // double-reported. Awaited in order, at most one error ever surfaces.
        const staged = await api.dispatch(stagedCommand);
        const worktree = await api.dispatch(worktreeCommand);
        const document = joinChangesPatch(staged.text, worktree.text);
        if (document.case === 'empty') {
          // Reachable despite the gate (e.g. only conflict rows): say "nothing
          // to export" instead of writing a 0-byte file (the StashPane.tsx:148
          // posture the combiner's docblock pins).
          message.info(t('diff.patchEmpty'));
          return;
        }
        const name = changesPatchFileName(repo ?? null);
        let path: string | null = null;
        if (isTauri()) {
          path = await pickSavePath(name);
          // Cancel means "do nothing" — no toast, same rule as StashPane's
          // export; the download fallback in saveTextFile is for non-shell runs.
          if (!path) return;
        }
        const outcome = await saveTextFile(path, document.text, name);
        if (outcome === 'saved') {
          message.success(t('patch.saved'));
        } else if (outcome === 'downloaded') {
          message.info(t('patch.savedFallback'));
        } else {
          message.error(t('patch.saveFailed'));
        }
      } catch (failure) {
        const key = messageKeyOf(failure);
        message.error(t(key, { defaultValue: key }));
      }
    })();
  };
  const conflicts = useMemo(() => changes.filter((change) => change.kind === 'conflict'), [changes]);

  /**
   * Open the stash dialog for a scope. `paths` is the file scope the entry point
   * means; the row menu passes its own effective selection because a right-click
   * on an unselected row changes the selection asynchronously — reading
   * `selectedPaths` back here would hand the dialog the *previous* selection
   * (DESIGN.md 2.14.1 进阶).
   */
  const openStash = (scope: 'all' | 'selected' = 'all', paths: string[] = []) =>
    openDialog({ kind: 'stash', scope, paths: scope === 'selected' ? paths : [] });

  const refresh = () => {
    void refreshActive();
    if (repoId)
      void api
        .repoRecentMessages(repoId, RECENT_MESSAGES_LIMIT)
        .then((result) => setRecentMessages(result.messages))
        .catch(() => undefined);
    // A template is repository config, so the repository's refresh button re-reads it
    // too: editing the file, or trusting the repository, has to be enough to light up
    // ✎ without hunting for a reload.
    loadCommitTemplate(repoId);
  };

  const preview = () => {
    const first = selectedList[0];
    if (!first || !repoId) return;
    const parsed = parseChangeKey(first);
    if (parsed.stage === 'staged') {
      openStagedDiff(repoId, parsed.path);
    } else {
      openWorktreeDiff(repoId, parsed.path);
    }
  };

  const openRollback = (preset?: string[]) => {
    setRollbackPreset(preset ?? (selectedList.length > 0 ? selectedList : null));
    setRollbackOpen(true);
  };

  const applySnapshotResult = (next: Awaited<ReturnType<typeof api.repoStage>>) => {
    applySnapshot(next);
    setSelection(repoId, []);
  };

  const toggleStage = async (keys: string[], stage: boolean) => {
    if (!repoId) return;
    const paths = uniquePaths(keys, changes);
    if (paths.length === 0) return;
    try {
      const next = await api.repoStage(repoId, paths, stage);
      applySnapshotResult(next);
    } catch (error) {
      const apiError = toApiError(error);
      message.error(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
    }
  };

  const ignorePaths = async (paths: string[], target: 'gitignore' | 'exclude') => {
    if (!repoId) return;
    try {
      const result = await api.repoIgnore(repoId, paths, target);
      message.success(`${t('context.addToGitignore')}: ${result.written}`);
      const next = await api.repoRefresh(repoId);
      applySnapshot(next);
    } catch (error) {
      const apiError = toApiError(error);
      message.error(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
    }
  };

  const deleteUntracked = (paths: string[]) => {
    if (!repoId) return;
    modal.confirm({
      // One builder for both the single-row and the batch shape (the old dialog
      // named `paths[0]` over any selection); the disk write stays here.
      ...deleteUntrackedConfirmCopy(t, { paths }),
      onOk: async () => {
        try {
          await api.repoDeleteUntracked(repoId, paths);
          const next = await api.repoRefresh(repoId);
          applySnapshot(next);
          setSelection(repoId, []);
        } catch (error) {
          const apiError = toApiError(error);
          message.error(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
        }
      },
    });
  };

  const reveal = (path: string) => {
    if (!repoId) return;
    void api.repoReveal(repoId, path).catch(() => message.error(t('diff.revealFailed')));
  };

  const absolutePath = (path: string) => `${(repo?.root ?? '').replace(/[\\/]+$/, '')}/${path}`;

  const openConflictEditor = (path: string) => openDialog({ kind: 'conflict', path });

  const markResolved = async (paths: string[]) => {
    if (!repoId || paths.length === 0) return;
    try {
      const next = await api.dispatch({ type: 'markResolved', repoId, paths });
      applySnapshot(next);
      await refreshRepoState(repoId);
    } catch (error) {
      const apiError = toApiError(error);
      message.error(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
    }
  };

  // Resolving by removal is the one conflict action whose result is a deleted file, so
  // it confirms first. The dialog copy is conflictOps's `resolveByRemovalConfirmCopy` —
  // same layering as `resolveWithSide` below, whose copy that module also owns: the
  // naming of the files being deleted belongs with the other conflict confirmations, and
  // this is the one conflict action whose result cannot be checked by reopening the file.
  const resolveByRemoval = (paths: string[]) => {
    if (!repoId || paths.length === 0) return;
    modal.confirm({
      ...resolveByRemovalConfirmCopy(t, paths),
      onOk: async () => {
        try {
          const next = await api.dispatch({ type: 'resolveByRemoval', repoId, paths });
          applySnapshot(next);
          await refreshRepoState(repoId);
        } catch (error) {
          const apiError = toApiError(error);
          message.error(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
        }
      },
    });
  };

  // 2.10.5 「文件级按钮需确认」: the whole-file Accepts discard the other side
  // for every conflicted block, so they confirm first — the runner in
  // conflictOps.ts owns the dialog copy, the engine-count gate and the write
  // lane (this surface only supplies host + modal, banner parity). The row's
  // engine state rides along so the runner gates the verb class itself: for a
  // side that IS a deletion the runner confirms a removal instead of a
  // content loss, and for a side the index does not have it refuses with the
  // state guidance instead of asking a question the write cannot honour.
  const resolveWithSide = (path: string, side: ConflictFileSide, state?: ConflictState) => {
    if (!repoId) return;
    void runAcceptFileSideResolution(conflictOpsHost, { repoId, path, side, state }, (options) => modal.confirm(options));
  };

  const buildFileContextMenu = (node: ChangeTreeNode, event: React.MouseEvent): MenuEntry[] => {
    const key = node.key ?? '';
    const isSelectedRow = selected.has(key);
    const effectiveKeys = isSelectedRow && selectedList.length > 0 ? selectedList : [key];
    if (!isSelectedRow) setSelection(repoId, [key]);
    const batch = effectiveKeys.length > 1;
    const rows = changes.filter((change) => effectiveKeys.includes(changeKey(change)));
    const paths = uniquePaths(effectiveKeys, changes);
    const stages = new Set(rows.map((change) => change.stage));
    const kinds = new Set(rows.map((change) => change.kind));
    const untrackedOnly = kinds.size === 1 && kinds.has('untracked');
    const conflicts = rows.some((change) => change.kind === 'conflict');
    // The engine refuses the whole batch when one named path is not removable, so the
    // menu names only the rows it can actually resolve rather than the whole selection:
    // a user who multi-selects an edited file plus a delete/modify conflict means the
    // conflict, and the confirmation prints the true count.
    const removalPaths = Array.from(
      new Set(
        rows
          .filter((change) => change.kind === 'conflict' && change.removalAllowed)
          .map((change) => change.path),
      ),
    );
    // The `mark-resolved` gate below reads the same rows the menu was rendered from
    // (the posture `removalPaths` documents above): the ambiguous set is a property
    // of the rows about to act, derived once in lib/conflictOps.ts.
    const ambiguousMarkResolved = markResolvedAmbiguousStates(rows);

    const entries: MenuEntry[] = [
      item({
        id: 'show-diff',
        label: t('context.showDiff'),
        shortcut: 'Ctrl+D',
        // Route by the row's own section (same read as the stage/unstage item
        // below): a staged row shows index content, so its diff tab must be the
        // HEAD → index comparison even when the selection spills into other rows.
        onSelect: () =>
          repoId && (node.section === 'staged' ? openStagedDiff(repoId, node.path) : openWorktreeDiff(repoId, node.path)),
      }),
    ];

    if (!batch) {
      if (node.section === 'staged') {
        entries.push(
          item({ id: 'unstage', label: t('context.unstage'), shortcut: 'Ctrl+Alt+A', onSelect: () => void toggleStage([key], false) }),
        );
      } else if (!untrackedOnly) {
        entries.push(
          item({ id: 'stage', label: t('context.stage'), shortcut: 'Ctrl+Alt+A', onSelect: () => void toggleStage([key], true) }),
        );
      }
      if (untrackedOnly) {
        entries.push(
          item({ id: 'add-vcs', label: t('context.addToVcs'), onSelect: () => void toggleStage([key], true) }),
        );
      }
    } else if (stages.size === 1) {
      const onlyUnstaged = stages.has('unstaged');
      entries.push(
        item({
          id: onlyUnstaged ? 'stage-selected' : 'unstage-selected',
          label: onlyUnstaged ? t('context.stageSelected') : t('context.unstageSelected'),
          onSelect: () => void toggleStage(effectiveKeys, onlyUnstaged),
        }),
      );
    } else {
      entries.push(
        item({ id: 'stage-selected', label: t('context.stageSelected'), onSelect: () => void toggleStage(effectiveKeys.filter((k) => parseChangeKey(k).stage === 'unstaged'), true) }),
        item({ id: 'unstage-selected', label: t('context.unstageSelected'), onSelect: () => void toggleStage(effectiveKeys.filter((k) => parseChangeKey(k).stage === 'staged'), false) }),
      );
    }

    // 2.11.2 「3-way 暂存」 sits with the staging block it refines: same target
    // (the index), finer grain. Every row here is a worktree or staged change by
    // construction — ignored paths get their own menu and directories another —
    // so `stageScope('worktree')` is what the menu's target always is; the scope
    // is passed rather than hardcoded true so the row cannot outlive the axis it
    // is gated on (lib/stageScope.ts).
    entries.push(
      threeWayItem({
        translate: t,
        scope: stageScope('worktree'),
        // Two of the three things this menu can be opened on kill the dialog for
        // a reason the Diff tabs never see: an unresolved conflict means the
        // versions are not settled (the engine says so itself), and the editor
        // edits one file's index entry at a time.
        blockedReason: conflicts
          ? t('staging.threeway.unmerged')
          : batch
            ? t('context.compareThreeWaySingleOnly')
            : undefined,
        onOpen: () => openDialog({ kind: 'threeWayStage', path: node.path }),
      }),
    );

    entries.push(
      item({
        id: 'rollback',
        label: batch ? t('context.rollbackSelected', { count: paths.length }) : t('context.rollback'),
        danger: false,
        onSelect: () => openRollback(effectiveKeys),
      }),
      // 2.14.1 创建: the file-level stash entry point. The scope is fixed to the
      // clicked rows here — the dialog still shows the radio so the user can
      // widen it, but it starts where the click said they meant.
      item({
        id: 'stash-selected',
        label: t('stash.create'),
        disabled: stashDisabled,
        hint: stashHint,
        onSelect: () => openStash('selected', paths),
      }),
    );

    if (untrackedOnly) {
      entries.push(
        item({ id: 'ignore', label: t('context.addToGitignore'), onSelect: () => void ignorePaths(paths, 'gitignore') }),
        item({ id: 'exclude', label: t('context.addToExclude'), onSelect: () => void ignorePaths(paths, 'exclude') }),
      );
    }

    if (conflicts) {
      // A side button may only offer a verb the engine can actually perform on
      // this row's state: `acceptSideVerb` classifies it, and a row whose
      // state this snapshot never named keeps the ungated flow (the runner's
      // `sideMissing` guard stays the backstop there). A removal-class row
      // points at the entry that performs it instead of silently rewriting
      // the click into a different action — the hint names the real verb.
      const sideEntryHint = (side: ConflictFileSide): string | undefined => {
        if (batch) return t('context.resolveSingleOnly');
        const state = node.conflictState;
        if (state === undefined) return undefined;
        const verb = acceptSideVerb(state, side);
        if (verb === 'removal') return t('context.resolveByRemoval');
        return verb === 'none' ? acceptSideGuidance(t, state) : undefined;
      };
      const sideDisabled = (side: ConflictFileSide): boolean => {
        if (batch) return true;
        const state = node.conflictState;
        return state !== undefined && acceptSideVerb(state, side) !== 'content';
      };
      entries.push(
        separator(),
        item({
          id: 'resolve-conflict',
          label: t('context.resolveConflict'),
          disabled: batch,
          hint: batch ? t('context.resolveSingleOnly') : undefined,
          onSelect: () => openConflictEditor(node.path),
        }),
        // Gated like its removal counterpart, because on a DU/UD row this entry is
        // not a refusal waiting to happen — it is a silent keep-direction. The
        // engine's `git add -A` lane SUCCEEDS on both delete-versus-edit states and
        // stages the surviving version (`.tmp/rmlane-1212/out4.log`, cited on
        // lib/conflictOps.ts `markResolvedAmbiguousStates`), so a click here settles
        // the path by quietly deciding whether the file keeps our version or theirs.
        // That is the one outcome this app never picks for the user (the side rows
        // and `resolveByRemoval` each confirm their own direction), so the row goes
        // 置灰并显示原因 (2.9.3) and the hint names the entries that DO pick a side.
        item({
          id: 'mark-resolved',
          label: t('context.markResolved'),
          disabled: ambiguousMarkResolved.length > 0,
          hint: ambiguousMarkResolved.length > 0 ? markResolvedGuidance(t, ambiguousMarkResolved) : undefined,
          onSelect: () => void markResolved(paths),
        }),
        // The counterpart of `mark-resolved`: same index-level action, opposite answer
        // about the file. It is the only conflict entry that deletes, hence `danger`
        // and the confirmation in `resolveByRemoval`. Kept visible when it cannot run
        // (2.9.3 置灰并显示原因) because a user hunting for "keep the deletion" needs
        // to learn the selection is the wrong conflict shape, not wonder where the
        // entry went.
        item({
          id: 'resolve-by-removal',
          label: t('context.resolveByRemoval'),
          danger: true,
          disabled: removalPaths.length === 0,
          hint: removalPaths.length === 0 ? t('context.resolveByRemovalNoDelete') : undefined,
          onSelect: () => resolveByRemoval(removalPaths),
        }),
        item({
          id: 'resolve-ours',
          label: t('context.resolveWithOurs'),
          disabled: sideDisabled('ours'),
          hint: sideEntryHint('ours'),
          onSelect: () => resolveWithSide(node.path, 'ours', node.conflictState),
        }),
        item({
          id: 'resolve-theirs',
          label: t('context.resolveWithTheirs'),
          disabled: sideDisabled('theirs'),
          hint: sideEntryHint('theirs'),
          onSelect: () => resolveWithSide(node.path, 'theirs', node.conflictState),
        }),
        // 2.14.4: the merge tool takes the three index stages plus the working
        // file — one file's scenario, so the batch hint is the same one the
        // other single-file resolutions use.
        item({
          id: 'merge-tool',
          label: t('context.openMergeTool'),
          disabled: batch,
          hint: batch ? t('context.resolveSingleOnly') : undefined,
          onSelect: () => repoId && openMergeTool(repoId, node.path),
        }),
      );
    }

    // Gap ④: does this row *name* an ignore file? `null` (the answer for every
    // other path, and for a directory) means no row is added — the capability is
    // absent because there is nothing to edit, which is a different fact from
    // "disabled for this selection". The exclude file never reaches here (the
    // session filters `.git` out of the listing), so the root and the scoped
    // spellings are the live cases; both are the engine's own address forms, so
    // what the menu opens is what the engine can parse.
    const ignoreAddressOfRow = node.isDir ? null : worktreeAddress(node.path);

    entries.push(
      separator(),
      item({
        id: 'copy-path',
        label: batch ? t('context.copyPaths') : t('context.copyPath'),
        onSelect: () => void copyTextSafe(paths.map(absolutePath).join('\n')),
      }),
      item({
        id: 'copy-rel',
        label: t('context.copyRelativePath'),
        onSelect: () => void copyTextSafe(paths.join('\n')),
      }),
      item({ id: 'reveal', label: t('context.reveal'), onSelect: () => reveal(node.path) }),
      // 2.14.4: shown for every file the worktree has. A deletion has no file to
      // open, so the row would only produce an error.
      item({
        id: 'editor',
        label: t('context.openEditor'),
        disabled: node.kind === 'deleted',
        onSelect: () => repoId && openExternal(repoId, node.path),
      }),
      // 2.14.4 external diff: the same worktree-vs-HEAD content the built-in
      // pane shows. A deletion has no worktree file, so the scenario would
      // stage an empty local side; the row stays out for that kind.
      item({
        id: 'diff-tool',
        label: t('context.openDiffTool'),
        disabled: node.kind === 'deleted',
        onSelect: () => repoId && openDiffTool(repoId, node.path),
      }),
      item({
        id: 'history',
        label: t('context.fileHistory'),
        onSelect: () => openDialog({ kind: 'fileHistory', path: node.path }),
      }),
      // Same label as the ignored-row entry: the dialog title names the file it
      // opened, so the menu does not have to. It sits with the things one does *to*
      // a file rather than beside the append rows above, because it changes the
      // rules instead of adding one — and a `.gitignore` row is usually here
      // precisely because the user wants to keep or drop a rule it holds.
      ...(ignoreAddressOfRow
        ? [
            item({
              id: 'edit-ignore',
              label: t('context.editIgnoreFile'),
              onSelect: () => openDialog({ kind: 'ignoreFile', address: ignoreAddressOfRow, originPath: null }),
            }),
          ]
        : []),
      separator(),
      item({
        id: 'delete-untracked',
        label: t('context.deleteUntracked'),
        danger: true,
        disabled: !(kinds.size === 1 && kinds.has('untracked')),
        onSelect: () => deleteUntracked(paths),
      }),
    );
    void event;
    return entries;
  };

  const onRowContextMenu = (event: React.MouseEvent, node: ChangeTreeNode) => {
    if (node.section === 'ignored') {
      // Stage / unstage / rollback / delete would all be refused by git: the path is
      // hidden by a rule, so the menu must not pretend it is a change.
      //
      // Gap ④: the file that holds the rule is the actionable thing here, and the
      // provenance the engine reports decides whether it can be opened at all.
      // `ruleAddress` answers null for the global `core.excludesFile` — a rule from
      // there is genuinely outside this editor's reach, so the row is absent rather
      // than disabled-with-an-explanation: there is no in-app way to satisfy it.
      // Directory rows count too: a collapsed directory is hidden by one rule as
      // much as a single file is, and fixing that rule is the point.
      const ignoreAddress = ruleAddress(node.ignore?.file);
      openMenuForEvent(event, [
        item({ id: 'copy-path', label: t('context.copyPath'), onSelect: () => void copyTextSafe(absolutePath(node.path)) }),
        item({ id: 'copy-rel', label: t('context.copyRelativePath'), onSelect: () => void copyTextSafe(node.path) }),
        item({ id: 'reveal', label: t('context.reveal'), onSelect: () => reveal(node.path) }),
        item({
          id: 'editor',
          label: t('context.openEditor'),
          disabled: node.directory === true,
          hint: node.directory === true ? t('commit.ignoredDirectoryHint') : undefined,
          onSelect: () => repoId && openExternal(repoId, node.path),
        }),
        ...(ignoreAddress
          ? [
              item({
                id: 'edit-ignore',
                label: t('context.editIgnoreFile'),
                onSelect: () => openDialog({ kind: 'ignoreFile', address: ignoreAddress, originPath: node.path }),
              }),
            ]
          : []),
      ]);
      return;
    }
    if (node.isDir) {
      const keys = collectKeys(node);
      const stagedKeys = keys.filter((key) => parseChangeKey(key).stage === 'staged');
      const unstagedKeys = keys.filter((key) => parseChangeKey(key).stage === 'unstaged');
      const untrackedPaths = uniquePaths(
        keys.filter((key) => changes.some((change) => changeKey(change) === key && change.kind === 'untracked')),
        changes,
      );
      // Gap ④: a module row's own untracked scope. `collectKeys` above is
      // structurally empty of untracked files for it (the unversioned section
      // is flat — changeTree.ts), so the scope comes from the snapshot. The
      // row is identified by reference identity against the section roots:
      // `moduleNodes` rebuilds nested folders with trie-relative paths, so a
      // nested folder could share a string with another module's root and a
      // path comparison would misfire where this cannot.
      const moduleRow =
        groupMode === 'module' && sections.some((section) => section.nodes.some((top) => top === node));
      const moduleChanges = moduleRow
        ? moduleUntrackedChanges(node.path, changes, snapshot?.moduleRoots ?? [])
        : [];
      const moduleKeys = moduleChanges.map(changeKey);
      const modulePaths = uniquePaths(moduleKeys, changes);
      openMenuForEvent(event, [
        item({
          id: 'stage-dir',
          label: t('context.stage'),
          disabled: unstagedKeys.length === 0,
          onSelect: () => void toggleStage(unstagedKeys, true),
        }),
        item({
          id: 'unstage-dir',
          label: t('context.unstage'),
          disabled: stagedKeys.length === 0,
          onSelect: () => void toggleStage(stagedKeys, false),
        }),
        separator(),
        item({
          id: 'show-diff',
          label: t('context.showDiff'),
          onSelect: () => {
            const first = firstLeafPath(node);
            if (!first || !repoId) return;
            // `keys[0]` walks the same depth-first child order as firstLeafPath,
            // so it is that leaf's own change key — its stage picks the scope and
            // the path stays whatever the leaf reports (never assume the section).
            const leaf = keys.length > 0 ? parseChangeKey(keys[0]) : null;
            if (leaf?.stage === 'staged') {
              openStagedDiff(repoId, first);
            } else {
              openWorktreeDiff(repoId, first);
            }
          },
        }),
        item({
          id: 'rollback-dir',
          label: t('context.rollback'),
          onSelect: () => openRollback(keys),
        }),
        ...(modulePaths.length > 0
          ? [
              // Gap ④: exactly the untracked capabilities the file rows offer
              // (`add-vcs` + the ignore/exclude pair, same `toggleStage` and
              // `ignorePaths` lanes — D52③ one-action-one-path), computed over
              // the module's own scope. Absence of untracked files is state,
              // not a missing capability, so this hides on the same condition
              // the directory arm's `ignore-dir` block already uses.
              separator(),
              item({
                id: 'add-vcs-module',
                label: t('context.addToVcs'),
                onSelect: () => void toggleStage(moduleKeys, true),
              }),
              item({
                id: 'ignore-module',
                label: t('context.addToGitignore'),
                onSelect: () => void ignorePaths(modulePaths, 'gitignore'),
              }),
              item({
                id: 'exclude-module',
                label: t('context.addToExclude'),
                onSelect: () => void ignorePaths(modulePaths, 'exclude'),
              }),
            ]
          : []),
        ...(untrackedPaths.length > 0
          ? [
              separator(),
              item({
                id: 'ignore-dir',
                label: t('context.addToGitignore'),
                onSelect: () => void ignorePaths(untrackedPaths, 'gitignore'),
              }),
            ]
          : []),
        separator(),
        item({ id: 'copy-dir', label: t('context.copyPath'), onSelect: () => void copyTextSafe(absolutePath(node.path)) }),
        item({ id: 'reveal-dir', label: t('context.reveal'), onSelect: () => reveal(node.path) }),
        item({
          id: 'expand-below',
          label: t('commit.expandAll'),
          onSelect: () =>
            setExpanded((previous) => {
              const next = new Set(previous);
              const walk = (entry: ChangeTreeNode) => {
                if (entry.isDir) {
                  next.add(entry.id);
                  entry.children.forEach(walk);
                }
              };
              walk(node);
              return next;
            }),
        }),
      ]);
      return;
    }
    openMenuForEvent(event, buildFileContextMenu(node, event));
  };

  const backgroundMenu = (event: React.MouseEvent) => {
    openMenuForEvent(event, [
      item({ id: 'refresh', label: t('commit.refresh'), shortcut: 'F5', onSelect: refresh }),
      item({ id: 'expand', label: t('commit.expandAll'), onSelect: () => setExpanded(new Set(allIds)) }),
      item({ id: 'collapse', label: t('commit.collapseAll'), onSelect: () => setExpanded(new Set()) }),
      separator(),
      item({
        id: 'group-dir',
        label: `${t('commit.directory')}`,
        checked: groupMode === 'directory',
        onSelect: () => setGroupMode('directory'),
      }),
      item({
        id: 'group-module',
        label: `${t('commit.module')}`,
        checked: groupMode === 'module',
        onSelect: () => setGroupMode('module'),
      }),
      item({
        id: 'show-ignored',
        label: t('commit.showIgnored'),
        checked: showIgnored,
        onSelect: () => setShowIgnored(!showIgnored),
      }),
      separator(),
      item({
        id: 'stash-all',
        label: t('stash.create'),
        disabled: stashDisabled,
        hint: stashHint,
        onSelect: () => openStash(),
      }),
      item({
        id: 'export-patch',
        label: t('commit.exportPatch'),
        disabled: exportPatchDisabled,
        hint: t('commit.exportPatchDisabled'),
        onSelect: () => runExportPatch(),
      }),
      item({ id: 'rollback-all', label: t('commit.rollback'), danger: true, disabled: !hasSelection && changeCount === 0, onSelect: () => openRollback(allKeys) }),
    ]);
  };

  // Merge-Conflicts node menu (2.12.4). The entry table and every dispatch lane
  // live in lib/conflictOps.ts, shared with the operation banner — this call
  // site only supplies the surface (stores, toasts, the two local dialogs).
  const conflictOpsHost = { t, message, setBusy: setConflictBusy };
  const conflictsGroupMenu = (event: React.MouseEvent) => {
    openMenuForEvent(
      event,
      conflictNodeMenuEntries(t, {
        state: opState,
        unresolved: conflicts.length,
        openScan: () => setConflictScanOpen(true),
        runRebaseContinue: () => void runRebaseStep(conflictOpsHost, repoId, 'rebaseContinue'),
        openContinueDialog: () => setConflictContinueOpen(true),
        runRebaseAbort: () =>
          confirmRebaseStep(
            conflictOpsHost,
            repoId,
            'rebaseAbort',
            opState?.rebasePause,
            (options) => modal.confirm(options),
            changes,
          ),
        // Bound through an arrow: AntD's instance methods may close over the
        // modal context, so the runner must receive a plain function.
        confirmAbort: () =>
          confirmAbortOperation(conflictOpsHost, repoId, conflictOperationName(t, opState), (options) => modal.confirm(options)),
      }),
    );
  };
  const conflictContinueCopy = continueDialogCopy(t, conflictOperationName(t, opState));
  const runConflictContinue = () =>
    void runContinueOperation(
      conflictOpsHost,
      { setOpen: setConflictContinueOpen, setMessage: setConflictContinueMessage },
      repoId,
      conflictContinueMessage,
    );

  const viewOptionsMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, [
      item({ id: 'group-dir', label: t('commit.directory'), shortcut: 'Ctrl+P', checked: groupMode === 'directory', onSelect: () => setGroupMode('directory') }),
      item({ id: 'group-module', label: t('commit.module'), shortcut: 'Ctrl+M', checked: groupMode === 'module', onSelect: () => setGroupMode('module') }),
      separator(),
      item({ id: 'show-ignored', label: `${t('commit.show')} → ${t('commit.showIgnored')}`, checked: showIgnored, onSelect: () => setShowIgnored(!showIgnored) }),
      separator(),
      item({ id: 'expand', label: t('commit.expandAll'), onSelect: () => setExpanded(new Set(allIds)) }),
      item({ id: 'collapse', label: t('commit.collapseAll'), onSelect: () => setExpanded(new Set()) }),
    ]);
  };

  const amendMenu = (anchor: HTMLElement) => {
    const options = draft.amendOptions;
    openMenuForAnchor(anchor, [
      item({
        id: 'keep-message',
        label: t('commit.keepMessage'),
        checked: options.keepMessage,
        onSelect: () => setDraft(repoId, { amendOptions: { ...options, keepMessage: !options.keepMessage } }),
      }),
      item({
        id: 'keep-author',
        label: t('commit.keepAuthor'),
        checked: options.keepAuthor,
        onSelect: () => setDraft(repoId, { amendOptions: { ...options, keepAuthor: !options.keepAuthor } }),
      }),
      item({
        id: 'keep-committer',
        label: t('commit.keepCommitter'),
        checked: options.keepCommitter,
        onSelect: () => setDraft(repoId, { amendOptions: { ...options, keepCommitter: !options.keepCommitter } }),
      }),
    ]);
  };

  const historyMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(
      anchor,
      recentMessages.length === 0
        ? [item({ id: 'empty', label: t('commit.noHistory'), disabled: true })]
        : recentMessages.map((entry, index) =>
            item({
              id: `message-${index}`,
              label: entry.split('\n')[0] || entry,
              onSelect: () => setDraft(repoId, { message: entry }),
            }),
          ),
    );
  };

  /**
   * The ✎ affordance for the current answer. Computed here rather than inline in the
   * JSX because both the click handler and the button need the same verdict — an
   * inline version would have to recompute it in two places, which is how a button
   * ends up enabled for a state its handler refuses to act on.
   */
  const templateButton = useMemo(
    () => templateAffordance(commitTemplate, t, i18n.language),
    // `t` is stable per language and `i18n.language` is the value that changes the
    // sentences, so the sizes and scope words in the tooltip track a language switch.
    [commitTemplate, t, i18n.language],
  );

  /**
   * ✎ 提交模板 (DESIGN.md 2.2). The judgement is `templateAffordance`'s; this is
   * only the DOM half — splice at the live selection, hand the caret to the effect
   * that restores it after the controlled value lands, and focus so the user keeps
   * typing where the cursor says.
   */
  const insertTemplate = () => {
    if (templateButton.kind !== 'ready') return;
    const field = textareaRef.current;
    const spliced = insertAtCaret(
      draft.message,
      field?.selectionStart ?? draft.message.length,
      field?.selectionEnd ?? draft.message.length,
      templateButton.text,
    );
    pendingCaretRef.current = spliced.caret;
    setDraft(repoId, { message: spliced.value });
    textareaRef.current?.focus();
  };

  const authorButtonMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, [
      item({
        id: 'author-set',
        label: draft.author ? t('commit.authorChange') : t('commit.author'),
        onSelect: () => openDialog({ kind: 'commitAuthor' }),
      }),
      item({
        id: 'author-clear',
        label: t('commit.optionAuthorClear'),
        disabled: !draft.author,
        onSelect: () => setDraft(repoId, { author: null }),
      }),
    ]);
  };

  const commitOptionsMenu = (anchor: HTMLElement) => {
    const authorLabel = draft.author
      ? `${t('commit.optionAuthor')} — ${draft.author.name} <${draft.author.email}>`
      : t('commit.optionAuthor');
    openMenuForAnchor(anchor, [
      item({
        id: 'author',
        label: authorLabel,
        onSelect: () => openDialog({ kind: 'commitAuthor' }),
      }),
      item({
        id: 'author-clear',
        label: t('commit.optionAuthorClear'),
        disabled: !draft.author,
        onSelect: () => setDraft(repoId, { author: null }),
      }),
      item({
        id: 'signoff',
        label: t('commit.optionSignoff'),
        checked: draft.signOff,
        onSelect: () => setDraft(repoId, { signOff: !draft.signOff }),
      }),
      separator(),
      item({
        id: 'hooks',
        label: t('commit.optionHooks'),
        checked: draft.runHooks !== false,
        onSelect: () =>
          setDraft(repoId, {
            runHooks: draft.runHooks === false ? null : false,
          }),
      }),
      item({
        id: 'hooks-global',
        label: t('commit.optionHooksGlobal'),
        checked: draft.runHooks === null,
        onSelect: () => setDraft(repoId, { runHooks: null }),
      }),
      separator(),
      // Signing is a three-way menu where the hooks pair above is two-way, and the
      // asymmetry is deliberate: `runHooks`' global default is "run", so a single
      // toggle reaches both states. The signing default (`git.signCommits`) is the
      // user's own and may be either value, so a toggle could never express "skip
      // signing for this one commit" while the default is on — which is the exact
      // case DESIGN.md 2.10.4's 本次不签名 verb exists for. All three states are
      // therefore addressable directly, and the group is mutually exclusive by
      // construction because every item writes a literal.
      item({
        id: 'sign',
        label: t('commit.optionSign'),
        checked: draft.sign === true,
        onSelect: () => setDraft(repoId, { sign: true }),
      }),
      item({
        id: 'sign-skip',
        label: t('commit.optionSignSkip'),
        checked: draft.sign === false,
        onSelect: () => setDraft(repoId, { sign: false }),
      }),
      item({
        id: 'sign-global',
        // Names the default instead of only pointing at it: the menu is where the
        // question "would this be signed?" gets asked, and the setting lives in
        // another dialog. A plain label plus a hover-only hint would bury the answer,
        // and the menu already does this for the author (`— Name <email>` above).
        label: signCommits ? t('commit.optionSignGlobalOn') : t('commit.optionSignGlobalOff'),
        checked: draft.sign === null,
        onSelect: () => setDraft(repoId, { sign: null }),
      }),
      separator(),
      // 2.9 commit options 「在独立窗口显示 Diff」. Same builder and same availability
      // as the Diff menus (缺口二), so the row cannot be live here and greyed there for
      // one file. What it detaches is the Diff tab of the repository this panel commits
      // to — the panel is per-repository, and so is `detachSubject`'s lookup.
      detachItem({ translate: t, state: detachMenuState({ notify: message, translate: t }) }),
    ]);
  };

  const onAmendToggle = (checked: boolean) => {
    setDraft(repoId, { amend: checked });
    if (checked && !draft.message.trim() && repoId) {
      void api
        .repoRecentMessages(repoId, HEAD_MESSAGE_DEPTH)
        .then((result) => {
          const head = result.messages[0];
          if (head && useAppStore.getState().drafts[repoId]?.message === '') {
            setDraft(repoId, { message: head });
          }
        })
        .catch(() => undefined);
    }
  };

  const commitOptions = () => ({
    signOff: draft.signOff,
    author: draft.author,
    runHooks: draft.runHooks,
    // Passed through as the raw tri-state: `null` means "ask the engine", which is
    // the settings default (`GitSettings.signCommits`) already carried in every
    // `CommitOptionsDto`. Collapsing it to a boolean here would silently freeze the
    // repository default at whatever the UI happened to show.
    sign: draft.sign,
  });

  // The engine's commit-and-push keeps the commit when the push phase fails, so
  // replaying `runCommit` after a login would commit twice. This replays only
  // the push phase, with the same upstream defaults the engine used
  // (`git push <branch>` against its own upstream, no tags).
  //
  // A second refusal *propagates* rather than being reported here, because two
  // callers need this and neither can afford a swallowed failure: the login lane
  // needs to decide what to ask next, and `offerRecovery` keeps the dialog open
  // onto the new verdict only if the rejection reaches it (a retry that returns
  // normally is how a failed push closes with a green toast).
  const pushExistingCommit = async (branch: string) => {
    try {
      const result = await api.dispatch({
        type: 'push',
        repoId,
        options: { remote: null, branch, setUpstream: false, forceWithLease: false, tags: 'none' },
      });
      if (result.push === 'failed') {
        throw result.pushError ?? { code: 'E_PUSH_FAILED', messageKey: 'push.failed' };
      }
      return result;
    } finally {
      // A refusal can still have moved refs (a multi-ref push writes the ones it
      // reached), and the ahead/behind badges are what a push changes.
      await refreshRepoState(repoId);
    }
  };

  /**
   * DESIGN.md 2.10.4's 「本次不签名」 for a commit that failed to sign: replay the exact
   * request the user already approved, with signing pinned off.
   *
   * Three things make this more than `executeCommit(push, paths)` with a flag:
   *
   * * the scope is the captured `paths`, not `selectedPaths`. The dialog outlived the
   *   click, and a second copy of the user's files re-read from the tree could commit
   *   something they never ticked — the same reason {@link executeCommit} takes the
   *   array instead of reading it back.
   * * the `sign: false` override goes through `issueCommit`, so the engine call, the
   *   event channel and the result shape stay identical to the first attempt. Only the
   *   one field that failed changes; an amended commit keeps its amend, a sign-off
   *   keeps its trailer.
   * * the return value distinguishes "the failure dialog may close" from "another
   *   dialog is now open" ({@link RecoveryResult} `handoff`). The unsigned commit can
   *   land and still have its *push* refused — that verdict belongs to the push-recovery
   *   lane, which takes over the single dialog slot. Closing here would dismiss the
   *   dialog that just opened. A throw propagates so the dialog can swap onto the new
   *   verdict, which includes an identity refusal: there is no inline identity affordance
   *   on this path because its retry would be the signing commit again, and
   *   `identity.missing` carries no engine recovery, so the honest answer is the
   *   diagnosis in place.
   */
  const commitWithoutSigning = async (
    push: boolean,
    paths: string[],
    stagedOnly: string[] = [],
  ): Promise<RecoveryResult> => {
    if (!repoId) return { kind: 'done' };
    setCommitting(true);
    try {
      const options: CommitOptionsDto = { ...commitOptions(), sign: false };
      // Undo-offer anchor: must precede the engine call in `issueCommit` below.
      const startedAtMs = Date.now();
      const dispatch = await issueCommit(push, paths, options, stagedOnly);
      const { pushFailure } = announceCommit(dispatch);
      await finalizeCommit(draft.amend, startedAtMs);
      if (pushFailure) {
        const offered = reportPushFailure(pushFailure.error, pushFailure.branch);
        // A surface took the user over: report it as a handoff so the signing dialog
        // does not close the slot it no longer owns. When nothing was offered the
        // toast above already said everything there is to say, so the dialog closes.
        return offered ? { kind: 'handoff' } : { kind: 'done' };
      }
      // The unsigned commit landed with its own toast. `done` rather than `success`:
      // `successKey` describes the *operation* the dialog was opened for, and the
      // commit sentence has already been printed — a second green line for one commit
      // would read as two commits.
      return { kind: 'done' };
    } finally {
      setCommitting(false);
    }
  };

  /**
   * The login lane's retry: replays the push phase and reports what came back. */
  const retryPushOnly = async (branch: string) => {
    try {
      const result = await pushExistingCommit(branch);
      if (result.push === 'pushed') message.success(t('sync.pushDone', { branch }));
    } catch (error) {
      // A second refusal re-opens the login dialog: the draft is already
      // cleared, so the toolbar push would be the only other way back in.
      // Normalised once and reused for both decisions, so the dialog and the
      // toast can never disagree about which failure this was.
      const apiError = toApiError(error);
      if (offerCredentialLoginFor(apiError, () => void retryPushOnly(branch))) return;
      const key = messageKeyOf(apiError);
      message.error(t(key, { defaultValue: key }));
    }
  };

  /**
   * What one commit request came back as, once it reached the engine.
   *
   * A discriminated union rather than the previous inline branch chain because two
   * callers now issue commits — the toolbar buttons and the failure dialog's
   * 「本次不签名」 replay — and both must say exactly the same thing about the same
   * outcome. The fifth case is the one that used to be an `else`: a push that
   * reports `failed` without an error payload (the engine had nothing to classify),
   * which still owes the user a red line and still keeps the panel open.
   */
  type CommitDispatch =
    | { kind: 'pushed'; hash: string }
    | { kind: 'committed'; hash: string }
    | { kind: 'no_upstream'; hash: string }
    | { kind: 'push_refused'; hash: string }
    | { kind: 'push_failed'; hash: string; error: ApiError; branch: string | null };

  /**
   * Issues the commit (and optional push) and normalises the answer. Deliberately
   * does not announce anything and does not touch the draft: the caller decides
   * whether a failure reaches a toast, the identity dialog, the login dialog or the
   * failure dialog, and only the caller knows which of those it can *report*
   * through. That is the whole reason the replay needs this layer —
   * {@link executeCommit} reports its own outcome on every path and returns
   * normally, so a closure over it cannot tell the recovery lane whether the second
   * attempt landed, and a retry that always looks like success would close the
   * dialog with a green toast over a failed commit.
   */
  const issueCommit = async (
    push: boolean,
    paths: string[],
    options: CommitOptionsDto,
    stagedOnly: string[] = [],
  ): Promise<CommitDispatch> => {
    // A detached HEAD has no push to retry — the engine answers those with
    // push.detached — so the branch is read from the snapshot rather than assumed.
    const branch = snapshot?.headBranch ?? null;
    // D1: only present when the caller ticked a staged row whose unstaged sibling
    // is not ticked; the engine then takes the index entry as-is for these paths.
    const wireOptions: CommitOptionsDto = stagedOnly.length > 0 ? { ...options, stagedOnly } : options;
    if (push) {
      const result = await api.repoCommitAndPush({
        repoId,
        message: draft.message,
        paths,
        amend: draft.amend,
        amendOptions: draft.amendOptions,
        options: wireOptions,
        channel: shellEvents.currentChannel(),
      });
      const hash = result.commit.id;
      if (result.push === 'pushed') return { kind: 'pushed', hash };
      if (result.push === 'skipped_no_upstream') return { kind: 'no_upstream', hash };
      if (result.pushError) return { kind: 'push_failed', hash, error: result.pushError, branch };
      return { kind: 'push_refused', hash };
    }
    const result = await api.repoCommit({
      repoId,
      message: draft.message,
      paths,
      amend: draft.amend,
      amendOptions: draft.amendOptions,
      options: wireOptions,
      channel: shellEvents.currentChannel(),
    });
    return { kind: 'committed', hash: result.id };
  };

  /**
   * Prints the sentence for one landed dispatch and answers whether there is a
   * push-phase failure left to hand to the recovery lanes.
   */
  const announceCommit = (
    dispatch: CommitDispatch,
  ): { pushFailure: { error: ApiError; branch: string | null } | null } => {
    const hash = shortHash(dispatch.hash);
    switch (dispatch.kind) {
      case 'pushed':
      case 'committed':
        message.success(t('commit.commitSucceeded', { hash }));
        return { pushFailure: null };
      case 'no_upstream':
        message.warning(t('commit.pushSkipped', { hash }));
        return { pushFailure: null };
      case 'push_refused':
        message.error(t('commit.pushFailed', { message: '' }));
        return { pushFailure: null };
      case 'push_failed':
        return { pushFailure: { error: dispatch.error, branch: dispatch.branch } };
    }
  };

  /**
   * The bookkeeping every *landed* commit owes, shared by the toolbar path and by
   * the signing-failure replay.
   *
   * Extracted rather than repeated because the list is a correctness checklist, not
   * a convenience: a second copy that forgets `setSelection` leaves the boxes ticked
   * over a commit that already happened, and the next click commits the same content
   * twice.
   */
  const finalizeCommit = async (wasAmend: boolean, startedAtMs: number) => {
    setDraft(repoId, { message: '', amend: false });
    setSelection(repoId, []);
    window.dispatchEvent(new CustomEvent('ag:log-refresh'));
    window.dispatchEvent(new CustomEvent('ag:diff-refresh'));
    const next = await api.repoRefresh(repoId);
    applySnapshot(next);
    await refreshRepoState(repoId, { log: false });
    if (wasAmend) await offerUndo(repoId, ['amend'], startedAtMs);
  };

  /**
   * Reports a push-phase refusal of a commit that is already in the repository.
   * Returns whether a surface took the user over (login form or failure dialog), in
   * which case the caller must not add its own toast on top.
   *
   * Shared by {@link executeCommit} and {@link commitWithoutSigning}: both hold the
   * same value (commit landed, push refused) and both must offer the login lane
   * first and the failure dialog second, with the replay being the *push* — a retry
   * that replayed the commit would create a second one.
   */
  const reportPushFailure = (pushError: ApiError, branch: string | null): boolean => {
    // Login first, as always: a credential refusal is answered by a form, not by a
    // recovery button. Then the failure dialog, which is the only surface that can
    // offer what a shallow refusal needs (download the missing history).
    const loginOffered =
      branch !== null && offerCredentialLoginFor(pushError, () => void retryPushOnly(branch));
    const dialogOffered =
      !loginOffered &&
      offerRecovery(pushError, {
        repoId,
        operation: 'failure.op.commitAndPush',
        ...(pushError.remote ? { remote: pushError.remote } : {}),
        successKey: 'sync.pushDone',
        ...(branch ? { successParams: { branch } } : {}),
        ...(branch ? { retry: async () => void (await pushExistingCommit(branch)) } : {}),
      });
    if (!loginOffered && !dialogOffered) {
      const key = pushError.messageKey;
      message.error(t('commit.pushFailed', { message: t(key, { defaultValue: key }) }));
    }
    return loginOffered || dialogOffered;
  };

  const runCommit = async (push: boolean) => {
    if (!repoId || !canCommit) return;
    setCommitting(true);
    const paths = selectedPaths;
    // D1: captured alongside the paths, exactly like them — the guard dialogs may
    // outlive the selection and the replay must commit the same staged-only scope.
    const stagedOnly = stagedOnlyPaths;
    // Pre-flight 「CRLF 警告」 (DESIGN.md 2.10.4). Asked of the engine rather than
    // computed here, because the answer depends on `core.autocrlf`, `.gitattributes`
    // precedence and `core.safecrlf` — all of which git resolves and all of which a
    // second implementation here could only disagree about. The `paths` array is the
    // exact one the commit receives, so the dialog can never answer about a different
    // scope than the action it guards.
    let assessment: EolAssessmentDto;
    try {
      assessment = await api.dispatch({ type: 'assessEol', repoId, paths });
    } catch (error) {
      // The guard could not run. Committing anyway is the lesser harm — a broken
      // check must not lock the user out of their own repository — but it is said
      // out loud rather than passed over, so "no warning appeared" is never mistaken
      // for "the check passed" (D32). A read failure here usually fails the commit
      // too, which then reports itself with git's own sentence.
      const apiError = toApiError(error);
      message.warning(t('commit.eolCheckFailed') + ': ' + t(apiError.messageKey, { defaultValue: apiError.messageKey }));
      await guardSpaceThenCommit(push, paths, stagedOnly);
      return;
    }
    if (!shouldShowEolDialog(assessment)) {
      await guardSpaceThenCommit(push, paths, stagedOnly);
      return;
    }
    // Released before the dialog opens: the button's loading state means "a commit is
    // in flight", and while the user is deciding there is no commit in flight.
    setCommitting(false);
    setEolGuard({ assessment, paths, push, stagedOnly });
  };

  /**
   * The disk-space pre-flight (DESIGN.md 2.10.3 「预检提示，避免半途失败」, D119),
   * the one gate every commit passes through exactly once: the direct path and the
   * EOL dialog's two replays both call this, while the space dialog's own 「仍然提交」
   * and the identity/credential replays call {@link executeCommit} directly — the
   * guard already ran for that scope, and running it again would either loop this
   * dialog or make the answer depend on which dialog the user came through. The
   * `paths` array is the exact one the commit receives, so the figures describe the
   * scope being written, never a later checkbox state.
   */
  const guardSpaceThenCommit = async (push: boolean, paths: string[], stagedOnly: string[] = []) => {
    if (!repoId) return;
    let advice: SpaceAdviceDto;
    try {
      advice = await api.dispatch({ type: 'assessSpace', repoId, paths });
    } catch {
      // Deliberately silent — the opposite of the EOL guard's loud failure above
      // (D32), and on purpose (D119): a missing lossy-EOL warning can hide a change
      // that damages the repository, while a missing disk advisory hides an
      // estimate that is a deliberate overestimate anyway (space.rs overestimates
      // per-object allocation for many-small-file commits), so announcing the
      // check's failure would train the user past the warnings that matter. If the
      // disk really is full, git's own commit error reports it, with real numbers.
      await executeCommit(push, paths, stagedOnly);
      return;
    }
    if (!shouldShowSpaceDialog(advice)) {
      await executeCommit(push, paths, stagedOnly);
      return;
    }
    // Same committing-release rule as the EOL guard: no commit is in flight while
    // the user reads the warning.
    setCommitting(false);
    setSpaceGuard({ advice, paths, push, stagedOnly });
  };

  /**
   * The commit itself, with the paths captured by the entry point rather than read
   * back from the panel: the dialog may outlive the current selection, and a commit
   * that silently follows a changed checkbox is the worst possible surprise at this
   * moment.
   */
  const executeCommit = async (push: boolean, paths: string[], stagedOnly: string[] = []) => {
    if (!repoId) return;
    setCommitting(true);
    try {
      // Undo-offer anchor: must precede the engine call in `issueCommit` below.
      const startedAtMs = Date.now();
      const dispatch = await issueCommit(push, paths, commitOptions(), stagedOnly);
      const { pushFailure } = announceCommit(dispatch);
      await finalizeCommit(draft.amend, startedAtMs);
      // Offered after the finalization above: the commit landed, so the draft clear
      // and refresh must run even when the push phase was refused.
      if (pushFailure) reportPushFailure(pushFailure.error, pushFailure.branch);
    } catch (error) {
      const apiError = toApiError(error);
      if (apiError.messageKey === 'identity.missing' || apiError.code === 'E_AUTHOR_IDENTITY') {
        // First-commit onboarding (2.11.1): configure identity, then retry.
        message.warning(t('identity.requiredTitle'));
        // Replays the commit, not the entry point: the CRLF pre-flight already ran
        // for this scope, and asking again after a dialog the user just answered
        // would show the same warning twice for one click.
        openDialog({ kind: 'identity', retry: () => void executeCommit(push, paths, stagedOnly) });
        return;
      }
      // A throw means the commit itself never landed, so replaying it is safe here —
      // unlike the push-phase value path above.
      if (offerCredentialLogin(error, () => void executeCommit(push, paths, stagedOnly))) return;
      // The commit is the one chrome surface that gets the dialog *without* a
      // retry. `executeCommit` reports its own outcome on every path — success
      // sentence, identity dialog, login dialog, error line — and returns normally
      // whatever happened, so a closure over it cannot tell the recovery lane
      // whether the second attempt landed. A retry that always looks like success
      // would close the dialog with a green toast over a failed commit, which is
      // worse than no button. What still reaches the user here is the diagnosis
      // itself plus the exact command for the config/trust/fsck/host-key arms; the
      // two arms a commit can actually automate (identity, credentials) keep the
      // inline affordances above, which answer first.
      //
      // `replayWithoutSigning` is the exception to "no replay": it is not a retry of
      // the failed request, it is a different request (same commit, signing off), and
      // {@link commitWithoutSigning} reports its own outcome instead of swallowing it.
      // The arm only renders it for a signing refusal, so passing it here cannot leak
      // a second button onto another failure.
      if (
        offerRecovery(error, {
          repoId,
          operation: push ? 'failure.op.commitAndPush' : 'failure.op.commit',
          replayWithoutSigning: () => commitWithoutSigning(push, paths, stagedOnly),
        })
      ) {
        return;
      }
      message.error(t('commit.commitFailed') + ': ' + t(apiError.messageKey, { defaultValue: apiError.messageKey }));
    } finally {
      setCommitting(false);
    }
  };

  useEffect(() => {
    const focus = () => textareaRef.current?.focus();
    const expandAll = () => setExpanded(new Set(allIds));
    const collapseAll = () => setExpanded(new Set());
    const rollback = () => openRollback();
    window.addEventListener('ag:focus-commit', focus);
    window.addEventListener('ag:expand-all', expandAll);
    window.addEventListener('ag:collapse-all', collapseAll);
    window.addEventListener('ag:open-rollback', rollback);
    return () => {
      window.removeEventListener('ag:focus-commit', focus);
      window.removeEventListener('ag:expand-all', expandAll);
      window.removeEventListener('ag:collapse-all', collapseAll);
      window.removeEventListener('ag:open-rollback', rollback);
    };
  }, [allIds, openRollback]);

  if (!repo || !snapshot) {
    // DESIGN.md 5.10 「仓库首开（无快照）」: 10-row skeleton + top 2px progress bar
    // (Skeleton.tsx / loading.css). Bar and rows are aria-hidden decoration; the
    // state itself lives on this section — aria-busy + the loading sentence as name.
    // Header and toolbar are reproduced as inert boxes (heights from `.ag-panel-header`
    // / `.ag-commit-toolbar`, app.css:886/901) to reserve the real panel's top chrome:
    // without them the tree would jump ~84px down when the snapshot lands, the exact
    // shift the skeleton exists to prevent. Dead IconButtons would be worse than
    // none, so the chrome carries no controls. Bottom chrome (amend/message/actions)
    // is deliberately NOT reserved — it grows from the pane bottom and rows are
    // top-anchored, so their positions never move. The bar rides the tree wrap's
    // own `position: relative` (app.css:925), i.e. the top of the loading region.
    return (
      <section className="ag-commit-panel" aria-label={t('commit.loading')} aria-busy="true">
        <header className="ag-panel-header">
          <span className="ag-panel-title">{t('commit.title')}</span>
        </header>
        <div className="ag-commit-toolbar" aria-hidden="true" />
        <div className="ag-commit-tree-wrap">
          <LoadingBar />
          <SkeletonRows />
        </div>
      </section>
    );
  }

  return (
    <section className="ag-commit-panel" aria-label={t('commit.title')}>
      <header className="ag-panel-header">
        <span className="ag-panel-title">{t('commit.title')}</span>
        <IconButton
          title={t('commit.viewOptions')}
          icon={<MoreOutlined />}
          onClick={(event) => viewOptionsMenu(event.currentTarget)}
        />
      </header>

      <div className="ag-commit-toolbar" onContextMenu={backgroundMenu}>
        <div className="ag-commit-toolbar-left">
          <IconButton title={t('commit.refresh')} icon={<ReloadOutlined />} onClick={refresh} />
          <IconButton
            title={t('commit.rollback')}
            icon={<RollbackOutlined />}
            onClick={() => openRollback()}
            disabled={changeCount === 0}
          />
          <IconButton
            title={t('stash.create')}
            icon={<InboxOutlined />}
            onClick={() => openStash()}
            disabled={stashDisabled}
            hint={stashHint}
          />
          {/* Whole-changeset export: ONE click runs the whole export (staged +
              unstaged into one file); disabled with the honest reason when no
              row could produce patch text — the generateAi entry's posture for
              "not available", not a silent no-op. */}
          <IconButton
            title={t('commit.exportPatch')}
            icon={<ExportOutlined />}
            onClick={() => runExportPatch()}
            disabled={exportPatchDisabled}
            hint={exportPatchDisabled ? t('commit.exportPatchDisabled') : undefined}
          />
          <IconButton
            title={t('commit.preview')}
            icon={<EyeOutlined />}
            onClick={preview}
            disabled={selectedList.length === 0}
          />
        </div>
        <div className="ag-commit-toolbar-right">
          <button
            type="button"
            className="ag-toolbar-text-btn"
            onClick={(event) => viewOptionsMenu(event.currentTarget)}
            title={t('commit.viewOptions')}
          >
            <AppstoreOutlined />
            <DownOutlined className="ag-caret" />
          </button>
          <IconButton
            title={t('commit.expandAll')}
            icon={<MenuUnfoldOutlined />}
            shortcut="Ctrl+NumPad+"
            onClick={() => setExpanded(new Set(allIds))}
          />
          <IconButton
            title={t('commit.collapseAll')}
            icon={<MenuFoldOutlined />}
            shortcut="Ctrl+NumPad-"
            onClick={() => setExpanded(new Set())}
          />
        </div>
      </div>

      {conflicts.length > 0 ? (
        <div className="ag-conflicts-group" aria-label={t('context.conflictsTitle')} onContextMenu={conflictsGroupMenu}>
          <div className="ag-conflicts-title">
            <span>{t('context.conflictsTitle')}</span>
            <span className="ag-conflicts-count">{conflicts.length}</span>
          </div>
          {conflicts.map((change) => {
            // The state is the row's most actionable fact and the only thing that
            // separates "keep a version" from "keep the deletion" before the editor
            // opens. Absent means the read lane reported conflicts as a bare path set
            // (the git2 write lane); the row then renders exactly as it did before,
            // because a placeholder qualifier would be a guess about the index.
            const state = change.kind === 'conflict' ? change.conflict : undefined;
            return (
              <button
                key={change.path}
                type="button"
                className="ag-conflict-file"
                title={
                  state
                    ? `${t(conflictStateLabelKey(state))}${ROW_HINT_SEPARATOR}${t(conflictStateHintKey(state))}${ROW_HINT_SEPARATOR}${t('context.resolveConflict')}`
                    : t('context.resolveConflict')
                }
                onClick={() => openConflictEditor(change.path)}
              >
                <StatusBadge badge={CHANGE_BADGE.conflict} className={badgeClass('conflict')} />
                <span className="ag-conflict-file-path">{change.path}</span>
                {state ? (
                  <span className="ag-conflict-file-state">{t(conflictStateLabelKey(state))}</span>
                ) : null}
                <span className="ag-conflict-file-open">›</span>
              </button>
            );
          })}
        </div>
      ) : null}

      <div className="ag-commit-tree-wrap" onDragStart={(event) => event.preventDefault()}>
        <ChangeTree
          sections={sections}
          selected={selected}
          expanded={expanded}
          partialSides={partialSides}
          onToggleExpand={toggleExpanded}
          onSelectKeys={selectKeys}
          onRowContextMenu={onRowContextMenu}
          onBackgroundContextMenu={backgroundMenu}
          onOpenFile={(node) => {
            if (node.kind === 'conflict') {
              openConflictEditor(node.path);
            } else if (repoId && doubleClick === 'open_source' && node.kind !== 'deleted') {
              openExternal(repoId, node.path);
            } else if (repoId) {
              if (node.section === 'staged') {
                openStagedDiff(repoId, node.path);
              } else {
                openWorktreeDiff(repoId, node.path);
              }
            }
          }}
        />
      </div>

      <div className="ag-amend-bar">
        <label className="ag-amend-check" title={protectedReason}>
          <Checkbox
            checked={draft.amend}
            disabled={amendProtected}
            onChange={(event) => onAmendToggle(event.target.checked)}
          >
            {t('commit.amend')}
          </Checkbox>
        </label>
        <IconButton
          title={t('commit.amendOptions')}
          icon={<DownOutlined />}
          disabled={!draft.amend}
          onClick={(event) => amendMenu(event.currentTarget)}
          // A restored draft can arrive with amend already on while the branch is
          // protected -- the options menu stays reachable there, so it carries the
          // same reason the checkbox does before the refusal lands.
          hint={draft.amend ? protectedReason : undefined}
        />
        <div className="ag-amend-spacer" />
        {templateButton.kind !== 'hidden' ? (
          <IconButton
            title={t('commit.templates')}
            icon={<span aria-hidden="true">✎</span>}
            disabled={templateButton.kind === 'disabled'}
            onClick={insertTemplate}
            hint={templateButton.hint}
          />
        ) : null}
        <IconButton
          title={t('commit.messageHistory')}
          icon={<HistoryOutlined />}
          onClick={(event) => historyMenu(event.currentTarget)}
          disabled={recentMessages.length === 0}
          hint={recentMessages.length === 0 ? t('commit.noHistory') : undefined}
        />
        <IconButton
          title={t('commit.generateAi')}
          icon={<span aria-hidden="true">✨</span>}
          disabled
          hint={t('commit.generateAiHint')}
        />
        <IconButton
          title={
            draft.author
              ? t('commit.authorActive', { name: draft.author.name, email: draft.author.email })
              : t('commit.author')
          }
          icon={<span aria-hidden="true">👤</span>}
          active={draft.author !== null}
          badge={draft.author ? 'A' : undefined}
          hint={t('commit.authorScopeHint')}
          onClick={(event) => authorButtonMenu(event.currentTarget)}
        />
      </div>

      {/* The commit-message box is the module's LAST sized region, so its
          handle belongs on the module's TOP border -- the divider between the
          change tree and the message box -- not floating below the textarea,
          where the hover-only grip read as a stray purple dot between the box
          and the buttons (D214). Region BELOW the handle means growsTowards
          "up" (D213): dragging UP grows the box, its bottom edge anchored at
          the actions bar -- the same posture as the log row splitter. The grip
          is styled as the persistent 1px divider line itself
          (`.ag-split-handle:has(+ .ag-message-area) .ag-split-grip`, D212
          precedent), so the seam stays visible without hover. */}
      <ResizeHandle
        growsTowards="up"
        value={layout.messageHeight}
        min={LAYOUT_BOUNDS.messageHeight.min}
        max={LAYOUT_BOUNDS.messageHeight.max}
        onChange={(value) => setLayout({ messageHeight: value })}
        onReset={() => setLayout({ messageHeight: DEFAULT_LAYOUT.messageHeight })}
        label={t('commit.messagePlaceholder')}
      />

      <div className="ag-message-area">
        <textarea
          ref={textareaRef}
          className="ag-message-input"
          style={{ height: layout.messageHeight }}
          placeholder={t('commit.messagePlaceholder')}
          value={draft.message}
          spellCheck
          onChange={(event) => setDraft(repoId, { message: event.target.value })}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && (event.ctrlKey || event.metaKey) && canCommit && !event.nativeEvent.isComposing) {
              event.preventDefault();
              void runCommit(false);
            }
          }}
        />
      </div>

      <div className="ag-commit-actions">
        <Button
          type="primary"
          size="large"
          className="ag-commit-btn"
          disabled={!canCommit}
          loading={committing}
          onClick={() => void runCommit(false)}
          title={
            opBlocked
              ? t('conflict.blocksCommit')
              : !hasSelection
                ? t('commit.noSelection')
                : messageEmpty && !amendAllowsEmpty
                  ? t('commit.noMessage')
                  : selectedConflict
                    ? t('commit.conflictBlocksCommit')
                    : undefined
          }
        >
          {committing ? t('commit.committing') : t('commit.commit')}
        </Button>
        <Button
          size="large"
          className="ag-commit-push-btn"
          disabled={!canCommit}
          onClick={() => void runCommit(true)}
        >
          {t('commit.commitAndPush')}
        </Button>
        <IconButton
          id="ag-commit-options"
          title={[
            t('commit.commitOptionsTitle'),
            draft.signOff ? t('commit.optionsSignOffOn') : null,
            draft.author ? t('commit.optionsAuthorOn', { name: draft.author.name }) : null,
            draft.runHooks === false ? t('commit.optionsHooksOff') : null,
            // Only a pinned choice is announced: `null` means "whatever the settings
            // say", which is the state the user is normally in, and an always-visible
            // line for the default would train them to ignore the whole tooltip.
            // Signing is deliberately absent from the badge (unlike S/A): with
            // `git.signCommits` on, signing is the expected outcome, and a two-letter
            // badge would read as an exception even when nothing is out of the ordinary.
            draft.sign === true ? t('commit.optionsSignOn') : null,
            draft.sign === false ? t('commit.optionsSignSkipOn') : null,
          ]
            .filter(Boolean)
            .join('\n')}
          icon={<SettingOutlined />}
          shortcut="Ctrl+O"
          badge={draft.signOff ? 'S' : draft.author ? 'A' : undefined}
          onClick={(event) => commitOptionsMenu(event.currentTarget)}
        />
      </div>

      <RollbackDialog
        open={rollbackOpen}
        repoId={repoId}
        changes={changes}
        moduleRoots={snapshot.moduleRoots}
        presetKeys={rollbackPreset}
        onClose={() => setRollbackOpen(false)}
      />

      <BatchScanDialog open={conflictScanOpen} repoId={repoId} onClose={() => setConflictScanOpen(false)} />

      <Modal
        open={conflictContinueOpen}
        title={conflictContinueCopy.title}
        onCancel={() => setConflictContinueOpen(false)}
        onOk={runConflictContinue}
        okText={conflictContinueCopy.okText}
        cancelText={conflictContinueCopy.cancelText}
        confirmLoading={conflictBusy}
        destroyOnHidden
        width={460}
      >
        <div className="ag-field">
          <div className="ag-field-label">{conflictContinueCopy.messageLabel}</div>
          <Input
            value={conflictContinueMessage}
            placeholder={conflictContinueCopy.placeholder}
            onChange={(event) => setConflictContinueMessage(event.target.value)}
            onPressEnter={() => {
              if (!conflictBusy) runConflictContinue();
            }}
          />
          <div className="ag-field-hint">{conflictContinueCopy.hint}</div>
        </div>
      </Modal>

      {eolGuard ? (
        <EolGuardDialog
          open
          repoId={repoId}
          assessment={eolGuard.assessment}
          paths={eolGuard.paths}
          onCommitAsIs={() => {
            const pending = eolGuard;
            setEolGuard(null);
            // Through the space gate, not around it: the CRLF pre-flight has run,
            // the disk pre-flight has not yet seen this click.
            void guardSpaceThenCommit(pending.push, pending.paths, pending.stagedOnly);
          }}
          onFixed={() => {
            // The fix staged the files it rewrote, so the same commit replays with
            // the same scope; re-running the pre-flight would ask about a repository
            // the engine just brought into line.
            const pending = eolGuard;
            setEolGuard(null);
            void guardSpaceThenCommit(pending.push, pending.paths, pending.stagedOnly);
          }}
          onClose={() => setEolGuard(null)}
        />
      ) : null}

      {spaceGuard ? (
        <SpaceGuardDialog
          open
          advice={spaceGuard.advice}
          onCommitAnyway={() => {
            const pending = spaceGuard;
            setSpaceGuard(null);
            // Straight to the commit: the guard already answered for this scope,
            // and 「仍然提交」 that re-asked it could never end.
            void executeCommit(pending.push, pending.paths, pending.stagedOnly);
          }}
          onClose={() => setSpaceGuard(null)}
        />
      ) : null}
    </section>
  );
}
