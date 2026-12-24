/**
 * DOM behaviour suite: the hunk-jump flow (DESIGN.md 4.10 「diff 跳转」) on DiffArea.tsx.
 *
 * The diffNav/diffBaseline unit suites pin their libs in isolation; nothing yet
 * pinned the rendered flow end to end. This suite closes that loop: a seeded
 * multi-hunk `repo_diff` reply really renders one header per hunk, the toolbar's
 * prev/next IconButtons really enable exactly when the aligned diff has hunks,
 * and each press really moves the `is-active-hunk` marker — including the two
 * deliberate wraparounds (prev before the first hunk lands on the LAST one,
 * next past the last returns to the first) and the direction reversal
 * next→next→prev that lands on the middle hunk.
 *
 * jsdom has no layout, so the scrollIntoView goToHunk schedules is not asserted
 * (the harness stubs it as an environmental gap); the suite asserts the
 * observable state the jump exists to drive — which hunk carries the active
 * marker — exactly as the product promises it, never which pixel is centred.
 *
 * Locating the buttons: IconButton renders a native <button> (no [role]
 * attribute), so the fixture's queryAll(role, {name}) cannot see it; the suite
 * queries the aria-label attribute IconButton really sets
 * (`aria-label={ariaLabel ?? title}`, Ui.tsx) with the strings taken from the
 * diff locale module, never hard-coded prose. No data-testid was added.
 *
 * Every expected index is recomputed: the fixture builds a FileDiffDto, the
 * suite runs the SAME alignDiff the component runs (lib/diffLayout.ts) over it,
 * and assertions address hunks by the hunk's own seeded range text — never by a
 * hard-coded hunk count or row index.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import * as fx from '../../../__tests__/domFixture';
import type { FileDiffDto } from '../../../api/types';

/** The tab under test: a worktree path that seedState really lists as changed. */
const DIFF_PATH = 'a.txt';
/** Larger than 2 so wraparound and the middle-of-sequence landing are distinct states. */
const SEEDED_HUNK_COUNT = 3;

type DiffAreaModule = typeof import('../../../components/diff/DiffArea');
type LayoutModule = typeof import('../../diffLayout');
type NavModule = typeof import('../../diffNav');
type BandModule = typeof import('../../diffBand');
type DiffLocale = typeof import('../../../i18n/locales/diff');

/**
 * App modules pulled in dynamically (import-order hazard: domFixture must install
 * jsdom before any app module's scope runs — same contract commandPaletteDom follows).
 */
async function deps(): Promise<{
  diffArea: DiffAreaModule;
  layout: LayoutModule;
  nav: NavModule;
  band: BandModule;
  locale: DiffLocale;
}> {
  const [diffArea, layout, nav, band, locale] = await Promise.all([
    import('../../../components/diff/DiffArea'),
    import('../../diffLayout'),
    import('../../diffNav'),
    import('../../diffBand'),
    import('../../../i18n/locales/diff'),
  ]);
  return { diffArea, layout, nav, band, locale };
}

/**
 * A text diff of `hunkCount` hunks; each hunk is context/removed/added/context,
 * i.e. exactly one change block, and hunks sit at strictly increasing line
 * ranges so every hunk's `@@` header text is unique. The numbers are the
 * fixture's choice (it is the fixture, not an expectation); everything the
 * tests assert is recomputed from the returned DTO through alignDiff.
 */
function seededDiff(hunkCount: number): FileDiffDto {
  const hunks = Array.from({ length: hunkCount }, (_, index) => {
    const leftStart = 2 + index * 10;
    const rightStart = 2 + index * 10 + 1;
    return {
      leftStart,
      leftCount: 3,
      rightStart,
      rightCount: 3,
      lines: [
        { status: 'context' as const, text: `ctx-before-${index}`, leftLine: leftStart, rightLine: rightStart },
        { status: 'removed' as const, text: `old-${index}`, leftLine: leftStart + 1 },
        { status: 'added' as const, text: `new-${index}`, rightLine: rightStart + 1 },
        { status: 'context' as const, text: `ctx-after-${index}`, leftLine: leftStart + 2, rightLine: rightStart + 2 },
      ],
    };
  });
  return { status: 'text', hunks, changeCount: hunkCount };
}

interface Harness {
  a: fx.AppModules;
  diff: FileDiffDto;
  expected: ReturnType<LayoutModule['alignDiff']>;
  mounted: fx.Mounted;
  prevButton(): HTMLButtonElement;
  nextButton(): HTMLButtonElement;
  headers(): HTMLElement[];
  activeHeaderIndex(): number;
  headerRange(header: Element): string;
}

/**
 * Seeds state, opens the worktree tab, serves `dto` from the repo_diff seam and
 * mounts the real DiffArea. `unified` switches the settings block the component
 * reads (the toolbar's own view-mode menu drives the same value; setting the
 * store is what seedState itself does — the store, not the dialog, is the
 * component's input).
 */
async function mountDiff(dto: FileDiffDto, options?: { unified?: boolean; softWrap?: boolean }): Promise<Harness> {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  const dep = await deps();
  if (options?.unified) {
    a.settingsStore.useSettingsStore.setState((state) => ({
      settings: { ...state.settings, diff: { ...state.settings.diff, viewMode: 'unified' as const } },
    }));
  }
  // Q4 起 softWrap 默认开启，side-by-side 走共享换行网格；管三条只测
  // nowrap 分栏（.ag-sbs-pane*）的用例显式关掉 wrap，让它们仍覆盖分栏路径。
  const softWrap = options?.softWrap;
  if (softWrap !== undefined) {
    a.settingsStore.useSettingsStore.setState((state) => ({
      settings: { ...state.settings, diff: { ...state.settings.diff, softWrap } },
    }));
  }
  // snapshot.head arrives as the engine's own shape (a hex string, see
  // domFixture.seedState); DiffArea's header row prints it through shortHash().
  // The stores are module singletons: scrub sibling tests' diff state so the
  // toolbar's back/forward trail and tab strip cannot leak into this mount.
  a.diffStore.useDiffStore.setState({ tabs: [], activeTabId: null, excluded: {}, nav: dep.nav.emptyNav() });
  fx.setReplyOverride('repo_diff', () => dto);
  a.diffStore.useDiffStore.getState().openWorktreeDiff(fx.TEST_REPO_ID, DIFF_PATH);
  const DiffArea = dep.diffArea.DiffArea;
  const mounted = await fx.mountUi(<DiffArea />);
  await fx.flush();

  const find = (label: string): HTMLButtonElement => {
    const found = mounted.container.querySelectorAll(`button[aria-label="${label}"]`);
    assert.equal(found.length, 1, `expected exactly one button named ${JSON.stringify(label)}`);
    return found[0] as HTMLButtonElement;
  };
  const headers = () => Array.from(mounted.container.querySelectorAll('.ag-unified-header')) as HTMLElement[];
  return {
    a,
    diff: dto,
    expected: dep.layout.alignDiff(dto),
    mounted,
    prevButton: () => find(dep.locale.diff_en.prevHunk),
    nextButton: () => find(dep.locale.diff_en.nextHunk),
    headers,
    activeHeaderIndex() {
      const active = headers().filter((header) => /is-active-hunk/.test(header.className));
      assert.equal(active.length, 1, 'exactly one hunk header carries the active marker');
      return headers().indexOf(active[0]);
    },
    headerRange: (header) => header.querySelector('.ag-unified-header-range')?.textContent ?? '',
  };
}

/** The hunk header exactly as UnifiedView prints it, recomputed from the DTO's hunk. */
function hunkRangeText(a: fx.AppModules, hunk: FileDiffDto['hunks'][number]): string {
  return String(a.i18n.i18n.t('diff.hunkHeader', {
    leftStart: hunk.leftStart,
    leftCount: hunk.leftCount,
    rightStart: hunk.rightStart,
    rightCount: hunk.rightCount,
  }));
}

/**
 * Pins WHICH hunk is active twice over: position among the rendered headers AND
 * the seeded range text of the expected hunk, so a reorder of the rendered hunks
 * cannot masquerade as a correct jump.
 */
function assertActiveHunk(h: Harness, hunkIndex: number): void {
  assert.equal(h.activeHeaderIndex(), hunkIndex, `active marker on hunk ${hunkIndex}`);
  const headers = h.headers();
  assert.equal(
    h.headerRange(headers[hunkIndex]),
    hunkRangeText(h.a, h.diff.hunks[hunkIndex]),
    'the active header names the expected hunk by its seeded range',
  );
}

test('a seeded multi-hunk diff renders every hunk and enables the prev/next jump buttons', async () => {
  const dto = seededDiff(SEEDED_HUNK_COUNT);
  const h = await mountDiff(dto, { unified: true });
  try {
    // The diff really arrived through the seam, as a worktree read of the seeded repo.
    const invocation = fx.lastInvocation('repo_diff');
    assert.ok(invocation, 'DiffArea must load its diff via repo_diff');
    assert.equal(invocation.args.repoId, fx.TEST_REPO_ID);
    assert.equal(invocation.args.path, DIFF_PATH);
    assert.deepEqual(invocation.args.base, { type: 'head' }, 'a fresh worktree tab reads at the default baseline');

    const headers = h.headers();
    assert.equal(headers.length, h.expected.hunks.length, 'one header per aligned hunk');
    headers.forEach((header, index) => {
      assert.equal(h.headerRange(header), hunkRangeText(h.a, dto.hunks[index]), `header ${index} names its seeded range`);
    });
    assert.equal(headers.filter((header) => /is-active-hunk/.test(header.className)).length, 0,
      'nothing is active before the first jump');
    assert.equal(h.prevButton().disabled, false, 'prev enabled with hunks present');
    assert.equal(h.nextButton().disabled, false, 'next enabled with hunks present');
  } finally {
    h.mounted.unmount();
  }
});

test('a zero-hunk diff disables both jump buttons and says so instead of rendering rows', async () => {
  const h = await mountDiff(seededDiff(0), { unified: true });
  try {
    assert.equal(h.prevButton().disabled, true, 'prev disabled without hunks');
    assert.equal(h.nextButton().disabled, true, 'next disabled without hunks');
    assert.equal(h.headers().length, 0, 'no hunk headers render for an empty diff');
    const emptyTitle = h.mounted.container.querySelector('.ag-empty-title')?.textContent;
    const dep = await deps();
    assert.equal(emptyTitle, dep.locale.diff_en.noHunks, 'the empty pane names the no-changes state');
    // A press while disabled must still move nothing (the button is inert).
    await fx.click(h.nextButton());
    assert.equal(h.headers().filter((header) => /is-active-hunk/.test(header.className)).length, 0);
  } finally {
    h.mounted.unmount();
  }
});

test('next advances the active hunk and prev before the first wraps to the last', async () => {
  const h = await mountDiff(seededDiff(SEEDED_HUNK_COUNT), { unified: true });
  try {
    const last = h.expected.hunks.length - 1;
    const next = h.nextButton();
    const prev = h.prevButton();

    // First press from the untouched state (-1) lands on the FIRST hunk.
    await fx.click(next);
    assertActiveHunk(h, 0);
    await fx.click(next);
    assertActiveHunk(h, 1);
    await fx.click(prev);
    assertActiveHunk(h, 0);
    // The deliberate wrap: prev while the first hunk is active lands on the LAST.
    await fx.click(prev);
    assertActiveHunk(h, last);

    // The jump is a viewer move: it re-aims the pane, it never re-reads the file.
    assert.equal(fx.invocationsFor('repo_diff').length, 1, 'hunk jumps must not refetch the diff');
  } finally {
    h.mounted.unmount();
  }
});

test('next past the last hunk returns to the first', async () => {
  const h = await mountDiff(seededDiff(SEEDED_HUNK_COUNT), { unified: true });
  try {
    const count = h.expected.hunks.length;
    const next = h.nextButton();
    for (let step = 0; step < count; step += 1) {
      await fx.click(next);
      assertActiveHunk(h, step);
    }
    await fx.click(next);
    assertActiveHunk(h, 0);
  } finally {
    h.mounted.unmount();
  }
});

test('two nexts land on the middle hunk and prev retreats exactly one (off-by-one guard)', async () => {
  const h = await mountDiff(seededDiff(SEEDED_HUNK_COUNT), { unified: true });
  try {
    const next = h.nextButton();
    await fx.click(next);
    await fx.click(next);
    // Mid-sequence the marker sits on the MIDDLE hunk of the seeded three — the
    // position two advances must reach.
    assertActiveHunk(h, 1);
    await fx.click(h.prevButton());
    // Prev retreats EXACTLY one: not staying on the middle (a prev that moves
    // nothing) and not on the last (a prev that re-counts from the pre-advance
    // position 0 and takes its wrap-to-last branch).
    assertActiveHunk(h, 0);
  } finally {
    h.mounted.unmount();
  }
});

test('the side-by-side view marks the active hunk with its full aligned row band', async () => {
  // Default settings are side-by-side; this pins the same jump in the view the
  // product shows out of the box, where the marker rides on rows, not headers.
  const dto = seededDiff(SEEDED_HUNK_COUNT);
  const h = await mountDiff(dto, { softWrap: false });
  try {
    // Split mode (DESIGN.md 2.3) renders one row per strip in THREE strips —
    // left pane, band, right pane — so "one row per aligned row" is scoped to a
    // single strip. The strips agreeing index-for-index is exactly what lets
    // lib/diffSync.ts mirror scrollTop as plain identity, so that equality is
    // asserted too rather than assumed.
    const stripRows = (selector: string): number[] =>
      Array.from(h.mounted.container.querySelectorAll(`${selector} [data-diff-row]`))
        .map((row) => Number(row.getAttribute('data-diff-row')));
    const leftRows = stripRows('.ag-sbs-pane-left');
    const expectedIndexes = h.expected.rows.map((_, index) => index);
    assert.deepEqual(leftRows, expectedIndexes, 'one row per aligned row');
    assert.deepEqual(stripRows('.ag-sbs-band'), leftRows, 'the band strip holds the same rows');
    assert.deepEqual(stripRows('.ag-sbs-pane-right'), leftRows, 'the right pane holds the same rows');

    const pane = h.mounted.container.querySelector('.ag-sbs-pane-left') as HTMLElement;
    const activeRows = () => Array.from(pane.querySelectorAll('[data-diff-row]'))
      .filter((row) => /is-active-hunk/.test(row.className))
      .map((row) => Number(row.getAttribute('data-diff-row')));
    assert.deepEqual(activeRows(), [], 'no row is active before the first jump');

    await fx.click(h.nextButton());
    const hunk = h.expected.hunks[0];
    const band: number[] = [];
    for (let row = hunk.firstRow; row < hunk.firstRow + hunk.rowCount; row += 1) band.push(row);
    assert.deepEqual(activeRows(), band, 'the marker covers exactly hunk 0 of the seeded DTO');

    await fx.click(h.nextButton());
    const second = h.expected.hunks[1];
    const secondBand: number[] = [];
    for (let row = second.firstRow; row < second.firstRow + second.rowCount; row += 1) secondBand.push(row);
    assert.deepEqual(activeRows(), secondBand, 'advancing swaps the whole band to the next hunk');
  } finally {
    h.mounted.unmount();
  }
});

test('the left gutter carries one adopt arrow per change block, the empty-sided ones included', async () => {
  // IDEA's mid-band affordance (DESIGN.md 2.3, D164 ③ → superseded by D183).
  // The arrow used to be restricted to blocks whose first row carried BOTH sides
  // ("an empty side has no target"). That reading was wrong: adopting an empty
  // left is exactly what DELETES the added lines, and adopting a left that holds
  // the deleted lines is what RESTORES them — the absence is the target. So the
  // pin renders all three kinds at once and checks the count, the row and the
  // sentence, because those are where the kinds differ — never whether there is
  // an arrow at all.
  const dto: FileDiffDto = {
    status: 'text',
    changeCount: 3,
    hunks: [
      {
        leftStart: 2,
        leftCount: 3,
        rightStart: 2,
        rightCount: 3,
        lines: [
          { status: 'context' as const, text: 'ctx-before', leftLine: 2, rightLine: 2 },
          { status: 'removed' as const, text: 'old', leftLine: 3 },
          { status: 'added' as const, text: 'new', rightLine: 3 },
          { status: 'context' as const, text: 'ctx-after', leftLine: 4, rightLine: 4 },
        ],
      },
      {
        leftStart: 20,
        leftCount: 1,
        rightStart: 20,
        rightCount: 2,
        lines: [
          { status: 'context' as const, text: 'ctx-add-before', leftLine: 20, rightLine: 20 },
          { status: 'added' as const, text: 'pure-add', rightLine: 21 },
        ],
      },
      {
        leftStart: 40,
        leftCount: 2,
        rightStart: 40,
        rightCount: 1,
        lines: [
          { status: 'removed' as const, text: 'pure-del', leftLine: 40 },
          { status: 'context' as const, text: 'ctx-del-after', leftLine: 41, rightLine: 41 },
        ],
      },
    ],
  };
  const h = await mountDiff(dto, { softWrap: false });
  try {
    const dep = await deps();
    // Recomputed, never restated: the same model the component renders from,
    // run over the same alignDiff output the component consumes.
    const expected = [...dep.band.bandBlocks(h.expected).values()].sort((a, b) => a.firstRow - b.firstRow);
    assert.deepEqual(
      expected.map((block) => block.kind),
      ['mod', 'add', 'del'],
      'the seeded diff has to carry one block of each kind, or the pin proves nothing about the empty sides',
    );

    const arrows = () =>
      Array.from(h.mounted.container.querySelectorAll('.ag-gutter-left button.ag-gutter-adopt'));
    const arrowRows = () =>
      arrows().map((button) => Number(button.closest('[data-diff-row]')?.getAttribute('data-diff-row')));
    assert.deepEqual(
      arrowRows(),
      expected.map((block) => block.firstRow),
      'one arrow per change block, before the left line number — includes the pure add and the pure delete',
    );
    assert.equal(
      h.mounted.container.querySelectorAll('.ag-gutter-right button.ag-gutter-adopt').length,
      0,
      'the arrow belongs to the side it acts on; it never drifts into the right gutter',
    );

    // The honest copy is the button's accessible name, and it differs by block
    // kind: "use the left here" means three different things depending on which
    // side is empty. A worktree tab says the worktree sentences (a staged tab
    // would say the unstage ones).
    const name = (button: Element) => button.getAttribute('aria-label');
    assert.deepEqual(
      arrows().map(name),
      expected.map((block) =>
        block.kind === 'add'
          ? dep.locale.diff_en.adoptAddWorktree
          : block.kind === 'del'
            ? dep.locale.diff_en.adoptDelWorktree
            : dep.locale.diff_en.adoptLeftWorktree,
      ),
      'each arrow names the effect its own block kind has',
    );
    for (const button of arrows()) {
      assert.equal(
        (button as HTMLButtonElement).disabled,
        false,
        'an unwritable scope has no arrow at all, so a rendered arrow is live',
      );
      // D184: the two controls sit in their OWN gutters, not together in the
      // seam. Resolve the aligned row index once, then find the checkbox on the
      // right side of that same row.
      const rowIndex = Number(button.closest('[data-diff-row]')?.getAttribute('data-diff-row'));
      const rightRow = h.mounted.container.querySelector(
        `.ag-sbs-pane-right [data-diff-row="${rowIndex}"] .ag-gutter-right, .ag-sbs-row[data-diff-row="${rowIndex}"] .ag-gutter-right`,
      );
      const check = h.mounted.container.querySelector(
        `.ag-sbs-pane-right [data-diff-row="${rowIndex}"] .ag-hunk-check, .ag-sbs-row[data-diff-row="${rowIndex}"] .ag-hunk-check`,
      );
      assert.ok(rightRow, 'the aligned row has a right gutter');
      assert.ok(check, 'the block keeps its include checkbox in the RIGHT gutter of the same row');
      const band = Array.from(h.mounted.container.querySelectorAll('.ag-band')).find(
        (node) => Number(node.getAttribute('data-diff-row')) === rowIndex,
      );
      assert.ok(
        band?.classList.contains('is-block-start'),
        'the arrow rides the row the band marks as its block\'s start (the bracket cap reads from it)',
      );
    }
  } finally {
    h.mounted.unmount();
  }
});

test('the split side-by-side view gives each code pane its own scroll panel', async () => {
  // The point of the split (DESIGN.md 2.3): the two file columns are separate
  // scroll panels, so each shows its OWN bottom scrollbar sized by its own
  // content. Pinned here as the DOM/contract facts that make that true — the
  // left pane is the element DiffArea memoizes (`scrollRef`), the outer view is
  // not a scroll box, and the spine is not duplicated: exactly one left pane.
  const dto = seededDiff(SEEDED_HUNK_COUNT);
  const h = await mountDiff(dto, { softWrap: false });
  try {
    const panes = h.mounted.container.querySelectorAll('.ag-sbs-pane');
    assert.equal(panes.length, 2, 'exactly two code panes');
    const left = h.mounted.container.querySelector('.ag-sbs-pane-left');
    const right = h.mounted.container.querySelector('.ag-sbs-pane-right');
    assert.ok(left && right, 'one left pane and one right pane');
    const view = h.mounted.container.querySelector('.ag-sbs') as HTMLElement;
    const body = h.mounted.container.querySelector('.ag-sbs-body');
    assert.ok(body, 'the three scroll strips need one body under the fixed gutter head');
    assert.equal(view?.firstElementChild?.className.includes('ag-diff-gutter-head'), true,
      'the gutter head precedes the scroll strips');
    assert.equal(left?.previousElementSibling, null, 'the left pane is the first strip of the body');
    assert.equal(right?.previousElementSibling?.className.includes('ag-sbs-band'), true,
      'the band strip sits between the two panes');
    assert.equal(view?.querySelector('.ag-sbs-row'), null,
      'split mode does not also render the shared wrap grid');
  } finally {
    h.mounted.unmount();
  }
});

test('the gutter head names the EOL we actually read and its master box drives include state', async () => {
  // The reference's header is not decoration: the separator is a fact read from
  // the worktree file, and the "current version" box is the include-all master.
  // Keeping both on the same facts as the row checkboxes prevents a second
  // selection state from disagreeing with what the commit would take.
  const h = await mountDiff(seededDiff(2));
  const dep = await deps();
  try {
    const head = h.mounted.container.querySelector('.ag-diff-gutter-head');
    assert.ok(head, 'the diff rows have no gutter head');
    const leftEol = head.querySelector('.ag-diff-gutter-head-eol-left');
    const rightEol = head.querySelector('.ag-diff-gutter-head-eol-right');
    assert.ok(leftEol && rightEol, 'the head must print one line-ending badge per column');
    assert.equal(leftEol.textContent?.trim(), dep.locale.diff_en.eolUnknown);
    assert.equal(rightEol.textContent?.trim(), dep.locale.diff_en.eolUnknown);
    const version = head.querySelector('.ag-diff-gutter-head-version');
    assert.ok(version?.textContent?.includes(dep.locale.diff_en.contextRight),
      'the master box does not name the current version');
    const box = version?.querySelector('input[type="checkbox"]') as HTMLInputElement | null;
    assert.ok(box, 'the master include checkbox is missing');
    assert.equal(box.checked, true, 'a fresh diff includes every change');

    await fx.click(box);
    const store = h.a.diffStore.useDiffStore.getState();
    assert.deepEqual(store.excluded[store.activeTabId ?? '']?.sort(), [0, 1],
      'unchecking the master box did not exclude every change block');
    await fx.click(box);
    const after = h.a.diffStore.useDiffStore.getState();
    assert.deepEqual(after.excluded[after.activeTabId ?? ''] ?? [], [],
      'rechecking the master box did not restore every change block');
  } finally {
    h.mounted.unmount();
  }
});

test('the two head badges name each side independently, including a CRLF/LF split', async () => {
  // The reference header shows CRLF on the left and LF on the right: two facts
  // from two byte streams, not one value copied into both slots. Filling only
  // one side (or deriving one from the other) would hide exactly the mismatch
  // the header exists to explain.
  const dto = { ...seededDiff(1), baseEol: 'crlf' as const, worktreeEol: 'lf' as const };
  const h = await mountDiff(dto);
  try {
    const head = h.mounted.container.querySelector('.ag-diff-gutter-head');
    const left = head?.querySelector('.ag-diff-gutter-head-eol-left');
    const right = head?.querySelector('.ag-diff-gutter-head-eol-right');
    assert.equal(left?.textContent?.trim(), 'CRLF', 'the baseline badge lost its measured CRLF');
    assert.equal(right?.textContent?.trim(), 'LF', 'the worktree badge lost its measured LF');
    assert.equal(left?.getAttribute('title')?.includes('baseline'), true,
      'the left badge does not say which side it measures');
    assert.equal(right?.getAttribute('title')?.includes('right column'), true,
      'the right badge does not say which side it measures');
  } finally {
    h.mounted.unmount();
  }
});

/**
 * T7（容器 ≤602px）起工具条把整个导航组（上一处 / 下一处改动、后退 / 前进）
 * 收起，入口只剩「更多」菜单。这里在完整宽度下打开真实菜单，确认四个入口
 * 都在、点击真的驱动同一套渲染状态（不需要量布局：隐藏是纯 CSS）。
 */
test('the More actions menu keeps the hidden nav entries reachable and active', async () => {
  const h = await mountDiff(seededDiff(SEEDED_HUNK_COUNT), { unified: true });
  const dep = await deps();
  try {
    h.a.contextMenu.closeMenu();
    const more = (): HTMLButtonElement => h.mounted.container.querySelector('button[aria-label="' + dep.locale.diff_en.moreActions + '"]') as HTMLButtonElement;
    assert.ok(more(), 'expected the More actions button');

    // A trail-less repo: both history entries are present and disabled, labelled
    // like their toolbar twins (no target → plain Back / Forward).
    await fx.click(more());
    const back = fx.queryOne('menuitem', { name: dep.locale.diff_en.navBack });
    const forward = fx.queryOne('menuitem', { name: dep.locale.diff_en.navForward });
    assert.equal(back.getAttribute('aria-disabled'), 'true', 'Back disabled without a trail');
    assert.equal(forward.getAttribute('aria-disabled'), 'true', 'Forward disabled without a trail');

    // Next from the untouched state (-1) lands on the first hunk — exactly what
    // the toolbar button does — and the menu closes after the pick.
    await fx.click(fx.queryOne('menuitem', { name: dep.locale.diff_en.nextHunk }));
    assertActiveHunk(h, 0);
    assert.equal(fx.nativeDocument.querySelector('[role="menu"]'), null, 'the menu closes after a pick');

    // Prev with the first hunk active wraps to the last, same as the toolbar.
    await fx.click(more());
    await fx.click(fx.queryOne('menuitem', { name: dep.locale.diff_en.prevHunk }));
    assertActiveHunk(h, h.expected.hunks.length - 1);
  } finally {
    h.a.contextMenu.closeMenu();
    h.mounted.unmount();
  }
});

test('a zero-hunk diff disables the hidden nav entries in the More actions menu too', async () => {
  const h = await mountDiff(seededDiff(0), { unified: true });
  const dep = await deps();
  try {
    h.a.contextMenu.closeMenu();
    const more = h.mounted.container.querySelector('button[aria-label="' + dep.locale.diff_en.moreActions + '"]') as HTMLButtonElement;
    await fx.click(more);
    assert.equal(fx.queryOne('menuitem', { name: dep.locale.diff_en.prevHunk }).getAttribute('aria-disabled'), 'true');
    assert.equal(fx.queryOne('menuitem', { name: dep.locale.diff_en.nextHunk }).getAttribute('aria-disabled'), 'true');
    await fx.click(fx.queryOne('menuitem', { name: dep.locale.diff_en.nextHunk }));
    assert.equal(h.headers().filter((header) => /is-active-hunk/.test(header.className)).length, 0);
  } finally {
    h.a.contextMenu.closeMenu();
    h.mounted.unmount();
  }
});
