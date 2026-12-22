/**
 * Unit tests for the partial-staging companion index (TASK-dual-counts §5).
 *
 * These pin what the feature cannot afford to regress:
 * 1. both-sides-only membership — a Map hit is the WHOLE message ("another
 *    half lives in the section you are not looking at"); if one-sided paths
 *    ever entered the Map every row would carry the badge and it would stop
 *    carrying information (§2.1);
 * 2. key discipline with `changeKey` — the join must use the same `path` half
 *    `changeKey` embeds, or one file becomes two unrelated things (§2.4, and
 *    the "Map has exactly ONE key" assertion below is that pin);
 * 3. `None` vs `Some(0)` pass-through — the same lying posture
 *    changeTreeCounts.test.ts pins for the row counts;
 * 4. `partialBadgeText` drops count-less sides entirely and never dresses
 *    absent data as a `+0 -0` sentence;
 * 5. `kind` never splits identity — asserted against the implementation's
 *    actual posture (ChangeKey has no kind field; changeKey formats
 *    stage:path only), not a guess (§5.5);
 * 6. structural pins (fs/regex, posture of module-menu-scope.test.ts): the
 *    badge renders ONLY in the file arm of ChangeTree.tsx; CommitPanel feeds
 *    the snapshot's own `changes` into the index, not keys recovered off the
 *    tree; RollbackDialog's preview tree stays badge-free.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { changeKey, indexPartialPaths, partialBadgeText } from '../changeTreePartial';
import { changeKey as changeTreeChangeKey } from '../changeTree';
import type { ChangeDto } from '../../api/types';

const src = path.resolve(import.meta.dirname, '..', '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const change = (over: Partial<ChangeDto> & { path: string; stage: ChangeDto['stage'] }): ChangeDto => ({
  kind: 'modified',
  removalAllowed: false,
  ...over,
});

test('both sides present -> one Map hit, exactly one key (identity口径 with changeKey)', () => {
  const map = indexPartialPaths([
    change({ path: 'a.rs', stage: 'staged', additions: 1, deletions: 2 }),
    change({ path: 'a.rs', stage: 'unstaged', additions: 3, deletions: 4 }),
    // A one-sided sibling must not add a key: the badge is information only
    // when the OTHER half is invisible to the section on screen.
    change({ path: 'b.rs', stage: 'staged', additions: 1, deletions: 0 }),
  ]);
  assert.equal(map.size, 1);
  assert.deepEqual([...map.keys()], ['a.rs']);
  const sides = map.get('a.rs')!;
  assert.deepEqual(sides.staged, { adds: 1, dels: 2 });
  assert.deepEqual(sides.unstaged, { adds: 3, dels: 4 });
  // The two tree rows of this path are two `changeKey`s; the index key is
  // their shared path half — same field, so the two views cannot drift. Built
  // with the same factory as the rows above: `changeKey` takes a whole row, and
  // a hand-written partial would silently ignore a field the engine adds later.
  assert.equal(changeKey(change({ path: 'a.rs', stage: 'staged' })), 'staged:a.rs');
  assert.equal(changeKey(change({ path: 'a.rs', stage: 'unstaged' })), 'unstaged:a.rs');
});

test('one side only -> no Map hit (this is where the badge gets its meaning)', () => {
  const map = indexPartialPaths([
    change({ path: 'a.rs', stage: 'staged', additions: 1, deletions: 1 }),
    change({ path: 'b.rs', stage: 'unstaged', additions: 1, deletions: 1 }),
  ]);
  assert.equal(map.size, 0);
});

test('untracked rows never count as the other half', () => {
  // Untracked lives in the Unversioned section and has no index half; without
  // the filter a staged edit plus a same-path untracked noise row could fake
  // a "partially staged" claim.
  const map = indexPartialPaths([
    change({ path: 'x.rs', stage: 'staged', additions: 5, deletions: 1 }),
    change({ path: 'x.rs', stage: 'unstaged', kind: 'untracked' }),
  ]);
  assert.equal(map.size, 0);
});

test('None stays undefined and Some(0) stays 0 on both sides', () => {
  const map = indexPartialPaths([
    change({ path: 'a.rs', stage: 'staged' }), // DTO dropped the fields (git refused)
    change({ path: 'a.rs', stage: 'unstaged', additions: 0, deletions: 0 }), // honest zeros
    change({ path: 'c.rs', stage: 'staged', additions: null, deletions: null }), // wire null
    change({ path: 'c.rs', stage: 'unstaged', additions: 2, deletions: null }),
  ]);
  const a = map.get('a.rs')!;
  assert.equal(a.staged!.adds, undefined);
  assert.equal(a.staged!.dels, undefined);
  assert.equal(a.unstaged!.adds, 0, 'Some(0) collapsing to undefined would lose "really none"');
  assert.equal(a.unstaged!.dels, 0);
  const c = map.get('c.rs')!;
  assert.equal(c.staged!.adds, undefined, 'null must not become 0');
  assert.equal(c.unstaged!.adds, 2);
  assert.equal(c.unstaged!.dels, undefined);
});

test('kind does not affect identity (implementation posture: ChangeKey has no kind)', () => {
  // Engine identity is ChangeKey { path, stage } (core/src/domain/change.rs)
  // and changeKey formats `stage:path` only, so a staged rename plus an
  // unstaged modification of the same path is ONE half-and-half file.
  const rename = indexPartialPaths([
    change({ path: 'a.rs', stage: 'staged', kind: 'renamed', additions: 4, deletions: 4 }),
    change({ path: 'a.rs', stage: 'unstaged', kind: 'modified', additions: 1, deletions: 0 }),
  ]);
  assert.equal(rename.size, 1);
  const typeChange = indexPartialPaths([
    change({ path: 'd.rs', stage: 'staged', kind: 'type_changed', additions: 2, deletions: 2 }),
    change({ path: 'd.rs', stage: 'unstaged', kind: 'modified', additions: 1, deletions: 1 }),
  ]);
  assert.equal(typeChange.size, 1);
});

test('re-exported changeKey IS changeTree.ts\'s implementation (no second copy)', () => {
  // §2.4 Option A's invariant: one identity implementation repo-wide. The
  // brief asked for a relocation; disk already had a public `changeKey`, so
  // the re-export is the relocation-free equivalent — this pin makes a future
  // local re-implementation fail here.
  assert.equal(changeKey, changeTreeChangeKey);
});

test('partialBadgeText: missing side drops its line; both missing -> empty; no fabricated zeros', () => {
  const stagedOnly = partialBadgeText({ staged: { adds: 3, dels: 1 } });
  assert.equal(stagedOnly.length, 1);
  assert.equal(stagedOnly[0].key, 'commit.partialStaged');
  assert.deepEqual(stagedOnly[0].options, { adds: 3, dels: 1 });

  const oneCountless = partialBadgeText({
    staged: { adds: undefined, dels: undefined }, // binary half: no honest number
    unstaged: { adds: 2, dels: 7 },
  });
  assert.equal(oneCountless.length, 1, 'a count-less side must not get a line');
  assert.equal(oneCountless[0].key, 'commit.partialUnstaged');

  const bothCountless = partialBadgeText({
    staged: { adds: undefined, dels: undefined },
    unstaged: { adds: null as unknown as number | undefined, dels: undefined },
  });
  assert.deepEqual(bothCountless, [], 'no numbers -> no sentences, ever');
  // The contract is key+params, not sentences — translation lives in the UI.
  assert.equal(partialBadgeText({ staged: { adds: 1, dels: 1 } })[0].key.startsWith('commit.'), true);
});

test('partialBadgeText mirrors the row badge posture when one field of an honest side is nullish', () => {
  // ChangeTree.tsx renders `+{node.adds ?? 0}` for a file with one honest
  // count; the tooltip asks the SAME predicate (sideHasHonestNumber), so both
  // surfaces agree on the same DTO. The engine emits both numbers or neither
  // (one numstat line), so this mixed shape is a hand-made edge, pinned to the
  // documented row posture rather than left undefined.
  const lines = partialBadgeText({ staged: { adds: 4, dels: undefined } });
  assert.deepEqual(lines, [{ key: 'commit.partialStaged', options: { adds: 4, dels: 0 } }]);
});

test('structural: the badge renders ONLY in the file arm of ChangeTree.tsx', () => {
  const tree = read('components', 'commit', 'ChangeTree.tsx');
  const dirArm = tree.slice(tree.indexOf('if (node.isDir) {'), tree.indexOf('const isSelected = node.key'));
  assert.ok(dirArm.length > 100, 'dir arm extraction anchors moved — update this test');
  assert.equal(dirArm.match(/partial/i), null, 'the dir arm grew a partial badge — dirs reuse `indeterminate` instead (§2.2)');
  // Note/ignored/section arms live before the dir arm in renderRow.
  const preDir = tree.slice(tree.indexOf('const renderRow'), tree.indexOf('if (node.isDir) {'));
  assert.ok(preDir.length > 100);
  assert.equal(preDir.match(/partial/i), null, 'note/ignored/section arms must stay badge-free');
  const fileArm = tree.slice(tree.indexOf('const isSelected = node.key'));
  assert.match(fileArm, /partialSides\?\.get\(node\.path\)/, 'render-time lookup lost — markers would go stale under virtualization');
  assert.match(fileArm, /badge=\{PARTIAL_BADGE_GLYPH\}/);
  // Color is never the only channel: both a tooltip `title` and an `ariaLabel`
  // carry the same sentence into the accessibility tree (§2.2可达性).
  assert.match(fileArm, /className="is-modified ag-change-partial"/);
  assert.match(fileArm, /ariaLabel=\{partialHint\}/);
  assert.equal(tree.match(/PARTIAL_BADGE_GLYPH/g)!.length, 2, 'one definition + one render site');
});

test('structural: CommitPanel feeds the snapshot changes into the index; RollbackDialog stays badge-free', () => {
  const panel = read('components', 'commit', 'CommitPanel.tsx');
  // Input discipline (§5.6): the snapshot's own ChangeDto[] (`changes`), not
  // keys recovered from the rendered tree.
  assert.match(panel, /const changes = snapshot\?\.changes \?\? EMPTY_CHANGES;/);
  assert.match(panel, /useMemo\(\(\) => indexPartialPaths\(changes\), \[changes\]\)/);
  assert.match(panel, /partialSides=\{partialSides\}/);
  // The index is a snapshot-derived fact, so `sections` (tree-rebuilt state)
  // must not leak into its dependency or argument.
  const wiring = panel.slice(panel.indexOf('indexPartialPaths(changes)'), panel.indexOf('indexPartialPaths(changes)') + 160);
  assert.ok(wiring.length >= 160);
  assert.equal(wiring.match(/sections/), null, 'the partial index must not depend on tree shape');
  // RollbackDialog renders an immutable rollback preview — no live stage
  // state, so its <ChangeTree> must not claim "partially staged".
  const rollback = read('components', 'commit', 'RollbackDialog.tsx');
  assert.equal(rollback.match(/partialSides/), null);
  // §2.4: this module carries no second identity implementation.
  const mod = read('lib', 'changeTreePartial.ts');
  assert.match(mod, /export \{ changeKey \} from '\.\/changeTree';/);
  assert.equal(mod.match(/\$\{change\.stage\}/), null, 'a local stage:path concatenation would be the second implementation §2.4-B forbids');
});

test('structural: the two new locale keys exist in BOTH locales and interpolate instead of baking numbers', () => {
  // Split filename parts and join them at runtime: the check-i18n key scanner
  // reads every dotted quoted literal (comments included) as a catalog
  // reference, and a filename is not one.
  const locale = read('i18n', 'locales', ['commit', 'ts'].join('.'));
  for (const key of ['partialStaged', 'partialUnstaged']) {
    const lines = locale.split('\n').filter((line) => line.includes(`${key}:`));
    // 9 locales since the locale sweep; each carries the key exactly once.
    assert.equal(lines.length, 9, `${key} must appear exactly once per locale`);
    for (const line of lines) {
      assert.match(line, /\{\{adds\}\}/);
      assert.match(line, /\{\{dels\}\}/);
      // No baked digits in the copy itself (placeholders excluded): counts
      // arrive only as parameters (§3). Match either quote style — the hand
      // blocks use single quotes, the generated ones double.
      const value = line.match(/:\s*["'](.*)["']\s*,?\s*$/)?.[1] ?? '';
      assert.ok(value.length > 0, `${key}: unrecognized row shape: ${line.slice(0, 60)}`);
      assert.equal(value.replace(/\{\{[a-z]+\}\}/gi, '').match(/\d/), null, `${key} bakes an example number into the copy`);
    }
  }
});
