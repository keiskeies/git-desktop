/**
 * Contract guards for DESIGN.md 2.12.6 「提交列表空白」 — the log blank-area
 * context menu.
 *
 * The pure builder `blankMenuEntries` (CommitListPane.tsx) is pinned as an
 * entry table, the diff-viewer-menus.test.ts way: no DOM exists in this
 * harness, and every interesting decision here is structural — which rows
 * exist, which flips its label with the branch scope, which is honest-disabled
 * with which reason (D32: a disabled row states the truth; hiding is not an
 * option), and which store setters each click reaches. Copy is an IDENTITY
 * table of real catalog keys (`log.refresh`, …), so the test pins WHICH KEY
 * each row prints without restating prose, and check-i18n proves the keys
 * exist in both locales.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { blankMenuEntries, type BlankMenuActions, type BlankMenuCopy, type BlankMenuFilters, type BlankMenuScope } from '../CommitListPane';
import type { LogSortDto } from '../../../api/types';
import type { MenuEntry, MenuItemEntry } from '../../common/ContextMenu';

/** Identity copy: every field carries the catalog key the call site passes. */
const COPY: BlankMenuCopy = {
  refresh: 'log.refresh',
  currentBranchOnly: 'log.currentBranchOnly',
  showAllBranches: 'log.showAllBranches',
  resetFilters: 'log.resetFilters',
  noFiltersHint: 'log.noFiltersToReset',
  sort: 'log.sort',
  sortCommitterTime: 'log.sortCommitterTime',
  sortAuthorTime: 'log.sortAuthorTime',
  sortTopo: 'log.sortTopo',
  sortTopoHint: 'log.sortTopoHint',
  showOptions: 'log.show',
  graph: 'log.graph',
  columns: 'log.columns',
  columnAuthor: 'log.columnAuthor',
  columnTimestamp: 'log.columnTimestamp',
  tagNames: 'log.tagNames',
  compactRefs: 'log.compactRefs',
  highlight: 'log.highlight',
  myCommits: 'log.myCommits',
  mergeCommits: 'log.mergeCommits',
  currentBranchHighlight: 'log.currentBranchHighlight',
  firstParent: 'log.firstParent',
  noMerges: 'log.noMerges',
  noHeadHint: 'log.noHeadToPinHint',
};

/** Tracks which actions fired, in order, so onSelect wiring is observable. */
function trackedActions(overrides: Partial<BlankMenuActions> = {}) {
  const calls: string[] = [];
  const push = (name: string) => () => {
    calls.push(name);
  };
  const actions: BlankMenuActions = {
    refresh: push('refresh'),
    toggleHead: push('toggleHead'),
    clearBranches: push('clearBranches'),
    resetSearchBox: push('resetSearchBox'),
    resetFilters: push('resetFilters'),
    toggleGraph: push('toggleGraph'),
    setShowOption: (key, value) => calls.push(`setShowOption:${String(key)}:${String(value)}`),
    setHighlightOption: (key, value) => calls.push(`setHighlightOption:${String(key)}:${String(value)}`),
    graph: false,
    firstParent: false,
    noMerges: false,
    setFirstParent: (value) => calls.push(`setFirstParent:${String(value)}`),
    setNoMerges: (value) => calls.push(`setNoMerges:${String(value)}`),
    show: { author: true, commitTimestamp: false, tagNames: true, compactRefs: false },
    highlight: { myCommits: false, mergeCommits: true, currentBranch: false },
    sort: 'committer_time' as LogSortDto,
    setSort: (sort) => calls.push(`setSort:${sort}`),
    ...overrides,
  };
  return { actions, calls };
}

const NO_FILTERS: BlankMenuFilters = {
  text: false,
  user: false,
  date: false,
  paths: false,
  branches: false,
  firstParent: false,
  noMerges: false,
};
const ALL_BRANCHES: BlankMenuScope = { head: 'abc123', allBranches: true };

function entry(entries: MenuEntry[], id: string): MenuItemEntry {
  const found = entries.find((e) => e.type === 'item' && e.id === id);
  assert.ok(found, `entry ${id} exists`);
  assert.equal(found.type, 'item');
  return found as MenuItemEntry;
}

test('top-level rows match the design order (Sort ▸ after the separator)', () => {
  const { actions } = trackedActions();
  const entries = blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions);
  // refresh / branch-scope / reset-filters / ─ / sort / show-options — the
  // DESIGN.md 2.12.6 row order. Sort ▸ exists now that LogFilterDto.sort
  // exposes the engine walk order (ledger ④).
  assert.deepEqual(
    entries.map((e) => (e.type === 'separator' ? '─' : e.id)),
    ['refresh', 'branch-scope', 'reset-filters', '─', 'sort', 'show-options'],
  );
});

test('sort: three arms, exactly one checked, and the check follows the current arm', () => {
  const ids = ['sort-committer-time', 'sort-author-time', 'sort-topo'] as const;
  const arms: LogSortDto[] = ['committer_time', 'author_time', 'topo'];
  for (const [index, arm] of arms.entries()) {
    const { actions } = trackedActions({ sort: arm });
    const kids = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'sort').children ?? [];
    assert.deepEqual(
      kids.map((e) => (e.type === 'separator' ? '─' : e.id)),
      [...ids],
    );
    // The default arm is a real choice, not an absence: exactly one ✓ at all
    // times, including when nothing was ever picked.
    const items = ids.map((id) => entry(kids, id));
    const checked = items.filter((kid) => kid.checked);
    assert.equal(checked.length, 1, `exactly one arm checked under ${arm}`);
    assert.equal(checked[0].id, ids[index]);
    for (const kid of items) kid.onSelect?.();
  }
});

test('sort: each arm clicks through with its wire value', () => {
  const { actions, calls } = trackedActions();
  const kids = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'sort').children ?? [];
  entry(kids, 'sort-committer-time').onSelect?.();
  entry(kids, 'sort-author-time').onSelect?.();
  entry(kids, 'sort-topo').onSelect?.();
  assert.deepEqual(calls, ['setSort:committer_time', 'setSort:author_time', 'setSort:topo']);
});

test('sort: topo carries the honest blind-spot hint; the time arms need none', () => {
  const { actions } = trackedActions();
  const kids = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'sort').children ?? [];
  assert.equal(entry(kids, 'sort-topo').hint, 'log.sortTopoHint');
  assert.equal(entry(kids, 'sort-committer-time').hint, undefined);
  assert.equal(entry(kids, 'sort-author-time').hint, undefined);
});

test('refresh is always enabled and calls the single fetch lane', () => {
  const { actions, calls } = trackedActions();
  const entries = blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions);
  const refresh = entry(entries, 'refresh');
  assert.equal(refresh.label, 'log.refresh');
  assert.equal(refresh.disabled, undefined);
  refresh.onSelect?.();
  assert.deepEqual(calls, ['refresh']);
});

test('branch toggle: unpinned scope offers the exclusive pin and replaces, not merges', () => {
  const { actions, calls } = trackedActions();
  const scope = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'branch-scope');
  assert.equal(scope.label, 'log.currentBranchOnly');
  // The codebase convention (`branchMenu`'s `disabled: !head`) is a boolean
  // expression, so enabled rows may carry `false` — the renderer only ever
  // checks truthiness, and the test must not freeze which falsy shape won.
  assert.ok(!scope.disabled);
  // No `checked`: a command row naming where the click GOES cannot also
  // claim to be the current state.
  assert.equal(scope.checked, undefined);
  scope.onSelect?.();
  // clearBranches FIRST so a multi-branch pin still ends up at only HEAD.
  assert.deepEqual(calls, ['clearBranches', 'toggleHead']);
});

test('branch toggle: detached HEAD greys the pin half and states why', () => {
  const { actions } = trackedActions();
  const scope = entry(blankMenuEntries(COPY, { head: null, allBranches: true }, NO_FILTERS, actions), 'branch-scope');
  assert.equal(scope.label, 'log.currentBranchOnly');
  assert.equal(scope.disabled, true);
  assert.equal(scope.hint, 'log.noHeadToPinHint');
});

test('branch toggle: any pinned scope offers the release, never disabled', () => {
  const { actions, calls } = trackedActions();
  // Even detached: releasing a pin only clears the selection — no HEAD needed.
  const scope = entry(
    blankMenuEntries(COPY, { head: null, allBranches: false }, { ...NO_FILTERS, branches: true }, actions),
    'branch-scope',
  );
  assert.equal(scope.label, 'log.showAllBranches');
  assert.ok(!scope.disabled);
  assert.equal(scope.hint, undefined);
  scope.onSelect?.();
  assert.deepEqual(calls, ['clearBranches']);
});

test('reset: greyed with a reason while nothing is filtered', () => {
  const { actions } = trackedActions();
  const reset = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'reset-filters');
  assert.equal(reset.label, 'log.resetFilters');
  assert.equal(reset.disabled, true);
  assert.equal(reset.hint, 'log.noFiltersToReset');
});

test('reset: each effective filter lane enables it on its own', () => {
  // `regex`/`matchCase` cannot appear here at all: BlankMenuFilters has no
  // field for them, because filterOf sends them only as modifiers of text —
  // a lone flag leaves the fetched rows untouched and must not enable Reset.
  for (const lane of ['text', 'user', 'date', 'paths', 'branches'] as const) {
    const { actions } = trackedActions();
    const reset = entry(blankMenuEntries(COPY, ALL_BRANCHES, { ...NO_FILTERS, [lane]: true }, actions), 'reset-filters');
    assert.ok(!reset.disabled, `${lane} alone enables Reset`);
    assert.equal(reset.hint, undefined);
  }
});

test('reset: one gesture clears both text lanes and the whole store scope', () => {
  const { actions, calls } = trackedActions();
  const reset = entry(blankMenuEntries(COPY, ALL_BRANCHES, { ...NO_FILTERS, text: true }, actions), 'reset-filters');
  reset.onSelect?.();
  // The box first: it feeds the store through a debounce, so the store-only
  // half would be re-typed back by the pending timer.
  assert.deepEqual(calls, ['resetSearchBox', 'resetFilters']);
});

test('show-options: structure mirrors the toolbar Show ▸ menu plus the graph row', () => {
  const { actions } = trackedActions();
  const show = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'show-options');
  assert.equal(show.label, 'log.show');
  assert.ok(show.children, 'sub-menu');
  assert.deepEqual(
    show.children.map((e) => (e.type === 'separator' ? '─' : e.id)),
    ['graph', 'first-parent', 'no-merges', 'columns', 'tag-names', 'compact-refs', '─', 'highlight-header', 'my-commits', 'merge-commits', 'current-branch'],
  );
  const columns = entry(show.children, 'columns');
  assert.deepEqual(
    (columns.children ?? []).map((e) => (e.type === 'separator' ? '─' : e.id)),
    ['column-author', 'column-timestamp'],
  );
});

test('show-options: every toggle reflects state and flips exactly its own setter', () => {
  const { actions, calls } = trackedActions();
  const show = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'show-options');
  const kids = show.children ?? [];
  // Reflects the caller's state — from trackedActions: graph off, author on,
  // timestamp off, tagNames on, compactRefs off; my off, merge on, current off.
  assert.equal(entry(kids, 'graph').checked, false);
  assert.equal(entry(kids, 'first-parent').checked, false);
  assert.equal(entry(kids, 'no-merges').checked, false);
  const columns = entry(kids, 'columns');
  assert.equal(entry(columns.children ?? [], 'column-author').checked, true);
  assert.equal(entry(columns.children ?? [], 'column-timestamp').checked, false);
  assert.equal(entry(kids, 'tag-names').checked, true);
  assert.equal(entry(kids, 'compact-refs').checked, false);
  assert.equal(entry(kids, 'my-commits').checked, false);
  assert.equal(entry(kids, 'merge-commits').checked, true);
  assert.equal(entry(kids, 'current-branch').checked, false);
  // One click per row, flipping the CURRENT value — not hard-coded true.
  entry(kids, 'graph').onSelect?.();
  entry(kids, 'first-parent').onSelect?.();
  entry(kids, 'no-merges').onSelect?.();
  entry(kids, 'tag-names').onSelect?.();
  entry(kids, 'my-commits').onSelect?.();
  entry(columns.children ?? [], 'column-author').onSelect?.();
  assert.deepEqual(calls, [
    'toggleGraph',
    'setFirstParent:true',
    'setNoMerges:true',
    'setShowOption:tagNames:false',
    'setHighlightOption:myCommits:true',
    'setShowOption:author:false',
  ]);
});

test('show-options: highlight header is a label; the not-cherry placeholder is gone', () => {
  const { actions } = trackedActions();
  const kids = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'show-options').children ?? [];
  const header = entry(kids, 'highlight-header');
  assert.equal(header.label, 'log.highlight');
  assert.equal(header.disabled, true);
  assert.equal(header.hint, undefined, 'a section label, not an unavailable action');
  // §5.1 removed the never-implemented placeholder: no row may pretend to be
  // an unavailable cherry-pick filter. The Graph Options rows are real filters.
  assert.equal(
    kids.some((e) => e.type === 'item' && e.id === 'not-cherry'),
    false,
  );
  assert.equal(entry(kids, 'first-parent').label, 'log.firstParent');
  assert.equal(entry(kids, 'no-merges').label, 'log.noMerges');
});

test('show-options: graph options reflect state and only their own setter', () => {
  const { actions, calls } = trackedActions({ firstParent: true, noMerges: false });
  const kids = entry(blankMenuEntries(COPY, ALL_BRANCHES, NO_FILTERS, actions), 'show-options').children ?? [];
  assert.equal(entry(kids, 'first-parent').checked, true);
  assert.equal(entry(kids, 'no-merges').checked, false);
  entry(kids, 'first-parent').onSelect?.();
  entry(kids, 'no-merges').onSelect?.();
  assert.deepEqual(calls, ['setFirstParent:false', 'setNoMerges:true']);
});

test('reset: a graph option alone enables Reset Filters', () => {
  for (const lane of ['firstParent', 'noMerges'] as const) {
    const { actions } = trackedActions();
    const reset = entry(blankMenuEntries(COPY, ALL_BRANCHES, { ...NO_FILTERS, [lane]: true }, actions), 'reset-filters');
    assert.ok(!reset.disabled, `${lane} alone enables Reset`);
    assert.equal(reset.hint, undefined);
  }
});
