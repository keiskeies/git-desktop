/**
 * DOM behaviour suite: the line-number gutter width follows the diff's widest
 * line number (lib/diffLayout.ts `gutterDigits`).
 *
 * The shipped defect: `.ag-diff-num-w` was a fixed 24px, so a four-digit line
 * number overflowed its 20px content box and `.ag-gutter { overflow: hidden }`
 * clipped the leading digits (1178 rendered as "117"). DiffArea now computes the
 * digit count once and both views write it onto their root as
 * `--ag-diff-num-digits`; the CSS width chain derives from that property. These
 * tests pin the observable contract on the rendered DOM: the root carries the
 * count in all three render modes (split, wrap, unified), the file totals in the
 * DTO widen a collapsed view whose visible rows are short, and the unified view
 * wraps its numbers in the same `.ag-gutter-num` box the side-by-side gutters
 * use so the digits stay right-aligned inside the widened column.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import * as fx from '../../../__tests__/domFixture';
import type { FileDiffDto } from '../../../api/types';

const DIFF_PATH = 'a.txt';

type DiffAreaModule = typeof import('../../../components/diff/DiffArea');
type NavModule = typeof import('../../diffNav');

async function deps(): Promise<{ diffArea: DiffAreaModule; nav: NavModule }> {
  const [diffArea, nav] = await Promise.all([
    import('../../../components/diff/DiffArea'),
    import('../../diffNav'),
  ]);
  return { diffArea, nav };
}

const ctx = (left: number, right: number) => ({ status: 'context' as const, text: 'ctx', leftLine: left, rightLine: right });
const removed = (left: number) => ({ status: 'removed' as const, text: 'old', leftLine: left });
const added = (right: number) => ({ status: 'added' as const, text: 'new', rightLine: right });

/** A hunk at line 1178/1266 — the user's screenshot range — with four-digit numbers on both sides. */
function fourDigitDiff(): FileDiffDto {
  return {
    status: 'text',
    changeCount: 1,
    hunks: [
      {
        leftStart: 1178,
        leftCount: 3,
        rightStart: 1266,
        rightCount: 3,
        lines: [ctx(1178, 1266), removed(1179), added(1267), ctx(1180, 1268)],
      },
    ],
  };
}

/** The visible rows are two-digit (hunk at line 10) but the file runs to 4 digits. */
function collapsedFourDigitFile(): FileDiffDto {
  return {
    status: 'text',
    changeCount: 1,
    leftLines: 1200,
    rightLines: 1300,
    hunks: [
      {
        leftStart: 9,
        leftCount: 3,
        rightStart: 9,
        rightCount: 3,
        lines: [ctx(9, 9), removed(10), added(10), ctx(11, 11)],
      },
    ],
  };
}

/** A tiny file whose numbers never pass three digits. */
function shortDiff(): FileDiffDto {
  return {
    status: 'text',
    changeCount: 1,
    leftLines: 12,
    rightLines: 12,
    hunks: [
      {
        leftStart: 1,
        leftCount: 3,
        rightStart: 1,
        rightCount: 3,
        lines: [ctx(1, 1), removed(2), added(2), ctx(3, 3)],
      },
    ],
  };
}

async function mountDiff(
  dto: FileDiffDto,
  options: { unified?: boolean; softWrap?: boolean; collapse?: boolean },
): Promise<fx.Mounted> {
  await fx.seedState();
  fx.resetInvocations();
  const a = await fx.app();
  const dep = await deps();
  a.settingsStore.useSettingsStore.setState((state) => ({
    settings: {
      ...state.settings,
      diff: {
        ...state.settings.diff,
        viewMode: options.unified ? ('unified' as const) : ('side' as const),
        softWrap: options.softWrap ?? true,
        collapseUnchanged: options.collapse ?? false,
      },
    },
  }));
  a.diffStore.useDiffStore.setState({ tabs: [], activeTabId: null, excluded: {}, nav: dep.nav.emptyNav() });
  fx.setReplyOverride('repo_diff', () => dto);
  a.diffStore.useDiffStore.getState().openWorktreeDiff(fx.TEST_REPO_ID, DIFF_PATH);
  const mounted = await fx.mountUi(<dep.diffArea.DiffArea />);
  await fx.flush();
  return mounted;
}

function viewRoot(container: HTMLElement): HTMLElement {
  const root = container.querySelector('.ag-diff-view') as HTMLElement | null;
  assert.ok(root, 'the diff view rendered its .ag-diff-view root');
  return root;
}

test('split, wrap and unified roots all carry the 4-digit count for a 4-digit diff', async () => {
  const modes: Array<{ name: string; opts: { unified?: boolean; softWrap?: boolean } }> = [
    { name: 'split', opts: { softWrap: false } },
    { name: 'wrap', opts: { softWrap: true } },
    { name: 'unified', opts: { unified: true, softWrap: false } },
  ];
  for (const mode of modes) {
    const mounted = await mountDiff(fourDigitDiff(), mode.opts);
    try {
      const root = viewRoot(mounted.container);
      const digits = root.style.getPropertyValue('--ag-diff-num-digits').trim();
      assert.equal(digits, '4', `${mode.name}: the view root must publish the 4-digit count`);
    } finally {
      mounted.unmount();
    }
  }
});

test('a short file keeps the 3-digit floor on the root', async () => {
  const mounted = await mountDiff(shortDiff(), { softWrap: false });
  try {
    const root = viewRoot(mounted.container);
    assert.equal(root.style.getPropertyValue('--ag-diff-num-digits').trim(), '3');
  } finally {
    mounted.unmount();
  }
});

test('the file totals widen a collapsed view whose visible rows are short', async () => {
  // The hunk numbers are 9..11 (two digits) but the file totals are four digits.
  // A collapsed view still has to hold the last line's number.
  const mounted = await mountDiff(collapsedFourDigitFile(), { softWrap: false, collapse: true });
  try {
    const root = viewRoot(mounted.container);
    assert.equal(root.style.getPropertyValue('--ag-diff-num-digits').trim(), '4');
  } finally {
    mounted.unmount();
  }
});

test('side-by-side gutters keep their number inside the widened .ag-gutter-num box', async () => {
  const mounted = await mountDiff(fourDigitDiff(), { softWrap: false });
  try {
    const left = mounted.container.querySelector('.ag-gutter-left .ag-gutter-num');
    const right = mounted.container.querySelector('.ag-gutter-right .ag-gutter-num');
    assert.ok(left, 'the left gutter wraps its number in .ag-gutter-num');
    assert.ok(right, 'the right gutter wraps its number in .ag-gutter-num');
    const numbers = [left, right].map((node) => (node?.textContent ?? '').trim()).filter((text) => /^\d{4}$/.test(text));
    assert.equal(numbers.length, 2, 'both sides render their four-digit numbers inside the number box');
  } finally {
    mounted.unmount();
  }
});

test('unified view wraps its line number in the same right-aligned .ag-gutter-num box', async () => {
  const mounted = await mountDiff(fourDigitDiff(), { unified: true, softWrap: true });
  try {
    const nums = Array.from(mounted.container.querySelectorAll('.ag-unified-row .ag-gutter .ag-gutter-num'));
    assert.ok(nums.length > 0, 'the unified gutter must host the number in .ag-gutter-num');
    for (const node of nums) {
      assert.match((node.textContent ?? '').trim(), /^\d{4}$/, 'each unified number sits in the box and shows all four digits');
    }
  } finally {
    mounted.unmount();
  }
});
