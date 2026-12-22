/**
 * Contract guards for the checkout 「改名」 exit and for the footer rule that decides
 * which recovery verb the refusal dialog may show (DESIGN.md 2.10.4 untracked row / D123 /
 * 2.13.1 「无效果不给控制」). Pinned at the pure producers only — no DOM, identity `t` —
 * on the `stashRename.test.ts` precedent, for the same reason: the two failures these
 * tests defend against are both sentences/decisions, not pixels.
 *
 * What each test defends:
 * 1. the confirmation NAMES the files whose names change, and counts `movablePaths`
 *    rather than `pathCount` — the engine cuts its list at `MAX_BLOCKED_PATHS` and skips
 *    the blockers whose every candidate name is taken, so a body that counts `pathCount`
 *    promises 47 renames to a click that performs 2 (D123 ⑪);
 * 2. the lead sentence names the branch that could not be checked out, not an entry
 *    selector — this is the checkout dialog, and a body copied from the stash copy would
 *    describe a different operation;
 * 3. nothing is danger-styled: a rename deletes nothing, and D123 puts the delete of an
 *    untracked file back in the changed list where each file is its own confirmation;
 * 4. the footer rule reads the engine's PRE-CAP per-reason totals. This is the load-bearing
 *    one: the plan's `blocked` rows are sorted across the mixed reasons and cut at the cap,
 *    so a decision taken from them answers "is there an untracked row in the first 100",
 *    not "is there one" — and the two disagree on a repo with a hundred modified files
 *    under `a/` and one untracked `z.txt`. The engine's own stash guards read the same
 *    three counts (`session.rs`), so button and guard cannot disagree about what is in the
 *    way;
 * 5. 「丢弃并切换」 never rides an untracked plan and 「改名」 never disappears from one,
 *    which is the same rule stated from the dialog's side.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { checkoutLaneFor, checkoutRenameConfirmCopy } from '../checkoutOps';
import { DISCARD_PATHS_NAMED, type Translate } from '../editGuard';
import type { BlockCountsDto, CheckoutRenameBlockersDto } from '../../api/types';

/**
 * Identity translator that also reports a language, so `joinPaths` is deterministic.
 * Returns the catalog key plus the interpolated values, which is what lets the
 * assertions pin WHICH key and WHICH numbers each branch prints without restating any
 * prose (prose is `check-i18n`'s job). The identity `t` answers any key, so a key that
 * no locale defines cannot be caught here — it is `check-i18n`'s job, and the reason the
 * literal keys are spelled in full in both files: this dialog's copy lives under
 * `checkout.blocked.*`, and the same sentence asked for at the namespace root renders as
 * the raw key on screen while every test here stays green.
 */
function makeT(language = 'en-US') {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>): string => {
    calls.push({ key, options });
    const parts: string[] = [];
    for (const field of ['path', 'paths', 'count', 'name'] as const) {
      const value = options?.[field];
      if (typeof value === 'string' || typeof value === 'number') parts.push(`${field}=${value}`);
    }
    return parts.length > 0 ? `${key}<${parts.join(' ')}>` : key;
  }) as Translate & { language?: string };
  // Without this the list separator falls back to the machine locale, and the
  // assertions below would pass or fail depending on the host's language setting.
  t.language = language;
  return { t, calls };
}

/**
 * A blocker answer shaped like the engine's: `paths` is the scanned window and the two
 * partition lists default to "everything in the window is movable", so a test states only
 * the partition it is about. Wire-shaped on purpose — `types.ts` makes all five fields
 * required, so a fixture missing one is a fixture the engine cannot send.
 */
function blockersOf(
  paths: string[],
  overrides: Partial<CheckoutRenameBlockersDto> = {},
): CheckoutRenameBlockersDto {
  return {
    paths,
    pathCount: paths.length,
    truncated: false,
    movablePaths: paths,
    stuckPaths: [],
    ...overrides,
  };
}

const countsOf = (overrides: Partial<BlockCountsDto> = {}): BlockCountsDto => ({
  localChanges: 0,
  untracked: 0,
  stagedRemoval: 0,
  ...overrides,
});

test('one blocker: the confirmation names the file, names the branch, and counts nothing', () => {
  const { t, calls } = makeT();
  const copy = checkoutRenameConfirmCopy(t, blockersOf(['docs/a.md']), 'feature/x');

  assert.equal(copy.title, 'checkout.blocked.renameConfirmTitle');
  assert.equal(copy.okText, 'checkout.blocked.renameAction');
  assert.equal(copy.cancelText, 'context.cancel');
  // No danger styling and no `okButtonProps` at all: a rename deletes nothing, so this
  // prompt would be crying wolf in the one dialog where the user is reading carefully
  // (2.13.1 `confirmDangerousActions` guards irreversible actions).
  assert.equal('okButtonProps' in copy, false, 'a rename is not styled as a destructive write');
  assert.deepEqual(copy.lines, ['checkout.blocked.renameConfirmBody<path=docs/a.md name=feature/x>']);

  const body = calls.find((call) => call.key === 'checkout.blocked.renameConfirmBody');
  assert.ok(body, 'the singular body key fired');
  assert.equal(body.options?.name, 'feature/x', 'the branch the rename unblocks stays in the sentence');
  assert.equal(body.options?.count, undefined, 'one file must not read as a count');
  assert.equal(
    calls.some((call) => call.key.startsWith('checkout.blocked.renameConfirmBodyMany')),
    false,
    'the plural body must not fire for one path',
  );
});

test('several blockers: the body counts them and lists them', () => {
  const { t } = makeT();
  const copy = checkoutRenameConfirmCopy(t, blockersOf(['docs/a.md', 'src/b.ts']), 'feature/x');

  assert.equal(copy.lines.length, 1, 'nothing is excluded, so nothing is caveated');
  const match = /^checkout\.blocked\.renameConfirmBodyMany<paths=(.*) count=(\d+) name=(\S+)>$/.exec(copy.lines[0]);
  assert.ok(match, `line is the plural body with its values: ${copy.lines[0]}`);
  assert.deepEqual(
    { count: Number(match[2]), name: match[3], paths: match[1] },
    { count: 2, name: 'feature/x', paths: 'docs/a.md and src/b.ts' },
  );
});

test('past the named window: exactly five names appear and the rest is counted', () => {
  const { t } = makeT();
  const paths = Array.from({ length: DISCARD_PATHS_NAMED + 2 }, (_, i) => `src/f${i}.ts`);
  const copy = checkoutRenameConfirmCopy(t, blockersOf(paths), 'feature/x');

  assert.equal(copy.lines.length, 1, 'every blocker is movable: no beyond-line');
  const body = copy.lines[0];
  for (const path of paths.slice(0, DISCARD_PATHS_NAMED)) {
    assert.ok(body.includes(path), `${path} is inside the named window`);
  }
  for (const path of paths.slice(DISCARD_PATHS_NAMED)) {
    assert.equal(body.includes(path), false, `${path} is past the cap`);
  }
  assert.ok(
    body.includes(`checkout.blocked.renameConfirmMore<count=${paths.length - DISCARD_PATHS_NAMED}>`),
    'the overflow is counted, never silently dropped',
  );
});

test('a nameless blocker is promised nothing and named as staying', () => {
  const { t, calls } = makeT();
  const copy = checkoutRenameConfirmCopy(
    t,
    blockersOf(['free.txt', 'jammed.txt'], {
      movablePaths: ['free.txt'],
      stuckPaths: ['jammed.txt'],
    }),
    'feature/x',
  );

  // The promise is the movable half alone, in the singular body. Counting `pathCount`
  // here — two — would promise a rename to a file that keeps its name: the defect the
  // stash lane's equivalent test pins as D123 ⑪.
  assert.equal(
    copy.lines[0],
    'checkout.blocked.renameConfirmBody<path=free.txt name=feature/x>',
    'the lead sentence promises only the rename the click performs',
  );
  assert.equal(copy.lines.length, 2, 'the excluded set gets its own line');
  assert.equal(
    copy.lines[1],
    'checkout.blocked.renameConfirmStays<paths=jammed.txt count=1>',
    'the file that keeps its name is named, not merely counted',
  );
  assert.equal(
    calls.some((call) => call.key.startsWith('checkout.blocked.renameConfirmBeyond')),
    false,
    'an uncut list has nothing past the scanned window',
  );
});

test('blockers past the scanned window are counted, not promised a rename', () => {
  const { t } = makeT();
  // Reachable shape: the engine sorts then cuts, so a 47-file refusal whose window holds
  // two rows has 45 blockers whose destination name was never probed. They belong in
  // neither partition list — counting them as movable would promise 47 renames, and
  // hiding them would make the second 「改名」 a surprise.
  const copy = checkoutRenameConfirmCopy(
    t,
    blockersOf(['a.ts', 'b.ts'], { pathCount: 47, truncated: true }),
    'feature/x',
  );

  assert.equal(copy.lines[0].includes('count=2'), true, 'only the two probed files are promised');
  assert.equal(copy.lines[1], 'checkout.blocked.renameConfirmBeyond<count=45>');

  // The beyond-line counts off `paths`, not off the movable half: a stuck blocker is
  // inside the window and must not be tallied a second time as if it were outside it.
  const mixed = checkoutRenameConfirmCopy(
    t,
    blockersOf(['a.ts', 'b.ts'], {
      pathCount: 47,
      truncated: true,
      movablePaths: ['a.ts'],
      stuckPaths: ['b.ts'],
    }),
    'feature/x',
  );
  assert.deepEqual(mixed.lines, [
    'checkout.blocked.renameConfirmBody<path=a.ts name=feature/x>',
    'checkout.blocked.renameConfirmStays<paths=b.ts count=1>',
    'checkout.blocked.renameConfirmBeyond<count=45>',
  ]);
});

test('the lane is the rename lane whenever the engine counted an untracked row', () => {
  // The rule is the engine's: `checkout_branch_stashing` refuses as soon as the plan
  // holds an untracked row, and 「改名」 is the only verb that clears one.
  assert.equal(checkoutLaneFor(countsOf({ untracked: 1 })), 'rename');
  // `untracked` outranks `staged_removal` because the two are not symmetric: a mixed plan
  // still has an exit for its untracked rows, whereas 「取消暂存并切换」 clears only the
  // removals and comes back refused.
  assert.equal(
    checkoutLaneFor(countsOf({ localChanges: 40, untracked: 1, stagedRemoval: 3 })),
    'rename',
  );
});

test('the lane reads the pre-cap totals, not the rows the window kept', () => {
  // THE data-safety case. The plan's `blocked` rows are sorted across the mixed reasons
  // and cut at `MAX_BLOCKED_PATHS`, so a repo with a hundred locally modified paths under
  // `a/` and one untracked `z.txt` shows a window of nothing but `local_changes` — and a
  // rule read off those rows would call the plan parkable (the stash lane then
  // marker-merges the untracked file into the target version and drops the entry: lost
  // work) and would offer 「丢弃并切换」 (a delete D123 forbids for untracked files).
  // The counts are tallied before the cut, so they still say `untracked: 1`.
  const windowWouldSayStash = countsOf({ localChanges: 100, untracked: 1 });
  assert.equal(checkoutLaneFor(windowWouldSayStash), 'rename');

  // Same shape one reason down: the removal is out of the window but is still there, and
  // it is the only reason the stash lane refuses.
  assert.equal(checkoutLaneFor(countsOf({ localChanges: 100, stagedRemoval: 1 })), 'unstage');
});

test('the stash lane is the answer only when nothing else is in the way', () => {
  assert.equal(checkoutLaneFor(countsOf()), 'stash');
  assert.equal(checkoutLaneFor(countsOf({ localChanges: 7 })), 'stash');
});
