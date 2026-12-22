/**
 * Contract guards for the stash 「改名」 exit (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」
 * / 2.14.1 冲突「不自动丢弃»), pinned at the two producers the dialog reads:
 * `stashRenameConfirmCopy` (what the user is asked to agree to) and
 * `runStashRenameAndApply` (what the engine answers). No DOM, identity `t` — the
 * `resolveByRemovalConfirm.test.ts` precedent, for the same reason: the failure this
 * defends against is a confirmation that describes a different write than the one
 * the button performs, and that is checkable without rendering anything.
 *
 * What each test defends:
 * 1. the confirmation NAMES the files whose names change. A prompt that says only
 *    "the blocking files" asks the user to agree to a set they cannot check;
 * 2. the named set is the engine's `movablePaths` — never the entry's own paths and
 *    never the whole blocker list. One file at `sub` blocks `sub/a.txt` and
 *    `sub/b.txt` (so the two lists differ), and a blocker with every sibling name
 *    taken will not be renamed at all (D123 ⑪);
 * 3. the count is the movable count, not `pathCount`: the engine caps its list at
 *    `MAX_BLOCKED_PATHS` and skips the nameless blockers, so a confirmation promising
 *    "1 file" about to rename 47 — or promising 47 about to rename 2 — is the one
 *    sentence this dialog cannot get wrong;
 * 3b. what the click leaves undone still gets a line: the stuck blockers and the ones
 *    past the scanned window. A promise that is merely true but incomplete reads as a
 *    verb that failed;
 * 4. the affirmative button is NOT danger-styled: a rename deletes nothing, so this
 *    prompt's job is to name what gets a new name, not to warn about loss it is not
 *    about to cause (2.13.1 `confirmDangerousActions` guards irreversible actions);
 * 5. the rename lane refreshes on refusal too — files moved, so every row the
 *    panels show about those paths became false — which is the exact opposite of
 *    the plain apply's refusal, where nothing ran and a refresh would imply
 *    something did.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  fetchStashRenameBlockers,
  runStashRenameAndApply,
  stashRenameConfirmCopy,
} from '../stashOps';
import { DISCARD_PATHS_NAMED, type Translate } from '../editGuard';
import { useAppStore } from '../../store/appStore';
import { useStashStore } from '../../store/stashStore';
import type { Snapshot, StashBlockersDto, StashDto, StashRenameApplyDto } from '../../api/types';

/**
 * Identity translator that also reports a language, so `joinPaths` is deterministic.
 * Every return value carries the catalog key plus the interpolated values, which is
 * what lets the assertions pin WHICH key and WHICH numbers each branch prints
 * without restating any prose (the copy itself is check-i18n's job).
 */
function makeT(language = 'en-US') {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>): string => {
    calls.push({ key, options });
    const parts: string[] = [];
    if (typeof options?.path === 'string') parts.push(`path=${options.path}`);
    if (typeof options?.count === 'number') parts.push(`count=${options.count}`);
    if (typeof options?.selector === 'string') parts.push(`selector=${options.selector}`);
    if (typeof options?.paths === 'string') parts.push(`paths=${options.paths}`);
    return parts.length > 0 ? `${key}<${parts.join(' ')}>` : key;
  }) as Translate & { language?: string };
  // Without this the list falls back to the machine locale, and the assertions below
  // would pass or fail depending on the host's language setting.
  t.language = language;
  return { t, calls };
}

/** Read back the `count` / `paths` from the marker format `makeT` produces. */
function manyBodyOf(line: string): { count: number; selector: string; paths: string } {
  const match = /^stash\.renameConfirmBodyMany<count=(\d+) selector=(\S+) paths=(.*)>$/.exec(line);
  assert.ok(match, `line is the plural body with all three values: ${line}`);
  return { count: Number(match[1]), selector: match[2], paths: match[3] };
}

/**
 * A blocker answer shaped like the engine's: `paths` is the window, and the two
 * partition lists default to "everything in the window is movable" so a test only
 * states the partition it is about. Wire-shaped on purpose — `types.ts` makes all
 * five fields required, so a fixture missing one is a fixture the engine cannot send.
 */
function blockersOf(
  paths: string[],
  overrides: Partial<StashBlockersDto> = {},
): StashBlockersDto {
  return {
    paths,
    pathCount: paths.length,
    truncated: false,
    movablePaths: paths,
    stuckPaths: [],
    ...overrides,
  };
}

const snapshot = (overrides: Partial<Snapshot> = {}): Snapshot => ({
  schemaVersion: 1,
  repoId: 'repo',
  repoRoot: '/repo',
  detached: false,
  generation: 1,
  status: { added: 0, modified: 0, deleted: 0, renamed: 0, untracked: 0, conflicted: 0, total: 0 },
  changes: [],
  moduleRoots: [],
  shallow: false,
  ...overrides,
});

const entry: StashDto = { selector: 'stash@{2}', index: 2, oid: 'abc', time: 0, message: 'WIP on main' };

/**
 * Routes Tauri invokes through `answers` (the boundary @tauri-apps/api/core reads
 * lazily per call, same seam as keycapture.test.ts) and restores both stores the
 * rename lane writes through.
 *
 * `answers` answers only the dispatch, keyed by the command tag, because the
 * refresh this lane performs fans out to `repo_refresh`, `stashList`, branches,
 * identity and ops — and a handler that returned the dispatch payload to all of them
 * would make `applySnapshot` and the stash list swallow a shape they never receive
 * in production. The green assertions below are only worth what the fixtures are
 * shaped like.
 */
function withInvoke(
  answers: (args: Record<string, unknown>) => unknown,
  body: () => Promise<void>,
): Promise<void> {
  const handler = (cmd: string, args: Record<string, unknown>): unknown => {
    if (cmd === 'repo_refresh') return snapshot();
    if (cmd === 'repo_dispatch') {
      // `api.dispatch` wraps the tagged union in `{ command }` (api/commands.ts), so
      // the tag is one level down from what the invoke receives.
      const command = args.command as { type?: string } | undefined;
      if (command?.type === 'stashList') return { entries: [] };
      return answers(command ?? {});
    }
    return {};
  };
  const win = globalThis as unknown as { window: Record<string, unknown> };
  win.window.__TAURI_INTERNALS__ = { invoke: (cmd: string, args?: Record<string, unknown>) => handler(cmd, args ?? {}) };
  return body().finally(() => {
    delete win.window.__TAURI_INTERNALS__;
    useStashStore.getState().reset();
    useAppStore.getState().applySnapshot(snapshot());
  });
}

test('one blocker: the confirmation names the file and does not count files', () => {
  const { t, calls } = makeT();
  const copy = stashRenameConfirmCopy(t, blockersOf(['docs/a.md']), 'stash@{2}');

  assert.equal(copy.title, 'stash.renameConfirmTitle');
  assert.equal(copy.okText, 'stash.renameAction');
  assert.equal(copy.cancelText, 'context.cancel');
  // No danger styling and no okButtonProps at all: a rename deletes nothing, so this
  // prompt would be crying wolf in the one dialog where the user is reading carefully.
  assert.equal('okButtonProps' in copy, false, 'a rename is not styled as a destructive write');
  // One line, because nothing is excluded: a caveat the engine did not earn would
  // train the user to skim the confirmation.
  assert.deepEqual(copy.lines, ['stash.renameConfirmBody<path=docs/a.md selector=stash@{2}>']);

  const body = calls.find((call) => call.key === 'stash.renameConfirmBody');
  assert.ok(body, 'the singular body key fired');
  assert.equal(body.options?.count, undefined, 'one file must not read as a count');
  assert.equal(
    calls.some((call) => call.key.startsWith('stash.renameConfirmBodyMany')),
    false,
    'the plural body must not fire for one path',
  );
});

test('several blockers: the body counts them, lists them, and repeats the entry', () => {
  const { t } = makeT();
  const copy = stashRenameConfirmCopy(t, blockersOf(['docs/a.md', 'src/b.ts']), 'stash@{2}');

  assert.equal(copy.lines.length, 1, 'nothing is excluded, so nothing is caveated');
  // `selector` rides the plural body too: the write is only ever half the story —
  // the user agreed so that *this* entry could be applied — and a body that drops it
  // makes the confirmation readable without the refusal it belongs to.
  assert.deepEqual(manyBodyOf(copy.lines[0]), {
    count: 2,
    selector: 'stash@{2}',
    paths: 'docs/a.md and src/b.ts',
  });
});

test('past the named window: exactly five names appear and the rest is counted', () => {
  const { t } = makeT();
  const paths = Array.from({ length: DISCARD_PATHS_NAMED + 2 }, (_, i) => `src/f${i}.ts`);
  const copy = stashRenameConfirmCopy(t, blockersOf(paths), 'stash@{0}');

  assert.equal(copy.lines.length, 1, 'every blocker is movable: no beyond-line');
  const body = manyBodyOf(copy.lines[0]);
  assert.equal(body.count, paths.length, 'the count is every file the write renames');
  for (const path of paths.slice(0, DISCARD_PATHS_NAMED)) {
    assert.ok(body.paths.includes(path), `${path} is inside the named window`);
  }
  for (const path of paths.slice(DISCARD_PATHS_NAMED)) {
    assert.equal(body.paths.includes(path), false, `${path} is past the cap`);
  }
  assert.ok(
    body.paths.includes(`stash.renameConfirmMore<count=${paths.length - DISCARD_PATHS_NAMED}>`),
    'the overflow is counted, never silently dropped',
  );
});

test('a nameless blocker is promised nothing and named as staying', () => {
  const { t, calls } = makeT();
  // The engine-pinned mixed shape
  // (`a_refusal_partitions_blockers_into_movable_and_stuck`): the refusal lists two
  // files, the write renames one. The old copy counted `pathCount` and so promised a
  // rename that would not happen — the defect D123 ⑪ closes.
  const copy = stashRenameConfirmCopy(
    t,
    blockersOf(['free.txt', 'jammed.txt'], {
      movablePaths: ['free.txt'],
      stuckPaths: ['jammed.txt'],
    }),
    'stash@{0}',
  );

  // The promise is the movable half alone, in the singular body.
  assert.equal(
    copy.lines[0],
    'stash.renameConfirmBody<path=free.txt selector=stash@{0}>',
    'the lead sentence promises only the rename the click performs',
  );
  assert.equal(copy.lines.length, 2, 'the excluded set gets its own line');
  assert.equal(
    copy.lines[1],
    'stash.renameConfirmStays<count=1 paths=jammed.txt>',
    'the file that keeps its name is named, not merely counted',
  );
  assert.equal(
    calls.some((call) => call.key.startsWith('stash.renameConfirmBeyond')),
    false,
    'an uncut list has nothing past the scanned window',
  );
});

test('blockers past the scanned window are counted and the verb is repeatable', () => {
  const { t, calls } = makeT();
  // Reachable shape: the engine sorts then cuts to `MAX_BLOCKED_PATHS`, so a 47-file
  // refusal whose list was cut to two rows has 45 blockers whose destination name was
  // never probed. They belong in neither partition list — counting them as movable
  // would promise 47 renames, and hiding them would make the second 改名 surprise.
  const copy = stashRenameConfirmCopy(
    t,
    blockersOf(['a.ts', 'b.ts'], { pathCount: 47, truncated: true }),
    'stash@{1}',
  );

  assert.deepEqual(manyBodyOf(copy.lines[0]), {
    count: 2,
    selector: 'stash@{1}',
    paths: 'a.ts and b.ts',
  });
  assert.equal(copy.lines[1], 'stash.renameConfirmBeyond<count=45>');
  assert.equal(calls.some((call) => call.key === 'stash.renameConfirmBody'), false);
  // The beyond-line counts off `paths`, not off the movable half: a stuck blocker is
  // inside the window and must not be tallied a second time as if it were outside it.
  const mixed = stashRenameConfirmCopy(
    t,
    blockersOf(['a.ts', 'b.ts'], {
      pathCount: 47,
      truncated: true,
      movablePaths: ['a.ts'],
      stuckPaths: ['b.ts'],
    }),
    'stash@{1}',
  );
  assert.deepEqual(mixed.lines, [
    'stash.renameConfirmBody<path=a.ts selector=stash@{1}>',
    'stash.renameConfirmStays<count=1 paths=b.ts>',
    'stash.renameConfirmBeyond<count=45>',
  ]);
});

test('the confirmation names the blockers, never the entry’s own paths', () => {
  const { t } = makeT();
  // Engine-pinned shape (`a_rename_moves_the_blocker_and_never_the_entry_path`): a
  // directory occupied by an untracked file blocks every path under it, so one
  // blocker renames while the refusal's list names two entry paths. Naming the entry
  // paths would have the confirmation describe a write it is not performing.
  const copy = stashRenameConfirmCopy(t, blockersOf(['sub']), 'stash@{0}');

  assert.equal(copy.lines[0], 'stash.renameConfirmBody<path=sub selector=stash@{0}>');
  assert.equal(copy.lines.join(' ').includes('sub/a.txt'), false);
});

test('fetchStashRenameBlockers re-reads at press time, addressed by the entry oid', async () => {
  const seen: Record<string, unknown>[] = [];
  await withInvoke(
    (args) => {
      seen.push(args);
      return blockersOf(['sub']);
    },
    async () => {
      const blockers = await fetchStashRenameBlockers('repo', entry);
      assert.deepEqual(blockers, blockersOf(['sub']));
      assert.deepEqual(seen, [{ type: 'stashRenameBlockers', repoId: 'repo', id: 'abc' }]);
    },
  );
  // The zero answer is a value, not an error — the engine's empty list is the good
  // news that the tree cleared itself, and the dialog turns it into 「请重试」.
  await withInvoke(() => blockersOf([]), async () => {
    const cleared = await fetchStashRenameBlockers('repo', entry);
    assert.equal(cleared.pathCount, 0);
    assert.deepEqual(cleared.paths, []);
  });
});

test('runStashRenameAndApply reports the moves on BOTH arms and refreshes either way', async () => {
  const renamed = [
    { from: 'docs/a.md', to: 'docs/a.md.ai-git-conflict' },
    { from: 'sub', to: 'sub.ai-git-conflict' },
  ];

  // Refused again after the moves: the moves still happened, so a dialog that showed
  // only the new refusal would hide files the user now has under different names.
  // And unlike the plain apply's refusal, this arm refreshes — files moved, so every
  // row the panels show about those paths became false.
  const refused: StashRenameApplyDto = {
    renamed,
    outcome: {
      type: 'blocked',
      paths: ['docs/a.md'],
      pathCount: 1,
      truncated: false,
      blockers: blockersOf(['other.md']),
      selector: 'stash@{2}',
    },
  };
  await withInvoke(() => refused, async () => {
    const result = await runStashRenameAndApply('repo', entry, false);
    assert.equal(result.kind, 'blocked');
    if (result.kind !== 'blocked') return;
    assert.deepEqual(result.renamed, renamed);
    // The fresh refusal travels whole: its own blocker list is what the next 「改名」
    // confirmation would quote, so nothing here may reuse the one on screen.
    assert.deepEqual(result.blocked.blockers, blockersOf(['other.md']));
    assert.equal(useStashStore.getState().loadedFor, 'repo');
  });

  // Applied with moves: the toast is the same key+params contract as the plain apply
  // (the verb is what changed, not the reporting), and the moves travel beside it.
  await withInvoke(() => ({ renamed, outcome: { type: 'applied', snapshot: snapshot(), kept: true } }), async () => {
    const result = await runStashRenameAndApply('repo', entry, false);
    assert.equal(result.kind, 'applied');
    if (result.kind !== 'applied') return;
    assert.deepEqual(result.toast, { key: 'stash.applied', count: null, args: { selector: 'stash@{2}' } });
    assert.deepEqual(result.renamed, renamed);
    assert.equal(useStashStore.getState().loadedFor, 'repo');
  });

  // The tree cleared itself between the refusal and the click: the engine runs the
  // refused verb and reports nothing moved, which is why the dialog can close on an
  // ordinary toast instead of holding a report with zero rows.
  await withInvoke(() => ({ renamed: [], outcome: { type: 'applied', snapshot: snapshot(), kept: false } }), async () => {
    const result = await runStashRenameAndApply('repo', entry, true);
    assert.equal(result.kind, 'applied');
    if (result.kind !== 'applied') return;
    assert.deepEqual(result.renamed, []);
    assert.deepEqual(result.toast, { key: 'stash.popped', count: null, args: { selector: 'stash@{2}' } });
  });
});

test('a conflicted apply after a rename keeps the qualified-success copy, not a bare done', async () => {
  // The rename is not a different outcome class: markers still block a commit and the
  // entry still survived, so the producer's conflicted sentence is reused verbatim
  // rather than re-rendered here (DESIGN.md 2.14.1 冲突「不自动丢弃」).
  await withInvoke(
    () => ({
      renamed: [{ from: 'a.md', to: 'a.md.ai-git-conflict' }],
      outcome: { type: 'applied', snapshot: snapshot(), kept: true, conflicts: ['a.md', 'b.md'] },
    }),
    async () => {
      const result = await runStashRenameAndApply('repo', entry, false);
      assert.equal(result.kind, 'applied');
      if (result.kind !== 'applied') return;
      assert.deepEqual(result.toast, { key: 'stash.appliedConflicts', count: 2, args: { selector: 'stash@{2}' } });
    },
  );
});
