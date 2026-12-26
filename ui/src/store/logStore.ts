import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type {
  BranchTreeDto,
  CommitDetailDto,
  CommitDto,
  IncomingRangeDto,
  LogFilterDto,
  LogFrontierDto,
  LogSortDto,
  PathFilterDto,
} from '../api/types';
import { readJson, writeJson } from '../lib/storage';

/**
 * Bottom-dock tabs. `worktree` joins `stash` as a per-repository entity list rather than a
 * history view (DESIGN.md 2.9.2): both are short lists of things the user created, both need
 * row actions, and neither has a commit-detail pane to sit beside. `submodule` joins them as
 * the third such list — read-only for now, because the engine has no submodule write lane yet
 * (2.9.2 采纳 3), so its row actions open things rather than change things. `lfs` is the fourth
 * (D88): the tracked-file table with its availability gate above it — row selection and verbs,
 * still no commit-detail pane — so it takes the single-pane body like the three before it.
 */
export type LogTab = 'log' | 'stash' | 'worktree' | 'submodule' | 'lfs';

export interface LogShowOptions {
  tagNames: boolean;
  /**
   * Date column. The row keeps the message and refs whatever is toggled off, so
   * this lives in `show` rather than a separate column group: with only two
   * optional columns a nested menu costs more clicks than it saves.
   */
  commitTimestamp: boolean;
  /** Author column (`Show ▸ Columns`). */
  author: boolean;
  /** Drops remote chips already covered by a local branch of the same name. */
  compactRefs: boolean;
}

export interface LogHighlightOptions {
  myCommits: boolean;
  mergeCommits: boolean;
  currentBranch: boolean;
}

interface PersistedLogOptions {
  showGraph: boolean;
  show: LogShowOptions;
  highlight: LogHighlightOptions;
  /** Graph Options「Show first parent」: a view preference like showGraph. */
  firstParent: boolean;
  /** Graph Options「No merges」: a view preference like showGraph. */
  noMerges: boolean;
}

/**
 * The incoming summary bound to the repository that produced it
 * (DESIGN.md 2.10.1 「更新后在 Log 顶部显示 incoming 摘要」).
 *
 * The range crosses the wire already counted and already bounded
 * (`IncomingRangeDto`); this wrapper adds only the one fact the wire cannot know —
 * *which open repository* the run happened in — because the strip must disappear on
 * a repository switch rather than follow the user to a different project.
 */
export interface IncomingSummary {
  repoId: string;
  range: IncomingRangeDto;
}

/**
 * Whether the strip may be drawn for the repository currently open.
 *
 * Exported as a pure predicate rather than inlined in the strip so the rule has one
 * definition and one test: a `null` summary never renders, and a summary from
 * another repository never renders even though it is a perfectly good range — the
 * sentence would be about commits these rows do not contain.
 *
 * Declared as a type guard because that is the whole question the caller asks: the
 * strip reads `summary.range` on the next line, and a `boolean` would leave TypeScript
 * narrowing nothing and force an assertion at the use site — the one place a rule
 * stated twice can start to disagree with itself.
 */
export function incomingIsCurrent(
  summary: IncomingSummary | null,
  activeRepoId: string | null,
): summary is IncomingSummary {
  if (!summary || !activeRepoId) return false;
  return summary.repoId === activeRepoId;
}

export const DEFAULT_SHOW: LogShowOptions = {
  tagNames: false,
  commitTimestamp: true,
  author: true,
  // The 5.5 wireframe shows this checked: the default log is a working view of
  // your own branches, and `<remote>/<name>` beside `<name>` is noise there.
  compactRefs: true,
};

export const DEFAULT_HIGHLIGHT: LogHighlightOptions = {
  myCommits: true,
  // Merge commits arrive dimmed by default (D218, IDEA parity): in a long-lived
  // repository merges are background radiation, and giving every one of them
  // equal visual weight buries the work rows the log exists to show. The
  // checkbox still means 「highlight merges」; unchecking it is now the default.
  // `loadOptions` spreads stored over defaults, so a user who already chose
  // keeps their choice — this default only reaches new profiles.
  mergeCommits: false,
  currentBranch: true,
};

const OPTIONS_KEY = 'ai-git.logOptions';

/**
 * Rows the timeline may hold per fetch round (DESIGN.md 4.5: "提交时间线分页：
 * 每次 1000 条，滚动续载"). The number is a memory/CPU budget, not a display
 * preference: the lane layout in `lib/graph` and the merge/sort below are both
 * O(loaded rows), so 4.5 fixes one number for the whole surface instead of one
 * per query.
 *
 * It is spent per *page*, no matter how many branch tips the walk starts from:
 * selected branches are roots of ONE engine walk, so selecting ten branches does
 * not make the timeline ten times heavier (see `fetchPaging` for why that is the
 * shape the engine exposes).
 */
export const LOG_ROW_BUDGET = 1000;

/**
 * How many extra rounds one `loadMore` gesture may spend hunting for rows after
 * a round returns nothing.
 *
 * An empty page is not "no matches": the walker stops at the frontier, so a
 * filter that matches nothing in the newest slice returns zero rows while older
 * history is still reachable. When that happens the list is too short to
 * scroll, so the scroll handler can never ask again — the store has to keep
 * asking itself, or an empty list reads as a verdict about the whole repository
 * that the scan does not support (D32).
 *
 * The bound keeps a futile hunt inside one budget's worth of *retry*: `rows`
 * rows are asked for per round, so `1 + ceil(LOG_ROW_BUDGET / rows)` rounds
 * request at most `2 × LOG_ROW_BUDGET` rows — one round that delivers plus one
 * budget spent on retries. Past that the footer offers the continuation as an
 * explicit action rather than spinning on a filter that evidently matches almost
 * nothing.
 *
 * A function of `rows` rather than the literal `1` it returns today: the page size is the
 * spec's paging decision (4.5), and payload pressure is answered by the frame codec
 * (`api/frames.ts`), never by a smaller page — so `rows` could legitimately differ from the
 * budget without the hunt silently shrinking with it. Deriving the rounds keeps a smaller
 * page honest — more pages, same total scan.
 */
function huntRounds(rows: number): number {
  return Math.max(1, Math.ceil(LOG_ROW_BUDGET / Math.max(1, rows)));
}

/**
 * Length of an ISO-8601 calendar date (`YYYY-MM-DD`) as produced by an
 * `<input type="date">`. Not a preference: the widget's value format is fixed by
 * the HTML spec regardless of locale, so a value of any other length is a
 * half-typed or empty field rather than a date.
 */
const ISO_DATE_LENGTH = '2000-01-01'.length;

/**
 * Converts the two calendar dates of the `>` panel into the engine's half-open
 * epoch-seconds interval.
 *
 * `from` becomes local midnight; `to` becomes the *next* local midnight, so the
 * picked day itself is included even though the engine interval is half-open.
 * Both ends are computed in the machine's local zone because that is the zone the
 * Date column renders in: filtering "up to 2026-03-05" and then seeing an
 * 03-05 row disappear is a filter that contradicts the column beside it.
 *
 * Returns `undefined` when either end is not a complete date, so a half-typed
 * range never silently narrows the log. A range whose ends cross yields an empty
 * interval; the engine deliberately does not swap them (see `From<LogFilterDto>`),
 * and the panel shows the empty list rather than rewriting the user's question.
 */
export function epochRangeOf(from: string | null, to: string | null): { since?: number; until?: number } {
  const out: { since?: number; until?: number } = {};
  if (from && from.length === ISO_DATE_LENGTH) {
    const start = new Date(`${from}T00:00:00`);
    if (!Number.isNaN(start.getTime())) out.since = Math.floor(start.getTime() / 1000);
  }
  if (to && to.length === ISO_DATE_LENGTH) {
    const end = new Date(`${to}T00:00:00`);
    if (!Number.isNaN(end.getTime())) {
      // +1 day in local terms: DST is handled by Date's own calendar arithmetic,
      // which a fixed 86400-second addition would get wrong across a shift.
      end.setDate(end.getDate() + 1);
      out.until = Math.floor(end.getTime() / 1000);
    }
  }
  return out;
}

function loadOptions(): PersistedLogOptions {
  const stored = readJson<Partial<PersistedLogOptions>>(OPTIONS_KEY, {});
  return {
    showGraph: stored.showGraph ?? true,
    show: { ...DEFAULT_SHOW, ...(stored.show ?? {}) },
    highlight: { ...DEFAULT_HIGHLIGHT, ...(stored.highlight ?? {}) },
    // Older profiles carry neither field: both graph options default to off.
    firstParent: stored.firstParent ?? false,
    noMerges: stored.noMerges ?? false,
  };
}

/**
 * Where one walk stopped. A walk is the whole selected-tip set (the engine walks
 * them together, so they share one frontier), which is why this is one value
 * rather than a map keyed by tip.
 */
interface Cursor {
  frontier: LogFrontierDto[];
  hasMore: boolean;
}

/** The state of a walk that has not fetched a page yet: no frontier, so page 1. */
const NO_CURSOR: Cursor | null = null;

/**
 * Combine the path-filter verdicts of the pages fetched so far. `off` and
 * `applied` never mix while one filter is in force, so only `unavailable` can
 * differ between pages — and one page the engine could not check is enough to make
 * the visible list potentially incomplete, because those unverified rows stay on
 * screen when later pages answer confidently. Ranking rather than "latest page
 * wins" keeps that property across rounds and across gestures.
 */
function worsePathFilter(left: PathFilterDto, right: PathFilterDto): PathFilterDto {
  if (left === 'unavailable' || right === 'unavailable') return 'unavailable';
  return left === 'off' ? right : left;
}

interface PageOutcome {
  commits: CommitDto[];
  cursor: Cursor | null;
  hasMore: boolean;
  /**
   * The scan stopped while history was still reachable. Only true while more is
   * reachable, so a caller can offer "keep scanning" instead of claiming "no
   * matches" (D32). Two causes, one user-facing answer: the client hunt bound ran
   * out with nothing delivered, or the engine hit its own scan budget and may have
   * left matches behind the frontier.
   */
  stalled: boolean;
  /**
   * The gesture that set [`stalled`] delivered nothing the list did not already
   * show, while rows are on screen. Only true together with `stalled`.
   *
   * The distinction is the answer, not the emphasis: "older history is not scanned
   * yet" is the honest message when a filter matched nothing in the scanned slice,
   * and the wrong message when the walk re-emitted rows the list already has — the
   * second case means the order itself is repeating, which pressing again does not
   * resolve. One flag would render the first sentence over the second situation and
   * send the user back to a button that cannot help them.
   */
  repeat: boolean;
  /**
   * Answer of the path filter for the pages just fetched. `unavailable` means the
   * engine could not check some commit, which makes the visible list potentially
   * incomplete.
   */
  pathFilter: PathFilterDto;
}

/**
 * One paging gesture: pulls pages until a round delivers rows, the history runs
 * out, or huntRounds has spent its allowance hunting.
 *
 * `starts` are the tips the user selected, sent as the walk's ROOTS on every
 * request — page 1 to seed the walk, continuation pages to name which walk the
 * page continues (the engine keys its cross-page dedup ledger on the tip set plus
 * the filter, DESIGN.md D96; sending nothing on page 2 would silently move those
 * rows into the HEAD walk's memory and hide rows from HEAD).
 *
 * The engine walks all roots as ONE walk, which is what makes this loop a single
 * sequence of pages: one frontier, one dedup ledger, one page budget, one global
 * row order. The alternative — one walk per tip merged here — needed a cursor per
 * tip, a page size divided by the tip count, and still let a branch that pages
 * more slowly surface a row *newer* than the bottom of the list.
 *
 * `seed` is the previous gesture's cursor, or [`NO_CURSOR`] for a fresh page.
 *
 * `known` is what the user already sees — the ids of the rows currently displayed.
 * A continuation must measure progress against it, because a page full of
 * re-emitted rows is a round that delivered nothing on screen (see
 * [`freshRowCount`]). A fresh page passes an empty set: nothing is shown yet, so
 * every row it receives is progress by definition.
 *
 * Returns null when the request was superseded mid-flight (a newer refresh or a
 * repository switch); the caller must then discard everything it holds.
 */
async function fetchPaging(
  repoId: string,
  starts: string[],
  seed: Cursor | null,
  filter: LogFilterDto,
  known: ReadonlySet<string>,
  isStale: () => boolean,
): Promise<PageOutcome | null> {
  let cursor: Cursor | null = seed;
  let commits: CommitDto[] = [];
  let hasMore = false;
  let pathFilter: PathFilterDto = 'off';
  let engineTruncated = false;
  // Rows this gesture added that the user had not seen. Kept separately from
  // `commits`, which also holds rows merged from earlier gestures.
  let fresh = 0;
  let repeat = false;
  for (let round = 0; ; round += 1) {
    // A gesture that already holds an exhausted walk asks for nothing; `null` is
    // page 1, which has no cursor to consult.
    if (cursor !== null && !cursor.hasMore) break;
    const page = await api.repoLog({
      repoId,
      frontier: cursor?.frontier ?? [],
      starts,
      limit: LOG_ROW_BUDGET,
      filter,
    });
    if (isStale()) return null;
    cursor = { frontier: page.frontier, hasMore: page.hasMore };
    hasMore = page.hasMore;
    commits = mergeCommits(commits, page.commits, filter.sort);
    // Counted against what the user already saw: one walk cannot re-reach a commit
    // the same walk already emitted while its ledger serves, but the ledger is
    // bounded and per-walk, so a page can still arrive full of rows the list holds.
    const addedFresh = freshRowCount(page.commits.map((commit) => commit.id), known);
    fresh += addedFresh;
    pathFilter = worsePathFilter(pathFilter, page.pathFilter);
    // The engine stopped scanning at its own budget: matches may sit behind the
    // frontier even though this page delivered rows, so the client hunt bound is
    // not the only thing that can leave history unscanned.
    engineTruncated = engineTruncated || page.scanTruncated;
    // The hunt exists for one reason: a page can come back empty because the walker
    // stopped at the frontier before reaching anything the filter matches. It is
    // therefore ended by *delivery*, and a round that re-emitted rows the user
    // already has did not deliver — stopping there is what turns "load more" into a
    // button that does nothing. The `round` bound below is what keeps an endless
    // repeat from looping forever.
    if (addedFresh > 0 || !hasMore) break;
    repeat = page.commits.length > 0;
    if (round >= huntRounds(LOG_ROW_BUDGET)) break;
  }
  return {
    commits,
    cursor,
    hasMore,
    stalled: hasMore && (commits.length === 0 || engineTruncated || (fresh === 0 && repeat)),
    repeat: hasMore && fresh === 0 && repeat,
    pathFilter,
  };
}

interface LogState {
  tab: LogTab;
  branchTree: BranchTreeDto | null;
  branchLoading: boolean;
  branchSearch: string;
  /**
   * The branch scope the log answers for, as ref keys — `local:<name>`,
   * `remote:<remote>/<name>`, `tag:<name>`, or the raw oid of a detached HEAD
   * (`lib/logRefSelect` owns the shapes) — in first-picked order. Keys, never
   * oids: two refs sharing one tip (a synced `origin/main`) must check
   * independently, and a fetch that moves a branch must not silently drop the
   * pin. The oids are re-resolved from the live tree per fetch.
   */
  selectedRefs: string[];
  userFilter: string | null;
  filterText: string;
  matchCase: boolean;
  regex: boolean;
  showGraph: boolean;
  show: LogShowOptions;
  highlight: LogHighlightOptions;
  /** Graph Options「Show first parent」: only the first-parent chain is walked. */
  firstParent: boolean;
  /** Graph Options「No merges」: hide merge rows while keeping all parents reachable. */
  noMerges: boolean;

  /**
   * `▶` (2.4.2, resolved as "pause live update"): whether the log keeps following the
   * repository on its own. The watcher deliberately lets `.git/HEAD` and `refs/` events
   * through (4.4) and every snapshot re-reads HEAD, so an outside `git commit`,
   * checkout or fetch already moves the rows — that chain is the live update this flag
   * pauses.
   *
   * It pauses *movement*, not fetching: the rows keep answering for the commit they were
   * fetched with, while an explicit question (a new filter, a new branch selection, `↻`,
   * or the app's own write) is still answered from the live repository. Freezing the
   * fetched tips instead would make `↻` lie and would hide a commit the user just made
   * in this very window behind a stale-refs notice.
   *
   * Session state, not part of [`PersistedLogOptions`]: a pin is a reading aid for the
   * moment ("let me finish reading this commit"), and restoring it across a restart
   * would leave the log silently stale behind one small toolbar icon whose meaning the
   * user has long forgotten.
   */
  liveUpdate: boolean;
  /**
   * Pauses or resumes live update.
   *
   * Releasing the pin lets the panel's fetch effect see the HEAD it had been holding
   * back and refetch, so neither transition needs a fetch here.
   */
  setLiveUpdate: (value: boolean) => void;

  commits: CommitDto[];
  cursor: Cursor | null;
  hasMore: boolean;
  loading: boolean;
  loadingMore: boolean;
  error: string | null;
  lastRepoId: string | null;
  lastStarts: string[];
  /**
   * The ref keys [`lastStarts`] was resolved from when the current rows were
   * fetched. NOT element-parallel — the resolver dedupes oids, so the pane
   * compares each side only as a joined snapshot. The pane needs both halves
   * to read the staleness of the rows: the keys say WHICH refs the rows answer
   * for, the oids say which commits they actually started at — equal keys with
   * different oids is "the repository moved under the selection", different
   * keys is a question the rows simply have not answered yet.
   */
  lastStartRefs: string[];
  /**
   * The filter the current rows were fetched with. Kept as the DTO rather than a
   * packed string so continuation pages send exactly what the first page sent —
   * every new filter field would otherwise need a second encode/decode pair.
   */
  lastFilter: LogFilterDto;
  /**
   * The visible rows do not cover everything reachable: either the client hunt
   * bound ran out before delivering a row, or the engine stopped a path-narrowed
   * scan at its own budget.
   *
   * An empty page is not a verdict: the walker stops at the frontier, so a
   * filter that matches nothing in the newest slice returns zero rows while
   * older commits are still reachable. The list is then too short to scroll and
   * the scroll handler can never ask again, so the footer has to offer the
   * continuation itself — otherwise the user reads "nothing found" where the
   * truth is "nothing found in the part that was scanned" (D32).
   */
  scanStalled: boolean;
  /**
   * The last paging gesture left the list exactly as it was while rows are shown
   * ([`PageOutcome.repeat`]). Renders its own sentence instead of
   * [`scanStalled`]'s, because repeating rows are not a scan that has not gone
   * deep enough — and the footer's normal affordance, "scan older history", is the
   * one action that would repeat them again.
   */
  scanRepeat: boolean;
  /**
   * Answer of the path filter for the rows currently on screen. `unavailable`
   * means at least one page could not be checked, so the list may be shorter than
   * the truth — which must never be rendered as "no commit touched this path".
   * Kept separate from [`scanStalled`]: that one offers a continuation the user can
   * act on, this one reports an engine limitation no click can fix.
   */
  pathFilter: PathFilterDto;
  /**
   * `>` panel: inclusive calendar dates (`YYYY-MM-DD`), converted to the engine's
   * half-open interval at fetch time. Kept as dates rather than epoch numbers
   * because that is what the widget edits, and keeping the widget's own value
   * means the panel can always show exactly what the user typed.
   */
  dateFrom: string | null;
  dateTo: string | null;
  /**
   * `>` panel: repo-relative paths, prefix-matched (see `LogFilterDto.paths`).
   * A list rather than one string because "this file and its tests" is the common
   * question, and a second text field would be the only way to ask it.
   */
  paths: string[];
  loadToken: number;

  selectedCommitId: string | null;
  detail: CommitDetailDto | null;
  detailLoading: boolean;
  detailError: string | null;

  /**
   * The 「更新后在 Log 顶部显示 incoming 摘要」 strip (DESIGN.md 2.10.1): the range the
   * last inbound run integrated, tagged with the repository that ran it.
   *
   * Lives on the Log store rather than beside the toast because it qualifies the
   * list: the strip sits above the rows, and 「查看」 has to page the very commits the
   * sentence counted. Those two only agree if they read one value, so the value is
   * stored once, on the surface that owns the rows.
   *
   * `repoId` is the repository the run reported its snapshot for. The strip is
   * deliberately *not* keyed off the current repository: switching repositories
   * must not leave a sentence about the previous repository's update sitting above
   * these rows, and "the strip is for repo A while B is open" is the only honest
   * way to express that it has to go. [`incomingIsCurrent`] is what reads the field,
   * so the rule lives in one place.
   *
   * Session state, not part of [`PersistedLogOptions`]: the summary reports what one
   * run did *this session*, and restoring it after a restart would put a stale
   * count above a list the new session never updated (the same reasoning as
   * [`liveUpdate`]'s pin).
   */
  incoming: IncomingSummary | null;
  /**
   * Records what an inbound run integrated. Called with the run's own DTO fields,
   * never with a recomputed count: the number in the strip must be the number the
   * engine measured while the refs it names were still live (the Update Project
   * cleanup prunes refs afterwards, and the strip's 「查看」 would then page a range
   * whose tip no longer resolves).
   *
   * Passing `null` clears the strip, which is what every absence means
   * (D34): `null` arrives for "the lane could not name what it merged", "that ref
   * no longer resolves", an unborn HEAD, and a run that integrated zero commits —
   * four different reasons whose one correct rendering is no strip, never 「已并入 0 个提交」.
   */
  setIncoming: (repoId: string, incoming: IncomingRangeDto | null) => void;
  /**
   * Removes the strip from the same gesture that acknowledges the run: the
   * 「更新并推送」 recovery and the Update Project dialog both report the outcome in a
   * toast whose 「查看」 is the summary's other half, so dismissing the toast and
   * leaving the strip behind would split one report across two surfaces.
   */
  clearIncoming: () => void;

  setTab: (tab: LogTab) => void;
  setBranchSearch: (value: string) => void;
  toggleBranch: (refKey: string) => void;
  /**
   * Replaces the scope with exactly one ref — the branch tree's single-click gesture
   * (DESIGN.md 2.4.1 「单击收窄到该 ref」). `null` is the HEAD row: an empty selection,
   * i.e. 「follow HEAD」, which is a real answer rather than a missing one.
   *
   * Why not `toggleBranch` (the `Branch ⌄` menu's primitive): the two gestures say
   * different things. The menu accumulates pins ("show me these three lines of
   * history"), while clicking a tree row names one line — accumulating there would
   * leave two rows looking pressed after one visually selected row, and the list
   * would answer for a branch the tree no longer points at.
   */
  focusRef: (refKey: string | null) => void;
  clearBranches: () => void;
  setUserFilter: (user: string | null) => void;
  setFilterText: (value: string) => void;
  setMatchCase: (value: boolean) => void;
  setRegex: (value: boolean) => void;
  setShowGraph: (value: boolean) => void;
  setFirstParent: (value: boolean) => void;
  setNoMerges: (value: boolean) => void;
  setShowOption: <K extends keyof LogShowOptions>(key: K, value: LogShowOptions[K]) => void;
  setHighlightOption: <K extends keyof LogHighlightOptions>(key: K, value: LogHighlightOptions[K]) => void;
  setDateFrom: (value: string | null) => void;
  setDateTo: (value: string | null) => void;
  addPath: (value: string) => void;
  removePath: (value: string) => void;
  clearDates: () => void;
  clearPaths: () => void;
  clearMore: () => void;
  loadBranches: (repoId: string) => Promise<void>;
  /**
   * Fetch the first page. `starts` are the oids the engine walks from;
   * `startRefs` are the ref keys they were just resolved from. The two are
   * NOT element-parallel — the resolver dedupes oids, so two refs sharing one
   * tip send two keys and one start — and the pane only ever compares the two
   * sides as joined snapshots. Both are recorded because [`lastStartRefs`] is
   * what lets the pane tell "the repository moved under the same question"
   * from "the user asked a different question".
   */
  refresh: (repoId: string, starts: string[], startRefs: string[], filter: LogFilterDto) => Promise<void>;
  loadMore: () => Promise<void>;
  selectCommit: (repoId: string, id: string | null) => Promise<void>;
  resetForRepo: (repoId: string) => void;
}

/**
 * Re-unify rows after merging several per-tip streams (and after `loadMore`
 * appends a fresh slice). The comparator must follow the sort the engine was
 * asked for: the engine orders each stream by `meta.author_time` under
 * `author_time` and by `meta.time` otherwise (logwalk.rs `sort_key`), so a
 * hard-coded committer-time re-sort here would silently undo the user's
 * author-time choice wherever two tip streams interleave.
 *
 * `topo` keeps the committer-time key on purpose: the engine's topo guard
 * ("wait while a child is still queued", git's topo.c) needs the whole graph,
 * which a client holding streamed pages does not have. The engine already
 * discloses that its bounded streaming walk leaves the same residual blind
 * spot as git --date-order; reproducing a worse approximation client-side
 * would reorder correct engine output, not restore it.
 */
function mergeCommits(existing: CommitDto[], incoming: CommitDto[], sort?: LogSortDto): CommitDto[] {
  const map = new Map<string, CommitDto>();
  for (const commit of existing) map.set(commit.id, commit);
  for (const commit of incoming) map.set(commit.id, commit);
  const key = (c: CommitDto) => (sort === 'author_time' ? c.authorTime : c.time);
  return [...map.values()].sort((a, b) => (key(b) !== key(a) ? key(b) - key(a) : b.id.localeCompare(a.id)));
}

/**
 * How many ids of `incoming` the list does not already show.
 *
 * A page's row count is not evidence that the list grew. The engine's default
 * sort arm resets its visited set at every page boundary and its cursor carries
 * only the unreached frontier, so on a merge-heavy history a later page can
 * return commits an earlier page already delivered — a page can arrive full and
 * add nothing. `mergeCommits` keeps the list correct by id, which is exactly why
 * the list does not visibly repeat those rows; the consequence is that a paging
 * round landing entirely on re-emitted commits changes nothing on screen.
 *
 * So progress must be measured against what is already shown, not against the
 * response size. Two decisions read this number: whether to keep hunting, and
 * whether to disclose that the scan left more behind. Without it, a "load more"
 * that lands entirely on re-emitted rows is indistinguishable from a broken
 * button — the request succeeds, the list does not move, and nothing says why.
 */
export function freshRowCount(incoming: readonly string[], known: ReadonlySet<string>): number {
  // Counted per distinct id, not per occurrence: one round fetches a page per
  // selected tip, and two tips reaching the same ancestor put it in `incoming`
  // twice while the merged list gains one row. A caller comparing this against the
  // list's growth would otherwise be off by every shared ancestor in the round.
  const counted = new Set<string>();
  for (const id of incoming) {
    if (!known.has(id)) counted.add(id);
  }
  return counted.size;
}

/**
 * Separators for `filterKeyOf`. Control characters because every field except the
 * two flags is free text the user typed: a printable delimiter could occur inside a
 * search term and make two different filters look identical, and a colliding key
 * silently skips the refetch the new filter needs. Neither byte can appear in a
 * value - search text comes from a single-line input and git paths cannot hold
 * either - so the key is one-to-one with the filter, which is the whole property a
 * key needs. The path separator differs from the field separator on purpose:
 * sharing one would let a two-path selection read identically to another filter
 * whose next field held the same text.
 */
const FIELD_SEP = '\u0000';
const PATH_FIELD_SEP = '\u0001';

/**
 * Stable identity of a filter: the effect key that decides whether the visible rows
 * still answer the question the user asked. Paths are sorted so that selecting the
 * same set in another order keeps the rows instead of refetching an identical page.
 *
 * `sort` belongs in the key even though it filters nothing: it changes the ORDER
 * every fetched page arrives in, so two filters identical but for the arm are
 * different questions. It is a closed enum whose wire values are fixed strings,
 * so the value itself needs no escape — appending it as a field cannot smuggle a
 * separator the way free text could, and it reuses FIELD_SEP rather than adding a
 * third delimiter.
 */
export function filterKeyOf(filter: LogFilterDto): string {
  return [
    filter.text ?? '',
    filter.hash ?? '',
    filter.user ?? '',
    filter.regex ? '1' : '0',
    filter.matchCase ? '1' : '0',
    filter.since ?? '',
    filter.until ?? '',
    [...(filter.paths ?? [])].sort().join(PATH_FIELD_SEP),
    filter.sort ?? '',
    // Graph Options change the walked row set, so two filters differing only
    // in either is a different question. Omitted (legacy DTO) reads as false,
    // the same default the Rust `#[serde(default)]` applies.
    filter.firstParent ? '1' : '0',
    filter.noMerges ? '1' : '0',
  ].join(FIELD_SEP);
}

/**
 * Normalize a typed path into the form the engine compares. Returns the path, the
 * empty string when the entry selects nothing, or `null` when it cannot become a
 * filter at all — the same three answers as `CleanedPath` in
 * core/src/domain/logwalk.rs, which stays the authority. The UI only uses them to
 * answer the user in the field they are typing in: an engine rejection would
 * arrive as `log.invalid_path` pinned to the toolbar, long after the popover that
 * caused it closed.
 *
 * The rejections are the engine's, not a style preference: pathspec magic
 * (`:(glob)`, `:(exclude)`, …) changes which files a pattern selects, and `..`
 * would filter outside the repository. Surrounding slashes are dropped because a
 * prefix match gives them no meaning, and because a chip must show the exact string
 * the engine receives — otherwise `/src` and `src` become two chips for one filter
 * and the count in the `>` badge stops matching what is actually applied.
 */
export function normalizeFilterPath(raw: string): string | null {
  const value = raw
    .trim()
    .replace(/\\/g, '/')
    .replace(/^\/+|\/+$/g, '');
  if (!value) return '';
  if (value.startsWith(':')) return null;
  if (value.split('/').includes('..')) return null;
  return value;
}

export const useLogStore = create<LogState>((set, get) => ({
  tab: 'log',
  branchTree: null,
  branchLoading: false,
  branchSearch: '',
  selectedRefs: [],
  userFilter: null,
  filterText: '',
  matchCase: false,
  regex: false,
  ...loadOptions(),
  liveUpdate: true,

  commits: [],
  cursor: NO_CURSOR,
  hasMore: false,
  loading: false,
  loadingMore: false,
  error: null,
  lastRepoId: null,
  lastStarts: [],
  lastStartRefs: [],
  lastFilter: {},
  scanStalled: false,
  scanRepeat: false,
  pathFilter: 'off',
  dateFrom: null,
  dateTo: null,
  paths: [],

  loadToken: 0,
  selectedCommitId: null,
  detail: null,
  detailLoading: false,
  detailError: null,
  incoming: null,

  setIncoming: (repoId, incoming) => set({ incoming: incoming ? { repoId, range: incoming } : null }),
  clearIncoming: () => set({ incoming: null }),

  setTab: (tab) => set({ tab }),
  setBranchSearch: (value) => set({ branchSearch: value }),
  toggleBranch: (refKey) => {
    const selected = get().selectedRefs;
    set({
      selectedRefs: selected.includes(refKey) ? selected.filter((entry) => entry !== refKey) : [...selected, refKey],
    });
  },
  clearBranches: () => set({ selectedRefs: [] }),
  focusRef: (refKey) => set({ selectedRefs: refKey === null ? [] : [refKey] }),
  setUserFilter: (user) => set({ userFilter: user }),
  setFilterText: (value) => set({ filterText: value }),
  setMatchCase: (value) => set({ matchCase: value }),
  setRegex: (value) => set({ regex: value }),
  setShowGraph: (value) => {
    set({ showGraph: value });
    writeJson(OPTIONS_KEY, {
      showGraph: value,
      show: get().show,
      highlight: get().highlight,
      firstParent: get().firstParent,
      noMerges: get().noMerges,
    });
  },
  setFirstParent: (value) => {
    set({ firstParent: value });
    writeJson(OPTIONS_KEY, {
      showGraph: get().showGraph,
      show: get().show,
      highlight: get().highlight,
      firstParent: value,
      noMerges: get().noMerges,
    });
  },
  setNoMerges: (value) => {
    set({ noMerges: value });
    writeJson(OPTIONS_KEY, {
      showGraph: get().showGraph,
      show: get().show,
      highlight: get().highlight,
      firstParent: get().firstParent,
      noMerges: value,
    });
  },
  setShowOption: (key, value) => {
    const show = { ...get().show, [key]: value };
    set({ show });
    writeJson(OPTIONS_KEY, {
      showGraph: get().showGraph,
      show,
      highlight: get().highlight,
      firstParent: get().firstParent,
      noMerges: get().noMerges,
    });
  },
  setHighlightOption: (key, value) => {
    const highlight = { ...get().highlight, [key]: value };
    set({ highlight });
    writeJson(OPTIONS_KEY, {
      showGraph: get().showGraph,
      show: get().show,
      highlight,
      firstParent: get().firstParent,
      noMerges: get().noMerges,
    });
  },

  setLiveUpdate: (value) => set({ liveUpdate: value }),

  setDateFrom: (value) => set({ dateFrom: value }),
  setDateTo: (value) => set({ dateTo: value }),
  // Per-section resets (D172): the date and path filters own a popover each, so
  // each has to be clearable on its own. `clearMore` stays as the both-at-once
  // reset. One `set` per intent matters here: a clear that landed half-applied
  // (date gone, paths kept) would ask the engine a question the user never posed.
  clearDates: () => set({ dateFrom: null, dateTo: null }),
  clearPaths: () => set({ paths: [] }),
  addPath: (raw) => {
    // Normalized here rather than in the panel so a chip always carries the exact
    // string the engine will compare against.
    const value = normalizeFilterPath(raw);
    if (!value) return;
    const paths = get().paths;
    if (paths.includes(value)) return;
    set({ paths: [...paths, value] });
  },
  removePath: (value) => set({ paths: get().paths.filter((path) => path !== value) }),
  clearMore: () => set({ dateFrom: null, dateTo: null, paths: [] }),
  loadBranches: async (repoId) => {
    set({ branchLoading: true });
    try {
      const branchTree = await api.repoBranchTree(repoId);
      if (get().lastRepoId && get().lastRepoId !== repoId) return;
      set({ branchTree, branchLoading: false });
    } catch (error) {
      const apiError = toApiError(error);
      set({ branchLoading: false, error: apiError.messageKey });
    }
  },

  refresh: async (repoId, starts, startRefs, filter) => {
    const token = get().loadToken + 1;
    set({
      loadToken: token,
      lastRepoId: repoId,
      lastStarts: starts,
      lastStartRefs: startRefs,
      lastFilter: filter,
      loading: true,
      loadingMore: false,
      error: null,
      commits: [],
      cursor: NO_CURSOR,
      hasMore: false,
      scanStalled: false,
      scanRepeat: false,
      pathFilter: 'off',
      selectedCommitId: null,
      detail: null,
      detailError: null,
    });
    // Emptying the branch selection is a valid state and means "show nothing",
    // not "show HEAD": substituting HEAD would hide that the selection is what
    // emptied the list.
    if (starts.length === 0) {
      set({ loading: false });
      return;
    }
    const isStale = () => get().loadToken !== token || get().lastRepoId !== repoId;
    try {
      // A fresh page shows nothing yet, so every row it delivers is progress; an
      // empty yardstick also keeps the repeat sentence off the first page.
      const outcome = await fetchPaging(repoId, starts, NO_CURSOR, filter, new Set(), isStale);
      if (!outcome) return;
      set({
        commits: outcome.commits,
        cursor: outcome.cursor,
        hasMore: outcome.hasMore,
        scanStalled: outcome.stalled,
        scanRepeat: outcome.repeat,
        pathFilter: outcome.pathFilter,
        loading: false,
      });
    } catch (error) {
      if (isStale()) return;
      const apiError = toApiError(error);
      set({ loading: false, error: apiError.messageKey });
    }
  },

  loadMore: async () => {
    const { lastRepoId, lastStarts, lastFilter, cursor, commits, hasMore, loading, loadingMore, loadToken } = get();
    if (!lastRepoId || !hasMore || loading || loadingMore) return;
    const repoId = lastRepoId;
    const token = loadToken;
    const isStale = () => get().loadToken !== token || get().lastRepoId !== repoId;
    set({ loadingMore: true });
    try {
      // The rows on screen are the yardstick for this gesture: the engine's default
      // sort arm restarts its visited set at every page, so a continuation can come
      // back full of commits the list already shows (see [`freshRowCount`]).
      const outcome = await fetchPaging(
        repoId,
        lastStarts,
        cursor,
        lastFilter,
        new Set(commits.map((commit) => commit.id)),
        isStale,
      );
      if (!outcome) return;
      set((state) => ({
        commits: mergeCommits(state.commits, outcome.commits, lastFilter.sort),
        cursor: outcome.cursor,
        hasMore: outcome.hasMore,
        // A continuation that found rows proves the filter does match deeper in
        // history, so the footer stops offering the explicit continuation.
        scanStalled: outcome.stalled,
        scanRepeat: outcome.repeat,
        // Rows from an earlier unverified scan stay on screen, so the list stays
        // potentially incomplete even once later pages answer confidently.
        pathFilter: worsePathFilter(state.pathFilter, outcome.pathFilter),
        loadingMore: false,
      }));
    } catch (error) {
      if (isStale()) return;
      const apiError = toApiError(error);
      set({ loadingMore: false, error: apiError.messageKey });
    }
  },

  selectCommit: async (repoId, id) => {
    if (id === null) {
      set({ selectedCommitId: null, detail: null, detailError: null });
      return;
    }
    set({ selectedCommitId: id, detail: null, detailLoading: true, detailError: null });
    try {
      const detail = await api.repoLogDetail(repoId, id);
      if (get().selectedCommitId !== id) return;
      set({ detail, detailLoading: false });
    } catch (error) {
      if (get().selectedCommitId !== id) return;
      const apiError = toApiError(error);
      set({ detailLoading: false, detailError: apiError.messageKey });
    }
  },

  resetForRepo: (repoId) => {
    set((state) => ({
      lastRepoId: repoId,
      commits: [],
      cursor: NO_CURSOR,
      hasMore: false,
      loading: false,
      loadingMore: false,
      error: null,
      selectedCommitId: null,
      detail: null,
      detailError: null,
      selectedRefs: [],
      userFilter: null,
      filterText: '',
      branchSearch: '',
      branchTree: null,
      lastFilter: {},
      lastStarts: [],
      lastStartRefs: [],
      scanStalled: false,
      scanRepeat: false,
      pathFilter: 'off',
      // The `>` panel asks a question about the repository being left: a path chip
      // carried into another repository filters everything out in silence, which
      // reads as "this repository has no commits". One rule for the whole panel —
      // it resets with the rest of the view's filters.
      dateFrom: null,
      dateTo: null,
      paths: [],
      // Another repository starts out following its own HEAD. A pin carried over
      // would freeze the new repository at an id from the old one — an anchor that
      // may not even exist there, and in the worst case names an unrelated commit.
      // Another repository starts out following its own HEAD: a pin carried over
      // would hold rows fetched from the repository being left.
      liveUpdate: true,
      // The summary is gone for the same reason the pin is: it counts commits these
      // rows do not contain. Clearing it here also means `incomingIsCurrent` has one
      // job left — the strip cannot survive a switch by being rendered before this
      // reset lands.
      incoming: null,
      loadToken: state.loadToken + 1,
    }));
  },
}));
