# git-desktop

<p align="left">
  <a href="README.md">English</a> ·
  <strong>简体中文</strong> ·
  <a href="README.ja.md">日本語</a>
</p>

**一款参照 JetBrains IDEA Git 工具窗口打造的桌面 Git 客户端。**

很多人第一次学 Git 就是在 IDEA 里：左边的 Commit 工具窗口、中间的 Diff 编辑器、
底部的 Git Log 工具窗口、顶栏的分支弹窗，还有 Ctrl+K 这样的快捷键——这套工作流
早就长在了肌肉记忆里。git-desktop 想做的，就是把这套工作流原样搬进一个启动快、
不依赖 IDE 的桌面应用。

核心原则是 **不重写 Git，只重写「使用 Git 的体验」**。Git 的语义交给 Rust 引擎
（gix、libgit2 与系统 git）；界面则延续 IDEA 的信息密度、停靠式工具窗口与
键盘优先的习惯。产品与工程规格见 [DESIGN.md](DESIGN.md)，本文件带你看界面，
并说明如何构建、测试和运行。

## 为什么要用 IDEA 那样的 Git 窗口

| IDEA 里的 Git 习惯 | git-desktop 如何保留它 |
| --- | --- |
| 提交是一个**停靠的工具窗口**，不是挡住代码的弹窗 | 左侧常驻 Commit 窗口，中央打开 Diff，底部是 Log；勾文件和提交都不丢上下文。 |
| **变更列表是一棵树**，不是一列平铺的文件 | 变更按已暂存 / 未暂存 / 未跟踪分组，可按目录（Ctrl+P）或模块（Ctrl+M）组织，带三态复选框，忽略文件淡显。 |
| **Diff 就在编辑器里** | Diff 以中央标签页打开，有面包屑、单词级高亮、hunk 勾选框与就地编辑。 |
| **历史是一个工具窗口** | Log 停在底部：分支树、图形轨道、筛选条件、提交详情，旁边还有贮藏、工作区、子模块与 LFS 页签。 |
| **分支名就是命令** | 点顶栏的分支名，就是检出、新建分支/标签、重命名、删除、更新、推送、获取、上游、远程仓库、比较。 |
| **键盘是主路径** | Ctrl+K、Ctrl+Shift+K、Ctrl+T、Ctrl+F、Ctrl+W；再加上命令面板（Ctrl+Shift+P）与快捷键参考（?）。 |
| **把界面调成自己的** | 主题、语言、缩放、字号、密度、对比度，Git 与 Diff 行为，外部工具，以及本仓库覆盖设置，都在设置里。 |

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

## 能做什么

- **Commit 工具窗口**：停靠的变更树，三态复选框、按目录或模块分组、Amend、
  提交信息历史与模板、提交选项、提交并推送、回滚、贮藏与补丁导出。
- **完整 Diff 查看器**：双栏与统一视图、空白忽略模式、单词级高亮、变更导航、
  按 hunk 纳入提交、就地编辑、逐块冲突编辑器、图片对比、Git Blame 与面包屑。
- **Git Log 工具窗口**：本地 / 远程 / 标签分支树、图形轨道、虚拟化提交列表、
  分支 / 用户 / 日期 / 路径 / 正则筛选、哈希搜索、带变更文件树的提交详情与比较，
  以及旁边的贮藏、工作区、子模块和 LFS 页签。
- **键盘优先的外壳**：多仓库标签页、分支菜单、Ctrl+Shift+P 命令面板、`?`
  快捷键参考，以及 Ctrl+Shift+T 重新打开已关闭的标签。
- **Git 仍然是 Git**：引擎由 gix + libgit2 + 系统 git 组成。Session 模式的凭据只在
  本进程内存里，不写入应用文件或日志；默认的 Keyring 模式把凭据交给 git 的
  credential helper，由它决定是否存进系统钥匙串或磁盘。

完整功能规格与路线图见 DESIGN.md §2。

## 界面

> 以下截图都来自运行中的应用——深色主题、中文界面、演示仓库名为 `ai-test`。
> 第一张图上的编号是为本 README 后加的；其余都是应用本身的画面。

### 主窗口一览

一张图里就是完整的 IDEA 界面。图中的编号对应下面的表格。

![主窗口与编号标注：1 顶栏，2 Commit 工具窗口，3 Diff 查看器，4 Git Log，5 状态栏](assets/screenshots/main-overview.png)

| # | 区域 | 标注指向的内容 |
| :-: | --- | --- |
| 1 | **顶栏** | 仓库标签 `ai-test`（关闭 ×，旁边用 + 再开一个）、分支选择器 `main`；右侧是获取、更新、提交 Ctrl+K、推送与设置齿轮。 |
| 2 | **Commit 工具窗口** | 标题 `提交`；`未版本控制文件 2 个文件` 分组与每行复选框；`修补上次提交`（Amend）；`提交信息` 输入区；`提交` / `提交并推送…` 按钮。 |
| 3 | **Diff 查看器** | 提交标签 `提交 08b4b88d: backend/app/modules/audit/models.py`；`2 处差异，已包含 2`；`正在与第一父提交 08b4b88d 比较`；双栏 Python 代码、红绿增删行、hunk 复选框，以及右侧的 `当前版本` 勾选框。 |
| 4 | **Git Log** | 页签 `日志`、`贮藏`、`工作区`、`子模块`、`LFS (大文件存储)`；分支树、带图形轨道的提交列表、筛选条件与提交详情。 |
| 5 | **状态栏** | 左边是 `ai-test: backend/app/modules/audit/models.py`；右边是当前分支 `main`、`2 项变更` 与 任务。 |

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

每一项都是针对当前仓库就地执行的动作，不用另开一个分支管理对话框。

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

同一个查看器还承载：双栏 / 统一布局、四种空白忽略模式、单词级高亮、差异块
导航与就地编辑（Ctrl+S 保存正在编辑的文件）。未解决的冲突会进入逐块冲突
编辑器，带上一处 / 下一处冲突导航；图片对比与 Git Blame 注记也用这块区域；
面包屑可切换路径段。从 Log 里发起比较，会在这里另开一个标签页。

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

### 设置

![设置对话框：外观页签含主题、语言、界面缩放、字号、密度、对比度；另有 Git、Diff、外部工具、行为、更新、隐私、本仓库覆盖与第三方声明页签](assets/screenshots/settings.png)

**设置** 对话框的页签有：外观、Git、Diff（差异）、外部工具、行为、更新、隐私、
本仓库覆盖、第三方声明。

截图停在外观页：

- 主题：浅色 / 深色 / 跟随系统；语言：跟随系统；
- 界面缩放 100%（范围 80–200%），界面字号 13px（范围 11–20px）；
- 密度：紧凑；对比度：跟随系统 / 标准 / 高对比；
- 一个 `查看引导` 按钮；
- 底部：恢复默认 / 导入 / 导出 / 取消 / 保存，旁边注明全局配置保存后立即
  生效，本仓库覆盖只作用于当前打开的仓库。

设置是一个对话框而不是第二个应用：挑完外观（主题、语言、缩放、字号、密度、
对比度），同一排页签里还有 Git 行为、Diff 选项、外部工具、更新通道、隐私、
本仓库覆盖与第三方声明。凭据信任 git 的 helper，而不是应用自己的存储：Session
模式只在内存里保留（不写入应用文件或日志），默认的 Keyring 模式交给 git 的
credential helper，可能存进系统钥匙串或磁盘（DESIGN.md §4.10）。

### 命令面板

按 **Ctrl+Shift+P** 打开浮层式的命令面板——记不住快捷键时，这是最快的入口。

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

## 环境要求

- Rust（见 `rust-toolchain.toml`），Windows 上使用 MSVC 工具链
- Node.js 20+ 与 npm
- 已加入 `PATH` 的系统 `git`（网络操作与钩子都经由它执行）
- Windows 上的 WebView2 运行时（Windows 11 预装）

## 目录结构

| 路径 | 内容 |
| --- | --- |
| `core/` | Git 引擎：`api` / `app` / `domain` / `ports` / `adapters`（DESIGN.md 4.12） |
| `src-tauri/` | Tauri v2 壳：IPC 命令、设置、单实例、调度器 |
| `ui/` | React 18 + TypeScript + Ant Design 5 前端 |
| `bench/` | 性能基准与预算（DESIGN.md 3） |
| `docs/` | CI 无法观察的发布把关流程（DESIGN.md 3，决策 D37） |

## 开发

```bash
npm ci --prefix ui
npm run dev --prefix ui            # Vite 监听 :1450
cargo run -p git-desktop-app            # Tauri 窗口加载开发服务器
```

也可以把前端构建后内嵌（不启动开发服务器）：

```bash
npm run build --prefix ui
cargo build -p git-desktop-app --features custom-protocol
```

## 质量门禁

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
npm run typecheck --prefix ui
npm run check-i18n --prefix ui
npm run check-bindings --prefix ui
npm run build --prefix ui
```

上面的质量门禁在 GitHub Actions 工作流（`.github/workflows/ci.yml`）里运行。性能门禁是
同一工作流和 `.github/workflows/bench.yml` 里的独立 job；它们各自用哪种方式核对
DESIGN.md §3 的哪几行，见下面的性能基准小节。CI 无法观察的步骤写在
`docs/manual-smoke-checklist.md`（DESIGN.md 决策 D37）。

`check-i18n` 校验 Rust 侧可发出的每个引擎消息键在 `en-US` 与 `zh-CN`
中都有文案（DESIGN.md 决策 D28）。

`check-bindings` 从 Rust 源码重新推导每个 DTO / 枚举的线上结构（按 serde
自身的 rename 规则），并与 UI 实际引用的 `ui/src/api/types.ts` 对比。改动
DTO 后重新生成 TypeScript 绑定的方法：

```bash
cargo test -p git-desktop-app export_typescript_bindings
npm run check-bindings --prefix ui
```

### Windows 构建说明

构建整个 workspace 需要 cargo 所在的 shell 具备 MSVC 环境，因此上述命令假定
已先运行 `vcvars64.bat`（在 Developer Prompt 中则已满足）。若测试二进制内
的 Git 操作报 `sh.exe` / 钩子错误，通常是 workspace 的 target 目录问题：
把 `CARGO_TARGET_DIR` 设成本地卷上的短路径（`set CARGO_TARGET_DIR=C:\ct`）
后重新构建。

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

## 打包

```bash
npm run build --prefix ui
npx tauri build                                  # 按 DESIGN.md 4.11 生成安装包
npx tauri build --no-bundle                      # 仅生成可执行文件
```

发布构建走 `.github/workflows/release.yml`：推送 `v<version>` tag（须与 `src-tauri/tauri.conf.json` 的 version 一致）会构建六个平台目标、为 updater 归档签名、生成 `latest.json` 并创建**草稿** GitHub Release；手动 `workflow_dispatch` 默认只跑 preflight（`dry_run: true`）。签名、公证与需要配置的 GitHub variables/secrets 见 [docs/release.md](docs/release.md)。这条流水线还没有在 GitHub runner 上实际跑过，草稿须等候选产物通过 `docs/manual-smoke-checklist.md` 的 A 组与 B 组后才发布。背景见 DESIGN.md 4.11。

## 许可证

采用 Apache License 2.0 或 MIT 许可证（二选一，见 `Cargo.toml` 的
workspace 元数据）。

安全报告见 [docs/SECURITY.md](docs/SECURITY.md)，变更记录见
[CHANGELOG.md](CHANGELOG.md)。
