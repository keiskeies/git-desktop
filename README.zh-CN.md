# ai-git

<p align="left">
  <a href="README.md">English</a> ·
  <strong>简体中文</strong> ·
  <a href="README.ja.md">日本語</a>
</p>

参照 JetBrains IDEA Git 工具窗口打造的桌面 Git 客户端，核心原则是
**不重写 Git，只重写「使用 Git 的体验」**。Rust 引擎（gix + libgit2 + 系统
`git`）、Tauri v2 壳、React 前端。产品与工程规格见
[DESIGN.md](DESIGN.md)；本文件介绍项目是什么、如何构建与运行。

## 为什么做这个

基于 JVM 的客户端为启动与内存付出了原生壳不需要的代价。本项目从第一天起
设定硬性性能预算，并在 CI 中把关：

| 预算 | 目标 |
| --- | --- |
| 冷启动到可交互 | < 300 ms |
| 空闲常驻内存 | < 150 MB |
| 10 万文件仓库 `git status` | < 2 s |
| 100 万提交日志查询 | < 100 ms |

## 功能（按路线图推进，详见 DESIGN.md §2）

- IDEA 风格的 Commit 工具窗口：变更树、Amend、Stash、回滚
- 双栏 Diff 查看器，超大仓库虚拟化、增量状态刷新
- Git Log 工具窗口：分支图、提交列表、提交详情
- 多仓库标签页，分支选择器（checkout / update / push / compare）
- 凭据不落盘的凭据处理
- CI 无法观察的发布把关流程见 `docs/`

## 界面

布局遵循 IDEA Git 工具窗口：左侧 Commit 工具窗口、中央 Diff 查看器、
底部 Git 日志工具窗口，最下方是状态栏。

![主窗口](assets/screenshots/main.png)

### Commit 工具窗口（左侧）

变更树按已暂存 / 未暂存 / 未跟踪分组，支持按文件勾选纳入提交；
工具栏提供回滚、Stash 等操作；底部有修补上次提交（Amend）、提交信息历史与
AI 生成提交信息。

![提交面板](assets/screenshots/commit-panel.png)

### Diff 查看器（中央）

双栏 / 统一视图、单词级高亮、差异块导航、按 hunk 勾选纳入下次提交、
就地编辑、三方冲突解决与图片对比；面包屑栏可快速跳转路径段。

![差异查看器](assets/screenshots/diff-view.png)

### Git 日志（底部）

左侧分支树（本地 / 远程 / 标签），虚拟化提交列表带图形轨道，支持
ref / 作者 / 日期 / 路径过滤与哈希搜索；右侧提交详情面板展示变更文件树。
旁边页签覆盖贮藏、工作区、子模块与 LFS。

![Git 日志](assets/screenshots/log-graph.png)

### 设置

外观（主题、语言、缩放、字号、密度、对比度）、Git 行为、Diff 选项、
外部工具、更新通道、隐私与本仓库覆盖设置。凭据永不落盘。

![设置](assets/screenshots/settings.png)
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
cargo run -p ai-git-app            # Tauri 窗口加载开发服务器
```

也可以把前端构建后内嵌（不启动开发服务器）：

```bash
npm run build --prefix ui
cargo build -p ai-git-app --features custom-protocol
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

`check-i18n` 校验 Rust 侧可发出的每个引擎消息键在 `en-US` 与 `zh-CN` 中都有文案
（DESIGN.md 决策 D28）。

`check-bindings` 从 Rust 源码重新推导每个 DTO / 枚举的线上结构（按 serde 自身的
rename 规则），并与 UI 实际引用的 `ui/src/api/types.ts` 对比。改动 DTO 后重新生成
TypeScript 绑定的方法：

```bash
cargo test -p ai-git-app export_typescript_bindings
npm run check-bindings --prefix ui
```

### Windows 构建说明

构建整个 workspace 需要 cargo 所在的 shell 具备 MSVC 环境，因此上述命令假定已先
运行 `vcvars64.bat`（在 Developer Prompt 中则已满足）。若测试二进制内的 Git 操作
报 `sh.exe`/钩子错误，通常是 workspace 的 target 目录问题：把 `CARGO_TARGET_DIR`
设成本地卷上的短路径（`set CARGO_TARGET_DIR=C:\ct`）后重新构建。

性能预算（release 构建，三取优）：

```bash
cargo build --release -p ai-git-bench
./target/release/bench status 100000        # < 2s
./target/release/bench log 1000000          # < 100ms
./target/release/bench open 100000          # < 300ms
./target/release/bench incremental 100000   # < 300ms
```

## 打包

```bash
npm run build --prefix ui
npx tauri build                                  # 按 DESIGN.md 4.11 生成安装包
npx tauri build --no-bundle                      # 仅生成可执行文件
```

签名、自动更新与 macOS 公证流程见 DESIGN.md 4.11，本仓库尚未接入。

## 许可证

采用 Apache License 2.0 或 MIT 许可证（二选一，见 `Cargo.toml` workspace 元数据）。