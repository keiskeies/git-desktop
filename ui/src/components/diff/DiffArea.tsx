import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent, MouseEvent as ReactMouseEvent } from 'react';
import { App as AntApp, Button, Spin } from 'antd';
import {
  ArrowDownOutlined,
  ArrowLeftOutlined,
  ArrowRightOutlined,
  ArrowUpOutlined,
  CloseOutlined,
  DownOutlined,
  EyeInvisibleOutlined,
  HistoryOutlined,
  CheckSquareOutlined,
  MoreOutlined,
  PlusSquareOutlined,
  SettingOutlined,
  WarningOutlined,
  EditOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { BlameLineDto, FileDiffDto } from '../../api/types';
import { api, isTauri, toApiError } from '../../api/commands';
import { useExternalEditor } from '../../lib/openEditor';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useDiffStore, type DiffTab } from '../../store/diffStore';
import { isPathEditorDirty, useEditorStore } from '../../store/editorStore';
import { useSettingsStore } from '../../store/settingsStore';
import { effectiveDiff } from '../../lib/settingsScope';
import { useLogStore } from '../../store/logStore';
import { useUiStore } from '../../store/uiStore';
import { alignDiff, formatSize, gutterDigits, type DiffRow } from '../../lib/diffLayout';
import { EXPAND_CONTEXT, buildDisplay } from '../../lib/collapseUnchanged';
import { stepBackInRepo, stepForwardInRepo } from '../../lib/diffNav';
import { buildBlameCells, applyHiddenCells, type BlameCell } from '../../lib/blame';
import {
  annotateBack,
  annotateForward,
  blameCellTarget,
  hideRevision,
  hiddenLineCount,
  revealAllHidden,
  revealRevision,
  stepIntoAnnotate,
  withAnnotateCursor,
  type AnnotateTarget,
  type AnnotateTrail,
  type HiddenRevs,
} from '../../lib/annotate';
import { CHANGE_BADGE, badgeClass, copyTextSafe, shortHash } from '../../lib/format';
import { messageKeyOf } from '../../lib/repoOps';
import { pickSavePath, saveTextFile } from '../../lib/patch';
import { item, openMenuAt, openMenuForAnchor, openMenuForEvent, separator, type MenuEntry } from '../common/ContextMenu';
// The viewer option tables live in diffMenus.ts next to the menus that expose
// them, so the row order the ⚙ toolbar menu, the blank-area menu and the
// settings dialog present can never drift apart.
import { HIGHLIGHT_OPTIONS, blankAreaMenu, detachItem, editFileItem, fileMenuEntries, threeWayItem, type EditMenuState } from './diffMenus';
import { detachMenuState } from '../../lib/diffDetach';
import { revertHunks } from './revertHunk';
import { breadcrumbPieces, foldBreadcrumb } from './breadcrumbs';
import { linesToStage, splitChunkRuns, type StageLineRef } from '../../lib/chunkSplit';
import {
  HUNK_WRITE_UNSUPPORTED_SCOPE,
  STAGE_DIRECTION_COPY,
  lineActionLabel,
  revertHunkHintKey,
  stageScope,
  tabScope,
} from '../../lib/stageScope';
import {
  DEFAULT_BASELINE,
  baselineGroupHeading,
  baselineHeading,
  baselineOptionGroups,
  revisionOptionToBaseline,
  sameBaseline,
} from '../../lib/diffBaseline';
import {
  emptyLineSelection,
  lineKey,
  parseLineKey,
  pruneSelection,
  selectableLineRefs,
  selectLine,
  type LineModifiers,
  type LineSelection,
} from '../../lib/lineSelect';
import { anchorTopInView, hoverStageVisible, lastSelectedRow } from '../../lib/hoverStage';
import { ChevronPairIcon, EmptyState, IconButton, StatusBadge } from '../common/Ui';
import { ShallowNotice } from '../shell/ShallowNotice';
import { ImageDiffView } from './ImageDiffView';
import { SideBySideView } from './SideBySideView';
import { UnifiedView } from './UnifiedView';
import { buildFileSyntax, ensureSyntaxEngine, useSyntaxTick } from '../../lib/syntaxHighlight';
import { InlineEditSurface } from './InlineEditSurface';
import { detectConflictMarkers } from './conflictMarkers';
// Row ⑨ close lanes: every one of this file's five close sites goes through the one
// resolver, so the strip's 「Close Other Tabs」 and the panel's own Esc cannot each
// resolve the dirty set their own way (`lib/editClose.ts` header for the two hazards).
import { guardedClose } from '../../lib/editClose';
import type { CloseRequest } from '../../lib/editGuard';
import { saveFileShortcut } from '../../lib/inlineEdit';
import { editTargetOf } from '../../lib/editCommands';

const WHITESPACE_OPTIONS = [
  ['do_not_ignore', 'diff.whitespaceDoNotIgnore'],
  ['trim_whitespaces', 'diff.whitespaceTrim'],
  ['ignore_whitespaces', 'diff.whitespaceIgnore'],
  ['ignore_whitespaces_and_empty_lines', 'diff.whitespaceIgnoreAndEmpty'],
  ['ignore_formatting', 'diff.whitespaceFormatting'],
] as const;


/**
 * Which tabs blame can answer for (2.9.7) is the `blameable` axis of the one
 * capability table (`lib/stageScope.ts`, read through `tabScope`) — worktree and
 * commit scopes name a real line history, the index and a stash entry do not. A
 * worktree tab stays blameable at EVERY baseline, including a revision baseline:
 * blame answers "which revision last changed each worktree line" and the baseline
 * is not part of that question (see the blame dispatch below).
 */
export function DiffArea() {
  const { t, i18n } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const openExternal = useExternalEditor();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const repoId = repo?.repoId ?? '';
  const snapshot = repo?.snapshot ?? null;
  const tabs = useDiffStore((state) => state.tabs);
  const activeTabId = useDiffStore((state) => state.activeTabId);
  // Viewer options come from the settings document (2.13.1 Diff): the
  // Settings dialog and this toolbar edit the same value, so a change in one
  // is live in the other. `viewMode` renders locally, `whitespace` and
  // `contextLines` also re-compute the diff server-side (see the fetch below).
  // The effective view of *this* repository is used (2.13.1 作用域), resolved by
  // the single merge point; `patchDiff` writes back to the same scope.
  const diffRoot = repo?.root ?? null;
  const settings = useSettingsStore((state) => effectiveDiff(state.settings, diffRoot));
  const patchDiff = useSettingsStore((state) => state.patchDiff);
  const excludedMap = useDiffStore((state) => state.excluded);
  const setActiveTab = useDiffStore((state) => state.setActiveTab);
  const closeTab = useDiffStore((state) => state.closeTab);
  const closeOthers = useDiffStore((state) => state.closeOthers);
  const closeAll = useDiffStore((state) => state.closeAll);
  const setExcluded = useDiffStore((state) => state.setExcluded);
  const reconcileExcluded = useDiffStore((state) => state.reconcileExcluded);
  const openCommitDiff = useDiffStore((state) => state.openCommitDiff);
  const openWorktreeDiff = useDiffStore((state) => state.openWorktreeDiff);
  const setWorktreeBaseline = useDiffStore((state) => state.setWorktreeBaseline);
  // Back/forward trail (DESIGN.md 2.3 ←/→, distinct from the ↑/↓ hunk walk at
  // :108): `nav` drives the two toolbar buttons' tooltips and disabled states,
  // the two actions move the cursor. Rules in lib/diffNav.ts; the store decides
  // which actions are visits.
  const nav = useDiffStore((state) => state.nav);
  const navBack = useDiffStore((state) => state.navBack);
  const navForward = useDiffStore((state) => state.navForward);
  const openDialog = useUiStore((state) => state.openDialog);
  const logDetail = useLogStore((state) => state.detail);
  // The baseline menu's convenience list (revision sections) comes from the Log's
  // own branch tree: one listing per repository, so the picker can never offer a
  // ref the Log does not show, and no second `branch -a` read per Diff tab.
  const branchTree = useLogStore((state) => state.branchTree);
  const branchLoading = useLogStore((state) => state.branchLoading);
  const loadBranches = useLogStore((state) => state.loadBranches);

  const visibleTabs = useMemo(() => tabs.filter((tab) => tab.repoId === repoId), [tabs, repoId]);
  const activeTab: DiffTab | null = useMemo(() => {
    const found = visibleTabs.find((tab) => tab.id === activeTabId);
    return found ?? visibleTabs[0] ?? null;
  }, [visibleTabs, activeTabId]);

  // Where ← / → would land *in this repository* (null = nothing there, so the
  // button renders disabled and the key falls through to native scrolling).
  // The repo filter is stepBackInRepo's, not a UI preference: the trail is
  // global but this toolbar only renders one repository's tabs.
  const navBackTarget = useMemo(() => stepBackInRepo(nav, repoId), [nav, repoId]);
  const navForwardTarget = useMemo(() => stepForwardInRepo(nav, repoId), [nav, repoId]);

  /**
   * Bare ← / → = 后退/前进, and only while focus lives inside this diff area.
   * The handler sits on the section element and relies on React bubbling — not
   * on `window` — so every input box elsewhere (change-list filter, commit
   * message, console) keeps its arrow keys; a key pressed inside one never even
   * reaches this handler. The App.tsx global keydown hub was read first and
   * only handles modifier combos and F5, so no bare arrow is intercepted there
   * and it needed no branch. The INPUT/TEXTAREA/SELECT/contentEditable check is
   * defensive: nothing editable exists inside the diff region today, but a key
   * the user means for the caret must never be stolen by a future addition.
   * `preventDefault` runs only when the step actually moved — at a trail
   * boundary the key falls through to native scrolling instead of dead-ending.
   */
  const onNavKeyDown = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
    const target = event.target as HTMLElement | null;
    if (
      target &&
      (target.tagName === 'INPUT' ||
        target.tagName === 'TEXTAREA' ||
        target.tagName === 'SELECT' ||
        target.isContentEditable)
    ) {
      return;
    }
    if (event.key === 'ArrowLeft') {
      if (navBack(repoId)) event.preventDefault();
    } else if (event.key === 'ArrowRight') {
      if (navForward(repoId)) event.preventDefault();
    }
  };

  const [diff, setDiff] = useState<FileDiffDto | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [activeHunk, setActiveHunk] = useState(-1);
  const scrollRef = useRef<HTMLDivElement>(null);
  // Row right-click menu (2.12): one delegated listener on the outer
  // .ag-diff-content wrapper serves BOTH views, so neither UnifiedView nor
  // SideBySideView row DOM is touched (see openLineMenu for the rationale).
  const diffContentRef = useRef<HTMLDivElement>(null);
  // Keyboard-invoked menus (menu key / Shift+F10) arrive on the focusable
  // container, not on a row, and carry stale pointer coordinates — this ref
  // remembers the row last under the pointer so openLineMenu can still land.
  const hoverRowRef = useRef(-1);
  const scrollMemo = useRef(0);
  const lastViewKey = useRef<string | null>(null);
  const seq = useRef(0);
  const [refreshNonce, setRefreshNonce] = useState(0);
  /**
   * One write at a time on this pane's file. ONE flag for all three write lanes
   * (stage hunks, unstage hunks, revert hunk) rather than one per lane: they all
   * address the same two states — the index and the working file — and a revert
   * that runs while a stage is in flight can be applied to bytes the stage already
   * replaced, with both answers arriving as if they were independent. A flag per
   * lane would encode the opposite claim, that the two writes are orderable
   * independently, which is exactly the race the engine's token gate exists to
   * catch after the fact.
   *
   * Named `writing` rather than `staging` because the revert lane is NOT a staging
   * write: it writes the working file and leaves the index alone (DESIGN.md D101),
   * and a flag called `staging` guarding it would invite the next lane to add a
   * second flag of its own.
   */
  const [writing, setWriting] = useState(false);
  const [blameOn, setBlameOn] = useState(false);
  const [blameLines, setBlameLines] = useState<BlameLineDto[] | null>(null);
  const [blameLoading, setBlameLoading] = useState(false);
  const [blameError, setBlameError] = useState<string | null>(null);
  const blameSeq = useRef(0);
  /**
   * Annotate session state (DESIGN.md 2.11.4 Annotate row). Both are SESSION
   * state, never persisted: a hidden revision or a step trail that survived a
   * restart would silently reshape history the next session needs to see
   * whole. The trail is kept across tab switches (stepping opens new tabs —
   * that IS the feature) but reset per repository, because commit ids from
   * another repository must never drive an open here.
   */
  const [annotateTrail, setAnnotateTrail] = useState<AnnotateTrail | null>(null);
  const [hiddenRevs, setHiddenRevs] = useState<HiddenRevs>({});
  /**
   * Line-level selection (DESIGN.md 2.9.1). ONE state value, not a `Set` plus a
   * separate anchor/range state: the Shift-range rules (replace the previous
   * range, keep the anchor) read anchor and range together, and two states would
   * let one click's handler observe the other's half from the previous render.
   * All transition logic lives in `lib/lineSelect.ts`; this is just its cell.
   */
  const [lineSelection, setLineSelection] = useState<LineSelection>(emptyLineSelection);
  /** Every consumer below only ever needs the key set; the state machine stays private. */
  const selectedLines = lineSelection.keys;
  /**
   * Hover-stage chip (DESIGN.md 2.9.1). `hoverRowRef` above stays the menu's
   * pointer memory; this is the chip's own minimal state, written only when the
   * pointer crosses a row (see `armHoverRow`), so the many mousemove events
   * inside one row never re-render the diff tree.
   */
  const [hoverRow, setHoverRow] = useState(-1);
  const hoverRowArmRef = useRef(-1);
  /** The chip's box, measured from the last selected row; null hides the chip. */
  const [hoverStageBox, setHoverStageBox] = useState<{ top: number; height: number } | null>(null);

  useEffect(() => {
    const handler = () => setRefreshNonce((value) => value + 1);
    window.addEventListener('ag:diff-refresh', handler);
    return () => window.removeEventListener('ag:diff-refresh', handler);
  }, []);

  useEffect(() => {
    if (!activeTab) return;
    if (activeTab.id !== activeTabId) setActiveTab(activeTab.id);
  }, [activeTab, activeTabId, setActiveTab]);

  /**
   * The context BOTH the read and the hunk writes use (D225). Collapsed: the
   * user's own contextLines — the engine answers its normal diff and the two
   * views collapse the unchanged stretches into placeholders. Expanded:
   * EXPAND_CONTEXT, so every file line participates in the comparison and the
   * answer is the whole file. Hunk indices are positions in a recomputation,
   * so the writes below must send THIS value, not settings.contextLines — a
   * write at the wrong context would renumber the hunks the user is clicking.
   */
  const renderContext = settings.collapseUnchanged ? settings.contextLines : EXPAND_CONTEXT;

  useEffect(() => {
    if (!activeTab || !repoId) {
      setDiff(null);
      return;
    }
    if (!isTauri()) {
      setDiff(null);
      setError('diff.notTauri');
      return;
    }
    // The reset key is the *comparison*, not the tab: a baseline re-aim keeps
    // the same tab id (one file is one tab — see the identity comment in
    // store/diffStore.ts) but produces a different set of change blocks. Scroll
    // offset, current-hunk index and line selection all address blocks by
    // position, so carrying them across a re-aim would leave the view aimed at
    // row N of a diff that no longer has row N — the same reason the store
    // drops the tab's exclusions on re-aim.
    const viewKey =
      activeTab.kind === 'worktree'
        ? `${activeTab.id}#${activeTab.baseline.type}:${activeTab.baseline.type === 'revspec' ? activeTab.baseline.spec : ''}`
        : activeTab.id;
    if (lastViewKey.current !== viewKey) {
      lastViewKey.current = viewKey;
      scrollMemo.current = 0;
      setActiveHunk(-1);
      setLineSelection(emptyLineSelection);
    } else {
      // Keep the scroll position across re-fetches (hunk staging, snapshot refresh).
      scrollMemo.current = scrollRef.current?.scrollTop ?? scrollMemo.current;
    }
    const token = seq.current + 1;
    seq.current = token;
    setLoading(true);
    setError(null);
    // Each tab kind maps to exactly one engine read, and the union makes the
    // required arguments of each read visible here instead of leaving a call site
    // to guess which optional revision field applies. The staged read is
    // HEAD-vs-index: falling through to repoDiff would render worktree content
    // under a staged title, and the unstage write the tab offers consumes
    // exactly this read's line numbering (2.9.1).
    const request =
      activeTab.kind === 'commit'
        ? api.repoCommitDiff(repoId, activeTab.commitId, activeTab.path, settings.whitespace, renderContext)
        : activeTab.kind === 'stash'
          ? api.dispatch({
              type: 'stashDiff',
              repoId,
              id: activeTab.stashId,
              path: activeTab.path,
              untracked: activeTab.untracked,
              strategy: settings.whitespace,
              context: renderContext,
            })
          : activeTab.kind === 'staged'
            ? api.dispatch({
                type: 'stagedDiff',
                repoId,
                path: activeTab.path,
                strategy: settings.whitespace,
                context: renderContext,
              })
            : api.repoDiff(repoId, activeTab.path, activeTab.baseline, settings.whitespace, renderContext);
    void request
      .then((result) => {
        if (seq.current !== token) return;
        setDiff(result);
        setLoading(false);
        reconcileExcluded(activeTab.id, result.changeCount);
      })
      .catch((requestError: unknown) => {
        if (seq.current !== token) return;
        const apiError = toApiError(requestError);
        setError(apiError.messageKey);
        setLoading(false);
      });
  }, [activeTab, repoId, settings.whitespace, renderContext, reconcileExcluded, refreshNonce]);

  /**
   * The blame read's inputs, spelled out as primitives instead of `activeTab`.
   *
   * Blame asks one question — "which revision last changed each worktree line of
   * this path" (2.9.7) — and nothing about a worktree tab's *baseline* is part of
   * that question (see the dispatch below for why the baseline's oid must not be
   * the rev). Taking `activeTab` as the dependency would therefore refetch a whole
   * `git blame` on every baseline pick for an answer that cannot have changed.
   * Deriving the fields instead keeps the effect honest: `blameable` is the scope
   * table's answer, read through the table rather than assumed, and a new scope
   * that flips it still re-runs the effect.
   */
  const blameable = activeTab ? tabScope(activeTab).blameable : false;
  const blamePath = activeTab?.path ?? '';
  const blameRev = activeTab && activeTab.kind === 'commit' ? activeTab.commitId : null;

  // Blame is fetched per tab/rev and cancelled on toggle-off or tab switch (2.9.7).
  useEffect(() => {
    const token = blameSeq.current + 1;
    blameSeq.current = token;
    setBlameLines(null);
    setBlameError(null);
    if (!blameOn || !blamePath || !repoId) {
      setBlameLoading(false);
      return;
    }
    if (!isTauri()) {
      setBlameLoading(false);
      setBlameError('diff.notTauri');
      return;
    }
    // A stash entry is not a revision of this branch's history: the entry's own
    // commit is not blameable (it has one line per file, authored by the stash
    // action) and the worktree version blame would answer for is different
    // content. Reporting the worktree blame under a stash diff would be a
    // confident wrong answer, so the scope simply has no blame (2.9.7). The
    // staged scope joins it for the same reason: the index is not a revision.
    if (!blameable) {
      setBlameLoading(false);
      return;
    }
    if (diff && diff.status !== 'text') {
      setBlameLoading(false);
      return;
    }
    setBlameLoading(true);
    void api
      .dispatch({
        type: 'blame',
        repoId,
        path: blamePath,
        // A worktree tab's blame is asked at its DEFAULT rev (`null` → the
        // engine's default), whichever baseline the diff is showing. The
        // baseline's `resolvedOid` must not be used here: `git blame <rev> --
        // <path>` annotates the file AS OF that commit (core/src/adapters/cli.rs
        // `blame`, and `blame_at_a_rev_names_the_path_that_commit_used` pins it),
        // while the cells are keyed by worktree line number (lib/blame.ts) and the
        // diff's right column is the worktree file. Pinning the tag would print
        // another revision's authorship beside these lines — a confident wrong
        // answer, which is the exact posture the staged/stash arms refuse for.
        rev: blameRev,
      })
      .then((result) => {
        if (blameSeq.current !== token) return;
        setBlameLines(result.lines);
        setBlameLoading(false);
      })
      .catch((failure: unknown) => {
        if (blameSeq.current !== token) return;
        setBlameError(messageKeyOf(failure));
        setBlameLoading(false);
      });
  }, [blameOn, blameable, blamePath, blameRev, repoId, diff, refreshNonce]);

  const blameCells = useMemo(
    () => (blameLines ? buildBlameCells(blameLines, i18n.language) : null),
    [blameLines, i18n.language],
  );

  // Hidden revisions fold into the cells that reference them, so a cell's
  // rendered facts and its click target come from ONE map — the gutter can
  // never show revision A while a click opens revision B.
  const shownBlameCells = useMemo(
    () => (blameCells ? applyHiddenCells(blameCells, hiddenRevs) : null),
    [blameCells, hiddenRevs],
  );
  const hiddenCount = useMemo(
    () => (shownBlameCells ? hiddenLineCount(shownBlameCells.values()) : 0),
    [shownBlameCells],
  );

  // The buttons and the keyboard share these two memos as the single source of
  // truth for "where does back/forward land" (lib/annotate.ts rules).
  const annotateBackTarget = useMemo(() => (annotateTrail ? annotateBack(annotateTrail) : null), [annotateTrail]);
  const annotateForwardTarget = useMemo(
    () => (annotateTrail ? annotateForward(annotateTrail) : null),
    [annotateTrail],
  );

  // Blame needs the file's text; for a binary/oversized/absent diff the toggle
  // stays lit but reports itself as unavailable rather than showing an empty gutter.
  const blameUnavailable = blameOn && diff !== null && diff.status !== 'text';

  const openBlameCommit = (cell: BlameCell) => {
    if (!repoId || !activeTab) return;
    // A hidden/folded cell acts on what it SHOWS, not on what it hides.
    const target = blameCellTarget(cell);
    openCommitDiff(repoId, target.id, target.path ?? activeTab.path);
  };

  // C3: the previous revision is at previous.path, NOT the current tab path —
  // after a rename the old commit only holds the file under its old name, so
  // asking for the current path there would honestly show "no changes".
  const openBlamePrevious = (cell: BlameCell) => {
    if (!repoId || !cell.line.previous) return;
    const previous = cell.line.previous;
    // The annotate trail records the step intent (rules in lib/annotate.ts):
    // back leads toward where the annotation session started, forward re-walks
    // the user's own steps. The global nav trail records the same visits as a
    // side effect, but it cannot say "this is YOUR starting point" — the
    // stack-based trail can, which is exactly what Annotate Previous Revision
    // is for (DESIGN.md 2.11.4).
    setAnnotateTrail((trail) =>
      stepIntoAnnotate(
        trail,
        () =>
          activeTab && activeTab.kind === 'commit'
            ? { kind: 'commit', commitId: activeTab.commitId, path: activeTab.path }
            : { kind: 'worktree', path: activeTab?.path ?? previous.path },
        { id: previous.id, path: previous.path },
      ),
    );
    openCommitDiff(repoId, previous.id, previous.path);
  };

  /** Where one trail button would open, translated to store actions; null = no move. */
  const applyAnnotateTarget = (target: AnnotateTarget | null): boolean => {
    if (!target || !repoId) return false;
    if (target.type === 'origin') {
      const origin = annotateTrail?.origin;
      if (!origin) return false;
      if (origin.kind === 'commit') openCommitDiff(repoId, origin.commitId, origin.path);
      else openWorktreeDiff(repoId, origin.path);
      setAnnotateTrail((trail) => (trail ? withAnnotateCursor(trail, -1) : trail));
      return true;
    }
    openCommitDiff(repoId, target.stop.id, target.stop.path);
    setAnnotateTrail((trail) => (trail ? withAnnotateCursor(trail, target.index) : trail));
    return true;
  };

  // Annotate state is scoped to ONE repository: commit ids mean nothing in
  // another one, and a stale trail would open a same-named path in the wrong repo.
  useEffect(() => {
    setAnnotateTrail(null);
    setHiddenRevs({});
  }, [repoId]);

  const hideBlameRevision = (cell: BlameCell) => {
    // Hide what the cell is ATTRIBUTED to (line.id), even when it already
    // displays another revision's fold — hiding the fold target would hide
    // the wrong revision a second time over.
    setHiddenRevs((hidden) => hideRevision(hidden, cell.line.id, shortHash(cell.line.id)));
  };

  const revealBlameRevision = (cell: BlameCell) => {
    if (!cell.hidden) return;
    setHiddenRevs((hidden) => revealRevision(hidden, cell.hidden!.id));
  };

  const copyBlameHash = async (cell: BlameCell) => {
    // The FULL id — a short hash copied out of context is a search query,
    // not a revision the user can act on.
    const ok = await copyTextSafe(blameCellTarget(cell).id);
    if (ok) message.success(t('diff.blameCopyHashDone'));
    else message.error(t('context.copyFailed'));
  };

  const aligned = useMemo(() => (diff ? alignDiff(diff, !settings.alignChanges) : null), [diff, settings.alignChanges]);
  // Digit count of the widest line number this diff can show (rows + file
  // totals). The two views write it onto their root and the gutter widths
  // derive from it, so a four-digit file's numbers are not clipped by a fixed
  // 24px column.
  const numDigits = useMemo(
    () => (aligned ? gutterDigits(aligned, diff?.leftLines, diff?.rightLines) : 3),
    [aligned, diff?.leftLines, diff?.rightLines],
  );

  // Syntax highlighting (DESIGN.md D234): the engine lazy-loads once per app
  // session while the user has the setting on; useSyntaxTick re-renders this
  // panel when it lands. Until then — and for any file whose language isn't
  // detected — syntaxFile is null and every line renders exactly as before.
  const syntaxTick = useSyntaxTick();
  useEffect(() => {
    if (settings.syntaxHighlighting) void ensureSyntaxEngine();
  }, [settings.syntaxHighlighting]);
  const syntaxFile = useMemo(
    () =>
      settings.syntaxHighlighting && diff
        ? buildFileSyntax(activeTab?.path ?? '', diff.hunks)
        : null,
    // syntaxTick is the load-done edge; the diff object is the parse input.
    [settings.syntaxHighlighting, activeTab?.path, diff, syntaxTick],
  );
  // Collapse-unchanged display model (D216/D225). Collapsed only: the wide
  // read's answer already shows every line, so the expanded state needs no
  // display model at all (the views render the plain row list). Without the
  // side totals the model declines and the view falls back too.
  const display = useMemo(
    () =>
      settings.collapseUnchanged && aligned && diff
        ? buildDisplay(aligned, diff.leftLines, diff.rightLines, false)
        : null,
    [settings.collapseUnchanged, aligned, diff],
  );
  /**
   * The ordered selectable sequence of the CURRENT diff — the single yardstick
   * `selectLine` ranges over and the dispatch guard validates against (see the
   * module doc of lib/lineSelect.ts for the ordering rule). Derived from
   * `aligned`, so every re-read recomputes it and stale keys have nothing to
   * hide behind.
   */
  const orderedSelectable = useMemo(() => selectableLineRefs(aligned?.rows ?? []), [aligned]);

  /**
   * Conflict-marker regions of the loaded diff (DESIGN.md D52, the §2 gap scan).
   * Recomputed exactly when the diff object changes — the banner therefore
   * always describes the content currently rendered, and a refetch (staging,
   * snapshot refresh) that resolves the markers makes it disappear on its own.
   * There is deliberately no dismiss state: the facts are about the visible
   * file version, and hiding them persistently for a version is how markers
   * get committed.
   */
  const conflictRegions = useMemo(() => (diff ? detectConflictMarkers(diff) : []), [diff]);

  useLayoutEffect(() => {
    if (!diff || !scrollRef.current) return;
    scrollRef.current.scrollTop = scrollMemo.current;
  }, [diff]);

  useEffect(() => {
    if (!aligned) return;
    setActiveHunk((current) => (aligned.hunks.length === 0 ? -1 : Math.min(current, aligned.hunks.length - 1)));
  }, [aligned]);

  const excluded = useMemo(() => new Set(excludedMap[activeTab?.id ?? ''] ?? []), [excludedMap, activeTab?.id]);
  const includedCount = aligned ? Math.max(0, aligned.changeBlocks - excluded.size) : 0;
  /** The gutter head's master box uses the SAME exclusion set as each row box:
   *  no second "selected files" state can disagree with the commit's scope. */
  const setAllIncluded = (included: boolean) => {
    if (!activeTab || !aligned) return;
    if (included) {
      useDiffStore.getState().resetExcluded(activeTab.id);
      return;
    }
    for (let index = 0; index < aligned.changeBlocks; index += 1) {
      setExcluded(activeTab.id, index, true);
    }
  };

  const goToHunk = (index: number) => {
    if (!aligned || aligned.hunks.length === 0) return;
    const wrapped = (index + aligned.hunks.length) % aligned.hunks.length;
    setActiveHunk(wrapped);
    const row = aligned.hunks[wrapped]?.firstRow ?? 0;
    requestAnimationFrame(() => {
      const pane = scrollRef.current;
      const cell = pane?.querySelector<HTMLElement>(`[data-diff-row="${row}"]`);
      if (!pane || !cell) return;
      // Split mode (DESIGN.md 2.3) makes the spine one of two real scroll
      // panels, so `scrollIntoView` would also nudge its `scrollLeft` — the
      // pane's own horizontal position is the user's, and the sync law mirrors
      // the other lane from it. Centre the row with vertical math only; the
      // wrapper-relative formula collapses to the same result in wrap mode,
      // where the spine is the single scroll container.
      const h = cell.offsetHeight;
      if (h === 0) return; // no layout (jsdom): there is no pixel to aim at
      const paneH = pane.clientHeight;
      const rel = cell.getBoundingClientRect().top - pane.getBoundingClientRect().top;
      pane.scrollTop = Math.max(0, pane.scrollTop + rel - (paneH - h) / 2);
    });
  };

  /**
   * The rename source of the loaded diff, or `undefined`. Kept as one value because
   * the empty branch below needs it twice (title and hint) and must not interpolate a
   * path it has not re-checked. A rename's base is read at the SOURCE path so the
   * header's 「由 … 改名而来」 and the left column agree — which means a rename
   * without an edit legitimately has zero hunks, and the empty state must then say
   * "rename only" rather than the generic hint's instruction to go select a file the
   * user already selected. A rename *with* an edit renders rows and never reaches it.
   */
  const renameOnlyFrom = diff?.renameFrom;

  const currentKind = useMemo(() => {
    if (!activeTab) return undefined;
    if (activeTab.kind === 'worktree') {
      return snapshot?.changes.find((change) => change.path === activeTab.path)?.kind;
    }
    // A staged tab's badge must come from the index-side row: one path carries a
    // staged and an unstaged row at the same time, and the unstaged side's kind
    // describes a change this tab does not show (2.9.1).
    if (activeTab.kind === 'staged') {
      return snapshot?.changes.find((change) => change.path === activeTab.path && change.stage === 'staged')?.kind;
    }
    // A stash tab already carries the kind the listing reported (2.14.1), which is
    // stashed state rather than this branch's history — looking it up in the log
    // detail would report a different change.
    if (activeTab.kind === 'stash') return activeTab.changeKind;
    if (logDetail?.id === activeTab.commitId) {
      return logDetail.changedFiles.find((file) => file.path === activeTab.path)?.kind;
    }
    return undefined;
  }, [activeTab, snapshot?.changes, logDetail]);

  /**
   * The include checkboxes track change blocks; both hunk-level writes act on
   * whole hunks, so only hunks whose every block is included are written.
   *
   * Direction-free on purpose: the same plan answers 「暂存这些块」 on a worktree tab
   * and 「取消暂存这些块」 on a staged tab, because in both cases an excluded block
   * means "leave this hunk where it is". A second plan for the reverse direction
   * would be a second source of truth for one checkbox column.
   */
  const stagingPlan = useMemo(() => {
    if (!aligned) return { hunks: [] as number[], partial: 0 };
    const hunks: number[] = [];
    let partial = 0;
    for (const hunk of aligned.hunks) {
      let included = 0;
      for (let block = hunk.changeStart; block < hunk.changeStart + hunk.changeCount; block += 1) {
        if (!excluded.has(block)) included += 1;
      }
      if (included === 0) continue;
      if (included === hunk.changeCount) hunks.push(hunk.index);
      else partial += 1;
    }
    return { hunks, partial };
  }, [aligned, excluded]);

  // The tab scope's capabilities read from the one capability table (2.9.1);
  // each consumer below asks for the axis it actually means instead of
  // re-deriving "is this a worktree tab". `worktreeTab` itself survives only for
  // the .gitignore entry, whose condition is about the worktree scope per se
  // (a staged row cannot structurally be untracked).
  const worktreeTab = activeTab?.kind === 'worktree';
  // With no active tab there is no diff and no consumer of this read — the
  // toolbar, menus and views all render only under a non-null activeTab.
  const scope = activeTab ? tabScope(activeTab) : stageScope('worktree');

  // ── Inline edit (DESIGN.md 2.3 row ⑨) ───────────────────────────────────────
  // The editor's *existence* lives in `store/editorStore` and its text in the panel,
  // so this component owns only the topology: which tabs have an editor, which one is
  // on screen, and what happens to the other one when the user closes something.
  const editors = useEditorStore((state) => state.editors);
  // Every tab in this repository with an editor, in strip order — **not** limited to
  // `visibleTabs`. A tab opened elsewhere and switched away from still holds text;
  // rendering it (hidden) is what keeps that text alive. `editors` alone would lose
  // the path/repo for a tab the store no longer has, so the join goes through `tabs`.
  const editTabs = useMemo(() => {
    if (Object.keys(editors).length === 0) return [];
    return tabs.filter((tab) => tab.repoId === repoId && editors[tab.id] !== undefined);
  }, [tabs, repoId, editors]);
  // The dirty state is read from the subscribed `editors` object rather than through
  // `editorOf()`/`isEditorDirty()`: those read `getState()` at call time, which is a
  // snapshot of a different render, so a panel that just became dirty would keep an
  // unrepainted dot (and a stale ✎) until something else re-rendered this component.
  const activeEditor = activeTab ? editors[activeTab.id] : undefined;
  const editActive = activeEditor !== undefined;
  const activeEditDirty = activeEditor?.dirty === true;
  // Closing an edit is the reverse of opening one: the panel confirms its own discard,
  // so this path never reaches `lib/editGuard` — the tab stays open either way.
  const closeEditor = useCallback((tabId: string) => {
    useEditorStore.getState().close(tabId);
  }, []);
  const toggleEdit = useCallback(
    (tab: DiffTab) => {
      const store = useEditorStore.getState();
      if (store.editors[tab.id]) {
        closeEditor(tab.id);
        return;
      }
      // The capability table answers before the panel is created (D85): an editor that
      // opens and then refuses is a dead end, whereas a greyed ✎ with a hint says the
      // same thing before the click.
      if (!tabScope(tab).editable) return;
      store.open(tab.id, tab.repoId, tab.path);
    },
    [closeEditor],
  );
  // The single door for this file's close lanes. `onConfirmed` runs the store action
  // because a prompted close answers synchronously with `cancelled` and acts later —
  // code after the return value would run before the user has answered.
  //
  // It dispatches the lane's *own* bulk action rather than looping `closeTab`: the
  // resolver's set is deliberately the same one each action computes
  // (`otherTabIds` ↔ `closeOthers`, `repoTabIds` ↔ `closeAll`), and closing a sweep
  // one tab at a time would push a back/forward visit for every transient auto-landing
  // (`diffStore.closeTab` records the tab it lands on as a visit). A sweep the user
  // never watched should not appear in the trail they navigate with ←.
  const closeTabsGuarded = useCallback(
    (request: CloseRequest, subjectId: string | null) => {
      guardedClose({
        request,
        subjectId,
        scopeRepo: repoId,
        modal,
        notify: message,
        translate: t,
        onConfirmed: () => {
          if (request === 'tab-all') closeAll(repoId);
          else if (request === 'tab-others' && subjectId) closeOthers(subjectId);
          else if (subjectId) closeTab(subjectId);
        },
      });
    },
    [repoId, modal, message, t, closeTab, closeOthers, closeAll],
  );
  // One Esc handler for every open editor of this repository, deliberately bound over
  // `document` rather than the panel: the panel stops its own Esc (`scope: 'component'`
  // in `lib/shortcuts.ts`) but only while it holds focus, and the ✎ button, the tab
  // strip and the header all sit outside it. `editTargetOf` is what keeps this from
  // stealing Esc from a real text field — clicking the ✎ leaves focus on a button,
  // where a keystroke must still reach the panel.
  useEffect(() => {
    if (editTabs.length === 0) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      if (editTargetOf(event.target)) return;
      const shown = editTabs.find((tab) => tab.id === activeTab?.id);
      if (!shown) return;
      event.preventDefault();
      closeEditor(shown.id);
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [editTabs, activeTab, closeEditor]);


  /**
   * Hunk-grain write core (2.9.1), the sibling of `stageLineRefs` below. Both
   * directions are one operation on one operand — the include column — so they
   * share this funnel, and the funnel is what makes the direction impossible to
   * forget.
   *
   * The dispatch is keyed on `direction`, never hardcoded: the guard above reads
   * `hunkStagable` (= `hunkWritable && direction !== null`), which is true for the
   * staged tab as well as the worktree tab. A hardcoded `stageHunks` behind that
   * guard would send the *stage* command the HEAD-vs-index hunk indices read off a
   * staged tab — different pairs, same integer space — so the engine's stale check
   * would be the only thing between that click and the wrong hunks in the index.
   * The literal command types stay inline for the same reason `stageLineRefs`
   * keeps them: spreading a computed `type` widens `dispatch`'s result to the whole
   * union.
   *
   * Only the unstage direction clears the exclusions, and only after the write
   * landed (see `diffStore.resetExcluded` for the renumbering). Clearing before the
   * dispatch would blank the column the user is looking at even when the engine
   * refuses and nothing moves.
   *
   * The two viewer options travel with the indices because hunk numbers are
   * *positions in a recomputation*: the engine rediffs at the context and
   * whitespace strategy it is told and then reads `hunks` off that result, so
   * sending the render's values is what makes click number n mean the region the
   * user pointed at. Omitting them would let the engine default to context 3 /
   * strict whitespace while the pane is showing e.g. context 20 — a two-hunk
   * screen becoming a one-hunk index space, in which every index is still in
   * range and therefore nothing can be reported as stale. The engine refuses a
   * lenient view whose partition differs (`stage.whitespace_display_mismatch`)
   * rather than adopting a diff that hides part of the change; that refusal is
   * the backstop, not the plan, so the values are sent here too. The reads above
   * already send the same pair, which is the only reason the two agree.
   */
  const runHunkWrite = useCallback(async () => {
    if (!repoId || !activeTab) return;
    const scope = tabScope(activeTab);
    if (!scope.hunkStagable || writing) return;
    const direction = scope.direction;
    if (direction === null) return;
    const { hunks } = stagingPlan;
    if (hunks.length === 0) return;
    const copy = STAGE_DIRECTION_COPY[direction];
    setWriting(true);
    try {
      const next =
        direction === 'stage'
          ? await api.dispatch({
              type: 'stageHunks',
              repoId,
              path: activeTab.path,
              hunks,
              context: renderContext,
              strategy: settings.whitespace,
            })
          : await api.dispatch({
              type: 'unstageHunks',
              repoId,
              path: activeTab.path,
              hunks,
              context: renderContext,
              strategy: settings.whitespace,
            });
      useAppStore.getState().applySnapshot(next);
      message.success(t(copy.hunkDoneKey, { count: hunks.length }));
      if (direction === 'unstage') {
        const dropped = useDiffStore.getState().resetExcluded(activeTab.id);
        // The count is the whole point of the notice: an unexplained reset reads as
        // the app forgetting the user's clicks, which is exactly what it did — and
        // the next write would have meant something else by those clicks.
        if (dropped > 0) message.info(t('diff.exclusionsResetAfterUnstage', { count: dropped }));
      }
      window.dispatchEvent(new CustomEvent('ag:log-refresh'));
      setRefreshNonce((value) => value + 1);
    } catch (failure) {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    } finally {
      setWriting(false);
    }
  }, [repoId, activeTab, writing, stagingPlan, renderContext, settings.whitespace, message, t]);

  const toggleLine = useCallback(
    (side: 'left' | 'right', line: number, modifiers?: LineModifiers) => {
      // Line writes are the writable scopes' affordance (worktree stages, staged
      // unstages); commit and stash tabs are viewers.
      if (!activeTab || !tabScope(activeTab).lineWritable) return;
      // One functional update per click: `selectLine` reads the PREVIOUS keys,
      // anchor and last range together, which is exactly the state pairing the
      // Shift rules depend on (see the state declaration for why one cell).
      setLineSelection((previous) =>
        selectLine({
          ordered: orderedSelectable,
          current: previous.keys,
          state: previous.state,
          target: { side, line },
          // A missing modifier object means an activation without modifiers
          // (keyboard path callers that predate the parameter, programmatic
          // calls): same semantics as a plain click, per DESIGN.md 2.9.1.
          modifiers: modifiers ?? { shift: false, additive: false },
        }),
      );
    },
    // `activeTab` whole, not `activeTab?.kind`: the guard's scope read now
    // consults the baseline too, and a memo keyed on the kind alone would keep
    // handing out a line-toggling callback after a re-aim made this tab
    // read-only.
    [activeTab, orderedSelectable],
  );

  /**
   * 「还原此 Hunk」 (DESIGN.md D101): hand one clicked hunk to the engine and tidy up
   * after the arm that wrote. The conversation itself — dispatch, refusals, the
   * staged-overlap confirmation, the result line — is in `revertHunk.tsx`; this is
   * only the pane's half, and it is a callback on that module rather than store
   * calls inside it because the states below are this component's.
   *
   * Which three states a worktree write invalidates, and why each is cleared:
   *
   * - **Line selection.** The revert rewrites HEAD's bytes over the hunk's ranges, so
   *   every worktree line number below them shifts. `runHunkWrite` and
   *   `stageLineRefs` hand the same problem to `resetExcluded` plus a refetch; a line
   *   selection has the same dependency on line numbers and no reconciler, so the
   *   anchor and keys go (the same reset the baseline re-aim performs above).
   * - **Include column.** Same reasoning as the unstage arm of `runHunkWrite`, one
   *   direction removed: the reverted hunk and every block after it is renumbered, so
   *   a tick that meant "leave block 4 alone" now addresses a different block.
   *   `diffStore.resetExcluded`'s own doc records that renumbering.
   * - **The rendered diff.** Refetched, not patched.
   *
   * The two refresh events are not interchangeable, and neither is
   * `applySnapshot`: the router already emits `ShellEvent::Snapshot` for the `Done`
   * arm (`core/src/app/router.rs revert_hunks`) and `App.tsx` applies it, so a second
   * application here would be a second authority over the same snapshot.
   * `ag:diff-refresh` re-reads THIS pane (the file changed; HEAD did not, so a
   * repository-wide refresh would re-read every pane for one file's new bytes), and
   * `ag:log-refresh` keeps the working-tree row badges honest, the same pairing
   * `runHunkWrite` ends with.
   */
  const runHunkRevert = useCallback(
    async (hunkIndex: number) => {
      if (!repoId || !activeTab || writing) return;
      if (!tabScope(activeTab).hunkRevertable) return;
      setWriting(true);
      try {
        await revertHunks({
          ui: { message, modal },
          t,
          repoId,
          path: activeTab.path,
          hunks: [hunkIndex],
          context: renderContext,
          strategy: settings.whitespace,
          // The token the hunks on screen were computed from (`FileDiffDto`), so the
          // engine can tell "your index is in range" apart from "the file is still
          // the bytes you clicked in". Absent when the read had no worktree bytes to
          // vouch for, which is the engine's cue to fall back to the range check.
          viewedToken: diff?.worktreeToken,
          onWritten: () => {
            setLineSelection(emptyLineSelection);
            const dropped = useDiffStore.getState().resetExcluded(activeTab.id);
            // Same honest tail as the unstage lane: the ticks are gone and the number
            // is the difference between "the app told me" and "the app forgot".
            if (dropped > 0) message.info(t('diff.exclusionsResetAfterRevert', { count: dropped }));
            window.dispatchEvent(new CustomEvent('ag:log-refresh'));
            window.dispatchEvent(new CustomEvent('ag:diff-refresh'));
          },
        });
      } finally {
        // Held across the confirmation dialog, which is why `revertHunks` resolves
        // only when that dialog is gone — see its module doc.
        setWriting(false);
      }
    },
    [repoId, activeTab, writing, diff?.worktreeToken, renderContext, settings.whitespace, message, modal, t],
  );

  /**
   * The split band's adopt-left arrow (DESIGN.md 2.3, 2.11.4, D183): one change
   * block, the left side's content written into the right. The click points at a
   * block but the engine's write grain is the whole hunk the block sits in, so
   * the label names the hunk (the `diff.adoptLeft*` copy) and this sends exactly
   * `[hunkIndex]` — the block is the user's *intent*, the hunk is the write.
   *
   * The arrow rides every change block, including the two kinds where one side
   * is empty. That is not a courtesy: on a pure insertion the left side is empty
   * and "write the left here" is precisely the deletion of those added lines; on
   * a pure deletion the left holds the removed lines and "write the left here"
   * restores them. Both are the same hunk write these arms already do, so the
   * empty side is a target rather than the absence of one (D164 §③ said the
   * opposite and is superseded here).
   *
   * No new engine arm: the direction already decides which existing lane runs.
   *
   * - **Worktree tab** (`direction === 'stage'`, left=HEAD, right=worktree):
   *   "use the left side here" is HEAD's bytes going back into the working file,
   *   which is precisely D101's revert — so it hands the hunk to `runHunkRevert`
   *   and inherits that lane's guards and cleanup wholesale. The unsaved-buffer
   *   refusal is applied by `adoptHint` disabling the arrow, so this path never
   *   fires under a dirty buffer.
   * - **Staged tab** (`direction === 'unstage'`, left=HEAD, right=index): the
   *   same words mean restoring HEAD's bytes into the index, i.e. an unstage of
   *   this hunk — the identical `unstageHunks` dispatch `runHunkWrite` sends, so
   *   it reuses that lane's unstage-arm cleanup. Like `runHunkWrite`, it ignores
   *   the editor buffer: an index write cannot land under a worktree buffer.
   *
   * The arrow is only rendered when the caller passes a callback (see
   * `adoptAllowed`), so a viewer scope never reaches this callback at all.
   */
  const runAdoptBlock = useCallback(
    async (hunkIndex: number) => {
      if (!repoId || !activeTab || writing) return;
      const scope = tabScope(activeTab);
      if (!scope.hunkStagable) return;
      if (scope.direction === 'stage') {
        await runHunkRevert(hunkIndex);
        return;
      }
      if (scope.direction !== 'unstage') return;
      setWriting(true);
      try {
        const next = await api.dispatch({
          type: 'unstageHunks',
          repoId,
          path: activeTab.path,
          hunks: [hunkIndex],
          context: renderContext,
          strategy: settings.whitespace,
        });
        useAppStore.getState().applySnapshot(next);
        message.success(t('diff.unstageHunksDone', { count: 1 }));
        // Same honest tail `runHunkWrite`'s unstage arm prints: the reverted
        // hunk renumbers the include column, so the ticks go and the count says
        // why (see diffStore.resetExcluded for the renumbering).
        const dropped = useDiffStore.getState().resetExcluded(activeTab.id);
        if (dropped > 0) message.info(t('diff.exclusionsResetAfterUnstage', { count: dropped }));
        window.dispatchEvent(new CustomEvent('ag:log-refresh'));
        setRefreshNonce((value) => value + 1);
      } catch (failure) {
        const key = messageKeyOf(failure);
        message.error(t(key, { defaultValue: key }));
      } finally {
        setWriting(false);
      }
    },
    [repoId, activeTab, writing, runHunkRevert, renderContext, settings.whitespace, message, t],
  );

  // Whether the band arrow is a real write on THIS tab: a text diff (a binary
  // or image has no change block to adopt) on a scope whose direction writes
  // hunks. Its absence removes the button entirely — the same rule as the
  // include column, which `scope.includable` gates the same way.
  const adoptAllowed = diff?.status === 'text' && scope.hunkStagable && scope.direction !== null;
  // The arrow's promise: whose column is the left, and at what grain, per the
  // caller's scope (the worktree revert and the staged unstage land in
  // different places, so they cannot share one sentence). Three sentences per
  // scope, because the same click means three things depending on which side of
  // the block is empty (D183) — one sentence covering all three would have to
  // stop naming the effect, which is the half the user needs.
  const adoptStage = scope.direction === 'stage';
  const adoptLabel = !adoptAllowed
    ? undefined
    : adoptStage
      ? t('diff.adoptLeftWorktree')
      : t('diff.adoptLeftStaged');
  const adoptLabelAdd = !adoptAllowed
    ? undefined
    : adoptStage
      ? t('diff.adoptAddWorktree')
      : t('diff.adoptAddStaged');
  const adoptLabelDel = !adoptAllowed
    ? undefined
    : adoptStage
      ? t('diff.adoptDelWorktree')
      : t('diff.adoptDelStaged');
  // A refusal only exists for the worktree revert arm, for the row menu's own
  // reason: an unsaved buffer's stale bytes would land over the revert (the
  // staged unstage arm has no such conflict, so it never gets a hint here).
  const adoptHint =
    adoptAllowed && scope.direction === 'stage' && repoId && activeTab && isPathEditorDirty(repoId, activeTab.path)
      ? t('inlineEdit.blockRevertWhileDirty')
      : undefined;

  /**
   * Shared line-write core (2.12): the toolbar button (through
   * stageSelectedLines below), the row menu's Stage/Unstage Lines and Split
   * Chunks items, and the hover chip all funnel in here, so dispatch +
   * snapshot + refresh lives in one place. Callers resolve their own line set
   * first (selection keys vs. chunkSplit runs), this only writes. The direction
   * comes from the tab's scope (2.9.1): a worktree selection stages, a staged
   * selection unstages, and a read-only scope reaches no dispatch at all.
   *
   * Every caller may only hand in refs derived from a selection — and a
   * selection is a PROXY FOR CONTENT POSITION, not the content itself. Line
   * numbers are re-derived on every diff re-read, so before ANY dispatch the
   * refs are intersected with the current ordered selectable sequence
   * (`pruneSelection`, the one implementation of validity, shared with
   * `selectLine`). Stale refs that slipped through would stage the WRONG
   * LINES — the engine would refuse most of them via `stage.stale_selection`
   * (core session.rs), but a refusal after the write raced the re-read is
   * worse than never dispatching, so the UI checks first. The guard lives in
   * the funnel rather than in the toolbar path so the menu's line-stage and
   * split-chunk items cannot bypass it; chunkSplit-derived refs pass through it
   * unchanged today because chunkSplit iterates the same aligned rows (their
   * own unit tests pin that).
   */
  const stageLineRefs = useCallback(
    async (refs: StageLineRef[]) => {
      if (refs.length === 0) return;
      const { keys, dropped } = pruneSelection(
        orderedSelectable,
        new Set(refs.map((ref) => lineKey(ref))),
      );
      if (dropped > 0) {
        // Deliberately BEFORE the in-flight-write short-circuit below: a dispatch
        // blocked by a write already running must still show what this click's
        // selection actually contained, or the notice is lost forever.
        if (keys.size === 0) {
          // Nothing would be written — say so with the engine's own stale
          // vocabulary: the selection addresses nothing any more, refresh and
          // select again. Silent return here would leave the user watching a
          // selection that refuses to do anything, with no clue why.
          message.warning(t('stage.stale_selection'));
          return;
        }
        // Non-empty after the prune: the write proceeds, but the user learns
        // N lines did NOT ride along — silence would imply they were staged.
        message.info(t('stage.lines_pruned', { count: dropped }));
      }
      const validRefs: StageLineRef[] = [];
      for (const ref of refs) {
        if (keys.has(lineKey(ref))) validRefs.push(ref);
      }
      if (!repoId || !activeTab || writing) {
        return;
      }
      const direction = tabScope(activeTab).direction;
      if (direction === null) {
        return;
      }
      const copy = STAGE_DIRECTION_COPY[direction];
      setWriting(true);
      try {
        // The literal command types keep `dispatch` inferring the right result
        // arm; spreading a computed `type` would widen to the whole union.
        const next =
          direction === 'stage'
            ? await api.dispatch({ type: 'stageLines', repoId, path: activeTab.path, lines: validRefs })
            : await api.dispatch({ type: 'unstageLines', repoId, path: activeTab.path, lines: validRefs });
        useAppStore.getState().applySnapshot(next);
        message.success(t(copy.doneKey, { count: validRefs.length }));
        // Full reset, keys AND anchor: the refreshNonce below re-reads the
        // diff, and an anchor pointing into the old numbering would make the
        // next Shift extend from a line the new diff may not even offer.
        setLineSelection(emptyLineSelection);
        // Same renumbering as `runHunkWrite`, and the grain does not matter: an
        // unstage at EITHER grain shrinks the HEAD-vs-index comparison a staged
        // tab renders, so exclusion positions address different blocks
        // afterwards. See `diffStore.resetExcluded`.
        if (direction === 'unstage') {
          const dropped = useDiffStore.getState().resetExcluded(activeTab.id);
          if (dropped > 0) message.info(t('diff.exclusionsResetAfterUnstage', { count: dropped }));
        }
        window.dispatchEvent(new CustomEvent('ag:log-refresh'));
        setRefreshNonce((value) => value + 1);
      } catch (failure) {
        const key = messageKeyOf(failure);
        message.error(t(key, { defaultValue: key }));
      } finally {
        setWriting(false);
      }
    },
    [repoId, activeTab, writing, message, t, orderedSelectable],
  );

  const stageSelectedLines = useCallback(async () => {
    if (selectedLines.size === 0) {
      return;
    }
    // A raw `key.split(':')` here minted `{ side: 'left', line: NaN }` operands
    // for foreign keys — an unsafe-int `pruneSelection` check exists precisely
    // so such keys are counted and dropped by the funnel's one criterion
    // instead of being silently pre-filtered (or crashing the dispatch).
    const refs: StageLineRef[] = [];
    for (const key of selectedLines) {
      const ref = parseLineKey(key);
      refs.push(ref ?? { side: 'left', line: Number.NaN });
    }
    await stageLineRefs(refs);
  }, [selectedLines, stageLineRefs]);

  /**
   * Hover text of the hunk-write button, direction-aware because the button is.
   *
   * The first arm explains an *absence*, and which absence it is a scope fact
   * rather than a guess. Two of them look the same on screen and differ in the fix:
   * a commit/stash/staged tab is a different comparison entirely
   * (`HUNK_WRITE_UNSUPPORTED_SCOPE`), while a worktree tab aimed away from HEAD
   * shows the working tree with the wrong left column — the pair the write projects
   * is not the pair on screen (`offBaseline`, lib/stageScope.ts). Naming the other
   * pair is the point there, because re-aiming the baseline is the fix and the
   * generic sentence hides it.
   *
   * The last two arms are operand facts and read the direction's copy: "nothing
   * fully included" and "some hunks stay behind" mean the opposite thing per
   * direction, and the second one is the sentence that makes the hunk/line grain
   * trade-off legible (`diff.stageHunksPartial` / `diff.unstageHunksPartial`).
   */
  const stageHint = !scope.hunkStagable
    ? t(scope.offBaseline ? 'diff.baselineStagingOnlyHint' : HUNK_WRITE_UNSUPPORTED_SCOPE)
    : scope.direction === null
      ? undefined
      : stagingPlan.hunks.length === 0
        ? t(STAGE_DIRECTION_COPY[scope.direction].hunkNoneKey)
        : stagingPlan.partial > 0
          ? t(STAGE_DIRECTION_COPY[scope.direction].hunkPartialKey)
          : undefined;
  // The ✎ hint, same honest-disabled style as `stageHint` two lines above. Only the
  // two conditions a user can act on: a scope the engine will not hand over at all
  // (commit/staged/stash — the row ⑨ edit is a *worktree* write, see the `editable`
  // axis of `lib/stageScope`), and an editor already open on this tab, where the
  // button's job is to put it away. A dirty open editor is deliberately *not*
  // explained here: closing it is the panel's own confirm, and a toolbar tooltip that
  // warned about it would duplicate a dialog the user is about to see.
  const editHint = !scope.editable
    ? t('inlineEdit.blockNotWorktree')
    : editActive
      ? t('inlineEdit.title')
      : undefined;

  /**
   * Row-crossing gate for the hover chip, called from the container's existing
   * delegated mousemove. Identical rows keep the ref and skip the state write —
   * that is the whole no-re-render-on-mousemove guarantee (§3 performance
   * budget: a large diff must not re-render per mousemove). No measurement
   * happens here; layout reads live in the measurement effect below.
   */
  const armHoverRow = (row: number) => {
    if (hoverRowArmRef.current === row) return;
    hoverRowArmRef.current = row;
    setHoverRow(row);
  };

  /**
   * Collapse the chip and re-arm the gate (brief DD-3 §2.3 滚动/离开容器必须收起).
   * Resetting the ref as well matters: without it the next mousemove inside the
   * same row is swallowed by the cross-row gate and the chip would never return.
   * Mousemove fires again as soon as the pointer moves, so recovery needs no
   * extra listener.
   */
  const dismissHoverChip = () => {
    if (hoverRowArmRef.current === -1) return;
    hoverRowArmRef.current = -1;
    setHoverRow(-1);
  };

  /**
   * Where the chip sits: the box of the LAST selected row (DD-3 §2.3 选中区末行),
   * measured from the live DOM. Layout reads happen here — inside a render
   * effect, once per trigger — and never on the mousemove path.
   *
   * Rects rather than `offsetTop`: the chip's positioning parent is the
   * `.ag-diff-content` wrapper, but the scrolling element is the view *inside*
   * it (app.css `.ag-diff-view { overflow: auto }`), so rows do move
   * relative to the wrapper and only a `getBoundingClientRect` difference is
   * scroll-correct. The box (not a bare top) keeps the chip inside the diff: an
   * anchor clipped by the wrapper's edge fails `anchorTopInView` and hides the
   * chip (测不到就不显示), and matching the chip to the row height means a short
   * row cannot push a fixed-height chip over the bottom edge.
   */
  useEffect(() => {
    if (!hoverStageVisible({ direction: scope.direction, writing, loading, selectedCount: selectedLines.size, pointerInRows: hoverRow >= 0 })) {
      setHoverStageBox(null);
      return;
    }
    const row = lastSelectedRow(aligned?.rows ?? [], selectedLines);
    const wrapper = diffContentRef.current;
    if (row === null || !wrapper) {
      setHoverStageBox(null);
      return;
    }
    const element = wrapper.querySelector<HTMLElement>(`[data-diff-row="${row}"]`);
    if (!element) {
      setHoverStageBox(null);
      return;
    }
    const wrapperRect = wrapper.getBoundingClientRect();
    const rowRect = element.getBoundingClientRect();
    const top = anchorTopInView(rowRect.top - wrapperRect.top, rowRect.height, wrapper.clientHeight);
    setHoverStageBox(top === null ? null : { top, height: rowRect.height });
  }, [aligned, selectedLines, scope.direction, writing, loading, hoverRow]);

  /**
   * Patch for a tab's *scope*, not only its visible path: the commit route already
   * returns the whole commit (2.14.3 复制补丁 copies what would be sent to a
   * reviewer), and `stashPatch` is deliberately its twin — the tracked half plus
   * the untracked additions, so a patch exported from a stash tab re-applies as
   * the entry's full content rather than a partial of one file. The staged route
   * exports HEAD-vs-index (2.9.1): a staged tab showing index content whose
   * export carried worktree content would be a confidently wrong file.
   */
  const fetchPatch = async (tab: DiffTab) => {
    if (!repoId) return null;
    if (tab.kind === 'commit') {
      return api.dispatch({ type: 'commitPatch', repoId, id: tab.commitId, strategy: settings.whitespace });
    }
    if (tab.kind === 'stash') {
      return api.dispatch({ type: 'stashPatch', repoId, id: tab.stashId, strategy: settings.whitespace });
    }
    if (tab.kind === 'staged') {
      return api.dispatch({ type: 'stagedPatch', repoId, paths: [tab.path], strategy: settings.whitespace });
    }
    return api.dispatch({ type: 'worktreePatch', repoId, paths: [tab.path], strategy: settings.whitespace });
  };

  const copyPatch = async (tab: DiffTab | null = activeTab) => {
    if (!repoId || !tab) return;
    try {
      const patch = await fetchPatch(tab);
      if (!patch) return;
      if (!patch.text.trim()) {
        message.info(t('diff.patchEmpty'));
        return;
      }
      const ok = await copyTextSafe(patch.text);
      if (ok) message.success(t('diff.copyPatchDone'));
      else message.error(t('context.copyFailed'));
    } catch (failure) {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    }
  };

  const savePatch = async (tab: DiffTab | null = activeTab) => {
    if (!repoId || !tab) return;
    try {
      const patch = await fetchPatch(tab);
      if (!patch) return;
      if (!patch.text.trim()) {
        message.info(t('diff.patchEmpty'));
        return;
      }
      const name = `${tab.path.split('/').pop() || 'changes'}.patch`;
      let path: string | null = null;
      if (isTauri()) {
        path = await pickSavePath(name);
        // Cancel means "do nothing": the download fallback is for non-shell runs only.
        if (!path) return;
      }
      const outcome = await saveTextFile(path, patch.text, name);
      if (outcome === 'saved') message.success(t('patch.saved'));
      else if (outcome === 'downloaded') message.info(t('patch.savedFallback'));
      else message.error(t('patch.saveFailed'));
    } catch (failure) {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    }
  };

  useEffect(() => {
    const onStage = () => void runHunkWrite();
    // The shortcut guards the scope like the toolbar button does: turning blame on
    // for a stash tab would light the toggle with nothing to show.
    const onBlame = () => {
      if (activeTab && !tabScope(activeTab).blameable) return;
      setBlameOn((value) => !value);
    };
    window.addEventListener('ag:stage-included-hunks', onStage);
    window.addEventListener('ag:toggle-blame', onBlame);
    return () => {
      window.removeEventListener('ag:stage-included-hunks', onStage);
      window.removeEventListener('ag:toggle-blame', onBlame);
    };
  }, [runHunkWrite, activeTab]);

  // The ✎ row's state for one tab (DESIGN.md 2.3 row ⑨). The row itself is built by
  // `diffMenus.editFileItem` — the same builder the file-level menu uses — because the
  // honest-disabled condition must not drift between the tab menu, the header menu and
  // the non-text file menu: a row enabled in one menu and greyed in another for the same
  // file is the lie DESIGN.md 4.10 forbids. This closure only supplies the two facts
  // `diffMenus` deliberately does not import: the open state, which lives in
  // `store/editorStore`, and the toggle itself.
  const editMenuState = (tab: DiffTab): EditMenuState => ({
    open: editors[tab.id] !== undefined,
    onToggle: () => toggleEdit(tab),
  });
  const editMenuRow = (tab: DiffTab): MenuEntry =>
    editFileItem({ translate: t, scope: tabScope(tab), state: editMenuState(tab) });

  // The 缺口二 row, built through the shared `detachItem` so the tab menu, the blank
  // menu, the ⚙ menu and the commit-options menu state the same availability (and the
  // browser-preview refusal in the same words) for the same file.
  const detachMenuRow = (): MenuEntry =>
    detachItem({ translate: t, state: detachMenuState({ notify: message, translate: t }) });

  const tabMenu = (tab: DiffTab): MenuEntry[] => [
    item({
      id: 'close',
      label: t('diff.closeTab'),
      shortcut: 'Ctrl+W',
      onSelect: () => closeTabsGuarded('tab-menu', tab.id),
    }),
    item({ id: 'close-others', label: t('diff.closeOthers'), onSelect: () => closeTabsGuarded('tab-others', tab.id) }),
    item({ id: 'close-all', label: t('diff.closeAll'), onSelect: () => closeTabsGuarded('tab-all', null) }),
    separator(),
    item({ id: 'copy-path', label: t('diff.copyPath'), onSelect: () => void copyTextSafe(tab.path) }),
    item({ id: 'reveal', label: t('context.reveal'), onSelect: () => repoId && void api.repoReveal(repoId, tab.path).catch(() => undefined) }),
    // 2.14.4: the editor opens the file in the worktree, which for a commit- or
    // stash-scope tab is the same path today rather than the historical blob.
    item({
      id: 'editor',
      label: t('context.openEditor'),
      onSelect: () => repoId && openExternal(repoId, tab.path),
    }),
    // Row ⑨ sits beside the external editor because the two answer one question — "let
    // me change this file" — and the menu is where a user who cannot find the ✎ looks.
    editMenuRow(tab),
    item({ id: 'history', label: t('diff.fileHistory'), onSelect: () => openDialog({ kind: 'fileHistory', path: tab.path }) }),
    item({
      id: 'blame',
      label: t('diff.annotateBlame'),
      checked: blameOn,
      // Greyed out rather than hidden: the option is a viewer toggle the user is
      // looking for by name, and the hint says why this scope cannot answer.
      disabled: !tabScope(tab).blameable,
      hint: tabScope(tab).blameable ? undefined : t('diff.blameUnsupportedScope'),
      onSelect: () => setBlameOn((value) => !value),
    }),
    // The tab menu carries the row too because it is reachable on a tab whose
    // content has no text lines at all (binary / oversized / image), and the
    // file-level menu of those tabs already offers it — the same file must not
    // have one menu that can open the editor and one that cannot (diffMenus.ts).
    threeWayItem({
      translate: t,
      scope: tabScope(tab),
      onOpen: () => openDialog({ kind: 'threeWayStage', path: tab.path }),
    }),
    separator(),
    item({ id: 'copy-patch', label: t('diff.copyPatch'), onSelect: () => void copyPatch(tab) }),
    item({ id: 'save-patch', label: t('diff.savePatch'), onSelect: () => void savePatch(tab) }),
    separator(),
    detachMenuRow(),
  ];

  // 三个视图选择器的条目只写这一份：工具条上直接打开的菜单与「更多」
  // 里的子菜单读同一组条目（同一 checked / onSelect）。窄宽下被 @container
  // 收起的只是入口，选项与状态不会和宽屏分叉。
  const viewModeEntries = (): MenuEntry[] => [
    item({
      id: 'side',
      label: t('diff.sideBySide'),
      checked: settings.viewMode === 'side',
      onSelect: () => patchDiff({ viewMode: 'side' }),
    }),
    item({
      id: 'unified',
      label: t('diff.unified'),
      checked: settings.viewMode === 'unified',
      onSelect: () => patchDiff({ viewMode: 'unified' }),
    }),
  ];

  const whitespaceEntries = (): MenuEntry[] =>
    WHITESPACE_OPTIONS.map(([value, key]) =>
      item({
        id: value,
        label: t(key),
        checked: settings.whitespace === value,
        onSelect: () => patchDiff({ whitespace: value }),
      }),
    );

  const highlightEntries = (): MenuEntry[] =>
    HIGHLIGHT_OPTIONS.map(({ value, key }) =>
      item({
        id: value,
        label: t(key),
        checked: settings.highlight === value,
        onSelect: () => patchDiff({ highlight: value }),
      }),
    );

  const viewModeMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, viewModeEntries());
  };

  const whitespaceMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, whitespaceEntries());
  };

  const highlightMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, highlightEntries());
  };

  /** 「更多」：窄宽下被工具条收起的入口仍从这里到达，宽屏也能用。
   *  - T7（≤602px 容器）整组收起的导航组四个按钮（上一处 / 下一处改动、
   *    后退 / 前进）也从这里到达，与工具条共用同一个 goToHunk 与
   *    navBack(repoId) / navForward(repoId)；禁用条件也逐字相同。
   *  - 三个视图选择器保留完整 checked 状态；
   *  - blame 与内联编辑（5.4 的「批注与编辑」组在 ≤576px 整组收起时靠这里
   *    可达，与工具条同一条 setBlameOn / editFileItem 路径，不另写判定）；
   *  - annotate 步进只在轨迹真的存在时出现，与工具条上的两个按钮走同一个
   *    applyAnnotateTarget。 */
  const moreMenu = (anchor: HTMLElement) => {
    const trailRows: MenuEntry[] =
      blameOn && annotateTrail && annotateTrail.steps.length > 0
        ? [
            separator(),
            item({
              id: 'more-annotate-back',
              label:
                annotateBackTarget === null
                  ? t('diff.annotateBackDisabled')
                  : annotateBackTarget.type === 'origin'
                    ? t('diff.annotateReturnOrigin')
                    : t('diff.annotateBackTo', { hash: shortHash(annotateBackTarget.stop.id) }),
              disabled: annotateBackTarget === null,
              onSelect: () => applyAnnotateTarget(annotateBackTarget),
            }),
            item({
              id: 'more-annotate-forward',
              label:
                annotateForwardTarget?.type === 'step'
                  ? t('diff.annotateForwardTo', { hash: shortHash(annotateForwardTarget.stop.id) })
                  : t('diff.annotateForwardDisabled'),
              disabled: annotateForwardTarget?.type !== 'step',
              onSelect: () => applyAnnotateTarget(annotateForwardTarget),
            }),
          ]
        : [];
    const annotateRows: MenuEntry[] = activeTab
      ? [
          separator(),
          item({
            id: 'more-blame',
            label: t('diff.annotateBlame'),
            checked: blameOn,
            disabled: !tabScope(activeTab).blameable,
            hint: tabScope(activeTab).blameable ? undefined : t('diff.blameUnsupportedScope'),
            onSelect: () => setBlameOn((value) => !value),
          }),
          editFileItem({
            translate: t,
            scope: tabScope(activeTab),
            state: editMenuState(activeTab),
          }),
        ]
      : [];
    openMenuForAnchor(anchor, [
      item({ id: 'more-view-mode', label: t('diff.viewMode'), children: viewModeEntries() }),
      item({ id: 'more-whitespace', label: t('diff.whitespace'), children: whitespaceEntries() }),
      item({ id: 'more-highlight', label: t('diff.highlight'), children: highlightEntries() }),
      ...annotateRows,
      ...trailRows,
      separator(),
      item({
        id: 'more-prev-hunk',
        label: t('diff.prevHunk'),
        disabled: !aligned || aligned.hunks.length === 0,
        onSelect: () => goToHunk(activeHunk <= 0 ? (aligned?.hunks.length ?? 1) - 1 : activeHunk - 1),
      }),
      item({
        id: 'more-next-hunk',
        label: t('diff.nextHunk'),
        disabled: !aligned || aligned.hunks.length === 0,
        onSelect: () => goToHunk(activeHunk + 1),
      }),
      separator(),
      item({
        id: 'more-nav-back',
        label: navBackTarget
          ? t('diff.navBackTo', { path: navBackTarget.entry.identity.path })
          : t('diff.navBack'),
        disabled: !navBackTarget,
        onSelect: () => navBack(repoId),
      }),
      item({
        id: 'more-nav-forward',
        label: navForwardTarget
          ? t('diff.navForwardTo', { path: navForwardTarget.entry.identity.path })
          : t('diff.navForward'),
        disabled: !navForwardTarget,
        onSelect: () => navForward(repoId),
      }),
    ]);
  };

  const gearMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, [
      item({
        id: 'blame',
        label: t('diff.annotateBlame'),
        checked: blameOn,
        disabled: !activeTab || !tabScope(activeTab).blameable,
        hint: activeTab && !tabScope(activeTab).blameable ? t('diff.blameUnsupportedScope') : undefined,
        onSelect: () => setBlameOn((value) => !value),
      }),
      separator(),
      item({
        id: 'show-whitespaces',
        label: t('diff.showWhitespaces'),
        checked: settings.showWhitespaces,
        onSelect: () => patchDiff({ showWhitespaces: !settings.showWhitespaces }),
      }),
      item({
        id: 'show-lines',
        label: t('diff.showLineNumbers'),
        checked: settings.showLineNumbers,
        onSelect: () => patchDiff({ showLineNumbers: !settings.showLineNumbers }),
      }),
      item({
        id: 'indent-guides',
        label: t('diff.showIndentGuides'),
        checked: settings.showIndentGuides,
        onSelect: () => patchDiff({ showIndentGuides: !settings.showIndentGuides }),
      }),
      item({
        id: 'soft-wrap',
        label: t('diff.softWrap'),
        checked: settings.softWrap,
        onSelect: () => patchDiff({ softWrap: !settings.softWrap }),
      }),
      item({
        id: 'collapse-unchanged',
        label: t('diff.collapseUnchanged'),
        checked: settings.collapseUnchanged,
        onSelect: () => patchDiff({ collapseUnchanged: !settings.collapseUnchanged }),
      }),
      separator(),
      item({
        id: 'align',
        label: t('diff.alignChanges'),
        checked: settings.alignChanges,
        onSelect: () => patchDiff({ alignChanges: !settings.alignChanges }),
      }),
      separator(),
      detachMenuRow(),
    ]);
  };

  /**
   * The revision the context bar anchors the diff to (2.6.3 上下文栏). Every scope
   * has one: HEAD for the worktree, the commit, and the stash entry's own commit
   * for a stash tab — showing HEAD there would imply the entry descends from the
   * current checkout, which it need not. The staged scope anchors on HEAD too
   * (it falls through below): HEAD is the comparison's left side there, so the
   * hash names exactly what the index is measured against.
   *
   * A worktree tab re-aimed at a revision anchors on THAT revision, and takes the
   * id from the engine's answer (`diff.base.resolvedOid`) rather than from the
   * tab's stored spec: the spec is a name that may resolve elsewhere after a
   * branch move or a rebase, the oid is the object this diff was actually
   * produced from (DESIGN.md 4.12 — a header may only print what the engine
   * measured). An index baseline has no id at all — the engine reports `None`
   * because an index is not an object — and inventing one is what the `disabled`
   * copy-hash arm below already refuses to do for an unborn HEAD.
   */
  const contextHash = (() => {
    if (!activeTab) return '';
    if (activeTab.kind === 'commit') return activeTab.commitId;
    if (activeTab.kind === 'stash') return activeTab.stashId;
    if (activeTab.kind === 'worktree') {
      // Only a resolved revision replaces HEAD here; `head` and `index`
      // baselines keep the checkout anchor, and a revspec whose answer has not
      // landed yet (loading, or a failed read) falls through to HEAD exactly as
      // it did before this feature — never to an empty anchor.
      if (activeTab.baseline.type === 'revspec' && diff?.base?.resolvedOid) {
        return diff.base.resolvedOid;
      }
    }
    return snapshot?.head ?? '';
  })();

  /**
   * The comparison-baseline control (DESIGN.md 2.3 「右侧 `Current version`
   * 决定对比基」) reads four values and delegates every judgement to
   * `lib/diffBaseline.ts`. The split matters: this component knows which tab is
   * open and whether a read is in flight, the lib knows what the bar is allowed to
   * claim about a baseline. The label is derived from the ENGINE's answer
   * (`diff.base`) whenever there is one — see `baselineHeading` for the three cases
   * where the stored request and the reported answer disagree and the answer wins.
   *
   * `diff.base` is only trusted on a worktree tab: it is filled by the aimable
   * `diff` read and absent for the staged/commit/stash reads (api/types.ts), and a
   * stale answer from a previous tab must never label a commit tab's header.
   */
  const storedBase = activeTab?.kind === 'worktree' ? activeTab.baseline : null;
  const reportedBase = activeTab?.kind === 'worktree' ? (diff?.base ?? null) : null;
  const baselineInfo = storedBase
    ? baselineHeading({
        stored: storedBase,
        label: activeTab?.kind === 'worktree' ? activeTab.baselineLabel : null,
        reported: reportedBase,
        headOid: snapshot?.head ?? null,
      })
    : null;
  /**
   * Hover text of the button: what clicking does, then which object the pair
   * starts from. The action leads because the label alone reads like a status —
   * this is the only place that says the value is selectable. The state sentence
   * (`baselineNotice`) deliberately stays out of here: it is already printed in the
   * bar beside the button, and a tooltip that repeats the sentence next to the
   * sentence is two reads of one string in a 32px bar.
   */
  const baselineTitle = baselineInfo
    ? `${t('diff.baselineButtonHint')}${baselineInfo.hash ? ` — ${baselineInfo.hash}` : ''}`
    : undefined;
  /**
   * The sentence printed left of the baseline button, or nothing.
   *
   * Two rules decide it, and they pull in opposite directions:
   * - The default pair (HEAD ↔ worktree) is what every other surface of this app
   *   shows, so a sentence explaining it is noise in a 32px bar whose subject is
   *   the path; the button reading HEAD is the whole story.
   * - A non-default baseline DOES need it: 「暂存区」 as a left column reads like the
   *   Staged tab, and a tag name reads like a history view. The note is the
   *   consequence — which pair is on screen, hence why staging is absent.
   *
   * A blame failure outranks both: that notice is a claim about the annotation
   * gutter, not about the baseline, and it must keep being printed while the button
   * also shows (2.9.7).
   */
  const baselineNotice = (() => {
    if (!baselineInfo || !storedBase) return null;
    if (blameOn && (blameError || blameUnavailable)) return t('diff.blameUnavailable');
    const aimed = reportedBase?.baseline ?? storedBase;
    if (sameBaseline(aimed, DEFAULT_BASELINE)) return null;
    return baselineInfo.noteKey ? t(baselineInfo.noteKey) : null;
  })();

  /** Label printed by the button; a ref name is data, so it is shown verbatim. */
  const baselineLabel = (() => {
    if (!baselineInfo) return '';
    if (baselineInfo.text) return baselineInfo.text;
    return t(baselineInfo.labelKey ?? 'diff.contextRight');
  })();

  /**
   * The menu of comparison targets (DESIGN.md 2.3). Two sections, in the order the
   * question is asked: first the pair the staging area is defined by, because that
   * is where the user came from and re-aiming back is the escape hatch from every
   * read-only baseline; then the revisions, which are the convenience list from the
   * Log's own branch tree (one listing per repository, so a target can never be
   * offered that the Log does not show) plus the free-text field for the specs no
   * listing produces.
   *
   * No `checked` marks: a 400-tag repository would be a column of noise, and a
   * checkmark claims a *state* while these rows are actions ("compare against
   * this"). The current target is already printed on the button the menu opened
   * from. Rows therefore stay plain `menuitem`s, which also keeps arrow-key
   * navigation and typeahead over the whole list.
   */
  const baselineMenu = (tab: DiffTab): MenuEntry[] => {
    const entries: MenuEntry[] = [
      item({
        id: 'base-head',
        label: t('commit.head'),
        onSelect: () => setWorktreeBaseline(tab.id, { type: 'head' }),
      }),
      item({
        id: 'base-index',
        label: t('diff.baselineIndex'),
        // The one row whose meaning is genuinely unclear from its noun: the index is
        // on the LEFT here, which is the opposite of what the Staged tab shows. The
        // note is the same sentence the button's tooltip uses, so the two surfaces
        // cannot explain it differently.
        hint: t('diff.baselineIndexNote'),
        onSelect: () => setWorktreeBaseline(tab.id, { type: 'index' }),
      }),
      separator(),
    ];
    for (const group of baselineOptionGroups(branchTree)) {
      // Section headings are disabled rows — the shape the Log's branch menu uses
      // for the same three groups, and ContextMenu's typeahead skips disabled
      // entries, so a heading can never be "typed into".
      entries.push(item({ id: `group-${group.labelKey}-${group.labelValue ?? ''}`, label: baselineGroupHeading(group, t), disabled: true }));
      for (const option of group.options) {
        entries.push(
          item({
            id: `base-${option.spec}`,
            // A ref name is data: shown verbatim, never translated or shortened.
            label: option.name,
            // The spec is the ambiguity-free spelling actually sent to git
            // (`refs/tags/…`); the title makes that visible without lengthening a
            // row that is already a name.
            hint: option.spec === option.name ? undefined : option.spec,
            onSelect: () =>
              setWorktreeBaseline(tab.id, revisionOptionToBaseline(option), option.name),
          }),
        );
      }
    }
    entries.push(
      item({
        id: 'base-other',
        label: t('diff.baselineOther'),
        onSelect: () => openDialog({ kind: 'diffBaseline', repoId: tab.repoId, path: tab.path }),
      }),
    );
    return entries;
  };

  /**
   * The branch tree is the Log's state, and the Diff is reachable without the Log
   * ever having been opened (opening a diff from the Changes list is the common
   * route). Loading it on the first menu open keeps the menu honest — the moment a
   * user asks for a target is the moment the listing is worth reading — while
   * `branchLoading` stops a second dispatch when the menu is opened twice in a row.
   * A failure leaves the tree null, and the menu keeps working with its structural
   * rows plus the free-text field.
   */
  const openBaselineMenu = (anchor: HTMLElement, tab: DiffTab) => {
    if (!branchTree && !branchLoading && repoId) void loadBranches(repoId).catch(() => undefined);
    openMenuForAnchor(anchor, baselineMenu(tab));
  };

  /**
   * The static right-hand note: what the left half is for a tab whose baseline is
   * NOT selectable. The three fixed scopes have three different baselines, so the
   * text is chosen per scope rather than defaulting to "current version" (2.6.3 /
   * 2.9.5 / 2.14.1). A worktree tab is absent from this decision by design: its
   * left half is a question the user answers (`baselineLabel` plus `baselineNotice`
   * above), and a second sentence here would be two wordings for one pair.
   *
   * The two fall-throughs below are therefore unreachable from the render today.
   * They are kept because this value is computed before the `!repo` / `!activeTab`
   * guards — removing them would trade an unused string for a nullable one, and a
   * future fixed-scope tab should print a sentence rather than a type error.
   */
  const contextNote = (() => {
    if (blameOn && (blameError || blameUnavailable)) return t('diff.blameUnavailable');
    if (!activeTab) return t('diff.contextRight');
    if (activeTab.kind === 'commit') {
      return t('diff.noticeReference', { hash: shortHash(activeTab.commitId) });
    }
    if (activeTab.kind === 'stash') {
      return activeTab.untracked ? t('diff.noticeStashUntracked') : t('diff.noticeStash');
    }
    if (activeTab.kind === 'staged') {
      return t('diff.noticeStaged');
    }
    return t('diff.contextRight');
  })();

  /**
   * Tab strip labels (2.6.3 / 2.9.5): the scope word plus the path, so a strip
   * mixing worktree, staged, commit and stash tabs of the same file stays
   * readable. "Staged" versus "Commit" (the worktree tab's word) must be
   * distinguishable at a glance: one file can hold both tabs open at once, and
   * clicking on the wrong title edits the opposite side of the index.
   */
  const tabLabel = (tab: DiffTab): string => {
    if (tab.kind === 'commit') {
      return t('diff.tabCommit', { hash: shortHash(tab.commitId), path: tab.path });
    }
    if (tab.kind === 'stash') {
      return t('diff.tabStash', { path: tab.path });
    }
    if (tab.kind === 'staged') {
      return t('diff.tabStaged', { path: tab.path });
    }
    return t('diff.tabWorktree', { path: tab.path });
  };

  /**
   * Hover text: the label plus the exact revision, which the label has no room for.
   * Both halves of the pair are spelled out whenever the pair is not the obvious
   * one — `staged` because a tab titled 「已暂存」 needs to say it is measured from
   * HEAD, and a re-aimed worktree tab because its left column is the only thing the
   * user changed, and a bare tag name reads like "show me that version" rather than
   * "compare that version with the working tree".
   *
   * The state words come from the catalog, not from literals: this is a tooltip in
   * the user's language, so 「暂存区」 must be the same noun the baseline menu and the
   * header button use. `HEAD` is the exception by DESIGN.md 4.12 — a name git itself
   * prints is data, and `commit.head` is that data in copy form. The old literal
   * `@ HEAD → index` was English product speech inside a Chinese UI.
   */
  const tabTitle = (tab: DiffTab): string => {
    if (tab.kind === 'commit') return `${tab.path} @ ${tab.commitId}`;
    if (tab.kind === 'stash') return `${tab.path} @ ${tab.stashId}`;
    if (tab.kind === 'staged') {
      return `${tab.path} @ ${t('commit.head')} → ${t('diff.baselineIndex')}`;
    }
    // The default pair is what every other surface of this app shows, so a suffix
    // explaining it would be noise on hover too (same rule the bar's note follows).
    if (sameBaseline(tab.baseline, DEFAULT_BASELINE)) return tab.path;
    // The stored label when there is one — it is what the user picked, and the
    // tooltip's job is to confirm the pick, not to re-resolve it. The raw spec is
    // the fallback for a typed revspec, which has no separate label. A `head`
    // baseline cannot reach this line (the early return above covers it), so the
    // revspec arm is exhaustive rather than a fallthrough that assumes `spec`.
    const left =
      tab.baseline.type === 'index'
        ? t('diff.baselineIndex')
        : tab.baseline.type === 'revspec'
          ? tab.baselineLabel?.trim() || tab.baseline.spec
          : t('commit.head');
    return `${tab.path} @ ${left} → ${t('diff.contextRight')}`;
  };

  if (!repo) {
    return <section className="ag-diff-area" />;
  }

  // ---------------------------------------------------------------------------
  // 2.12 row / selection right-click menu. Everything below sits AFTER the
  // `!repo` guard so `repo` stays narrowed for the menu callbacks. The whole
  // menu is built in one place (brief 2.6 physical isolation from the toolbar
  // task); the wrapper wires exactly one delegated handler pair.
  // ---------------------------------------------------------------------------

  /** Which pane of a side-by-side row the pointer is over. In split mode each
   *  pane cell (`.ag-sbs-cell`) and in wrap mode each grid row holds the order
   *  blame | gutter | marker | code, so the marker in front of an `.ag-code`
   *  cell names the side in BOTH layouts; a click outside both cells defaults
   *  to the right (new) side, matching the row's own status. */
  const sbsPaneSide = (event: ReactMouseEvent): 'left' | 'right' => {
    const cell = document
      .elementFromPoint(event.clientX, event.clientY)
      ?.closest?.('.ag-code');
    const marker = cell?.previousElementSibling;
    if (marker?.classList.contains('ag-marker')) {
      if (marker.classList.contains('is-del')) return 'left';
      if (marker.classList.contains('is-add')) return 'right';
    }
    return 'right';
  };

  /** Side the pointer addressed on a row, or null for a pure context row. */
  const rowSide = (row: DiffRow, side: 'left' | 'right'): 'left' | 'right' | null => {
    if (row.left?.status !== 'removed' && row.right?.status !== 'added') {
      return null;
    }
    if (row.left?.status === 'removed' && row.right?.status !== 'added') {
      return 'left';
    }
    if (row.right?.status === 'added' && row.left?.status !== 'removed') {
      return 'right';
    }
    return side;
  };

  const copyLineText = async (text: string) => {
    const ok = await copyTextSafe(text);
    if (ok) message.success(t('context.copyOk'));
    else message.error(t('context.copyFailed'));
  };

  /**
   * Menu body builder (brief 2.6: ONE function builds every entry). `rowIndex`
   * is the aligned row index; `side` the pane the pointer addressed; the row is
   * re-derived from `aligned` so stale closures cannot outlive a refetch.
   */
  const lineMenu = (rowIndex: number, side: 'left' | 'right'): MenuEntry[] => {
    if (!aligned || !activeTab) return [];
    const row = aligned.rows[rowIndex];
    if (!row) return [];
    const addressable = rowSide(row, side);
    const cell = addressable === 'left' ? row.left : addressable === 'right' ? row.right : null;
    // Text source: a live DOM selection wins (user dragged across lines before
    // right-clicking); otherwise the addressed cell.
    const domSelection = window.getSelection();
    const selectedText = domSelection && !domSelection.isCollapsed ? domSelection.toString() : '';
    const copyTextValue = selectedText || cell?.text || '';
    // A context row addresses no change block; walk outward inside the same
    // hunk for the nearest changed row so the staging items still have a
    // target (hunk bounds from DiffHunkInfo.firstRow/rowCount).
    let changeIndex = row.changeIndex;
    if (changeIndex === null) {
      const hunk = aligned.hunks.find((candidate) => rowIndex >= candidate.firstRow && rowIndex < candidate.firstRow + candidate.rowCount);
      if (hunk) {
        for (let i = rowIndex; i < hunk.firstRow + hunk.rowCount; i += 1) {
          if (aligned.rows[i].changeIndex !== null) {
            changeIndex = aligned.rows[i].changeIndex;
            break;
          }
        }
        if (changeIndex === null) {
          for (let i = rowIndex - 1; i >= hunk.firstRow; i -= 1) {
            if (aligned.rows[i].changeIndex !== null) {
              changeIndex = aligned.rows[i].changeIndex;
              break;
            }
          }
        }
      }
    }
    const entries: MenuEntry[] = [];
    // 「还原此 Hunk」's reasons for being un-clickable ON THIS ROW, computed once so
    // `disabled` and `hint` cannot disagree (the same pairing rule the three-way row
    // reads off `threeWayItem`). `undefined` means nothing here explains a refusal.
    // Two permanent reasons only — the scope reason never changes for this tab and
    // names an exit, the dirty-buffer reason is a property of the editor the user is
    // holding. The in-flight arm is deliberately NOT here: `writing` already greys
    // `line-stage` and `line-split` without a hint (a write in progress names no
    // limitation and ends on its own), and a row that explained what the neighbours
    // only demonstrated would read as two different rules for one state.
    const revertBlockedReason: string | undefined = (() => {
      const scopeHint = revertHunkHintKey(scope);
      if (scopeHint !== undefined) return scopeHint;
      // An unsaved editor buffer is not a change on disk, so the worktree token the
      // engine compares still matches and the write would land HEAD's bytes under a
      // buffer that then saves its own stale bytes over them. Path-scoped rather
      // than tab-scoped: one file can sit in two tabs (one per baseline), and a
      // revert started from the clean one still lands under the dirty one.
      if (repoId && isPathEditorDirty(repoId, activeTab.path)) return 'inlineEdit.blockRevertWhileDirty';
      return undefined;
    })();
    entries.push(
      item({
        id: 'line-copy',
        label: t('edit.copy'),
        shortcut: 'Ctrl+C',
        // Display-only shortcut labels are collision-free: the global hub
        // (App.tsx:406-437) binds Ctrl+K/P/T/F/M/O/W, Ctrl+Shift+P/K and F5 —
        // not Ctrl+C, Ctrl+A or Ctrl+Shift+S.
        disabled: copyTextValue.length === 0,
        hint: copyTextValue.length === 0 ? t('context.lineMenuNothingToCopy') : undefined,
        onSelect: () => void copyLineText(copyTextValue),
      }),
      item({
        id: 'line-copy-ln',
        // Line numbers are composed ONLY through the i18n template
        // (context.copyLineNumberFormat, zh uses the fullwidth colon) —
        // precedent: diff.blameRow formats through i18n too.
        label: t('context.copyLineNumber'),
        disabled: !cell || cell.line === null,
        hint: !cell || cell.line === null ? t('context.lineMenuNothingToCopy') : undefined,
        onSelect: () =>
          void copyLineText(
            cell && cell.line !== null ? t('context.copyLineNumberFormat', { line: cell.line, text: cell.text }) : '',
          ),
      }),
      item({
        id: 'line-select-all',
        label: t('edit.selectAll'),
        shortcut: 'Ctrl+A',
        disabled: !diffContentRef.current,
        onSelect: () => {
          if (diffContentRef.current) window.getSelection()?.selectAllChildren(diffContentRef.current);
        },
      }),
    );
    // Include/exclude mirrors the checkbox column, so it exists only where that
    // column exists (scope.includable) — the same single source of truth that
    // keeps a switch in the menu from flipping state with nothing on screen to
    // show it (2.9.1). The operand is direction-free: an excluded block means
    // "leave this block where it is" for `stageHunks` and for `unstageHunks`
    // alike, which is why this item's label never varies by direction.
    if (scope.includable) {
      entries.push(
        separator(),
        item({
          id: 'line-include',
          label: changeIndex !== null && excluded.has(changeIndex) ? t('context.includeChange') : t('context.excludeChange'),
          checked: changeIndex !== null && !excluded.has(changeIndex),
          disabled: changeIndex === null,
          hint: changeIndex === null ? t('context.lineMenuUnchangedLine') : undefined,
          // Same store mutation as the include checkbox (DiffArea hunk-header and
          // SideBySideView band checkbox): setExcluded(tabId, changeIndex, flag).
          onSelect: () => {
            if (changeIndex !== null) setExcluded(activeTab.id, changeIndex, excluded.has(changeIndex));
          },
        }),
      );
    }
    entries.push(
      separator(),
      item({
        id: 'line-stage',
        // The label carries the scope's direction (2.9.1): worktree stages, the
        // staged tab unstages, and a read-only scope is labelled with the reason
        // it does neither instead of a "Stage Lines" that cannot stage.
        label: lineActionLabel(scope, t),
        shortcut: 'Ctrl+Shift+S',
        disabled: !scope.lineWritable || writing || selectedLines.size === 0,
        hint:
          scope.direction === null
            ? undefined
            : selectedLines.size === 0
              ? t(STAGE_DIRECTION_COPY[scope.direction].hintKey)
              : undefined,
        // Toolbar, this item and the hover chip share stageLineRefs (single core).
        onSelect: () => void stageSelectedLines(),
      }),
      item({
        id: 'line-split',
        // A line write, not a hunk write — `onSelect` funnels through
        // `stageLineRefs`, which dispatches `stageLines`/`unstageLines`. So the
        // gate reads `lineWritable` rather than `hunkStagable`: what splitting
        // needs is a writable direction and a hunk to split inside, not a hunk
        // command. The label and hint follow the direction (lib/stageScope's split
        // copy): 「拆分变更块并暂存所选行」 on a staged tab promised the one write that
        // tab structurally cannot perform.
        label: t(scope.direction === null ? 'context.splitChunks' : STAGE_DIRECTION_COPY[scope.direction].splitKey),
        disabled:
          !scope.lineWritable || writing || linesToStage(splitChunkRuns(hunkRowsOf(rowIndex), selectedLines)).length === 0,
        hint:
          scope.direction === null
            ? t('context.lineMenuSplitHint')
            : t(STAGE_DIRECTION_COPY[scope.direction].splitHintKey),
        onSelect: () => {
          const refs = linesToStage(splitChunkRuns(hunkRowsOf(rowIndex), selectedLines));
          if (refs.length > 0) void stageLineRefs(refs);
        },
      }),
      // The advance of the two rows above (DESIGN.md 2.11.2): when the fine-grained
      // choice is inside one line, or across several hunks at once, the line
      // selection is the wrong instrument and the editor's middle column is.
      threeWayItem({
        translate: t,
        scope,
        onOpen: () => openDialog({ kind: 'threeWayStage', path: activeTab.path }),
      }),
      separator(),
      item({
        id: 'line-revert-hunk',
        label: t('context.revertHunk'),
        // DESIGN.md D101: the row is live wherever the capability table says a
        // hunk-granular worktree write exists (`hunkRevertable`), and the engine
        // decides everything else — text-vs-binary, rename, gitlink, new file,
        // lossy bytes, whitespace-hidden change, stale numbering, stale view,
        // and whether the index disagrees inside the ranges (its
        // `needs_confirmation`, which the lane's dialog answers). What stays here
        // is the one guard the engine CANNOT have: an unsaved editor buffer is
        // not a change on disk, so the worktree token would match and the engine
        // would write HEAD's bytes under a buffer that would then save stale
        // bytes over them. `isPathEditorDirty` is path- rather than tab-scoped
        // because the same file can sit in two tabs (one per baseline) and a
        // revert from the clean one would still land under the dirty one.
        //
        // The in-flight arm lives here rather than in `revertBlockedReason`: grey
        // the row like its neighbours, but say nothing, because a write in progress
        // names no limitation and ends on its own. `runHunkRevert` short-circuits on
        // the same flag, so this is the visual half of a guard already in force.
        // `danger` is the menu's own copy of the confirm dialog's
        // `okButtonProps.danger` — this row destroys uncommitted work.
        danger: true,
        disabled: revertBlockedReason !== undefined || writing,
        hint: revertBlockedReason === undefined ? undefined : t(revertBlockedReason),
        onSelect: () => void runHunkRevert(row.hunkIndex),
      }),
    );
    // 2.12: .gitignore joins the menu only for untracked worktree files —
    // mirroring the Changes-list menu (commit/CommitPanel.tsx:456, 609).
    if (worktreeTab && currentKind === 'untracked') {
      entries.push(
        separator(),
        item({
          id: 'line-ignore',
          label: t('context.addToGitignore'),
          onSelect: () => void ignoreActivePath(),
        }),
      );
    }
    return entries;
  };

  const hunkRowsOf = (rowIndex: number): DiffRow[] => {
    if (!aligned) return [];
    const row = aligned.rows[rowIndex];
    if (!row) return [];
    const hunk = aligned.hunks.find((candidate) => candidate.index === row.hunkIndex);
    if (!hunk) return [];
    return aligned.rows.slice(hunk.firstRow, hunk.firstRow + hunk.rowCount);
  };

  /** Add the tab's path to .gitignore — same flow as the Changes list
   *  (commit/CommitPanel.tsx:307-318): ignore → refresh → snapshot. */
  const ignoreActivePath = async () => {
    if (!repoId || !activeTab) return;
    try {
      const result = await api.repoIgnore(repoId, [activeTab.path], 'gitignore');
      message.success(`${t('context.addToGitignore')}: ${result.written}`);
      const next = await api.repoRefresh(repoId);
      useAppStore.getState().applySnapshot(next);
    } catch (failure) {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    }
  };

  /**
   * Header context-bar menu (DESIGN.md 2.12.5 头部 hash / path row). The bar
   * names two things — the revision the diff is anchored to and the file path —
   * so the menu copies exactly those two values out, then offers the two
   * history surfaces each one opens: the Log tab for the revision, the File
   * History dialog for the path. Blame joins here because the bar is where the
   * anchoring revision is visible, and annotating asks "which revision changed
   * this line" about exactly that anchor.
   */
  const headerMenu = (tab: DiffTab): MenuEntry[] => [
    item({
      id: 'copy-hash',
      // Reuses `log.copyHash`: the label is the same act everywhere, and one
      // key means one wording to keep honest across menus.
      label: t('log.copyHash'),
      // The FULL id, same rule as copyBlameHash: a short hash pasted into a
      // terminal is a search query, not a revision you can act on.
      disabled: contextHash === '',
      // Empty hash means an unborn repository: HEAD is null, so the bar shows
      // no anchor and there is nothing true to copy.
      hint: contextHash === '' ? t('diff.hashUnavailable') : undefined,
      onSelect: () => void copyLineText(contextHash),
    }),
    item({ id: 'copy-path', label: t('diff.copyPath'), onSelect: () => void copyTextSafe(tab.path) }),
    separator(),
    item({
      id: 'open-in-log',
      label: t('context.openInLog'),
      onSelect: () => {
        const log = useLogStore.getState();
        log.setTab('log');
        // A commit tab names a graph node, so its row can be pre-selected;
        // worktree/staged/stash anchors are not graph rows (a stash commit is
        // not in the branch graph) and selecting them would show a false
        // "commit not found" detail.
        if (tab.kind === 'commit' && repoId) void log.selectCommit(repoId, tab.commitId);
        // Same handoff as StatusBar/TitleBar/`show-log`: GitLogWindow listens.
        window.dispatchEvent(new CustomEvent('ag:show-log'));
      },
    }),
    item({ id: 'history', label: t('diff.fileHistory'), onSelect: () => openDialog({ kind: 'fileHistory', path: tab.path }) }),
    item({
      id: 'blame',
      label: t('diff.annotateBlame'),
      checked: blameOn,
      // Greyed with a reason instead of hidden (D52③): the user is looking for
      // this toggle by name and the hint says why this scope cannot answer.
      disabled: !tabScope(tab).blameable,
      hint: tabScope(tab).blameable ? undefined : t('diff.blameUnsupportedScope'),
      onSelect: () => setBlameOn((value) => !value),
    }),
    // Row ⑨ joins the header menu because the header bar is the other always-visible
    // surface of a tab: when blame is on, or the file is long, the ✎ in the toolbar and
    // this row are the two ways to reach an editor without hunting for the tab menu.
    // Same builder as the tab menu and the file menu, so the honest-disabled condition
    // is one condition.
    editMenuRow(tab),
  ];

  /**
   * Menu for tabs WITHOUT text lines (image / binary / oversized / absent) —
   * the table lives in diffMenus.ts (pure, unit-tested); this closure only
   * supplies live i18n/store callbacks. `.gitignore` counts as file-level: an
   * untracked binary is exactly what users ignore, and the Changes-list menu
   * already offers it regardless of content type.
   */
  const fileMenu = (tab: DiffTab): MenuEntry[] =>
    fileMenuEntries({
      translate: t,
      scope,
      // The engine resolves a worktree path, so a file absent on the worktree
      // side has nothing for an editor to open.
      absent: diff?.status === 'absent',
      untracked: worktreeTab && currentKind === 'untracked',
      // Row ⑨ on a non-text tab: this is the only menu these tabs have, so an empty
      // `edit` here would mean a binary tab can never be opened in the editor from the
      // Diff at all. The engine answers the real refusal (`not_binary`) inside the
      // panel, which is the truer sentence than a guess made from `diff.status`.
      edit: editMenuState(tab),
      onCopyPath: () => void copyTextSafe(tab.path),
      onReveal: () => repoId && void api.repoReveal(repoId, tab.path).catch(() => undefined),
      onOpenEditor: () => repoId && openExternal(repoId, tab.path),
      onHistory: () => openDialog({ kind: 'fileHistory', path: tab.path }),
      onAddToGitignore: () => void ignoreActivePath(),
      onThreeWay: () => openDialog({ kind: 'threeWayStage', path: tab.path }),
    });

  /**
   * Blank-area menu (DESIGN.md 2.12.5 空白区 row): right-clicking the padding
   * around/below the rows changes nothing about the repository, so the menu is
   * the display-option set. The table lives in diffMenus.ts (pure,
   * unit-tested); the ⚙ toolbar menu and this one share it via the same
   * patchDiff scope lane (2.13.1 作用域).
   */
  const blankMenu = (): MenuEntry[] =>
    blankAreaMenu({ translate: t, settings, patch: patchDiff, detach: detachMenuState({ notify: message, translate: t }) });

  /**
   * Breadcrumb segment click (DESIGN.md 2.5). Click-semantics judgement:
   * a segment click is wired ONLY to `api.repoReveal` — the one engine action
   * that already answers "take me to this path", directory-capable (the engine
   * joins repo root + repo-relative path without a file-existence gate;
   * router.rs `reveal`), already used by this file's own tab/file menus and by
   * RepoTabStrip/BranchPane on directory roots. Grepping every `CustomEvent('ag:`
   * shows no change-tree select/scroll-to-path action exists, and the
   * fileHistory dialog is file-level only — inventing either would be UI state
   * the engine cannot honour (D32). Reveal inherits the worktree caveat the
   * neighbouring 2.14.4 editor row already states: a commit-tab segment
   * resolves to the same path in the working tree today.
   */
  const revealCrumbPath = (path: string) => {
    if (!repoId) return;
    void api.repoReveal(repoId, path).catch((failure: unknown) => {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    });
  };

  /**
   * Delegated entry point (brief 2.5: BOTH views, no view-file edits):
   * UnifiedView returns arrays of left/right half rows from map branches, so
   * per-row handlers would mean editing a file this task is not allowed to
   * touch, and SideBySideView rows are CSS grids whose descendant selectors
   * (blame / no-lines / wrap variants) break when a wrapper div is inserted.
   * One listener on the wrapper resolves row + pane from the DOM contract both
   * views already honour (data-diff-row + .ag-code/.ag-marker).
   *
   * Three menus share this one seam by WHAT the view actually shows (2.12.8
   * snapshot rule — the menu may only describe what is on screen):
   * non-text diff → fileMenu, an addressed row → lineMenu, anything else the
   * pointer or the hover memory can name → blankMenu. The loading/error states
   * replace the content with a spinner or EmptyState, so the menu opens on
   * neither: neither is content the menu could make true claims about.
   */
  const openLineMenu = (event: ReactMouseEvent<HTMLDivElement>) => {
    event.preventDefault();
    if (!activeTab || !diff || loading || error) return;
    const target = event.target instanceof HTMLElement ? event.target : null;
    // Cursor + 2px replicates openMenuForEvent; provenance: ContextMenu.tsx:84
    // "Opens the DOM menu at viewport coordinates (cursor + 2px per 2.12.1)".
    const x = event.clientX + 2;
    const y = event.clientY + 2;
    if (diff.status !== 'text') {
      openMenuAt(x, y, fileMenu(activeTab), null);
      return;
    }
    // Keyboard invocation (menu key / Shift+F10) reuses the pointer contract:
    // App.tsx:388 keeps the document capture non-blocking, so the event still
    // reaches here with (stale) client coordinates.
    const rowEl = aligned ? (target?.closest('[data-diff-row]') as HTMLElement | null) : null;
    const rowCount = aligned?.rows.length ?? 0;
    const rowValid = (index: number) => Number.isInteger(index) && index >= 0 && index < rowCount;
    let rowIndex = rowEl ? Number(rowEl.dataset.diffRow) : NaN;
    if (!rowValid(rowIndex)) rowIndex = hoverRowRef.current;
    if (rowValid(rowIndex)) {
      const isSbs = !!target?.closest('.ag-sbs');
      const pane = isSbs ? sbsPaneSide(event) : 'right';
      const entries = lineMenu(rowIndex, pane);
      if (entries.length === 0) return;
      // returnFocus is the row element — rows are not focusable, so the closing
      // focus() is a documented no-op; Esc still closes the menu and restores
      // whichever element held focus before.
      openMenuAt(x, y, entries, rowEl);
      return;
    }
    // Nothing addresses a line: the pointer sits in the padding around/below
    // the rows, or the text diff simply has no rows. Both are the blank area
    // of the 2.12.5 table. returnFocus is the wrapper: the closing focus()
    // lands on the element that just received the right-click.
    openMenuAt(x, y, blankMenu(), target);
  };

  return (
    <section
      className="ag-diff-area"
      aria-label={t('diff.emptyTitle')}
      onKeyDown={onNavKeyDown}
    >
      <div className="ag-diff-tabs" role="tablist">
        <div className="ag-diff-tab-list">
          {visibleTabs.map((tab) => (
            <div
              key={tab.id}
              role="tab"
              aria-selected={activeTab?.id === tab.id}
              className={`ag-diff-tab ${activeTab?.id === tab.id ? 'is-active' : ''}`}
              title={tabTitle(tab)}
              onClick={() => setActiveTab(tab.id)}
              onAuxClick={(event) => {
                // Middle-click is the fastest close there is, which makes it the easiest
                // one to fire on the wrong tab — hence the guard rather than `closeTab`.
                if (event.button === 1) closeTabsGuarded('tab-middle', tab.id);
              }}
              onContextMenu={(event) => openMenuForEvent(event, tabMenu(tab))}
            >
              <span className="ag-diff-tab-label">{tabLabel(tab)}</span>
              {editors[tab.id]?.dirty === true ? (
                // The dot is the only unsaved-work signal outside the panel: a user who
                // opened three files, edited two and switched away needs to see which two
                // before clicking a close. Colour alone would fail the colourblind rule
                // the rest of the app follows, so the glyph carries a text label too
                // (`aria-label` + native tooltip), and it stays visible when the tab is
                // active, where a hover-only mark would disappear.
                <span className="ag-diff-tab-dirty" aria-label={t('inlineEdit.dirty')} title={t('inlineEdit.dirty')} />
              ) : null}
              <button
                type="button"
                className="ag-diff-tab-close"
                aria-label={t('diff.closeTab')}
                title={t('diff.closeTab')}
                onClick={(event) => {
                  event.stopPropagation();
                  closeTabsGuarded('tab-close-button', tab.id);
                }}
              >
                ×
              </button>
            </div>
          ))}
        </div>
        {visibleTabs.length > 0 ? (
          <IconButton
            title={t('diff.closeAll')}
            icon={<MoreOutlined />}
            onClick={(event) =>
              openMenuForAnchor(event.currentTarget, [
                item({ id: 'close-all', label: t('diff.closeAll'), onSelect: () => closeTabsGuarded('tab-all', null) }),
                item({
                  id: 'close-others',
                  label: t('diff.closeOthers'),
                  disabled: !activeTab,
                  onSelect: () => activeTab && closeTabsGuarded('tab-others', activeTab.id),
                }),
                separator(),
                item({
                  id: 'history',
                  label: t('diff.fileHistory'),
                  disabled: !activeTab,
                  onSelect: () => activeTab && openDialog({ kind: 'fileHistory', path: activeTab.path }),
                }),
                item({ id: 'copy-patch', label: t('diff.copyPatch'), disabled: !activeTab, onSelect: () => void copyPatch() }),
                item({ id: 'save-patch', label: t('diff.savePatch'), disabled: !activeTab, onSelect: () => void savePatch() }),
              ])
            }
          />
        ) : null}
      </div>

      {activeTab ? (
        <>
          <div className="ag-diff-toolbar">
            {/* 四组按 5.4 的阅读顺序排：导航 → 视图 → 批注与编辑 → 写入。
                视觉顺序 = DOM 顺序 = Tab 顺序；计数与 ⚙ 留在组外。 */}
            <div className="ag-diff-toolbar-groups">
              <div className="ag-diff-toolbar-group ag-diff-toolbar-group-nav">
                <IconButton
                  title={t('diff.prevHunk')}
                  icon={<ArrowUpOutlined />}
                  disabled={!aligned || aligned.hunks.length === 0}
                  onClick={() => goToHunk(activeHunk <= 0 ? (aligned?.hunks.length ?? 1) - 1 : activeHunk - 1)}
                />
                <IconButton
                  title={t('diff.nextHunk')}
                  icon={<ArrowDownOutlined />}
                  disabled={!aligned || aligned.hunks.length === 0}
                  onClick={() => goToHunk(activeHunk + 1)}
                />
                <span className="ag-toolbar-divider" />
                <IconButton
                  title={navBackTarget ? t('diff.navBackTo', { path: navBackTarget.entry.identity.path }) : t('diff.navBack')}
                  icon={<ArrowLeftOutlined />}
                  shortcut="←"
                  disabled={!navBackTarget}
                  onClick={() => navBack(repoId)}
                />
                <IconButton
                  title={navForwardTarget ? t('diff.navForwardTo', { path: navForwardTarget.entry.identity.path }) : t('diff.navForward')}
                  icon={<ArrowRightOutlined />}
                  shortcut="→"
                  disabled={!navForwardTarget}
                  onClick={() => navForward(repoId)}
                />
              </div>
              <span className="ag-toolbar-divider" />
              <div className="ag-diff-toolbar-group ag-diff-toolbar-group-view">
                <button
                  type="button"
                  className="ag-toolbar-text-btn ag-diff-toolbar-view-mode"
                  onClick={(event) => viewModeMenu(event.currentTarget)}
                  title={t('diff.viewMode')}
                >
                  {settings.viewMode === 'side' ? t('diff.sideBySide') : t('diff.unified')}
                  <DownOutlined className="ag-caret" />
                </button>
                <button
                  type="button"
                  className="ag-toolbar-text-btn ag-toolbar-view-option ag-diff-toolbar-whitespace"
                  onClick={(event) => whitespaceMenu(event.currentTarget)}
                  title={t('diff.whitespace')}
                >
                  {t(
                    WHITESPACE_OPTIONS.find(([value]) => value === settings.whitespace)?.[1] ??
                      'diff.whitespaceDoNotIgnore',
                  )}
                  <DownOutlined className="ag-caret" />
                </button>
                <button
                  type="button"
                  className="ag-toolbar-text-btn ag-toolbar-view-option ag-diff-toolbar-highlight"
                  onClick={(event) => highlightMenu(event.currentTarget)}
                  title={t('diff.highlight')}
                >
                  {t(HIGHLIGHT_OPTIONS.find((entry) => entry.value === settings.highlight)?.key ?? 'diff.highlightWords')}
                  <DownOutlined className="ag-caret" />
                </button>
                <IconButton
                  className="ag-diff-toolbar-clear"
                  title={t('diff.clearHighlight')}
                  icon={<CloseOutlined />}
                  disabled={settings.highlight === 'none'}
                  onClick={() => patchDiff({ highlight: 'none' })}
                />
                {/* Collapse Unchanged Fragments (DESIGN.md 5.4, D216/D220). The row also
                    lives in the ⚙ view-options menu, but D216 shipped it ONLY there and
                    the user could not find it — a mode you are meant to toggle while
                    reading deserves a visible affordance. It stays 常驻 in the view
                    group at every width (gapExpandDom.test.tsx pins its presence). */}
                <IconButton
                  className="ag-diff-toolbar-collapse"
                  title={t('diff.collapseUnchanged')}
                  icon={<ChevronPairIcon collapsed={settings.collapseUnchanged} size={20} />}
                  active={settings.collapseUnchanged}
                  onClick={() => patchDiff({ collapseUnchanged: !settings.collapseUnchanged })}
                />
              </div>
              <span className="ag-toolbar-divider" />
              <div className="ag-diff-toolbar-group ag-diff-toolbar-group-annotate">
                <IconButton
                  title={t('diff.annotateBlame')}
                  icon={<HistoryOutlined />}
                  active={blameOn}
                  disabled={activeTab ? !tabScope(activeTab).blameable : false}
                  onClick={() => setBlameOn((value) => !value)}
                  hint={
                    activeTab && !tabScope(activeTab).blameable
                      ? t('diff.blameUnsupportedScope')
                      : blameUnavailable
                        ? t('diff.blameUnavailable')
                        : t('diff.annotateBlameHint')
                  }
                />
                {/* Annotate step trail (2.11.4): labeled with the REAL short hashes
                    of where the buttons land, so a click is never a guess. They
                    appear only once a step was taken — before that there is
                    nowhere to go back to, and an always-on disabled pair would be
                    decoration. The slot is an inline-flex BOX in flow; see
                    .ag-annotate-trail-slot (app.css) for why it never shifts the
                    write group: it lives inside the groups flex and only the
                    hidden-overflow tail can give way. */}
                {blameOn && annotateTrail && annotateTrail.steps.length > 0 ? (
                  <span className="ag-annotate-trail-slot">
                    <button
                      type="button"
                      className="ag-toolbar-text-btn ag-annotate-step"
                      disabled={!annotateBackTarget}
                      title={
                        annotateBackTarget === null
                          ? t('diff.annotateBackDisabled')
                          : annotateBackTarget.type === 'origin'
                            ? t('diff.annotateReturnOrigin')
                            : t('diff.annotateBackTo', { hash: shortHash(annotateBackTarget.stop.id) })
                      }
                      onClick={() => applyAnnotateTarget(annotateBackTarget)}
                    >
                      ←{' '}
                      {annotateBackTarget === null
                        ? ''
                        : annotateBackTarget.type === 'origin'
                          ? annotateTrail.origin.kind === 'commit'
                            ? shortHash(annotateTrail.origin.commitId)
                            : t('diff.annotateOriginWorktree')
                          : shortHash(annotateBackTarget.stop.id)}
                    </button>
                    <button
                      type="button"
                      className="ag-toolbar-text-btn ag-annotate-step"
                      disabled={!annotateForwardTarget}
                      title={
                        annotateForwardTarget?.type === 'step'
                          ? t('diff.annotateForwardTo', { hash: shortHash(annotateForwardTarget.stop.id) })
                          : t('diff.annotateForwardDisabled')
                      }
                      onClick={() => applyAnnotateTarget(annotateForwardTarget)}
                    >
                      {annotateForwardTarget?.type === 'step' ? shortHash(annotateForwardTarget.stop.id) : ''} →
                    </button>
                  </span>
                ) : null}
                {/* Row ⑨ (DESIGN.md:109): 在 diff 中内联编辑. Placed beside the blame
                    toggle rather than beside the two stage buttons because it is a viewer
                    *mode*, not a write action — the stage pair writes the index, this one
                    swaps the reading surface for a text surface. */}
                <IconButton
                  title={t('inlineEdit.title')}
                  icon={<EditOutlined />}
                  active={editActive}
                  disabled={!scope.editable}
                  hint={editHint}
                  // The shortcut chip only appears while the editor is open: Ctrl+S means
                  // "save the commit message" everywhere else in this app, so advertising it
                  // on a closed editor would teach the wrong binding (`saveFileShortcut()`
                  // reads the actual `SHORTCUTS` row rather than restating 'Ctrl+S').
                  shortcut={editActive ? (saveFileShortcut() ?? undefined) : undefined}
                  onClick={() => activeTab && toggleEdit(activeTab)}
                />
              </div>
              <span className="ag-toolbar-divider is-strong" />
              <div className="ag-diff-toolbar-group ag-diff-toolbar-group-write">
                <IconButton
                  title={
                    scope.direction === null
                      ? t('diff.stageHunks')
                      : t(STAGE_DIRECTION_COPY[scope.direction].hunkToolbarKey)
                  }
                  icon={<PlusSquareOutlined />}
                  disabled={!scope.hunkStagable || stagingPlan.hunks.length === 0 || writing || activeEditDirty}
                  hint={activeEditDirty ? t('inlineEdit.blockStageWhileDirty') : stageHint}
                  onClick={() => void runHunkWrite()}
                />
                <IconButton
                  title={scope.direction === null ? lineActionLabel(scope, t) : t(STAGE_DIRECTION_COPY[scope.direction].toolbarKey)}
                  icon={<CheckSquareOutlined />}
                  disabled={!scope.lineWritable || selectedLines.size === 0 || writing || activeEditDirty}
                  hint={
                    activeEditDirty
                      ? t('inlineEdit.blockStageWhileDirty')
                      : scope.direction === null
                        ? undefined
                        : t(STAGE_DIRECTION_COPY[scope.direction].hintKey)
                  }
                  onClick={() => void stageSelectedLines()}
                />
              </div>
            </div>
            <IconButton
              title={t('diff.moreActions')}
              icon={<MoreOutlined />}
              onClick={(event) => moreMenu(event.currentTarget)}
            />
            <IconButton
              title={t('diff.viewOptions')}
              icon={<SettingOutlined />}
              onClick={(event) => gearMenu(event.currentTarget)}
            />
            <span className="ag-diff-counter">
              {scope.includable
                ? t('diff.differenceIncluded', {
                    count: aligned?.changeBlocks ?? diff?.changeCount ?? 0,
                    included: includedCount,
                  })
                : t('diff.differenceCount', { count: aligned?.changeBlocks ?? diff?.changeCount ?? 0 })}
            </span>
          </div>

          {/* 2.12.5 头部 hash/path row: the bar is a menu target even though it
              is one line of metadata — Copy Hash / Copy Path are precisely the
              acts on what it displays. */}
          <div className="ag-diff-context" onContextMenu={(event) => openMenuForEvent(event, headerMenu(activeTab))}>
            <span className="ag-diff-hash">{shortHash(contextHash)}</span>
            {/* 2.12.5 / :171 path bar: with `showBreadcrumbs` on (the blank-area
                menu row), the path renders as segmented buttons — each one
                reveals its cumulative prefix via the engine (see
                `revealCrumbPath` for why that is the ONLY wired action);
                with it off, the pre-existing static path span renders
                unchanged. Either shape keeps the full path as the hover title. */}
            {settings.showBreadcrumbs ? (
              <span className="ag-diff-path ag-diff-crumbbar" title={activeTab.path}>
                {foldBreadcrumb(breadcrumbPieces(activeTab.path)).map((piece, index) => (
                  <Fragment key={`${piece.revealPath ?? 'fold'}-${index}`}>
                    {index > 0 ? (
                      <span className="ag-diff-crumb-sep" aria-hidden="true">
                        /
                      </span>
                    ) : null}
                    {piece.folded ? (
                      // The fold marker elides a run of middles; no single
                      // path names that run, so it stays decorative (D32).
                      <span className="ag-diff-crumb-fold" aria-hidden="true">
                        {piece.label}
                      </span>
                    ) : (
                      <button
                        type="button"
                        className={piece.current ? 'ag-diff-crumb is-current' : 'ag-diff-crumb'}
                        aria-label={t('diff.breadcrumbsReveal', { folder: piece.label })}
                        onClick={() => piece.revealPath && revealCrumbPath(piece.revealPath)}
                      >
                        {piece.label}
                      </button>
                    )}
                  </Fragment>
                ))}
              </span>
            ) : (
              <span className="ag-diff-path" title={activeTab.path}>
                {activeTab.path}
              </span>
            )}
            {currentKind ? (
              <StatusBadge badge={CHANGE_BADGE[currentKind]} className={badgeClass(currentKind)} />
            ) : null}
            {/* Rename provenance (DESIGN.md D106 ⑤). Read off the ENGINE's answer for
                the comparison actually on screen — `diff.renameFrom` — rather than off
                `logDetail.changedFiles[].oldPath`, which describes the same commit but
                arrives from another read: a header may only print what the read it is
                labelling produced (4.12). It qualifies the badge to its left, which is
                why it follows it: the badge names the row the user clicked (`renamed`),
                while this sentence names the left column's content — the engine reads
                the base at the source path, so a pure rename shows no hunks at all
                rather than a screenful of additions. Absent for the worktree tabs,
                where git reports a rename as delete + untracked and there is no source
                to state. */}
            {diff?.renameFrom ? (
              <span className="ag-diff-rename" title={diff.renameFrom}>
                {t('diff.renameFrom', { oldPath: diff.renameFrom })}
              </span>
            ) : null}
            {/* Right-hand slot of the context bar (DESIGN.md :123). One slot class
                for both halves of the rule: a worktree tab owns the selectable
                comparison baseline — the button names the left half and the menu
                re-aims it — while every other tab's left half is fixed by how the
                tab was opened, so it prints the static sentence and has no menu to
                open (2.6.3 / 2.9.5 / 2.14.1). */}
            <span className="ag-diff-baseline">
              {baselineNotice ? <span className="ag-diff-baseline-note">{baselineNotice}</span> : null}
              {activeTab.kind === 'worktree' ? (
                <button
                  type="button"
                  className="ag-diff-baseline-btn"
                  title={baselineTitle}
                  aria-haspopup="menu"
                  onClick={(event) => openBaselineMenu(event.currentTarget, activeTab)}
                  onKeyDown={(event) => {
                    // Enter and Space activate a `<button>` natively; ArrowDown is
                    // the extra key a dropdown conventionally accepts, and the only
                    // one worth handling because the menu owns every key after it
                    // opens (ContextMenu.tsx takes focus into its own panel).
                    if (event.key !== 'ArrowDown') return;
                    event.preventDefault();
                    openBaselineMenu(event.currentTarget, activeTab);
                  }}
                >
                  <span className="ag-diff-baseline-label">{baselineLabel}</span>
                  {baselineInfo?.hash ? (
                    <span className="ag-diff-baseline-hash">{baselineInfo.hash}</span>
                  ) : null}
                  <DownOutlined className="ag-caret" />
                </button>
              ) : (
                <span className="ag-diff-baseline-note">{contextNote}</span>
              )}
            </span>
          </div>

          {/* Blame is the second history-asserting surface (DESIGN.md 4.12): in a
              shallow repository the annotation can stop at the shallow boundary,
              and a line whose ancestry simply is not in the object store must not
              read as "no older history exists". Shown only while blame is on —
              the disclosure qualifies the blame gutter specifically, and plain
              diffs of present content make no history claim it would correct.
              It never gates or truncates the diff. */}
          {blameOn ? <ShallowNotice /> : null}

          {/* Hidden-revision disclosure (2.11.4): the count is counted from the
              RENDERED cells, so it can never claim lines the screen does not
              hide, and one click reveals everything — a filter the user cannot
              undo in one move is a trap, not a feature. */}
          {blameOn && hiddenCount > 0 ? (
            <div className="ag-blame-hidden-notice" role="status">
              <EyeInvisibleOutlined aria-hidden="true" />
              <span>{t('diff.annotateHiddenLines', { count: hiddenCount })}</span>
              <button type="button" className="ag-toolbar-text-btn" onClick={() => setHiddenRevs(revealAllHidden())}>
                {t('diff.annotateRevealAll')}
              </button>
            </div>
          ) : null}

          {/* Conflict-marker banner (DESIGN.md D52): literal
              merge markers in the visible content mean this file is NOT
              resolved, and the diff view is exactly where users decide to
              stage. ShallowNotice above is quiet metadata; this one is an
              alert: role="alert" announces it, the count and the line list
              carry the facts as TEXT (DESIGN.md 4.9 colour-blind rule — the
              icon is aria-hidden decoration), and there is no close button
              because a permanently dismissed warning about the version on
              screen is how markers get committed. The memo re-derives the
              regions from the diff object, so the banner disappears the
              moment a refetch shows resolved content. The staging warning
              line is shown wherever a line write from this view would push the
              shown content toward the index — worktree stages it, the staged tab
              already has the markers IN the index (direction !== null, 2.9.1);
              commit and stash diffs show historical markers that are already in
              history, and claiming "staging this file" for them would lie. */}
          {conflictRegions.length > 0 ? (
            <div className="ag-diff-conflict" role="alert">
              <WarningOutlined className="ag-diff-conflict-icon" aria-hidden="true" />
              <div className="ag-diff-conflict-text">
                <strong>
                  {t('conflict.diffMarkersTitle')} — {t('conflict.unresolved', { count: conflictRegions.length })}
                </strong>
                <div className="ag-diff-conflict-regions">
                  {conflictRegions.map((region) => (
                    <span className="ag-diff-conflict-region" key={region.line}>
                      {t('conflict.diffMarkerLine', { line: region.line })}
                      {region.hasBase ? ' · diff3' : ''}
                    </span>
                  ))}
                </div>
                {scope.direction !== null ? (
                  <span className="ag-diff-conflict-hint">{t('conflict.diffMarkerHint')}</span>
                ) : null}
              </div>
            </div>
          ) : null}

          <div
            className={`ag-diff-content ${blameOn ? 'is-blame' : ''}`}
            ref={diffContentRef}
            // 2.12 delegated row menu: one handler pair for BOTH views (see
            // openLineMenu). Blame cells stopPropagation on their own menus,
            // so the blame right-click menu keeps priority over this one.
            onMouseMove={(event) => {
              const el = event.target instanceof HTMLElement ? event.target.closest('[data-diff-row]') : null;
              const raw = el ? Number((el as HTMLElement).dataset.diffRow) : NaN;
              const row = Number.isInteger(raw) && raw >= 0 ? raw : -1;
              hoverRowRef.current = row;
              armHoverRow(row);
            }}
            onMouseLeave={dismissHoverChip}
            // The scroll container is the view inside this wrapper, so capture
            // the bubbling scroll event instead of reaching through to it. The
            // chip is anchored to a row; once the rows move its anchor is stale.
            onScrollCapture={dismissHoverChip}
            onContextMenu={(event) => {
              // While the editor owns this surface the diff's three menus cannot make a
              // true claim: the ladder is unmounted, so a menu built from `hoverRowRef`'s
              // remembered row would describe lines the user cannot see — exactly what the
              // 2.12.8 snapshot rule forbids ("the menu may only describe what is on
              // screen"). The textarea's Cut/Copy/Paste menu comes from
              // `components/common/InputEditMenuHost`'s own capture listener, which is why
              // returning here does not leave the field without a menu; the path/hash acts
              // stay reachable from the header bar and the tab menu, both of which now
              // carry the ✎ row too.
              if (editActive) return;
              openLineMenu(event);
            }}
          >
            {/* Row ⑨ (DESIGN.md:109): the editors of this repository, every one of them
                mounted whenever it exists, with only the active tab's panel visible.
                Mounting all of them is the point — an editor unmounted on a tab switch
                loses text that `editorStore` still reports as unsaved, so the close guard
                would then prompt about a file whose buffer is already gone. Siblings of
                the ladder inside `.ag-diff-content` because that wrapper is the panel's
                documented host (`styles/inline-edit.css`: "The panel replaces
                `.ag-diff-view` inside `.ag-diff-content`") and is already a
                `flex: 1; min-height: 0` column. */}
            {editTabs.map((tab) => (
              <InlineEditSurface
                key={tab.id}
                tabId={tab.id}
                repoId={tab.repoId}
                path={tab.path}
                visible={activeTab?.id === tab.id}
                onClose={() => closeEditor(tab.id)}
              />
            ))}
            {editActive ? null : (
              <>
            {loading ? (
              <div className="ag-diff-loading">
                <Spin />
                <span>{t('diff.loading')}</span>
              </div>
            ) : error ? (
              <EmptyState title={t('diff.loadFailed')} hint={t(error, { defaultValue: error })} />
            ) : diff && diff.status === 'image' && diff.image ? (
              <ImageDiffView
                repoId={repoId}
                path={activeTab.path}
                tab={activeTab}
                pair={diff.image}
                // The engine's answer, forwarded verbatim: without it a worktree
                // tab re-aimed at a revision would fetch HEAD's bytes and label
                // them with the tag the header names (lib/imageDiff.ts refuses the
                // pair instead). Absent for every other tab kind, which names its
                // own revisions.
                base={diff.base}
                refreshNonce={refreshNonce}
              />
            ) : diff && diff.status !== 'text' ? (
              <div className="ag-diff-notice">
                <div className="ag-diff-notice-title">
                  {diff.status === 'binary'
                    ? t('diff.binaryTitle')
                    : diff.status === 'oversized'
                      ? t('diff.oversizedTitle')
                      : diff.status === 'image'
                        // The engine fills `status: image` and its metadata
                        // together, so this only renders on a contract breach;
                        // the failure says "failed", not one of the three real causes.
                        ? t('diff.imageLoadFailed')
                        : t('diff.absentTitle')}
                </div>
                <div className="ag-diff-notice-sizes">
                  {formatSize(diff.baseSize) ? <span>{t('diff.size', { size: formatSize(diff.baseSize) })}</span> : null}
                  {formatSize(diff.worktreeSize) ? (
                    <span>{t('diff.size', { size: formatSize(diff.worktreeSize) })}</span>
                  ) : null}
                </div>
                <div className="ag-diff-notice-actions">
                  <Button
                    onClick={() => {
                      if (!repoId) return;
                      void api.repoReveal(repoId, activeTab.path).catch(() => undefined);
                    }}
                  >
                    {t('context.reveal')}
                  </Button>
                  {/* The engine resolves a worktree path, so a file that is absent
                      on the worktree side has nothing for an editor to open. */}
                  <Button
                    disabled={!repoId || diff.status === 'absent'}
                    title={diff.status === 'absent' ? t('diff.openFileMissing') : undefined}
                    onClick={() => {
                      if (!repoId) return;
                      openExternal(repoId, activeTab.path);
                    }}
                  >
                    {t('context.openEditor')}
                  </Button>
                </div>
              </div>
            ) : diff && aligned && aligned.rows.length > 0 ? (
              settings.viewMode === 'side' ? (
                <SideBySideView
                  aligned={aligned}
                  numDigits={numDigits}
                  settings={settings}
                  excluded={excluded}
                  activeHunk={activeHunk}
                  scrollRef={scrollRef}
                  onToggleInclude={(changeIndex) => setExcluded(activeTab.id, changeIndex, !excluded.has(changeIndex))}
                  blame={blameOn ? shownBlameCells : null}
                  blameLoading={blameOn && blameLoading}
                  onOpenBlame={openBlameCommit}
                  onOpenBlamePrevious={openBlamePrevious}
                  onHideBlame={hideBlameRevision}
                  onRevealBlame={revealBlameRevision}
                  onCopyBlameHash={(cell) => void copyBlameHash(cell)}
                  selectedLines={selectedLines}
                  onToggleLine={toggleLine}
                  lineSelectable={scope.lineWritable}
                  includable={scope.includable}
                  onAdoptBlock={adoptAllowed ? runAdoptBlock : undefined}
                  adoptLabel={adoptLabel}
                  adoptLabelAdd={adoptLabelAdd}
                  adoptLabelDel={adoptLabelDel}
                  adoptHint={adoptHint}
                  adoptDisabled={writing}
                  baseEol={diff.baseEol}
                  worktreeEol={diff.worktreeEol}
                  allIncluded={excluded.size === 0}
                  onSetAllIncluded={scope.includable ? setAllIncluded : undefined}
                  display={display}
                  onExpandAll={() => patchDiff({ collapseUnchanged: false })}
                  syntax={syntaxFile}
                />
              ) : (
                <UnifiedView
                  aligned={aligned}
                  numDigits={numDigits}
                  settings={settings}
                  excluded={excluded}
                  activeHunk={activeHunk}
                  scrollRef={scrollRef}
                  onToggleInclude={(changeIndex) => setExcluded(activeTab.id, changeIndex, !excluded.has(changeIndex))}
                  blame={blameOn ? shownBlameCells : null}
                  blameLoading={blameOn && blameLoading}
                  onOpenBlame={openBlameCommit}
                  onOpenBlamePrevious={openBlamePrevious}
                  onHideBlame={hideBlameRevision}
                  onRevealBlame={revealBlameRevision}
                  onCopyBlameHash={(cell) => void copyBlameHash(cell)}
                  selectedLines={selectedLines}
                  onToggleLine={toggleLine}
                  lineSelectable={scope.lineWritable}
                  includable={scope.includable}
                  display={display}
                  onExpandAll={() => patchDiff({ collapseUnchanged: false })}
                  syntax={syntaxFile}
                />
              )
            ) : (
              <EmptyState
                title={renameOnlyFrom ? t('diff.renameOnlyTitle') : t('diff.noHunks')}
                hint={
                  renameOnlyFrom
                    ? t('diff.renameOnlyHint', { oldPath: renameOnlyFrom })
                    : t('diff.emptyHint')
                }
              />
            )}

            {/* Hover accelerator for the line write of the current scope (DESIGN.md
                :218, brief DD-3): the gate in hoverStageVisible already demands a
                writable direction, and the render check re-reads it so the copy can
                only ever name the action the button will actually perform. Lives
                inside the position:relative wrapper so the measured row box maps
                1:1 onto `top`. Nothing here is a magic number: the two inline
                values are the live row box, and every colour/size comes from
                tokens in styles/diff-hover.css. `onMouseDown` preventDefault is
                load-bearing — without it the click drops the line selection
                first, the gate goes false, and the button vanishes having done
                nothing. `tabIndex={-1}` is deliberate: a control that appears
                only under a hovering pointer would make Tab order flicker; the
                toolbar button and the row menu are the reachable entrances. */}
            {hoverStageBox && scope.direction !== null && !loading && !error ? (
              <button
                type="button"
                className="ag-hover-stage"
                style={{ top: hoverStageBox.top, height: hoverStageBox.height }}
                tabIndex={-1}
                title={t(STAGE_DIRECTION_COPY[scope.direction].hintKey)}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => void stageSelectedLines()}
              >
                <CheckSquareOutlined />
                <span>{t(STAGE_DIRECTION_COPY[scope.direction].toolbarKey)}</span>
                <span className="ag-hover-stage-count">{selectedLines.size}</span>
              </button>
            ) : null}
              </>
            )}
          </div>
        </>
      ) : (
        <div className="ag-diff-empty">
          <EmptyState title={t('diff.emptyTitle')} hint={t('diff.emptyHint')} />
        </div>
      )}
    </section>
  );
}
