/**
 * `lib/branchOptions.ts` 的纯逻辑测试：无 DOM，直接在 harness 里断言
 * 点击语义真值表与菜单构建（DESIGN.md 2.4.1 · D187）。
 *
 * 点击语义表是用户裁定：选中 = 只定位、不改范围；勾选「更新分支筛选器」才同时收窄。
 * `filter` 档下勾选态被忽略（选中/筛选互斥由 radio 态表达，勾选只对 select 档有意义），
 * 所以 filter 档的行必须逐字保持“只收窄、不跳提交”——今天 `focusRef` 的行为，老用户无感。
 */
import assert from 'node:assert/strict';
import test from 'node:test';
import type { MenuEntry, MenuItemEntry } from '../../components/common/ContextMenu';
import { branchClickEffect, buildBranchOptionsMenu, DEFAULT_BRANCH_OPTIONS, normalizeBranchOptions } from '../branchOptions';
import type { BranchOptions, BranchOptionsMenuInput } from '../branchOptions';

test('click semantics: the filter mode always narrows and never jumps (user ruling)', () => {
  // 今天的点击 == filter 档，必须逐字保持“只收窄、不跳提交”
  assert.deepEqual(branchClickEffect('filter', true), { setScope: true, revealTip: false });
  // 勾选被忽略
  assert.deepEqual(branchClickEffect('filter', false), { setScope: true, revealTip: false });
});

test('click semantics: the select mode jumps, and narrows only when checked', () => {
  assert.deepEqual(branchClickEffect('select', false), { setScope: false, revealTip: true });
  assert.deepEqual(branchClickEffect('select', true), { setScope: true, revealTip: true });
});

test('normalize: type-corrupt stored values fall back to defaults per field (upgrade-proof)', () => {
  // probe 症结：`??` 只拦 null/undefined，`showTags:'junk'` 这种类型损坏会原样穿过
  // normalize，落进类型化状态后被每次 patch 的 re-normalize 自我增殖。三个布尔必须
  // 与 clickBehavior 的字面量校验同一意图——只有真布尔才放行（`0`、`'no'`、`'yes'` 一律回默认）。
  const junk = normalizeBranchOptions({
    clickBehavior: 'teleport',
    showTags: 'yes',
    updateFilterOnClick: 0,
    groupByFolder: 'no',
  } as unknown as Partial<BranchOptions>);
  assert.deepEqual(junk, {
    clickBehavior: 'filter',
    showTags: true,
    updateFilterOnClick: true,
    groupByFolder: true,
  });
  // 真布尔仍逐字段放行（缺键/显式 null 才回默认）：类型损坏的对称性由 `=== true` 反证
  const good = normalizeBranchOptions({
    clickBehavior: 'select',
    showTags: false,
    updateFilterOnClick: false,
    groupByFolder: false,
  });
  assert.deepEqual(good, {
    clickBehavior: 'select',
    showTags: false,
    updateFilterOnClick: false,
    groupByFolder: false,
  });
});

// 菜单构建（DESIGN.md 2.4.1 · D187）：分支面板左栏 ⚙ 打开的五项选项菜单。
// 无 DOM：直接断言 buildBranchOptionsMenu 返回的快照；译文由假 t 原样透传。
const t = (k: string) => k;

// 房子里的三类小 helper（照 branchMenu.test.ts:75-82 抄）：
// itemsOf 先做 type guard 收紧成 MenuItemEntry，byId 先断言存在再返回——
// 丢了/改了 id 会红，而不是 `assert.equal(undefined, undefined)` 的假通过（Review 第 9 条）。
const itemsOf = (entries: MenuEntry[]): MenuItemEntry[] =>
  entries.filter((entry): entry is MenuItemEntry => entry.type === 'item');
const byId = (entries: MenuEntry[], id: string): MenuItemEntry => {
  const found = itemsOf(entries).find((entry) => entry.id === id);
  assert.ok(found, `menu has no item '${id}'`);
  return found;
};
/** 分隔用 ─ 占位整表拍死顺序——只按 type 过滤数个数，分隔挪到 show-tags 后面也能过（Review 第 2 条）。 */
const shape = (entries: MenuEntry[]): string[] =>
  entries.map((entry) => (entry.type === 'separator' ? '─' : entry.id));

/**
 * 统一输入工厂：每次调用记一份 onPatch 载荷与 onNavigateToHead 次数。
 * 两个回调若只是 `() => {}`，点下去不持久化/不导航的菜单照样「绿灯通过」（Review 第 7 条）。
 */
const menuOf = (over: Partial<BranchOptionsMenuInput> = {}) => {
  const patches: Partial<BranchOptions>[] = [];
  // 照 branchMenu.test.ts 的 calls 姿势：数推入的条目数即调用次数（值是闭包内的 live 引用）
  const navigations: string[] = [];
  const menu = buildBranchOptionsMenu({
    t,
    options: DEFAULT_BRANCH_OPTIONS,
    readOnly: false,
    headAvailable: true,
    onPatch: (patch) => patches.push(patch),
    onNavigateToHead: () => navigations.push('navigate-head'),
    ...over,
  });
  return { menu, patches, navigations };
};

test('menu: five items + one separator, in the pinned order (DESIGN.md 2.4.1 · D187)', () => {
  const { menu } = menuOf();
  // 分隔无 id，用 ─ 占位整条链拍死：分隔必须插在 navigate-head 与 group 之间；
  // 挪到 show-tags 后、或夹在别处，这条链立刻变。
  assert.deepEqual(shape(menu), ['click', 'update-filter', 'navigate-head', '─', 'group', 'show-tags']);
});

test('menu: every label carries the branch. key family so check-i18n can resolve them', () => {
  const { menu } = menuOf();
  // check-i18n 只报「解析不出」的 key，从不报「没人用」——假 t 又是恒等函数，
  // 所以前缀必须逐字钉死，否则全部 key 都能带着岔品上线（Review 第 6 条）。
  assert.equal(byId(menu, 'click').label, 'branch.clickWhenHeader');
  assert.equal(byId(menu, 'update-filter').label, 'branch.updateFilterOnClick');
  assert.equal(byId(menu, 'navigate-head').label, 'branch.navigateToHead');
  assert.equal(byId(menu, 'group').label, 'branch.groupByFolder');
  assert.equal(byId(menu, 'show-tags').label, 'branch.showTags');
  const kids = byId(menu, 'click').children ?? [];
  assert.equal(byId(kids, 'click-select').label, 'branch.clickSelect');
  assert.equal(byId(kids, 'click-filter').label, 'branch.clickFilter');
});

test('menu: the click item hosts a two-child radio flyout and never fires onSelect itself', () => {
  // 子菜单挂在「点击时」上，且父项无 onSelect（ContextMenu 的契约：带 children 的项永不触发 onSelect）
  const { menu } = menuOf();
  const kids = byId(menu, 'click').children ?? [];
  assert.equal(itemsOf(kids).length, 2, '飞被子菜单恰有两条 radio');
  assert.equal(byId(menu, 'click').onSelect, undefined);
});

test('menu: the click radio is exclusive — each behaviour checks exactly one child', () => {
  // 只数 children.length === 2 钉不住互斥：把两个 checked 的真值换一换照样过。
  // 必须两端都对死——filter 档亮「筛选」灭「选中」，select 档反过来（Review 第 8 条）。
  const filterMode = menuOf().menu;
  const selectMode = menuOf({ options: { ...DEFAULT_BRANCH_OPTIONS, clickBehavior: 'select' } }).menu;
  const kidsOf = (menu: MenuEntry[]) => byId(menu, 'click').children ?? [];
  assert.equal(byId(kidsOf(filterMode), 'click-filter').checked, true);
  assert.equal(byId(kidsOf(filterMode), 'click-select').checked, false);
  assert.equal(byId(kidsOf(selectMode), 'click-select').checked, true);
  assert.equal(byId(kidsOf(selectMode), 'click-filter').checked, false);
});

test('menu: under the default filter behaviour the update-filter toggle is disabled with a reason (not hidden)', () => {
  // filter 档（= 默认）下「更新分支筛选器」灰显并给理由（不是隐藏）
  const { menu } = menuOf();
  assert.equal(byId(menu, 'update-filter').disabled, true);
  assert.equal(byId(menu, 'update-filter').hint, 'branch.updateFilterDisabledHint');
});

test('menu: in a detached window all five writable entries are disabled with the same hint, the navigate verb stays live (Review Focus 4)', () => {
  // detached：两个 radio 子项 + 三个开关——一共五项——全部 disabled + 同一条 hint，
  // 因为存储写入会静默蒸发（lib/storage.ts 的写门）；navigate 动词是只读窗唯一活口。
  // 旧文案把「三项开关」挂在嘴上，漏了那两个 radio 子项，灰掉它们才算真只读（Review 第 3/4 条）。
  const { menu } = menuOf({ readOnly: true });
  const kids = byId(menu, 'click').children ?? [];
  for (const id of ['click-select', 'click-filter', 'update-filter', 'group', 'show-tags']) {
    const entry = id === 'click-select' || id === 'click-filter' ? byId(kids, id) : byId(menu, id);
    assert.equal(entry.disabled, true, `readOnly must disable '${id}'`);
    assert.equal(entry.hint, 'branch.readOnlyInDetached', `readOnly hint on '${id}'`);
  }
  assert.equal(byId(menu, 'navigate-head').disabled, false, 'navigate 动词在 detached 里仍可用');
});

test('menu: with no checked-out branch the navigate verb is disabled with its own reason', () => {
  // detached HEAD 没有 HEAD 分支可导航：灰显 + 专属理由（不是 readOnlyInDetached 那句）
  const { menu } = menuOf({ headAvailable: false });
  const verb = byId(menu, 'navigate-head');
  assert.equal(verb.disabled, true);
  assert.equal(verb.hint, 'branch.navigateHeadNoHead');
});

test('menu: each toggle persists its exact patch and the navigate verb fires once', () => {
  // onPatch 配 `() => {}`、onNavigateToHead 配 `() => {}`，会让「灰掉一切、什么都不写」
  // 的菜单绿灯通过——载荷必须真的收进来逐条断言（Review 第 7 条）。
  const { menu, patches, navigations } = menuOf();
  byId(menu, 'group').onSelect?.();
  byId(menu, 'show-tags').onSelect?.();
  byId(menu, 'update-filter').onSelect?.();
  byId(byId(menu, 'click').children ?? [], 'click-select').onSelect?.();
  byId(menu, 'navigate-head').onSelect?.();
  // 默认值全是 true，翻转后各字段变 false；radio 子项只谈 clickBehavior，是一次纯选中、不碰别的偏好
  assert.deepEqual(patches, [
    { groupByFolder: false },
    { showTags: false },
    { updateFilterOnClick: false },
    { clickBehavior: 'select' },
  ]);
  assert.deepEqual(navigations, ['navigate-head'], 'navigate-head 恰好点了一次 onNavigateToHead');
});
