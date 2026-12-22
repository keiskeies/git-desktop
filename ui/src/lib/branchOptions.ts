/**
 * 分支面板选项——纯逻辑模块（spec 4.4·D187「分支面板选项菜单」）。
 *
 * 无 React、无 store：偏好形状、读盘合并、点击语义表、菜单构建全在这里，
 * 所以点击语义那张真值表能在无 DOM 的 harness 里直接断言。落盘在 store
 * 层（`store/branchOptions.ts`，Task 4），本模块只定义「读盘后长什么样」。
 *
 * 四个偏好：`clickBehavior`（选中 / 筛选）、`updateFilterOnClick`（点击时是否
 * 收窄日志范围）、`groupByFolder`（按目录分组）、`showTags`（显示标签）。
 * 落盘键 `ai-git.branchOptions` 是**新键**，不塞进 `ai-git.logOptions`
 * （spec 4.4：后者在 logStore 的三处 writeJson 各自全量重写整包，混进去会让
 * 提交列表面板写掉分支偏好）。全局作用域（同 logOptions）——显示方式不是
 * 仓库内容。读取按 logStore 的既有姿势逐字段回默认（DESIGN.md 2.4.1；
 * D128 的「损坏即提示重置」由设置文档独担，面板偏好静默回默认）。
 *
 * 「在日志中导航到分支 Head」用的 tip OID 由宿主（BranchPane）持有并穿过
 * `onNavigateToHead`，本模块只需 `headAvailable: boolean` 判定可不可点
 * （spec 4.4：detached HEAD 没有当前分支可导航）。
 */

import { item, separator, type MenuEntry } from '../components/common/ContextMenu';
import type { BranchMenuTranslator } from './branchMenu';

/**
 * 分支点击的两档之一。`select` 定位到该分支 tip、不改日志范围；
 * `filter` 收窄日志范围（今天的 `focusRef` 行为，DESIGN.md D187 判断 1）。
 */
export type BranchClickBehavior = 'select' | 'filter';

/** 分支面板的持久化偏好形状（spec 4.4 表格的四项）。 */
export interface BranchOptions {
  clickBehavior: BranchClickBehavior;
  updateFilterOnClick: boolean;
  groupByFolder: boolean;
  showTags: boolean;
}

/** 落盘键：新键，独立于 `ai-git.logOptions`（spec 4.4：混包会让提交列表写掉分支偏好）。 */
export const BRANCH_OPTIONS_KEY = 'ai-git.branchOptions';

/**
 * 出厂默认。四条都与 spec 4.4 的「默认值不变，老用户无感」对齐：
 * - `clickBehavior: 'filter'` —— 今天的点击行为（`focusRef`）就是「筛选」档，
 *   默认必须保持，否则老用户一次升级后点击语义就变了；
 * - `updateFilterOnClick: true` —— 默认「筛选」档下它恒生效（过滤档忽略勾选态，
 *   见 `branchClickEffect`），默认置 true 保持该档行为完整；
 * - `groupByFolder: true` —— D178 发布的行为（按 `/` 折成树）就是默认开；
 * - `showTags: true` —— 今天 tag 区永远渲染（spec 4.4 判断 3）。
 */
export const DEFAULT_BRANCH_OPTIONS: BranchOptions = {
  clickBehavior: 'filter',
  updateFilterOnClick: true,
  groupByFolder: true,
  showTags: true,
};

/**
 * 读盘后的逐字段合并（照 `store/logStore.ts` loadOptions 的姿势）。
 * `clickBehavior` 必须是两个字面量之一，损坏值（如 `'teleport'`）回默认——
 * 不能 `??` 了事：损坏的是值而不是缺键。
 *
 * 三个布尔同理，也只能收真布尔：`??` 只拦 null/undefined，`showTags: 'junk'`
 * 这类类型损坏会原样穿过、落进类型化状态，并被随后的每次 patch 重存
 * （`normalize({...current, ...patch})` 又放它过关）——自我增殖。所以逐字段
 * 用 `typeof === 'boolean'` 把关：伪值/字符串/数字一律回默认，与 `clickBehavior`
 * 的字面量校验同一意图（probe 验证：`{"showTags":"junk","groupByFolder":null}`
 * 读盘后前者幸存、后者正确回默认的病灶，正是 `??` + 布尔）。 */
export function normalizeBranchOptions(stored: Partial<BranchOptions>): BranchOptions {
  return {
    clickBehavior: stored.clickBehavior === 'select' ? 'select' : stored.clickBehavior === 'filter' ? 'filter' : DEFAULT_BRANCH_OPTIONS.clickBehavior,
    updateFilterOnClick: typeof stored.updateFilterOnClick === 'boolean' ? stored.updateFilterOnClick : DEFAULT_BRANCH_OPTIONS.updateFilterOnClick,
    groupByFolder: typeof stored.groupByFolder === 'boolean' ? stored.groupByFolder : DEFAULT_BRANCH_OPTIONS.groupByFolder,
    showTags: typeof stored.showTags === 'boolean' ? stored.showTags : DEFAULT_BRANCH_OPTIONS.showTags,
  };
}

/** 一次分支点击的两条事实：是否收窄日志范围、是否定位到该分支 tip。 */
export interface BranchClickEffect {
  setScope: boolean;
  revealTip: boolean;
}

/**
 * 点击语义真值表（spec 4.4 判断 1，用户裁定「选中=定位不改范围，勾选=同时收窄」）。
 * `filter` 档恒收窄且不定位——勾选态被忽略，因为选中/筛选互斥由菜单的 radio 态
 * 表达，`updateFilterOnClick` 只对 `select` 档有意义。
 */
export function branchClickEffect(clickBehavior: BranchClickBehavior, updateFilterOnClick: boolean): BranchClickEffect {
  if (clickBehavior === 'select') {
    return { setScope: updateFilterOnClick, revealTip: true };
  }
  return { setScope: true, revealTip: false };
}

/** 构建选项菜单所需的上下文；全是宿主（BranchPane）手里已有的量。 */
export interface BranchOptionsMenuInput {
  /** `useTranslation` 的 `t`，译文在 build 时注入（与 branchMenu.ts 同形）。 */
  t: BranchMenuTranslator;
  options: BranchOptions;
  /** detached 独立窗口：存储写入会静默丢弃，开关只读（spec 4.4 判断 4）。 */
  readOnly: boolean;
  /** 是否检出某个分支（`currentHeadId !== null`）；detached HEAD 时无 head 可导航。 */
  headAvailable: boolean;
  /** 单项翻转后的偏好补丁。 */
  onPatch: (patch: Partial<BranchOptions>) => void;
  /** 导航到当前 HEAD 分支的 tip（OID 由宿主闭包持有，spec 4.4）。 */
  onNavigateToHead: () => void;
}

/**
 * 分支面板左栏 ⚙ 的选项菜单（DESIGN.md 2.4.1 · D187），五项：
 * 点击时▸（子菜单）/ 更新分支筛选器 / 在日志中导航到分支 Head /
 * 按目录分组 / 显示标签，`navigate-head` 与 `group` 之间插一条分隔。
 *
 * ContextMenu 的契约：带 `children` 的项是飞被子菜单、**永不触发自身的
 * `onSelect`**（components/common/ContextMenu.tsx run()），所以 `click` 项
 * 只挂 children，不挂 onSelect。子项互斥表达为 radio（`checked` 二选一），
 * 三个布尔开关表达为 ✓ 态。
 *
 * 禁用与 hint 的 ladder：
 * - `update-filter` 在 `clickBehavior === 'filter'` 时置灰 + 理由，因为筛选档
 *   忽略勾选态（spec 4.4 判断 1），该项对它没有意义——置灰而不是隐藏，
 *   用户在勾选后切换过来时才不会看到状态凭空消失；
 * - `readOnly`（detached）时**五个可写条目**（两个互斥的「点击时」子项 + 更新筛选器 +
 *   分组 + 标签）一律置灰 + 同一句 hint（存储写入会静默蒸发，
 *   见 spec 4.4 判断 4 / lib/storage.ts 的写门），导航动词不受影响；
 * - `navigate-head` 在 `headAvailable === false`（detached HEAD）时置灰 +
 *   专属理由，否则调用 `onNavigateToHead`。
 */
export function buildBranchOptionsMenu(input: BranchOptionsMenuInput): MenuEntry[] {
  const { t, options, readOnly, headAvailable } = input;
  const clickChildren: MenuEntry[] = [
    item({
      id: 'click-select',
      label: t('branch.clickSelect'),
      checked: options.clickBehavior === 'select',
      disabled: readOnly,
      hint: readOnly ? t('branch.readOnlyInDetached') : undefined,
      onSelect: () => input.onPatch({ clickBehavior: 'select' }),
    }),
    item({
      id: 'click-filter',
      label: t('branch.clickFilter'),
      checked: options.clickBehavior === 'filter',
      disabled: readOnly,
      hint: readOnly ? t('branch.readOnlyInDetached') : undefined,
      onSelect: () => input.onPatch({ clickBehavior: 'filter' }),
    }),
  ];
  return [
    item({
      id: 'click',
      label: t('branch.clickWhenHeader'),
      children: clickChildren,
    }),
    item({
      id: 'update-filter',
      label: t('branch.updateFilterOnClick'),
      checked: options.updateFilterOnClick,
      // 筛选档下该项没有意义：勾选被忽略（见 branchClickEffect），置灰并解释。
      disabled: readOnly || options.clickBehavior === 'filter',
      // readOnly（detached）优先给「整窗只读」的理由（Review Focus 4：改偏好会静默
      // 蒸发）；否则只在真正因筛选档而灰显时给这一条。
      hint: readOnly ? t('branch.readOnlyInDetached') : options.clickBehavior === 'filter' ? t('branch.updateFilterDisabledHint') : undefined,
      onSelect: () => input.onPatch({ updateFilterOnClick: !options.updateFilterOnClick }),
    }),
    item({
      id: 'navigate-head',
      label: t('branch.navigateToHead'),
      disabled: !headAvailable,
      hint: headAvailable ? undefined : t('branch.navigateHeadNoHead'),
      onSelect: () => input.onNavigateToHead(),
    }),
    separator(),
    item({
      id: 'group',
      label: t('branch.groupByFolder'),
      checked: options.groupByFolder,
      disabled: readOnly,
      hint: readOnly ? t('branch.readOnlyInDetached') : undefined,
      onSelect: () => input.onPatch({ groupByFolder: !options.groupByFolder }),
    }),
    item({
      id: 'show-tags',
      label: t('branch.showTags'),
      checked: options.showTags,
      disabled: readOnly,
      hint: readOnly ? t('branch.readOnlyInDetached') : undefined,
      onSelect: () => input.onPatch({ showTags: !options.showTags }),
    }),
  ];
}
