/**
 * DOM behaviour suite: the TWO-STATE collapse toggle (DESIGN.md 5.4, D225).
 *
 * The redefined semantics: COLLAPSED (the default) shows only the main change
 * regions - every unchanged stretch is one placeholder; clicking ANY
 * placeholder expands the WHOLE view, i.e. re-reads at EXPAND_CONTEXT so every
 * file line participates in the comparison; the toolbar toggle collapses back.
 * There is no per-gap expansion any more, so this suite pins the whole-file
 * reads: the collapsed read uses the user's context, the expanded read uses
 * 255, the collapse toggle re-reads at the user's context, and keyboard
 * activation on a placeholder does what a click does.
 *
 * The placeholder is addressed by its OWN text (the seeded count), never by an
 * index into the DOM, and every expected count is recomputed from the fixture.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import * as fx from '../../../__tests__/domFixture';
import type { FileDiffDto } from '../../../api/types';

const DIFF_PATH = 'a.txt';
/** The seeded file is this long on both sides; the gaps are derived from it. */
const FILE_LINES = 40;
/** The two changes the collapsed answer renders, one hunk each. */
const CHANGES = [20, 30];
/** The gap between the two seeded hunks; its width is what the placeholder names. */
const MIDDLE_GAP_LINES = 3;

type DiffAreaModule = typeof import('../../../components/diff/DiffArea');
type NavModule = typeof import('../../diffNav');
type DiffLocale = typeof import('../../../i18n/locales/diff');

async function deps(): Promise<{ diffArea: DiffAreaModule; nav: NavModule; locale: DiffLocale }> {
  const [diffArea, nav, locale] = await Promise.all([
    import('../../../components/diff/DiffArea'),
    import('../../diffNav'),
    import('../../../i18n/locales/diff'),
  ]);
  return { diffArea, nav, locale };
}

const ctx = (n: number) => ({ status: 'context' as const, text: `l${n}`, leftLine: n, rightLine: n });
const removed = (n: number) => ({ status: 'removed' as const, text: `old-${n}`, leftLine: n });
const added = (n: number) => ({ status: 'added' as const, text: `new-${n}`, rightLine: n });

/**
 * The change at line `n` as the engine renders it: three context lines, one
 * modified line (a removal and its replacement), three context lines. Equal
 * counts on both sides keeps the gap arithmetic readable.
 */
function changeHunk(n: number): FileDiffDto['hunks'][number] {
  return {
    leftStart: n - 3,
    leftCount: 7,
    rightStart: n - 3,
    rightCount: 7,
    lines: [ctx(n - 3), ctx(n - 2), ctx(n - 1), removed(n), added(n), ctx(n + 1), ctx(n + 2), ctx(n + 3)],
  };
}

/** The answer at the viewer's own context (3): one hunk per change. */
function collapsedDiff(): FileDiffDto {
  return {
    status: 'text',
    hunks: CHANGES.map(changeHunk),
    changeCount: CHANGES.length,
    leftLines: FILE_LINES,
    rightLines: FILE_LINES,
  };
}

/**
 * The same file at context 255: ONE hunk spanning the whole file, so EVERY
 * line - the collapsed placeholders' lines included - is on screen.
 */
function wideDiff(): FileDiffDto {
  const lines: FileDiffDto['hunks'][number]['lines'] = [];
  for (let n = 1; n <= FILE_LINES; n += 1) {
    if (CHANGES.includes(n)) lines.push(removed(n), added(n));
    else lines.push(ctx(n));
  }
  return {
    status: 'text',
    hunks: [{ leftStart: 1, leftCount: FILE_LINES, rightStart: 1, rightCount: FILE_LINES, lines }],
    changeCount: CHANGES.length,
    leftLines: FILE_LINES,
    rightLines: FILE_LINES,
  };
}

interface Harness {
  a: fx.AppModules;
  locale: DiffLocale;
  mounted: fx.Mounted;
  gapRows(): HTMLElement[];
  gapRowFor(lines: number): HTMLElement;
  /** Every context value the main read has been asked for, in order. */
  readContexts(): number[];
  collapseButton(): HTMLElement;
}

async function mountDiff(): Promise<Harness> {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  const dep = await deps();
  a.settingsStore.useSettingsStore.setState((state) => ({
    settings: { ...state.settings, diff: { ...state.settings.diff, viewMode: 'unified' as const } },
  }));
  a.diffStore.useDiffStore.setState({ tabs: [], activeTabId: null, excluded: {}, nav: dep.nav.emptyNav() });
  // The same engine answers both states; context is the only difference, so the
  // seam decides from the request the component actually made.
  fx.setReplyOverride('repo_diff', () => {
    const context = fx.lastInvocation('repo_diff')?.args.context;
    return context === 255 ? wideDiff() : collapsedDiff();
  });
  a.diffStore.useDiffStore.getState().openWorktreeDiff(fx.TEST_REPO_ID, DIFF_PATH);
  const mounted = await fx.mountUi(<dep.diffArea.DiffArea />);
  await fx.flush();
  const gapRows = () =>
    Array.from(mounted.container.querySelectorAll('.ag-gap-row')) as HTMLElement[];
  const gapRowFor = (count: number): HTMLElement => {
    const wanted = dep.locale.diff_en.gapPlaceholder.replace('{{lines}}', String(count));
    const found = gapRows().filter((row) => (row.textContent ?? '').includes(wanted));
    assert.equal(found.length, 1, `exactly one placeholder names ${count} lines`);
    return found[0] as HTMLElement;
  };
  const collapseButton = (): HTMLElement => {
    const found = mounted.container.querySelector(`button[aria-label="${dep.locale.diff_en.collapseUnchanged}"]`);
    assert.ok(found, 'the toolbar carries the collapse toggle');
    return found as HTMLElement;
  };
  return {
    a,
    locale: dep.locale,
    mounted,
    gapRows,
    gapRowFor,
    readContexts: () => fx.invocationsFor('repo_diff').map((r) => Number(r.args.context)),
    collapseButton,
  };
}

const userContext = (h: Harness): number =>
  h.a.settingsStore.useSettingsStore.getState().settings.diff.contextLines;

test('collapsed by default: one CLICKABLE placeholder per unchanged stretch', async () => {
  const h = await mountDiff();
  // Three placeholders: head, between the hunks, tail. Collapsed is the
  // DEFAULT - seedState installs the default settings untouched.
  assert.equal(h.gapRows().length, 3, 'one placeholder per unchanged stretch');
  assert.ok(
    h.gapRows().every((row) => row.className.includes('is-clickable')),
    'every placeholder clicks to expand the whole view (D225)',
  );
  assert.deepEqual(h.readContexts(), [userContext(h)], 'the collapsed read uses the user context');
  const text = h.mounted.container.textContent ?? '';
  assert.ok(!text.includes('l24'), 'the collapsed answer hides the unchanged middle');
  h.mounted.unmount();
});

test('clicking ANY placeholder re-reads the WHOLE file at the widest context', async () => {
  const h = await mountDiff();
  await fx.click(h.gapRowFor(MIDDLE_GAP_LINES));
  await fx.flush();

  assert.deepEqual(h.readContexts(), [userContext(h), 255], 'the click re-read at EXPAND_CONTEXT');
  const after = h.mounted.container.textContent ?? '';
  assert.ok(
    after.includes('l24') && after.includes('l25') && after.includes('l26'),
    'the middle lines are on screen',
  );
  assert.ok(after.includes('l5') && after.includes('l37'), 'and so are the head and tail lines - the WHOLE file, not one gap');
  assert.equal(h.gapRows().length, 0, 'no placeholder survives a whole-file answer');
  h.mounted.unmount();
});

test('the toolbar toggle collapses back to the change regions', async () => {
  const h = await mountDiff();
  await fx.click(h.gapRowFor(MIDDLE_GAP_LINES));
  await fx.flush();
  assert.equal(h.gapRows().length, 0, 'expanded first');

  await fx.click(h.collapseButton());
  await fx.flush();

  const contexts = h.readContexts();
  assert.deepEqual(contexts, [userContext(h), 255, userContext(h)], 'the collapse re-read at the user context');
  assert.equal(h.gapRows().length, 3, 'the placeholders are back');
  assert.ok(!(h.mounted.container.textContent ?? '').includes('l24'), 'the middle is hidden again');
  h.mounted.unmount();
});

test('keyboard activation on a placeholder expands like a click', async () => {
  const h = await mountDiff();
  const middle = h.gapRowFor(MIDDLE_GAP_LINES);
  assert.equal(middle.getAttribute('role'), 'button', 'a collapsed placeholder is a button');
  middle.dispatchEvent(new fx.nativeWindow.KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
  await fx.flush();
  assert.deepEqual(h.readContexts(), [userContext(h), 255], 'Enter issued the whole-file read');
  assert.equal(h.gapRows().length, 0, 'the view is expanded');
  h.mounted.unmount();
});
