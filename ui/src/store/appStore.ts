import { create } from 'zustand';
import type { AmendOptionsDto, IgnoredListDto, CommitAuthorDto, ContrastMode, Density, GroupMode, LogSortDto, OpenRepositoryResultDto, Snapshot, SnapshotNotice, TabLifecycle, TabStateDto, TabsStateDto } from '../api/types';
import { api, shellEvents, toApiError } from '../api/commands';
import { readJson, readString, writeJson, writeString } from '../lib/storage';
import { SnapshotPullCoordinator } from '../lib/snapshotPull';
import {
  clampLayoutSizes,
  normalizeLayoutOverrides,
  removeOverride,
  resolveLayout,
  writeLayoutOverride,
  type LayoutOverrideMap,
} from '../lib/scopeOverrides';
import { flushDraft, readDraft, scheduleDraftSave } from '../lib/drafts';
import { pickRestoreTabs, readSession, writeSession, SESSION_SCHEMA_VERSION, type SessionDocument } from '../lib/session';
import { readContrastMode, writeContrastMode } from '../lib/contrast';
import { isDetachedWindow } from '../lib/windowRole';
import { useIdentityStore } from './identityStore';
import { useWatchStore } from './watchStore';
import { useWorktreeStore } from './worktreeStore';
import { useSubmoduleStore } from './submoduleStore';
import { changeLanguage, detectLanguage, type AppLanguage } from '../i18n';

export type ThemeMode = 'light' | 'dark' | 'system';

/** 80%-200% is the documented accessibility range (DESIGN.md 4.9). */
export const UI_SCALE_MIN = 0.8;
export const UI_SCALE_MAX = 2;

/**
 * 11-20px UI font, 13px baseline (DESIGN.md 5.2); the bounds mirror
 * FONT_SIZE_MIN/MAX in core/src/settings.rs, which clamps the document.
 */
export const FONT_SIZE_MIN = 11;
export const FONT_SIZE_MAX = 20;
export const FONT_SIZE_DEFAULT = 13;

export interface LayoutSizes {
  commitWidth: number;
  gitLogHeight: number;
  branchColWidth: number;
  detailsColWidth: number;
  messageHeight: number;
  detailFilesHeight: number;
}

/** Defaults from DESIGN.md 5.2. */
export const DEFAULT_LAYOUT: LayoutSizes = {
  commitWidth: 360,
  gitLogHeight: 340,
  branchColWidth: 260,
  detailsColWidth: 340,
  messageHeight: 120,
  detailFilesHeight: 140,
};

export interface LayoutBounds {
  min: number;
  max: number;
}

/** Min/max per pane = the 范围 column of DESIGN.md 5.2 (280–560 / 220–600 / 200–420 / 280–520 / 72–300 / 84–480). */
export const LAYOUT_BOUNDS = {
  commitWidth: { min: 280, max: 560 },
  gitLogHeight: { min: 220, max: 600 },
  branchColWidth: { min: 200, max: 420 },
  detailsColWidth: { min: 280, max: 520 },
  messageHeight: { min: 72, max: 300 },
  detailFilesHeight: { min: 84, max: 480 },
} satisfies Record<keyof LayoutSizes, LayoutBounds>;

export interface RecentRepository {
  path: string;
  name: string;
  lastOpened: number;
}

/**
 * Cap of the "Reopen Closed Tab" stack (DESIGN.md 2.12.2). The stack is consumed
 * through one submenu row; beyond roughly one panel's worth of choices the list
 * stops being scannable and only the newest closes are ever reopened, so
 * entries older than that are dead weight. 8 keeps "undo my last few closes"
 * available without pretending the menu is a history browser.
 */
export const MAX_CLOSED_TABS = 8;

/**
 * Welcome-page recents cap (DESIGN.md 2.9 defines the list but fixes no count).
 * The list is a scanning surface, not a browser: beyond roughly one screen of
 * rows the user types a path instead, so older entries are never reached.
 */
export const MAX_RECENT = 10;

/**
 * Cap of the per-repository layout override map (5.2 尺寸持久化). 10 is the count
 * of repositories the app itself considers a working set: 4.7 fixes 默认最多 10 个
 * 仓库标签, and `DEFAULT_MAX_OPEN_REPOS` in lib/sessionCapacity.ts carries the same
 * number into the engine's own clamp table. The override map is keyed by engine id,
 * so unlike the open-tab count it is bounded by nothing except usage -- every path
 * ever resized adds an entry -- which is why the cap evicts by least-recently-touched
 * instead of pruning against the recents list: closing a tab must not silently
 * discard the workspace someone built in it.
 */
const MAX_LAYOUT_OVERRIDES = 10;

interface RepoTabBase {
  /** Path the tab was opened (or attempted) for; the tab's stable key. */
  path: string;
  name: string;
  /** An open is in flight for this tab. */
  loading: boolean;
  /** ApiError message key of the last failed read for this tab, else null. */
  error: string | null;
}

/** A tab the engine has a live session for. */
export interface OpenRepoTab extends RepoTabBase {
  kind: 'open';
  repoId: string;
  /** Repository root reported by the engine (the worktree the snapshot describes). */
  root: string;
  snapshot: Snapshot | null;
}

/**
 * A tab whose path could not be opened (DESIGN.md 2.13.3 恢复失败的路径 → 标签标记为
 * 失效，提供 Remove; 5.10 shows the same condition as an error card).
 *
 * The tab is kept rather than dropped because a path that fails to open at
 * startup is usually transient -- an unmounted drive, a locked checkout, a
 * network share that is still waking -- and silently losing the tab would make
 * the repository look deleted. `repoId` is null because the engine holds no
 * session: every repository-bound action is therefore untypeable while the tab
 * is invalid, which is the guarantee the UI needs rather than a runtime check.
 */
export interface InvalidRepoTab extends RepoTabBase {
  kind: 'invalid';
  repoId: null;
  snapshot: null;
  root: null;
}

export type RepoTab = OpenRepoTab | InvalidRepoTab;

/**
 * Identity of a tab in the strip. An open tab is addressed by its engine id (the
 * canonical path), an invalid tab by the path it failed to open -- so a tab id is
 * always a path-shaped string and survives the transition between the two kinds.
 */
export function tabId(tab: RepoTab): string {
  return tab.repoId ?? tab.path;
}

export function isOpenTab(tab: RepoTab | null | undefined): tab is OpenRepoTab {
  return tab?.kind === 'open';
}

/**
 * The open tab the user selected, or null when the selection is empty or invalid.
 *
 * Every repository-bound consumer must use this instead of
 * `repos.find((entry) => entry.repoId === state.activeRepoId)`. With invalid tabs
 * in the list, that lookup matches a placeholder whenever `activeRepoId` is null
 * (`null === null`), handing an invalid tab to code that is about to run a git
 * command -- the exact confusion the two-kinds union exists to prevent.
 */
export function selectActiveRepo(state: Pick<AppState, 'repos' | 'activeTabId'>): OpenRepoTab | null {
  const tab = state.repos.find((entry) => tabId(entry) === state.activeTabId);
  return tab && tab.kind === 'open' ? tab : null;
}

/**
 * The selected tab whatever its kind, for the surfaces that must render an invalid
 * tab (the strip and the 5.10 error card).
 */
export function selectActiveTab(state: Pick<AppState, 'repos' | 'activeTabId'>): RepoTab | null {
  return state.repos.find((entry) => tabId(entry) === state.activeTabId) ?? null;
}

/**
 * Compares two repository paths.
 *
 * Needed because a path is the tab identity while its spelling may reach the app
 * from four places -- the session document, a CLI argument, an OS drop and the
 * engine's own canonicalisation -- and a second tab for one repository would mean
 * a second watcher and a second status engine (DESIGN.md 4.6 budgets those per
 * repository). Separators and trailing separators are always normalised; case is
 * compared case-insensitively only when both sides look like Windows paths
 * (drive-letter or UNC), because that is where the same folder legitimately has
 * several spellings. On a case-sensitive filesystem two spellings really are two
 * repositories, so folding them there would merge distinct tabs.
 */
export function samePath(a: string, b: string): boolean {
  const norm = (value: string) => value.trim().replace(/[\\/]+/g, '/').replace(/\/+$/, '');
  const left = norm(a);
  const right = norm(b);
  if (left === right) return true;
  const windows = (value: string) => /^[A-Za-z]:\//.test(value) || value.startsWith('//');
  if (!windows(left) || !windows(right)) return false;
  return left.toLowerCase() === right.toLowerCase();
}

export interface CommitDraft {
  message: string;
  amend: boolean;
  amendOptions: AmendOptionsDto;
  /** 2.11.2 commit options: trailer, author override and per-commit hooks. */
  signOff: boolean;
  author: CommitAuthorDto | null;
  /** `null` follows the global `git.runHooks` setting. */
  runHooks: boolean | null;
  /**
   * `null` follows the global `git.signCommits` setting (2.13.1). Kept per
   * repository like the rest of the draft: 「这次不签」 is a decision about the commit
   * being written in *this* tab, and two tabs of the same repository can legitimately
   * disagree (a throwaway experiment beside a release commit).
   */
  sign: boolean | null;
}

/**
 * Ignored listing of one repository (DESIGN.md 2.11.1), keyed by the worktree
 * signature it was read for. Snapshot carries no revision counter, so the panel
 * derives a cheap signature and a signature that is absent simply has no cache --
 * that is the invalidation rule, and it makes every fetch idempotent.
 */
export interface IgnoredState {
  /** Worktree signature the entries describe; null while nothing was read yet. */
  signature: string | null;
  entries: IgnoredListDto['entries'];
  truncated: boolean;
  /** ApiError message key of the last failed attempt for `signature`. */
  error: string | null;
  loading: boolean;
}

/**
 * A repository tab closed in this session, remembered so "Reopen Closed Tab"
 * (DESIGN.md 2.12.2) can bring it back. Session-scoped UI state and deliberately
 * never persisted: restoring tabs across restarts is the separate session-restore
 * feature (2.13.3); this stack only answers "oops, I meant to keep that tab".
 */
export interface ClosedTab {
  path: string;
  name: string;
  /**
   * Position in `repos` at close time, so a reopen lands near where the tab was
   * rather than always at the end. Batch closes (Close Others / Close to the
   * Right) each derive it against the list as it stands at that moment, so it is
   * always in range.
   */
  index: number;
}

/** Arguments for `restoreSession`, supplied by the caller that owns settings. */
export interface RestoreOptions {
  /** `settings.behavior.restoreSession` (2.13.1 行为). */
  enabled: boolean;
  /** `settings.behavior.restoreOpenTabs`, already clamped by the engine. */
  maxTabs: number;
}

/** How a snapshot reaches the strip, beyond the payload itself. */
export interface AdoptOptions {
  /**
   * The path the caller asked to open. Session restore and retry pass it so the
   * placeholder tab is upgraded in place even when the engine's canonical spelling
   * differs; without it a restore would add a second tab for one repository (see
   * `samePath`).
   */
  expectedPath?: string;
  /**
   * Whether the new tab becomes the selected tab. Defaults to true -- opening a
   * repository from the Welcome screen, a clone or a CLI argument means the user
   * wants to look at it. Restore passes false for every tab except the one the
   * previous session left selected, otherwise the last repository to finish
   * opening would win the selection and the user would land on an arbitrary tab.
   */
  select?: boolean;
}

interface AppState {
  themeMode: ThemeMode;
  /**
   * 高对比档 (O6 / DESIGN.md 11)，引擎持有的真相：settings.json 的
   * `AppearanceSettings.contrast` 经 settingsStore.applyAppearance 推进来（单一
   * 外观通道，避免第二份可能矛盾的外观状态）。本字段只是它在 UI 侧的镜像。
   * localStorage 的 ai-git.contrast 是**首帧前缓存**，唯一写点是这里的
   * `setContrastMode`（与 THEME_KEY 同一规矩：一处写、处处读，见 lib/contrast
   * 的键文档）。三值而非布尔：`standard` 是显式拒绝，必须压过操作系统的
   * `prefers-contrast: more`，而 `system` 是「还没答过」——把两者并成一个 false
   * 会让按下「标准」的用户在下次启动又被打开高对比。
   * 初值 = 缓存里的档位（`system` 就存 `system`）——这里存的是**档位**而非
   * 解析后的开关，解析在 App.tsx 用 usePrefersContrast 做，与引擎的
   * `ContrastMode::is_high` 同一张真值表。
   */
  contrastMode: ContrastMode;
  language: AppLanguage;
  uiScale: number;
  /** UI font size in px (2.13.1 外观: 字体). */
  fontSize: number;
  density: Density;
  /**
   * The pane sizes the shell paints -- the RESOLVED value of 全局默认 + 每仓库覆盖
   * (5.2 尺寸持久化): the selected repository's override when it has one, else
   * `layoutGlobal`. Derived by `withSelection` on every selection change and by the
   * layout actions on every write, never stored as an independent authority; every
   * consumer (grid template, ResizeHandle bounds, commit panel, log window) reads
   * only this, so switching repositories re-applies the layout with no imperative
   * call at the switch site.
   */
  layout: LayoutSizes;
  /** The 全局默认 half of the layout (the `ai-git.layout` document). */
  layoutGlobal: LayoutSizes;
  /** The 每仓库覆盖 half, keyed by the selected tab's workspace key (the `ai-git.layoutOverrides` document). */
  layoutOverrides: LayoutOverrideMap;
  /**
   * Which repository `layout` was resolved for: the selected tab's key -- engine id
   * for an open tab, path for one that could not open -- or null for the Welcome
   * screen. Not re-derivable from `activeRepoId` alone, because an invalid tab has
   * no engine id but still owns a layout scope keyed by its path, and the geometry
   * someone dragged together must survive that tab's invalid phase.
   */
  layoutScopeId: string | null;
  groupMode: GroupMode;
  /**
   * The commit list's walk order (DESIGN.md 2.12.6 Sort ▸). A per-machine view
   * preference like `groupMode`, not repository state: it rides every log page
   * through LogFilterDto.sort and is deliberately outside Reset Filters --
   * changing the order asks the same question differently, it does not filter.
   */
  logSort: LogSortDto;
  recent: RecentRepository[];
  repos: RepoTab[];
  /**
   * Key of the selected tab (`tabId`), the single source of truth for selection.
   *
   * Selection is a tab property rather than a repository property because 2.13.3
   * requires a tab to be selectable when it has no repository: a path that failed
   * to restore still has to be shown so the user can retry or remove it, and an
   * id-only model cannot express "nothing open but something selected".
   */
  activeTabId: string | null;
  /**
   * Engine id of the selected tab, or null when the selected tab is invalid.
   *
   * Derived from `activeTabId` by `withSelection` and never stored independently:
   * every repository-bound consumer (panes, dialogs, stores) wants exactly this,
   * and keeping it derived means an invalid tab cannot leak a stale id into a
   * git command.
   */
  activeRepoId: string | null;
  /** Session restore of this process has finished, one way or the other. */
  restored: boolean;
  /** Recently closed tabs, newest first (2.12.2 Reopen Closed Tab); session-only. */
  closedTabs: ClosedTab[];
  /**
   * Engine-side lifecycle per open repository, keyed by engine id
   * (`TabStateDto`, DESIGN.md 4.7 挂起 / 5.6 状态表).
   *
   * Deliberately a map of the engine's answers rather than a field on the tab, and
   * deliberately not derived from `activeTabId`: the shell's selection and the
   * engine's Active slot are two different questions. A tab can be selected while
   * the engine still reports it suspended (the frame between the click and the
   * wake), and a tab can be left behind while a job keeps it Active (the engine
   * declines to park it, see `SuspensionLedger::is_pinned`). Rendering the badge
   * from the selection would draw a parked mark over a live watcher.
   *
   * Absent means "no answer yet", which renders as no badge: an unconfirmed tab is
   * not a claim that it is parked (5.10 错误要说明发生了什么 — the same rule as
   * `watchStore.errors`).
   */
  tabStates: Record<string, TabLifecycle>;
  /**
   * Repository whose 挂起→Active restore is in flight, or null.
   *
   * This drives the 「正在从缓存恢复」 veil (4.7 切回时先渲染快照再后台刷新): the
   * content shown under it is the last snapshot the shell painted, which is exactly
   * what 4.7 promises as the first frame, and the veil says "this is being
   * re-read" while the refresh after the wake lands.
   *
   * Deliberately a single repo id rather than a map keyed by tab, and deliberately
   * not "the engine says suspended": an answer that says suspended with no wake
   * pending is a state nobody is trying to leave, and a veil over it would never
   * clear. Only this window's own click sets it, and the same action clears it in a
   * `finally`, so it cannot outlive the dispatch it belongs to.
   */
  restoring: string | null;

  selection: Record<string, string[]>;
  drafts: Record<string, CommitDraft>;
  welcomeError: string | null;
  /** Persisted "Show Ignored Files" toggle (DESIGN.md 5.3 view options). */
  showIgnored: boolean;
  /** Lazy per-repository ignored listing; never fetched while the toggle is off. */
  ignored: Record<string, IgnoredState>;

  setThemeMode: (mode: ThemeMode) => void;
  setContrastMode: (mode: ContrastMode) => void;
  setLanguage: (language: AppLanguage) => void;
  setUiScale: (scale: number) => void;
  setFontSize: (size: number) => void;
  setDensity: (density: Density) => void;
  setLayout: (patch: Partial<LayoutSizes>) => void;
  /**
   * 命令面板「重置布局」 (DESIGN.md 5.2): drops the selected repository's layout
   * override so it falls back to the global default; with no repository selected,
   * restores the global default itself. Signature unchanged from the title-bar and
   * command-palette entry points that call it as `() => void`.
   */
  resetLayout: () => void;
  setGroupMode: (mode: GroupMode) => void;
  setLogSort: (sort: LogSortDto) => void;
  setShowIgnored: (show: boolean) => void;
  /** Reads the ignored listing of one repository for one worktree signature. */
  refreshIgnored: (repoId: string, signature: string) => Promise<void>;
  openRepository: (path: string) => Promise<boolean>;
  /** Shared tab-adoption path for repo_open and clone results (2.11.1). */
  adoptSnapshot: (result: OpenRepositoryResultDto, options?: AdoptOptions) => void;
  /** Closes the tab with this key; an open tab's session is released first. */
  closeTab: (id: string) => Promise<void>;
  /**
   * Selects the tab with this key and hands the engine the Active slot (4.7 切回标签).
   *
   * Resolves when the engine has answered. The selection is applied immediately --
   * waiting for a round trip would make every click wait on the wake of a
   * repository the user has not asked to see yet -- and the engine's answer then
   * decides the badge. A call for the already-selected tab is a no-op, because the
   * engine's LRU clock must not be touched by a click that changed nothing (4.7
   * 「超出按 LRU 关闭最久未用的」 depends on that clock meaning "actually used").
   */
  activateTab: (id: string) => Promise<void>;
  /**
   * Records one engine-announced tab lifecycle (`ShellEvent.tabChanged`).
   *
   * The event describes a tab the user may not be looking at -- a parked background
   * repository, or one the LRU cap closed -- so this is the only writer of
   * `tabStates` for states the shell did not ask for.
   */
  applyTabState: (state: TabStateDto) => void;
  /**
   * Replaces the whole tab-state map from the engine (`tabsStatus`).
   *
   * The repair path for a shell that attached after the events describing the
   * states were emitted (4.12.3 事件与查询双通道): a push cannot reach a subscriber
   * that did not exist yet, so after session restore the map has to be asked for.
   * A tab the engine no longer lists loses its entry rather than keeping a stale
   * badge.
   */
  applyTabsState: (state: TabsStateDto) => void;
  /** Forgets one tab's lifecycle entry (tab closed, engine or shell). */
  dropTabState: (repoId: string) => void;
  /**
   * Removes a tab the *engine* closed (DESIGN.md 4.7 「超出按 LRU 关闭最久未用的
   * Suspended 会话」).
   *
   * Not `closeTab`: the session is already gone, so there is nothing to release and
   * no second close to send. The entry still goes on the reopen stack — an eviction
   * is the engine's decision, not the user's, and Ctrl+Shift+T is how you get back
   * from a decision you did not make (2.12.2).
   */
  removeEvictedTab: (repoId: string) => void;
  /** Reads the engine's tab states, replacing whatever the map holds. */
  resyncTabs: () => Promise<void>;

  /**
   * Retries the open of an invalid tab (2.13.3 提供 Remove / 5.10 提供重试).
   * Resolves false when the path still cannot be opened; the tab stays invalid.
   */
  retryTab: (id: string) => Promise<boolean>;
  /**
   * Drops an invalid tab without touching the closed-tab stack: there is nothing
   * to undo, and pushing it would make a permanently deleted path reappear from
   * the reopen menu on every attempt.
   */
  removeTab: (id: string) => void;
  /**
   * Reopens one closed tab by path: activates the tab when the path is somehow
   * open already, otherwise re-opens the repository and restores the tab near the
   * position it had at close time. Resolves false when the engine could not open
   * the path; the entry then stays on the stack so a transient failure (unmounted
   * drive, locked checkout) is retryable.
   */
  reopenClosedTab: (path: string) => Promise<boolean>;
  /**
   * Reopens the previous session's tabs (2.13.3 启动恢复).
   *
   * Placeholder tabs are published before any repository is opened, so the first
   * paint shows the strip the user left instead of the Welcome screen, and a path
   * that hangs or fails still shows a tab. Opens then run serially: the read lane
   * is `min(4, cores)` with at most two concurrent reads per repository
   * (4.12.3), so a parallel fan-out would have every restored tab competing for the
   * same lanes and would make the tab the user actually wants paint last.
   *
   * Suspension makes the serial order load-bearing rather than merely polite: each
   * open claims the single Active slot and parks its predecessor (4.7), so a restore
   * of ten repositories ends with nine parked and the last one live -- inside
   * DESIGN.md 5.6's budget before the user clicks anything. The selected tab is then
   * claimed explicitly, because the tab the user lands on has to be the live one,
   * whichever order the opens finished in.
   */
  restoreSession: (options: RestoreOptions) => Promise<void>;
  refreshActive: () => Promise<void>;
  applySnapshot: (snapshot: Snapshot) => void;
  /**
   * A pushed `snapshot` notice (DESIGN.md 4.10 「UI 按需拉取」): patch what the notice
   * itself proves and ask for the rows it counted. See `applyNotice`'s definition.
   */
  applyNotice: (notice: SnapshotNotice) => void;
  /** Ask for the change rows of one repository now (wake-from-park, retry). */
  pullRows: (repoId: string) => void;
  /** Drop any pull state for a repository that no longer has a tab. */
  forgetPull: (repoId: string) => void;
  setSelection: (repoId: string, keys: string[]) => void;
  setDraft: (repoId: string, patch: Partial<CommitDraft>) => void;
  setWelcomeError: (message: string | null) => void;
  /** Drops one entry from the recent repositories list (Welcome screen). */
  removeRecent: (path: string) => void;
  activeTab: () => RepoTab | null;
  activeRepo: () => OpenRepoTab | null;
}

const THEME_KEY = 'ai-git.theme';
const LAYOUT_KEY = 'ai-git.layout';
/**
 * Per-repository pane sizes (5.2 尺寸持久化: 全局默认 + 每仓库覆盖). Sibling of
 * `ai-git.layout` and named by the same convention -- `ai-git.` prefix plus a
 * camelCase noun, one document per concern -- and holding a JSON map from tab
 * workspace key (`tabId`: engine id for an open tab, path for one that could not
 * open) to `{ sizes, touchedAt }`.
 */
const LAYOUT_OVERRIDES_KEY = 'ai-git.layoutOverrides';
const RECENT_KEY = 'ai-git.recent';
const GROUP_KEY = 'ai-git.groupMode';
// The commit-list walk order (LogFilterDto.sort). Same string-preference
// paradigm as GROUP_KEY -- a closed enum stored as its wire value, validated
// against a whitelist on read. Deliberately NOT in the engine settings
// document: the order one prefers on this machine is a view preference, not
// repository state.
const LOG_SORT_KEY = 'ai-git.logSort';
/** The engine's default arm (LogSortDto's serde default); anything unreadable
 * or off-whitelist in storage degrades here rather than erroring or walking. */
export const DEFAULT_LOG_SORT: LogSortDto = 'committer_time';
const SCALE_KEY = 'ai-git.uiScale';
const FONT_KEY = 'ai-git.fontSize';

/** 5.3: off by default -- ignored paths are noise for the commit loop, and listing
 * them costs a second git invocation per repository. */
const IGNORED_KEY = 'ai-git.showIgnored';
const DENSITY_KEY = 'ai-git.density';

function loadTheme(): ThemeMode {
  const stored = readString(THEME_KEY, 'system');
  return stored === 'light' || stored === 'dark' ? stored : 'system';
}

/** Whitelist read (the `loadTheme` paradigm): an off-whitelist or legacy
 * value falls back to the engine default instead of reaching the DTO. Exported
 * for the storage-fallback test; the state initializer is the only production
 * caller. */
export function loadLogSort(): LogSortDto {
  const stored = readString(LOG_SORT_KEY, DEFAULT_LOG_SORT);
  return stored === 'author_time' || stored === 'topo' || stored === 'committer_time' ? stored : DEFAULT_LOG_SORT;
}

function clampScale(value: number): number {
  if (!Number.isFinite(value)) return 1;
  return Math.min(UI_SCALE_MAX, Math.max(UI_SCALE_MIN, value));
}

function clampFontSize(size: number): number {
  if (!Number.isFinite(size)) return FONT_SIZE_DEFAULT;
  return Math.min(FONT_SIZE_MAX, Math.max(FONT_SIZE_MIN, Math.round(size)));
}

function loadFontSize(): number {
  return clampFontSize(Number(readString(FONT_KEY, String(FONT_SIZE_DEFAULT))));
}

function loadScale(): number {
  const stored = Number(readString(SCALE_KEY, '1'));
  return clampScale(Number.isFinite(stored) ? stored : 1);
}

/**
 * Pre-engine first-run density. This is *not* the product default: the authority is
 * `AppearanceSettings::default` in `core/src/settings.rs`, which `settingsStore
 * .applyAppearance` pushes over this value as soon as the engine answers, and whose
 * `defaults_match_design_baseline` test pins 紧凑 as the 5.2 baseline. The store needs
 * a value only for the frames before that answer, so the rule here is agreement, not
 * opinion: reading anything other than the engine's default would paint one density
 * and repaint another on every single launch, which is the flash this mirror exists
 * to avoid. Same reasoning as `loadContrastMode` below, which stores the engine's
 * stance rather than resolving it early.
 *
 * (Changing the shipped default therefore is a cross-language decision — settings.rs,
 * its pinning test, `defaultSettings()` in `api/types.ts` and this line all state it.
 * Measured against the reference IDE, its chrome gaps sit on this scale's *comfortable*
 * steps — 8px checkbox-to-mark, 9–10px mark-to-label — while row heights are 「固定」 in
 * both densities, so 紧凑 ships IDEA-sized rows with sub-IDEA air between them. Left as
 * written because four places and a test say 紧凑, and three of them are not UI.)
 */
function loadDensity(): Density {
  return readString(DENSITY_KEY, 'compact') === 'comfortable' ? 'comfortable' : 'compact';
}

/**
 * 引擎应答前的高对比档位初值：读首帧前缓存的**档位**（`readContrastMode`，与
 * main.tsx 的 bootstrapHighContrast 同一个读点），无缓存就是 `system`。这里刻意
 * 不解析成开关——解析要用 `prefers-contrast: more`，那是 App.tsx 每次渲染都做
 * 的事（与引擎 `ContrastMode::is_high` 同一张真值表），store 只存档位才能与
 * settings.json 的真相一一对应；engine 应答后 applyAppearance 覆盖本值。
 */
function loadContrastMode(): ContrastMode {
  if (typeof window === 'undefined') return 'system';
  return readContrastMode(window.localStorage);
}

function loadLayout(): LayoutSizes {
  return clampLayoutSizes(readJson<Partial<LayoutSizes>>(LAYOUT_KEY, {}), DEFAULT_LAYOUT, LAYOUT_BOUNDS);
}

/** Reads the override map; a hand-edited or half-written document degrades to "no overrides". */
function loadLayoutOverrides(): LayoutOverrideMap {
  return normalizeLayoutOverrides(
    readJson<unknown>(LAYOUT_OVERRIDES_KEY, {}),
    DEFAULT_LAYOUT,
    LAYOUT_BOUNDS,
    MAX_LAYOUT_OVERRIDES,
  );
}

function loadRecent(): RecentRepository[] {
  const stored = readJson<RecentRepository[]>(RECENT_KEY, []);
  return Array.isArray(stored)
    ? stored
        .filter((entry) => entry && typeof entry.path === 'string')
        .slice(0, MAX_RECENT)
        .map((entry) => ({
          path: entry.path,
          name: typeof entry.name === 'string' ? entry.name : entry.path,
          lastOpened: typeof entry.lastOpened === 'number' ? entry.lastOpened : Date.now(),
        }))
    : [];
}

function nameFromPath(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, '');
  const index = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'));
  return index >= 0 ? trimmed.slice(index + 1) : trimmed;
}

function defaultIgnored(): IgnoredState {
  return { signature: null, entries: [], truncated: false, error: null, loading: false };
}

/**
 * The one initial draft. Exported because `drafts` is a `Record<string, CommitDraft>`:
 * an absent tab's draft is read as `drafts[repoId] ?? …`, and TypeScript types that
 * indexed read as a present `CommitDraft` (the project does not enable
 * `noUncheckedIndexedAccess`), so an inline literal fallback is never checked against
 * the interface — a field added to `CommitDraft` stays invisible there until it is
 * `undefined` at runtime. One factory means one list of defaults.
 */
export function defaultDraft(): CommitDraft {
  return {
    message: '',
    amend: false,
    amendOptions: { keepMessage: true, keepAuthor: true, keepCommitter: false },
    signOff: false,
    author: null,
    runHooks: null,
    sign: null,
  };
}

/**
 * Rebuilds the derived selection fields after any change to `repos` or
 * `activeTabId`.
 *
 * A selected tab that disappears falls back to the first tab, so the workspace is
 * never left without a selection while tabs exist. Callers that know *where* the
 * tab was (closeTab) choose the left neighbour themselves before calling, which is
 * the rule a browser tab strip follows: the tabs around the one you closed are the
 * ones you were working between. An invalid selected tab is *not* redirected: the
 * user is looking at a failed repository on purpose and 5.10 gives them the choice.
 *
 * The layout is resolved here as well (5.2 全局默认 + 每仓库覆盖): every selection
 * change runs this function, so the panes repaint with the new repository's
 * geometry -- or the global default when it has no override -- without any switch
 * site having to remember to re-apply sizes.
 */
function withSelection(
  state: Pick<AppState, 'repos' | 'activeTabId' | 'layoutGlobal' | 'layoutOverrides'>,
): Pick<AppState, 'repos' | 'activeTabId' | 'activeRepoId' | 'layout' | 'layoutScopeId'> {
  let activeTabId = state.activeTabId;
  const selected = state.repos.find((entry) => tabId(entry) === activeTabId) ?? null;
  if (!selected && state.repos.length > 0) {
    activeTabId = tabId(state.repos[0]);
  } else if (!selected) {
    activeTabId = null;
  }
  const active = state.repos.find((entry) => tabId(entry) === activeTabId) ?? null;
  const layoutScopeId = active ? tabId(active) : null;
  return {
    repos: state.repos,
    activeTabId,
    activeRepoId: active?.kind === 'open' ? active.repoId : null,
    layout: resolveLayout(state.layoutOverrides, layoutScopeId, state.layoutGlobal),
    layoutScopeId,
  };
}

function persistRecent(recent: RecentRepository[]): void {
  writeJson(RECENT_KEY, recent);
}

/** Maps the live store onto the session document (2.13.3 启动恢复). */
function sessionDocument(
  state: Pick<AppState, 'repos' | 'activeTabId'>,
  activeSince: number,
): SessionDocument {
  return {
    version: SESSION_SCHEMA_VERSION,
    // Every tab is recorded, including one whose path could not be opened. Two
    // reasons, and the second is the decisive one:
    //
    // 2.13.3 answers a failed path with 「标签标记为失效，提供 Remove」, which makes
    // Remove the *only* way to forget a workspace. Silently dropping it from the
    // document instead would take that decision away -- and a path that failed
    // because a removable disk was asleep or a network share had not mounted is a
    // tab the user would have to hunt down and re-open by hand.
    //
    // And a filter here would make the layout depend on a race: the mirror writes
    // after every change, so whether an unavailable path survived to the next
    // launch would depend on whether the write landed while the open was still in
    // flight. Which tabs come back must not depend on timing.
    tabs: state.repos.map((entry) => ({
      path: entry.path,
      name: entry.name,
      // `lastActive` is the recency key `pickRestoreTabs` trims by. A tab is
      // selected-or-not; it is not "more selected" once its open lands, so the
      // timestamp is written from the selected tab regardless of kind.
      lastActive: tabId(entry) === state.activeTabId ? activeSince : 0,
    })),
    // The selected tab's path, whatever state it is in: returning to the tab the
    // user left is faithful even when that tab shows the 5.10 error card, whose
    // whole point is that the rest of the strip stays one click away.
    activePath: state.repos.find((entry) => tabId(entry) === state.activeTabId)?.path ?? null,
  };
}

const initialLayoutGlobal = loadLayout();
const initialLayoutOverrides = loadLayoutOverrides();

/**
 * The one snapshot pull coordinator (DESIGN.md 4.10 「UI 按需拉取」), built on first
 * use rather than at module scope because it closes over the store: `applySnapshot`
 * is its applier, and reading it through `getState()` at call time is what lets the
 * store be created first. A module singleton is the point — coalescing notices only
 * works if every notice and every activation reaches the same instance, which a hook
 * or a per-component owner would not guarantee.
 */
let pullCoordinator: SnapshotPullCoordinator | null = null;
function pulls(): SnapshotPullCoordinator {
  if (!pullCoordinator) {
    pullCoordinator = new SnapshotPullCoordinator(
      (repoId) => api.dispatch({ type: 'fetchSnapshot', repoId }),
      (snapshot) => useAppStore.getState().applySnapshot(snapshot),
      (repoId, error) => {
        // Console only: see the catch in `run` for why a background pull does not get
        // a surface. `repo.not_found` is the expected entry here (a notice for a tab
        // closed between the two awaits), so a toast would be noise.
        console.warn('[snapshot] pull rejected', repoId, toApiError(error).messageKey);
      },
    );
  }
  return pullCoordinator;
}

export const useAppStore = create<AppState>((set, get) => ({
  themeMode: loadTheme(),
  contrastMode: loadContrastMode(),
  language: detectLanguage(),
  uiScale: loadScale(),
  fontSize: loadFontSize(),
  density: loadDensity(),
  // The resolved layout starts as the global default because no tab is selected
  // yet; `withSelection` re-derives it on the first selection change.
  layout: resolveLayout(initialLayoutOverrides, null, initialLayoutGlobal),
  layoutGlobal: initialLayoutGlobal,
  layoutOverrides: initialLayoutOverrides,
  layoutScopeId: null,
  groupMode: readString(GROUP_KEY, 'directory') === 'module' ? 'module' : 'directory',
  logSort: loadLogSort(),
  recent: loadRecent(),
  repos: [],
  activeTabId: null,
  activeRepoId: null,
  restored: false,
  closedTabs: [],
  tabStates: {},
  restoring: null,
  selection: {},
  drafts: {},
  showIgnored: readString(IGNORED_KEY, 'false') === 'true',
  ignored: {},
  welcomeError: null,

  setThemeMode: (mode) => {
    writeString(THEME_KEY, mode);
    set({ themeMode: mode });
  },
  setContrastMode: (mode) => {
    // The mirror is written here (single writer, same rule as setThemeMode above):
    // the value reaching this action is either the engine's stance via
    // applyAppearance or the user's click in the settings dialog, and both are
    // genuine stances worth caching for the next pre-paint bootstrap. The earlier
    // boolean scheme had to *avoid* writing here because a `false` could not tell
    // "declined" from "never asked"; a tri-state can, so the cache stays honest.
    if (typeof window !== 'undefined') writeContrastMode(window.localStorage, mode);
    set({ contrastMode: mode });
  },
  setLanguage: (language) => {
    changeLanguage(language);
    set({ language });
  },
  setUiScale: (scale) => {
    const next = clampScale(scale);
    writeString(SCALE_KEY, String(next));
    set({ uiScale: next });
  },
  setFontSize: (size) => {
    const next = clampFontSize(size);
    writeString(FONT_KEY, String(next));
    set({ fontSize: next });
  },
  setDensity: (density) => {
    writeString(DENSITY_KEY, density);
    set({ density });
  },
  setLayout: (patch) => {
    // The patch merges into the RESOLVED sizes -- the geometry the user is looking
    // at and dragging -- not into the global document, so overriding one pane of a
    // repository never bakes the repository's other overrides into the global half.
    const { layout, layoutGlobal, layoutOverrides, layoutScopeId } = get();
    const next = clampLayoutSizes({ ...layout, ...patch }, DEFAULT_LAYOUT, LAYOUT_BOUNDS);
    if (layoutScopeId === null) {
      // Welcome screen (no tab selected): there is no repository to scope to, so
      // the drag edits the global default itself -- the pre-override behaviour.
      writeJson(LAYOUT_KEY, next);
      set({ layoutGlobal: next, layout: next });
      return;
    }
    // writeLayoutOverride owns the invariant that an entry exists only while it can
    // deviate: dragging a pane back to exactly the global width drops the
    // repository's record instead of storing a third copy of the default.
    const nextOverrides = writeLayoutOverride(layoutOverrides, layoutScopeId, next, {
      defaults: DEFAULT_LAYOUT,
      bounds: LAYOUT_BOUNDS,
      global: layoutGlobal,
      now: Date.now(),
      cap: MAX_LAYOUT_OVERRIDES,
    });
    writeJson(LAYOUT_OVERRIDES_KEY, nextOverrides);
    set({ layoutOverrides: nextOverrides, layout: resolveLayout(nextOverrides, layoutScopeId, layoutGlobal) });
  },
  resetLayout: () => {
    const { layoutGlobal, layoutOverrides, layoutScopeId } = get();
    if (layoutScopeId !== null) {
      // 重置布局 over a repository drops *its* override so the panes fall back to
      // the global default -- 5.2's override model in the direction the user means
      // ("get this workspace back to normal"), which also leaves deliberately tuned
      // global sizes untouched.
      const nextOverrides = removeOverride(layoutOverrides, layoutScopeId);
      if (nextOverrides === layoutOverrides) return; // nothing was overridden: no write, no repaint
      writeJson(LAYOUT_OVERRIDES_KEY, nextOverrides);
      set({ layoutOverrides: nextOverrides, layout: layoutGlobal });
      return;
    }
    // Welcome screen: the only layout in reach is the global default itself, so
    // reset restores it from whatever a hand-edited document drifted to (an
    // out-of-bounds global is otherwise only corrected at the next load).
    writeJson(LAYOUT_KEY, DEFAULT_LAYOUT);
    set({ layoutGlobal: DEFAULT_LAYOUT, layout: DEFAULT_LAYOUT });
  },
  setGroupMode: (mode) => {
    writeString(GROUP_KEY, mode);
    set({ groupMode: mode });
  },
  setLogSort: (sort) => {
    writeString(LOG_SORT_KEY, sort);
    set({ logSort: sort });
  },
  setShowIgnored: (show) => {
    writeString(IGNORED_KEY, String(show));
    set({ showIgnored: show });
  },
  refreshIgnored: async (repoId, signature) => {
    const current = () => get().ignored[repoId];
    // Single-flight: a refresh storm (file watcher + manual refresh) must not fan
    // out into one git invocation per event, and a signature that is already
    // cached -- successfully or not -- is never re-read implicitly.
    const cached = current();
    if (cached && (cached.loading || cached.signature === signature)) return;
    const patch = (partial: Partial<IgnoredState>) => {
      const previous = current();
      if (previous && previous.signature !== signature && partial.entries === undefined) return;
      set((state) => ({
        ignored: { ...state.ignored, [repoId]: { ...defaultIgnored(), ...previous, ...partial } },
      }));
    };
    patch({ signature, loading: true, entries: [], truncated: false, error: null });
    try {
      const list = await api.repoListIgnored(repoId);
      if (current()?.signature !== signature) return;
      patch({ entries: list.entries, truncated: list.truncated, error: null, loading: false });
    } catch (error) {
      if (current()?.signature !== signature) return;
      // Shown inside the section: an empty list would claim nothing is ignored.
      patch({ error: toApiError(error).messageKey, loading: false });
    }
  },
  removeRecent: (path) => {
    const recent = get().recent.filter((entry) => entry.path !== path);
    persistRecent(recent);
    set({ recent });
  },
  openRepository: async (path) => {
    const trimmed = path.trim();
    if (!trimmed) {
      set({ welcomeError: 'app.pathRequired' });
      return false;
    }
    // A path that is already open is a selection, not a new tab: opening it again
    // would hand the engine a second session for one worktree.
    const existing = get().repos.find((entry) => samePath(entry.path, trimmed) || (entry.repoId !== null && samePath(entry.repoId, trimmed)));
    if (existing) {
      get().activateTab(tabId(existing));
      set({ welcomeError: null });
      return true;
    }
    set({ welcomeError: null });
    try {
      const result = await api.repoOpen(trimmed);
      get().adoptSnapshot(result, { expectedPath: trimmed });
      return true;
    } catch (error) {
      const apiError = toApiError(error);
      set({ welcomeError: apiError.messageKey || apiError.code });
      return false;
    }
  },
  adoptSnapshot: (result, options) => {
    const select = options?.select ?? true;
    const snapshot = result.snapshot;
    const openedPath = snapshot.repoRoot || result.repoId;
    const name = nameFromPath(openedPath || result.repoId);
    // An open upgrades any tab already standing for this path -- the placeholder
    // session restore published, or a tab whose engine id was spelled differently
    // when it was first adopted -- so one worktree keeps exactly one session.
    const position = get().repos.findIndex(
      (entry) =>
        (options?.expectedPath !== undefined && samePath(entry.path, options.expectedPath)) ||
        samePath(entry.path, openedPath) ||
        (entry.repoId !== null && (entry.repoId === result.repoId || samePath(entry.repoId, result.repoId))),
    );
    const previous = position >= 0 ? get().repos[position] : null;
    const tab: OpenRepoTab = {
      kind: 'open',
      repoId: result.repoId,
      path: previous?.path || openedPath || name,
      root: snapshot.repoRoot,
      // A restored tab keeps the name the session recorded for it: the user
      // recognises the label they left, even if the folder was renamed on disk.
      name: previous?.name && previous.name !== nameFromPath(previous.path) ? previous.name : name,
      snapshot,
      loading: false,
      error: null,
    };
    const repos = [...get().repos];
    if (position >= 0) repos[position] = tab;
    else repos.push(tab);
    // The key changes when a placeholder is upgraded (path -> engine id), so a
    // selection that pointed at the upgraded tab follows it instead of falling
    // back to the first tab.
    const activeBefore = get().activeTabId;
    const nextActiveId = select || (previous && tabId(previous) === activeBefore) ? result.repoId : activeBefore;
    const recent = [
      { path: tab.path, name, lastOpened: Date.now() },
      ...get().recent.filter((entry) => entry.path !== tab.path),
    ].slice(0, MAX_RECENT);
    persistRecent(recent);
    set((state) => ({
      ...withSelection({ ...state, repos, activeTabId: nextActiveId }),
      recent,
      // The draft is keyed by engine id, so a restored or re-opened repository
      // picks up its persisted message (2.13.3 崩溃/退出后恢复) the first time the
      // repository appears; an in-memory draft always wins over the copy.
      drafts: state.drafts[result.repoId] ? state.drafts : { ...state.drafts, [result.repoId]: { ...defaultDraft(), message: readDraft(result.repoId) } },
      welcomeError: null,
    }));
    // The sink follows the *selected* repository: a background tab finishing its
    // open during restore must not retarget the watcher away from the tab the user
    // is looking at (one sink per window, replaced on every rebind).
    if (get().activeRepoId === result.repoId) shellEvents.bindRepo(result.repoId);
    // The engine answers the open with the watch decision it just made, because
    // its `watchChanged` event can land before this window subscribes to the
    // repository (4.4 降级提示 must survive a late-attaching window).
    useWatchStore.getState().seed(result.repoId, result.watch);
  },
  closeTab: async (id) => {
    const { repos, activeTabId } = get();
    const index = repos.findIndex((repo) => tabId(repo) === id);
    if (index < 0) return;
    const tab = repos[index];
    // Derived here, from the tab being closed: after this call the repo state is
    // gone and the path can only be re-read from disk, which reopen must not do.
    const closed: ClosedTab = { path: tab.path, name: tab.name, index };
    if (tab.kind === 'open') {
      // DESIGN.md 4.10 「切换分支、关闭标签时批量取消」: issued before the close so the
      // flip reaches the running engine while the close is still queued behind it on the
      // two-thread mutation executor (api/commands.ts `cancelRepoJobs`).
      api.cancelRepoJobs(tab.repoId);
      try {
        await api.repoClose(tab.repoId);
      } catch {
        /* closing a stale session must still drop the tab */
      }
      // The draft is flushed, not deleted: closing a tab is not abandoning the
      // message (only a successful commit clears it -- 2.13.3).
      flushDraft(tab.repoId);
    }
    const nextRepos = repos.filter((repo) => tabId(repo) !== id);
    // The left neighbour takes the selection when the closed tab was selected --
    // the tabs around the one you closed are the ones you were working between.
    const neighbour = nextRepos[Math.max(0, index - 1)];
    const nextActiveId = activeTabId === id ? (neighbour ? tabId(neighbour) : null) : activeTabId;
    set((state) => {
      const selection = { ...state.selection };
      const drafts = { ...state.drafts };
      const ignored = { ...state.ignored };
      if (tab.kind === 'open') {
        delete selection[tab.repoId];
        delete drafts[tab.repoId];
        delete ignored[tab.repoId];
      }
      // Only a repository that actually opened goes on the undo stack. An invalid
      // tab never became a session, so "reopen" would re-offer a path that just
      // failed and surface a second error toast for it.
      const closedTabs =
        tab.kind === 'open'
          ? // Re-closing a path already on the stack moves it to the top rather than
            // stacking a second entry: one closed tab can only be undone once.
            [closed, ...state.closedTabs.filter((entry) => entry.path !== closed.path)].slice(0, MAX_CLOSED_TABS)
          : state.closedTabs;
      return { ...withSelection({ ...state, repos: nextRepos, activeTabId: nextActiveId }), closedTabs, selection, drafts, ignored };
    });
    if (tab.kind === 'open') {
      get().dropTabState(tab.repoId);
      // The commit identity is a person's name and address, so it is dropped with
      // the repository it describes rather than kept in memory for a session that
      // no longer exists (DESIGN.md 4.10 隐私: 数据只在需要它的生命周期内存在).
      useIdentityStore.getState().forget(tab.repoId);
      // The watch notice describes a live watcher, so it goes with the watcher:
      // a stale entry would paint a warning badge the moment the same path were
      // opened again, before the new decision arrives.
      useWatchStore.getState().clear(tab.repoId);
      // The worktree listing is per repository and can be mid-write; dropping it here is what
      // stops a reply for the closed session from landing in the panel (worktreeStore.forget).
      useWorktreeStore.getState().forget(tab.repoId);
      // Same reasoning for the submodule panel, with one more reason: its selection
      // survives tab switches on purpose, so a repository that is *gone* is the only
      // remaining event that should clear it — a selection kept after close would name
      // paths of a session that no longer exists and could be adopted by a different
      // repository at the same path (submoduleStore.forget).
      useSubmoduleStore.getState().forget(tab.repoId);
      // The pull coordinator's watermark is per repository too, and dropping it is not
      // optional hygiene: a repository id is derived from its canonical path
      // (`RepoId::new(display_path(canonical))` in the engine's open lane), so opening
      // the same folder again reuses the id. A watermark left behind from the closed
      // session would then claim the new session's rows are already on screen — and
      // the first notice after the reopen, arriving at a generation the old session
      // had already reached, would be skipped instead of pulled.
      get().forgetPull(tab.repoId);
    }
    const nextActive = nextRepos.find((repo) => tabId(repo) === get().activeTabId) ?? null;
    if (nextActive?.kind === 'open') shellEvents.bindRepo(nextActive.repoId);
    else shellEvents.bindRepo(null);
  },
  activateTab: async (id) => {
    const tab = get().repos.find((entry) => tabId(entry) === id);
    if (!tab || tabId(tab) === get().activeTabId) return;
    // The event sink follows the repository, not the tab: an invalid tab has
    // nothing to report, and rebinding to null stops the previous repository's
    // watcher from repainting a workspace that is no longer shown.
    shellEvents.bindRepo(tab.kind === 'open' ? tab.repoId : null);
    set((state) => withSelection({ ...state, activeTabId: id }));
    if (tab.kind !== 'open') return;
    // The engine has to be told even though the shell already moved: the click is
    // what parks the repository being left (4.7 切走标签), and the LRU clock only
    // advances here. The answer is applied because the engine may decline to park
    // either tab (`is_pinned`), and the badge has to show what actually happened.
    //
    // The veil covers the tab only when the engine last said it was parked -- that
    // is the case where the content on screen is a snapshot rather than a live read
    // (4.7 切回时先渲染快照再后台刷新) -- and it is cleared by this same call, so a
    // rejected dispatch cannot leave a workspace permanently covered.
    //
    // A failure is not swallowed: the shell has already selected the tab, so the
    // only honest repair is to re-read the engine's whole tab state -- if the click
    // did not land, the badges the strip is about to draw are wrong. The key goes
    // to the console because the selection itself succeeded; a toast for a state the
    // user can already see corrected would be noise (5.10 不重复打扰已经恢复的错误).
    const wasSuspended = get().tabStates[tab.repoId] === 'suspended';
    if (wasSuspended) set({ restoring: tab.repoId });
    try {
      const state = await api.dispatch({ type: 'activateTab', repoId: tab.repoId });
      get().applyTabState(state);
    } catch (error) {
      console.warn('[tabs] activateTab rejected', toApiError(error).messageKey);
      await get().resyncTabs();
    } finally {
      if (wasSuspended) set((state) => (state.restoring === tab.repoId ? { restoring: null } : state));
    }
  },
  applyTabState: (state) => {
    // A `closed` lifecycle is announced for an LRU eviction the shell did not ask
    // for. Dropping only the map entry would leave a tab that points at a session
    // which no longer exists -- every command from it would answer `repo.not_found`
    // -- so the tab goes too (`removeEvictedTab`).
    if (state.state === 'closed') {
      get().removeEvictedTab(state.repoId);
      return;
    }
    set((prev) => ({ tabStates: { ...prev.tabStates, [state.repoId]: state.state } }));
  },
  applyTabsState: (state) => {
    const next: Record<string, TabLifecycle> = {};
    for (const tab of state.tabs) {
      if (tab.state !== 'closed') next[tab.repoId] = tab.state;
    }
    set({ tabStates: next });
    // A resync is also how a shell that missed the eviction event catches up: the
    // engine's list is the authority on which sessions exist, so a tab missing from
    // it is a tab whose session is gone.
    const live = new Set(state.tabs.map((tab) => tab.repoId));
    for (const tab of get().repos) {
      if (tab.kind === 'open' && !live.has(tab.repoId)) get().removeEvictedTab(tab.repoId);
    }
  },
  dropTabState: (repoId) => {
    set((prev) => {
      if (!(repoId in prev.tabStates)) return prev;
      const tabStates = { ...prev.tabStates };
      delete tabStates[repoId];
      return { tabStates };
    });
  },
  removeEvictedTab: (repoId) => {
    const { repos, activeTabId } = get();
    const index = repos.findIndex((repo) => tabId(repo) === repoId);
    if (index < 0) {
      get().dropTabState(repoId);
      return;
    }
    const tab = repos[index];
    if (tab.kind !== 'open') return;
    const closed: ClosedTab = { path: tab.path, name: tab.name, index };
    const nextRepos = repos.filter((repo) => tabId(repo) !== repoId);
    const neighbour = nextRepos[Math.max(0, index - 1)];
    const nextActiveId = activeTabId === repoId ? (neighbour ? tabId(neighbour) : null) : activeTabId;
    set((state) => {
      const selection = { ...state.selection };
      const drafts = { ...state.drafts };
      const ignored = { ...state.ignored };
      const tabStates = { ...state.tabStates };
      delete selection[tab.repoId];
      delete drafts[tab.repoId];
      delete ignored[tab.repoId];
      delete tabStates[tab.repoId];
      const closedTabs = [closed, ...state.closedTabs.filter((entry) => entry.path !== closed.path)].slice(
        0,
        MAX_CLOSED_TABS,
      );
      return { ...withSelection({ ...state, repos: nextRepos, activeTabId: nextActiveId }), closedTabs, selection, drafts, ignored, tabStates };
    });
    // Same per-repository cleanup as an explicit close: these maps describe a live
    // session, and the engine has just ended this one. The draft is flushed rather
    // than deleted -- the eviction is not the user abandoning a message (2.13.3).
    flushDraft(tab.repoId);
    useIdentityStore.getState().forget(tab.repoId);
    useWatchStore.getState().clear(tab.repoId);
    useWorktreeStore.getState().forget(tab.repoId);
    // An evicted Suspended session's panel state is as dead as a closed one's, and
    // the LRU eviction can return the same path to a *new* session later — which
    // would otherwise adopt the old listing and selection verbatim.
    useSubmoduleStore.getState().forget(tab.repoId);
    get().forgetPull(tab.repoId);
    // The sink follows the tab that ended up selected (same rule as `closeTab`).
    const nextActive = nextRepos.find((repo) => tabId(repo) === get().activeTabId) ?? null;
    shellEvents.bindRepo(nextActive?.kind === 'open' ? nextActive.repoId : null);
  },
  resyncTabs: async () => {
    try {
      get().applyTabsState(await api.dispatch({ type: 'tabsStatus' }));
    } catch (error) {
      // Nothing on screen depends on this succeeding, and an empty map renders no
      // badges -- which is the correct "we do not know" (see `tabStates`).
      console.warn('[tabs] tabsStatus rejected', toApiError(error).messageKey);
    }
  },
  retryTab: async (id) => {
    const tab = get().repos.find((entry) => tabId(entry) === id);
    if (!tab || tab.kind === 'open') return false;
    set((state) => ({
      repos: state.repos.map((entry) => (tabId(entry) === id ? { ...entry, loading: true, error: null } : entry)),
    }));
    try {
      const result = await api.repoOpen(tab.path);
      get().adoptSnapshot(result, { expectedPath: tab.path });
      return true;
    } catch (error) {
      const key = toApiError(error).messageKey;
      set((state) => ({
        repos: state.repos.map((entry) =>
          tabId(entry) === id ? { ...entry, loading: false, error: key || 'app.openFailed' } : entry,
        ),
      }));
      return false;
    }
  },
  removeTab: (id) => {
    const tab = get().repos.find((entry) => tabId(entry) === id);
    if (!tab || tab.kind === 'open') return;
    const nextRepos = get().repos.filter((entry) => tabId(entry) !== id);
    set((state) => withSelection({ ...state, repos: nextRepos, activeTabId: state.activeTabId === id ? null : state.activeTabId }));
  },
  reopenClosedTab: async (path) => {
    const entry = get().closedTabs.find((tab) => tab.path === path);
    if (!entry) return false;
    // A path can be open again while its entry is still on the stack (opened from
    // Recents in the meantime): the dedupe contract forbids a second tab for one
    // path, so bring the existing tab forward instead.
    const existing = get().repos.find((repo) => samePath(repo.path, entry.path));
    if (existing) {
      get().activateTab(tabId(existing));
      set((state) => ({ closedTabs: state.closedTabs.filter((tab) => tab.path !== entry.path) }));
      return true;
    }
    // Recorded so a tab that `adoptSnapshot` adopted in place (same repoId under a
    // different path spelling) is not dragged to `entry.index`: it never left.
    const openedBefore = new Set(get().repos.map((repo) => tabId(repo)));
    // Failure lands in `welcomeError` only -- the Welcome screen's channel, not
    // visible while the tab strip is on screen -- so the caller toasts it.
    if (!(await get().openRepository(entry.path))) return false;
    set((state) => {
      const repos = [...state.repos];
      const from = repos.findIndex((repo) => tabId(repo) === state.activeTabId);
      if (from >= 0 && !openedBefore.has(tabId(repos[from]))) {
        // adoptSnapshot appends; splice moves it back to where it was, clamped
        // because tabs may have been closed while the engine was opening.
        const [tab] = repos.splice(from, 1);
        repos.splice(Math.min(entry.index, repos.length), 0, tab);
      }
      return { ...withSelection({ ...state, repos }), closedTabs: state.closedTabs.filter((tab) => tab.path !== entry.path) };
    });
    return true;
  },
  restoreSession: async (options) => {
    // One attempt per process: the caller is an effect and a second pass would
    // double every open (and double every watcher).
    if (get().restored) return;
    // A detached Diff pane has no session of its own (缺口二): it displays one tab
    // of one repository, and the document it would read describes the *main*
    // window's tab strip. Restoring it there would open every repository the user
    // had open into a window whose whole purpose is one pane.
    //
    // `restored` deliberately stays false. Nothing in a detached window reads it —
    // the render branch for that role is chosen before the "still restoring" check —
    // and leaving it false also keeps the session mirror below quiet, so the gate
    // does not depend on the storage-level one catching the write.
    if (isDetachedWindow()) return;
    const saved = options.enabled ? readSession() : null;
    const wanted = saved ? pickRestoreTabs(saved, Math.max(0, options.maxTabs)) : [];
    const selected = wanted.find((entry) => saved?.activePath === entry.path) ?? wanted[0] ?? null;
    // Publish the shape of the session before touching the engine: the strip and
    // the selected tab exist from the first paint, and the tabs still being opened
    // read as loading rather than as an empty application.
    //
    // Merged into the tabs that already exist rather than replacing them. Settings
    // resolve a moment after mount, and in that window a CLI `open-path` event or
    // an OS folder drop can already have opened a repository (2.13.4) -- the
    // session is a convenience, and it must not delete what the user just asked
    // for with their hands.
    const live = get().repos;
    const placeholders: RepoTab[] = wanted
      .filter((entry) => !live.some((tab) => samePath(tab.path, entry.path)))
      .map((entry) => ({
        kind: 'invalid' as const,
        repoId: null,
        path: entry.path,
        name: entry.name || nameFromPath(entry.path),
        snapshot: null,
        root: null,
        loading: true,
        error: null,
      }));
    const merged = [...live, ...placeholders];
    // The previous session's selected tab, in whatever form it is already on
    // screen. `withSelection` falls back to the first tab when nothing resolves,
    // so a session with no recorded selection still ends up selected.
    const sessionTab = selected ? merged.find((tab) => samePath(tab.path, selected.path)) ?? null : null;
    set(() => ({
      ...withSelection({ ...get(), repos: merged, activeTabId: get().activeTabId ?? (sessionTab ? tabId(sessionTab) : null) }),
      restored: true,
    }));
    for (const entry of wanted) {
      // Serial on purpose (see the action doc comment), and each failure is
      // recorded on its own tab so one unreachable path cannot hide the rest.
      try {
        const result = await api.repoOpen(entry.path);
        // `select: false` for every restored tab: the strip must land on the tab
        // the user left, not on whichever open finished last. Restoring the
        // selection needs no special case here -- `adoptSnapshot` keeps the
        // selection when it upgrades the tab that already holds it.
        get().adoptSnapshot(result, { expectedPath: entry.path, select: false });
      } catch (error) {
        const apiError = toApiError(error);
        set((state) => ({
          repos: state.repos.map((tab) =>
            samePath(tab.path, entry.path)
              ? { ...tab, loading: false, error: apiError.messageKey || apiError.code || 'app.openFailed' }
              : tab,
          ),
        }));
      }
    }
    // The engine is the authority on what the restore left parked (4.7: every open
    // claims the Active slot, so the last path to finish is the live one). The map
    // is filled from the engine rather than inferred, because a window that attached
    // mid-restore may have missed the announcements (4.12.3 事件与查询双通道).
    await get().resyncTabs();
    // Then hand the slot to the tab the user actually lands on. Without this, a
    // restore that ends on tab 1 of 10 shows a repository the engine parked: the
    // strip would read "selected" while the badge said parked and the watch notice
    // said `parked`, all three of them true and none of them what the user expects.
    //
    // Dispatched directly rather than through `activateTab`, which ignores a click
    // on the already-selected tab -- correct for a click (it must not nudge the LRU
    // clock), wrong here, where the tab was selected before the engine was ever
    // asked. No veil: during a restore the content is being read for the first time
    // anyway, and `loading` on the placeholder already says so.
    const landed = get().repos.find((tab) => tabId(tab) === get().activeTabId) ?? null;
    if (landed?.kind === 'open') {
      try {
        get().applyTabState(await api.dispatch({ type: 'activateTab', repoId: landed.repoId }));
      } catch (error) {
        console.warn('[tabs] restore activation rejected', toApiError(error).messageKey);
        await get().resyncTabs();
      }
    }
  },
  refreshActive: async () => {
    const repo = get().activeRepo();
    if (!repo) return;
    set((state) => ({
      repos: state.repos.map((entry) => (tabId(entry) === repo.repoId ? { ...entry, loading: true } : entry)),
    }));
    try {
      const snapshot = await api.repoRefresh(repo.repoId);
      set((state) => ({
        repos: state.repos.map((entry) =>
          entry.kind === 'open' && tabId(entry) === repo.repoId
            ? { ...entry, snapshot, loading: false, error: null }
            : entry,
        ),
      }));
    } catch (error) {
      const apiError = toApiError(error);
      set((state) => ({
        repos: state.repos.map((entry) =>
          tabId(entry) === repo.repoId ? { ...entry, loading: false, error: apiError.messageKey } : entry,
        ),
      }));
    }
  },
  applySnapshot: (snapshot) => {
    set((state) => ({
      repos: state.repos.map((entry) => {
        // An invalid tab has no session, so no snapshot can belong to it; the
        // check is explicit because a placeholder's key is a path, which is the
        // same shape as the ids these events carry.
        if (entry.kind !== 'open' || entry.repoId !== snapshot.repoId) return entry;
        if (entry.snapshot && snapshot.generation < entry.snapshot.generation) return entry;
        return { ...entry, snapshot, loading: false, error: null };
      }),
    }));
    // Every lane that replaces the rows passes here — open, stage, undo, the command
    // answers as well as the pulls — so this is the one place the "which rows are on
    // screen" watermark can be kept honest. Without it the pull coordinator would
    // re-fetch after a stage command whose answer already carried the new list.
    pulls().remember(snapshot.repoId, snapshot.generation);
  },
  applyNotice: (notice) => {
    // A notice is an identity-plus-counters patch: head, branch, detached, the counters
    // and shallow all describe the same change set the rows would, so the tab badge, the
    // status bar and the Log's conflict count settle from it without waiting on the
    // payload (DESIGN.md 4.10 「事件只带 oid / 路径」).
    //
    // The rows are deliberately left exactly as they are. Clearing them to "wait for
    // the pull" would blank the Changes panel for the round trip, which is the opposite
    // of 4.7's 「先渲染快照再后台刷新」: the rows on screen are stale-but-real, and a
    // spinner over a correct list is worse than a list one debounce behind.
    //
    // The generation moves with the counters because they arrived together: labelling a
    // gen-5 counter set as gen 4 would let a still-queued gen-4 notice overwrite it. This
    // is also the store's only watermark for pushed content, which is why a narrower
    // notice (head-only, or counters-only) cannot exist: raising the watermark while
    // patching part of the state strands the rest of the panel on stale data, and the
    // repair fetch that would fix it is exactly what the watermark then discards.
    set((state) => ({
      repos: state.repos.map((entry) => {
        if (entry.kind !== 'open' || entry.repoId !== notice.repoId) return entry;
        // A tab that has never been painted has nothing to patch — and asking anyway is
        // correct, because the pull answers with the complete snapshot.
        if (!entry.snapshot || notice.generation < entry.snapshot.generation) return entry;
        return {
          ...entry,
          snapshot: {
            ...entry.snapshot,
            head: notice.head ?? null,
            headBranch: notice.headBranch ?? null,
            detached: notice.detached,
            status: notice.status,
            shallow: notice.shallow,
            generation: Math.max(entry.snapshot.generation, notice.generation),
          },
        };
      }),
    }));
    pulls().note(notice.repoId, notice.generation);
  },
  pullRows: (repoId) => {
    pulls().pull(repoId);
  },
  forgetPull: (repoId) => {
    pulls().forget(repoId);
  },
  setSelection: (repoId, keys) => {
    set((state) => ({ selection: { ...state.selection, [repoId]: keys } }));
  },
  setDraft: (repoId, patch) => {
    // Side effect outside the updater: a store reducer must stay pure so that a
    // replayed or batched update cannot schedule two saves for one keystroke.
    //
    // This is also the one path that clears a draft (2.13.3 提交成功后清空): a
    // successful commit writes `message: ''`, which `scheduleDraftSave` persists
    // immediately rather than debouncing, so a cleared message cannot come back.
    if (patch.message !== undefined) scheduleDraftSave(repoId, patch.message);
    set((state) => {
      const current = state.drafts[repoId] ?? defaultDraft();
      return { drafts: { ...state.drafts, [repoId]: { ...current, ...patch } } };
    });
  },
  setWelcomeError: (message) => set({ welcomeError: message }),
  activeTab: () => {
    const { repos, activeTabId } = get();
    return repos.find((repo) => tabId(repo) === activeTabId) ?? null;
  },
  activeRepo: () => {
    const tab = get().activeTab();
    return tab && tab.kind === 'open' ? tab : null;
  },
}));

/**
 * Session mirror.
 *
 * Written after every tabs/selection change rather than on shutdown because a
 * crash is exactly the case 2.13.3 asks recovery for, and a shutdown hook is the
 * one thing a crash skips. Gated on `restored`: before the restore has run the tab
 * list is legitimately empty, and writing that would erase the session the
 * restore is about to read -- the failure mode this whole feature exists to avoid.
 */
let lastActiveSince = Date.now();
let lastActiveTabId: string | null = null;
useAppStore.subscribe((state) => {
  if (!state.restored) return;
  if (state.activeTabId !== lastActiveTabId) {
    lastActiveTabId = state.activeTabId;
    lastActiveSince = Date.now();
  }
  writeSession(sessionDocument(state, lastActiveSince));
});
