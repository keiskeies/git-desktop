<p align="center">
  <img src="./assets/app-icon.png" width="112" height="112" alt="git-desktop 标志" />
</p>

<h1 align="center">git-desktop</h1>

<p align="center"><strong>一款参照 JetBrains IDEA Git 工具窗口打造的桌面 Git 客户端。</strong></p>

<p align="center">
  <a href="https://github.com/keiskeies/git-desktop/releases">发布版本</a> ·
  <a href="https://github.com/keiskeies/git-desktop/issues">问题反馈</a> ·
  <a href="https://github.com/keiskeies/git-desktop/security/advisories/new">报告安全漏洞</a>
</p>

<p align="center">
  <img src="https://img.shields.io/github/v/release/keiskeies/git-desktop?style=flat-square&amp;label=version&amp;color=orange" alt="版本" />
  <img src="https://img.shields.io/badge/Rust-1.96-000?style=flat-square&amp;logo=rust" alt="Rust 1.96" />
  <img src="https://img.shields.io/badge/Tauri-2-24C8D8?style=flat-square&amp;logo=tauri" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-blue?style=flat-square" alt="平台：Windows、macOS、Linux" />
  <img src="https://img.shields.io/badge/UI%20languages-9-blue?style=flat-square" alt="界面语言：9 种" />
  <img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square" alt="许可证：MIT OR Apache-2.0" />
</p>

**语言：** [English](./README.md) | **简体中文** | [日本語](./README.ja.md)

**导航：** [亮点](#亮点) · [界面](#界面) · [下载](#下载) · [从源码运行](#从源码运行) · [安全模型](#安全模型) · [Star 历史](#star-历史)

---

<p align="center">
  <img src="./assets/screenshots/main-overview.png" width="960" alt="git-desktop 主窗口：顶栏、左侧 Commit 工具窗口、中央 Diff 查看器、底部 Git Log、状态栏；编号标注 1 到 5" />
  <br />
  <sub>截取自运行中的应用——深色主题、中文界面、演示仓库名为 <code>ai-test</code>。编号 1–5 是为本 README 后加的。</sub>
</p>

<p align="center">
  <a href="https://github.com/keiskeies/git-desktop/releases/latest"><strong>下载 v0.1.0</strong></a>
</p>

很多人第一次学 Git 就是在 IDEA 里：左边的 Commit 工具窗口、中间的 Diff 编辑器、
底部的 Git Log 工具窗口、顶栏的分支弹窗，还有 Ctrl+K 这样的快捷键——这套工作流
早就长在了肌肉记忆里。git-desktop 想做的，就是把这套工作流原样搬进一个启动快、
不依赖 IDE 的桌面应用。

核心原则是 **不重写 Git，只重写「使用 Git 的体验」**。Git 的语义交给 Rust 引擎
（gix、libgit2 与系统 git）；界面则延续 IDEA 的信息密度、停靠式工具窗口与
键盘优先的习惯。产品与工程规格见 [DESIGN.md](DESIGN.md)，本文件带你看界面，
并说明如何构建、测试和运行。

## 为什么是 git-desktop

| IDEA 里的 Git 习惯 | git-desktop 如何保留它 |
| --- | --- |
| 提交是一个**停靠的工具窗口**，不是挡住代码的弹窗 | 左侧常驻 Commit 窗口，中央打开 Diff，底部是 Log；勾文件和提交都不丢上下文。 |
| **变更列表是一棵树**，不是一列平铺的文件 | 变更按已暂存 / 未暂存 / 未跟踪分组，可按目录（Ctrl+P）或模块（Ctrl+M）组织，带三态复选框，忽略文件淡显。 |
| **Diff 就在编辑器里** | Diff 以中央标签页打开，有面包屑、单词级高亮、hunk 勾选框与就地编辑。 |
| **历史是一个工具窗口** | Log 停在底部：分支树、图形轨道、筛选条件、提交详情，旁边还有贮藏、工作区、子模块与 LFS 页签。 |
| **分支名就是命令** | 点顶栏的分支名，就是检出、新建分支/标签、重命名、删除、更新、推送、获取、上游、远程仓库、比较。 |
| **键盘是主路径** | Ctrl+K、Ctrl+Shift+K、Ctrl+T、Ctrl+F、Ctrl+W；再加上命令面板（Ctrl+Shift+P）、快捷键参考（?），以及每个列表的键盘导航。 |
| **把界面调成自己的** | 主题、语言、缩放、字号、密度、对比度，Git 与 Diff 行为，外部工具，受保护分支，更新，以及本仓库覆盖设置，都在设置里。 |

基于 JVM 的 IDE 之所以顺手，正是因为它把这些都准备好了；但它也背着原生壳
并不需要的启动与内存代价。git-desktop 保留工作流，并从第一天起就立下硬性性能预算。
不是每个数字都由 CI 用同一种方式把关，所以下表写明每项怎么核对（DESIGN.md §3）：

| 预算 | 目标 | 核对方式 |
| --- | --- | --- |
| 冷启动到可交互 | < 300 ms | CI 代理指标 `cold-open`（清缓存后的引擎打开 + 骨架首屏）——不是字面的 webview TTI |
| 空闲常驻内存 | < 150 MB | CI 实测 `rss`——只测引擎进程，webview 进程不在内 |
| 10 万文件仓库的 `git status` | < 2 s | CI 实测 `status`（热缓存） |
| 100 万提交的日志查询 | < 100 ms | CI 代理指标 `log`——一页 1000 条的取数；60fps 滚动本身是手工核对 |

DESIGN.md §3 剩下还有四条 webview-only 的预算，CI 无法核对，只写在
`docs/manual-smoke-checklist.md` 的手工冒烟清单里：点击反馈 50 ms、主题切换 100 ms、
布局拖拽 60fps、语言切换 100 ms。`bench coverage` 会打印全部 13 行的
实测 / 代理 / 手工分类。

## 一览

`6 个平台目标` · `9 种界面语言` · `47 条命令面板命令` · `19 个快捷键` · `9 步引导` · `13 项性能预算`

## 0.1.0 新内容

0.1.0（2026-12-31）是第一个公开版本。它带上前面描述的这套 IDEA Git 窗口，
再加一轮对标工作，落在 Log、Push 对话框和引导上。

- **更接近 IDEA Git 的日志与历史工具。** 图形选项新增 **显示第一父提交** 与 **不显示合并提交**；提交右键菜单新增 **修改提交信息…**、**从此处交互式变基…**、**Fixup**、**Squash 并入…**、**Squash 合并所选提交**、**将当前分支重置到此处** 与 **推送至此提交**，选中的一段提交可以批量比较、Cherry-Pick 或还原。Squash、Fixup 与 Squash Into 先生成一份经过校验的 todo，再在现有的交互式变基对话框里确认。**转到哈希 / 分支 / 标签** 可以跳到任何已加载的 ref。
- **带范围选择的文件历史。** 可以沿着当前 HEAD、本地分支、远程分支或标签追踪一个文件；比较它的两个版本，也可以取回其中一个版本——会先列出将被替换的本地改动，并可选择先贮藏一份副本。
- **分支列表操作。** 在分支列表里可以 **与工作区比较差异**，或选择 **检出并变基到 «branch»…**：检出该分支（需要时先创建本地跟踪分支），再把它变基到当前分支之上。受保护分支不能作为变基目标。
- **重做的 Push 对话框。** 一行目标分支，可内联修改远程分支名；**强制推送** 分裂按钮使用 `--force-with-lease`，对受保护分支禁用；**推送并设置上游**；按需勾选的 **推送标签**（不推送 / 全部 / 当前分支）；以及可展开的 **将推送的提交** 预览，会标出他人署名的提交。
- **推送被拒绝后的恢复。** 远程因持有你还没有的提交而拒绝推送时，**推送被拒绝** 对话框给出 **获取并变基后推送**、**获取并合并后推送**、**更新并推送** 或 **Force with lease**，另有 **记住此选择** 与「下次自动更新并重试」。
- **受保护分支。** 设置 → Git 每行填一个模式（如 `main`、`release/*`）。受保护分支禁止：强制推送、删除分支（本地与远程）、任何模式的重置、撤销 / 丢弃 / 修改提交信息、交互式变基、修补提交；普通提交不受影响。**本仓库覆盖** 页签可以按仓库替换这份列表。
- **九步引导。** 从欢迎页或 设置 → 外观 → 界面导览 → **看看引导** 启动。它会先关闭设置，再指向主窗口；某个步骤的锚点不在屏幕上时，该步骤会被跳过。
- **列表键盘导航。** 用键盘在列表里移动时，当前行以活动行底色洗染，而不是画一圈焦点框，与 IDEA 的列表高亮一致。
- **凭据助手失败有了名字。** `git` 无法启动凭据助手时，push、fetch、pull 与 clone 会以 `E_CREDENTIAL_HELPER_FAILED` 失败，并提示检查 `credential.helper`——不会弹出登录对话框，因为根本没有发送凭据。
- **修复。** Diff 行号槽位数字与 hunk 勾选框对齐；设置导出改为先写同目录临时文件、同步后再改名就位。

## 亮点

### Commit 工具窗口

停靠的变更树：三态复选框、按目录（Ctrl+P）或模块（Ctrl+M）分组、修补上次提交、
提交信息历史与模板、提交选项（Ctrl+O：Signed-off-by、GPG 签名、钩子、作者）、
提交并推送、带 Diff 预览的回滚、贮藏与补丁导出。✨ AI 生成提交信息按钮在这个
版本里存在但禁用，悬停提示会如实说明。

### Diff 查看器

双栏与统一视图；空白处理从 **不忽略** 到 **忽略格式变更**，外加 **显示空白**；
高亮级别（整行、单词、拆分变更、字符）；变更导航；按 hunk 纳入提交；就地编辑
（Ctrl+S）；逐块冲突编辑器；图片对比；Git Blame 注记；文件历史；以及
比对暂存与本地。

### Git 日志与历史

本地 / 远程 / 标签分支树、Canvas 绘制的图形轨道与虚拟化提交列表；分支、用户、
日期、路径与正则筛选；哈希搜索；图形选项 **显示第一父提交** 与 **不显示合并提交**；
一份像 IDEA 的右键菜单——Diff、比较、检出、在此新建分支或标签、Cherry-Pick、
还原、修改提交信息、交互式变基、Fixup、Squash、重置、推送至此——以及对选中
一段提交的批量操作。贮藏、工作区、子模块与 LFS 页签在同一块底部区域。

### 推送、获取与合并

Push 是一个对话框：一行可编辑的目标分支、`--force-with-lease` 强制推送分裂按钮、
按需推送标签与提交预览。远程拒绝推送时，恢复对话框给出变基、合并、更新并推送或
force-with-lease，并可以把选择记为本仓库或全局的默认。受保护分支拒绝强制推送、
删除、重置、修改提交信息、变基与修补提交。

### 外壳：引导、命令面板、快捷键

多仓库标签页，重做后的 IDEA 分支弹窗，47 条命令的命令面板（Ctrl+Shift+P），
快捷键参考（?），以及列表里的键盘导航。命令行遵循一份小契约：`git-desktop .`、
`git-desktop <path>`、`git-desktop clone <url>` 与 `git-desktop --new-window`；
再次启动会在已运行的窗口里新开一个标签。

### Git 仍然是 Git

一个引擎背后三条通路：**gix** 负责读（以隔离方式打开，宿主配置与 `GIT_*` 环境
变量不会渗入），**libgit2** 负责写（索引、提交、检出、合并、分支、标签、贮藏、
重置），**系统 git** 负责更适合交给 git 自己的操作——变基、Cherry-Pick、还原、
`reset --keep`、`apply --3way`，以及所有网络同步（推送、获取、拉取、远程管理），
后者从不触碰索引或 HEAD。参数一律以数组传入，从不经过 shell。Session 模式的
凭据只在本进程内存里，不写入应用文件或日志；默认的 Keyring 模式把凭据交给 git 的
credential helper，由它决定是否存进系统钥匙串或磁盘。仓库的钩子与可执行配置在你
明确信任之前保持禁用。

完整功能规格与路线图见 DESIGN.md §2。

## 界面

> 以下截图都来自运行中的应用——深色主题、中文界面、演示仓库名为 `ai-test`。
> 第一张图上的编号是为本 README 后加的；其余都是应用本身的画面。截图拍摄于
> 2026-12-22，早于前面描述的 0.1.0 新增内容（图形选项、新的 Push 对话框、九步
> 引导）；每张图旁边引用的都是应用自己的文案。

### 主窗口一览

一张图里就是完整的 IDEA 界面。图中的编号对应下面的表格。

![主窗口与编号标注：1 顶栏，2 Commit 工具窗口，3 Diff 查看器，4 Git Log，5 状态栏](assets/screenshots/main-overview.png)

| # | 区域 | 标注指向的内容 |
| :-: | --- | --- |
| 1 | **顶栏** | 仓库标签 `ai-test`（关闭 ×，旁边用 + 再开一个）、分支选择器 `main`；右侧是获取、更新、提交 Ctrl+K、推送与设置齿轮。 |
| 2 | **Commit 工具窗口** | 标题 `提交`；`未版本控制文件 2 个文件` 分组与每行复选框；`修补上次提交`（Amend）；`提交信息` 输入区；`提交` / `提交并推送…` 按钮。 |
| 3 | **Diff 查看器** | 提交标签 `提交 08b4b88d: backend/app/modules/audit/models.py`；`2 处差异，已包含 2`；`正在与第一父提交 08b4b88d 比较`；双栏 Python 代码、红绿增删行、hunk 复选框，以及右侧的 `当前版本` 勾选框。 |
| 4 | **Git Log** | 页签 `日志`、`贮藏`、`工作区`、`子模块`、`LFS (大文件存储)`；分支树、带图形轨道的提交列表、筛选条件与提交详情。 |
| 5 | **状态栏** | 左边是面包屑 `ai-test › backend › app › modules › audit › models.py`；右边是当前分支 `main`、`2 项变更` 与 任务。 |

不带编号的原图：[main.png](assets/screenshots/main.png)。

### 分支菜单

顶栏的分支选择器，就是重做后的 IDEA 分支弹窗：与一个分支有关的所有操作，
都收进从分支名点开的这一张菜单里。

![分支菜单：检出列表，以及新建分支、重命名、删除、更新、推送、获取、修改上游、新建标签、管理远程仓库、比较、复制分支名、在 Log 中显示](assets/screenshots/branch-menu.png)

从上到下，图中依次是：

- **检出** —— 已检出的 `main` 打勾，下面是 `backup/pre-scrub-main`。
- **新建与整理** —— 新建分支…、重命名当前分支…、删除分支…、新建标签…。
- **同步** —— 更新（拉取）…、推送…、获取、修改上游…、管理远程仓库。
- **查看** —— 比较…、复制分支名、在 Log 中显示。

每一项都是针对当前仓库就地执行的动作，不用另开一个分支管理对话框。Log 侧栏的
分支列表对任何分支都额外提供 **与工作区比较差异** 与 **检出并变基到 «branch»…**。

### Commit 工具窗口（左侧）

左边停靠栏单独放大就是 `commit-panel.png`：

![Commit 工具窗口：工具栏、未版本控制文件列表、Amend 复选框、提交信息输入区与提交按钮](assets/screenshots/commit-panel.png)

怎么看这张图：

- 标题 `提交`，右上角还有 `⋮` 更多菜单。
- 图标工具栏：刷新、回滚、贮藏变更、导出补丁、预览所选文件、视图选项、
  展开 / 收起。
- 变更树：`未版本控制文件 2 个文件` 下列出两个
  `browser-screenshots/...` 文件；左侧方框是纳入提交的复选框，右侧的
  `U` 是文件状态。
- `修补上次提交`（Amend last commit）自带选项弹窗；时钟图标是提交信息历史，
  ✨ 是 AI 生成提交信息，👤 为本次提交指定作者。
- `提交信息` 输入区，以及 `提交` 和 `提交并推送…` 两个按钮。

操作它就是 IDEA 的变更列表循环：勾一个文件——或一个文件夹，三态复选框会显示
部分选中——决定下次提交带哪些文件；在 Diff 里勾一个 hunk，则细化到代码块。
Ctrl+K 聚焦提交信息，Ctrl+Enter 提交，Ctrl+O 打开提交选项。视图选项可在
目录 / 模块两种分组间切换，也能显示被忽略的文件（淡显斜体）。回滚会先预览
Diff 再执行，还可以同时删掉新文件的本地副本；贮藏把改动先收起来；
导出补丁… 把已暂存与未暂存的改动写成同一个 `.patch`；预览则打开所选文件。

提交信息框提供历史、模板插入与逐次提交的作者。✨ AI 生成按钮在这个版本里是
禁用状态，悬停提示会如实说明（"AI message generation is not available in this
version."）。

### Diff 查看器（中央）

![Diff 查看器：提交标签、工具栏、面包屑、带 hunk 复选框的双栏差异、差异计数与当前版本复选框](assets/screenshots/diff-view.png)

- 当前标签：`提交 08b4b88d: backend/app/modules/audit/models.py`。
- 工具栏：`↑ ↓` 上一处 / 下一处差异，`← →` 差异后退 / 前进，
  `双栏视图`，`不忽略`（空白处理：不忽略），`高亮单词`，
  之后是关闭、历史、编辑、设置等视图操作。
- 面包屑：`08b4b88d backend / app / modules / audit / models.py`。
- `2 处差异，已包含 2` 与 `正在与第一父提交 08b4b88d 比较`；
  右侧的 `当前版本` 已勾选。
- Python 的 `AuditLog` 模型：行号、hunk 标题、红色删除行与绿色新增行。
  每个新增块都带复选框，勾上的 hunk 会进入下次提交。角落的 `LF` 是行尾符
  指示。

同一个查看器还承载：双栏视图或统一视图；空白处理菜单——不忽略、去除首尾空白、
忽略空白、忽略空白和空行、忽略格式变更——以及显示空白开关；高亮级别（高亮整行、
高亮单词、高亮拆分变更、高亮字符、不高亮）；差异块导航与就地编辑（Ctrl+S 保存
正在编辑的文件）。未解决的冲突会进入逐块冲突编辑器，带上一处 / 下一处冲突导航；
图片对比与 Git Blame 注记也用这块区域；面包屑可切换路径段。比对暂存与本地… 与
文件历史也在这里打开，从 Log 里发起比较，会在这里另开一个标签页。

### Git 日志（底部）

![Git 日志：分支树、图形轨道、提交筛选器、提交详情，以及贮藏 / 工作区 / 子模块 / LFS 页签](assets/screenshots/log-graph.png)

- 页签：`日志`（当前）、`贮藏`、`工作区`、`子模块`、
  `LFS (大文件存储)`。
- 左侧栏：`分支或标签` 搜索框，下面依次是 `HEAD (当前分支)` →
  `本地`（`main`、`backup/pre-scrub-main`）→ `远程`
  （`origin/main`）→ 标签。
- 列表头：`文本或哈希` 搜索框，筛选条件 `.* Cc`（正则）、`分支`、
  `用户`、`日期`、`路径`，计数 `724 个提交`，以及刷新 /
  暂停等控件。
- 每行画出自己的图形轨道、ref 徽标（`main`）、提交信息、作者
  `TestPilot Dev` 与时间——例如 2026-12-20 17:57 的 `feat(web): …`。
- 右侧详情面板：ref、作者与日期，变更文件树（`backend → app → modules →
  audit`，下面有 `models.py` 与 `services.py` 以及变更数），
  还有完整提交信息。

Log 是导航中枢：选一个提交在右侧读它的文件，按分支、用户、日期或路径筛选，
输入哈希片段，或者把两个提交比较到 Diff 里。列表是虚拟化的，图形轨道用
Canvas 绘制，所以上面的 100 万提交预算是一条产品要求，而不是愿望。贮藏、
工作区、子模块和 LFS 页签也出现在同一块底部区域里。

0.1.0 起 Log 还带着 IDEA 风格的历史工具：**转到哈希 / 分支 / 标签**，图形选项
**显示第一父提交** 与 **不显示合并提交**，提交右键菜单（显示 Diff、与本地比较、
与分支比较…、检出此版本、在此新建分支…、在此新建标签…、Cherry-Pick、还原提交…、
复制哈希、修改提交信息…、从此处交互式变基…、Fixup、Squash 并入…、将当前分支
重置到此处、推送至此提交），对选中一段提交的批量操作，以及带范围选择的
**文件历史**。会改写受保护分支、或处于冲突暂停中的那些行会被禁用并显示原因。

### 设置

![设置对话框：外观页签含主题、语言、界面缩放、字号、密度、对比度；另有 Git、Diff、外部工具、行为、更新、隐私、本仓库覆盖与第三方声明页签](assets/screenshots/settings.png)

**设置** 对话框的页签有：外观、Git、Diff（差异）、外部工具、行为、更新、隐私、
本仓库覆盖、第三方声明。

截图停在外观页：

- 主题：浅色 / 深色 / 跟随系统；语言：跟随系统；
- 界面缩放 100%（范围 80–200%），界面字号 13px（范围 11–20px）；
- 密度：紧凑；对比度：跟随系统 / 标准 / 高对比；
- `界面导览` 字段，它的按钮是 `看看引导`（Take the tour）；
- 底部：恢复默认 / 导入 / 导出 / 取消 / 保存，旁边注明全局配置保存后立即
  生效，本仓库覆盖只作用于当前打开的仓库。

截图里 `界面导览` 下方的说明文字仍是「重新播放主窗口的六步引导」，因为截图早于
九步引导；当前版本的说明只说会重新播放主窗口的引导。

设置是一个对话框而不是第二个应用：挑完外观（主题、语言、缩放、字号、密度、
对比度），同一排页签里还有 Git 行为（更新策略、提交选项、钩子、Push 自动更新与
**受保护分支**）、Diff 选项、外部工具、更新通道、隐私、本仓库覆盖与第三方声明。
凭据信任 git 的 helper，而不是应用自己的存储：Session 模式只在内存里保留
（不写入应用文件或日志），默认的 Keyring 模式交给 git 的 credential helper，
可能存进系统钥匙串或磁盘（DESIGN.md §4.10）。

### 界面导览

引导共九步；某个步骤的锚点不在屏幕上时会被跳过：

1. 打开仓库，或克隆一个
2. 你现在在哪条分支上
3. 先暂存，再提交
4. 先看清改动，再决定留不留
5. 历史，以及搁下来的东西
6. 仓库自报家门的一条
7. 筛选日志，不改写历史
8. 历史也是一张菜单
9. 先获取，再更新，最后推送

### 命令面板

按 **Ctrl+Shift+P** 打开浮层式的命令面板——记不住快捷键时，这是最快的入口。
面板列出 47 条命令，其中包括 转到哈希 / 分支 / 标签、从此处交互式变基…、
显示 Reflog… 与 应用补丁…。

![命令面板：输入框，以及打开仓库、克隆、初始化、获取、获取全部远程、更新（Ctrl+T）、推送（Ctrl+Shift+K）、刷新（F5）、回滚、贮藏等条目](assets/screenshots/command-palette.png)

- 输入框提示 `输入命令…`。
- 图中可见的结果：打开仓库…、克隆仓库…、初始化仓库…、获取（更新选项）…、
  获取全部远程、更新（拉取）…、推送…、刷新仓库、回滚变更…、贮藏变更…。
- 有快捷键的命令会在右侧显示键位徽标；底部写着 `命令面板`。
- 徽标和按键处理器读的是同一张快捷键表，所以面板不会标出一个按了没反应的键。

### 快捷键参考

不在输入文字时按 **?**，就会打开快捷键参考。它分为 全局、视图、缩放、Diff 视图、
提交 五组。

![快捷键参考：全局快捷键、视图快捷键、缩放、Diff 视图导航、提交；Esc 关闭对话框](assets/screenshots/shortcuts.png)

| 分组 | 动作 | 按键 |
| --- | --- | --- |
| 全局 | 打开命令面板 | `Ctrl+Shift+P` |
| 全局 | 推送… | `Ctrl+Shift+K` |
| 全局 | 更新（拉取）… | `Ctrl+T` |
| 全局 | 刷新仓库 | `F5` |
| 全局 | 关闭当前 Diff，无 Diff 时关闭仓库标签 | `Ctrl+W` |
| 全局 | 快捷键帮助… | `?` |
| 全局 | 重新打开已关闭的标签 | `Ctrl+Shift+T` |
| 视图 | 聚焦提交信息 | `Ctrl+K` |
| 视图 | 聚焦日志搜索 | `Ctrl+F` |
| 视图 | 按目录分组 | `Ctrl+P` |
| 视图 | 按模块分组 | `Ctrl+M` |
| 缩放 | 放大 | `Ctrl++` 或 `Ctrl+=` |
| 缩放 | 缩小 | `Ctrl+-` |
| 缩放 | 重置缩放 | `Ctrl+0` |
| Diff 视图 | 后退 | `←` |
| Diff 视图 | 前进 | `→` |
| Diff 视图 | 保存正在编辑的文件 | `Ctrl+S` |
| 提交 | 提交选项 | `Ctrl+O` |
| 提交 | 提交变更 | `Ctrl+Enter` |

Esc 关闭本对话框。每一行都由按键处理器实际派发的那张快捷键表渲染而来，所以
列出来的绑定一定和行为一致。

## 下载

所有构建都在发布页列出：
[github.com/keiskeies/git-desktop/releases](https://github.com/keiskeies/git-desktop/releases/latest)。
**v0.1.0** 发布于 2026-12-31。

| 平台 | 文件 |
| --- | --- |
| Windows x64 — NSIS 安装包 | `git-desktop_0.1.0_x64-setup.exe` |
| Windows x64 — MSI | `git-desktop_0.1.0_x64_en-US.msi` |
| Windows arm64 — NSIS 安装包 | `git-desktop_0.1.0_arm64-setup.exe` |
| Windows arm64 — MSI | `git-desktop_0.1.0_arm64_en-US.msi` |
| macOS Intel（macOS 13.0+） | `git-desktop_0.1.0_x64.dmg` |
| macOS Apple 芯片（macOS 13.0+） | `git-desktop_0.1.0_aarch64.dmg` |
| Linux x86_64 — Debian / Ubuntu | `git-desktop_0.1.0_amd64.deb` |
| Linux x86_64 — Fedora / openSUSE | `git-desktop-0.1.0-1.x86_64.rpm` |
| Linux x86_64 — 便携 AppImage | `git-desktop_0.1.0_amd64.AppImage` |
| Linux arm64 — Debian / Ubuntu | `git-desktop_0.1.0_arm64.deb` |
| Linux arm64 — Fedora / openSUSE | `git-desktop-0.1.0-1.aarch64.rpm` |
| Linux arm64 — 便携 AppImage | `git-desktop_0.1.0_aarch64.AppImage` |

每个版本还附带 `SHA256SUMS.txt`、CycloneDX SBOM（`sbom.cdx.json`）、GitHub
构建来源证明（build provenance attestations）、`latest.json`，以及应用内更新器
使用的 `.sig` 签名。更新器归档是 macOS 的 `.app.tar.gz` 文件，以及 AppImage、
NSIS 与 MSI 安装包。

**这些构建没有代码签名。** Windows SmartScreen 可能对安装包报警（更多信息 →
仍要运行）；macOS Gatekeeper 会拒绝应用，直到你清除隔离标记：

```bash
xattr -cr "/Applications/git-desktop.app"
```

**更新。** 发布构建内置更新器，其端点和 minisign 公钥在发布时编入；开发构建与
源码构建没有自己的更新通道。下载的更新在提供安装之前会先按 minisign 签名校验，
在你按下 **安装并重启** 之前什么都不会安装——在 Windows 上安装程序会接管并关闭
当前窗口。AppImage、Windows NSIS / MSI 与 macOS `.app` 在应用内更新；`.deb` 与
`.rpm` 副本会提示它们由系统包管理器维护。在 设置 → 更新 里可以选择
**更新检查**（自动检查，最多每 24 小时一次；仅在我要求时；或 从不检查，完全不
联系服务器）与 **更新通道**（稳定版 或 测试版）。测试版接受预发布版本；按目前
配置的单一端点列表，两个通道读取的是同一份发布源。

## 从源码运行

### 环境要求

- Rust 1.96.0（固定在 `rust-toolchain.toml`），Windows 上使用 MSVC 工具链
- Node.js 20+ 与 npm（CI 使用 Node 24）
- 已加入 `PATH` 的系统 `git`（网络操作与钩子都经由它执行）
- Windows 上的 WebView2 运行时（Windows 11 预装）

### 开发构建

```bash
git clone https://github.com/keiskeies/git-desktop.git
cd git-desktop
npm ci --prefix ui
npm run dev --prefix ui            # Vite 监听 127.0.0.1:1450
cargo run -p git-desktop-app       # Tauri 窗口加载开发服务器
```

也可以把前端构建后内嵌（不启动开发服务器）：

```bash
npm run build --prefix ui
cargo build -p git-desktop-app --features custom-protocol
```

### Linux 依赖

在 Debian / Ubuntu 上构建需要 Tauri 的系统库；CI 工作流用下面的命令安装：

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf rpm
```

### Windows 构建说明

构建整个 workspace 需要 cargo 所在的 shell 具备 MSVC 环境，因此上述命令假定
已先运行 `vcvars64.bat`（在 Developer Prompt 中则已满足）。若测试二进制内
的 Git 操作报 `sh.exe` / 钩子错误，通常是 workspace 的 target 目录问题：
把 `CARGO_TARGET_DIR` 设成本地卷上的短路径（`set CARGO_TARGET_DIR=C:\ct`）
后重新构建。

### 打包发布

```bash
npm run build --prefix ui
cargo install tauri-cli --version "^2" --locked
cargo tauri build                                  # 生成当前平台的安装包
cargo tauri build --no-bundle                      # 仅生成可执行文件
cargo tauri build --no-bundle --config '{"build":{"beforeBuildCommand":""}}'   # UI 已构建时，CI 的用法
```

发布构建走 `.github/workflows/release.yml`：推送 `v<version>` tag（须与
`src-tauri/tauri.conf.json` 的 version 一致）先跑 preflight，然后构建六个平台
目标（Windows x64 / arm64 的 NSIS + MSI、macOS x64 / arm64 的 DMG、Linux x64 /
arm64 的 deb、rpm 与 AppImage），为 updater 归档签名，生成 `latest.json`、
`SHA256SUMS.txt`、CycloneDX SBOM 与来源证明，并创建**草稿** GitHub Release。
手动 `workflow_dispatch` 默认只跑 preflight（`dry_run: true`）；取消勾选会演练
构建但不发布。草稿须等候选产物通过 `docs/manual-smoke-checklist.md` 的 A 组与
B 组后才发布。

工作流需要仓库变量 `UPDATER_PUBKEY` 与 `UPDATER_ENDPOINTS`，以及 secret
`TAURI_SIGNING_PRIVATE_KEY`（密钥设有密码时还需要
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`）。Windows 与 macOS 的代码签名 secret 是
可选项，目前未配置，所以已发布的二进制未签名。v0.1.0 于 2026-12-31 由这条工作流
构建并发布。签名、公证与完整流程见 [docs/release.md](docs/release.md)。

## 安全模型

- **凭据。** 默认的 Keyring 模式把凭据交给你的 git credential helper（见
  `git config --get-all credential.helper`）；应用没有自己的凭据存储，密钥落到
  系统钥匙串还是磁盘由 helper 决定。Session 模式只在进程内存里保存密钥，包在
  `Zeroizing` 缓冲区中，从不写入应用文件或设置文档。密钥从不出现在日志里。
- **仓库信任。** 可执行的 Git 配置与钩子——`core.sshCommand`、`core.hooksPath`、
  `diff.external`、filter、credential helper，以及 `diff.`、`merge.`、`pager.`
  前缀——在只读操作中保持禁用。带有这些配置的仓库以受限状态打开，直到你明确
  信任它（对话框会列出发现的键）。gix 读通路以隔离方式打开仓库，宿主的系统与
  全局配置以及 `GIT_*` 环境变量不会渗入。
- **不经 shell。** 调用系统 git 时只传参数数组，从不拼 shell 字符串，并设置
  `GIT_TERMINAL_PROMPT=0`、`LC_ALL` / `LC_MESSAGES` / `LANG=C`，Windows 上还有
  `CREATE_NO_WINDOW`。应用自行驱动的操作会抑制大部分钩子；`pre-push` 被有意
  保留为一道关卡，强制推送使用 `--force-with-lease=<ref>:<expected-oid>`，远程
  分支有变动就中止。
- **SSH 主机密钥。** 未知的主机密钥会在连接继续前请求确认，密钥变化时给出更强
  的警告；只有你接受时才会写入 `known_hosts`。
- **无遥测。** 应用不收集任何数据，除了你针对已配置远程发起的网络操作之外什么
  都不发送。诊断日志留在本机（隐私页签显示其目录），按大小轮转——每个文件
  2 MiB、最多 5 个文件、共 10 MiB——并有字段上限与路径脱敏，从不自动上传。
- **更新。** 更新器插件只在编入发布配置的发布构建里注册；端点必须是 HTTPS，且
  编译进程序。下载与安装是两个步骤，下载的文件在提供安装前先按 minisign 公钥
  校验，不点按钮就不会安装。
- **报告。** 请通过 [GitHub 安全通告](https://github.com/keiskeies/git-desktop/security/advisories/new)
  私下报告漏洞。这是一个志愿者项目：没有漏洞赏金、没有服务级别协议，也不保证
  响应时间。完整政策见 [docs/SECURITY.md](docs/SECURITY.md)。

## 架构

```text
src-tauri/   git-desktop-app —— Tauri v2 壳：IPC 命令、设置、单实例、
             窗口状态、更新器配置、诊断日志、调度器、命令行
core/        git-core —— 引擎
               api / app / domain / ports / adapters
               gix      读通路（隔离打开，SHA-256 仓库不会 panic）
               git2     写通路：索引、提交、检出、合并、分支、标签、贮藏、重置
               cli      系统 git 回退读通路与网络同步通路（推送、获取、拉取）
               fsread、pause、subprocess、modules、volume —— 路径守卫、取消、进程树
ui/          git-desktop-ui —— React 18 + TypeScript + Ant Design 5 + Vite 6 + i18next（9 种语言）
bench/       git-desktop-bench —— 性能夹具与 DESIGN.md §3 预算
docs/        安全政策、发布流程、手工冒烟清单、许可证复核
```

| 路径 | 内容 |
| --- | --- |
| `core/` | Git 引擎：`api` / `app` / `domain` / `ports` / `adapters`（DESIGN.md 4.12） |
| `src-tauri/` | Tauri v2 壳：IPC 命令、设置、单实例、调度器 |
| `ui/` | React 18 + TypeScript + Ant Design 5 前端 |
| `bench/` | 性能基准与预算（DESIGN.md 3） |
| `docs/` | CI 无法观察的发布把关流程（DESIGN.md 3，决策 D37） |

`core/src/adapters` 里的三条通路按操作选择，而不是按仓库选择：读走 gix，本地
写操作走 libgit2，需要 git 自身语义或需要网络的操作走系统 `git`。UI 从不直接
接触仓库：它调用 Rust 命令，并从 `ui/src/api/types.ts` 导入线上类型，而
`check-bindings` 保证这些类型与 Rust DTO 同步。

## 测试

```bash
# Rust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace

# UI
npm ci --prefix ui
npm run typecheck --prefix ui
npm run check-bindings --prefix ui
npm run check-i18n --prefix ui
npm run check-styles --prefix ui
npm run check-values --prefix ui
npm run check-pseudolocale --prefix ui
npm run check-citations --prefix ui
npm run check-coordinates --prefix ui
npm run check-tables --prefix ui
npm run licenses:check --prefix ui
npm test --prefix ui
npm run build --prefix ui
```

在本仓库最后一次运行中，`npm test --prefix ui` 报告 **1,595 通过 / 0 失败**，
`cargo test --workspace` 报告 **2,422 通过 / 0 失败 / 1 忽略**（21 个测试套件）。

覆盖范围包括：

- **针对真实仓库与夹具的引擎测试**（`core/tests`，17 个集成测试文件）：app router、
  比较、编辑通路、编码夹具、历史顺序操作、主机密钥、操作矩阵、mainline post-spawn、
  octopus 合并夹具、panic 保护、真实适配器、变基与撤销、重新克隆恢复、子集还原、
  设置一致性、特殊仓库与子模块夹具。
- **UI 契约**（`ui/src/**/__tests__`）：i18n 键解析、生成的绑定、样式与取值门禁、
  伪本地化、引导步骤、交互式变基 todo 校验、转到 ref、推送预览、列表导航、
  更新策略等。
- **带自检的门禁脚本**：`check-bindings`、`check-i18n`、`check-styles`、
  `check-values`、`check-pseudolocale`，以及仓库级的 `check-citations`、
  `check-coordinates`、`check-tables`、`check-csp`、`check-metrics` 都接受
  `--self-test`，验证规则会在注入的夹具上生效。

`check-i18n` 校验 Rust 侧可发出的每个引擎消息键在全部九种界面语言里都有文案
（DESIGN.md 决策 D28），并校验界面文案的键都能解析。`check-bindings` 从 Rust
源码重新推导每个 DTO / 枚举的线上结构（按 serde 自身的 rename 规则），并与
`ui/src/api/types.ts` 对比。改动 DTO 后重新生成 TypeScript 绑定的方法：

```bash
cargo test -p git-desktop-app export_typescript_bindings
npm run check-bindings --prefix ui
```

这些门禁在 GitHub Actions 工作流 `.github/workflows/ci.yml` 里运行：
windows-latest、ubuntu-22.04 与 macos-14 上的 `rust`，`ui build`，Windows 与
Linux 上的 `tauri build smoke`，`platform smoke`，内存门禁，供应链门禁（锁定
lock 源、基线化的安全通告、可复现的 SBOM）以及性能门禁。`.github/workflows/bench.yml`
运行 `ci.yml` 没有覆盖的 DESIGN.md §3 行，nightly 工作流则重复运行基准与慢速
属性测试。这里不声称这些工作流的状态：撰写本文时，`main` 上最新一次 `ci.yml`
运行里 `rust (ubuntu-22.04)`、供应链门禁与性能门禁失败（`ui build`、
`rust (windows-latest)`、内存门禁、文档 / 许可证 / CSP 门禁、Windows 与 Linux 的
Tauri build smoke 以及 Windows arm64 smoke 成功，macOS 作业被取消），
`bench.yml` 通过，nightly 的 bench 趋势与慢速 proptest 作业失败，其 UI E2E 作业
因为还没有 WebDriver 测试框架而跳过。CI 无法观察的步骤写在
`docs/manual-smoke-checklist.md`（DESIGN.md 决策 D37）。

### 性能基准

文首那几条预算由 `bench` crate 核对（release 构建，在共享的 `ubuntu-22.04`
runner 上三取优；阈值只为这类机器定价）。每条命令都会打印它是实测该行，
还是声明的代理指标：

```bash
cargo build --release -p git-desktop-bench
./target/release/bench status 100000        # 实测：热缓存 10 万文件 status < 2s
./target/release/bench incremental 100000   # 实测：引擎侧 scoped status < 300ms
./target/release/bench rss                  # 实测：引擎进程 RSS < 150MB（不含 webview）
./target/release/bench log 1000000          # 60fps 滚动的代理：1000 条/页取数 < 100ms
./target/release/bench open 100000          # 代理 open-warm（热引擎打开），不是冷启动 TTI
./target/release/bench cold-open 100000     # 代理冷启动 TTI：清缓存引擎打开 + 骨架首屏
./target/release/bench diff 10000           # Diff 渲染的代理：gix 读 + Myers 计算，不含 React 绘制
./target/release/bench switch 5             # 切换仓库的代理：缓存优先的引擎重开，不含重绘
./target/release/bench coverage             # 全部 13 行：实测 / 代理 / 手工
```

`bench coverage` 是权威分类（`DESIGN.md` §3）。四条 webview-only 的行——点击反馈
< 50 ms、主题切换 < 100 ms、布局拖拽 60fps、语言切换 < 100 ms——在 CI 里无法
测，只在 `docs/manual-smoke-checklist.md` 的手工冒烟清单里核对。

## 已知限制

- **已发布的构建没有签名。** Windows 安装包会触发 SmartScreen 警告，macOS 包
  既未签名也未公证（见「下载」里的 `xattr` 命令）。
- **AI 生成提交信息不可用。** 提交工具窗口里的 ✨ 按钮可见，但在这个版本里什么
  都不做。
- **没有原生崩溃报告。** 有 React 错误边界与报告入口，但没有写崩溃文件的 Rust
  panic hook；报告依赖轮转的诊断日志与操作系统崩溃记录。
- **`post-commit` 钩子失败只是警告，不是错误。** 提交已经完成，所以钩子失败
  只记录并显示，不会回滚。
- **声明的 Rust 版本与固定版本不同。** `Cargo.toml` 声明
  `rust-version = "1.85"`；工具链、CI 与发布构建用的是 1.96.0。
- **取消系统 git 进程。** Windows 上进程 job object 会杀掉整棵进程树；Unix 上
  只取消直接子进程，钩子启动的辅助程序可能继续运行。
- **更新只覆盖应用内构建。** `.deb` 与 `.rpm` 副本交给系统包管理器，便携构建
  与源码构建没有更新通道。测试版通道目前读取与稳定版相同的发布源，只是额外接受
  预发布版本。
- **没有基于 patch-id 的 Cherry-Pick 检测。** Log 不计算 patch ID，因此没有
  「已被 Cherry-Pick」的筛选或标记。
- **还没有 UI 端到端测试。** nightly 的 UI E2E 作业在 WebDriver 测试框架出现
  之前只是手动触发的占位；UI 行为由单元测试、契约测试与手工冒烟清单覆盖。
- **README 只覆盖九种界面语言中的三种。** 应用本身提供九种语言；本文件、
  `README.md` 与 `README.ja.md` 是三种语言的 README。
- **截图落后于应用。** `assets/screenshots` 的截图拍于 2026-12-22，早于最新的
  Log 选项、Push 对话框与九步引导。
- **少数 crate 的许可证复核尚未完成。** `docs/license-audit.md` 记录了两个
  许可证元数据无法识别的 crate，以及一个缺少本地许可证文本的 MPL-2.0 crate；
  这份复核是工程审查，不是法律签署。

## Star 历史

<a href="https://www.star-history.com/?repos=keiskeies%2Fgit-desktop&type=date&legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&theme=dark&legend=top-left" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&legend=top-left" />
    <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&legend=top-left" />
  </picture>
</a>

## 链接

- [发布版本](https://github.com/keiskeies/git-desktop/releases)
- [问题反馈](https://github.com/keiskeies/git-desktop/issues)
- [报告安全漏洞](https://github.com/keiskeies/git-desktop/security/advisories/new)
- [安全政策](docs/SECURITY.md)
- [发布流程](docs/release.md)
- [手工冒烟清单](docs/manual-smoke-checklist.md)
- [许可证复核](docs/license-audit.md)
- [变更记录](CHANGELOG.md)
- [DESIGN.md](DESIGN.md)
- [IDEA Git 插件对标审计与优化设计](docs/IDEA%20Git%20插件对标审计与优化设计.md)
- [NOTICE](NOTICE)

## 许可证

采用 Apache License 2.0 或 MIT 许可证（二选一）——`MIT OR Apache-2.0`（见
`Cargo.toml` 的 workspace 元数据、[LICENSE](LICENSE)、[LICENSE-MIT](LICENSE-MIT)、
[LICENSE-APACHE](LICENSE-APACHE) 与 [NOTICE](NOTICE)）。

第三方组件清单在 `ui/src/data/third-party-rust.json`（642 个 crate）与
`ui/src/data/third-party-node.json`（85 个包），由 `Cargo.lock` 与
`ui/package-lock.json` 生成，并由 `node scripts/licenses.mjs --check` 校验。
[docs/license-audit.md](docs/license-audit.md) 是对这些许可证的工程复核，不是
法律意见，也不是法律签署。

---

<p align="center">如果这个项目对你有帮助，欢迎点一颗 Star。</p>
