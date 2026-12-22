/**
 * Contract guards for DESIGN.md 2.4.1's branch tree, in the three halves this
 * round sharpened:
 *
 * 1. **Scoped ≠ selected.** A row that is the current scope is painted narrower
 *    (`is-scoped` beside the existing `is-filtered` stripe). The HEAD row is
 *    deliberately excluded: it stands for 「follow HEAD」, so "unscoped" is its
 *    meaning rather than a weaker form of being scoped — a class there would make
 *    the pane claim the whole history is one narrow ref.
 * 2. **One tab stop, arrow-walkable tree.** The scroll box is the `role="tree"`
 *    with `data-ag-row-nav` (the shared ring in styles/list-nav.css), and every
 *    navigable row is a `treeitem` addressed through `aria-activedescendant`. No
 *    row may take a `tabIndex`: that turns a 40-row tree back into 40 tab presses,
 *    and DESIGN 2.12.8 asks for Tab between *panes*.
 * 3. **`Enter` presses the row, it does not re-implement it.** Activation has to
 *    end in `click()`, because a second copy of 「收窄到该 ref」/「折叠这一组」 is how
 *    the pointer and the keyboard drift apart. For the same reason the drag payload
 *    is a private MIME type (a `text/plain` ref key would paste into an editor).
 *
 * Source assertions rather than renders (same posture as gitTabScope /
 * list-nav-wiring): no DOM exists in this harness, and every rule above is about
 * which code path the markup opens.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const pane = read('components', 'log', 'BranchPane.tsx');

/** Source with comments stripped: the prose explains these very symbols. */
const markup = pane
  .replace(/\/\*[\s\S]*?\*\//g, '')
  .replace(/^\s*\/\/.*$/gm, '')
  .replace(/\{\/\*[\s\S]*?\*\/\}/g, '');

/** The source between two anchors — the JSX block one rule is about. */
function between(source: string, start: string, end: string): string {
  const from = source.indexOf(start);
  assert.ok(from >= 0, `${start} not found`);
  const to = source.indexOf(end, from + start.length);
  assert.ok(to > from, `${start} … ${end} block unterminated`);
  return source.slice(from, to);
}

const tree = between(markup, 'className="ag-branch-scroll"', 'ag-branch-head-row');
const head = between(markup, 'ag-branch-head-row', 'ag-branch-section');
const keys = between(markup, 'const onTreeKeyDown', 'const onTreeRowClick');

test('BranchPane: the tree scroll box is the tree role and its single tab stop', () => {
  assert.match(tree, /role="tree"/);
  assert.match(tree, /tabIndex=\{0\}/);
  // The attribute styles/list-nav.css scopes the shared inset focus ring by.
  assert.match(tree, /data-ag-row-nav=""/);
  assert.match(tree, /aria-activedescendant=\{activeRowId \?\? undefined\}/);
  assert.match(tree, /onKeyDown=\{onTreeKeyDown\}/);
  // A tree needs a name, and the pane's own tab label is that name.
  assert.match(tree, /aria-label=\{t\('log\.branch'\)\}/);
});

test('BranchPane: every navigable row is a treeitem and no row is a tab stop', () => {
  // HEAD, the three section headers, a branch-name folder, a local branch, a
  // remote name, a remote branch and a tag — nine destinations, one of each kind
  // of markup site (D178 added the folder row).
  assert.equal(markup.match(/data-ag-nav-row=""/g)?.length, 9, 'every destination is marked');
  assert.equal(markup.match(/role="treeitem"/g)?.length, 9, 'every destination names its role');
  // One Tab press per pane: the container is the only tab stop. The three section
  // headers are real <button>s, so each one is explicitly taken out of the tab
  // sequence — a tree whose sections are tab stops is a tree you tab through.
  assert.equal(markup.match(/tabIndex=\{0\}/g)?.length, 1, 'the container is the tab stop');
  assert.equal(markup.match(/tabIndex=\{-1\}/g)?.length, 4, 'the three section buttons and a folder title are not');
});

test('BranchPane: nesting levels come from one named constant plus fold depth', () => {
  assert.match(markup, /const TREE_LEVEL = \{ section: 1, ref: 2, remoteRef: 3 \} as const;/);
  const level = (name: string) =>
    markup.match(new RegExp(`aria-level=\\{TREE_LEVEL\\.${name}\\}`, 'g'))?.length ?? 0;
  // HEAD + Local/Remote/Tags headers.
  assert.equal(level('section'), 4);
  // Two rows still sit exactly one step under a header and cannot sit anywhere
  // else: a remote *name* (branches fold below it) and a tag (tags have no
  // slashes). Every branch row is now a base plus the depth the fold put it at
  // (D178), because the same renderer draws it at the top level and in a folder.
  assert.equal(level('ref'), 2);
  // …while every remote branch is drawn by the folder-aware renderer, so not one
  // of them keeps a fixed level: a bare `TREE_LEVEL.remoteRef` would be a row that
  // claims the same depth however deep the fold put it.
  assert.equal(level('remoteRef'), 0);
  assert.match(markup, /aria-level=\{TREE_LEVEL\.ref \+ depth\}/);
  assert.match(markup, /aria-level=\{TREE_LEVEL\.remoteRef \+ depth\}/);
  // A folder reports the section base it was handed plus its own depth, so a
  // nested folder is announced one level deeper than the one around it.
  assert.match(markup, /aria-level=\{levelBase \+ depth\}/);
  assert.ok(!/aria-level=\{\d/.test(markup), 'no bare level literals');
});

test('BranchPane: is-scoped follows the selection, and HEAD is never scoped', () => {
  // One predicate per row, both classes in the same conditional: a second
  // `? 'is-scoped' : ''` clause would be a second answer to "is this row scoped".
  assert.equal(markup.match(/is-filtered is-scoped/g)?.length, 3, 'local, remote and tag rows');
  assert.ok(!/is-scoped/.test(head), 'HEAD stands for 「follow HEAD」, it is not a narrowed ref');
  // …but it IS the selection while nothing is scoped.
  assert.match(head, /aria-selected=\{selectedRefs\.length === 0\}/);
  // The predicate is the store's selection read through the row's own ref key.
  for (const builder of [
    /const refKey = localRefKey\(branch\.name\);/,
    /const refKey = remoteRefKey\(remote, branch\.name\);/,
    /const refKey = tagRefKey\(tag\.name\);/,
  ]) {
    assert.match(markup, builder);
  }
  assert.equal(markup.match(/selectedRefs\.includes\(refKey\)/g)?.length, 3);
});

test('BranchPane: groupByFolder or showTags toggling re-renders the memo that reads it', () => {
  // 每个 preference 读出处都必须是 useMemo 的依赖：偏好是 memo 体内的分支条件，
  // 漏掉依赖会让切开关后留下一份陈旧的树（远端区尤其危险，源文本测试摸不到
  // 运行期，只能钉在依赖数组上）。三个 memo 的依赖数组全量钉住。
  assert.match(markup, /\[branchTree\?\.remotes, query, branchOptions\.groupByFolder\]/);
  assert.match(markup, /\[local, branchOptions\.groupByFolder, localLeafRows\]/);
  assert.match(markup, /\[branchTree\?\.tags, query, branchOptions\.showTags\]/);
});

test('BranchPane: the groupByFolder gates hand renderNodes folded trees or flat leaves', () => {
  // 两处平铺闸按 branchOptions.groupByFolder 抉择喂给 renderNodes 的树形状
  // （localTree 与 remotesFiltered 的 `tree:`）。依赖数组上面那条只钉「偏好是依赖」，
  // 这两条钉的是「三元本身」：真分支 foldBranches、假分支一列扁平叶子。任意一条
  // 翻成常量（恒 fold 或恒平铺）这里就转红 —— 变异证据见 report。
  // localTree 那条带 `\(\s*` 左锚（真源是 `() => (branchOptions…`）：不带锚时取反成
  // `!branchOptions.groupByFolder` 两测全绿，锚住 `(` 让取反字符插不进匹配段。
  assert.match(markup, /\(\s*branchOptions\.groupByFolder \? foldBranches\(local, \(branch\) => branch\.name\) : localLeafRows/);
  assert.match(
    markup,
    /tree: branchOptions\.groupByFolder\s*\?\s*foldBranches\(branches, \(branch\) => branch\.name\)\s*:\s*branches\.map\(\(branch\) => \(\{ kind: 'leaf' as const, name: branch\.name, branch \}\)\)/,
  );
});

test('BranchPane: the showTags gates empty the tag rows and hide the whole section when off', () => {
  // showTags 关时 tags memo 直接 []（tag 不进 matchesBranch，搜索命中数与可见行
  // 一致），Tags 整段 section（含折叠头）不渲染，搜索框承诺也退回「分支」。三条
  // 是同一偏好的三处闸，每条翻成常量这里就转红 —— 变异证据见 report。
  // 三条都补左锚，让「取反」变异（`!showTags` / `!groupByFolder`）也红：tags memo 锚
  // `() => (`、Tags 整段锚 `{`，否则 `!` 插在布尔前匹配段照旧、两测全绿（实测）。
  assert.match(markup, /\(\)\s*=>\s*\(\s*branchOptions\.showTags \? \(branchTree\?\.tags \?\? \[\]\)\.filter\(\(tag\) => matchesBranch\(tag\.name, query\)\) : \[\]/);
  assert.match(markup, /\{\s*branchOptions\.showTags \? \(\s*<div className="ag-branch-section">/);
  assert.match(markup, /placeholder=\{t\(branchOptions\.showTags \? 'log\.branchSearch' : 'branch\.branchSearch'\)\}/);
});

test('BranchPane: the keyboard walks every row and presses the row itself', () => {
  for (const key of [
    "case 'ArrowDown':",
    "case 'ArrowUp':",
    "case 'ArrowRight':",
    "case 'ArrowLeft':",
    "case 'Home':",
    "case 'End':",
    "case 'Enter':",
    "case ' ':", // Space, the second activation key
  ]) {
    assert.ok(keys.includes(key), `${key} not handled`);
  }
  // Activation is the row's own click — three of them: open a section, close a
  // section, and run the row's verb.
  assert.equal(keys.match(/\.click\(\)/g)?.length, 3);
  // None of the row verbs may be re-derived here.
  assert.ok(
    !/focusRef|toggleBranch|checkout\(|setLocalOpen|setRemotesOpen|setTagsOpen/.test(keys),
    'the keyboard must press the row instead of re-implementing it',
  );
  // Only the keys it answers are claimed; anything else stays with the platform.
  assert.match(keys, /default:[\s\S]*?return;/);
});

test('BranchPane: the pointer parks the highlight, and a vanished row clears it', () => {
  assert.match(markup, /onClickCapture=\{onTreeRowClick\}/);
  assert.match(markup, /closest<HTMLElement>\('\[data-ag-nav-row\]'\)/);
  assert.match(markup, /setActiveRowId\(row\.id\)/);
  // A fold or a filter can delete the highlighted row; `aria-activedescendant`
  // must not keep naming it, and the next arrow key starts from the top.
  assert.match(markup, /if \(!navRows\(\)\.some\(\(row\) => row\.id === activeRowId\)\) setActiveRowId\(null\)/);
});

test('BranchPane: ref rows are drag sources under a private MIME type', () => {
  // The payload type is owned by lib/refDrag, not redeclared here: the drop target
  // in CommitListPane imports the same constant, so the two halves cannot drift.
  assert.match(markup, /import \{ REF_DRAG_MIME \} from '\.\.\/\.\.\/lib\/refDrag';/);
  assert.match(markup, /transfer\.setData\(REF_DRAG_MIME, refKey\)/);
  // Copy only: the drag narrows a view, it never moves a ref.
  assert.match(markup, /transfer\.effectAllowed = 'copy';/);
  // A `text/plain` key would paste as meaningless text into any editor.
  assert.ok(!/text\/plain/.test(markup));
  assert.equal(
    markup.match(/onDragStart=\{\(event\) => onRefDragStart\(event, refKey\)\}/g)?.length,
    3,
    'local, remote and tag rows',
  );
  assert.equal(markup.match(/\r?\n\s+draggable\r?\n/g)?.length, 3, 'only ref rows are draggable');
  assert.ok(!/draggable/.test(head), 'HEAD names no ref a walk could start from');
});

test('BranchPane: a row click still scopes in place and never accumulates', () => {
  // 2.4.1: one click replaces the scope, and each row names its own ref key. The
  // builders are spelled at the click site on purpose — gitTabScope.test.ts pins
  // those lines, and the row id reuses the same key through `refKey`.
  // Local and remote rows scope with the `refKey` they built at the top of their
  // renderer (D178 moved their markup out of the section's map, so the builder and
  // the click are two lines rather than one expression — the same key either way).
  // The click verb is now `handleRowClick`（spec 4.4 · D187）; keyboard Enter/Space
  // still end in `.click()`（onTreeKeyDown）, so the row's onClick IS the keyboard
  // semantic and the two cannot drift.
  assert.equal(markup.match(/onClick=\{\(\) => handleRowClick\(refKey, branch\.id\)\}/g)?.length, 2);
  assert.match(markup, /onClick=\{\(\) => handleRowClick\(tagRefKey\(tag\.name\), tag\.id\)\}/);
  assert.match(markup, /onClick=\{\(\) => focusRef\(null\)\}/);
  assert.equal(/onClick=\{\(\) => toggleBranch/.test(pane), false, 'row clicks must not accumulate refs');
  // The tree carries no mutation verb at all（D219）: the double-clicks that used
  // to sit on these rows checked a branch out behind a browse gesture — an
  // accidental double tap hit the blocked-checkout dialog. Checkout lives in the
  // context menus and the Branch ⌄ picker; a row here only reads.
  assert.ok(!/onDoubleClick/.test(markup), 'branch-tree rows must never mutate on double-click');
});

test('the two branch-head entry points both hand selectCommit a tip OID, never a branch name', () => {
  // 分支名过不了 core/src/domain/ids.rs:137 的长度校验，详情面板只会报 invalid_oid。
  const headMenu = between(pane, "id: 'show-head'", "id: 'copy-head'");
  assert.match(headMenu, /selectCommit\(repoId \?\? '', currentHeadId\)/);
  // 负断言只该抓住「把 currentHead 当成 OID 喂进去」这种回归：`currentHead` 后跟
  // 非标识符字符（`、空格或 `&&`）才说明它占的是实参位；`currentHeadId` 会被
  // 前瞻排除，不会误伤。旧写法 `currentHead\)` 要求名称后紧跟右括号，把
  // `currentHead && void …` / `currentHead )` 这些真实坏代码全放走了，形同虚设。
  assert.doesNotMatch(headMenu, /selectCommit\(repoId \?\? '', currentHead(?![A-Za-z0-9_])/);
});
