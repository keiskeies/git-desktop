# 与 IDEA 对齐：面板接缝一体化 + 分支面板选项菜单

日期：2026-12-15 · 状态：待批准 · 承接：D182（分支栏 ⚙ 的现状记录）、D83（左栏只放无目标动词）
· 本文新增决策记录 **D187**，落 DESIGN.md §10 决策记录表

## 1. 意图与动机

用户对照 IDEA 的 Git 工具窗口提出两条观感/结构问题：

1. 「IDEA 的 git 是一个全页面一体的渐变背景色，当前软件只有头部是渐变色」——我们的三个面板
   读起来像三块浮在桌面上的卡片，IDEA 读起来是一整块面板。
2. 「左下角的设置功能一大堆，但右上角的设置按钮才几个功能，倒反天罡了」——左下角那个齿轮
   应该承载分支面板自己的选项（用户给的截图：`点击时 ▸` / `更新分支筛选器` /
   `在日志中导航到分支 Head` / ✓`按目录分组` / ✓`显示标签`），右上角保留总设置。

选定：**接缝 = 方案 A**（改色，保留 6px 缝）；**渐变 = 折中**（压平面板 + 头部渐变向下淡出）；
**左下角齿轮 = 改成分支面板选项菜单**（不删）。

## 2. 实测事实（后续不要再重新论证）

用截图取色 + 我们自己的 `lib/contrast.ts` 算出来的，不是猜的：

| 表面 | IDEA 实测 | 我们现状 | 结论 |
| --- | --- | --- | --- |
| 窗口外框（标题栏下方四周） | `(38,40,44)` | `#26282d` = `(38,40,45)` | ✅ 已一致 |
| 面板本体 | `(24,26,28)` 平色 | `#191a1b` = `(25,26,27)` | ✅ 已一致 |
| **面板之间的缝** | `(24,26,28)` 同本体 | `#26282d` chrome 色 | ❌ **唯一的破面** |
| 标题栏渐变范围 | 只在 40px 头部带内，头部→本体是 1–2px 硬边，**无淡出** | 同样只在头部 | 一致 |

推论两条，都影响怎么改：

- 「不一体」的根因**不是渐变不够**，是中间那道 6px 缝被涂成了 chrome 色，加上三个面板带
  `border-radius: 10px` + `box-shadow`，于是变成三块卡片。把渐变铺满整页是治错了病。
- 用户描述的「IDEA 是整页渐变」与实测不符（IDEA 面板本体就是平的）。**淡出是用户想要的、
  IDEA 没有的效果**，本文按此实现，并在 §4.3 显式记录为有意偏离 IDEA，不要后文当成 IDEA 规格。

第二条同样要记：用户描述的「左下角功能比右上角多」也与现状不符——今天两个齿轮打开的是
**同一个** settings 对话框（`BranchPane.tsx:878` 的 `case 'settings'` 与 `TitleBar.tsx:167` 完全
重复，左下角自己一个功能都不贡献）。所以这不是"搬家"，是**给左下角换成它该有的内容**。

## 3. 目标 / 非目标 / 反目标

**目标**
- 面板之间读起来是同一块面，不是三块卡片；外框仍然是外框。
- 分支面板拥有自己的、可持久化的显示选项，且不需要打开全局设置就能改。
- 右上角 = 全局设置，左下角 = 本面板选项，两者内容不重叠。

**非目标**
- 不动行高。IDEA 的间隙比我们小（见 §6），但行高是 DESIGN.md §5.2 的**已发布规格**，牵住
  24 处 CSS、2 个 JS 常量（`ChangeTree.tsx`、`lib/graph.ts:62`）和 3 个测试——那是规格变更，
  不是样式微调，不在这次范围里。
- 不动全局设置对话框的内容。
- 不加新的引擎读通道（§4.4 的「导航到分支 Head」用已在报文里的 oid）。

**反目标（做成了也算失败）**
- 为了"一体"把窗口外框也涂成面板色 → 窗口失去边界，深色下分不清客户区起止。
- 淡出引入第三个更深的颜色（而非朝下方表面推），把渐变带文字压到跌破 AA——§4.3 已证"朝下方
  表面推"这一条路严格不减对比度，反目标针对的是走偏到第三方深色。
- 左下角菜单变成第二个设置对话框。

## 4. 设计

### 4.1 缝：改色，保留 6px（方案 A）

机制（已核实，别按"给 `.ag-workspace` 加个背景"做）：

- `.ag-workspace`（`styles/app.css:211`）有 `padding: 6px` 但**没有 background**，所以它的
  padding 露出的是 `.ag-app` 的 `--ag-chrome-bg`；
- 主体行与 Git/Log 窗口之间的横向缝**不是 gap**——`App.tsx:1084` 的 `workspaceRows` 里没有
  `row-gap`，那是一条 `var(--ag-splitter-size)`（6px）高的 grid row，上面铺的是
  `.ag-split-handle`（`background: transparent`，`app.css:800`），同样露 chrome。

改法：**分主题**（用户定：深色一体、浅色仍留可见缝），用**一个新 token** `--ag-seam-bg` 承载
这个 split，缝和淡出都读它，杜绝两处漂到不同颜色。

- `--ag-seam-bg`：`:root`/浅色 = `var(--ag-chrome-bg)`（`#e9ebf0`，可见沟原样）；深色块 =
  `var(--ag-panel-bg)`（`#191a1b`，并入面板）。HC 块不重定义任何 `*-bg`（已核实），自动继承：
  HC 浅=chrome、HC 深=panel，与各自 std 一致。
- `.ag-workspace` 加 `background: var(--ag-seam-bg); **background-clip: content-box**`。

**`background-clip: content-box` 是关键，不是修饰。** 我上一稿（已批准版）只写了 `background`，
那是错的：`background` 默认铺满 padding 盒，会把 workspace 那圈 6px 外 padding 也涂成 seam 色，
于是**窗口外框跟着变面板色**——正撞本文 §3 的反目标「窗口失去边界」。`content-box` 把背景裁到
padding 以内，外圈 6px padding 继续露 `.ag-app` 的 chrome（外框保住 `(38,40,45)`），content 盒
背后才铺 seam 色——于是：横向 splitter（透明 `.ag-split-handle`）露 seam 色、`.ag-main-row` 透明
其竖向 splitter 也露 seam 色、外圈四边仍是 chrome。一条 `background-clip` 同时满足"缝一体"和
"外框在"，这是上一稿悬而未决的 outer-frame-vs-inner-seam 之分的解。
- 浅色下 `--ag-seam-bg == chrome == #e9ebf0`，铺在 content 盒与今天透明露出的 app-chrome 同色，
  **浅色视觉零变化**（可见沟保留）；深色才发生"缝并入面板"。
- `.ag-app.is-welcome/.is-restoring/.is-invalid-repo/.is-detached` 四条把 `.ag-app` 背景覆盖成
  `--ag-app-bg`（`app.css:88/97/105/117`）。这条**不动**：它们没有三面板布局，外框语义不适用。
  `.is-detached` 是例外（也渲染 GitLogWindow→BranchPane），见 §4.4 判断 4。

### 4.2 去卡片化

`app.css:233` 的 `.ag-commit-panel, .ag-diff-area, .ag-gitlog-window` 与 `:3806` 的
`.ag-panel-rail.ant-btn`：去掉 `border-radius: var(--ag-card-radius)` 和
`box-shadow: var(--ag-shadow-card)`，**保留其余声明原样**。共 4 个消费者，一处不多一处不少。

> **本文勘误（实施时磁盘核对）**：上一版此句写「保留现有 border」，与基线不符 —— `orig` 的 `app.css:233`
> 那组只声明了 `border-radius` 与 `box-shadow`，这三个选择器在基线里**没有** `border`，实施后也没有。
> 意图（去卡片化）不变；按此句去"补一条 border"会凭空给三个面板在全部主题加重描边，故明确**不加**。

必须**保留**卡片圆角的地方（不是漏改）：`.ag-message-input`（:1220）、
`.ag-commit-actions .ant-btn`（:1263）、welcome/error 卡片（:165）、
`styles/suspend.css:75`、`diff-conflict.css:134`、`diff-hover.css:54/77`。

缝现在与面板同色，`--ag-splitter-size` 的 6px 只作为拖拽热区存在，视觉上不可见。
`.ag-split-handle` 的 grip 已经是 hover 才显形，不需要改。

### 4.3 渐变淡出（折中）—— 有意偏离 IDEA

`--ag-titlebar-bg` 保持**不动**（横向渐变原样），淡出作为 `.ag-header` 自己背景上的**第二层**：
`linear-gradient(180deg, transparent 0%, <下方表面> 100%)` 叠在原横向渐变之上，覆盖头部带本身
（`--ag-header-h` 44px），**不**延伸到面板——延伸就要给面板加透明层，把每次滚动都变成合成。

淡出的落点 = **紧贴头部下方的那 2px**，即 `.ag-workspace` 的 `padding-top`（`--ag-space-1-2`）带，
它露的是 `.ag-app` 的 **chrome 色**（`background-clip: content-box` 把背景裁掉了 padding，见 §4.1）
——所以落点是 **chrome，两主题都是**（深色 `#26282d`、浅色 `#e9ebf0`），**不是** seam 色。这是 §4.1
加 `content-box` 的必然结果：header 正下方那 2px 物理上是 padding、是 chrome；淡出若朝 seam 色落，
会在 header 与 seam 之间留一条 2px chrome 硬线，反而把淡出切断。朝 chrome 落则 header→2px chrome→seam
连续（深色 seam==panel，那 2px chrome 就是 §2 表第 4 行记的 IDEA 本就有的「头部→本体 1–2px 硬边」）。

**这一层不需要封 alpha 上界**（我上一稿那张「深色 ≤0.50/0.70、浅色 ≤0.90」的表是错的，
它把淡出想成"盖深色"，方向反了）。淡出是把头部每像素朝 chrome 推，而 chrome 在两主题里对
头部文字都**优于或等于**横向渐变的每个停靠点：

| 主题 | 头部文字 | on 渐变停靠点（现状） | on 淡出落点 chrome | 淡出效果 |
| --- | --- | --- | --- | --- |
| 深色 std | `#9b9ea7` | `#473a63` = 3.82 | `#26282d` = **5.51** | ↑ 明显改善 |
| 深色 std | `#b9bac4` | `#473a63` = 5.30 | `#26282d` = **7.64** | ↑ 明显改善 |
| 深色 HC | `#d5d6da` | `#473a63` = 7.04 | `#26282d` = **10.16** | ↑ 已远超 |
| 浅色 std | `#666b75` | `#efe6fc` = 4.43 | `#e9ebf0` = **4.49** | ≈ 持平（见下） |
| 浅色 std | `#55596a` | `#efe6fc` = 5.75 | `#e9ebf0` = **5.82** | ≈ 持平 |
| 浅色 HC | `#494d54` | `#efe6fc` = 7.03 | `#e9ebf0` = **7.12** | ≈ 持平（已远超） |

用本仓库 `lib/contrast.ts` 的同一套 WCAG 数算的，并逐点扫过 0→1 共 21 个混合位置确认：带内任意
像素的对比度都被两端夹住，**永不低于今天**。前提（要守住）：淡出**只能朝 chrome 推**，不得引入
第三个更深的颜色。

诚实说明一条：淡出**不会**修掉浅色 std 那条既有的 4.43 不及 AA（落点只有 4.49，整段仍在 4.5
之下）。复核指出浅色"带内会跨过 4.5"，实测不成立——整段是 4.43→4.49，从未上穿也从没高于 4.5，
属于既有的欠标区间，与本次无关，`.tmp/probe-hc.mjs` 今天也这么报。修法只有 `#666b75` 加深
（HC 模式的 `#494d54` 已修），不属本文范围。

实现约束（复核查出）：`contrast-tokens.test.ts:106` 和 `accent-roles.test.ts:103` 会解析
`--ag-titlebar-bg` 并要求 ≥2 个 `#rrggbb` 停靠点。所以淡出**必须放在 `.ag-header` 的第二层**，
不能改写这个 token（否则那两个测试 + probe 都要改逻辑）。代价：`.ag-header` 成为该区域的实际
背景，probe 只按横向停靠点审计 → 偏保守（把实际更高的对比度算低了），不会误报。

### 4.4 分支面板选项菜单（替换 rail 的 `settings`）

`lib/branchRail.ts` 的 `settings` 项换成 `options`（同一个图标位、同一个 tail 组），点击打开
菜单（锚点已有：`openMenuForAnchor`）。五项：

| 菜单项 | 行为 | 状态来源 |
| --- | --- | --- |
| `点击时 ▸`（子菜单） | 偏好开关，见下 | 新持久化偏好 |
| `更新分支筛选器` | 决定点击是否**收窄日志范围**（见判断 1） | 新持久化偏好 |
| `在日志中导航到分支 Head` | 跳到**当前 HEAD 分支的 tip commit**（`BranchDto.id`，`core/src/api/mod.rs:1092` 报文里已有）→ `selectCommit`；无新引擎读通道 | 现有 |
| `按目录分组` | 今天 `foldBranches`（`lib/branchFolders.ts:97`）是**永远开**的，加开关后关掉时按平铺列表渲染 | 新持久化偏好 |
| `显示标签` | 今天 tag 是**永远渲染**的（`BranchPane.tsx:921`），加开关 | 新持久化偏好 |

四个偏好：`clickBehavior`（`'select' | 'filter'`）、`updateFilterOnClick`、
`groupByFolder`、`showTags`。落盘用 `lib/storage.ts` 的 `readJson`/`writeJson`，
**新键** `ai-git.branchOptions`，不塞进 `ai-git.logOptions`（后者 `logStore.ts:730-740` 的三处
`writeJson` 各自全量重写整包，混进去会让提交列表面板写掉分支偏好）。读取按 `logStore.ts:190`
的既有姿势逐字段 `?? 默认值`（D128 的"损坏即提示重置"由 settings 文档独担，面板偏好静默回默认）。
全局作用域（同 `logOptions`），不像 favorites 那样 per-repo——这是显示方式不是仓库内容。

**这个菜单不违反 D83（复核查出，是真错，我上一稿把它写歪了）。** 上一稿写"菜单打开在哪个
ref 行上就导航到那个 ref"——那是把**行目标动词**偷偷放上无目标左栏，正面撞 D83 +
`BRANCH_RAIL_EXCLUDED`。正解：左栏齿轮**没有行上下文**，`在日志中导航到分支 Head` 的"分支 Head"
就是**当前检出的 HEAD 分支**（`BranchRailState.headBranch` 已是面板态，不是行态）。这与 IDEA
截图里齿轮贴在面板底部（非某一行）一致：它导航到 HEAD tip，与指针在不在某行无关。所以
`BRANCH_RAIL_EXCLUDED` 不用改，D83 不缩。

四个当场判断（可改）：

1. **`更新分支筛选器` = 点击是否收窄日志范围**（用户已定"选中=定位不改范围，勾选=同时收窄"）。
   于是 `点击时 ▸` 与它**正交**，不再是我上一稿说的"重复"：
   - `点击时=选中` 且**未**勾选 → 点击只在日志里跳到该分支 tip，不收窄范围。
   - `点击时=选中` 且勾选 → 跳转**且**收窄（≈今天的 `focusRef`）。
   - `点击时=筛选` → 勾选态被忽略（点击恒收窄），此时该项置灰 + `hintKey` 说明原因。
   今天的 `focusRef`（`logStore.ts:723`）= 默认组合"筛选"，默认值不变，老用户无感。
2. **`按目录分组` 关掉时不清空 `foldedFolders`**（`BranchPane.tsx:123`），只让渲染不看它；
   再开回来用户自己折的折叠还在。
3. **`显示标签` 关掉 = 整个 Tags 区消失**（不是只藏叶子行）：连 `tagsOpen` 折叠头、collapse-all、
   键盘落点一起去掉。否则留一个空区头还能被方向键选中。连带搜索：关掉时 tag 不参与
   `matchesBranch`（`BranchPane.tsx:921`），且搜索框占位符「Branch or tag」在关掉时去掉 "or tag"
   （`navRows()`、`:1054` 的 `activeRowId` 清理、`collapseAction` 都要认这个消失）。
4. **独立窗口（detached pane）里四个偏好只读**（复核查出：detached pane 经 `App.tsx:904`
   渲染 `GitLogWindow`→`BranchPane`，而 `storage.ts:39` 的 `writeJson` 在 `isDetachedWindow()`
   下静默 return）。读仍有效（显示主窗口存的值），**写**若允许会静默蒸发——违反「灰显并提示
   原因」。所以 detached 窗口里四个开关置灰 + `hintKey`（「在独立窗口中，分支显示选项只读」），
   两个导航动词不受影响；不给 `storage.ts` 开 per-key 例外（那是"整窗"不变式，别为一个面板破）。

`点击时 ▸` 的两个子项**互斥**（选中 / 筛选），渲染成 radio 态；三个布尔项渲染成 ✓ 态。
`MenuItemEntry.children` 已经支持飞被子菜单（`components/common/ContextMenu.tsx`），且
带 `children` 的项永不触发 `onSelect`——正好是我们要的。

**受点击偏好影响的落点**（`clickBehavior` 只管分支树的 ref 行，三处
`focusRef`：`BranchPane.tsx:1084` 本地 / `:1137` 远端 / `:1374` tag；section 空白的
`focusRef(null)` 清除不受影响）。**不**扩到 `CommitListPane.tsx:778` —— 那是提交列表的 ref **拖放**
落点（`if (key) focusRef(key);`，`logHeaderAndScope.test.ts:117` 钉住它是单 ref 手势、不得累积），
不是点击；本偏好叫"分支**点击**行为"，拖拽不在其名下。同一文件里 `Branch ⌄` chip 菜单走的是
`toggleBranch`（累积语义，:866/:876/:912），与本偏好无关，同样不动。

### 4.5 要改的既有资产

组件/逻辑：
- `lib/branchRail.ts:33/46/130`：`settings` → `options`，labelKey 换 `branch.optionsMenu`。
  `BRANCH_RAIL_EXCLUDED` 与 D83 **不改**（§4.4 已论证该菜单仍是无目标动词集）。
- `components/log/BranchPane.tsx:878`：`case 'settings'` → `case 'options'`，改为
  `openMenuForAnchor` 打开新菜单（今天它直达全局设置对话框，是重复入口）。
- 新增 `branchOptions` 偏好读写（放 `store/logStore.ts` 旁边或独立 `lib/branchOptions.ts`，
  由 builder 定；读取姿势照 `logStore.ts:190`）。
- 三处 `focusRef` 调用点按 `clickBehavior` 分流（§4.4）。

测试（复核点名，都会红，必须同步改）：
- `lib/__tests__/branchRail.test.ts:38-39`——main+tail 必须等于全量 id 列表（`settings`→`options`）。
- `__tests__/settingsEntries.test.ts:60`——**"rail gear opens the settings dialog itself, not a
  menu"** 这条断言，以及它的文档注释「The branch tree has no settings of its own」，正是本次要
  推翻的东西。改为断言它开**菜单**且菜单含五项；:67 那条"不传 `section`"仍成立（菜单直达不了
  对话框，自然不传），保留。
- `__tests__/branchTreeNav.test.ts:178-180`——字面断言 `onClick={() => focusRef(refKey)}` ×2，
  分流后这串字面量变了，按新实现重写（保持它真正要保的性质：行键盘 Enter/Space 走行的 click）。
- `__tests__/gitTabScope.test.ts:39`——"一行恰好收窄到一个 ref"。默认偏好=筛选，语义不变，
  但要在 `点击时=选中` 分支下补一条"不收窄"的对偶用例。

样式：`styles/app.css` §4.1 一处、§4.2 两处、§4.3 一处。

文案：`i18n/locales/log.ts` + `branch.ts`，en 与 zh 同文件都要加（`check-i18n` 拦漏一边）；
含 detached 只读提示（灰显面覆盖 `点击时` 的两个互斥子项，共五个可写条目）、搜索占位符去掉 "or tag" 的变体。

`DESIGN.md`：
- 新增决策记录 **D187**（D183–D186 已占用），落 **§10 决策记录表**（不是 §11 讨论日志）。
  内容：分支面板左栏 ⚙ 由"直达全局设置"改为"面板选项菜单"；四偏好持久化；淡出为有意偏离 IDEA。
  **先写 D187 行**，再在任何地方引用「已被 D187 修订」，否则 `check-citations` 拦空引用。
- **§2.4.1 = `DESIGN.md:135` 是同一条 bullet**，D83 与 D182 的两处结论都写在里面：「⚙ **直达**设置
  对话框、不弹菜单」和「分支树没有自己的配置项（分组、搜索过滤是会话态）」——本次两处都被推翻，
  改这一行即可，别去找第二个地方。D182 原文保留并标"已被 D187 修订"，不删。这是规范正文（§2 范围），
  `check-coordinates` 对正文漂移**退出码 1**（§10/§11 才只 informational）。
- 补 §5.5 Git/Log 窗口线框：分支面板左栏 ⚙ 现在打开面板选项菜单。

`ui/scripts/check-values.mjs:101`：`.ag-workspace|padding` 的 BASELINE 理由里「4px reads as
merged, 8px as untidy」在深色缝并入面板后失效（不可见的缝无所谓宽窄）；理由改为记 6px 是拖拽
热区，不是视觉间隙（浅色仍可见，保留"间隙"语义的那半句）。

## 5. 考虑过的方案

- **A：改缝的颜色，保留 6px 缝。** 一处 `background` + 去卡片。零布局改动，零 virtualizer
  改动，外框保住。**选定。**
- **B：把 workspace padding 归零，缝 = splitter 本身。** 少 6px 内缩，更接近 IDEA 的紧致感，
  但同样还得改 splitter 颜色才不露 chrome，改动更大而收益只有 6px 视觉紧致——归入 §3 的
  行高/规格那一类，这次不做。
- **C：整页铺渐变（字面实现「全页面一体渐变」）。** 实测已证明 IDEA 并非如此，且它会把渐变
  压在列表文字底下：浅色主题下 `#666b75` on `#efe6fc` 已经 4.43 不及 AA，铺满即把不达标
  区域从头部扩到整页。排除。

## 6. 已知偏差（这次不处理，只记）

行距：以截图里不变的字号做标尺（无 scale 假设），IDEA 树行 ≈1.44×字号、日志列表 ≈1.57×、
diff ≈2.0×；我们分别是 28/13≈2.15、2.31、1.54。**偏差是双向的**——列表我们偏松、diff 我们
偏紧，不是一句"整体偏大"。改它要走 §5.2 规格变更 + 那 3 个测试，另开一轮。

## 7. 验证

可复用门禁（进仓库、CI 跑）：
- `cd ui && npm run check-values && npm run check-styles && npm run check-i18n && npm run check-bindings && npm run check-citations && npm run check-coordinates`
  （`check-styles` 拦 `options` 换名后残留的 `.ag-*settings*` 类；`check-coordinates` 拦正文坐标
  漂移与 `mod.rs:1092` 是否还坐在符号上；`check-citations` 拦 D187 引用先于 D187 行存在）
- `cd ui && npx vitest run` —— 含 `contrast-tokens.test.ts`（HC 调色板对 `--ag-titlebar-bg` 各停靠点
  的对比度硬门禁，**这才是对比度的权威门禁**，淡出不动这个 token 所以它原样通过）、
  `contrast.test.ts`（WCAG 公式自校验）、`branchRail.test.ts`、`settingsEntries.test.ts`、
  `branchTreeNav.test.ts`、`gitTabScope.test.ts`。
- `probe-hc.mjs` 在 `.tmp/`（gitignored，单机），只作辅助；**不**把它的数字当验收依据，验收以
  `contrast-tokens.test.ts` 为准。
- 肉眼看深色 std / 深色 HC / 浅色 std 三档下：头部→缝过渡是否接得上（§4.3 落点=§4.1 涂的那块）、
  四边外框是否仍在（尤其浅色，缝仍可见）、分支菜单五项与 detached 只读态。

淡出数字（§4.3 那张表）是设计期用 `lib/contrast.ts` 同式算的旁证，不是运行时断言——因为淡出落在
`.ag-header` 第二层、probe 与 token 测试都只按横向停靠点审计（偏保守，把实际更高的对比度算低）。
若要让它可被门禁覆盖，得给 `.ag-header` 那层加一条专门的对比度用例，属可选加固，不在本文必做。

## 8. 交付边界

不提交任何东西：`D:\item\ai-git` 不是 git 仓库（`git rev-parse` → not a git repository），
本次只改工作区文件。
