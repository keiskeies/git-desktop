# IDEA Git 插件对标审计与优化设计

| 项 | 内容 |
| --- | --- |
| 文档版本 | v1.0（评审稿，2026-12-25） |
| 产品 | git-desktop（`D:\item\ai-git`） |
| 代码基线 | `main` @ `a0aa466`（chore: rename product to git-desktop），工作区干净 |
| 对标对象 | JetBrains IntelliJ IDEA 2026.3 — Version control integration / Git 官方文档（20 篇） |
| 文档索引 | https://www.jetbrains.com/help/idea/llms-version-control-integration.txt |
| 证据 | 官方文档 `.html.md` 缓存（`.tmp/idea-docs/`，20 篇 HTTP 200）+ core / ui 源码走查 |
| 关联 | [DESIGN.md](../DESIGN.md) §2.11 补漏清单（`:550`）、D15（changelists 不采纳，`:566`）、D32（错误要诚实）、D96（游标分页） |
| 限制 | 未安装 IDEA 实机比对视窗；IDEA 行为以 2026.3 英文文档为准；行号基于 `a0aa466`，代码变动后须重核 |

> 本文是**审计 + 设计 + 实施任务书**三合一。第 5 节是经评审决定在本轮实施的设计，第 7 节把它们拆成可并行的工作包；第 4 节解释每一条为什么是流程断点，而不是菜单少了一项。

---

## 1. 结论先行

1. **主干流程不是缺功能，而是缺「最后一跳」**。IDEA 2026.3 的 Log 筛选轴（文本/正则/大小写、分支多选、作者、日期、路径、三种排序）在 git-desktop 已有等价物；缺的是 Graph Options 的 **Show First Parent / No Merges**，以及与文件历史、分支窗相连的入口。
2. **历史改写「能到但太慢」**。`InteractiveRebaseDialog` 已支持 `pick/reword/edit/squash/fixup/drop` 六种动作，`domain/rebase.rs` 的 `RebaseTodo::validate` 是权威校验；但 IDEA 的 Log 右键一步到位的 **Squash Commits / Fixup / Squash Into** 在 git-desktop 缺失，用户必须手工构造等价 todo。
3. **分支窗缺两组高频命令**：`Show Diff with Working Tree`（拿分支 tip 与当前工作区比较）与 `Checkout and Rebase onto <current>`。这两者的**引擎能力都已存在**（`compare_local`、`start_rebase`），只是 BranchPane 没挂入口。
4. **「跳转到 Hash」被折叠进了搜索框的启发式**：搜索框把 4–64 位十六进制串当 hash（`CommitListPane.tsx:142`），所以 hash 能「碰巧」用，而 branch / tag 名被当作提交信息文本过滤。IDEA 的 `Go to Hash/Branch/Tag` 是显式动作。
5. **File History 只有 `--follow` + 翻页**（`core/src/adapters/cli.rs:2319`），缺 IDEA 的分支过滤。file history lint 与笔记见 D5；其余 view options / Show All Affected Files / renaming 列 / selection history 数据层尚未有承载，列为 P2，不硬做。
6. **诚实性缺口**：Log 的 `Not Cherry-Picked` 仍是 `disabled` 菜单占位（`CommitListPane.tsx:377`、`:1003`）。引擎没有 patch-id 等价检测，本轮**删除占位**而不是造一个假功能；待引擎具备后再回来。
7. 本轮落地（详见 §5–§7）：**logfilter、rewrite、branch、goto、filehistory、cleanup** 六个并行工作包。公共约束：不改现有筛选的游标语义、不越过保护分支守卫、不新增魔数、i18n 9 语种同步、绑定由 Rust 生成而不是手写。

---

## 2. 调研方法与证据边界

### 2.1 官方资料

- 索引：<https://www.jetbrains.com/help/idea/llms-version-control-integration.txt>（2026-12-25 拉取）。
- 从索引挑出与 Git 桌面客户端相关且非 IDE 独家的 20 篇，统一抓 `.html.md` 渲染版：UTF-8、带原文行号，存 `.tmp/idea-docs/<slug>.md`，`manifest.json` 记录 URL / 字节数 / HTTP 状态（均 200）。清单见 §10。
- 引用方式：`log-tab.md:130` 指缓存文件的第 130 行；**不是**在线页面行号。官方页面随后改写不影响本审计的可复核性（缓存随仓库 ignored）。

### 2.2 代码证据

- 基线 `a0aa466`。用 `rg` / 读文件定位，逐条核对到 struct、命令分支、React 组件与样式；引文写作 `path:line`（如 `core/src/domain/logwalk.rs:77`）。
- 判断「已有」必须能在源码里追到至少一条 UI 入口 + 一条引擎命令；只有常量、类型或测试不算完成。
- 引文可能随代码变化漂移：后续实现改动后，以源码为准；文档里不写可点击的 `file:line` 链接，避免 `scripts/check-coordinates.mjs` 等门禁误报（该脚本只扫 DESIGN.md，但本文保持同一写法更稳）。

### 2.3 证据限制

- 没有在本机装 IDEA 2026.3 做像素级比对：文档描述的能力/文案/菜单名来自官方文档，**排序、分组、默认值等细节**在文档没写的部分不臆测。
- 没有真实远端做 force-push 实测；凡是需要远端配合的断言本设计都不采用。
- 未修改 `DESIGN.md` 的既有结论；若本文与 DESIGN 冲突，§1/§4 的实测证据优先，后续可另开一次文档同步。

---

## 3. 能力矩阵（IDEA 2026.3 → git-desktop）

图例：✅ 已有等价物；🟡 部分/入口不完整；⬜ 本轮不做（理由见 §6）；🧱 本轮落地。

| IDEA 能力 | git-desktop 现状 | 证据 | 差距 / 决策 |
| --- | --- | --- | --- |
| Log 文本筛选（Regex / Match Case） | ✅ 有；`regex` + `matchCase` 随 filter 下发 | `core/src/api/mod.rs:746`；`ui/src/components/log/CommitListPane.tsx:126` | 无 |
| 分支 / 作者 / 日期 / 路径 筛选 | ✅ 有（分支多选、作者、日期区间、路径前缀） | `logStore.ts:362`、`:457`、`:464`；`logwalk.rs:77` | 分支以 ref key 选中（多选），不是 IDEA 的「Branch 下拉」，更强 |
| 排序：committer date / author date / 拓扑 | ✅ 有（`committer_time` 默认、`author_time`、`topo`） | `api/mod.rs:781`；`CommitListPane.tsx:288` | 命名 `By commit date` 与我们一致 |
| Graph Options → Show First Parent | 🧱 无：`LogFilterDto` 无布尔轴，walker 对每个 commit 的 `parents` 全量入堆 | `logwalk.rs:77`、`:918`；`api/mod.rs:746` | 本轮加 `first_parent`，只走第一父，且见 §5.1 |
| Graph Options → No Merges | 🧱 无 | `logwalk.rs:226` `matches` 无 merge 判定 | 本轮加 `no_merges`，`parents.len() > 1` 的行不显示（但继续走其父） |
| Graph Options → Collapse Linear Branches | ⬜ 无 | `ui/src/components/log/CommitGraph.tsx`（泳道绘制） | 依赖 graph lane 折叠，工作量大、易引入错误连线；P2 |
| Go to Hash / Branch / Tag | 🟡 只有搜索框把 hex 当 hash | `CommitListPane.tsx:142`；`logStore.ts:642`（`filter.hash`） | 🧱 本轮显式对话框（§5.4）：hash 或 ref 名，选中并滚动 |
| Show My Branches（只显示本人创建的分支） | ⬜ 无 | `BranchDto` 无 author；`core/src/app/branchtree.rs:48` | 需要 creator/author 元数据；pull 不到可靠来源就不猜，推迟 |
| Recent branches（最多 5 个最近 checkout） | ⬜ 无 | `BranchPane.tsx` 无 recent 段 | P2：需要记录成功 checkout 的路径（localStorage 可做，非本轮） |
| Favorite branches / 置顶 | ✅ 有（localStorage `ai-git.favorites.*`） | `BranchPane.tsx:150`、`:561` | 无 |
| Fetch All Remotes | ✅ 有 | `BranchPane.tsx:814` | 无 |
| Squash Commits | 🧱 无快捷入口；只能打开 interactive rebase 手改 | `CommitListPane.tsx:1410`；`InteractiveRebaseDialog.tsx:15` | 本轮右键快捷（§5.2） |
| Fixup / Squash Into | 🧱 无 | 同上；`domain/rebase.rs:85` `validate` | 本轮在选中提交上固定 todo |
| Interactive rebase | ✅ 有（六动作、可拖动、双端校验） | `InteractiveRebaseDialog.tsx:15`；`core/src/adapters/git2.rs:1165` | 无 |
| Extract Selected Changes to Separate Commit | ⬜ 无 | grep 无 `extract` | 需要拆 commit + 重放两段，高风险；P2 |
| Drop / Drop Selected Changes / Revert / Undo / Reset | ✅ 有（含保护分支守卫） | `CommitListPane.tsx:1592`、`:1649`、`:1656`、`:1669`；`router.rs:1707` `refuse_if_head_protected` | 无 |
| Edit Commit Message (Reword) | ✅ 有 | `CommitListPane.tsx:1374`、`:1389` | 无 |
| Show Diff with Working Tree（分支窗） | 🟡 比较引擎与提交右键入口已有；**分支右键没有** | `session.rs:2642 compare_local`；`CommitListPane.tsx:1515`；`BranchPane.tsx` 无 | 🧱 本轮（§5.3） |
| Checkout and Rebase onto current（分支窗） | 🟡 `rebase current onto selected` 已有；反向「checkout 后 rebase 到当前」没有 | `BranchPane.tsx:620`；`git2.rs:3626`；`api/mod.rs:4250` | 🧱 本轮（§5.3），需要语义精确的 `upstream/new_base` |
| Compare with Branch / Local | ✅ 有 | `BranchPane.tsx:650`；`CommitListPane.tsx:1515` | 无 |
| File History（单文件历史） | ✅ 有 `--follow` 翻页 + 比较两版 + 取得版本 | `FileHistoryDialog.tsx:76`；`cli.rs:2319`；`session.rs:7300` | 缺分支过滤 |
| File History → 分支过滤 | 🧱 无（`FileHistory` 命令只有 `path/limit`） | `api/mod.rs:4381`；`api/types.ts:4067` | 本轮加可选 `rev`（§5.5） |
| File History → View Options / 重命名列 / Show All Affected Files / Show History for Selection / 目录历史 | ⬜ 无 | `FileHistoryDialog.tsx` 列仅 hash/summary/author/date | 数据层没有 rename 信息来源；统一 P2 |
| Show Changes to Parents（提交详情） | ⬜ 无：`CommitDetailDto` 只有单一 `changedFiles` | `api/types.ts:484` `CommitDetailDto` | 需 per-parent diff DTO/引擎读；P2 |
| Annotate / Blame | ✅ 有：Diff 行内 Annotate with Git Blame，可隐藏/忽略修订、返回起点 | `ui/src/components/diff/UnifiedView.tsx:17`；`ui/src/lib/commandRegistry.ts:328`；`ui/src/i18n/locales/diff.ts:52` | 无 |
| Push All up to Here | ✅ 有 | `CommitListPane.tsx:1533`；`BranchPane.tsx:593` | 无 |
| Cherry-pick | ✅ 有（多选也有） | `CommitListPane.tsx:1649` | 无 |
| Not Cherry-Picked 高亮 | ❌ 只有 `disabled` 占位 | `CommitListPane.tsx:377`、`:1003` | 🧱 cleanup：删占位（§5.6）；等 patch-id 后再做 |
| Worktrees / Patches / Tags / GPG 签名 / Changelists / Issue Tracker | 见 §6 | — | 不在本轮；前 4 项已有且非本轮主题，后 3 项不采纳或未定 |

---

## 4. 流程断点：不是「菜单少了」，是问题回答不了

### 4.1 找一条提交：hash 能用，branch/tag 不能用

1. 用户在 Log 顶部搜索框输入 7 位短 hash → 因为 `/^[0-9a-f]{4,64}$/i` 命中，变成 `filter.hash`，列表被过滤到那一条（`CommitListPane.tsx:142`）。**这是启发式，不是跳转**：它重新请求一次筛选后的页，不影响选中项，也不展开提交详情。
2. 用户输入 `origin/main` 或 `v1.2.0` → 被判成 `filter.text`，业务结果是「搜索提交说明」→ 通常零结果。没有分支名/标签名跳转入口。
3. 即使 hash 命中，若该 hash 在**当前已加载页之外**，过滤会在全历史里扫出来，但代价是重建筛选、丢上下文（分支范围、高亮、选中的详情）。IDEA 的 Go to Hash 是「在当前 log 中定位并选中」，`log-tab.md:135`、`investigate-changes.md:27`；找不到才报错。
4. **设计结果**：单独对话框（按钮 + 快捷键），输入接受完整/缩写 hex、本地/远端分支名、tag 名；在当前已加载行中找得到就选中并滚动到可见（现有虚拟列表有 `scrollToIndex`），找不到则用既有精确 hash 筛选跑一次，或明确报告「不在当前范围」而不是假装为零。

### 4.2 整理分支历史：能做但对普通用户太长

1. IDEA：在 Log 多选 2 个以上提交 → `Squash Commits`；或对某 commit → `Fixup` / `Squash Into`（`edit-project-history.md:73`、`:90`）。默认消息来自两条提交说明。
2. git-desktop：唯一入口是右键 `Interactive Rebase…` → 整段 `pick` 列表 → 手动把目标行改为 squash/fixup → 拖动验证 → 确认。对「只想合并最近两条」的人是 5 步起。
3. 现有引擎的权威约束（不能绕过）：`RebaseTodo::validate`（`domain/rebase.rs:85`）禁止首条 squash/fixup、要求至少一条保留、允许空 range 报错；开始前检查 `opsBlocked`（冲突/进行中的操作）与提交边界（`hasMore` 截断）。
4. **设计结果**：复用 `StartRebase`，不新造命令。弹出复用式对话框：目标链为「当前 HEAD 到被合并提交（含）」，对选中做 `pick …` + `fixup/squash`，并按 `validateRebaseEntries` 同一口径提前给出提示；提交后引擎仍是最终裁判。

### 4.3 分支窗：「看一下工作区差异」和「检出并 rebase 到当前」都要绕路

1. `Show Diff with Working Tree`：IDEA 在分支右键提供（`manage-branches.md:213`）。git-desktop 的比较对话框可以比 `rev ↔ 工作区`（`CompareLocal`），但**分支窗没有入口**；用户要到 Log 里找分支 tip 的 commit → 右键 `Compare with Working Tree`。
2. `Checkout and Rebase onto <current>`：IDEA 对远端分支也可，目标本地不存在就创建。我们的 `start_rebase` 会先把 HEAD 挪到 `upstream`，`new_base` 是 `--onto`，参数语义与「检出分支再 rebase 到当前分支」不同，需要明确映射（§5.3）。
3. 现有 `rebase current onto selected` 及保护分支守卫已存在；新入口要复用同一套 `opsBlocked` / `headProtected` 判定，不重新写布尔逻辑。

### 4.4 文件历史：只看当前分支？不，是全历史不可筛

1. `FileHistoryDialog` 调 `fileHistory` 命令（`types.ts:4067`），服务端 `git log --follow -- path`（`cli.rs:2319`）；没有分支/版本筛选。
2. 当同一路径在多个分支上被反复修改（release 分支 hotfix、main 主线），用户看到的是一锅粥的时间线；要回答「这个文件在 release/2.1 上长什么样」得自己切换 HEAD，历史立即改变，原对页也丢了。
3. `--follow` 与显式 rev 的组合需按 git 的真实行为测：`git log <rev> --follow -- <path>` 可用；不能带多个 rev。本轮 DTO 设计为**单一可选 rev**，不给多选，避免不支持组合。空串/全零不用；分支名或 OID 由引擎解析（`rev_parse` 的语义已在 `compare_local` 使用）。
4. **设计结果**：可选 `rev` 参数贯穿 API → router → session → port trait → CLI/gix 适配器 → UI 的 branch select。省略 = 原行为（HEAD）；选中分支后标题/空状态要说明作用域。

### 4.5 诚实性：一个不可能点亮的禁用项

`show-options` 菜单与另一处菜单各自有一条 `not-cherry` 禁用项，`hint` 说明尚未实现（`CommitListPane.tsx:377`、`:1003`）。商业产品里，一个永远灰着的勾选项既教不会用户它是什么，也占了菜单扫描成本；本轮删除并保留 locale 文案还是删除、由工作包按 `check-i18n` 的规则处理。等引擎实现 patch-id 等价检测后再加回来。

---

## 5. 本轮设计（P1，六个工作包）

### 5.1 logfilter：Graph Options 的两个筛选项

**IDEA 行为**（`log-tab.md:130`）：Log 右上 ⚙ → Graph Options 有 *Show First Parent*（只显示 first parent 链）与 *No Merges*（过滤 merge commit）。二者是**显示筛选**，改的是行集，不改变提交图算法本身。

**字段与契约**：

- `core/src/api/mod.rs` `LogFilterDto` 增两个 `#[serde(default)] bool`：`first_parent`、`no_merges`（camelCase 线上名 `firstParent` / `noMerges`）。`From<&LogFilterDto> for LogFilter` 原样透传。
- `core/src/domain/logwalk.rs` `LogFilter` 增同名字段（自动进入穷举的 `Eq/Hash` 与 `LogWalkIdentity`，不需要手工改 identity）。
  - `first_parent`：walker 对每个出堆 commit 的**父集**只取 `parents[0]`，其余不入堆。无父的根 commit 正常出。
  - `no_merges`：`matches()` 内对 `parents.len() > 1` 的行返回 false；**仍要把它的全部父入堆**，否则 merge 另一侧的提交会消失。（这是与「沿边走」最容易被写错的一处，必须有单测钉住。）
  - 二者同时为真：沿 first-parent 走，且 merge 行不显示 → 等价于纯 first-parent 线；不得产生重复或漏掉非 merge 的 first-parent 行。
  - 二者都**不算「用户输入的类型化筛选文本」**，但都**改变行集**：`is_active()` 必须计入，否则「已筛选」徽标、重置按钮与 `>` 计数会撒谎（`logwalk.rs:279`、`logwalk.rs:1497` 断言表）。
- `ui/src/store/logStore.ts`：state 增 `firstParent` / `noMerges`（默认 `false`，与 IDEA 默认一致）；`lastFilter` 会随之持久化/回放；`filterKeyOf` 必须把两个字段拼进 key（`logStore.ts:639`），按现有约定沿用 `FIELD_SEP`、布尔写法 `'1'/'0'`。
- `ui/src/api/types.ts` 的 `LogFilterDto` 与 `ui/src/api/bindings.ts` 的 Serialize/Deserialize 变体同步（**必须由 Rust 生成 + 手工审查 diff，不能凭记忆写**；`check-bindings` 会断言无多余字段）。
- 入口：`CommitListPane.tsx` 的 show-options 菜单（`CommitListPane.tsx:288-380`）在「Graph / 排序」区放两个 Checkbox/Menu.Item（沿用该菜单已有 `checked` 写法）；第二处菜单 `:1003` 同步。否则同一开关两处看法。
- i18n：在 `log` namespace 加 9 语种词组（en：`Show first parent` / `No merges`）。`check-i18n` 只扫字面 `t('log.xxx')`，键必须正好存在于全部 9 个对象。

**验收**：
1. `logwalk` 单测覆盖 (a) first-parent 跳过多父族；(b) no-merges 过滤行但保留父边；(c) 两者叠加；(d) `is_active()` 与 `LogFilter::default()`；(e) 过滤后 `total`/`has_more`/游标续载不分页错位（已有 walker 用例扩展即可）。要求用构造的 DAG 给出精确的 oid 序列断言，而不是只断言数量。
2. `filterKeyOf` 单测：仅两新开关不同 → key 不同；其余字段相同 → key 相同。
3. 现有 `logSort.test.ts` / `logStore` 用例不得改断言来迁就新字段；若默认 `{}` 的 key 变了，说明有默认值未归一，应修代码而不是改测试。

### 5.2 rewrite：Log 右键的 Squash / Fixup / Squash Into

**IDEA 行为**：`edit-project-history.md:84-94` 多选 → *Squash Commits*；`:55-80` 单条 → *Fixup* / *Squash Into*（文档明确：先 stage 想并入的内容，再对较早提交选择 Fixup or Squash Into）。两者都会改写 hash。

**复用既有引擎，不新增命令**：`start_rebase`（`session.rs:6566`）已经是唯一改写入口，并通过 `RebaseTodo::validate`（`domain/rebase.rs:85`）。UI 已有 `InteractiveRebaseDialog`（保存/校验/todo 渲染）与 `openInteractiveRebase`（边界计算、`opsBlocked`、`hasMore` 截断守卫、`rebase.rootCommit`）。

**交互设计（最小惊讶）**：新增右键条目只在「当前分支、非保护、领地内连续、未截断」时可用；不满足时按钮**禁用并带一句 disabled 原因**（tooltip），而不是点了之后失败。

| 动作 | 选中 | 生成的 todo（oldest → newest） | 上游 | 提示 |
| --- | --- | --- | --- | --- |
| Squash Commits… | ≥2 条 | 第一条 oldest `pick`，其余 `squash` | oldest 的 `parents[0]` | 使用 git 自动拼接的原提交说明（`GIT_EDITOR=true`）；本轮**不能**在 UI 改合并消息（见下） |
| Fixup | 1 条 | 其上一条 `pick`，选中条 `fixup` | 上一条的 `parents[0]` | 选中条说明被丢弃，视图即时显示预览 |
| Squash Into… | 1 条 → 选目标 | 目标条 `pick`，被并入条 `squash` | 目标条 `parents[0]` | 面向「把这条塞进一个较早的保留提交」的常规 case |

> 所有入口最终都经过 `openDialog({ kind: 'interactiveRebase', upstream, entries, truncated })` 的同一形状。**「Squash Into」需满足 `validate` 的「squash 必须跟在上方 kept 后面」**，不能绕过。若本轮无法给出不含糊的交互，宁可只交付前两项。
>
> **范围修正（实现时核实）**：现有 `InteractiveRebaseDialog` 没有消息编辑器（全文无 Input/TextArea），`start_rebase` DTO 也只有 `{upstream,newBase,todo}`，底层 `run_interactive_rebase` 的 `message` 只用于 reword。因此「Squash 后合并消息可编辑」**本轮不做**——不造假输入框。`GIT_EDITOR=true` 时 git 用默认的拼接消息，UI 明确告诉用户「将使用 git 自动合并的提交说明；修改合并消息需后续扩展」。合并消息编辑列为需 Rust 扩展的后续项。

**必须尊重的不变量**：
- `opsBlocked`（rebase/merge/cherry-pick 进行中）→ 提前返回并给已有 `conflict.blocksCommit` 一类提示；
- `headProtected`（保护分支）→ 菜单不提供改写项（现有 rebase 已是同样策略）；
- `hasMore === true`（历史被截断）→ 不能假装拿到了完整范围，沿用 `InteractiveRebaseDialog` 的 `truncated` 警告；需要边界外提交时按钮禁用；
- 至少一条 `pick`、首条不能 squash/fixup → 提前用 `validateRebaseEntries` 的同一规则给出可读错误，最终权威仍是 Rust `RebaseTodo::validate`；
- 不自己拼 git 命令，不新开绕过 `startRebase` 的 dispatch 路径；
- 所有 9 个 locale 同步；新 key 进 `rebase` namespace（不要建新 namespace，避免改 `resources.ts`）；
- 文件所有权：`CommitListPane.tsx` 只改 commitMenu 区（约 1500–1680）与必要的 handler；新纯函数放 `ui/src/lib/rebaseShortcuts.ts`；`InteractiveRebaseDialog.tsx` 只加必要 prop。

**验收**：
1. 纯函数：给定 selection/commits 产出 todo 的逻辑提取为可单测函数（不依赖 React 渲染）；断言 (a) 2 条 selected → `pick,squash`；(b) 1 条 → `pick,fixup` / `pick,squash`；(c) 首条选为 squash 目标 → 报 `rebase.errLeadingSquash` 类错误；(d) `hasMore` / `opsBlocked` → 不出对话框；(e) `parents` 为空（根提交）→ `rebase.rootCommit`。
2. 若已有同类组件/源码断言测试（如 `compare-local.test.ts:134` 的 `assert.match(src, ...)` 风格），补一条菜单禁用理由的断言。若项目没有 React 渲染测试基建，不要临时引入。
3. 不改 `InteractiveRebaseDialog` 的现有行为、不改 `RebaseTodo::validate` 语义。

### 5.3 branch：BranchPane 的两条直达命令

**Show Diff with Working Tree**（`manage-branches.md:213`）：
- 菜单位置：本地分支右键；远端分支同。只读，可随时点（但 HEAD 自己无意义，保持既有 compare 的 `isHead` 隐藏策略）。
- 调用已有 `api.dispatch({ type: 'compareLocal', repoId, rev: branch.id })` → 现有 `compareDialog` 的 `compareLocal` 分支（`uiStore.ts:111`、`CompareDialog.tsx:79`）。`compare_local` 接受任何 `rev_parse` 成功的 rev（`session.rs:2642`），成功路径已有 branch / detached / unborn 命名。**不要**为此新写 DTO。
- 远端行同入口，同样传 id。

**Checkout and Rebase onto <current>**（`apply-changes.md:215`）：
- 语义：checkout 选中分支 → 把该分支 rebase 到**当前分支**（当前分支指动作发起时的 HEAD 名，不含移动）。IDEA 对远端分支：若本地不存在，静默创建跟踪分支后 checkout 再 rebase。
- git-desktop 现有原语：`startRebase` 的 `upstream` 是「要重放的区间的下界」，`newBase` 是 `--onto`。直接照 IDEA 的语义调用需要**两个参数的正确映射**，不是把 `upstream` 设为当前分支就完事。实现前必须先读 `git2.rs:1165-1201`、`rebase_onto` 与现有 `runRebaseOnto`（`BranchPane.tsx:326`）的映射；由工作包写出 2–3 行推导，并在单测固定。
- 本地不存在但 `origin/<name>` 存在：**不得静默造分支**（与 IDEA 不同，我们的产品原则是动作前说明会产生什么）。先在菜单项里给出 `newBranch` 对话框（已有 `checkoutRemoteAsLocal`，`BranchPane.tsx:304`）或文案写明「将创建本地跟踪分支」，随后再 rebase。
- 保护/opsBlocked 判定与 `runRebaseOnto` 使用同一前置条件；失败走同一 `messageKeyOf` + `refreshRepoState` 路径；冲突进已有 conflict banner，不弹重复 toast。
- 撤销：若该动作完成，按现有 `offerUndo(repoId, ['rebase'], startedAtMs)` 的记忆点提供。

**验收**：
1. `Show Diff with Working Tree` 菜单项存在且 `openDialog({ kind: 'compareLocal', repoId, rev: ... })`；已有 `compare-local.test.ts` 的源码断言风格可复用。
2. `Checkout and Rebase onto` 的 upstream/newBase 映射有一个**直接的纯函数单测**（以「当前分支 C，选中 B」的 min DAG 断言最终 `startRebase` 参数），不允许只测菜单有没有文案。
3. 远端分支缺失的提示路径有测试（计划创建本地分支，不静默）；`opsBlocked` 时不 dispatch。

### 5.4 goto：Go to Hash / Branch / Tag

**IDEA 行为**（`log-tab.md:135`、`investigate-changes.md:27`、`use-tags.md:71`）：Log 工具栏有 Go to Hash / Branch / Tag 按钮，输入 hash、分支、标签后定位。

**设计**：
- 新增纯 UI 模态（`ui/src/components/log/GotoRefDialog.tsx`，不要塞进已 ~2k 行的 `CommitListPane`）。入口：Log 工具栏按钮 + 命令注册表（`ui/src/lib/commandRegistry.ts` 已有 `ag:interactive-rebase` 模式）；不占用现有搜索框语义。
- 输入接受：完整/缩写 hex（4–40 位，少于 4 位不猜）、`refs/heads/x`、`refs/tags/x`、本地短名、`origin/x`、tag 名。解析来源按优先级：当前已加载 `commits` → `branchTree`（local/remote/tags）→ 直接把输入作为 rev 名。
- **命中已加载行**：选中（`selectCommit(id)`）并滚动到可见（`virtualizer.scrollToIndex`，`CommitListPane.tsx:788` 已有引用）。
- **不在已加载行**：不伪造「无此提交」。若输入是合法 hex 且 `commits` 里无匹配，回退为设置 `filter.hash` 并刷新（已有精确 hash 筛选路径，`CommitListPane.tsx:142`）；如果是分支/tag，则设 ref 选择（`focusRef`）+ 清文本筛选并刷新，或明确告知「当前范围内未找到」。**不能**把错误名当文本去搜。
- 结果/错误用现有 message 机制；9 语种补齐。键放 `log`（或新 namespace `goto`——**本轮不建新 namespace**）。
- 安全：只做读取，不支持任意 rev 表达式（`A..B`、`@{…}` 等 → 提示「只支持 hash / 分支 / 标签」）。不把用户输入拼进 git 命令行（沿用现有 API 的 rev 校验）。

**验收**：
1. 纯函数解析器单测：40 位 / 7 位 hex、`refs/heads/main`、`origin/main`、tag 名、非法（`a..b`、空白、`-` 开头）→ 结果分类明确。
2. 已加载行命中 → `selectCommit`；未命中 hex → 触发 hash filter 刷新（可对 store 做单测，或至少对纯函数 + 调用点源码断言）。
3. 不改变 `filterOf` 的 hex 启发式（避免回归），仅新增显式入口。

### 5.5 filehistory：FileHistoryDialog 的分支作用域

**现状**：`FileHistoryDialog({open, path, onClose})` → `api.dispatch({ type: 'fileHistory' })` → `session.file_history`（`session.rs:7300`）→ `ports/mod.rs:2335` trait → `cli.rs:2319` / `gix.rs:717`。CLI 现在是 `git log --follow --no-color ... --max-count N -- :(literal)path`，没有 rev 参数。

**设计**：

- DTO/API：文件历史参数增 `rev: Option<String>`（省略 = 现行为 = HEAD）；贯穿 `api/mod.rs`（`FileHistory` 命令枚举，`:4381`）→ `router.rs:4905` → `session.file_history` → `ports/mod.rs` trait → 两个适配器（cli/gix）。
- `git log <rev> --follow --no-color --max-count N -- :(literal)path`，若 rev 解析失败走既有 invalid-rev 错误路径（不要吞成「没有历史」）。`rev` 只允许**单个**分支名/OID；多个/范围语法在 UI 不给。
- gix 适配器实现前以 `gix.rs:717` 的既有行为为准：要么等价实现，要么与 cli 保持同一对外合约。**两条 adapter 不得出现一条忽略 rev 的静默降级**；如不能支持就返回明确错误。
- UI：`FileHistoryDialog` 头部加一个分支选择（数据来自已有 `branchTree`，含「当前 HEAD」= null），切换触发重取；空状态/标题要说明当前作用域。选中的 commit 在新结果集里失效时清掉 selected。
- 现有 `hasMore` 翻页沿用 `HISTORY_PAGE_SIZE`；新 rev 改变必须重新从第一页开始。
- 全部 9 locale；新 key 放 `fileHistory` namespace。

**验收**：
1. Rust 层：`file_history` 的参数构造单测（cli 适配器内已有测试可扩展）验证 `--follow` 与 rev 同时出现；非法 rev 有错误而不是空列表。
2. 旧的 `rev=None` 行为逐字节不变（现有测试过）。
3. UI：当 rev 变化时清 selected / 重置 hasMore 的纯函数或 store 断言。

### 5.6 cleanup：删除 not-cherry 的 disabled 占位

- 删除 `CommitListPane.tsx:377` 与 `:1003` 处的 `not-cherry` Menu.Item；如果该 key 的其他引用（文案、store 字段、类型）因此成为死代码，一并删除或用 `check-i18n` 允许的方式处理。**不要**为了通过 i18n 检查而保留无引用 key；`check-i18n` 是双向的，看它的报错再处理。
- 在 DESIGN.md §2.11/D15 附近追加一句事实修正（注明「Not Cherry-Picked 占位已按 2026-12-25 审计删除，patch-id 未实现前不再展示」），别动 600 行以前的声明。
- 不实现 patch-id 判定，不把 `not-cherry` 假装成能 work。

**验收**：`rg not-cherry` 只剩合理的测试/注释；`check-i18n` 通过。

---

## 6. 不做 / 降级的清单（以及为什么）

| 项 | 决定 | 依据 |
| --- | --- | --- |
| Changelists（变更列表） | 不采纳 | DESIGN.md D15（`:566`）已明确：我们的「暂存区即变更列表」是单一真相。 |
| IDE-only 的 commit checks、代码检查、部署上传 | 不做 | DESIGN.md `:579`；桌面 Git 客户端不是 IDE。 |
| Issue tracker 集成 | 未确认 | 官方 `handling-issues.md` 存在，但需要远端/认证/IDE 上下文；本轮不碰。 |
| patch-id / Not Cherry-Picked 检测 | 后置 | 本轮无引擎支持；只删占位（§5.6）。 |
| Show Changes to Parents（per-parent 差异） | 后置 | `CommitDetailDto` 只有单一 `changedFiles`（`api/types.ts:484`），需新 DTO + 引擎读。 |
| Show My Branches（作者归属筛选） | 后置 | `BranchDto` 无 author/creator（`branchtree.rs:48` 附近），需新元数据来源；不猜。 |
| Recent branches（最多 5 条） | 后置 | 需要持久化的成功 checkout 历史。 |
| Collapse Linear Branches | 后置 | 需改 graph lane 绘制；错误连线比没这功能更糟。 |
| File History 的 View Options / 重命名列 / Show All Affected Files / Selection history / 目录历史 | 后置 | 数据层没有 rename/selection 承载。 |
| Extract Selected Changes to Separate Commit | 后置 | 需要拆 commit + 两次 replay，风险高。 |
| Update Info | 不做 | DESIGN.md `:593`。 |

---

## 7. 实施计划（并行工作包）

每个工作包**独占文件**、可以并行。共同约束见 §8。任务树：`tree-2a778a9c5304fb51`（IDEA Git 插件对标优化）。

| 工作包 | 主改文件 | 依赖 | 交付 |
| --- | --- | --- | --- |
| `logfilter` | `core/src/api/mod.rs`、`core/src/domain/logwalk.rs`、`ui/src/api/types.ts`、`ui/src/api/bindings.ts`、`ui/src/store/logStore.ts`、`ui/src/components/log/CommitListPane.tsx`（只改 show-options 区）、`ui/src/i18n/locales/log.ts`、`DESIGN.md`（§5.6 事实修正） | 无 | §5.1 + §5.6 |
| `rewrite` | `ui/src/components/log/CommitListPane.tsx`（只改 commitMenu 一带）、新 `ui/src/lib/rebaseShortcuts.ts`、`InteractiveRebaseDialog.tsx`（仅必要的 prop）、i18n `rebase.ts` | 无 | §5.2 |
| `branch` | `ui/src/components/log/BranchPane.tsx`、`ui/src/components/log/branchMenu.ts`、新 `ui/src/lib/branchRebase.ts`、i18n `branch.ts` | 无 | §5.3 |
| `goto` | 新 `ui/src/components/log/GotoRefDialog.tsx`、新纯函数 `ui/src/lib/gotoRef.ts`、`ui/src/components/log/CommitListPane.tsx`（工具条 + 事件）、`ui/src/lib/commandRegistry.ts`、i18n（`log.ts`） | 无 | §5.4 |
| `filehistory` | `core/src/api/mod.rs`、`core/src/app/session.rs`、`core/src/app/router.rs`、`core/src/ports/mod.rs`、`core/src/adapters/cli.rs`、`core/src/adapters/gix.rs`、`ui/src/api/types.ts`、`ui/src/components/log/FileHistoryDialog.tsx`、i18n `fileHistory.ts` | 无 | §5.5 |
| `cleanup` | `ui/src/components/log/CommitListPane.tsx`（not-cherry 两处）、`DESIGN.md`（追加一段事实修正） | 无 | §5.6（**并入 `logfilter` 车道**，同属 Log 菜单区，避免两个 agent 同文件冲突；共 5 条并行车道） |

**并行的文件所有权（硬规则，防同文件互相覆盖）**：

- `CommitListPane.tsx` 是拥挤区：`logfilter` 只许改 show-options 菜单两块（~288-380、~1000）；`rewrite` 只许改 commitMenu 区（~1500-1680）并**新增**纯函数文件；`goto` 只许改工具条按钮区 + 事件 `useEffect` 一带；`cleanup` 只许删 not-cherry 两处。谁在编辑前都要 `read` 该区，用最小 diff。
- 共享 registry：`resources.ts` **只有 lead 能改**（本轮约定：一律复用现有 namespace `log`/`rebase`/`branch`/`fileHistory`，不建新 namespace）。
- Rust API：`logfilter` 与 `filehistory` 都改 `core/src/api/mod.rs`：logfilter 用 DTO 区（~744），filehistory 用命令枚举区（~4381），hunk 不相邻；每次落盘后 `git diff --stat` 报告。`ui/src/api/types.ts` 同理（~300 与 ~4067）。
- `ui/src/api/bindings.ts` 由 `cargo test ... export_typescript_bindings` 生成：**只允许由生成器写出**。若生成会踩对方，等对方完成后重跑生成器。
- i18n 文件不共享：logfilter→`log.ts`，rewrite→`rebase.ts`，branch→`branch.ts`，goto→`log.ts`（与 logfilter 同文件 → 只做 append，不重排；后写者先读），filehistory→`fileHistory.ts`，cleanup→无。

**集成顺序建议**：filehistory/logfilter（Rust 大）、branch/rewrite/goto/cleanup（UI 纯）。全部完成后 lead 做组合 gate（§8）。

---

## 8. 质量门槛（lead 最后统一执行一次）

- **子任务期间**：只跑各自的最小集合——`npm run typecheck`（在 `ui/`）、相关 `node --test` 单文件、`cargo test -p git-desktop-core <module>`（或对应 crate）；**不要**跑全量 `npm test` / `cargo test --workspace`，不要 build 整个应用——那由 lead 全部开发完成后统一做一次。
- **全量 gate（一次）**：
  - UI：`npm run typecheck`、`check-i18n`、`check-bindings`、`check-styles`、`check-values`、`check-pseudolocale`、`check-citations`、`check-coordinates`、`check-tables`、`licenses`、`npm test`、`npm run build`。
  - Rust：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo test --workspace`（Windows 需 `scripts\vcbuild.cmd`；目标目录可设 `CARGO_TARGET_DIR=C:\ct`；本仓库 fixture 有祖先 repo 干扰的历史问题，必要时在隔离副本 `C:\ai-git-audit-tmp\repo` 跑并说明）。
- **不允许**为了让检查变绿而改门禁/脚本/删测试；如果门禁本身有 bug，另开说明，不改其语义。
- 所有新增文案：9 语种齐全（en, zh, zhTW, jaJP, koKR, deDE, frFR, esES, ruRU）；中文用简体（zh-CN），术语服从 DESIGN.md 4.9（stage=暂存 / amend=修补 / stash=贮藏）。
- 新代码注释用英文（与 core/ui 现有源码语言一致）；文档/回复用中文。

---

## 9. 风险与未决

1. **Rust 生成器**：`export_typescript_bindings` 生成的 `bindings.ts` 是两个包都会挪动的文件；生成器可能按整个文件重写。修改后要 `git diff --stat` 确认没有把对方字段抹掉。若生成器不能局部，约定**由 lead 在集成时统一重生成**，子任务只改 Rust 源与 `types.ts` 并报告需要重生成。
2. **gix 适配器 rev 支持**：`gix.rs:717` 的实现待工作包确认；宁可在不支持 rev 时返回明确错误，也不静默忽略。
3. **Checkout and Rebase onto 的参数映射**是最容易语义写错的一处；若推导不成立，工作包必须**停下并报告**，不要凭感觉 dispatch。
4. **两级菜单**（show-options 第二处 `:1003`）是否有测试断言已存在选项数——删除/新增前要先看测试。
5. 文档/坐标 lint：新增代码会改动行号，本设计文档里的引用基于 `a0aa466`，实现后可能偏移；文档顶部已声明基线，属于可接受漂移。

---

## 10. 官方资料清单（20 篇，2026-12-25 抓取）

| # | 文档 | URL |
| --- | --- | --- |
| 1 | Log tab | <https://www.jetbrains.com/help/idea/log-tab.html.md> |
| 2 | Commit and push changes | <https://www.jetbrains.com/help/idea/commit-and-push-changes.html.md> |
| 3 | Manage branches | <https://www.jetbrains.com/help/idea/manage-branches.html.md> |
| 4 | Manage changelists | <https://www.jetbrains.com/help/idea/managing-changelists.html.md> |
| 5 | Edit project history | <https://www.jetbrains.com/help/idea/edit-project-history.html.md> |
| 6 | Investigate changes | <https://www.jetbrains.com/help/idea/investigate-changes.html.md> |
| 7 | Undo changes | <https://www.jetbrains.com/help/idea/undo-changes.html.md> |
| 8 | Sync with remote repository | <https://www.jetbrains.com/help/idea/sync-with-a-remote-repository.html.md> |
| 9 | Apply changes from one branch to another | <https://www.jetbrains.com/help/idea/apply-changes-from-one-branch-to-another.html.md> |
| 10 | Resolve conflicts | <https://www.jetbrains.com/help/idea/resolve-conflicts.html.md> |
| 11 | Shelve and unshelve changes | <https://www.jetbrains.com/help/idea/shelving-and-unshelving-changes.html.md> |
| 12 | Using patches | <https://www.jetbrains.com/help/idea/using-patches.html.md> |
| 13 | Use Git worktrees | <https://www.jetbrains.com/help/idea/use-git-worktrees.html.md> |
| 14 | Use tags | <https://www.jetbrains.com/help/idea/use-tags-to-mark-specific-commits.html.md> |
| 15 | Comparing file versions | <https://www.jetbrains.com/help/idea/comparing-file-versions.html.md> |
| 16 | Set up a Git repository | <https://www.jetbrains.com/help/idea/set-up-a-git-repository.html.md> |
| 17 | Adding files to version control | <https://www.jetbrains.com/help/idea/adding-files-to-version-control.html.md> |
| 18 | Set up GPG commit signing | <https://www.jetbrains.com/help/idea/set-up-GPG-commit-signing.html.md> |
| 19 | Handling issues | <https://www.jetbrains.com/help/idea/handling-issues.html.md> |
| 20 | Using Git integration | <https://www.jetbrains.com/help/idea/using-git-integration.html.md> |

---

## 11. 版本记录

| 版本 | 日期 | 变更 |
| --- | --- | --- |
| v1.0 | 2026-12-25 | 初版：20 篇官方文档对标、能力矩阵、6 个工作包设计与验收 |

---

## 12. 实施结果（2026-12-25 落地）

§5 的六个工作包已按 §7 的并行车道落地（cleanup 并入 logfilter 车道），未提交 commit。

| 工作包 | 落地内容 | 主要文件 |
| --- | --- | --- |
| 5.1 logfilter | Rust `LogFilter` 新增 `first_parent` / `no_merges`（DTO 带 `serde(default)` 与穷尽透传），`walk_page_core` 只沿第一父走、多父行不返回但父边仍记账；UI store 持久化两项并在 Reset Filters 清除；Show 菜单 + 空白菜单两个入口；另删除 not-cherry 占位（§5.6） | `core/src/domain/logwalk.rs`、`core/src/api/mod.rs`、`ui/src/store/logStore.ts`、`ui/src/components/log/CommitListPane.tsx` |
| 5.2 rewrite | 纯函数构建 `pick/squash` 与 `pick/fixup` todo；Conservatively gated 的 Squash Commits、Fixup、Squash Into（父 flyout）右键入口，统一走既有 `interactiveRebase` 对话框确认；未新增 dispatch | `ui/src/lib/rebaseShortcuts.ts`、`ui/src/components/log/CommitListPane.tsx`、`ui/src/i18n/locales/rebase.ts` |
| 5.3 branch | BranchPane 本地/远程行各加 Show Diff with Working Tree（只读）与 Checkout and Rebase onto `<current>`（冻结当前分支 tip OID 作 upstream，`newBase:null`）；远端无同名本地分支时先显式 confirm 再 createBranch(at 远端 tip, checkout) + setUpstream | `ui/src/lib/branchRebase.ts`、`ui/src/components/log/BranchPane.tsx`、`ui/src/i18n/locales/branch.ts` |
| 5.4 goto | 纯解析器 `resolveGoto` + GotoRefDialog + Log 工具条 Aim 按钮 + 命令面板 `goto-ref`（47 条命令）；已加载行选中并滚动；未加载 ref 切到该 ref 视图；合法 hex 走既有 hash 过滤通道；非法输入有 7 类明确报错 | `ui/src/lib/gotoRef.ts`、`ui/src/components/log/GotoRefDialog.tsx`、`ui/src/lib/commandRegistry.ts` |
| 5.5 filehistory | `FileHistory` 命令增 `rev: Option<String>`，session 用 rev_parse 解析，未知 rev 返回 `E_UNKNOWN_REVISION` / `revision.unknown`；cli argv 对 None 逐字节不变；gix 从给定 commit 起走并对 annotated tag peel；Dialog 加 Scope 选择器（Current HEAD / 本地 / 远程 / 标签） | `core/src/app/session.rs`、`core/src/adapters/cli.rs`、`core/src/adapters/gix.rs`、`ui/src/components/log/FileHistoryDialog.tsx` |
| 5.6 cleanup | 删除两处 Show 菜单里的 Not Cherry-Picked 禁用占位与 9 语两条文案（18 条），改由可用的 first parent / no merges 补位 | `ui/src/components/log/CommitListPane.tsx`、`ui/src/i18n/locales/log.ts`、`DESIGN.md` |

### 12.1 集成后门禁（lead 一次全量，2026-12-25）

- UI：`npm run typecheck`、静态 gate（check-bindings / check-i18n / check-styles / check-values / check-pseudolocale / check-citations / check-coordinates / check-tables / licenses:check）全部通过；`npm test` 1570 passed / 0 failed；`npm run build` 成功（首次因 Windows esbuild 临时目录权限失败，将 TEMP/TMP 指向 `.tmp\esbuild-temp` 后成功）。
- Rust：`cargo fmt --all -- --check` 通过；`cargo clippy --workspace --all-targets --all-features -- -D warnings` 通过；`cargo test --workspace` 21 个 suite：2414 passed / 0 failed / 1 ignored。
- 集成中修掉的跨车道问题：`ui/src/api/bindings.ts` 用 `cargo test -p git-desktop-app export_typescript_bindings` 重生成（只多 firstParent/noMerges 与 fileHistory.rev）；`rebaseShortcuts.test.ts` 的 `node:url` 在类型检查下不可用改 `import.meta.dirname`；删除未被引用的 `squashAutoMessage` 9 语键；`FileHistoryDialog` 的 inline `gap: 8` 改 `var(--ag-space-3)`；六处 `§5.3` 改成 `5.3`（citation 规则）；`DESIGN.md` 中 ThreeWayStage 的两处 `api/mod.rs:3539/3546` 因新增变体位移改为 `3579/3586`。

### 12.2 未做 / 留待后续

- **界面视觉手测未做**：桌面会话锁定（`cua.getCapabilities().sessionLocked = true`），读不到可交互桌面，未运行应用看真实界面。新增控件只有类型检查 + 源码契约测试 + 构建验证，没有真实点击走查；解锁桌面后可跑 `docs/manual-smoke-checklist.md` 相关项。
- 5.2 合并消息编辑：现有 `start_rebase` DTO 只有 `{upstream,newBase,todo}`，没有 message 字段且 InteractiveRebaseDialog 无输入框，故本节不提供消息编辑，squash 使用 git 自动拼接的原提交说明。
- 5.1 `first_parent` 与 Sort AuthorTime/Topo 的交互没有专门断言（默认 committer-time 下使用）。
- 5.5 gix 适配器的 rename-follow 仍是既有差异（gix 走 first-parent 树差显式 rev，不 follow rename）；新 rev 在 gix 用 rev_walk。
- 5.3 远端缺失时 `createBranch(checkout:true)` 走普通 safe checkout，不经过 smart-checkout 的预检对话框。

### 12.3 版本

- v1.1（2026-12-25）：补 §12 实施结果、门禁记录与剩余风险。
