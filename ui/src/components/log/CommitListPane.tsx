import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties } from 'react';
import { App as AntApp, Input, Modal, Spin, type InputRef } from 'antd';
import {
  AimOutlined,
  BranchesOutlined,
  EyeOutlined,
  PartitionOutlined,
  PauseCircleOutlined,
  PlayCircleOutlined,
  ReloadOutlined,
  SearchOutlined,
  UserOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { useVirtualizer } from '@tanstack/react-virtual';
import type {
  CommitDto,
  DropChangesDto,
  IdentityDto,
  LogFilterDto,
  LogSortDto,
  RebaseAction,
  ResetMode,
} from '../../api/types';
import { api, toApiError } from '../../api/commands';
import { CONFIG_SCOPE_LABEL } from '../../lib/configScope';
import { protectedPatternFor } from '../../lib/protectedBranches';
import {
  buildFixup,
  buildSquashCommits,
  buildSquashInto,
  shortcutBlockReason,
  squashIntoCandidates,
  type ShortcutResult,
} from '../../lib/rebaseShortcuts';
import { headRefKey, localRefKey, remoteRefKey, resolveRefKeys } from '../../lib/logRefSelect';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { epochRangeOf, filterKeyOf, useLogStore, type LogHighlightOptions, type LogShowOptions } from '../../store/logStore';
import { isMyCommit, meFilterOf, useIdentityStore } from '../../store/identityStore';
import type { MeFilter } from '../../store/identityStore';
import { useOpsStore } from '../../store/opsStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useUiStore } from '../../store/uiStore';
import { GIT_INPUT_READ_DEBOUNCE_MS } from '../../lib/debounce';
import { copyTextSafe, formatDateTime, formatLogTimestamp, shortHash } from '../../lib/format';
import { messageKeyOf, messageParamsOf, refreshRepoState } from '../../lib/repoOps';
import { RESET_MODE_LABEL, resetConfirmCopy } from '../../lib/resetOps';
import { commitDropConfirmCopy } from '../../lib/commitDropOps';
import { offerUndo } from '../../lib/undo';
import { advanceGraphLayout, COMMIT_ROW_HEIGHT, EMPTY_GRAPH_LAYOUT, gutterWidth, messageIndent, type GraphLayout } from '../../lib/graph';
import { logColumnTemplate } from '../../lib/logColumns';
import { scopeCrumbLabel, splitScopeCrumbs } from '../../lib/logScope';
import { FilterChip } from './FilterChip';
import { hasRefDrag, REF_DRAG_MIME } from '../../lib/refDrag';
import { edgeFor, edgeIndex, rowStepFor, stepList, viewportRows } from '../../lib/listNav';
import { MAX_VISIBLE_REF_CHIPS, refChipClass, visibleRefBadges } from '../../lib/refs';
import { item, openMenuForAnchor, openMenuForEvent, separator, type MenuEntry } from '../common/ContextMenu';
import { IconButton } from '../common/Ui';
import { ShallowNotice } from '../shell/ShallowNotice';
import { IncomingSummaryStrip } from './IncomingSummaryStrip';
import { CommitGraph } from './CommitGraph';
import { MoreFiltersPopover } from './MoreFiltersPopover';
import { BranchSelectDialog } from './BranchSelectDialog';
import { GotoRefDialog } from './GotoRefDialog';
import { loadedCommitOf, type GotoTarget } from '../../lib/gotoRef';
import { DROP_SCOPE_COPY, openRevertScopeConfirm } from './RevertFileDialog';
import { openMainlineDialog } from './MainlineDialog';
import { mainlineCommands, planMainline, type CherryPickAnswer } from './mainlineChoice';
import { revertCommandsOf } from './revertScope';

/**
 * Log filter debounce. DESIGN.md M3 Step 20 records "text+hash 输入（250ms 防抖）"
 * for the 2.4.2 filter bar; the 500ms in 2.13 is the commit-draft save, a different surface.
 * The value lives in lib/debounce because the patch preview answers typing at the
 * same rate on purpose — see that file for the measured cost behind it.
 */
const DEBOUNCE_MS = GIT_INPUT_READ_DEBOUNCE_MS;
/**
 * Prefetch trigger 8 rows before the bottom edge. Nothing in logStore mirrors
 * the 8: the store's numbers (`LOG_ROW_BUDGET`, `huntRounds`) bound what one
 * round fetches and how long an empty answer may be hunted, never when the next
 * ask starts. The 8 is this list's own latency runway — the scroll travel that
 * covers one round trip before the user hits the bottom. It is counted in rows
 * and scaled by `COMMIT_ROW_HEIGHT` (lib/graph, single source, whose own origin
 * is DESIGN.md 5.2 提交行), so the trigger follows the real row geometry.
 */
const LOAD_MORE_THRESHOLD = 8 * COMMIT_ROW_HEIGHT;
/** Every loaded commit is a keyboard destination; the footer and notices sit outside the row model. */
const allCommits = (): boolean => true;

/**
 * One `User ▸` entry. `needle` is what goes into `LogFilterDto.user`, which is
 * why it is not always `label`: a shared author name is filtered by address.
 */
/**
 * The `User ▸ me` hint: either why it is unusable, or which config layer the
 * identity came from.
 *
 * The two failure reasons stay separate on purpose: a read that succeeded and
 * found nothing is fixed by setting an identity, a read that failed by fixing git
 * access — and offering the wrong fix reads as a bug. When the engine could not
 * attribute the layer, no layer is invented.
 */
function meHint(
  me: MeFilter | null,
  identity: IdentityDto | null | undefined,
  t: (key: string) => string,
): string | undefined {
  if (me) return me.source ? t(CONFIG_SCOPE_LABEL[me.source]) : undefined;
  return t(identity ? 'log.meNotConfigured' : 'log.meUnavailable');
}

interface AuthorOption {
  needle: string;
  label: string;
  hint?: string;
}

/**
 * Packs the filter bar into the wire filter.
 *
 * The search box feeds either hash or text, never both: a 4-64 hex string is
 * overwhelmingly a hash the user pasted, and asking for it as message text
 * returns nothing. Regex mode disables that guess, because a hex-looking pattern
 * is then something the user wrote deliberately.
 *
 * range and paths come from the `>` panel (2.4.2) and pass through untouched —
 * that panel already normalized them, and re-deciding here would put the same
 * rule in two places.
 *
 * `sort` is written unconditionally, the default arm included: the DTO field is
 * `#[serde(default)]`, but pinning the value every time keeps "what order are
 * these rows in" answerable from the request alone, and makes `filterKeyOf`
 * keys line-stable whether the arm is default or chosen.
 */
export function filterOf(
  text: string,
  user: string | null,
  regex: boolean,
  matchCase: boolean,
  range: { since?: number; until?: number },
  paths: string[],
  sort: LogSortDto,
  // Graph Options (§5.1). Optional with default false so existing callers and
  // DTOs that predate these fields read as the default (off).
  firstParent = false,
  noMerges = false,
): LogFilterDto {
  const filter: LogFilterDto = {};
  const trimmed = text.trim();
  if (trimmed) {
    // Lower bound 4 = git's minimum abbreviation ("core.abbrev ... The minimum
    // length is 4", git-config). Upper bound 64 = SHA-256 hex; SHA-256 oids are
    // handled lossily here (DESIGN.md 4.10), but a 64-hex input is still a hash,
    // not message text.
    if (!regex && /^[0-9a-f]{4,64}$/i.test(trimmed)) filter.hash = trimmed;
    else filter.text = trimmed;
  }
  if (user) filter.user = user;
  if (regex) filter.regex = true;
  if (matchCase) filter.matchCase = true;
  if (range.since !== undefined) filter.since = range.since;
  if (range.until !== undefined) filter.until = range.until;
  if (paths.length > 0) filter.paths = paths;
  filter.sort = sort;
  if (firstParent) filter.firstParent = true;
  if (noMerges) filter.noMerges = true;
  return filter;
}

/** Translated rows the blank-area menu prints; the builder owns structure, the caller owns prose. */
export interface BlankMenuCopy {
  refresh: string;
  currentBranchOnly: string;
  showAllBranches: string;
  resetFilters: string;
  noFiltersHint: string;
  sort: string;
  sortCommitterTime: string;
  sortAuthorTime: string;
  sortTopo: string;
  sortTopoHint: string;
  showOptions: string;
  graph: string;
  columns: string;
  columnAuthor: string;
  columnTimestamp: string;
  tagNames: string;
  compactRefs: string;
  highlight: string;
  myCommits: string;
  mergeCommits: string;
  currentBranchHighlight: string;
  firstParent: string;
  noMerges: string;
  noHeadHint: string;
}

/**
 * The branch scope the log answers for right now. `allBranches` is the app's
 * own vocabulary for an empty selection — the toolbar chip prints
 * `log.clearBranches` (「All branches」) there — so the toggle needs no third
 * state: anything pinned is "not all branches" and the row offers the release.
 */
export interface BlankMenuScope {
  head: string | null;
  allBranches: boolean;
}

/**
 * Every filter the log currently answers to, as booleans.
 *
 * `regex` and `matchCase` are deliberately absent: `filterOf` sends them only as
 * modifiers of `text`/`hash`, so either flag alone leaves the fetched rows
 * untouched. Greying Reset over a lone modifier and then "resetting" nothing
 * would be the noise the design row forbids.
 */
export interface BlankMenuFilters {
  text: boolean;
  user: boolean;
  date: boolean;
  paths: boolean;
  branches: boolean;
  /** Graph Options are row-set filters too: they arm Reset Filters (§5.1). */
  firstParent: boolean;
  noMerges: boolean;
}

export interface BlankMenuActions {
  refresh: () => void;
  /** Same toggle the `Branch ▸ HEAD` row and the row badge use. */
  toggleHead: () => void;
  clearBranches: () => void;
  resetSearchBox: () => void;
  resetFilters: () => void;
  toggleGraph: () => void;
  setShowOption: <K extends keyof LogShowOptions>(key: K, value: LogShowOptions[K]) => void;
  setHighlightOption: <K extends keyof LogHighlightOptions>(key: K, value: LogHighlightOptions[K]) => void;
  graph: boolean;
  /** Graph Options (§5.1): row-set filters, not display preferences. */
  firstParent: boolean;
  noMerges: boolean;
  setFirstParent: (value: boolean) => void;
  setNoMerges: (value: boolean) => void;
  show: LogShowOptions;
  highlight: LogHighlightOptions;
  /** The arm the list is currently walked in (appStore `logSort`). */
  sort: LogSortDto;
  /** Picking an arm: persists and re-asks the current question in the new order. */
  setSort: (sort: LogSortDto) => void;
}

/**
 * The blank-area context menu (DESIGN.md 2.12.6 「提交列表空白」).
 *
 * Lives as a pure builder for the same reason `diffMenus.blankAreaMenu` does:
 * the interesting decisions are structural — which rows exist, which flip their
 * label with state, which is honest-disabled and with what reason — and
 * `__tests__/blankMenu.test.ts` pins that table in plain Node. `Sort ▸` picks
 * the engine walk order (`LogFilterDto.sort`, ledger ④): three arms, always
 * exactly one checked — the default arm renders checked too, because the walk
 * always HAS an order and a menu that shows "nothing selected" would be the
 * lie. Picking an arm rides the existing filter-change path (the sort value
 * joins `filterOf` and `filterKeyOf`), so the pagination cursors restart with
 * the new order instead of mixing two orders in one page sequence.
 */
export function blankMenuEntries(
  copy: BlankMenuCopy,
  scope: BlankMenuScope,
  filters: BlankMenuFilters,
  actions: BlankMenuActions,
): MenuEntry[] {
  const filtersActive =
    filters.text || filters.user || filters.date || filters.paths || filters.branches || filters.firstParent || filters.noMerges;
  return [
    item({ id: 'refresh', label: copy.refresh, onSelect: actions.refresh }),
    item({
      id: 'branch-scope',
      // One row, two wordings (the design's `/`): the label names where the
      // click takes you. The app's own word for an empty selection is 「All
      // branches」 — the toolbar chip prints exactly that — so an unpinned log
      // offers the exclusive pin and any pinned scope offers the release. No
      // `checked`: a command saying 「Show Current Branch Only」 cannot also
      // claim to be the current state.
      label: scope.allBranches ? copy.currentBranchOnly : copy.showAllBranches,
      // Only the pin needs a HEAD to point at; releasing a pin never does —
      // the detached-HEAD truth `branchMenu`'s HEAD row states, narrowed to
      // the half that applies here.
      disabled: scope.allBranches && scope.head === null,
      hint: scope.allBranches && scope.head === null ? copy.noHeadHint : undefined,
      // Replacing the scope, not merging into it: from a multi-branch pin the
      // exclusive row still means ONLY the current branch, so the old pins go
      // first. React batches the two sets, so the fetch effect sees one change.
      onSelect: () => {
        actions.clearBranches();
        if (scope.allBranches) actions.toggleHead();
      },
    }),
    item({
      id: 'reset-filters',
      label: copy.resetFilters,
      disabled: !filtersActive,
      hint: filtersActive ? undefined : copy.noFiltersHint,
      // Two lanes, one gesture: the search box is component state feeding the
      // store through a debounce, so clearing only the store would let the box
      // re-type the filter back once the debounce fires.
      onSelect: () => {
        actions.resetSearchBox();
        actions.resetFilters();
      },
    }),
    separator(),
    item({
      id: 'sort',
      label: copy.sort,
      // Radio group, not checkboxes: the walk has exactly one order at any
      // moment, so exactly one arm is checked — including the default arm,
      // which is a real choice the engine implements, not an absence.
      children: [
        item({
          id: 'sort-committer-time',
          label: copy.sortCommitterTime,
          checked: actions.sort === 'committer_time',
          onSelect: () => actions.setSort('committer_time'),
        }),
        item({
          id: 'sort-author-time',
          label: copy.sortAuthorTime,
          checked: actions.sort === 'author_time',
          onSelect: () => actions.setSort('author_time'),
        }),
        item({
          id: 'sort-topo',
          label: copy.sortTopo,
          checked: actions.sort === 'topo',
          // The bounded streaming topo walk keeps git --date-order's residual
          // blind spot (a not-yet-discovered long branch can trail its
          // ancestors); the hint is the honest one-sentence disclosure, shown
          // as the row's tooltip.
          hint: copy.sortTopoHint,
          onSelect: () => actions.setSort('topo'),
        }),
      ],
    }),
    item({
      id: 'show-options',
      label: copy.showOptions,
      children: [
        item({ id: 'graph', label: copy.graph, checked: actions.graph, onSelect: actions.toggleGraph }),
        item({
          id: 'first-parent',
          label: copy.firstParent,
          checked: actions.firstParent,
          onSelect: () => actions.setFirstParent(!actions.firstParent),
        }),
        item({
          id: 'no-merges',
          label: copy.noMerges,
          checked: actions.noMerges,
          onSelect: () => actions.setNoMerges(!actions.noMerges),
        }),
        item({
          id: 'columns',
          label: copy.columns,
          children: [
            item({
              id: 'column-author',
              label: copy.columnAuthor,
              checked: actions.show.author,
              onSelect: () => actions.setShowOption('author', !actions.show.author),
            }),
            item({
              id: 'column-timestamp',
              label: copy.columnTimestamp,
              checked: actions.show.commitTimestamp,
              onSelect: () => actions.setShowOption('commitTimestamp', !actions.show.commitTimestamp),
            }),
          ],
        }),
        item({
          id: 'tag-names',
          label: copy.tagNames,
          checked: actions.show.tagNames,
          onSelect: () => actions.setShowOption('tagNames', !actions.show.tagNames),
        }),
        item({
          id: 'compact-refs',
          label: copy.compactRefs,
          checked: actions.show.compactRefs,
          onSelect: () => actions.setShowOption('compactRefs', !actions.show.compactRefs),
        }),
        separator(),
        item({ id: 'highlight-header', label: copy.highlight, disabled: true }),
        item({
          id: 'my-commits',
          label: copy.myCommits,
          checked: actions.highlight.myCommits,
          onSelect: () => actions.setHighlightOption('myCommits', !actions.highlight.myCommits),
        }),
        item({
          id: 'merge-commits',
          label: copy.mergeCommits,
          checked: actions.highlight.mergeCommits,
          onSelect: () => actions.setHighlightOption('mergeCommits', !actions.highlight.mergeCommits),
        }),
        item({
          id: 'current-branch',
          label: copy.currentBranchHighlight,
          checked: actions.highlight.currentBranch,
          onSelect: () => actions.setHighlightOption('currentBranch', !actions.highlight.currentBranch),
        }),
      ],
    }),
  ];
}

export function CommitListPane() {
  const { t, i18n } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const repoId = repo?.repoId ?? '';
  const head = repo?.snapshot?.head ?? null;
  // The Sort ▸ arm (ledger ④): a per-machine view preference, so it lives with
  // the other UI preferences in appStore and survives restarts via
  // `ai-git.logSort` — not through the log store's JSON options document.
  const logSort = useAppStore((state) => state.logSort);
  const setLogSort = useAppStore((state) => state.setLogSort);
  const commits = useLogStore((state) => state.commits);
  const loading = useLogStore((state) => state.loading);
  const loadingMore = useLogStore((state) => state.loadingMore);
  const hasMore = useLogStore((state) => state.hasMore);
  const error = useLogStore((state) => state.error);
  const branchTree = useLogStore((state) => state.branchTree);
  // A boolean for the fetch effect rather than the dto itself: `branchTree` gets a
  // fresh object identity on every `loadBranches`, and `runRefresh` calls
  // `loadBranches`, so an identity dependency would feed every fetch back into the
  // effect. Whether the tree is READ is all the gate needs.
  //
  // `branchLoading` is deliberately NOT read here even though the gate reasons about
  // the read settling. It is the fetch cycle's own self-edge: `runRefresh` →
  // `loadBranches` flips it `true` then `false`, and as an effect dependency each flip
  // re-ran the fetch — which flips it again — so a repo with live update on fetched
  // `repo_log` + `repo_branch_tree` in an unbounded loop (the blank-first-screen
  // incident's `Maximum update depth exceeded`, at ~50 cycles/s). The read is driven
  // by the panes' own repo-change effects and by `runRefresh`, never by this gate, so
  // the tree still lands; the gate only needs the durable `branchTreeKnown`, and a
  // tree that goes unread after being known leaves the selection deliberately
  // unresolved rather than fetching a lying empty list.
  const branchTreeKnown = useLogStore((state) => state.branchTree !== null);
  const selectedRefs = useLogStore((state) => state.selectedRefs);
  const toggleBranch = useLogStore((state) => state.toggleBranch);
  const focusRef = useLogStore((state) => state.focusRef);
  const scopeCrumbs = splitScopeCrumbs(selectedRefs);
  const clearBranches = useLogStore((state) => state.clearBranches);
  const userFilter = useLogStore((state) => state.userFilter);
  const setUserFilter = useLogStore((state) => state.setUserFilter);
  const filterText = useLogStore((state) => state.filterText);
  const setFilterText = useLogStore((state) => state.setFilterText);
  const matchCase = useLogStore((state) => state.matchCase);
  const setMatchCase = useLogStore((state) => state.setMatchCase);
  const regex = useLogStore((state) => state.regex);
  const setRegex = useLogStore((state) => state.setRegex);
  const dateFrom = useLogStore((state) => state.dateFrom);
  const dateTo = useLogStore((state) => state.dateTo);
  const filterPaths = useLogStore((state) => state.paths);
  const clearMore = useLogStore((state) => state.clearMore);
  const scanStalled = useLogStore((state) => state.scanStalled);
  const scanRepeat = useLogStore((state) => state.scanRepeat);
  const pathFilter = useLogStore((state) => state.pathFilter);
  const showGraph = useLogStore((state) => state.showGraph);
  const setShowGraph = useLogStore((state) => state.setShowGraph);
  const firstParent = useLogStore((state) => state.firstParent);
  const setFirstParent = useLogStore((state) => state.setFirstParent);
  const noMerges = useLogStore((state) => state.noMerges);
  const setNoMerges = useLogStore((state) => state.setNoMerges);
  const show = useLogStore((state) => state.show);
  const setShowOption = useLogStore((state) => state.setShowOption);
  const highlight = useLogStore((state) => state.highlight);
  const setHighlightOption = useLogStore((state) => state.setHighlightOption);
  const liveUpdate = useLogStore((state) => state.liveUpdate);
  const setLiveUpdate = useLogStore((state) => state.setLiveUpdate);
  const refreshLog = useLogStore((state) => state.refresh);
  const loadMore = useLogStore((state) => state.loadMore);
  const selectCommit = useLogStore((state) => state.selectCommit);
  const resetForRepo = useLogStore((state) => state.resetForRepo);
  const loadBranches = useLogStore((state) => state.loadBranches);
  // `undefined` = not read yet, `null` = the read failed, a dto = the answer
  // (possibly an incomplete one). The three states stay distinct because the menu
  // hint has to name the right one.
  const identity = useIdentityStore((state) => (repoId ? state.identities[repoId] : undefined));
  const openDialog = useUiStore((state) => state.openDialog);
  const openCommitDiff = useDiffStore((state) => state.openCommitDiff);
  const opsBlocked = useOpsStore((state) => (repoId ? state.states[repoId]?.blocked ?? false : false));
  // Protected-branch pre-flight (DESIGN.md 2.10.4): HEAD's branch comes from the
  // snapshot `applyNotice` already keeps fresh and the root from the same
  // `selectActiveRepo` the other panes use, so no extra command is dispatched per
  // render. The helper answers through `effectiveGit`, so a repository override is
  // honored exactly as the engine honors it; the selector returns a string|null
  // primitive, which keeps the zustand comparison stable. Detached HEAD has no
  // branch name and the engine guards only a named HEAD, so it matches nothing.
  const repoRoot = repo?.root ?? null;
  const headBranch = repo?.snapshot?.headBranch ?? null;
  const protectedPattern = useSettingsStore((state) => protectedPatternFor(state.settings, repoRoot, headBranch));

  const [searchValue, setSearchValue] = useState(filterText);
  const searchRef = useRef<InputRef | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const lastRepo = useRef<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const anchorRef = useRef<string | null>(null);
  const [rewordTarget, setRewordTarget] = useState<CommitDto | null>(null);
  const [rewordMessage, setRewordMessage] = useState('');
  const [branchSelectOpen, setBranchSelectOpen] = useState(false);
  const [gotoOpen, setGotoOpen] = useState(false);

  useEffect(() => {
    const timer = window.setTimeout(() => setFilterText(searchValue), DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [searchValue, setFilterText]);

  useEffect(() => {
    if (!repoId) return;
    if (lastRepo.current !== repoId) {
      lastRepo.current = repoId;
      resetForRepo(repoId);
      setSearchValue('');
      setSelectedIds([]);
      anchorRef.current = null;
      void loadBranches(repoId);
    }
  }, [repoId, resetForRepo, loadBranches]);

  // Drop selections that are no longer part of the loaded log.
  useEffect(() => {
    if (selectedIds.length === 0) return;
    const known = new Set(commits.map((commit) => commit.id));
    const next = selectedIds.filter((id) => known.has(id));
    if (next.length !== selectedIds.length) setSelectedIds(next);
  }, [commits, selectedIds]);

  /**
   * The selection's live answer. The keys are the question's identity; the oids
   * are re-resolved from the tree on every ref refresh, so a fetch always walks
   * from the CURRENT tips — a move updates the answer instead of silently
   * pinning an old commit. Two refs sharing one tip resolve to one oid (the
   * resolver dedupes; the engine sorts roots itself), while each ref stays
   * individually answerable for staleness.
   */
  const resolved = useMemo(() => resolveRefKeys(branchTree, selectedRefs), [branchTree, selectedRefs]);
  const followsHead = selectedRefs.length === 0;
  const starts = useMemo(() => (followsHead ? (head ? [head] : []) : resolved.oids), [followsHead, head, resolved]);
  /** The moving piece: HEAD's tip when nothing pins it down (2.4.2), the pinned refs' live tips when something does. */
  const startsKey = starts.join(',');
  const range = useMemo(() => epochRangeOf(dateFrom, dateTo), [dateFrom, dateTo]);
  const filter = useMemo(
    () => filterOf(filterText, userFilter, regex, matchCase, range, filterPaths, logSort, firstParent, noMerges),
    [filterText, userFilter, regex, matchCase, range, filterPaths, logSort, firstParent, noMerges],
  );
  const fKey = filterKeyOf(filter);
  /**
   * Everything the user asked for, minus the piece that moves on its own.
   *
   * Splitting the question from the tip that answers it is what lets `▶` hold the rows.
   * Because the selection is keyed by REFS, a move cannot change the question: HEAD
   * moving — or a pinned branch moving, which the oid-keyed selection used to hide —
   * changes the fetched tips without changing what was asked, so the fetch effect can
   * tell "the repository moved" apart from "the user wants something else" — and only
   * the first is what the pin pauses.
   */
  const refsKey = selectedRefs.join(',');
  const questionKey = `${repoId}|${refsKey}|${fKey}`;

  const runRefresh = useCallback(() => {
    if (!repoId) return;
    scrollRef.current?.scrollTo({ top: 0 });
    void refreshLog(repoId, starts, selectedRefs, filter);
    void loadBranches(repoId);
    // starts/refs/filter keys capture the payload; arrays are recreated each render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [repoId, startsKey, refsKey, fKey, refreshLog, loadBranches]);

  /**
   * The last question the fetch effect answered. Deliberately not the tip: the effect
   * exists to answer questions, and a tip move is not one.
   *
   * A ref rather than store state because nothing renders from it, and because writing
   * it during render would make the effect depend on its own output.
   */
  const answeredFor = useRef<string | null>(null);

  useEffect(() => {
    if (!repoId) return;
    // A pinned selection whose tree has not been READ cannot be resolved to oids
    // yet, and `refresh` reads an empty start list as "show nothing" — fetching
    // now would flash an empty list that contradicts the toolbar chip and correct
    // itself once the tree lands. An unanswered question beats a lying list, so
    // hold until the read settles: a successful read flips `branchTreeKnown` and
    // reruns this effect through that dependency. A failed read leaves the tree
    // unread (or at its previous value), and the selection stays deliberately
    // unresolved — the fetch waits for an answer the store actually has. The read
    // itself is driven from outside this effect (see the `branchTreeKnown` note
    // above), so holding here cannot strand the read.
    if (selectedRefs.length > 0 && !branchTreeKnown) return;
    // `▶`: the repository moved but nothing was asked, so hold the rows. Releasing the
    // pin reruns this effect through its own dependency and refetches from there, which
    // is why releasing needs no separate "update now" action.
    if (!liveUpdate && answeredFor.current === questionKey) return;
    answeredFor.current = questionKey;
    runRefresh();
  }, [repoId, questionKey, startsKey, selectedRefs.length, branchTreeKnown, liveUpdate, runRefresh]);

  /**
   * The visible rows answer for refs the repository no longer points at — in
   * one of two ways, which get two sentences.
   *
   * Read from the store's own record of what the current rows were fetched with
   * rather than from a mirrored HEAD: that record is the only thing that can agree
   * with what is actually on screen, so `↻` or an app-made commit clearing the
   * notice is not a second flag to keep in sync — the fetch updates the record and
   * the notice goes away.
   *
   * MOVED: the fetched ref keys still are the selection (`lastStartRefs` matches
   * `refsKey`, so the rows answer THIS question), but the tips resolved from them
   * now differ from the tips the walk actually started at. Under the oid-keyed
   * selection this was only detectable for HEAD, so a pinned branch could move in
   * silence; with ref keys the same snapshot comparison covers every selection.
   * `lastStarts.length > 0` keeps the notice quiet for rows that were never
   * fetched (after a repo reset the records are empty, and "empty differs from the
   * live tip" is an artifact of that, not staleness).
   *
   * GONE: a selected ref is absent from a READ tree, so no fetch will ever answer
   * for it again and the rows are frozen at a commit that no ref names. The
   * resolver reports EVERY key as missing while the tree is unread, so
   * `branchTreeKnown` is what keeps "not read yet" from being printed as
   * "deleted"; once the tree is read, absence from it is all the app can know of
   * deletion.
   */
  const lastStarts = useLogStore((state) => state.lastStarts);
  const lastStartRefs = useLogStore((state) => state.lastStartRefs);
  const staleMoved =
    lastStarts.length > 0 && lastStartRefs.join(',') === refsKey && lastStarts.join(',') !== startsKey;
  const staleGone = branchTreeKnown && !followsHead && resolved.missing.length > 0;

  useEffect(() => {
    const handler = () => runRefresh();
    window.addEventListener('ag:log-refresh', handler);
    return () => window.removeEventListener('ag:log-refresh', handler);
  }, [runRefresh]);

  useEffect(() => {
    const focus = () => {
      searchRef.current?.focus();
      searchRef.current?.select();
    };
    window.addEventListener('ag:focus-log-search', focus);
    return () => window.removeEventListener('ag:focus-log-search', focus);
  }, []);

  /**
   * The lane fold across refresh renders (DESIGN.md 4.5 「泳道计算增量追加，不重算
   * 全图」): a scroll-continuation page recomputes only its own rows and returns the
   * loaded ones as the same objects, because [`layoutRow`] chains — each row's
   * `before` is the previous row's `after` — and [`advanceGraphLayout`] re-verifies
   * the loaded prefix by (id, parents) content, so a list replaced at the head or a
   * repository switch replays honestly instead of trusting array identity. The fold
   * deliberately survives a rebuilt commits array (the store re-sorts on every
   * fetch), which a `useMemo(commits)` could not — the fold is the layout state,
   * not a derived value.
   */
  const graphLayoutRef = useRef<GraphLayout>(EMPTY_GRAPH_LAYOUT);
  graphLayoutRef.current = advanceGraphLayout(graphLayoutRef.current, commits);
  const graphLayout = graphLayoutRef.current;
  const layouts = graphLayout.layouts;
  /**
   * One gutter width for the whole pane (DESIGN.md 5.2 「泳道列」).
   *
   * It is pane-level because every row has to draw its lanes at the same x: a per-row
   * width would shift the verticals between rows as lanes open and close. `gutterWidth`
   * hugs the lanes the loaded history actually opens (D232) — 14px for a one-lane trunk,
   * 94 for a palette-full pane, 190 at capacity — so a plain linear history no longer
   * pays a flat 90px column and starts its messages ~81px from the trunk line.
   *
   * Recomputed when the loaded rows change, which is also when the lanes change — the
   * virtualizer keeps only a slice of rows mounted, so the width must come from the full
   * loaded list rather than from what happens to be on screen, or the column would jitter
   * while scrolling. The fold carries the running widest-row aggregate precisely because
   * an appended tail cannot see the busiest row of the already-loaded prefix.
   */
  const gutterW = gutterWidth(graphLayout.maxLaneCount);
  /**
   * The column labels exist for assistive technology only (D176).
   *
   * The reference draws no header row at all: the bar above the list already
   * says what the list is filtered by, and this header's text column repeated
   * `文本或哈希` — the exact words of the search field directly above it — so the
   * row cost a row of list height on every screenshot to say nothing new. It cannot
   * simply be deleted, though: a `gridcell` is only named through the `columnheader` of
   * column it sits in, so the row stays in the DOM, clipped to zero height and
   * out of the scroller's flow. Nothing below has to be offset by it, which is
   * why the virtualiser no longer takes a `scrollMargin`.
   */
  const headerVisible = commits.length > 0;
  const columnTemplate = logColumnTemplate({ showGraph, show });
  // Honest saturation (DESIGN.md D139 ④, same rule as the path-filter banner below): past
  // MAX_LANES the row folds the excess branches into the node lane, so the fan it draws is
  // condensed rather than false — but "condensed" is still something the reader has to know
  // to read the graph correctly. The fold's running flag keeps a saturated prefix row
  // honest after later quiet pages; the tail alone could not see it.
  const graphSaturated = graphLayout.saturated;
  // "me" is the repository's configured commit identity (DESIGN.md 5.5), not a
  // guess from the visible rows: filtering to the newest author silently hid
  // every row on a repository whose tip was committed by somebody else.
  const me = useMemo(() => meFilterOf(identity ?? null), [identity]);

  /**
   * The `User ▸` author list: one entry per author *identity* present in the
   * loaded rows, in newest-first order like the list itself.
   *
   * Two rules keep the entries honest: a name shared by several addresses becomes
   * one entry *per address* (filtered by address, because `LogFilter.user`
   * compares verbatim, and one row silently selecting three people's commits is a
   * filter that lies), and the configured "me" is dropped because `me` already
   * sits above the separator with its provenance.
   *
   * Deliberately *not* capped: the list is already bounded upstream (only loaded
   * rows count, and 4.5 bounds those), and `.ag-menu` scrolls at
   * `--ag-menu-max-h`, so any truncation here would only make some contributors
   * unreachable while adding nothing.
   */
  const authorOptions = useMemo(() => {
    const byName = new Map<string, Map<string, number>>();
    for (const commit of commits) {
      const emails = byName.get(commit.authorName) ?? new Map<string, number>();
      emails.set(commit.authorEmail, (emails.get(commit.authorEmail) ?? 0) + 1);
      byName.set(commit.authorName, emails);
    }
    const out: AuthorOption[] = [];
    for (const [name, emails] of byName) {
      if (emails.size > 1) {
        for (const email of emails.keys()) {
          if (email === me?.needle) continue;
          out.push({ needle: email, label: name, hint: email });
        }
        continue;
      }
      if (name === me?.needle) continue;
      out.push({ needle: name, label: name });
    }
    return out;
  }, [commits, me]);

  const virtualizer = useVirtualizer({
    count: commits.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => COMMIT_ROW_HEIGHT,
    // No `scrollMargin`: the label row above the rows is clipped to zero height
    // and out of flow (D176), so row 0 starts at the top of the scroll box.
    overscan: 16,
  });

  const onScroll = () => {
    const node = scrollRef.current;
    if (!node || !hasMore || loadingMore) return;
    if (node.scrollTop + node.clientHeight >= node.scrollHeight - LOAD_MORE_THRESHOLD) {
      void loadMore();
    }
  };

  // DESIGN.md 2.9.3 「树/列表方向键 + Enter」 for the log itself. This list cannot
  // use `useListNav` even though the contract is shared: the hook measures its page
  // off `container.children[first]` and scrolls to `container.children[active]`, and
  // both break under the virtualiser — the container's only child is the
  // total-height `.ag-log-virtual` wrapper, and the highlighted row is not mounted
  // once it leaves the overscan window. So the keyboard half is wired directly onto
  // the scroller, on the same arithmetic the hook calls (`rowStepFor`/`stepList`/
  // `edgeFor`/`edgeIndex`), the way `ChangeTree.tsx` had to before the hook grew the
  // same virtualiser branch.
  /**
   * `-1` means "nothing highlighted yet", not "row zero": the first arrow key
   * enters at the end the key travels toward. Reset when the listing changes shape
   * (filter, refresh, page) because an index is meaningless across a rebuild — the
   * commit it pointed at may no longer be in the loaded window.
   */
  const [activeRow, setActiveRow] = useState(-1);
  useEffect(() => {
    setActiveRow((current) => (current >= commits.length ? -1 : current));
  }, [commits]);
  const rowIdBase = useId();
  const rowId = (index: number): string => `${rowIdBase}-row-${index}`;

  /**
   * Drag-and-drop scoping (2.4.1 拖拽 P2). The drop names ONE ref, so it goes
   * through `focusRef` rather than `toggleBranch`: the tree's own click and the
   * menu's ticks are two gestures with two meanings, and a drop is a tree click
   * by another hand. The pane is the target because the rows are virtualised —
   * a drop handler per row would only exist for the mounted slice.
   */
  const [dropArmed, setDropArmed] = useState(false);
  const onRefDragOver = (event: React.DragEvent<HTMLDivElement>) => {
    if (!hasRefDrag(event.dataTransfer.types)) return;
    // Claiming the drop is what turns the cursor into a copy affordance; without
    // preventDefault the browser treats the pane as a non-target and fires no drop.
    event.preventDefault();
    event.dataTransfer.dropEffect = 'copy';
    setDropArmed(true);
  };
  const onRefDragLeave = (event: React.DragEvent<HTMLDivElement>) => {
    // `dragleave` also fires when moving between the pane's own children; only a
    // leave that ends outside the pane clears the highlight.
    if (event.currentTarget.contains(event.relatedTarget as Node | null)) return;
    setDropArmed(false);
  };
  const onRefDrop = (event: React.DragEvent<HTMLDivElement>) => {
    if (!hasRefDrag(event.dataTransfer.types)) return;
    event.preventDefault();
    setDropArmed(false);
    const key = event.dataTransfer.getData(REF_DRAG_MIME);
    if (key) focusRef(key);
  };

  // Keep the highlighted row inside the scroll box. The virtualiser owns the scroll
  // position, so asking it is the only way a page jump can reach an unmounted row;
  // `align: 'auto'` scrolls the minimum distance and leaves an already-visible row
  // exactly where it is.
  useEffect(() => {
    if (activeRow < 0) return;
    virtualizer.scrollToIndex(activeRow, { align: 'auto' });
  }, [activeRow, virtualizer]);

  /**
   * Point the list's single tab stop at the row the pointer just touched, without
   * stealing focus from whatever the user was typing (the `ChangeTree` rationale,
   * repeated here because the two hosts are edited apart): the click itself still
   * selects through `onRowClick`; this only moves the arrow-key position.
   */
  const claimRowFocus = (event: React.MouseEvent, index: number) => {
    setActiveRow(index);
    const list = scrollRef.current;
    if (list && !list.contains(document.activeElement) && event.button === 0) {
      list.focus({ preventScroll: true });
    }
  };

  const onListKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    // A dialog, menu or the palette already owns the keystroke.
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    // The page length is measured, not imported: `COMMIT_ROW_HEIGHT` is the number
    // the virtualiser lays out with, and the scroller's `clientHeight` is what the
    // user can actually see — both change together with density, neither drifts.
    const step = rowStepFor(event.key, viewportRows(scrollRef.current?.clientHeight ?? 0, COMMIT_ROW_HEIGHT));
    if (step !== null) {
      const next = stepList(commits.length, allCommits, activeRow, step);
      if (next === null) return;
      event.preventDefault();
      setActiveRow(next);
      return;
    }
    const edge = edgeFor(event.key);
    if (edge !== null) {
      const next = edgeIndex(commits.length, allCommits, edge);
      if (next === null) return;
      event.preventDefault();
      setActiveRow(next);
      return;
    }
    if (event.key === 'Enter') {
      // Enter means exactly what the row's context-menu 「显示差异」 / Ctrl+D entry
      // means — the read-only diff — and nothing else: reset, cherry-pick and
      // revert stay pointer-and-confirm verbs. `target === currentTarget` is the
      // control guard in its exact form here: the only elements inside the
      // scroller that can hold focus are the rows' host (the container itself, via
      // `aria-activedescendant`) and the empty-state/scan 「继续」 buttons, and
      // Enter on one of those must stay the button's own press.
      if (event.target !== event.currentTarget) return;
      if (activeRow < 0 || activeRow >= commits.length) return;
      const commit = commits[activeRow];
      if (!commit) return;
      event.preventDefault();
      void showCommitDiff(commit);
    }
    // Escape, Tab and the horizontal arrows fall through on purpose: the log has
    // no inner layer to collapse, so 「逐层退出」 at this surface means letting the
    // key reach the shell behind it.
  };

  const branchMenu = (anchor: HTMLElement) => {
    // Wireframe DESIGN.md 5.5: `Select…` first, then the quick rows, then
    // each ref section as a ▸ flyout — the old flat disabled headers could not
    // collapse and pushed remote tips arbitrarily far down. The primitive's
    // `children` flyout renders `aria-haspopup`/`aria-expanded` itself (the
    // same shape `diffMenus` pins), so no menu plumbing was touched here.
    const remoteSubmenus = (branchTree?.remotes ?? [])
      .filter((group) => group.branches.length > 0)
      .map((group) =>
        item({
          id: `remote-${group.remote}`,
          label: `${t('log.remote')}: ${group.remote}`,
          children: group.branches.map((branch) =>
            item({
              // Menu ids and checks ride the REF KEY, not `branch.id`: two refs
              // sharing one tip (a local branch and its synced remote) must stay
              // distinguishable here or their rows would both light up.
              id: `remote-${remoteRefKey(group.remote, branch.name)}`,
              label: `${group.remote}/${branch.name}`,
              checked: selectedRefs.includes(remoteRefKey(group.remote, branch.name)),
              onSelect: () => toggleBranch(remoteRefKey(group.remote, branch.name)),
            }),
          ),
        }),
      );
    const localItems = (branchTree?.local ?? []).map((branch) =>
      item({
        id: `local-${localRefKey(branch.name)}`,
        label: branch.name,
        checked: selectedRefs.includes(localRefKey(branch.name)),
        onSelect: () => toggleBranch(localRefKey(branch.name)),
      }),
    );
    // An empty ▸ would be a dead flyout, so an empty or unread section stays a
    // disabled row and its hint names which of the two it is (D32).
    const localEntry =
      branchTree === null
        ? item({ id: 'local', label: t('log.local'), disabled: true, hint: t('common.loading') })
        : localItems.length === 0
          ? item({ id: 'local', label: t('log.local'), disabled: true, hint: t('log.noBranches') })
          : item({ id: 'local', label: t('log.local'), children: localItems });
    const entries: MenuEntry[] = [
      item({
        id: 'select',
        label: t('log.select'),
        // `run()` closes the menu and restores focus to the anchor before this
        // fires, so the modal receives focus from a settled menu.
        onSelect: () => setBranchSelectOpen(true),
      }),
      item({
        id: 'all',
        label: t('log.clearBranches'),
        checked: selectedRefs.length === 0,
        onSelect: clearBranches,
      }),
      item({
        id: 'head',
        label: t('log.head'),
        // The HEAD row toggles the same key the rest of the app would derive for
        // that ref: attached → the branch it points at, detached → the raw oid,
        // which the resolver answers with itself. Checking `head` alone would
        // leave an attached HEAD unchecked while `main` shows checked.
        checked: selectedRefs.includes(headRefKey(head, headBranch) ?? ''),
        disabled: !head,
        onSelect: () => {
          const key = headRefKey(head, headBranch);
          if (key !== null) toggleBranch(key);
        },
      }),
      separator(),
      localEntry,
      ...remoteSubmenus,
    ];
    openMenuForAnchor(anchor, entries);
  };

  const userMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, [
      item({ id: 'all-users', label: t('log.allUsers'), checked: userFilter === null, onSelect: () => setUserFilter(null) }),
      item({
        id: 'me',
        label: me ? `${t('log.me')} (${me.label})` : t('log.me'),
        checked: me !== null && userFilter === me.needle,
        // Honest disabled state (D32): the read failed or nothing is configured,
        // so selecting it would filter every row out of the Log.
        disabled: me === null,
        // The hint is read, not hovered for: `hint` is appended to the label.
        hint: meHint(me, identity, t),
        onSelect: () => me && setUserFilter(me.needle),
      }),
      separator(),
      ...authorOptions.map((author) =>
        item({
          id: `author-${author.needle}`,
          label: author.label,
          hint: author.hint,
          checked: userFilter === author.needle,
          onSelect: () => setUserFilter(author.needle),
        }),
      ),
    ]);
  };

  const showMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, [
      item({
        id: 'first-parent',
        label: t('log.firstParent'),
        checked: firstParent,
        onSelect: () => setFirstParent(!firstParent),
      }),
      item({
        id: 'no-merges',
        label: t('log.noMerges'),
        checked: noMerges,
        onSelect: () => setNoMerges(!noMerges),
      }),
      item({
        id: 'compact-refs',
        label: t('log.compactRefs'),
        checked: show.compactRefs,
        onSelect: () => setShowOption('compactRefs', !show.compactRefs),
      }),
      item({
        id: 'tag-names',
        label: t('log.tagNames'),
        checked: show.tagNames,
        onSelect: () => setShowOption('tagNames', !show.tagNames),
      }),
      item({
        id: 'columns',
        label: t('log.columns'),
        children: [
          item({
            id: 'column-author',
            label: t('log.columnAuthor'),
            checked: show.author,
            onSelect: () => setShowOption('author', !show.author),
          }),
          item({
            id: 'column-timestamp',
            label: t('log.columnTimestamp'),
            checked: show.commitTimestamp,
            onSelect: () => setShowOption('commitTimestamp', !show.commitTimestamp),
          }),
        ],
      }),
      separator(),
      item({ id: 'highlight-header', label: t('log.highlight'), disabled: true }),
      item({
        id: 'my-commits',
        label: t('log.myCommits'),
        checked: highlight.myCommits,
        onSelect: () => setHighlightOption('myCommits', !highlight.myCommits),
      }),
      item({
        id: 'merge-commits',
        label: t('log.mergeCommits'),
        checked: highlight.mergeCommits,
        onSelect: () => setHighlightOption('mergeCommits', !highlight.mergeCommits),
      }),
      item({
        id: 'current-branch',
        label: t('log.currentBranchHighlight'),
        checked: highlight.currentBranch,
        onSelect: () => setHighlightOption('currentBranch', !highlight.currentBranch),
      }),
    ]);
  };

  /**
   * Store half of the blank menu's `Reset Filters`: every field `filterOf`
   * sends, plus the branch pins the `starts` payload walks. The search box is
   * NOT cleared here — the blank menu's row calls this together with
   * `setSearchValue('')`, because the debounce would otherwise re-type the
   * filter straight back. `regex`/`matchCase` are reset for completeness (they
   * never gate the row, but a reset that leaves a lone modifier set would
   * leave the next typed text behaving differently from the last).
   */
  const resetAllFilters = useCallback(() => {
    setFilterText('');
    setUserFilter(null);
    setRegex(false);
    setMatchCase(false);
    clearMore();
    clearBranches();
    // Graph Options narrow the row set too, so Reset Filters must clear them
    // (otherwise the button would be enabled over a filter it cannot reset).
    setFirstParent(false);
    setNoMerges(false);
  }, [
    setFilterText,
    setUserFilter,
    setRegex,
    setMatchCase,
    clearMore,
    clearBranches,
    setFirstParent,
    setNoMerges,
  ]);

  /**
   * DESIGN.md 2.12.6 「提交列表空白」: the blank-area menu. Structure and
   * enablement live in the pure `blankMenuEntries`; this call site only reads
   * the live state and translates — mirroring how `showMenu`/`branchMenu` keep
   * their entries next to their data.
   */
  const onBlankContextMenu = (event: React.MouseEvent) => {
    // Row right-clicks bubble here without stopPropagation (the row menu opens
    // from `onRowContextMenu`); a second menu at the same point would just
    // replace the row's, so anything inside a row is not ours.
    if ((event.target as HTMLElement).closest('.ag-commit-row')) return;
    openMenuForEvent(event, blankMenuEntries(
      {
        refresh: t('log.refresh'),
        currentBranchOnly: t('log.currentBranchOnly'),
        showAllBranches: t('log.showAllBranches'),
        resetFilters: t('log.resetFilters'),
        noFiltersHint: t('log.noFiltersToReset'),
        sort: t('log.sort'),
        sortCommitterTime: t('log.sortCommitterTime'),
        sortAuthorTime: t('log.sortAuthorTime'),
        sortTopo: t('log.sortTopo'),
        sortTopoHint: t('log.sortTopoHint'),
        showOptions: t('log.show'),
        graph: t('log.graph'),
        columns: t('log.columns'),
        columnAuthor: t('log.columnAuthor'),
        columnTimestamp: t('log.columnTimestamp'),
        tagNames: t('log.tagNames'),
        compactRefs: t('log.compactRefs'),
        highlight: t('log.highlight'),
        myCommits: t('log.myCommits'),
        mergeCommits: t('log.mergeCommits'),
        currentBranchHighlight: t('log.currentBranchHighlight'),
        firstParent: t('log.firstParent'),
        noMerges: t('log.noMerges'),
        noHeadHint: t('log.noHeadToPinHint'),
      },
      { head, allBranches: selectedRefs.length === 0 },
      {
        // Either text lane counts: the box holds what the next debounce will
        // fetch, the store holds what the rows currently answer to — Reset
        // clears both, so it must be actionable while either is non-empty.
        text: searchValue.trim() !== '' || filterText.trim() !== '',
        user: userFilter !== null,
        date: dateFrom !== null || dateTo !== null,
        paths: filterPaths.length > 0,
        branches: selectedRefs.length > 0,
        firstParent,
        noMerges,
      },
      {
        refresh: runRefresh,
        toggleHead: () => {
          const key = headRefKey(head, headBranch);
          if (key !== null) toggleBranch(key);
        },
        clearBranches,
        resetSearchBox: () => setSearchValue(''),
        resetFilters: resetAllFilters,
        toggleGraph: () => setShowGraph(!showGraph),
        setShowOption,
        setHighlightOption,
        graph: showGraph,
        firstParent,
        noMerges,
        setFirstParent,
        setNoMerges,
        show,
        highlight,
        // Not in the filters block above: sort orders the rows but filters
        // nothing, so it never enables Reset Filters.
        sort: logSort,
        setSort: setLogSort,
      },
    ));
  };

  const commitIndex = useMemo(() => {
    const map = new Map<string, number>();
    commits.forEach((commit, index) => map.set(commit.id, index));
    return map;
  }, [commits]);

  /** §5.4: apply a target from GotoRefDialog — or a commit found via its ref tip — as one inspect action. */
  const goToTarget = (target: GotoTarget) => {
    const loadedId = loadedCommitOf(target, commits);
    if (loadedId !== null) {
      const index = commitIndex.get(loadedId);
      if (index !== undefined) {
        setSelectedIds([loadedId]);
        anchorRef.current = loadedId;
        setActiveRow(index);
        virtualizer.scrollToIndex(index, { align: 'center' });
        void selectCommit(repoId, loadedId);
      }
      return;
    }
    if (target.kind === 'ref') {
      // Tip not among the loaded rows: re-scope at the ref and clear the text
      // lane, so the next fetch is the branch's own history rather than a message search.
      focusRef(target.refKey);
      setRegex(false);
      setSearchValue('');
      setFilterText('');
      message.info(t('log.gotoRefScoped', { ref: target.name }));
      return;
    }
    if (target.kind === 'hash') {
      // The store's exact-hash lane (filterOf's hex arm). Mirror the prefix into
      // the box too: the 250ms debounce then re-affirms the same value instead of
      // erasing this filter with a stale search string.
      setRegex(false);
      setSearchValue(target.hash);
      setFilterText(target.hash);
      message.info(t('log.gotoRefHashFiltered', { hash: target.hash }));
    }
  };

  const selectedSet = useMemo(() => new Set(selectedIds), [selectedIds]);
  /** Oldest → newest, matching git's todo/cherry-pick application order. */
  const selectedCommits = useMemo(
    () =>
      commits
        .filter((commit) => selectedSet.has(commit.id))
        .slice()
        .sort((left, right) => (commitIndex.get(right.id) ?? 0) - (commitIndex.get(left.id) ?? 0)),
    [commits, selectedSet, commitIndex],
  );

  const afterMutation = useCallback(async () => {
    await refreshRepoState(repoId, { log: true, stash: true });
  }, [repoId]);

  const runAction = useCallback(
    async (
      action: () => Promise<{ conflicted?: number; message?: string } | void>,
      successMessage: string,
      undoKinds?: string[],
    ) => {
      if (!repoId) return;
      try {
        // Anchor for the undo offer's freshness gate: `action` issues the
        // mutation, so the start instant must be read before awaiting it.
        const startedAtMs = Date.now();
        const result = await action();
        // An action may name its own success line when the engine's answer is more specific
        // than the menu label — a partial drop reports which route it took and how many
        // descendants moved, which the caller only learns after the dispatch. Everything
        // else (failure lane, refresh, undo offer) stays in this one place.
        message.success(result?.message ?? successMessage);
        await afterMutation();
        if (result && typeof result.conflicted === 'number' && result.conflicted > 0) {
          message.warning(t('conflict.files', { count: result.conflicted }));
        }
        if (undoKinds) await offerUndo(repoId, undoKinds, startedAtMs);
      } catch (failure) {
        const key = messageKeyOf(failure);
        // The spread fills `{{context}}` for the refusals that carry a number —
        // the hard-reset guard's row count and `history_order.*`'s ceiling and
        // stale count, both of which this pane's dispatches can raise.
        message.error(t(key, { defaultValue: key, ...messageParamsOf(failure) }));
        await afterMutation();
      }
    },
    [repoId, message, t, afterMutation],
  );

  const showCommitDiff = async (commit: CommitDto) => {
    if (!repoId) return;
    try {
      const detail = await api.repoLogDetail(repoId, commit.id);
      const first = detail.changedFiles[0];
      if (first) openCommitDiff(repoId, commit.id, first.path);
      else message.info(t('diff.noHunks'));
    } catch (requestError) {
      const apiError = toApiError(requestError);
      message.error(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
    }
  };

  const checkoutRevision = (id: string) =>
    runAction(
      async () => {
        if (!repoId) return;
        // A detached checkout is still a branch switch for the user, so it gets the
        // same 4.10 pre-checkout cancel as the named-branch lanes.
        api.cancelRepoReads(repoId);
        const snapshot = await api.dispatch({ type: 'checkoutRevision', repoId, id });
        useAppStore.getState().applySnapshot(snapshot);
      },
      t('log.checkoutRevisionDone'),
      ['checkout'],
    );

  const resetTo = (commit: CommitDto, mode: ResetMode) => {
    if (!repoId) return;
    modal.confirm({
      ...resetConfirmCopy(t, {
        surface: 'log',
        mode,
        hash: shortHash(commit.id),
        changes: repo?.snapshot?.changes ?? [],
      }),
      onOk: () =>
        runAction(
          async () => {
            // OK is the only place `ack` becomes true: the confirm copy above is
            // resetConfirmCopy, which names the at-risk files for hard mode, so the
            // user clicking OK *is* the acknowledgement the engine guard
            // (reset.hard_drops_work) demands. The engine still re-checks its own
            // dirty rows — this dialog is the second guard, not the guard.
            const snapshot = await api.dispatch({
              type: 'resetTo',
              repoId,
              id: commit.id,
              mode,
              ack: true,
            });
            useAppStore.getState().applySnapshot(snapshot);
          },
          t('log.resetDone'),
          ['reset'],
        ),
    });
  };

  const cherryPick = (targets: CommitDto[]) => {
    if (!repoId || targets.length === 0) return;
    // D87: a merge refuses without a mainline and a non-merge refuses with one — both
    // facts are knowable from `parents` before any dispatch, so the dialog asks first
    // instead of eating `merge_pick.needs_choice`, and `mainlineChoice` splits the
    // series into runs the wire can actually express (merge runs carry the choice,
    // non-merge runs omit the key). Parent subjects come from the loaded log; a
    // parent outside the loaded window falls back to its short id inside the plan.
    const subjectOf = (id: string) => commits.find((entry) => entry.id === id)?.summary;
    const plan = planMainline(targets, subjectOf);
    const dispatchAnswer = (answer: CherryPickAnswer) => {
      const commands = mainlineCommands(plan, repoId, answer);
      // Cancel: zero commands and zero toast — the series simply never happened.
      if (commands.length === 0) return;
      void runAction(
        async () => {
          // Sequential on purpose: the engine applies each batch AncestorsFirst and
          // does not roll back a mid-list failure, so a later run must not race an
          // earlier one's error. Snapshots land per command so the UI follows each
          // committed step.
          let conflicted = 0;
          for (const command of commands) {
            const snapshot = await api.dispatch(command);
            useAppStore.getState().applySnapshot(snapshot);
            conflicted += snapshot.status.conflicted;
          }
          return { conflicted };
        },
        t('log.cherryPicked', { count: targets.length }),
      );
    };
    if (!plan.needsDialog) {
      dispatchAnswer({ status: 'no-choice' });
      return;
    }
    // One dialog for the whole series (the wire carries a single mainline per batch),
    // opened BEFORE anything is dispatched.
    openMainlineDialog(modal, t, {
      maxSelectable: plan.maxSelectable,
      merges: plan.merges,
      confirm: (mainline) => dispatchAnswer({ status: 'chosen', mainline }),
      cancel: () => dispatchAnswer({ status: 'cancelled' }),
    });
  };

  const revertCommits = (targets: CommitDto[]) => {
    if (!repoId || targets.length === 0) return;
    // The confirmation IS the scope selection (DESIGN.md 2.11.4 「可取消勾选
    // 文件」), so the checklist lives inside this one modal.confirm instead of a
    // separate picker: a two-step flow would let the range the user confirms and the
    // range the picker holds disagree — a flow that can contradict itself. The
    // gating and the detail fetch are shared with the details-pane toolbar through
    // `openRevertScopeConfirm` (brief §2.1) so they exist exactly once.
    openRevertScopeConfirm(modal, t, {
      title: t('log.revertTitle', { hash: shortHash(targets[0].id), count: targets.length }),
      repoId,
      // The selection, in whatever order the list holds it: the engine re-ranks a
      // multi-commit dispatch topologically (revert newest-first, cherry-pick
      // oldest-first), so the UI must not pre-sort — a second opinion on order in two
      // layers is one opinion too many, and the two would disagree on merge history.
      // The one exception is the merge/non-merge run split inside `revertCommandsOf`:
      // that is not a second opinion on ORDER (runs preserve this order) but the only
      // way to express "these commits take a parent, those must not carry one".
      ids: targets.map((target) => target.id),
      // One dispatch per run, never one per file: looping per file would turn one user
      // intent into N nearly-empty commits (brief §0). An untouched checklist still
      // answers one command with no `paths` key, byte-identical to the pre-checklist
      // dialog (`revertCommandsOf` → `revertCommandOf`).
      run: (answer) =>
        runAction(
          async () => {
            // Sequential on purpose: the engine does not roll back a mid-list failure, so
            // a later run must not race an earlier one's error, and snapshots land per
            // command so the UI follows each committed step.
            let conflicted = 0;
            for (const command of revertCommandsOf(repoId, answer)) {
              const snapshot = await api.dispatch(command);
              useAppStore.getState().applySnapshot(snapshot);
              conflicted += snapshot.status.conflicted;
            }
            return { conflicted };
          },
          t('log.reverted', { count: targets.length }),
        ),
    });
  };

  const dropCommit = (commit: CommitDto) => {
    if (!repoId) return;
    modal.confirm({
      // `commit.id === head`, not `commit.onCurrent`: the engine routes on
      // `head == target`, and `onCurrent` stays false for the tip under detached
      // HEAD, which would print the replayed-commit sentence for a hard reset.
      ...commitDropConfirmCopy(t, { hash: shortHash(commit.id), isTip: commit.id === head }),
      onOk: () =>
        runAction(
          async () => {
            const snapshot = await api.dispatch({ type: 'dropCommit', repoId, id: commit.id });
            useAppStore.getState().applySnapshot(snapshot);
          },
          t('log.dropped'),
          ['drop_commit'],
        ),
    });
  };

  /**
   * 「Drop Selected Changes」(DESIGN.md 2.11.4) — remove one commit's changes to the
   * checked files only. Shares the revert dialog because the confirmation *is* the scope
   * selection there too; only the verbs and the merge verdict differ (`copy` / `danger`).
   */
  const dropSelectedChanges = (commit: CommitDto) => {
    if (!repoId) return;
    openRevertScopeConfirm(modal, t, {
      title: t('log.dropSelectedTitle', { hash: shortHash(commit.id) }),
      repoId,
      ids: [commit.id],
      copy: DROP_SCOPE_COPY,
      danger: true,
      // A merge is not executable here even though a whole-commit revert is: the engine
      // diffs a merge against its first parent, so "these files of this merge" does not
      // describe anything the sequencer could replay (drop.merge_in_history).
      mergeRefuses: true,
      // Destructured rather than positional: the drop flow has no parent answer to care
      // about, and naming the one field it reads keeps that intent visible if a third
      // answer field ever arrives.
      run: ({ paths }) =>
        runAction(
          async () => {
            // Nothing unchecked → the plain Drop Commit command, so the whole-commit lane
            // stays the single implementation of "drop" and the toast stays `log.dropped`.
            if (paths === undefined) {
              const snapshot = await api.dispatch({ type: 'dropCommit', repoId, id: commit.id });
              useAppStore.getState().applySnapshot(snapshot);
              return;
            }
            const changes = await api.dispatch({ type: 'dropCommitPaths', repoId, id: commit.id, paths });
            // The engine's answer, not the UI's guess, is the toast: a selection the user did
            // not realise was complete is reported as a drop, and the descendant count is the
            // part of "history was rewritten" they can still act on. `runAction`'s refresh
            // picks up the new snapshot and the parked-sequencer state (2.10.2 banner).
            return { message: dropChangesNote(changes) };
          },
          t('log.dropped'),
          ['drop_commit'],
        ),
    });
  };

  /** One sentence per engine route; see `dropScope*` in locales/log.ts for why three exist. */
  const dropChangesNote = (changes: DropChangesDto): string => {
    if (changes.route === 'whole_commit') return t('log.dropScopeWholeCommit');
    const removed = t('log.dropScopeFiles', { count: changes.paths.length });
    const rewritten =
      changes.replayed > 0 ? ` ${t('log.dropScopeRewritten', { count: changes.replayed })}` : '';
    const stopped = changes.conflictPending ? ` ${t('log.dropScopeStopped')}` : '';
    return `${removed}${rewritten}${stopped}`;
  };

  const openReword = (commit: CommitDto) => {
    setRewordTarget(commit);
    setRewordMessage(commit.summary);
  };

  const submitReword = () => {
    const target = rewordTarget;
    if (!repoId || !target) return;
    const text = rewordMessage.trim();
    if (!text) return;
    const isHead = target.id === head;
    setRewordTarget(null);
    const apply = () =>
      runAction(
        async () => {
          const snapshot = await api.dispatch({ type: 'reword', repoId, id: target.id, message: text });
          useAppStore.getState().applySnapshot(snapshot);
        },
        t('log.reworded'),
        ['reword'],
      );
    if (isHead) {
      void apply();
      return;
    }
    // Rewording a non-HEAD commit rewrites history: explicit confirmation.
    modal.confirm({
      title: t('log.rewordConfirmTitle', { hash: shortHash(target.id) }),
      content: t('log.rewordConfirmBody'),
      okText: t('log.rewordConfirm'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: apply,
    });
  };

  const openInteractiveRebase = useCallback(() => {
    if (!repoId) {
      message.warning(t('rebase.noRange'));
      return;
    }
    if (opsBlocked) {
      message.warning(t('conflict.blocksCommit'));
      return;
    }
    // selectedCommits is oldest → newest: the boundary is the oldest selection.
    const boundaryId = selectedCommits[0]?.id ?? commits[0]?.id;
    const boundary = boundaryId ? commits.findIndex((commit) => commit.id === boundaryId) : -1;
    if (boundary < 0) {
      message.warning(t('rebase.noRange'));
      return;
    }
    const range = commits.slice(0, boundary + 1);
    const oldest = range[range.length - 1];
    const parent = oldest?.parents[0];
    if (!parent) {
      message.warning(t('rebase.rootCommit'));
      return;
    }
    const entries = range
      .slice()
      .reverse()
      .map((commit) => ({ action: 'pick' as RebaseAction, id: commit.id, summary: commit.summary }));
    openDialog({ kind: 'interactiveRebase', upstream: parent, entries, truncated: hasMore });
  }, [repoId, selectedCommits, commits, hasMore, openDialog, message, t, opsBlocked]);

  /**
   * Right-click rewrite shortcuts (Squash Commits / Fixup / Squash Into).
   * They only build a todo; the interactive rebase dialog still opens for review
   * and its Start button is the one path that dispatches `startRebase`.
   * Every gate is conservative: a view that cannot prove a contiguous
   * first-parent range from loaded rows is disabled rather than guessed.
   */
  const shortcutMessage = (key: string): string => {
    switch (key) {
      case 'conflict.blocksCommit':
        return t('conflict.blocksCommit');
      case 'log.protectedBranchHint':
        return t('log.protectedBranchHint');
      case 'rebase.hintTruncated': return t('rebase.hintTruncated');
      case 'rebase.hintFiltered':
        return t('rebase.hintFiltered');
      case 'rebase.hintCurrentBranch':
        return t('rebase.hintCurrentBranch');
      case 'rebase.hintContiguous':
        return t('rebase.hintContiguous');
      case 'rebase.hintSelectTwo':
        return t('rebase.hintSelectTwo');
      case 'rebase.hintParentMissing':
        return t('rebase.hintParentMissing');
      case 'rebase.hintNoTarget':
        return t('rebase.hintNoTarget');
      case 'rebase.hintMerge':
        return t('rebase.hintMerge');
      case 'rebase.rootCommit':
        return t('rebase.rootCommit');
      case 'rebase.errLeadingSquash':
        return t('rebase.errLeadingSquash');
      default:
        return t('rebase.invalid_todo');
    }
  };

  const shortcutState = {
    opsBlocked,
    protectedBranch: Boolean(protectedPattern),
    hasMore,
    logSort,
    firstParent,
    noMerges,
    filterActive:
      filterText.trim() !== '' ||
      searchValue.trim() !== '' ||
      userFilter !== null ||
      dateFrom !== null ||
      dateTo !== null ||
      filterPaths.length > 0,
    branchScoped: selectedRefs.length > 0,
    detached: (repo?.snapshot?.detached ?? false) || !head,
  };
  const shortcutBlockedKey = shortcutBlockReason(shortcutState);
  const shortcutHint = shortcutBlockedKey ? shortcutMessage(shortcutBlockedKey) : undefined;

  const runRebaseShortcut = (result: ShortcutResult) => {
    if (!repoId) {
      message.warning(t('rebase.noRange'));
      return;
    }
    if (shortcutBlockedKey) {
      message.warning(shortcutMessage(shortcutBlockedKey));
      return;
    }
    if (hasMore) {
      message.warning(t('rebase.hintTruncated'));
      return;
    }
    if (!result.ok) {
      message.warning(shortcutMessage(result.errorKey));
      return;
    }
    openDialog({ kind: 'interactiveRebase', upstream: result.upstream, entries: result.entries, truncated: hasMore });
  };

  useEffect(() => {
    window.addEventListener('ag:interactive-rebase', openInteractiveRebase);
    return () => window.removeEventListener('ag:interactive-rebase', openInteractiveRebase);
  }, [openInteractiveRebase]);

  useEffect(() => {
    const openGoto = () => setGotoOpen(true);
    window.addEventListener('ag:goto-ref', openGoto);
    return () => window.removeEventListener('ag:goto-ref', openGoto);
  }, []);

  /**
   * Opens the compare view for this commit against one resolved revision
   * (2.14.2 提交右键). The right side carries the branch *name*, not the hex id
   * the tree also stores: the dialog title quotes these labels and a name reads,
   * a hash does not — `rev_parse` accepts either.
   */
  const openCompareWith = (commit: CommitDto, revision: string, label: string) =>
    openDialog({
      kind: 'compare',
      left: commit.id,
      right: revision,
      leftLabel: shortHash(commit.id),
      rightLabel: label,
    });

  /**
   * The `Compare with Branch…` flyout: the same local/remote layout the filter
   * bar's branch menu uses, so branch names sit in the place the user already
   * learned. Entry ids key the menu rows by name, not by the branch id, because
   * two branches on one commit would otherwise collide.
   */
  const compareBranchEntries = (commit: CommitDto): MenuEntry[] => {
    const entries: MenuEntry[] = [];
    const local = branchTree?.local ?? [];
    if (local.length > 0) {
      entries.push(item({ id: 'compare-local-header', label: t('log.local'), disabled: true }));
      for (const branch of local) {
        entries.push(
          item({
            id: `compare-local-${branch.name}`,
            label: branch.name,
            onSelect: () => openCompareWith(commit, branch.name, branch.name),
          }),
        );
      }
    }
    for (const group of branchTree?.remotes ?? []) {
      entries.push(
        separator(),
        item({ id: `compare-remote-${group.remote}`, label: `${t('log.remote')}: ${group.remote}`, disabled: true }),
      );
      for (const branch of group.branches) {
        const full = `${group.remote}/${branch.name}`;
        entries.push(
          item({
            id: `compare-remote-${full}`,
            label: full,
            onSelect: () => openCompareWith(commit, full, full),
          }),
        );
      }
    }
    return entries;
  };

  const commitMenu = (commit: CommitDto): MenuEntry[] => {
    const isHead = commit.id === head;
    const rewriteHint = opsBlocked ? t('conflict.blocksCommit') : undefined;
    // Precedence, stated once because ContextMenu renders at most one hint per row
    // (and a row must never stack two): opsBlocked wins over protection. A paused
    // operation explains a strictly larger blast radius than the branch rule does.
    const protectedHint = protectedPattern ? t('log.protectedBranchHint') : undefined;
    const blockingHint = rewriteHint ?? protectedHint;
    const compareBranches = compareBranchEntries(commit);
    // Rewrite shortcuts: one gate for all three, then a per-row reason.
    const squashInto = squashIntoCandidates(commits, commit.id);
    const fixupHint = shortcutHint ?? (() => {
      const built = buildFixup(commits, commit);
      return built.ok ? undefined : shortcutMessage(built.errorKey);
    })();
    const squashIntoHint =
      shortcutHint ??
      (commit.parents.length > 1
        ? t('rebase.hintMerge')
        : squashInto.length === 0
          ? t('rebase.hintNoTarget')
          : undefined);
    return [
      item({ id: 'show-diff', label: t('context.showDiff'), shortcut: 'Ctrl+D', onSelect: () => void showCommitDiff(commit) }),
      // Read-only compare (DESIGN.md 2.14.2): it computes nothing outside the repo's
      // objects, so neither opsBlocked nor branch protection may gate it — those
      // guard writes, and disabling a viewer teaches users the menu lies.
      item({
        id: 'compare-checkout',
        label: t('compare.menuCommitLocal'),
        onSelect: () => openDialog({ kind: 'compareLocal', rev: commit.id }),
      }),
      ...(compareBranches.length > 0
        ? [item({ id: 'compare-branch', label: t('compare.menuCommitBranch'), children: compareBranches })]
        : []),
      separator(),
      item({
        id: 'checkout',
        label: t('log.checkoutRevision'),
        disabled: Boolean(rewriteHint),
        hint: rewriteHint,
        onSelect: () => checkoutRevision(commit.id),
      }),
      item({ id: 'new-branch', label: t('context.newBranchHere'), onSelect: () => openDialog({ kind: 'newBranch', at: commit.id }) }),
      item({ id: 'new-tag', label: t('context.newTagHere'), onSelect: () => openDialog({ kind: 'createTag', at: commit.id }) }),
      item({
        id: 'push-up-to-here',
        label: t('log.pushUpToHere'),
        onSelect: () => openDialog({ kind: 'push', upToHere: commit.id, branch: branchTree?.head ?? undefined }),
      }),
      item({
        id: 'cherry-pick',
        label: t('log.cherryPick'),
        disabled: Boolean(rewriteHint),
        hint: rewriteHint,
        onSelect: () => cherryPick([commit]),
      }),
      item({
        id: 'revert',
        label: t('context.revert'),
        disabled: Boolean(rewriteHint),
        hint: rewriteHint,
        onSelect: () => revertCommits([commit]),
      }),
      item({
        id: 'undo',
        label: t('context.undo'),
        // undoCommit is guarded on every mode, so protection joins the tip-only gate.
        // Same one-hint rule as above: not-a-tip explains the row first, protection second.
        disabled: !isHead || Boolean(blockingHint),
        hint: !isHead ? t('log.undoHeadOnly') : blockingHint,
        onSelect: () =>
          void runAction(
            async () => {
              const snapshot = await api.dispatch({ type: 'undoCommit', repoId });
              useAppStore.getState().applySnapshot(snapshot);
            },
            t('log.undone'),
          ),
      }),
      separator(),
      item({ id: 'reset-header', label: t('log.resetMenu'), disabled: true }),
      separator(),
      ...(['soft', 'mixed', 'hard', 'keep'] as ResetMode[]).map((mode) =>
        item({
          id: `reset-${mode}`,
          label: t(RESET_MODE_LABEL[mode]),
          danger: mode === 'hard',
          // Every reset mode moves the branch pointer, so every mode is guarded
          // (`ensure_branch_writable` runs before the mode is even consulted).
          disabled: Boolean(blockingHint),
          hint: blockingHint,
          onSelect: () => resetTo(commit, mode),
        }),
      ),
      separator(),
      item({
        id: 'drop',
        label: t('context.drop'),
        danger: true,
        disabled: Boolean(blockingHint),
        hint: blockingHint,
        onSelect: () => dropCommit(commit),
      }),
      item({
        id: 'drop-selected',
        label: t('context.dropSelected'),
        danger: true,
        disabled: Boolean(blockingHint),
        hint: blockingHint,
        onSelect: () => dropSelectedChanges(commit),
      }),
      item({
        id: 'reword',
        label: t('log.reword'),
        disabled: Boolean(blockingHint),
        hint: blockingHint,
        onSelect: () => openReword(commit),
      }),
      item({
        id: 'rebase',
        label: t('log.interactiveRebase'),
        disabled: Boolean(blockingHint),
        hint: blockingHint,
        onSelect: () => openInteractiveRebase(),
      }),
      item({
        id: 'fixup',
        label: t('rebase.menuFixup'),
        disabled: Boolean(fixupHint),
        hint: fixupHint,
        onSelect: () => runRebaseShortcut(buildFixup(commits, commit)),
      }),
      // A disabled parent cannot open its flyout (ContextMenu), so when the
      // gate is closed the row carries the hint itself instead of children.
      squashIntoHint
        ? item({ id: 'squash-into', label: t('rebase.menuSquashInto'), disabled: true, hint: squashIntoHint })
        : item({
            id: 'squash-into',
            label: t('rebase.menuSquashInto'),
            children: squashInto.map((target) => {
              const built = buildSquashInto(commits, commit.id, target.id);
              return item({
                id: `squash-into-${target.id}`,
                label: `${shortHash(target.id)} ${target.summary}`,
                disabled: !built.ok,
                hint: built.ok ? undefined : shortcutMessage(built.errorKey),
                onSelect: () => runRebaseShortcut(built),
              });
            }),
          }),
      separator(),
      item({ id: 'copy-hash', label: t('log.copyHash'), onSelect: () => void copyTextSafe(commit.id) }),
      item({ id: 'copy-short', label: t('log.copyShortHash'), onSelect: () => void copyTextSafe(shortHash(commit.id)) }),
      item({ id: 'copy-message', label: t('log.copyMessage'), onSelect: () => void copyTextSafe(commit.summary) }),
    ];
  };

  const showDiffForPair = async (targets: CommitDto[]) => {
    if (!repoId || targets.length !== 2) return;
    const ordered = [...targets].sort((a, b) => a.time - b.time);
    for (const commit of ordered) await showCommitDiff(commit);
    message.success(t('log.compareSelectedDone'));
  };

  const batchMenu = (targets: CommitDto[]): MenuEntry[] => {
    const ids = targets.map((commit) => commit.id);
    const newest = targets[targets.length - 1];
    const rewriteHint = opsBlocked ? t('conflict.blocksCommit') : undefined;
    // Same precedence as commitMenu: opsBlocked first, protection second, one hint per row.
    const blockingHint = rewriteHint ?? (protectedPattern ? t('log.protectedBranchHint') : undefined);
    const squashResult = buildSquashCommits(commits, targets);
    const batchSquashHint = shortcutHint ?? (squashResult.ok ? undefined : shortcutMessage(squashResult.errorKey));
    return [
      item({
        id: 'show-diff',
        label: t('context.showDiff'),
        onSelect: () => newest && void showCommitDiff(newest),
      }),
      separator(),
      item({
        id: 'compare-selected',
        label: t('log.compareSelected', { count: ids.length }),
        disabled: ids.length !== 2,
        hint: ids.length !== 2 ? t('log.compareNeedsTwo') : undefined,
        onSelect: () => void showDiffForPair(targets),
      }),
      separator(),
      item({
        id: 'cherry-pick-selected',
        label: t('log.cherryPickSelected', { count: ids.length }),
        disabled: Boolean(rewriteHint),
        hint: rewriteHint,
        onSelect: () => cherryPick(targets),
      }),
      item({
        id: 'revert-selected',
        label: t('log.revertSelected', { count: ids.length }),
        disabled: Boolean(rewriteHint),
        hint: rewriteHint,
        onSelect: () => revertCommits(targets),
      }),
      item({
        id: 'copy-hashes',
        label: t('log.copyHashes'),
        onSelect: () => void copyTextSafe(ids.join('\n')),
      }),
      separator(),
      item({
        id: 'rebase-selected',
        label: t('log.interactiveRebase'),
        disabled: Boolean(blockingHint),
        hint: blockingHint,
        onSelect: () => openInteractiveRebase(),
      }),
      item({
        id: 'squash-commits',
        label: t('rebase.menuSquashCommits'),
        disabled: Boolean(batchSquashHint),
        hint: batchSquashHint,
        onSelect: () => runRebaseShortcut(buildSquashCommits(commits, targets)),
      }),
    ];
  };

  const onRowClick = (event: React.MouseEvent, commit: CommitDto) => {
    const index = commitIndex.get(commit.id) ?? 0;
    const anchorId = anchorRef.current;
    if (event.shiftKey && anchorId) {
      const from = commitIndex.get(anchorId);
      if (from !== undefined) {
        const [low, high] = from < index ? [from, index] : [index, from];
        setSelectedIds(commits.slice(low, high + 1).map((entry) => entry.id));
        void selectCommit(repoId, commit.id);
        return;
      }
    }
    if (event.ctrlKey || event.metaKey) {
      setSelectedIds((current) =>
        current.includes(commit.id) ? current.filter((id) => id !== commit.id) : [...current, commit.id],
      );
      anchorRef.current = commit.id;
    } else {
      setSelectedIds([commit.id]);
      anchorRef.current = commit.id;
    }
    void selectCommit(repoId, commit.id);
  };

  const onRowContextMenu = (event: React.MouseEvent, commit: CommitDto) => {
    if (!selectedSet.has(commit.id)) {
      setSelectedIds([commit.id]);
      anchorRef.current = commit.id;
    }
    const targets = selectedSet.has(commit.id) && selectedCommits.length > 1 ? selectedCommits : [commit];
    void selectCommit(repoId, commit.id);
    openMenuForEvent(event, targets.length > 1 ? batchMenu(targets) : commitMenu(commit));
  };

  return (
    <div
      className={`ag-commit-list-pane ${dropArmed ? 'is-drop-target' : ''}`}
      onDragOver={onRefDragOver}
      onDragLeave={onRefDragLeave}
      onDrop={onRefDrop}
    >
      <div className="ag-log-filterbar">
        {/* One bar, not two (D172). The reference keeps every filter and every
            action on a single row: the search field, the class filters, then the
            verbs. The second row was pure chrome — it pushed the list down by a
            row and made the actions read as a different toolbar from the filters
            they narrow. The two search modes sit *inside* the field's suffix, as
            in the reference: they refine the query, so they belong to the query's
            own box rather than to the row of independent filters beside it. */}
        <div className="ag-log-toolbar">
          <div className="ag-log-toolbar-filters">
            <Input
              ref={searchRef}
              size="small"
              className="ag-log-search"
              prefix={<SearchOutlined />}
              suffix={
                <span className="ag-log-search-modes">
                  <button
                    type="button"
                    className={`ag-toggle-btn is-inline ${regex ? 'is-active' : ''}`}
                    onClick={() => setRegex(!regex)}
                    title={t('log.regexHint')}
                    aria-pressed={regex}
                  >
                    .*
                  </button>
                  <button
                    type="button"
                    className={`ag-toggle-btn is-inline ${matchCase ? 'is-active' : ''}`}
                    onClick={() => setMatchCase(!matchCase)}
                    title={t('log.matchCase')}
                    aria-pressed={matchCase}
                  >
                    Cc
                  </button>
                </span>
              }
              placeholder={t('log.filterPlaceholder')}
              value={searchValue}
              onChange={(event) => setSearchValue(event.target.value)}
              spellCheck={false}
              allowClear
            />
            {/* The reference names the *filter*, then its value (D177): the chip
                reads 「分支 ⌄」 while it narrows nothing and 「分支：main ×」 once it
                does. The count it used to print could say that a scope existed
                without saying which, so the names had to be restated in a second
                bar below — one fact, two surfaces, and the top one always the
                weaker one. */}
            <FilterChip
              icon={<BranchesOutlined />}
              label={t('log.branch')}
              value={
                selectedRefs.length === 0
                  ? null
                  : `${scopeCrumbs.shown[0]?.label ?? ''}${
                      scopeCrumbs.hidden.length > 0 ? ` +${scopeCrumbs.hidden.length}` : ''
                    }`
              }
              title={
                selectedRefs.length === 0
                  ? t('log.branchMenuHint')
                  : [selectedRefs.map(scopeCrumbLabel).join(', '), t('log.branchMenuHint')].join('\n')
              }
              clearLabel={t('log.scopeClear')}
              onOpen={(anchor) => branchMenu(anchor)}
              onClear={clearBranches}
            />
            {/* The author filter is the same shape, and it is the one place the
                value has always been visible: it never had a second bar to say
                who the list is narrowed to. */}
            <FilterChip
              icon={<UserOutlined />}
              label={t('log.user')}
              value={userFilter}
              title={userFilter === null ? t('log.user') : `${t('log.user')}${t('log.filterSep')}${userFilter}`}
              clearLabel={t('log.filterClear')}
              onOpen={(anchor) => userMenu(anchor)}
              onClear={() => setUserFilter(null)}
            />
            <MoreFiltersPopover section="date" />
            <MoreFiltersPopover section="paths" />
          </div>
          <div className="ag-log-toolbar-meta">
            {selectedIds.length > 1 ? (
              <span className="ag-log-count" title={t('log.rangeHint')}>
                {t('log.selectedCount', { count: selectedIds.length })}
              </span>
            ) : null}
            {error ? <span className="ag-log-error">{t(error, { defaultValue: error })}</span> : null}
            <span className="ag-log-count">{t('log.commitCount', { count: commits.length })}</span>
          </div>
          <div className="ag-log-toolbar-actions">
            <IconButton title={t('log.refresh')} icon={<ReloadOutlined />} onClick={runRefresh} />
            <IconButton title={t('log.gotoRef')} icon={<AimOutlined />} onClick={() => setGotoOpen(true)} />
            {/*
              The glyph names the action, not the state (pause while following, play while
              held): a button's job is to be clicked. The state itself is said in words by
              the banner below, which — unlike this icon — cannot scroll out of view.
            */}
            <IconButton
              title={t(liveUpdate ? 'log.pauseLiveUpdate' : 'log.resumeLiveUpdate')}
              icon={liveUpdate ? <PauseCircleOutlined /> : <PlayCircleOutlined />}
              active={!liveUpdate}
              onClick={() => setLiveUpdate(!liveUpdate)}
            />
            <IconButton
              title={t('log.graph')}
              icon={<PartitionOutlined />}
              active={showGraph}
              onClick={() => setShowGraph(!showGraph)}
            />
            <IconButton title={t('log.show')} icon={<EyeOutlined />} onClick={(event) => showMenu(event.currentTarget)} />
            <IconButton
              title={t('palette.focusSearch')}
              icon={<SearchOutlined />}
              shortcut="Ctrl+F"
              onClick={() => searchRef.current?.focus()}
            />
          </div>
        </div>
        {pathFilter === 'unavailable' ? (
          // Above the list rather than in the toolbar strip: this qualifies every
          // row below it, so it must stay attached to what it describes and remain
          // visible while the list scrolls.
          <div className="ag-log-path-filter-warn" role="status">
            {t('log.pathFilterUnavailable')}
          </div>
        ) : null}
        {staleMoved || staleGone ? (
          // Same placement rule as the banner above: "these rows are older than the
          // repository" qualifies every row below it. It also carries the state that
          // the toolbar icon alone cannot hold — the icon scrolls away with the pane,
          // and without this sentence a pinned log is indistinguishable from a stale one.
          //
          // Two sentences, one row: MOVED says the same refs now point elsewhere
          // ("Update now" genuinely re-answers them); GONE says a selected ref no
          // longer exists, where "Update now" can only re-walk the refs that survived
          // and the dead key stays pinned until the user edits the selection — so the
          // GONE sentence must not promise what the button cannot do.
          //
          // Offers both exits, because they mean different things: "update" answers for
          // the live tip once and stays paused; "resume" ends the pause. Collapsing them
          // into one button would make it impossible to catch up without giving up the
          // pin you deliberately set. `resume` only while actually paused: a GONE row
          // stays stale even with live update ON (the missing key never resolves), and
          // a 「resume」 button that would resume nothing is the lie this row exists to
          // prevent.
          <div className="ag-log-live-update-warn" role="status">
            <span>{t(staleMoved ? 'log.liveUpdateStale' : 'log.selectedRefMissing')}</span>
            <button type="button" className="ag-log-scan-continue" onClick={runRefresh}>
              {t('log.liveUpdateNow')}
            </button>
            {!liveUpdate ? (
              <button type="button" className="ag-log-scan-continue" onClick={() => setLiveUpdate(true)}>
                {t('log.resumeLiveUpdate')}
              </button>
            ) : null}
          </div>
        ) : null}
        {/* Shallow disclosure (DESIGN.md 4.12): the engine says the object store
            holds only a slice of history, so "these rows are the whole history"
            must not be the reader's default assumption. Placement follows the
            two banners above — it qualifies every row below it. It never gates
            or shortens the list: the log shows exactly what the repository can
            answer, the notice only says why that answer has an edge. */}
        <ShallowNotice />
        {/* Lane saturation (D139): past MAX_LANES the row folds the excess branches into
            the node lane, so the fan it draws is condensed rather than false — but a
            condensed fan still has to be *named*, or the reader counts branches off the
            graph and gets a wrong answer with confidence. Same amber tier as the
            path-filter banner above: both report an answer that is incomplete, as opposed
            to the accent banner (a state the user chose) and the untinted record below.
            Above the list rather than at the rows because the saturated rows are scattered
            through it, and a per-row marker on a 185px column would be invisible at the one
            size where it matters. */}
        {graphSaturated && showGraph ? (
          <div className="ag-log-path-filter-warn" role="status">
            {t('log.graphLaneSaturated')}
          </div>
        ) : null}
        {/* The incoming record sits last, directly above the rows it names: unlike the
            three notices above — which qualify how far the whole list can be trusted —
            this one points at the specific rows now at the top, so it reads as their
            caption rather than another caveat. */}
        <IncomingSummaryStrip />
      </div>

      {/* No scope bar (D177): the branch chip above says `分支：main +2 ×` and
          offers the same way back to 「follow HEAD」, so a second line stating
          the same scope 30px lower would only be a second place to disagree. */}

      <div
        className="ag-log-scroll"
        ref={scrollRef}
        // One template for the header and every row: the cells below are the same
        // grid because they read the same custom property, so no width is written
        // twice and no header can drift from the column it names.
        style={
          {
            '--ag-log-columns': columnTemplate,
            '--ag-graph-gutter-w': `${gutterW}px`,
          } as CSSProperties
        }
        // `data-ag-row-nav` opts into the shared keyboard wash in list-nav.css; the
        // attribute (not a class) is the scope the wash's selector requires, and
        // this host sets it by hand because it wires the keyboard contract directly
        // instead of through `useListNav` (see the note above `activeRow`).
        data-ag-row-nav=""
        role="grid"
        aria-label={t('log.commitList')}
        // The virtualizer keeps only a slice of rows in the DOM, so the grid must
        // state the total itself; `-1` is the spec's value for "total unknown".
        aria-rowcount={hasMore ? -1 : commits.length + (headerVisible ? 1 : 0)}
        // Read-only until Enter: the grid's verbs are open-the-diff and open-the-
        // menu; every mutation stays in the context menu behind a confirm.
        aria-readonly="true"
        aria-activedescendant={activeRow >= 0 && activeRow < commits.length ? rowId(activeRow) : undefined}
        tabIndex={0}
        onKeyDown={onListKeyDown}
        onScroll={onScroll}
        onContextMenu={onBlankContextMenu}
      >
        {/* Column labels, read-only and invisible (D176). They have to be rows of
            this grid — ARIA only lets a `columnheader` name the `gridcell`s of the
            grid that owns it — but they take no space: the CSS clips the row to
            zero height, so the first commit sits directly under the toolbar the
            way the reference draws it. The graph cell is labelled rather than
            written: a visible word over a strip of lane colours would say
            less than the lanes do. */}
        {headerVisible ? (
          <div className="ag-log-header" role="row" aria-rowindex={1}>
            {showGraph ? (
              <span className="ag-log-header-cell is-gutter" role="columnheader" aria-label={t('log.columnGraph')} />
            ) : null}
            <span className="ag-log-header-cell is-text" role="columnheader">
              {t('log.columnText')}
            </span>
            {show.author ? (
              <span className="ag-log-header-cell" role="columnheader">
                {t('log.columnAuthor')}
              </span>
            ) : null}
            {show.commitTimestamp ? (
              <span className="ag-log-header-cell is-time" role="columnheader">
                {t('log.columnTimestamp')}
              </span>
            ) : null}
          </div>
        ) : null}
        {loading && commits.length === 0 ? (
          <div className="ag-log-loading">
            <Spin size="small" /> <span>{t('log.loading')}</span>
          </div>
        ) : commits.length === 0 ? (
          <div className="ag-log-empty">
            {scanStalled ? (
              <>
                <span>{t('log.scanStalledEmpty')}</span>
                <button type="button" className="ag-log-scan-continue" onClick={() => void loadMore()}>
                  {t('log.scanContinue')}
                </button>
              </>
            ) : pathFilter === 'unavailable' ? (
              // Nothing matched what could be checked, but not everything could be
              // checked: "no commits" would state a verdict the engine did not give.
              <span>{t('log.pathFilterEmptyUnknown')}</span>
            ) : pathFilter === 'applied' ? (
              // Every reachable commit was answered, so an empty list is a real
              // verdict — and naming it beats the unfiltered "no commits", which
              // reads as an empty repository to someone holding a path filter.
              <span>{t('log.pathFilterEmpty')}</span>
            ) : (
              <span>{t('log.noCommits')}</span>
            )}
          </div>
        ) : (
          <>
            {/* The virtualiser's total already includes `scrollMargin`; the wrapper
                is the list *after* the sticky header, so its painted height must
                exclude it or every scroll ends in a header-height of blank. */}
            <div className="ag-log-virtual" role="presentation" style={{ height: virtualizer.getTotalSize() }}>
              {virtualizer.getVirtualItems().map((virtualRow) => {
                const commit = commits[virtualRow.index];
                const layout = layouts[virtualRow.index];
                if (!commit) return null;
                const isMe = isMyCommit(me, commit);
                const isMerge = commit.parents.length > 1;
                const dim =
                  (isMe && !highlight.myCommits) ||
                  (isMerge && !highlight.mergeCommits) ||
                  (commit.onCurrent && !highlight.currentBranch);
                const visibleRefs = visibleRefBadges(commit.refs, {
                  tagNames: show.tagNames,
                  compact: show.compactRefs,
                });
                const shownRefs = visibleRefs.slice(0, MAX_VISIBLE_REF_CHIPS);
                const hiddenRefCount = visibleRefs.length - shownRefs.length;
                // Refs ride at the *tail* of the subject cell, not in a column of
                // their own (D173) and not at its head (D175): a track that had to
                // be budgeted in advance either ate the subject or collapsed to
                // zero on a narrow pane — where the refs then existed and painted
                // nothing. Head-placement cost the other thing a log is read for:
                // the subject started after the labels, at a different x on every
                // row. At the tail the text keeps one left edge, and the labels
                // sit where the reference puts them, against the author column.
                // No refs, no box: the block is omitted and the subject owns the
                // cell alone.
                const refsNode =
                  visibleRefs.length > 0 ? (
                    <span className="ag-commit-refs">
                      {shownRefs.map((badge) => (
                        <span key={`${badge.kind}:${badge.name}`} className={refChipClass(badge.kind)} title={badge.name}>
                          {badge.name}
                        </span>
                      ))}
                      {hiddenRefCount > 0 ? (
                        <span
                          className="ag-ref-chip is-more"
                          title={visibleRefs.map((badge) => badge.name).join('\n')}
                        >
                          +{hiddenRefCount}
                        </span>
                      ) : null}
                    </span>
                  ) : null;
                const selected = selectedSet.has(commit.id);
                return (
                  <div
                    key={commit.id}
                    id={rowId(virtualRow.index)}
                    role="row"
                    aria-rowindex={virtualRow.index + (headerVisible ? 2 : 1)}
                    // The highlight wash and the selection fill are two different
                    // facts on this surface: `is-active` marks where the arrow keys
                    // are (and is what the list-nav.css wash keys on), `is-selected`
                    // marks the Ctrl/Shift multi-pick. `aria-selected` follows the
                    // *selection* — a screen reader reading the active row must hear
                    // whether the user picked it, not merely where the caret sits.
                    aria-selected={selected}
                    className={[
                      'ag-commit-row',
                      activeRow === virtualRow.index ? 'is-active' : '',
                      selected ? 'is-selected' : '',
                      selected && selectedIds.length > 1 ? 'is-multi-selected' : '',
                      dim ? 'is-dimmed' : '',
                    ]
                      .filter(Boolean)
                      .join(' ')}
                    style={
                      {
                        position: 'absolute',
                        top: 0,
                        left: 0,
                        width: '100%',
                        height: COMMIT_ROW_HEIGHT,
                        transform: `translateY(${virtualRow.start}px)`,
                        // D235: the message hugs this row's own graph edge — the indent
                        // steps the text left by the lanes this row does not draw, so a
                        // trunk row in a seven-lane pane starts beside the trunk, not 96px
                        // further right. Negative, zero for the row the gutter was sized
                        // to, and 0 while the graph is hidden or the row is not laid out
                        // (no ink to hug). Only the subject cell spends it (app.css
                        // `.ag-commit-summary`); the gutter cell keeps its designed width.
                        '--ag-lane-indent': `${messageIndent(showGraph ? layout : undefined, gutterW)}px`,
                      } as CSSProperties
                    }
                    onMouseDown={(event) => claimRowFocus(event, virtualRow.index)}
                    onClick={(event) => onRowClick(event, commit)}
                    onContextMenu={(event) => onRowContextMenu(event, commit)}
                  >
                    {showGraph ? (
                      // Width comes from the scroller's `--ag-graph-gutter-w` (one
                      // value for the whole history) so the header's gutter cell and
                      // every row share it; the token stays the fallback in app.css.
                      // The cell is rendered even before a row's lanes are laid out,
                      // or the row's later cells would slide into the gutter track.
                      <span className="ag-graph-gutter" role="gridcell">
                        {layout ? <CommitGraph layout={layout} current={commit.onCurrent} gutterW={gutterW} /> : null}
                      </span>
                    ) : null}
                    <span className="ag-commit-summary" role="gridcell" title={commit.summary}>
                      <span className="ag-commit-subject">{commit.summary}</span>
                      {refsNode}
                    </span>
                    {show.author ? (
                      <span
                        className={isMe ? 'ag-commit-author is-mine' : 'ag-commit-author'}
                        role="gridcell"
                        title={`${commit.authorName} <${commit.authorEmail}>`}
                      >
                        {commit.authorName}
                      </span>
                    ) : null}
                    {show.commitTimestamp ? (
                      <span
                        className="ag-commit-time"
                        role="gridcell"
                        // D236: the cell itself prints the fixed absolute stamp, so the
                        // tooltip keeps the same minute in the locale's own shape
                        // (en-US: `12/19/2026, 19:02`) — the form a person quoting
                        // the row to a teammate would actually type.
                        title={formatDateTime(commit.time, i18n.language)}
                      >
                        {/* D236 (user: 时间需要固定格式，不要「几分钟之前」): every row prints
                            the same-shaped `YYYY-MM-DD HH:mm`. The D179 buckets (relative
                            / 昨天 / full) are gone: the relative label never named a
                            quotable minute, and its changing width reflowed the column
                            as rows aged in a stationary list. */}
                        {formatLogTimestamp(commit.time)}
                      </span>
                    ) : null}
                  </div>
                );
              })}
            </div>
            {/* DESIGN.md 5.10 「Log 分页加载」: a spinner row at the bottom of
                the list. Its height is honoured through height:
                var(--ag-commit-row-h) on `.ag-log-more` — the same row height the
                list itself lays out with (COMMIT_ROW_HEIGHT, lib/graph.ts, the
                token's TS mirror) — so the row adds exactly one line and its
                end-of-log replacement is the same height: no shift. */}
            {loadingMore ? (
              <div className="ag-log-more">
                <Spin size="small" /> <span>{t('log.loadMore')}</span>
              </div>
            ) : !hasMore ? (
              <div className="ag-log-more">{t('log.endOfLog')}</div>
            ) : scanRepeat && logSort !== 'topo' ? (
              // The walk returned rows the list already shows. "Older history is not
              // scanned yet" would be true but useless here, and the scan button is
              // the one action that re-emits the same rows — so this names the cause
              // and offers the arm that is exact across pages instead. Topological
              // order is the engine's only guarded arm whose per-page join equals one
              // continuous walk (logwalk.rs `paged_concat_equals_one_big_page_for_guarded_arms`).
              // When that arm is already chosen the guard falls through to
              // `scanStalled` on purpose: with an exact walk, a repeated round means
              // two selected tips converged on the same ancestor, the sentence is
              // then true, and scanning deeper is the action that does progress.
              <div className="ag-log-more">
                <span>{t('log.scanRepeats')}</span>
                <button type="button" className="ag-log-scan-continue" onClick={() => setLogSort('topo')}>
                  {t('log.scanUseTopo')}
                </button>
              </div>
            ) : scanStalled ? (
              // The filter matched nothing in the slice that was scanned, and the
              // scan stopped at its budget — not "no matches". The list is too
              // short for the scroll handler to ever ask again, so the only way
              // deeper history is reachable is this button (D32).
              <div className="ag-log-more">
                <span>{t('log.scanStalled')}</span>
                <button type="button" className="ag-log-scan-continue" onClick={() => void loadMore()}>
                  {t('log.scanContinue')}
                </button>
              </div>
            ) : null}
          </>
        )}
      </div>

      <Modal
        open={rewordTarget !== null}
        title={rewordTarget ? t('log.rewordTitle', { hash: shortHash(rewordTarget.id) }) : t('log.reword')}
        onCancel={() => setRewordTarget(null)}
        okText={t('log.rewordConfirm')}
        cancelText={t('context.cancel')}
        okButtonProps={{ disabled: !rewordMessage.trim() }}
        onOk={submitReword}
        destroyOnHidden
        width={520}
      >
        <div className="ag-field">
          <div className="ag-field-label">{t('log.rewordLabel')}</div>
          <Input.TextArea
            rows={3}
            autoFocus
            spellCheck={false}
            value={rewordMessage}
            onChange={(event) => setRewordMessage(event.target.value)}
          />
          <div className="ag-field-hint">{t('log.rewordHint')}</div>
        </div>
      </Modal>

      {/* Mounted per opening: unmounting is what discards the dialog's draft,
          so cancel needs no revert path. OK hands back the full tip list and
          it is written through the same primitives the menu rows use — the
          questionKey effect then answers the whole combination as ONE fetch. */}
      {branchSelectOpen ? (
        <BranchSelectDialog
          tree={branchTree}
          selected={selectedRefs}
          onApply={(keys) => {
            clearBranches();
            for (const key of keys) toggleBranch(key);
          }}
          onClose={() => setBranchSelectOpen(false)}
        />
      ) : null}

      {/* §5.4: mounted per opening so a closed dialog drops its draft and its error. */}
      {gotoOpen ? (
        <GotoRefDialog
          commits={commits}
          tree={branchTree}
          onTarget={goToTarget}
          onClose={() => setGotoOpen(false)}
        />
      ) : null}
    </div>
  );
}
