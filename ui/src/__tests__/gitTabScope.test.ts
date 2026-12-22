/**
 * Contract guards for DESIGN.md 2.4.1 「单击收窄到该 ref」 and 5.5 「Git / Log 窗口」.
 *
 * Two things this round changed, both invisible to a type-checker:
 *
 * 1. The history window renders one shared three-column body. It used to be two
 *    tabs (Git / Log) and the Git one rendered the branch tree alone, so the view
 *    whose whole point is 「靠树浏览历史」 had no history in it — clicking a row
 *    switched tabs instead of answering. D165 merged the bodies; D217 deleted the
 *    duplicate tab. The `tab === 'git'` absence is asserted so the split cannot
 *    come back, and the pane list is asserted as a set of mounted components
 *    because a future "simplification" is exactly how the list would vanish.
 * 2. A tree row click REPLACES the scope (`focusRef`) while `Branch ⌄` still
 *    accumulates (`toggleBranch`). The two gestures are pinned separately: a row
 *    click reaching `toggleBranch` would leave a previous pin highlighted and the
 *    list answering for a branch no row points at.
 *
 * Source assertions rather than renders: no DOM exists in this harness, and both
 * rules are about which code path the markup opens (same posture as
 * `list-nav-wiring.test.ts`).
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { useLogStore } from '../store/logStore';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

/** Source with comments stripped: the prose above quotes these very symbols. */
function code(source: string): string {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, '');
}

test('logStore.focusRef: one row scopes to exactly one ref, and null is 「follow HEAD」', () => {
  const store = useLogStore.getState();
  store.resetForRepo('scope-repo');
  // Two refs pinned through the menu's additive gesture ...
  store.toggleBranch('local:main');
  store.toggleBranch('local:feature');
  assert.deepEqual(useLogStore.getState().selectedRefs, ['local:main', 'local:feature']);
  // ... collapse to the row that was just clicked, not appended to.
  useLogStore.getState().focusRef('remote:origin/main');
  assert.deepEqual(useLogStore.getState().selectedRefs, ['remote:origin/main']);
  // Idempotent: clicking the row that is already the scope changes nothing.
  useLogStore.getState().focusRef('remote:origin/main');
  assert.deepEqual(useLogStore.getState().selectedRefs, ['remote:origin/main']);
  // The HEAD row is the empty selection, which is the real 「follow HEAD」 answer.
  useLogStore.getState().focusRef(null);
  assert.deepEqual(useLogStore.getState().selectedRefs, []);
});

test('GitLogWindow: the history body mounts the tree, the list and the details beside each other', () => {
  const window = code(read('components', 'log', 'GitLogWindow.tsx'));
  // The duplicate Git tab is gone (D217) and its arm must not return: a
  // `tab === 'git'` body would be the branch-only page again.
  assert.equal(/tab === 'git'/.test(window), false, 'no git-tab body may branch off the shared history body');
  for (const pane of ['<BranchPane />', '<CommitListPane />', '<CommitDetailsPane />']) {
    assert.equal(window.split(pane).length - 1, 1, `${pane} must mount exactly once, in the shared body`);
  }
  // The single-pane tabs keep their full-width body: they have no detail pane.
  assert.match(window, /SINGLE_PANE_TABS\.includes\(tab\)/);
});

test('BranchPane: a tree row click scopes the history in place instead of switching tabs', () => {
  const pane = code(read('components', 'log', 'BranchPane.tsx'));
  // Local, remote and tag rows each name their own ref key — the same key the
  // `Branch ⌄` menu and the log walk resolve, not the dto's oid.
  assert.match(pane, /const refKey = localRefKey\(branch\.name\);/);
  assert.match(pane, /const refKey = remoteRefKey\(remote, branch\.name\);/);
  assert.match(pane, /onClick=\{\(\) => handleRowClick\(tagRefKey\(tag\.name\), tag\.id\)\}/);
  // The local and remote rows scope with the key they built one line up (D178
  // moved their markup into a renderer shared with the folded rows, so the
  // builder and the click are two lines instead of one expression — same key);
  // the row's single click is now `handleRowClick`（spec 4.4 · D187）, and Enter/
  // Space still end in `.click()`（onTreeKeyDown）, so the keyboard keeps this verb.
  assert.equal(/onClick=\{\(\) => handleRowClick\(refKey, branch\.id\)\}/.test(pane), true);
  // The HEAD row is the way back to 「follow HEAD」.
  assert.match(pane, /onClick=\{\(\) => focusRef\(null\)\}/);
  // The additive gesture still belongs to the menu's toggle, and the row must not
  // reach it: a click that accumulated would contradict the single highlighted row.
  assert.equal(/onClick=\{\(\) => toggleBranch/.test(pane), false, 'row clicks must not accumulate refs');
  // The tree is browse-only（D219）: it lost its double-click checkout, so a
  // stray double tap cannot mutate the worktree behind the reader's back.
  assert.equal(/onDoubleClick/.test(pane), false, 'branch rows must not check out on double-click');
});

test('BranchPane: clicking a row under 「选中分支」 reveals the tip without touching the scope', () => {
  const pane = code(read('components', 'log', 'BranchPane.tsx'));
  // 纯函数层（branchOptions.test.ts）已钉住语义表；这里钉 pane 真按表办事：
  // 行的单击走 handleRowClick，先把 effect 求出来再分别询这两个标志。
  assert.match(pane, /branchClickEffect\(/);
  assert.match(pane, /if \(effect\.setScope\)/);
  assert.match(pane, /if \(effect\.revealTip\)/);
  // 对偶契约：默认「筛选」档恒收窄、不定位；「选中」档的收窄来自 updateFilterOnClick。
  assert.match(pane, /const effect = branchClickEffect\(branchOptions\.clickBehavior, branchOptions\.updateFilterOnClick\);/);
  // 效果体也要钉：只钉 `if (effect.revealTip)` 判断头，把分支里的 selectCommit 删掉、
  // 或改成 focusRef，对偶用例仍绿 —— 用例名里的「reveals the tip」只断言了一半。
  // revealTip 分支体内必须有 selectCommit（下面那条钉的）；
  // setScope 分支体内的命名常数是 focusRef，逐字钉在 :109 —— 两条分别是两个效果体的钉子。
  const revealTipBranch = pane.slice(
    pane.indexOf('if (effect.revealTip)'),
    pane.indexOf('if (effect.revealTip)') + 200,
  );
  // 效果体：setScope 分支体内的命名常数必须真的是 focusRef —— 只钉 `if (effect.setScope)`
  // 判断头时，把这一行改成 `toggleBranch(refKey)` 两测全绿，判断头断言形同虚设。
  assert.match(pane, /if \(effect\.setScope\) focusRef\(refKey\);/);
  assert.match(revealTipBranch, /if \(repoId\) void useLogStore\.getState\(\)\.selectCommit\(repoId, tipOid\)/);
  // 负断言只钉 revealTip 臂不产生 scope 变更：`effect.setScope` 那条是永真式（revealTip 臂
  // 排在 setScope 之后，[pane..revealTip 起点] 区间内只可能包含先行的 setScope 语句），
  // 换成盯 revealTip 臂真正能红的约束 —— 该臂内任何 focusRef 都会与 revealTip 的语义冲突。
  assert.ok(!/focusRef/.test(revealTipBranch), 'revealTip branch must not re-focus the scope');
  assert.ok(!/toggleBranch/.test(revealTipBranch), 'revealTip branch must not accumulate');
});
