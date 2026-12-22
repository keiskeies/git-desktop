/**
 * DOM behaviour suite: the command palette surface (CommandPalette.tsx).
 *
 * Unit suites (commandRegistry / paletteMatch / paletteRecentStore) pin their
 * modules in isolation. This suite closes the loop the unit level cannot: the
 * rendered Modal really carries the locale placeholder, the rendered row list
 * really is the registry re-ordered by the same matcher/recents rules the
 * component runs, selecting a row really reaches the real seams (uiStore
 * dialog, CustomEvent dispatch on the jsdom realm, the fake IPC bridge), and
 * recents really persist through lib/storage to localStorage with the store's
 * own MAX_RECENT bound.
 *
 * Every expected string is recomputed from the catalogs and module exports
 * the component itself consumes — never hard-coded prose. Two facts are
 * pinned rather than assumed:
 *
 * - The CustomEvent realm: CommandPalette dispatches `new CustomEvent(name)`
 *   into the jsdom window, and jsdom's dispatchEvent only accepts events
 *   built by ITS realm's class. The `globalThis.CustomEvent` pin below is the
 *   environmental repair (the Node global is a different realm's class); the
 *   test then asserts the captured event IS a jsdom-realm CustomEvent, i.e.
 *   the class the component actually dispatched.
 * - Modal closing is rc-motion state, not DOM removal: in jsdom the leave
 *   motion never completes, so "closed" is pinned as `onClose` firing plus
 *   the modal element entering `ant-zoom-leave` — not as the node disappearing.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import * as React from 'react';
import { act } from 'react';
import * as fx from '../../../__tests__/domFixture';

// The realm fix, documented above: keep the pre-pin class to prove the
// component did NOT dispatch a Node-realm event.
const nodeRealmCustomEvent = globalThis.CustomEvent;
globalThis.CustomEvent = fx.nativeWindow.CustomEvent;

type App = fx.AppModules;
type Ctl = { setOpen: (open: boolean) => void };

/** The three pure libs the rows memo runs; same module instances as the app's. */
async function libs() {
  const [reg, pm, init, shorts, stage, role] = await Promise.all([
    import('../../commandRegistry'),
    import('../../paletteMatch'),
    import('../../../i18n/pinyinInitials'),
    import('../../shortcuts'),
    import('../../stageScope'),
    import('../../windowRole'),
  ]);
  return { reg, pm, init, shorts, stage, role };
}

type ExpectedCommand = import('../../commandRegistry').ResolvedPaletteCommand;

/**
 * Rebuilds the exact `PaletteContext` the component builds (CommandPalette.tsx:125-144)
 * from the LIVE store state, then resolves the same command list. Any drift
 * between this and the component's own memo fails the row-order assertions.
 */
async function expectedCommands(a: App): Promise<ExpectedCommand[]> {
  const { reg, stage, role } = await libs();
  const app = a.appStore.useAppStore.getState();
  const diff = a.diffStore.useDiffStore.getState();
  const activeDiffTab = diff.tabs.find((tab) => tab.id === diff.activeTabId) ?? null;
  const ctx: import('../../commandRegistry').PaletteContext = {
    hasRepo: Boolean(app.activeRepoId),
    hasActiveDiff: Boolean(diff.activeTabId),
    showIgnored: app.showIgnored,
    threeWayStagable: activeDiffTab ? stage.tabScope(activeDiffTab).threeWayStagable : false,
    hunkWritable: activeDiffTab ? stage.tabScope(activeDiffTab).hunkWritable : false,
    hunkDirection: activeDiffTab ? stage.tabScope(activeDiffTab).direction : null,
    detached: role.isDetachedWindow(),
  };
  return reg.resolvePaletteCommands(ctx, (key: string) => String(a.i18n.i18n.t(key)));
}

/** The rows memo's queried branch (CommandPalette.tsx:316-326), recomputed. */
async function expectedFiltered(a: App, query: string) {
  const { pm, init } = await libs();
  const needle = query.trim().toLowerCase();
  const hits: { command: ExpectedCommand; rank: number; ranges: readonly { start: number; end: number }[] }[] = [];
  for (const command of await expectedCommands(a)) {
    const match = pm.matches(needle, command.label, init.cachedInitials(command.label), command.id);
    if (!match) continue;
    hits.push({ command, rank: match.rank, ranges: match.fromLabel ? match.ranges : [] });
  }
  hits.sort((x, y) => x.rank - y.rank);
  return hits;
}

interface Harness {
  a: App;
  mounted: fx.Mounted;
  q(sel: string): Element | null;
  rows(): HTMLElement[];
  rowLabel(row: Element): string;
  marks(row: Element): string[];
  input(): HTMLInputElement;
  typeQuery(value: string): Promise<void>;
  press(key: string): Promise<void>;
  clickRow(row: HTMLElement): Promise<void>;
  closedCount(): number;
  setVisible(open: boolean): Promise<void>;
}

/**
 * App-equivalent owner of `open` (CommandPalette is stateless about its own
 * visibility) so close/reopen follows the real prop contract.
 */
async function mountPalette(): Promise<Harness> {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  // The stores are module singletons: scrub what sibling tests recorded.
  a.paletteRecentStore.usePaletteRecentStore.setState({ entries: [] });
  a.uiStore.useUiStore.setState({ dialog: null });
  let closed = 0;
  const ctl: Ctl = { setOpen: () => { /* replaced on first render */ } };
  const HarnessComponent = () => {
    const [open, setOpen] = React.useState(true);
    ctl.setOpen = setOpen;
    return (
      <a.commandPalette.CommandPalette
        open={open}
        onClose={() => { closed += 1; setOpen(false); }}
        onRequestOpen={() => setOpen(true)}
      />
    );
  };
  const mounted = await fx.mountUi(<HarnessComponent />);
  const q = (sel: string) => fx.nativeDocument.querySelector(sel);
  const rows = () => Array.from(fx.nativeDocument.querySelectorAll('.ag-palette-item')) as HTMLElement[];
  const input = () => q('.ag-palette-modal input') as HTMLInputElement;
  const typeQuery = async (value: string) => {
    // react-dom was hoisted-imported by the fixture before jsdom existed, so its
    // ChangeEventPlugin permanently takes the legacy value-diff path: onChange
    // only fires from the keydown/keyup pass, hence the trailing spare keydown
    // (act-wrapped: it dispatches React's update synchronously).
    // The focus is act-wrapped because rc-input's focus handler sets state.
    const el = input();
    act(() => { el.focus(); });
    fx.typeInto(el, value);
    act(() => { fx.fireKeyDown(el, { key: 'x' }); });
    await fx.flush();
  };
  const press = async (key: string) => {
    const el = input();
    act(() => { el.focus(); });
    await fx.flush();
    act(() => { fx.fireKeyDown(el, { key }); });
    await fx.flush();
  };
  const clickRow = async (row: HTMLElement) => {
    act(() => { fx.fireClick(row); });
    await fx.flush();
  };
  return {
    a,
    mounted,
    q,
    rows,
    rowLabel: (row) => row.querySelector('.ag-palette-label > span')?.textContent ?? '',
    marks: (row) => Array.from(row.querySelectorAll('mark.ag-palette-hit')).map((m) => m.textContent ?? ''),
    input,
    typeQuery,
    press,
    clickRow,
    closedCount: () => closed,
    setVisible: async (open: boolean) => {
      act(() => { ctl.setOpen(open); });
      await fx.flush();
    },
  };
}

const catalog = (a: App) => a.locales.palette.palette_en;

test('opening renders the input with the palette placeholder and the full registry in order', async () => {
  const h = await mountPalette();
  try {
    const pal = catalog(h.a);
    assert.ok(h.q('[role="dialog"]'), 'antd Modal must expose role=dialog');
    assert.equal(h.input().getAttribute('placeholder'), pal.placeholder);
    // The input has no aria-label: the placeholder is the only name source, and
    // pinning its absence keeps a future accessible-name change honest.
    assert.equal(h.input().getAttribute('aria-label'), null);

    const expected = await expectedCommands(h.a);
    const rows = h.rows();
    assert.equal(rows.length, expected.length, 'empty query lists every registry command');
    assert.deepEqual(rows.map(h.rowLabel), expected.map((c) => c.label), 'registry order for empty query');

    // Shortcuts come from the binding table (lib/shortcuts), per row.
    const { shorts } = await libs();
    rows.forEach((row, index) => {
      const kbd = row.querySelector('kbd')?.textContent ?? null;
      assert.equal(kbd, shorts.shortcutForCommand(expected[index].id) ?? null, `shortcut row ${index}`);
    });

    const actives = rows.filter((row) => /is-active/.test(row.className));
    assert.equal(actives.length, 1, 'exactly one active row');
    assert.equal(actives[0].getAttribute('data-index'), '0');
    assert.equal(h.q('.ag-palette-footer')?.textContent, pal.title, 'no recents -> title footer');
    assert.equal(fx.nativeDocument.querySelectorAll('.ag-palette-pinned').length, 0);
  } finally {
    h.mounted.unmount();
  }
});

test('typing filters to the recomputed match set, marks label spans, and empty query restores', async () => {
  const h = await mountPalette();
  try {
    await h.typeQuery('the');
    const expected = await expectedFiltered(h.a, 'the');
    const rows = h.rows();
    assert.equal(rows.length, expected.length, 'row count equals recomputed hits');
    assert.deepEqual(rows.map(h.rowLabel), expected.map((hit) => hit.command.label), 'rank order preserved');
    rows.forEach((row, index) => {
      const hit = expected[index];
      const expectedMarks = hit.ranges.map((r) => hit.command.label.slice(r.start, r.end));
      assert.deepEqual(h.marks(row), expectedMarks, `marks for ${hit.command.id}`);
    });

    await h.typeQuery('settings');
    assert.equal(h.rows().length, 1, 'settings matches exactly one command');
    const one = h.rows()[0];
    assert.equal(h.rowLabel(one), catalog(h.a).settings);
    assert.deepEqual(h.marks(one), ['Settings'], 'contiguous label hit is highlighted');

    await h.typeQuery('zzqqxx');
    assert.equal(h.rows().length, 0);
    assert.equal(h.q('.ag-palette-empty')?.textContent, catalog(h.a).noResults);

    await h.typeQuery('');
    assert.equal(h.rows().length, (await expectedCommands(h.a)).length, 'clearing restores the registry');
    assert.equal(fx.nativeDocument.querySelectorAll('mark.ag-palette-hit').length, 0);
  } finally {
    h.mounted.unmount();
  }
});

test('ArrowDown moves the active row; Enter runs it and closes the palette', async () => {
  const h = await mountPalette();
  const seen: Event[] = [];
  const listener = (event: Event) => { seen.push(event); };
  fx.nativeWindow.addEventListener('ag:open-repo', listener);
  try {
    // Active row 0 is the registry's first command, `open`, whose executor is a
    // bare window CustomEvent (CommandPalette.tsx:147).
    await h.press('ArrowDown');
    assert.equal(h.rows().findIndex((row) => /is-active/.test(row.className)), 1, 'ArrowDown advances active');
    await h.press('ArrowUp');
    assert.equal(h.rows().findIndex((row) => /is-active/.test(row.className)), 0);

    const before = h.closedCount();
    await h.press('Enter');
    assert.deepEqual(seen.map((event) => event.type), ['ag:open-repo'], 'executor dispatched the shell event');
    // The realm pin: the component ran `new CustomEvent(...)` against the jsdom
    // class (the only class jsdom dispatches), not the Node global it would be
    // without the pin above.
    assert.equal(seen[0] instanceof fx.nativeWindow.CustomEvent, true, 'event is a jsdom-realm CustomEvent');
    assert.equal(seen[0] instanceof nodeRealmCustomEvent, false);
    assert.equal(h.closedCount(), before + 1, 'runCommand calls onClose exactly once');
    assert.deepEqual(
      h.a.paletteRecentStore.usePaletteRecentStore.getState().entries.map((entry) => entry.id),
      ['open'],
      'execution records the command as recent',
    );
    assert.match(h.q('.ant-modal')!.className, /ant-zoom-leave/, 'modal enters its leave motion on close');
  } finally {
    fx.nativeWindow.removeEventListener('ag:open-repo', listener);
    h.mounted.unmount();
  }
});

test('clicking a row performs its real action through the store seam and closes', async () => {
  const h = await mountPalette();
  try {
    const settingsLabel = catalog(h.a).settings;
    const row = h.rows().find((r) => h.rowLabel(r) === settingsLabel);
    assert.ok(row, 'settings command rendered');
    const before = h.closedCount();
    await h.clickRow(row!);
    assert.deepEqual(h.a.uiStore.useUiStore.getState().dialog, { kind: 'settings' }, 'openDialog seam reached');
    assert.equal(h.closedCount(), before + 1, 'palette closed via onClose prop');
    assert.deepEqual(
      h.a.paletteRecentStore.usePaletteRecentStore.getState().entries.map((entry) => entry.id),
      ['settings'],
    );
    assert.equal(fx.getInvocations().length, 0, 'the settings command touches no IPC seam');
    // rc-motion leave state, not DOM removal (see file header).
    assert.match(h.q('.ant-modal')!.className, /ant-zoom-leave/);
  } finally {
    h.mounted.unmount();
  }
});

test('a guarded row is aria-disabled, names its reason, and click dispatches nothing', async () => {
  const h = await mountPalette();
  try {
    const expected = (await expectedCommands(h.a)).find((command) => command.id === 'toggle-blame');
    assert.ok(expected, 'toggle-blame is in the registry');
    // No diff tab is seeded, so needsDiff guards it with palette.noDiff.
    assert.equal(expected!.reason, catalog(h.a).noDiff, 'guard reason recomputed from catalog');
    const row = h.rows().find((r) => h.rowLabel(r).startsWith(expected!.label));
    assert.ok(row, 'guarded row still renders in the list');
    assert.equal(row!.getAttribute('aria-disabled'), 'true');
    assert.equal(row!.getAttribute('title'), catalog(h.a).noDiff);
    assert.match(row!.className, /is-disabled/);

    const before = h.closedCount();
    await h.clickRow(row!);
    await h.clickRow(row!);
    assert.equal(h.closedCount(), before, 'guarded click must not close the palette');
    assert.deepEqual(h.a.paletteRecentStore.usePaletteRecentStore.getState().entries, [], 'nothing recorded as recent');
    assert.equal(h.a.uiStore.useUiStore.getState().dialog, null);
    assert.equal(fx.getInvocations().length, 0, 'guarded click never reaches the IPC seam');
  } finally {
    h.mounted.unmount();
  }
});

test('recents pin to the top in recency order while the query is empty', async () => {
  const h = await mountPalette();
  try {
    const record = h.a.paletteRecentStore.usePaletteRecentStore.getState().record;
    act(() => { record('open'); record('refresh'); });
    await h.setVisible(false);
    await h.setVisible(true);

    const pal = catalog(h.a);
    const labels = h.rows().map(h.rowLabel);
    assert.deepEqual(labels.slice(0, 2), [pal.refresh, pal.openRepo], 'most recent first');
    assert.deepEqual(labels.slice(2), (await expectedCommands(h.a)).filter((c) => c.id !== 'refresh' && c.id !== 'open').map((c) => c.label),
      'unpinned commands keep registry order');
    const badges: Element[] = Array.from(fx.nativeDocument.querySelectorAll('.ag-palette-pinned'));
    assert.equal(badges.length, 2, 'one badge per pinned row');
    assert.deepEqual(badges.map((b) => b.textContent), [pal.recentBadge, pal.recentBadge]);
    assert.equal(h.q('.ag-palette-footer')?.textContent, pal.recentHint, 'pinned rows swap the footer to the hint');

    // Pinning is empty-query-only: with a query the ranking answers the search.
    await h.typeQuery('the');
    assert.equal(fx.nativeDocument.querySelectorAll('.ag-palette-pinned').length, 0, 'no pins while searching');
  } finally {
    h.mounted.unmount();
  }
});

test('Enter on a pinned refresh row invokes repo_refresh for the seeded repo through the IPC seam', async () => {
  const h = await mountPalette();
  try {
    const record = h.a.paletteRecentStore.usePaletteRecentStore.getState().record;
    act(() => { record('refresh'); });
    await h.setVisible(false);
    await h.setVisible(true);
    assert.equal(h.input().value, '', 'reopening resets the query (open-flip effect)');
    assert.equal(h.rowLabel(h.rows()[0]), catalog(h.a).refresh, 'refresh pinned to row 0');

    fx.resetInvocations();
    await h.press('Enter');
    const invocation = fx.lastInvocation('repo_refresh');
    assert.ok(invocation, 'refreshActive reached the fake Tauri bridge');
    assert.equal((invocation!.args as { repoId: string }).repoId, fx.TEST_REPO_ID);
    assert.match(String((invocation!.args as { requestId: string }).requestId), /^main-\d+$/);
  } finally {
    h.mounted.unmount();
  }
});

test('recents persist as id<TAB>at lines, move-to-front dedupe, and honour MAX_RECENT', async () => {
  // Store-level contract; no mount needed — persistence is the store's half of
  // the pinning behaviour the DOM tests above pin.
  await fx.seedState();
  const a = await fx.app();
  const storageKey = 'ai-git.paletteRecent';
  const store = a.paletteRecentStore.usePaletteRecentStore;
  store.getState().clear();
  assert.equal(fx.nativeWindow.localStorage.getItem(storageKey), '', 'clear() empties the payload');

  store.getState().record('alpha');
  store.getState().record('beta');
  store.getState().record('alpha');
  assert.deepEqual(store.getState().entries.map((entry) => entry.id), ['alpha', 'beta'], 're-record moves to front');
  const raw = fx.nativeWindow.localStorage.getItem(storageKey) ?? '';
  const lines = raw.split('\n');
  assert.equal(lines.length, 2);
  const [headId, headAt] = lines[0].split('\t');
  assert.equal(headId, 'alpha');
  assert.ok(Number.isFinite(Number(headAt)), 'at field parses as a timestamp');

  const bound = a.paletteRecentStore.MAX_RECENT;
  for (let index = 0; index < bound + 3; index += 1) store.getState().record(`cmd-${index}`);
  const entries = store.getState().entries;
  assert.equal(entries.length, bound, `bounded at the store's own MAX_RECENT (${bound})`);
  assert.equal(entries[0].id, `cmd-${bound + 2}`, 'newest first after overflow');
  assert.equal((fx.nativeWindow.localStorage.getItem(storageKey) ?? '').split('\n').length, bound);
});
