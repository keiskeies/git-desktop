# IDEA 对齐：面板接缝一体化 + 分支面板选项菜单 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把三个面板之间那道 chrome 色的缝并入面板色、去掉卡片外观、给头部渐变加一层朝 chrome 的淡出，并把分支面板左栏的 ⚙ 从「全局设置的第二个入口」换成分支面板自己的五项选项菜单。

**Architecture:** 样式侧新增一个 `--ag-seam-bg` token 承载「深色并入面板 / 浅色留可见沟」这条主题 split，`.ag-workspace` 用 `background` + `background-clip: content-box` 只涂内容盒、保住外圈 chrome 外框；`.ag-header` 在既有横向渐变之上叠一层纵向淡出。行为侧新增纯逻辑模块 `lib/branchOptions.ts`（偏好形状、点击语义表、菜单构建）+ 一个 zustand 持久化 store，`BranchPane` 从纯函数读语义、不自己判定。

**Tech Stack:** React 18 + TypeScript + zustand + i18next；测试是 `node --test`（**不是 vitest**）+ 若干读盘断言 CSS/TSX 源文件的契约测试。

**Spec:** [docs/superpowers/specs/2026-12-15-idea-git-seam-and-branch-options-design.md](../specs/2026-12-15-idea-git-seam-and-branch-options-design.md)（本计划按它的 §4.1–§4.5 展开；论证与实测数字在那边，本文件不重复）

## Global Constraints

- **本仓库不是 git 仓库**（`D:\item\ai-git` → `git rev-parse` 报 not a git repository）。**不要 `git init`、不要提交**。每个任务的收尾步骤是跑该任务的门禁，不是 commit。
- CSS 文件是 **LF-only 且注释含中文**（`缺口二`、`「…」`、`—`）。改 `app.css` / `tokens.css` 一律用 Edit 做定点替换，**不要用 Write / sed / 整文件重写**；改完确认该文件的 CRLF 计数仍为 0。
- 文案必须 en 与 zh **同一模块内成对**添加（`log.ts` 的 `log_en` :7 / `log_zh` :401，`branch.ts` 的 `branch_en` :7 / `branch_zh` :109），`npm run check-i18n` 拦漏一边。
- **行高不动**：`--ag-change-row-h: 28px` / `--ag-commit-row-h: 30px` / `--ag-menu-row-h: 30px` 是 DESIGN.md 5.2 的已发布规格，本计划禁止触碰。
- `.ag-workspace` 的背景**必须**带 `background-clip: content-box`。少这一句，背景会铺满 padding 盒、把窗口外圈 6px 一起涂成 seam 色，正撞 spec §3 的反目标「窗口失去边界」。
- 淡出**只能朝 `--ag-chrome-bg` 推**，不得引入第三个更深的颜色（spec §4.3 的对比度论证只在"朝 chrome 推"这一前提下成立）。
- 源码注释引用规格只用 `DESIGN.md <节号>` 或 `DESIGN.md D<号>` 两种形式，**绝不写 `DESIGN.md :135`**（`check-citations` 的 `LINE_ANCHOR` 退出码 1）。写 `DESIGN.md D187` 之前，Task 1 必须已经落好 `| D187 |` 那一行。
- 单测跑法：`cd ui && node --test --import ./scripts/test-loader.mjs "<相对路径>"`；全量 `cd ui && npm test`。

## Review Focus

spec 没写成测试要求、但最容易在真人使用时咬人的五条，Task 里各有一条测试钉住：

1. **外框必须活过去**（钉在 Task 2）。深色下把缝并入面板后，若 `background-clip` 缺失或写成默认 `border-box`，workspace 外圈 padding 也变面板色，用户看到的是一整块无边界的深色 —— 正是本次要修的"糊成一片"的反面。期望：外圈四边仍 `#26282d`。
2. **Tags 区隐藏后键盘不落空**（钉在 Task 6）。关掉「显示标签」时 `activeRowId` 若仍指向被移除的 tag 行，方向键会把 `aria-activedescendant` 指向一个不存在的 id，键盘用户失去焦点。期望：落点清理到仍在的最后一行。
3. **隐藏标签后搜索数与可见行一致**（钉在 Task 6）。tag 仍参与搜索却不显示，会出现"命中 3 条只看得见 1 条"。期望：隐藏时 tag 不进 `matchesBranch`。
4. **独立窗口里改偏好不能静默蒸发**（钉在 Task 4）。`storage.ts:40` 在 detached 窗口里 `return` 掉所有写入 —— 菜单照常打勾、当场生效、重启全没。期望：四个开关在 detached 里 `disabled` 且带 `hint`。
5. **hover 时拖拽手柄仍可辨**（钉在 Task 2）。缝在深色下变成与面板同色后，`.ag-split-grip` 靠 `--ag-border` 显形；若顺手把 grip 也改了色，用户找不到 splitter。期望：grip 的 `background: var(--ag-border)` 与 hover 才显形的规则不变。

---

### Task 1: DESIGN.md 落 D187 记录并修订 §2.4.1

先做这个任务：`check-citations` 对 `UNKNOWN_DECISION` 退出码 1，后续任务的注释要写 `DESIGN.md D187`，那一行必须先存在。

**Files:**
- Modify: `DESIGN.md:135`（§2.4.1 那条 bullet，内含 D83 与 D182 两处结论）
- Modify: `DESIGN.md`（§10 决策记录表末尾，现最后一行是 `| D186 |`，约 :2086）
- Test: 无新增测试文件，验证走门禁

**Interfaces:**
- Consumes: 无
- Produces: 决策记录 `D187` 存在（供 Task 2–6 的注释 `DESIGN.md D187` 引用）；§2.4.1 对左栏 ⚙ 的描述改为「打开面板选项菜单」

- [x] **Step 1: 在 §10 决策记录表末尾追加 D187 行**

紧跟 `| D186 |` 那一行之后，按表既有四列格式（`| D号 | 日期 | 决策 | 依据/落点 |`）写一行，内容三件事，缺一不可：

1. 分支面板左栏 ⚙ 由「直达设置对话框」改为「打开分支面板选项菜单」，五项为 点击时▸ / 更新分支筛选器 / 在日志中导航到分支 Head / 按目录分组 / 显示标签；**本决策修订 D182**（D182 断言「分支树没有自己的配置项」被推翻），**不修改 D83**（菜单仍是无目标动词集：导航项作用于 HEAD 分支，不作用于指针所在行）。
2. 四个偏好持久化到新键 `ai-git.branchOptions`（全局作用域，逐字段 `?? 默认值`）；detached 窗口只读。
3. 头部渐变新增一层朝 `--ag-chrome-bg` 的纵向淡出，**有意偏离 IDEA**（IDEA 头部→本体是 1–2px 硬边、无淡出），实测淡出不低于现状对比度。

- [x] **Step 2: 就地修订 §2.4.1（`DESIGN.md:135`）**

在那条 bullet 内**追加**一段日期标注（保留 D83、D182 原文不删，沿用本文件既有的「**（2026-12-15，D187）**：…」写法），说明：⚙ 现在打开**面板选项菜单**、不直达设置对话框；分支树**有**自己的配置项（分组方式与标签显示是显示偏好，非会话态）；「在日志中导航到分支 Head」作用于当前 HEAD 分支的 tip。同时把 D182 那句「分支树没有自己的配置项」就地标注为已被 D187 修订。

- [x] **Step 3: 验证门禁通过**

Run: `cd ui && npm run check-citations && npm run check-coordinates`
Expected: 两条都退出码 0（`check-coordinates` 会复核正文坐标；§10/§11 只 informational）

- [x] **Step 4: 确认 D187 已成行**

Run: `grep -c "^| D187 |" DESIGN.md`
Expected: `1`

> 本任务不提交（本仓库非 git 仓库）。

---

### Task 2: 缝色 token + 去卡片化 + 头部淡出

一个任务里做完全部样式改动，因为 `--ag-seam-bg`（Task 2 新增）同时被 `.ag-workspace` 与 `.ag-header` 的淡出落点引用，拆开会让中间那个提交处于"token 有用者无"的半截状态。

**Files:**
- Modify: `ui/src/theme/tokens.css`（`:root` 内 :15–24 附近；`[data-theme='dark']` 块 :689 起）
- Modify: `ui/src/styles/app.css:211`（`.ag-workspace`）、`:201`（`.ag-header`）、`:233`（三面板卡片规则）、`:3806` 附近（`.ag-panel-rail.ant-btn`）
- Modify: `ui/scripts/check-values.mjs:101`（`.ag-workspace|padding` 的 BASELINE 理由）
- Test: `ui/src/__tests__/pane-seam.test.ts`（新建）

**Interfaces:**
- Consumes: 无
- Produces: `--ag-seam-bg`（浅色 = `var(--ag-chrome-bg)`，深色 = `var(--ag-panel-bg)`；两个 HC 块不重定义，自动继承）

- [x] **Step 1: 写失败的契约测试**

新建 `ui/src/__tests__/pane-seam.test.ts`，照 `hunk-check-layout.test.ts` 的姿势：`fs.readFileSync(path.resolve(import.meta.dirname, '../styles/app.css'), 'utf8')` 读盘、`stripComments` 剥块注释、按选择器取块。五条断言：

```ts
// 1. token 存在且是别名，两个主题各自解析到正确的面色
assert.match(root, /--ag-seam-bg:\s*var\(--ag-chrome-bg\)\s*;/);
assert.match(dark, /--ag-seam-bg:\s*var\(--ag-panel-bg\)\s*;/);

// 2. workspace 只涂内容盒 —— 缺 background-clip 就是"把外框一起涂掉"那个回归
assert.match(workspace, /background:\s*var\(--ag-seam-bg\)\s*;/);
assert.match(workspace, /background-clip:\s*content-box\s*;/);

// 3. 四个卡片消费者不再拿卡片外观；边框留着
//    （三条并列选择器写在同一个规则块里，取那一整块一次判定即可）
const cards = cssRule(app, /\.ag-commit-panel,/);
assert.doesNotMatch(cards, /--ag-card-radius|--ag-shadow-card/);
assert.doesNotMatch(cssRule(app, /\.ag-panel-rail\.ant-btn/), /--ag-card-radius/);

// 4. 淡出是 .ag-header 的第二层，落在 chrome 上
assert.match(header, /linear-gradient\(\s*180deg[^)]*var\(--ag-chrome-bg\)/);
assert.match(header, /var\(--ag-titlebar-bg\)/);

// 5. 拖拽手柄的显形机制没被顺手改掉（Review Focus 第 5 条）
assert.match(grip, /\.ag-split-grip\s*\{[^}]*background:\s*var\(--ag-border\)/);
```

- [x] **Step 2: 跑测试确认它失败**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/__tests__/pane-seam.test.ts"`
Expected: FAIL —— 断言 1/2/4 全红（token 与背景尚不存在），断言 3 红（卡片规则还在）

- [x] **Step 3: 加 `--ag-seam-bg` token**

`ui/src/theme/tokens.css` 的 `:root` 里，紧跟 `--ag-chrome-bg`（:16）之后加一行 `--ag-seam-bg: var(--ag-chrome-bg);`；在 `[data-theme='dark']`（:689）里紧跟 `--ag-chrome-bg`（:694）之后加 `--ag-seam-bg: var(--ag-panel-bg);`。**两个 `[data-contrast='high']` 块都不加**（它们本来不重定义任何 `*-bg`，加注释说明"浅色高对比留可见沟、深色高对比并入面板，与各自 std 一致"）。用 Edit 定点插入，别名形式 `var(--x);` 必须与既有别名一致（`contrast-tokens.test.ts` 的 `color()` 只认 `^var\((--[\w-]+)\)$`）。

- [x] **Step 4: 给 `.ag-workspace` 涂缝**

`app.css:211` 的 `.ag-workspace` 块内，`position: relative;` 之前加两行 —— `background: var(--ag-seam-bg);` 与 `background-clip: content-box;`。中文注释写明：`content-box` 是关键，背景裁到 padding 以内，外圈 6px 继续露 `.ag-app` 的 chrome（外框），content 盒背后铺 seam 色（横向/竖向 splitter 都是透明 `.ag-split-handle`，一起露色）。

- [x] **Step 5: 去卡片化**

`app.css:233` 的 `.ag-commit-panel, .ag-diff-area, .ag-gitlog-window` 规则：删掉 `border-radius: var(--ag-card-radius);` 与 `box-shadow: var(--ag-shadow-card);` 两行，把上方那句「Floating cards: …」注释改写成"分区靠边框，不靠阴影"。`.ag-panel-rail.ant-btn`（:3806 附近）只删 `border-radius: var(--ag-card-radius);` 一行，**保留** `border: 1px solid transparent;`。**不要动** `.ag-message-input`、`.ag-commit-actions .ant-btn`、welcome/error 卡片、`styles/suspend.css:75`、`diff-conflict.css:134`、`diff-hover.css:54/77`（spec §4.2 明列保留）。

- [x] **Step 6: 加头部淡出**

`.ag-header`（:201）的 `background` 从单层改成两层，新层在前：

```ts
background:
  linear-gradient(180deg, transparent 0%, var(--ag-chrome-bg) 100%),
  var(--ag-titlebar-bg);
```

用 `transparent` 而不是 `rgb(0 0 0 / 0%)`：两者等价（现代浏览器按预乘 alpha 插值，不会出暗边），
但少一对括号，Step 1 第 4 条断言的 `[^)]*` 才跨得过去。

**不要改 `--ag-titlebar-bg` 本身**（`contrast-tokens.test.ts:106` 与 `accent-roles.test.ts:103` 解析它并要求 ≥2 个 `#rrggbb` 停靠点）。注释里写明落点是 chrome 的两条理由：`content-box` 使 header 正下方那 2px padding 物理上是 chrome；两个主题的横向渐变末停靠点本就停在 chrome（浅色 `#e9ebf0 62%`、深色 `#26282d 66%`），淡出只是把它已有的收口往下延伸。

- [x] **Step 7: 跑测试确认通过**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/__tests__/pane-seam.test.ts"`
Expected: PASS（五条断言全绿）

- [x] **Step 8: 改 `check-values` 的 BASELINE 理由**

`ui/scripts/check-values.mjs:101` 的 `'src/styles/app.css|.ag-workspace|padding'` 那条理由：删掉「4px reads as merged, 8px as untidy」这半句（深色缝并入面板后不可见的缝无所谓宽窄），改成记 6px 现在承担的是拖拽热区、浅色下仍是可见沟，`padding-top` 仍取 `--ag-space-1-2` 跟密度。

- [x] **Step 9: 跑样式与令牌门禁**

Run: `cd ui && npm run check-values && npm run check-styles && npm run typecheck && node --test --import ./scripts/test-loader.mjs "src/__tests__/pane-seam.test.ts" "src/__tests__/contrast-tokens.test.ts" "src/__tests__/accent-roles.test.ts" "src/__tests__/hunk-check-layout.test.ts"`
Expected: 门禁退出码 0；三个既有令牌/布局测试仍 PASS（淡出没动 `--ag-titlebar-bg`，所以它们原样通过）

- [x] **Step 10: 确认 CSS 文件仍是 LF、无 mojibake**

Run（在 `ui/` 下）: `node -e "for (const f of ['src/styles/app.css','src/theme/tokens.css']) { const b=require('fs').readFileSync(f); console.log(f, 'CRLF='+(b.toString('utf8').match(/\r\n/g)||[]).length, 'mojibake='+/[À-ÿ][-¿]/.test(b.toString('utf8'))); }"`
Expected: 两个文件都 `CRLF=0`、`mojibake=false`

> 本任务不提交。

---

### Task 3: `lib/branchOptions.ts` 纯逻辑 + 双语文案

无 React、无 store：偏好形状、默认值、读盘合并、点击语义表、菜单构建全在这里，所以点击语义那张真值表能在无 DOM 的 harness 里直接断言。

**Files:**
- Create: `ui/src/lib/branchOptions.ts`
- Modify: `ui/src/i18n/locales/branch.ts`（`branch_en` :7 起 / `branch_zh` :109 起）
- Test: `ui/src/lib/__tests__/branchOptions.test.ts`（新建）

**Interfaces:**
- Consumes: `lib/storage.ts` 的 `readJson<T>(key, fallback)`；`components/common/ContextMenu.tsx` 的 `item` / `separator` / `MenuEntry` / `MenuItemEntry`；`lib/branchMenu.ts:17` 的 `BranchMenuTranslator`
- Produces（Task 4/5/6 全按这些名字用）:
  - `type BranchClickBehavior = 'select' | 'filter'`
  - `interface BranchOptions { clickBehavior: BranchClickBehavior; updateFilterOnClick: boolean; groupByFolder: boolean; showTags: boolean }`
  - `const BRANCH_OPTIONS_KEY = 'ai-git.branchOptions'`
  - `const DEFAULT_BRANCH_OPTIONS: BranchOptions` = `{ clickBehavior: 'filter', updateFilterOnClick: true, groupByFolder: true, showTags: true }`
  - `function normalizeBranchOptions(stored: Partial<BranchOptions>): BranchOptions`
  - `interface BranchClickEffect { setScope: boolean; revealTip: boolean }`
  - `function branchClickEffect(clickBehavior: BranchClickBehavior, updateFilterOnClick: boolean): BranchClickEffect`
  - `interface BranchOptionsMenuInput { t: BranchMenuTranslator; options: BranchOptions; readOnly: boolean; headAvailable: boolean; onPatch: (patch: Partial<BranchOptions>) => void; onNavigateToHead: () => void }`
  - `function buildBranchOptionsMenu(input: BranchOptionsMenuInput): MenuEntry[]`

**已存在的 `show-head`（:1252-1258）有 bug，新菜单不许照抄它。** 它传的是 `currentHead`
（:809 = `branchTree.head` = **分支名**），而 `selectCommit` 走 `store/logStore.ts:866` →
`api.repoLogDetail` → `session.rs:2520` 的 `Oid::from_hex(id)`，`ids.rs:137-141` 要求**恰好 40 位十六进制**
—— 分支名必然 `Length` 失败。症状：详情面板显示「该提交哈希不是合法的对象 ID」（`engineMessages.ts:438`
/ `:2171`，`CommitDetailsPane.tsx:190-191` 渲染 `detailError`）。同文件其它 `selectCommit` 调用点
（`CommitListPane.tsx:1685/1698/1707`）传的都是 `commit.id`，只有这一处传名字。

所以两个入口都用 `currentHeadId`（:351，HEAD 分支的 **tip oid**，detached 时为 `null`）；
`headAvailable` 传 `currentHeadId !== null`。**`show-head` 的改法与护栏在 Task 5 Step 5/Step 6**，
两个入口同一调用形态、不许漂移 —— 这正是用户要的那个动词，留着它坏着等于没交付。

**顺带记录、本次不改**：同一块里的 `copy-head`（:1260-1266）标着 `t('log.copyHash')`「复制哈希」，
复制的却是 `currentHead`（分支名），同类缺陷。它不是 D187 要的动词，改了会把本已很小的 diff
扩到用户没要求的剪贴板行为上，所以只记不做（已向用户报告）。

- [x] **Step 1: 写点击语义表的失败测试**

`ui/src/lib/__tests__/branchOptions.test.ts` 断言这张表（用户裁定：选中=定位不改范围，勾选=同时收窄）：

```ts
// 今天的点击 == filter 档，必须逐字保持"只收窄、不跳提交"
assert.deepEqual(branchClickEffect('filter', true), { setScope: true, revealTip: false });
assert.deepEqual(branchClickEffect('filter', false), { setScope: true, revealTip: false }); // 勾选被忽略
// select 档：勾选才同时收窄
assert.deepEqual(branchClickEffect('select', false), { setScope: false, revealTip: true });
assert.deepEqual(branchClickEffect('select', true), { setScope: true, revealTip: true });
```

- [x] **Step 2: 跑测试确认失败**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/lib/__tests__/branchOptions.test.ts"`
Expected: FAIL —— `branchClickEffect is not a function` / 模块不存在

- [x] **Step 3: 实现类型、默认值、`normalizeBranchOptions`、`branchClickEffect`**

`normalizeBranchOptions` 照 `store/logStore.ts:188` `loadOptions()` 的逐字段姿势：`clickBehavior` 必须是两个字面量之一否则回默认（不能 `?? ` 了事，损坏值是 `'foo'` 这种）。**（2026-12-15 裁定，控制者实测：种子 `{"showTags":"junk"}` 经 `??` 原样穿过并被后续 patch 再归一化永久自续）** 三个布尔同理不能 `??` 了事：只认真布尔（`typeof stored.X === 'boolean' ? stored.X : 默认`），类型损坏值一并回默认——合法写入方只有菜单开关，永远传真布尔，收紧零代价。`branchClickEffect` 就是 Step 1 那张表的函数式写法。

- [x] **Step 4: 加双语文案**

`branch_en` 与 `branch_zh` 各加同一批 key（**zh 必须与 en 一一对应**，`check-i18n` 拦漏一边）：

| key | en | zh |
| --- | --- | --- |
| `optionsMenu` | `Branch Pane Options` | `分支面板选项` |
| `clickWhenHeader` | `When Clicking` | `点击时` |
| `clickSelect` | `Select Branch` | `选中分支` |
| `clickFilter` | `Filter by Branch` | `筛选分支` |
| `updateFilterOnClick` | `Update Branch Filter on Click` | `更新分支筛选器` |
| `updateFilterDisabledHint` | `Always on while clicking filters by branch` | `点击方式为「筛选分支」时始终生效` |
| `navigateToHead` | `Navigate to Branch Head in Log` | `在日志中导航到分支 Head` |
| `groupByFolder` | `Group by Directories` | `按目录分组` |
| `showTags` | `Show Tags` | `显示标签` |
| `readOnlyInDetached` | `Branch options are read-only in a detached pane` | `独立窗口中分支选项只读` |
| `navigateHeadNoHead` | `No branch is checked out, so there is no branch head to navigate to` | `当前未检出分支，没有分支 Head 可导航` |
| `branchSearch` | `Branch` | `分支` |

`branchSearch` 是**新 key**（隐藏标签时替换 `log.branchSearch` 的「分支或标签」；`log.ts` 那两个既有 key 不动，别改别人的文案）。

- [x] **Step 5: 写菜单构建的失败测试**

在同一测试文件里追加，用假 `t`（`const t = (k: string) => k`）与本地小 helper
`const byId = (menu: MenuEntry[], id: string) => menu.find((e) => e.id === id);`。`input` 的构造必须带齐
`BranchOptionsMenuInput` 的全部字段（含 `headAvailable` 与 `onNavigateToHead`），下面统一用一个
`const input = (over: Partial<BranchOptionsMenuInput>) => ({ t, options: DEFAULT_BRANCH_OPTIONS, readOnly: false, headAvailable: true, onPatch, onNavigateToHead: () => {}, ...over });`
工厂，免得每处重抄：

```ts
const menu = buildBranchOptionsMenu(input({}));
// 顶层五项 + 一个分隔（分隔无 id，故先按 type 过滤）：
// 点击时▸ / 更新分支筛选器 / 导航 / (sep) / 按目录分组 / 显示标签
const ids = menu.filter((e) => e.type === 'item').map((e) => e.id);
assert.deepEqual(ids, ['click', 'update-filter', 'navigate-head', 'group', 'show-tags']);
assert.equal(menu.length, 6, '五项之间只插一条分隔');
// 子菜单挂在「点击时」上，且父项无 onSelect（ContextMenu 的契约：带 children 的项永不触发 onSelect）
const click = menu[0] as MenuItemEntry;
assert.ok(click.children && click.children.length === 2);
assert.equal(click.onSelect, undefined);
// filter 档（= 默认）下「更新分支筛选器」灰显并给理由（不是隐藏）
assert.equal((byId(menu, 'update-filter') as MenuItemEntry).disabled, true);
assert.equal((byId(menu, 'update-filter') as MenuItemEntry).hint, 'branch.updateFilterDisabledHint');
// detached：五个可写条目（两个互斥子项 + 更新筛选器 + 分组 + 标签）灰显 + 同一条 hint，
// 但导航项仍可用（Review Focus 第 4 条）
const ro = buildBranchOptionsMenu(input({ readOnly: true }));
for (const id of ['click-select', 'click-filter', 'update-filter', 'group', 'show-tags']) {
  assert.equal((byId(ro, id) as MenuItemEntry).hint, 'branch.readOnlyInDetached');
  assert.equal((byId(ro, id) as MenuItemEntry).disabled, true);
}
assert.equal((byId(ro, 'navigate-head') as MenuItemEntry).disabled, false);
// detached HEAD 没有 HEAD 分支可导航：灰显 + 专属理由
const detached = buildBranchOptionsMenu(input({ headAvailable: false }));
assert.equal((byId(detached, 'navigate-head') as MenuItemEntry).disabled, true);
```

- [x] **Step 6: 跑测试确认失败**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/lib/__tests__/branchOptions.test.ts"`
Expected: FAIL —— `buildBranchOptionsMenu is not a function`

- [x] **Step 7: 实现 `buildBranchOptionsMenu`**

返回 5 个 `item(...)` + 一条 `separator()`（插在 `navigate-head` 与 `group` 之间，共 6 个条目；
Step 5 的 id 断言先按 `type === 'item'` 过滤，分隔不带 id）。要点：`click` 项带 `children: [选中, 筛选]`、两个子项各带 `checked`；`update-filter` / `group` / `show-tags` 带 `checked`；`update-filter` 在 `clickBehavior === 'filter'` 时 `disabled: true` + `hint`；`readOnly` 为真时那五个可写条目（含 `click` 的两个子项）一律 `disabled` + `hint: t('branch.readOnlyInDetached')`；`navigate-head` 在 `headAvailable === false`（detached HEAD）时 `disabled: true` + `hint: t('branch.navigateHeadNoHead')`，否则 `onSelect: () => input.onNavigateToHead()`。每个开关的 `onSelect` 调 `input.onPatch({ <该字段>: !当前值 })`。

- [x] **Step 8: 跑测试与文案门禁确认通过**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/lib/__tests__/branchOptions.test.ts" && npm run check-i18n`
Expected: 测试 PASS；`check-i18n` 退出码 0

> 本任务不提交。

---

### Task 4: `store/branchOptions.ts` 持久化 + detached 只读

**Files:**
- Create: `ui/src/store/branchOptions.ts`
- Modify: `ui/src/lib/branchOptions.ts`（`readOnly` 判定所需的窗口角色读取放 store 侧，lib 保持纯净）
- Test: `ui/src/store/__tests__/branchOptions.test.ts`（新建）

**Interfaces:**
- Consumes: Task 3 的 `BRANCH_OPTIONS_KEY` / `BranchOptions` / `BranchClickBehavior` / `DEFAULT_BRANCH_OPTIONS` / `normalizeBranchOptions`；`lib/storage.ts` 的 `readJson` / `writeJson`；`lib/windowRole.ts` 的 `isDetachedWindow`
- Produces: `useBranchOptions`（zustand）暴露 `options: BranchOptions`、`readOnly: boolean`、`patch(patch: Partial<BranchOptions>): void`

- [x] **Step 1: 写失败的持久化测试**

`ui/src/store/__tests__/branchOptions.test.ts`，照 `store/__tests__/logSort.test.ts` 的姿势 `import '../__tests__/harness.mjs'`（harness 已提供 `window.localStorage` shim）：

```ts
const store = useBranchOptions.getState();
store.patch({ showTags: false });
assert.equal(useBranchOptions.getState().options.showTags, false);
// 落盘的是整包，读回要等价
const persisted = JSON.parse(localStorage.getItem('ai-git.branchOptions')!);
assert.equal(persisted.showTags, false);
// 损坏的存储不能把面板带崩：逐字段回默认
localStorage.setItem('ai-git.branchOptions', JSON.stringify({ clickBehavior: 'teleport', showTags: false }));
assert.deepEqual(normalizeBranchOptions(JSON.parse(localStorage.getItem('ai-git.branchOptions')!)), {
  ...DEFAULT_BRANCH_OPTIONS, showTags: false,
});
```

- [x] **Step 2: 跑测试确认失败**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/store/__tests__/branchOptions.test.ts"`
Expected: FAIL —— 模块不存在

- [x] **Step 3: 实现 store**

`create<BranchOptionsState>((set, get) => ({ ... }))`，照 `store/logStore.ts:674` 的写法。初值 `normalizeBranchOptions(readJson<Partial<BranchOptions>>(BRANCH_OPTIONS_KEY, {}))`；`readOnly: isDetachedWindow()`（`lib/windowRole.ts` 导出）；`patch` 先 `set({ options: normalizeBranchOptions({ ...get().options, ...patch }) })`，**`readOnly` 时直接 return、连 `writeJson` 都不发**（`storage.ts:40` 本来就丢弃，这里不写是为了不让用户以为保存了）。

- [x] **Step 4: 跑测试确认通过**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/store/__tests__/branchOptions.test.ts"`
Expected: PASS

- [x] **Step 5: 加 detached 静默写入的契约断言**

同一测试文件追加一条读源断言（harness 无 Tauri，`isDetachedWindow()` 恒 false，跑不出真实 detached 分支 —— 这是本仓库对"跑不出来的接线"的既有姿势，同 `list-nav-wiring.test.ts`）：断言 `store/branchOptions.ts` 里 `writeJson(` 之前存在 `if (get().readOnly) return;`（或等价早退），并注明理由：`storage.ts:40` 会静默丢弃 detached 窗口的写入，让 UI 当场生效而重启蒸发是本次禁止的失败模式。

- [x] **Step 6: 跑测试与类型确认通过**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/store/__tests__/branchOptions.test.ts" && npm run typecheck`
Expected: PASS + 退出码 0

> 本任务不提交。

---

### Task 5: 左栏 ⚙ 换成选项菜单

**Files:**
- Modify: `ui/src/lib/branchRail.ts:33`（`BRANCH_RAIL_ITEM_IDS`）、`:46`（`BRANCH_RAIL_TAIL_IDS`）、`:130`（`buildBranchRail` 返回的最后一项）
- Modify: `ui/src/components/log/BranchRail.tsx:58`（`iconFor` 的 `case 'settings'` → `case 'options'`；
  **原计划漏列**——`BranchRailItemId` 是字面量联合，id 一改名这里不编译，齿轮也没图标。图标仍用齿轮，形不变、换的只是行为）
- Modify: `ui/src/components/log/BranchPane.tsx:877-880`（`case 'settings'` 那一段）
- Modify: `ui/src/components/log/BranchPane.tsx:1251-1259`（`show-head` 改用 tip OID —— 本任务顺带修的既有 bug）
- Modify: `ui/src/lib/__tests__/branchRail.test.ts:64`
- Modify: `ui/src/__tests__/settingsEntries.test.ts:60-73`（**整条测试的立场翻转**）
- Modify: `ui/src/__tests__/branchTreeNav.test.ts`（末尾追加一条 `show-head` 断言；Task 6 改的是 :178-180，两处不重叠）
- Test: 上述三个既有测试文件

**Interfaces:**
- Consumes: Task 3 的 `buildBranchOptionsMenu`；Task 4 的 `useBranchOptions`
- Produces: 左栏 id `'options'`（替换 `'settings'`，仍在 tail 组、仍在末位）

- [x] **Step 1: 翻转 `branchRail.test.ts` 的 id 期望**

`:64` 的 `for (const id of ['newBranch', 'newTag', 'collapse', 'settings'])` 改成 `[..., 'options']`；文件里若有 `'settings'` 字样注释同步改。`:30`/`:36` 两条用 `BRANCH_RAIL_ITEM_IDS` 的断言**不用改**（它们跟着常量走）—— 正因如此 Step 3 会先红。

- [x] **Step 2: 翻转 `settingsEntries.test.ts:60`**

把那条 `test('rail gear opens the settings dialog itself, not a menu', ...)` 整体改为它的反面（这条测试的存在理由已被 D187 推翻）：

```ts
test('rail gear opens the branch pane's own options menu, not the settings dialog', () => {
  const arm = switchArm(branchPane, 'options');
  assert.match(arm, /openMenuForAnchor/);
  assert.match(arm, /buildBranchOptionsMenu/);
  // 左栏不再有任何通往全局设置对话框的路径：那是标题栏齿轮的职责。
  // 注意 switchArm 在找不到分支时 assert.ok 抛错，所以这里用 doesNotMatch 整源判定，
  // 不要写 switchArm(branchPane, 'settings')（那会抛 "no `case 'settings'` arm"）。
  assert.doesNotMatch(branchPane, /case 'settings':/);
});
```

保留 `:67` 那条「不传 `section`」的断言（菜单直达不了对话框，它天然成立，仍是有效护栏）；把文件头注释里「The branch tree has no settings of its own」那段改写为 D187 的立场，并注 `DESIGN.md D187`。

- [x] **Step 3: 跑两个测试确认失败**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/lib/__tests__/branchRail.test.ts" "src/__tests__/settingsEntries.test.ts"`
Expected: FAIL —— rail 仍发 `'settings'`，`switchArm(branchPane, 'options')` 找不到分支

- [x] **Step 4: 改 `branchRail.ts` 的 id**

`BRANCH_RAIL_ITEM_IDS` 与 `BRANCH_RAIL_TAIL_IDS` 里 `'settings'` → `'options'`（**位置不变**：仍在末位、仍在 tail），`buildBranchRail` 最后一项改为 `{ id: 'options', labelKey: 'branch.optionsMenu', disabled: false }`。**不要动** `BRANCH_RAIL_EXCLUDED` 与文件头那段"无目标动词"论证 —— spec §4.4 已论证菜单仍是无目标动词集（导航项作用于 `headBranch`，不是指针所在行）。

- [x] **Step 5: 接线 `BranchPane`**

`onRailActivate(id: BranchRailItemId, anchor: HTMLElement | null)`（:826）**已经把按钮元素交进来了** ——
`compare` 那条 case（:835-845）就是拿它做 `openMenuForAnchor(anchor, ...)` 的现成样板，照它写。
`case 'settings'`（:878）改名 `case 'options'`，body 换成：

```ts
case 'options': {
  if (!anchor) return;
  openMenuForAnchor(
    anchor,
    buildBranchOptionsMenu({
      t, options, readOnly,
      headAvailable: currentHeadId !== null,  // :351，detached 时为 null
      onPatch: patch,
      // 用 tip OID，不是分支名（理由见本任务 Interfaces 下的说明）；OID 由本闭包持有，
      // 所以 builder 只需要 headAvailable，不必再收一个 oid 参数。
      onNavigateToHead: () => {
        setLogTab('log');
        if (currentHeadId) void useLogStore.getState().selectCommit(repoId ?? '', currentHeadId);
      },
    }),
  );
  break;
}
```

`BranchPane.tsx:41` 已 import `openMenuForAnchor`；顶部按既有选择器风格订阅 `useBranchOptions`
（`options` / `readOnly` / `patch`）。`setLogTab`（:86）、`repoId`（:80）、`currentHead`（:809）、
`currentHeadId`（:351）、`useLogStore` 都是本文件已有的量，**不要新增 import**。**不要动** `case 'collapse'` 与其它 case。

> `selectCommit` 填的是**详情面板**（`store/logStore.ts:866` 起），列表的高亮行是 `CommitListPane`
> 自己的 `activeRow` 局部态（:744），二者本就不联动 —— 这不是本次引入的，`show-head` 今天同样如此。
> 本任务不许顺手去改这个联动。

- [x] **Step 6: 修 `show-head` 并钉住它**

`case 'options'` 与 HEAD 右键菜单的 `show-head`（:1251-1259）是同一个动词的两个入口，后者今天必然报错
（理由见本任务 Interfaces 下的说明）。把 `:1257` 的 `currentHead` 换成 `currentHeadId`
（`disabled`/`title` 仍可留着 `currentHead`：那是给人看的分支名，只有送进 `selectCommit` 的那一位要 OID）。
在 `branchTreeNav.test.ts` 末尾追加一条读源断言，防它再漂回名字（该文件 :33 已有模块级 `pane`）：

```ts
test('the two branch-head entry points both hand selectCommit a tip OID, never a branch name', () => {
  // 分支名过不了 core/src/domain/ids.rs:137 的长度校验，详情面板只会报 invalid_oid。
  const headMenu = between(pane, "id: 'show-head'", "id: 'copy-head'");
  assert.match(headMenu, /selectCommit\(repoId \?\? '', currentHeadId\)/);
  assert.doesNotMatch(headMenu, /selectCommit\(repoId \?\? '', currentHead\)/);
});
```

先跑一次确认它**红**（`currentHead` 仍在），改完再跑确认**绿**：
`cd ui && node --test --import ./scripts/test-loader.mjs "src/__tests__/branchTreeNav.test.ts"`

- [x] **Step 7: 跑测试确认通过**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/lib/__tests__/branchRail.test.ts" "src/__tests__/settingsEntries.test.ts" "src/__tests__/branchTreeNav.test.ts"`
Expected: PASS ×3

- [x] **Step 8: 跑样式与全量类型门禁**

Run: `cd ui && npm run check-styles && npm run typecheck`
Expected: 都退出码 0（`check-styles` 会拦残留的 `settings` 相关类名漂移）

> 本任务不提交。

---

### Task 6: 把四个偏好接到分支树上

**Files:**
- Modify: `ui/src/components/log/BranchPane.tsx` —— `:901`（`localTree`）、`:914`（remote `tree:`）、`:921`（`tags`）、`:1084` / `:1137` / `:1374`（三处 `focusRef`）、`:1210`（placeholder）、`:1272` / `:1292` / `:1340`（三个 section）、`:1054`（`activeRowId` 清理）
- Modify: `ui/src/__tests__/branchTreeNav.test.ts:178-180`
- Modify: `ui/src/__tests__/gitTabScope.test.ts:72,74,79`（**同一批字面量断言，两个文件都有**）+ 追加对偶用例
- Test: 上述两个既有测试文件 + Task 3 的 `branchOptions.test.ts`

**Interfaces:**
- Consumes: Task 3 的 `branchClickEffect`；Task 4 的 `useBranchOptions`；`store/logStore` 的 `focusRef(refKey)`（:723）与 `selectCommit(repoId, id)`（:866）
- Produces: 无（终端任务）

- [x] **Step 1: 翻转两个文件里的同一批字面量断言**

`gitTabScope.test.ts:72` / `:74` / `:79` 与 `branchTreeNav.test.ts:178-180` 钉的是**同一批**
`onClick={() => focusRef(refKey)}` 字面量，Step 3 改 onClick 后**两处都会红**，只翻一个文件测试套件仍不绿。
两个文件都：把本地/远端/tag 三处改成走 `handleRowClick`；**保留** `focusRef(null)`（HEAD 行清除手势
不受偏好影响）、`:79`/`:181` 那条「不得用 `toggleBranch`」、以及 `:183-184` 两条双击断言。改完在注释里说明：键盘
Enter/Space 仍以 `.click()` 收尾（`branchTreeNav.test.ts` :98 的既有论证），所以行的新 `onClick`
就是键盘的语义，两处不会漂移。

注意 `gitTabScope.test.ts` **没有**模块级 `markup`/`pane` 常量 —— 它每个测试自己
`const pane = code(read('components', 'log', 'BranchPane.tsx'));`（:68 是现成的样板），新加的用例照它写。
同一文件末尾追加 select 档不收窄的契约（Step 1 就要它为红，所以它和翻转同批写）：

```ts
test('BranchPane: clicking a row under 「选中分支」 reveals the tip without touching the scope', () => {
  const pane = code(read('components', 'log', 'BranchPane.tsx'));
  // 纯函数层（branchOptions.test.ts）已钉住语义表；这里钉 pane 真按表办事。
  assert.match(pane, /branchClickEffect\(/);
  assert.match(pane, /if \(effect\.setScope\)/);
  assert.match(pane, /if \(effect\.revealTip\)/);
});
```

- [x] **Step 2: 跑两个测试确认失败**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/__tests__/branchTreeNav.test.ts" "src/__tests__/gitTabScope.test.ts"`
Expected: FAIL —— `handleRowClick` / `branchClickEffect` 在 pane 里还不存在

- [x] **Step 3: 实现 `handleRowClick`**

在 `BranchPane` 内 `showInLog`（:525）附近加：

```ts
/** 行的单击语义由 branchOptions 的表决定（D187）；键盘 Enter/Space 走 .click()，因此自动同义。 */
const handleRowClick = (refKey: string, tipOid: string) => {
  const effect = branchClickEffect(options.clickBehavior, options.updateFilterOnClick);
  if (effect.setScope) focusRef(refKey);
  if (effect.revealTip && repoId) {
    void selectCommit(repoId, tipOid);
    setLogTab('log'); // 跳提交必须把日志带上来，照 showInLog（:525）的既有做法
  }
};
```

三处调用点改成把**原来那两个表达式原样搬进参数位**，好让 Step 1 保留的字面量继续存在：
`:1374` → `onClick={() => handleRowClick(tagRefKey(tag.name), tag.id)}`；`:1084` / `:1137` →
`onClick={() => handleRowClick(refKey, branch.id)}`（两处的 `const refKey = …` 上一行留着别动）。
`BranchDto` 与 `TagDto` 都带 `id`（`api/types.ts:450-458`），`RemoteGroupDto.branches` 就是
`BranchDto[]`，所以三种行都拿得到 tip oid。

**不要动** `:526`（菜单的「在日志中打开」恒筛选）、`:1247`（HEAD 行的 `focusRef(null)`）、
`CommitListPane.tsx:778`（那是提交列表的 ref **拖放**落点 `if (key) focusRef(key);`，
`logHeaderAndScope.test.ts:117` 钉住它是单 ref 手势 —— 不是点击，本偏好管不着；同文件的
`Branch ⌄` chip 菜单走 `toggleBranch`，与本偏好无关）。

- [x] **Step 4: 接「按目录分组」**

`localTree`（:901）与远端的 `tree:`（:914 附近）：`groupByFolder` 为假时**不调** `foldBranches`，
直接给 `renderNodes`（:1160）喂**扁平叶子节点数组**，形状是

```ts
local.map((branch) => ({ kind: 'leaf' as const, name: branch.name, branch }))
```

`name` 必须是**完整分支名**而非末段：行文本渲染的是 `leaf.name`（:1099 的
`<span className="ag-branch-name">{leaf.name}</span>`），折叠态下它是末段，平铺态下若还用末段，
`feature/a` 与 `release/a` 会同时显示成 `a`。扁平数组走的是同一个 `renderNodes` + 同一个 `leaf`
回调，所以 `localLeaf` / `remoteLeafFor` 里那些 `branch.name` 的判定（收藏、refKey、比较）不受影响。

**不要清空 `foldedFolders`（:123）**：只让渲染不看它，开回来用户自己折的折叠还在（spec §4.4 判断 2）。

- [x] **Step 5: 接「显示标签」**

`:921` 的 `tags` memo：`showTags` 为假时返回 `[]`（tag 因此**不进** `matchesBranch`，搜索命中数与可见行一致 —— Review Focus 第 3 条）。`:1340` 的整个 `ag-branch-section`（Tags 区，含折叠头）在 `showTags` 为假时**整块不渲染**，不是只藏叶子行；连带确认 `:816` 的 `collapseAction({ local, remotes, tags })` 与 `:1054` 的 `activeRowId` 清理 effect 认这个消失（两者已把 `tagsOpen`/`tags` 放进依赖，`tags = []` 会让 `navRows()` 少掉整段 —— Review Focus 第 2 条：`activeRowId` 指向消失的行时必须重指，不能留在原地）。`:1210` 的 placeholder：`showTags` 为假时用 `t('branch.branchSearch')`（「分支」），否则保持 `t('log.branchSearch')`（「分支或标签」）。

- [x] **Step 6: 跑测试确认通过**

Run: `cd ui && node --test --import ./scripts/test-loader.mjs "src/__tests__/branchTreeNav.test.ts" "src/__tests__/gitTabScope.test.ts" "src/lib/__tests__/branchOptions.test.ts"`
Expected: PASS ×3

**钉住义务（2026-12-15 裁定，控制者 + 评审实测：把下面任何一处翻成常量，两套测试全绿）**
上面三处门控是**本任务的交付物本身**，而 `check-*` 门禁不看 TSX 接线、Task 7 的肉眼确认是一次性人工眼，
两者都不构成永久回归网 —— 所以每个偏好接线都要有一条源码正则钉住「闸存在且读的是这个偏好」，
并按仓库既有的逐字正则机器（`:119` 钉依赖数组那几条）逐条变异证明红/绿：
1. `localTree` 体内的 `branchOptions.groupByFolder ?`（:901 处）；
2. 远端 `tree:` 体内的同一偏好的第二处（:914 处）—— 与 1 分别钉，别只数一次；
3. `tags` memo 体内的 `branchOptions.showTags ?`（:921 处，缺它则隐藏中的 tag 仍进 `matchesBranch`）；
4. JSX 里 Tags 整段的 `{branchOptions.showTags ? (` 与 placeholder 的双键三元；
5. Step 1 那个对偶用例只钉了 `if (effect.setScope)` / `if (effect.revealTip)` 两个**判断头**，
   头下的效果体同样要钉（`revealTip` 分支里的 `selectCommit`，以及 `setScope` 分支里的 `focusRef(refKey)`），
   否则用例名只兑现了一半。
6. **钉"闸"必须带左锚，否则拦不住取反**。实测（复审 2026-12-15）：无左锚的内联表达式正则
   对 `!branchOptions.groupByFolder ? fold : 平铺` 这种**取反**变异照样绿；带标签锚的两条
   （`tree: ` / `placeholder=\{t\(`）能拦。所以每条闸断言要么锚住语句起始
   （`\(\s*`、`\(\(\)\s*=>\s*\(`、`\{\s*`），要么钉完整两臂；并要求「取反变异转红」作为验收。
7. **注释不得夸大了断言的实际覆盖面**——`gitTabScope` 曾写过「setScope 分支体内不许换成
   `toggleBranch`」而该分支体无任何断言。永真式断言（结构上不可能失败的 `assert.ok(!…)`）一律删除。

- [x] **Step 7: 跑全部门禁**

Run: `cd ui && npm run typecheck && npm test`
Expected: 类型 0 错；全量测试全绿（含 Task 2/3/4/5 的新增文件）

> 本任务不提交。

---

### Task 7: 全量门禁与三档肉眼确认

**Files:** 无新增（仅必要时按失败回改）

**Interfaces:** Consumes: Task 1–6 的全部产出；Produces: 可交付判定

- [x] **Step 1: 六个一致性门禁**

Run: `cd ui && npm run check-values && npm run check-styles && npm run check-i18n && npm run check-bindings && npm run check-citations && npm run check-coordinates`
Expected: 六条退出码全 0

- [x] **Step 2: 构建 + 全量测试**

Run: `cd ui && npm run build && npm test`
Expected: 构建成功；测试全绿

- [x] **Step 3: 三档主题肉眼确认**

> **（2026-12-15 控制者裁定，计划原文缺陷修正）** 原写 `cd ui && npm run dev` 打不开仓库：
> `store/openStore.ts:88` 明确记录「纯浏览器预览没有文件系统可扫描」，`App.tsx:473` 在非 Tauri 下直接 return
> ⇒ 浏览器里只有外壳，**看不到分支树、⚙ 菜单、三面板真实接缝**，本步的 5 个判定点全都落空。
> 真验证必须走 Tauri 外壳：**`cargo tauri dev`**（`src-tauri/tauri.conf.json` 的 `beforeDevCommand`
> 会自己拉起 `npm --prefix ui run dev`，`devUrl` = `http://127.0.0.1:1450`，与 `vite.config.ts` 的
> `port: 1450 / strictPort: true` 对齐；首次 Rust 编译数分钟）。经用户裁定选择真应用而非截图/仅 CSS。

用真应用（或用户提供的截图）在深色 std / 深色 HC / 浅色 std 三档下逐一确认：
1. 深色：三个面板之间的缝与面板同色（一体），**窗口外圈四边仍是 `#26282d`**（Review Focus 第 1 条）。
2. 浅色：缝仍是可见的 `#e9ebf0` 沟，视觉与改动前无差异。
3. 头部：渐变向下融进 header 下方那 2px，没有硬切断感；repo tab 药丸与 ↑/↓ 收发标记仍清楚。
4. hover 面板之间能看见拖拽手柄握把（Review Focus 第 5 条）。
5. 分支面板 ⚙ 打开五项菜单；切「按目录分组」「显示标签」看树与搜索框占位符同步；键盘方向键在标签隐藏后不落空（Review Focus 第 2 条）。

- [x] **Step 4: 确认没留下半成品**

Run: `cd ui && grep -rn "case 'settings'" src/components/log/BranchPane.tsx; grep -rn "id: 'settings'" src/lib/branchRail.ts; grep -c "^| D187 |" ../DESIGN.md`
Expected: 前两条**无输出**；第三条 `1`

> 本任务不提交（本仓库非 git 仓库）。
