import { create } from 'zustand';
import type { StoreApi } from 'zustand';
import type { ChangeKind, DiffBaseline } from '../api/types';
import {
  DEFAULT_BASELINE,
  isStoredBaseline,
  isStoredBaselineLabel,
  normalizeBaseline,
  sameBaseline,
  type BaselineFields,
} from '../lib/diffBaseline';
import {
  dropRepo,
  dropTab,
  emptyNav,
  pushHistory,
  stepBackInRepo,
  stepForwardInRepo,
  type NavEntry,
  type NavStack,
} from '../lib/diffNav';
import { readJson, writeJson } from '../lib/storage';
import { isDetachedWindow } from '../lib/windowRole';

/**
 * What a tab is showing — and therefore which engine read renders it and what
 * makes two tabs the same tab.
 *
 * A discriminated union rather than one bag of optional revision fields: a stash
 * entry and a commit are different objects with different base rules, and a flat
 * struct lets a caller build a `{ kind: 'commit', stashId }` tab that the viewer
 * can only render wrongly. Each variant carries exactly the fields its own read
 * needs, so adding a scope means adding a variant instead of auditing which
 * optionals are meaningful for which kind.
 */
export type DiffTab =
  /**
   * Worktree file against a selectable baseline (2.6 变更区, DESIGN.md 2.3
   * 「右侧 `Current version` 决定对比基」). The scope where hunk and line
   * *staging* applies: the worktree is the content the user can still edit,
   * so a selection here describes bytes that exist. Line *unstaging* lives on the
   * `staged` scope below, where the selection describes the index instead.
   *
   * The baseline is carried per tab but deliberately excluded from the identity
   * key (`identityOf`), so a repository has one worktree tab per file and the
   * header's selector re-aims that tab. Two spellings of the same file are the
   * argument: with the baseline in the key, opening `f` at HEAD and then
   * re-aiming the same tab to `v1.2` would put two tabs of `f` in the strip
   * whenever a blame or three-way jump re-opened it, and re-aiming onto a
   * baseline another tab already holds would create two tabs with one identity —
   * a state every `find by identity` path (focus-or-open, back/forward, restore)
   * resolves arbitrarily. Keyed by file, a baseline change is coherent by
   * construction: the back/forward trail entry for `f` still names the tab the
   * user is looking at, and the tab keeps the exclusions the user made.
   *
   * A *freshly opened* tab always starts at `DEFAULT_BASELINE` rather than
   * inheriting whatever that file's last baseline was, because the row the user
   * clicked in the change list counts the HEAD↔worktree pair; a new tab that
   * silently opened at a tag would put a different comparison under the number
   * they just acted on (DESIGN.md 4.12). Stickiness therefore comes from the tab
   * surviving, not from a per-path memory.
   *
   * `baselineLabel` is display-only: the ref the user actually picked (`v1.2`,
   * `origin/main`), which the resolved tag cannot say on its own.
   */
  | {
      id: string;
      repoId: string;
      kind: 'worktree';
      path: string;
      baseline: DiffBaseline;
      baselineLabel?: string;
    }
  /**
   * Staged content against HEAD (2.9.1 暂存区 diff). The mirror scope of
   * `worktree`: it shows the index side, so it is the only scope where line-level
   * *unstage* is meaningful — the lines on screen are the ones the index added.
   *
   * Its own kind rather than a flag on the worktree tab because the two scopes
   * answer different reads (`diff` vs `stagedDiff`) and take opposite writes
   * (stage vs unstage). A flag would let one tab id stand for two different
   * contents, which breaks the identity-dedup above, the persisted-tab restore
   * below, and every `tab.kind` branch in the viewer.
   *
   * Addressed by path alone, like `worktree`: the index is per-repository state,
   * so there is no revision to pin. When the user stages or unstages, the same
   * tab re-reads the new index — which is exactly what the worktree tab already
   * does with the worktree bytes.
   */
  | { id: string; repoId: string; kind: 'staged'; path: string }
  /** One file of one commit against its first parent (2.9.5 变更文件). */
  | { id: string; repoId: string; kind: 'commit'; path: string; commitId: string }
  /**
   * One file of one stash entry (2.14.1 双击查看差异).
   *
   * `untracked` is the flag `stashShow` reported for this path: the untracked
   * half lives in the entry's third parent and has no baseline, so it is a
   * different read rather than a different label. Keeping it on the tab is what
   * makes a restored tab render the same half it was opened on.
   *
   * Addressed by the entry oid rather than the `stash@{N}` label for the same
   * reason every stash command is: a label is a reflog position that renumbers
   * whenever the list changes, and tabs deliberately outlive refreshes and
   * restarts (2.13.1 恢复 Diff 标签).
   *
   * `changeKind` is display-only — the A/M/D badge in the context bar, which the
   * diff read itself cannot report because a content comparison does not carry
   * the rename detection the file listing performed.
   */
  | {
      id: string;
      repoId: string;
      kind: 'stash';
      path: string;
      stashId: string;
      untracked: boolean;
      changeKind: ChangeKind;
    };

/**
 * The fields of a tab that say *what* it shows, excluding its session-local id.
 *
 * `Omit` would collapse the union into one object type whose variant-specific
 * fields become absent, so the union is mapped one variant at a time.
 *
 * A worktree tab's baseline fields are also excluded: they say which pair that
 * file is currently being read at, and the tab is re-aimed in place rather than
 * re-opened, so an identity must not carry them (`identityOf`). `makeTab`
 * therefore takes the stored baseline separately instead of reading it back out
 * of the identity.
 */
export type DiffTabIdentity = DistributiveOmit<
  DiffTab,
  'id' | 'baseline' | 'baselineLabel'
>;

type DistributiveOmit<T, K extends keyof never> = T extends unknown ? Omit<T, K> : never;

interface DiffState {
  tabs: DiffTab[];
  activeTabId: string | null;
  /** Change blocks excluded from "included", keyed per tab. Default: all included. */
  excluded: Record<string, number[]>;
  /**
   * Back/forward trail of visited tab identities (DESIGN.md 2.3 ←/→, toolbar
   * 后退/前进). Session-only like tab ids — it describes where *this* viewing
   * session came from, not what should come back after a restart, and the
   * persistence subscriber below deliberately ignores it. Rules live in
   * lib/diffNav.ts; this store only decides which actions count as a visit.
   */
  nav: NavStack<DiffTabIdentity>;
  /**
   * Opens (or focuses) the worktree diff of one path. Without `base` a fresh tab
   * starts at DEFAULT_BASELINE — the change-list click counts the HEAD↔worktree
   * pair. An explicit `base` is a caller's promise about *which* comparison the
   * tab must show (the compare-with-local dialog names the pair in its title):
   * a fresh tab starts there, and an already-open tab of that file is re-aimed
   * to it in place, because the promise the caller's UI is holding out beats
   * whatever baseline the tab happened to sit at.
   */
  openWorktreeDiff: (repoId: string, path: string, base?: BaselineFields) => void;
  /**
   * Re-aim the worktree tab `tabId` at another comparison baseline (DESIGN.md
   * 2.3 「`Current version` 决定对比基」). Mutates the tab in place rather than opening a new
   * one — see the worktree variant's comment for the identity argument. Returns
   * nothing: the header reads the new label from the diff the engine answers
   * with, which is the only report of what was actually compared.
   *
   * `label` is what the picker called the target; `normalizeBaseline` decides
   * whether it is worth keeping.
   */
  setWorktreeBaseline: (tabId: string, baseline: DiffBaseline, label?: string) => void;
  /** Opens (or focuses) the staged-scope diff of one path — the unstage viewer. */
  openStagedDiff: (repoId: string, path: string) => void;
  openCommitDiff: (repoId: string, commitId: string, path: string) => void;
  openStashDiff: (
    repoId: string,
    stashId: string,
    path: string,
    file: { untracked: boolean; changeKind: ChangeKind },
  ) => void;
  closeTab: (tabId: string) => void;
  closeOthers: (tabId: string) => void;
  closeAll: (repoId: string) => void;
  closeRepo: (repoId: string) => void;
  /**
   * Re-opens the tabs `repoId` had when it was last used, keeping the most
   * recent `limit` of them (0 restores nothing). Already-open tabs of that
   * repository are never duplicated, so this is safe to call on every
   * activation. DESIGN.md 2.13.1 行为: 恢复上次关闭时打开的 Diff 标签.
   */
  restoreTabs: (repoId: string, limit: number) => void;
  setActiveTab: (tabId: string) => void;
  /**
   * Toolbar 后退 (DESIGN.md 2.3): move the trail cursor back to the nearest
   * older destination of `repoId` and focus its tab. Returns false when the
   * repository has nothing older in the trail — the same boolean drives the
   * button's disabled state, and lets the bare ← key fall through to native
   * scrolling instead of swallowing the press at a trail boundary. `repoId`
   * scopes the walk because the toolbar only renders one repository's tabs;
   * see `stepBackInRepo` in lib/diffNav.ts.
   */
  navBack: (repoId: string) => boolean;
  /** Toolbar 前进, same contract as `navBack`. */
  navForward: (repoId: string) => boolean;
  setExcluded: (tabId: string, changeIndex: number, excluded: boolean) => void;
  /**
   * Reconcile a tab's exclusions with a freshly fetched diff of `changeCount`
   * blocks. See the implementation for why this clamps instead of clearing.
   */
  reconcileExcluded: (tabId: string, changeCount: number) => void;
  /**
   * Drop every exclusion of one tab and report how many went. Used after an
   * **unstage**-direction write, at either grain, and the reason is arithmetic
   * rather than taste: exclusions address change blocks by position, and taking
   * content out of the index shrinks the HEAD-vs-index comparison a staged tab
   * renders, so the surviving blocks are renumbered. `reconcileExcluded` clamps
   * out-of-range positions, which is right for a re-fetch but wrong here — an
   * in-range stale index now addresses a *different* block, so the next hunk write
   * would skip a block the user never excluded, or write one they did. With no
   * correct mapping available, the honest options are "clear and say so" (this
   * action) or content-anchored exclusion identity, which is a different feature.
   *
   * The stage direction must NOT call this: staging leaves HEAD and the working
   * tree alone, so the comparison and every block position survive verbatim, and
   * `reconcileExcluded`'s own comment names silent re-inclusion as the failure to
   * avoid.
   */
  resetExcluded: (tabId: string) => number;
}

let tabCounter = 0;

/**
 * Identity of a tab, ignoring the id: the tuple of fields that decide which read
 * the viewer runs. Two tabs with the same identity are the same thing being
 * looked at, so opening one focuses the other.
 *
 * `JSON.stringify` of an explicitly ordered array rather than a join: paths and
 * revision names are user data, and no separator byte is guaranteed to be absent
 * from both. The order is spelled out per variant so adding a field cannot
 * silently re-key tabs that users already have persisted.
 */
function identityOf(tab: DiffTabIdentity): string {
  const parts: (string | boolean)[] = [tab.repoId, tab.kind, tab.path];
  if (tab.kind === 'commit') parts.push(tab.commitId);
  if (tab.kind === 'stash') parts.push(tab.stashId, tab.untracked);
  // A worktree tab's `baseline` is deliberately absent: one file is one tab and
  // the header re-aims it. See the variant's comment for why putting it here
  // would let one identity stand for two open tabs.
  return JSON.stringify(parts);
}

/**
 * Ids only have to be unique inside this process — identity, not id, is what
 * survives a restart — so a counter suffices, and no repository-shaped or
 * user-supplied text ends up in a DOM key.
 *
 * `base` is only consulted for a worktree identity; every other scope has one
 * baseline by definition. Re-normalising even a validated restore keeps the
 * label rule (no label for a structural baseline, none for a spec-shaped label)
 * in the one place that states it.
 */
function makeTab(identity: DiffTabIdentity, base?: BaselineFields): DiffTab {
  tabCounter += 1;
  const id = `${identity.kind}:${tabCounter}`;
  if (identity.kind === 'worktree') {
    const baseline = base
      ? normalizeBaseline(base.baseline, base.baselineLabel)
      : { baseline: DEFAULT_BASELINE };
    return { ...identity, id, ...baseline };
  }
  return { ...identity, id } as DiffTab;
}

/**
 * Record a visit onto `nav`: the trail entries carry the identity key (what
 * makes two destinations the same) plus the repo id the pruning rules address.
 */
function visitNav(
  nav: NavStack<DiffTabIdentity>,
  identity: DiffTabIdentity,
): NavStack<DiffTabIdentity> {
  return pushHistory(nav, { key: identityOf(identity), repoId: identity.repoId, identity });
}

/**
 * Trail maintenance after a close: forget the closed destination, then record
 * the tab the UI auto-landed on as a visit. `landedTabId` is passed only when
 * the close actually moved the user onto that tab; closing an inactive tab
 * shows nothing new, and even if a caller passed it, the consecutive-identity
 * dedup in `pushHistory` would drop the duplicate push.
 */
function landNav(
  tabs: DiffTab[],
  nav: NavStack<DiffTabIdentity>,
  landedTabId: string | null,
): NavStack<DiffTabIdentity> {
  if (landedTabId === null) return nav;
  const landed = tabs.find((tab) => tab.id === landedTabId);
  return landed ? visitNav(nav, landed) : nav;
}

/**
 * Opens `identity`, or focuses the tab already showing it. Either way the user
 * is now looking at that destination, so it becomes a trail visit.
 *
 * `set` is typed as zustand's own setter rather than a hand-written partial
 * callback: the append below needs the updater form, and re-declaring the
 * signature here would silently fork it from the store's.
 *
 * `base` (worktree identities only — `makeTab` ignores it elsewhere) states the
 * comparison the caller promises. A fresh tab starts at it; an existing tab is
 * re-aimed through `setWorktreeBaseline` rather than left where it sits, so the
 * tab never contradicts the UI that just opened it (see `openWorktreeDiff`).
 * Going through the action instead of patching the tab here keeps the
 * exclusion-drop and label rules in the one place that states them.
 */
function focusOrOpen(
  set: StoreApi<DiffState>['setState'],
  get: () => DiffState,
  identity: DiffTabIdentity,
  base?: BaselineFields,
): void {
  const wanted = identityOf(identity);
  const existing = get().tabs.find((tab) => identityOf(tab) === wanted);
  if (existing) {
    set((state) => ({ activeTabId: existing.id, nav: visitNav(state.nav, identity) }));
    if (base && existing.kind === 'worktree') {
      get().setWorktreeBaseline(existing.id, base.baseline, base.baselineLabel);
    }
    return;
  }
  const tab = makeTab(identity, base);
  set((state) => ({
    tabs: [...state.tabs, tab],
    activeTabId: tab.id,
    nav: visitNav(state.nav, identity),
  }));
}

/**
 * Shared body of 后退/前进: ask `step` (stepBackInRepo or stepForwardInRepo)
 * where the press lands, move the cursor there and focus the tab showing that
 * identity — without recording a visit, because arriving by back/forward is
 * not a new destination (that is what makes the trail walkable in both
 * directions). Focus is set directly rather than through `setActiveTab` for
 * exactly that reason.
 *
 * Returns false — moving nothing — when the trail has no such entry, or when
 * the entry names a destination with no open tab. The second case should be
 * unreachable (every close path prunes its identities) but staying put beats
 * jumping the cursor past a hole the user would then have to step over twice.
 */
function stepNav(
  set: StoreApi<DiffState>['setState'],
  get: () => DiffState,
  repoId: string,
  step: (
    stack: NavStack<DiffTabIdentity>,
    repoId: string,
  ) => { index: number; entry: NavEntry<DiffTabIdentity> } | null,
): boolean {
  const { nav, tabs } = get();
  const target = step(nav, repoId);
  if (target === null) return false;
  const tab = tabs.find((candidate) => identityOf(candidate) === target.entry.key);
  if (!tab) return false;
  set({ activeTabId: tab.id, nav: { entries: nav.entries, cursor: target.index } });
  return true;
}

export const useDiffStore = create<DiffState>((set, get) => ({
  tabs: [],
  activeTabId: null,
  excluded: {},
  nav: emptyNav(),

  openWorktreeDiff: (repoId, path, base) =>
    focusOrOpen(set, get, { repoId, kind: 'worktree', path }, base),

  setWorktreeBaseline: (tabId, baseline, label) => {
    set((state) => {
      const tab = state.tabs.find((entry) => entry.id === tabId);
      // Only the worktree scope has a selectable baseline. A stale id or another
      // scope changes nothing rather than growing a field the viewer would then
      // have to ignore — the same reason the union carries per-variant fields.
      if (!tab || tab.kind !== 'worktree') return {};
      const next = normalizeBaseline(baseline, label);
      if (sameBaseline(tab.baseline, next.baseline) && tab.baselineLabel === next.baselineLabel) {
        return {};
      }
      // Exclusions address change blocks *by position*, and a different baseline
      // is a different set of blocks: position 2 of the HEAD comparison is not
      // position 2 of the tag comparison. Keeping them would silently un-exclude
      // or exclude unrelated content, so the choice does not cross a re-aim.
      const { [tabId]: _dropped, ...excluded } = state.excluded;
      return {
        excluded,
        // `baselineLabel` is written explicitly rather than left to the spread:
        // `normalizeBaseline` omits the key for a structural baseline, and a spread
        // of an absent key keeps the old value — so re-aiming a tagged tab back to
        // HEAD would persist `baselineLabel: 'v1'` beside a HEAD baseline. Nothing
        // renders it (the structural arms name themselves from the catalog), which
        // is exactly why it must not sit there: it is a second, contradicted record
        // of the same pick, and any future reader of the field would trust it.
        tabs: state.tabs.map((entry) =>
          entry.id === tabId ? { ...entry, ...next, baselineLabel: next.baselineLabel } : entry,
        ),
      };
    });
  },
  openStagedDiff: (repoId, path) => focusOrOpen(set, get, { repoId, kind: 'staged', path }),
  openCommitDiff: (repoId, commitId, path) =>
    focusOrOpen(set, get, { repoId, kind: 'commit', path, commitId }),
  openStashDiff: (repoId, stashId, path, file) =>
    focusOrOpen(set, get, { repoId, kind: 'stash', path, stashId, ...file }),

  closeTab: (tabId) => {
    set((state) => {
      const { tabs, activeTabId, excluded, nav } = state;
      const index = tabs.findIndex((tab) => tab.id === tabId);
      if (index < 0) return {};
      const nextTabs = tabs.filter((tab) => tab.id !== tabId);
      const nextActive =
        activeTabId === tabId
          ? nextTabs[Math.min(index, nextTabs.length - 1)]?.id ?? null
          : activeTabId;
      // The closed destination leaves the back/forward trail, and the tab the
      // close auto-landed the user on is recorded as a visit (they are now
      // looking at it). Closing an inactive tab lands on nothing new, and the
      // dedup in pushHistory covers callers that pass it anyway.
      const landed =
        activeTabId === tabId
          ? landNav(nextTabs, dropTab(nav, identityOf(tabs[index])), nextActive)
          : dropTab(nav, identityOf(tabs[index]));
      return {
        tabs: nextTabs,
        activeTabId: nextActive,
        excluded: without(excluded, nextTabs),
        nav: landed,
      };
    });
  },

  closeOthers: (tabId) => {
    set((state) => {
      const { tabs, excluded, nav } = state;
      const keep = tabs.find((tab) => tab.id === tabId);
      if (!keep) return {};
      const nextTabs = tabs.filter((tab) => tab.id === tabId || tab.repoId !== keep.repoId);
      let nextNav = nav;
      for (const tab of tabs) {
        if (tab.id !== tabId && tab.repoId === keep.repoId) {
          nextNav = dropTab(nextNav, identityOf(tab));
        }
      }
      // The kept tab is what is on screen after the sweep, so the trail ends on
      // it (deduped when it is already the cursor's entry).
      return {
        tabs: nextTabs,
        activeTabId: tabId,
        excluded: without(excluded, nextTabs),
        nav: visitNav(nextNav, keep),
      };
    });
  },

  closeAll: (repoId) => {
    set((state) => {
      const { tabs, excluded, nav } = state;
      const nextTabs = tabs.filter((tab) => tab.repoId !== repoId);
      return {
        tabs: nextTabs,
        activeTabId: null,
        excluded: without(excluded, nextTabs),
        nav: dropRepo(nav, repoId),
      };
    });
  },

  closeRepo: (repoId) => {
    set((state) => {
      const { tabs, activeTabId, excluded, nav } = state;
      const nextTabs = tabs.filter((tab) => tab.repoId !== repoId);
      return {
        tabs: nextTabs,
        activeTabId: nextTabs.some((tab) => tab.id === activeTabId) ? activeTabId : null,
        excluded: without(excluded, nextTabs),
        nav: dropRepo(nav, repoId),
      };
    });
  },

  restoreTabs: (repoId, limit) => {
    if (limit <= 0) return;
    // A detached Diff pane owns none of the persisted tabs (缺口二). The one
    // document is shared by every webview of this origin and describes the *main*
    // window's Diff strip for that repository; replaying it here would fill a window
    // the user asked to hold one pane with all of them, and select whichever tab the
    // main window happened to be on. The pane's single tab comes from the detach
    // request instead — see `lib/diffDetach.openDetachedTarget`.
    if (isDetachedWindow()) return;
    const { tabs } = get();
    if (tabs.some((tab) => tab.repoId === repoId)) return;
    const stored = readJson<StoredTabs | null>(TABS_KEY, null);
    if (!stored) return;
    // Append order means the tail is the most recent work, so "the most recent
    // limit" is a suffix — and taking it from the end keeps the tab strip in the
    // order the user left it.
    const wanted = stored.tabs
      .map(fromStored)
      .filter((entry): entry is StoredTab => entry !== null)
      .filter((entry) => entry.identity.repoId === repoId)
      .slice(-limit);
    if (wanted.length === 0) return;
    const restored = wanted.map((entry) => makeTab(entry.identity, entry.base));
    const active = restored.find((tab) => stored.activeKey !== null && identityOf(tab) === stored.activeKey);
    set((state) => ({
      tabs: [...state.tabs, ...restored],
      activeTabId: active?.id ?? restored[restored.length - 1]?.id ?? state.activeTabId,
    }));
  },

  setActiveTab: (tabId) => {
    set((state) => {
      const tab = state.tabs.find((entry) => entry.id === tabId);
      // Focusing a tab by clicking it is a visit like opening it — the user
      // decided to look at that destination. A stale id (closed between render
      // and click) changes nothing, and the diff-area sync effect that lands on
      // a fallback tab flows through here too: landing somewhere new *is*
      // seeing it, which is why close-landed tabs are recorded the same way.
      return { activeTabId: tabId, nav: tab ? visitNav(state.nav, tab) : state.nav };
    });
  },

  navBack: (repoId) => stepNav(set, get, repoId, stepBackInRepo),

  navForward: (repoId) => stepNav(set, get, repoId, stepForwardInRepo),

  setExcluded: (tabId, changeIndex, excluded) => {
    set((state) => {
      const current = new Set(state.excluded[tabId] ?? []);
      if (excluded) current.add(changeIndex);
      else current.delete(changeIndex);
      return { excluded: { ...state.excluded, [tabId]: [...current] } };
    });
  },

  reconcileExcluded: (tabId, changeCount) => {
    set((state) => {
      const current = state.excluded[tabId];
      if (current === undefined) return {};
      // Exclusions address change blocks by position, and a re-fetch — a staging
      // round-trip, a snapshot refresh, a whitespace change — can present a
      // different number of blocks. Positions past the end address nothing, so
      // they are dropped; positions that still exist keep the user's choice,
      // because clearing them here would silently re-include work the user just
      // opted out of one keystroke before a stage action.
      const kept = current.filter((index) => index >= 0 && index < changeCount);
      if (sameNumbers(kept, current)) return {};
      return { excluded: { ...state.excluded, [tabId]: kept } };
    });
  },

  resetExcluded: (tabId) => {
    const dropped = (get().excluded[tabId] ?? []).length;
    if (dropped === 0) return 0;
    // Same shape as `without` below rather than a rest-destructure: `without` is
    // the file's established way to rebuild the record by id filter.
    set((state) => {
      const next: Record<string, number[]> = {};
      for (const [id, indices] of Object.entries(state.excluded)) {
        if (id !== tabId) next[id] = indices;
      }
      return { excluded: next };
    });
    return dropped;
  },
}));

/** Drop exclusion entries for tabs that are no longer open. */
function without(excluded: Record<string, number[]>, tabs: DiffTab[]): Record<string, number[]> {
  const live = new Set(tabs.map((tab) => tab.id));
  const next: Record<string, number[]> = {};
  for (const [tabId, indices] of Object.entries(excluded)) {
    if (live.has(tabId)) next[tabId] = indices;
  }
  return next;
}

function sameNumbers(a: number[], b: number[]): boolean {
  return a.length === b.length && a.every((value, index) => value === b[index]);
}

/**
 * Tab identities mirrored to local storage so a restart does not cost the user
 * their place in a review (2.13.1 行为). Only identities are stored: tab ids embed
 * a per-process counter and would collide across sessions. Written after every
 * change rather than on shutdown, because the point is to survive a crash too.
 *
 * A worktree tab's baseline is stored alongside its identity even though it is not
 * part of the identity key: the user re-aimed that tab on purpose, and losing the
 * pick over a restart would put the file back under HEAD while every other tab
 * stayed where it was.
 */
const TABS_KEY = 'ai-git.diffTabs';

/** One validated stored entry: the identity plus the baseline a worktree tab had. */
interface StoredTab {
  identity: DiffTabIdentity;
  base?: BaselineFields;
}

interface StoredTabs {
  tabs: unknown[];
  /** Identity of the selected tab, so the same one is selected again. */
  activeKey: string | null;
}

const CHANGE_KINDS: readonly ChangeKind[] = [
  'added',
  'modified',
  'deleted',
  'renamed',
  'type_changed',
  'untracked',
  'conflict',
];

/**
 * Validate one persisted entry before it becomes a live tab. Storage is a system
 * boundary: it outlives downgrades and can be edited by hand, so an entry that
 * does not describe a renderable read is dropped rather than repaired with
 * defaults — a tab quietly showing the wrong content is worse than a tab that is
 * simply absent.
 *
 * A worktree entry's baseline is the exception that proves the rule. An entry
 * without one is not corrupt, it is *old*: it was written before the baseline
 * existed, when HEAD was the only comparison there was. Replaying that reading is
 * honest, so the missing field means `DEFAULT_BASELINE`. An entry that *does*
 * carry one is validated, because a stored `{type:'revspec'}` with a blank spec
 * would resolve to whatever git likes and label it as the user's choice.
 */
function fromStored(entry: unknown): StoredTab | null {
  if (typeof entry !== 'object' || entry === null) return null;
  const raw = entry as Record<string, unknown>;
  const { repoId, kind, path } = raw;
  if (typeof repoId !== 'string' || !repoId) return null;
  if (typeof path !== 'string' || !path) return null;
  if (kind === 'worktree') {
    const identity = { repoId, kind, path } as const;
    // Absent means "written before the baseline existed", when HEAD was the only
    // comparison there was; replaying that reading is honest, repairing a present
    // but broken one would not be.
    if (raw.baseline === undefined) return { identity };
    if (!isStoredBaseline(raw.baseline)) return null;
    // A baseline the entry cannot name kills the entry; a label that cannot be
    // shown only loses the label. The distinction is proportional: the stored
    // revspec still describes an exact, renderable comparison, so dropping a tab
    // the user had open because its display half is blank would trade a real
    // absence for a cosmetic one. `normalizeBaseline` trims what it keeps.
    const label = isStoredBaselineLabel(raw.baselineLabel) ? raw.baselineLabel : undefined;
    return {
      identity,
      base: normalizeBaseline(raw.baseline, label),
    };
  }
  if (kind === 'staged') return { identity: { repoId, kind, path } };
  if (kind === 'commit') {
    return typeof raw.commitId === 'string' && raw.commitId
      ? { identity: { repoId, kind, path, commitId: raw.commitId } }
      : null;
  }
  if (kind === 'stash') {
    if (typeof raw.stashId !== 'string' || !raw.stashId) return null;
    if (typeof raw.untracked !== 'boolean') return null;
    if (!CHANGE_KINDS.includes(raw.changeKind as ChangeKind)) return null;
    return {
      identity: {
        repoId,
        kind,
        path,
        stashId: raw.stashId,
        untracked: raw.untracked,
        changeKind: raw.changeKind as ChangeKind,
      },
    };
  }
  return null;
}

let persistedTabs: DiffTab[] | null = null;
let persistedActiveId: string | null = null;

useDiffStore.subscribe((state) => {
  if (state.tabs === persistedTabs && state.activeTabId === persistedActiveId) return;
  persistedTabs = state.tabs;
  persistedActiveId = state.activeTabId;
  const active = state.tabs.find((tab) => tab.id === state.activeTabId) ?? null;
  writeJson(TABS_KEY, {
    // Everything but the session-local id, which for a worktree tab includes the
    // baseline it was re-aimed at. `fromStored` re-validates it on the way back.
    tabs: state.tabs.map(({ id: _id, ...stored }) => stored),
    activeKey: active ? identityOf(active) : null,
  } satisfies StoredTabs);
});
