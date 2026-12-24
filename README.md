# git-desktop

<p align="left">
  <strong>English</strong> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a>
</p>

**A desktop Git client modeled on the JetBrains IDEA Git tool window.**

git-desktop starts from a simple observation: many of us learned Git inside IDEA.
The Commit tool window on the left, the diff editor in the middle, the Git Log
tool window at the bottom, the branch popup in the top bar, shortcuts like
Ctrl+K — that is the Git workflow already in our muscle memory. git-desktop rebuilds
that workflow as a fast, self-contained desktop app.

The governing principle is **not rewriting Git, only rewriting the experience of
using Git**. Git semantics come from the Rust engine (gix, libgit2 and system
git); the interface takes IDEA's information density, docked tool windows and
keyboard-first habits. The product and engineering specification lives in
[DESIGN.md](DESIGN.md) (Chinese); this file shows what the app looks like and
explains how to build, test and run it.

## Why an IDEA-style Git window

| The IDEA Git habit | How git-desktop keeps it |
| --- | --- |
| Commit is a docked **tool window**, not a dialog that covers the code | The Commit window stays on the left while the diff is open in the centre and the Log sits below; tick files and commit without losing context. |
| A **changelist tree**, not a flat file list | Changes are grouped into staged / unstaged / untracked, grouped by directory (Ctrl+P) or module (Ctrl+M), with three-state checkboxes and dimmed ignored files. |
| **Diff lives in the editor** | Diffs open as centre tabs with breadcrumbs, word-level highlighting, hunk checkboxes and in-place editing. |
| **History is a tool window** | The Log sits in the bottom dock: branch tree, graph rail, filter chips, commit detail, plus Stash, Worktrees, Submodules and LFS tabs. |
| **The branch is the command** | Click the branch name in the top bar for checkout, new branch/tag, rename, delete, update, push, fetch, upstream, remotes, compare. |
| **The keyboard is a main path** | Ctrl+K, Ctrl+Shift+K, Ctrl+T, Ctrl+F and Ctrl+W — plus a command palette (Ctrl+Shift+P) and a shortcut reference (?). |
| **Configure the room** | Theme, language, scale, font size, density, contrast, Git and diff behavior, external tools and per-repository overrides in Settings. |

A JVM-based IDE is convenient for exactly this reason, but it also carries
startup and memory cost that a native shell does not need. git-desktop keeps the
workflow and sets hard budgets from day one. Not every number is gated in CI
the same way, so the table names how each one is checked (DESIGN.md §3):

| Budget | Target | How it is checked |
| --- | --- | --- |
| Cold start to interactive | < 300 ms | CI proxy `cold-open` (cache-cold engine open + skeleton paint) — not the literal webview TTI |
| Idle resident memory | < 150 MB | CI measured `rss` — the engine process only; the webview process is excluded |
| `git status` on 100k-file repo | < 2 s | CI measured `status` (hot cache) |
| Log query on 1M commits | < 100 ms | CI proxy `log` — a 1000-row page fetch; the 60 fps scroll itself is a manual check |

The remaining DESIGN.md §3 budgets include four webview-only rows that CI
cannot check and that live in `docs/manual-smoke-checklist.md`: 50 ms click
feedback, 100 ms theme switch, 60 fps layout drag, 100 ms language switch.
`bench coverage` prints the measured / proxy / manual classification of all 13
rows.

## What you get

- **The Commit tool window.** A docked changelist tree with three-state
  checkboxes, directory or module grouping, amend, message history and
  templates, commit options, Commit and Push, rollback, stash and patch export.
- **A full Diff viewer.** Side-by-side and unified views, ignore-whitespace
  modes, word-level highlight, change navigation, per-hunk inclusion, in-place
  editing, a block-by-block conflict editor, image diff, Git blame and
  breadcrumbs.
- **The Git Log tool window.** Local / remote / tag branch tree, a graph rail,
  a virtualized commit list, branch / user / date / path / regex filters, hash
  search, a commit-detail pane with a changed-file tree and compare — next to
  the Stash, Worktrees, Submodules and LFS tabs.
- **A keyboard-first shell.** Multi-repository tabs, the branch menu, the
  Ctrl+Shift+P command palette, the `?` shortcut reference and
  Ctrl+Shift+T to reopen a closed tab.
- **Git is still Git.** The engine is gix + libgit2 + the system git.
  Session-mode credentials live only in this process's memory and are never
  written to app files or logs; the default Keyring mode hands them to git's
  credential helper, which may store them in the OS keychain or on disk.

The full feature specification and roadmap are in DESIGN.md §2.

## Interface

> All screenshots below are captures of the running build — dark theme, Chinese
> UI, a demo repository named `ai-test`. The numbers in the first image
> were added for this README; the rest is the app itself.

### Main window at a glance

One frame contains the whole IDEA surface. The numbered call-outs are the legend
for the table below.

![Main window with numbered call-outs: 1 top bar, 2 Commit tool window, 3 Diff viewer, 4 Git Log, 5 status bar](assets/screenshots/main-overview.png)

| # | Region | What the call-out points at |
| :-: | --- | --- |
| 1 | **Top bar** | The repository tab `ai-test` (close ×, another tab with +), the branch selector `main`, and on the right Fetch, Update, Commit Ctrl+K, Push and the settings gear. |
| 2 | **Commit tool window** | Title `提交` (Commit); the `未版本控制文件 2 个文件` ("2 untracked files") group with per-file checkboxes; `修补上次提交` (amend); the `提交信息` message box; the Commit / Commit and Push… buttons. |
| 3 | **Diff viewer** | The commit tab `提交 08b4b88d: backend/app/modules/audit/models.py`; `2 处差异，已包含 2` ("2 changes, 2 included"); `正在与第一父提交 08b4b88d 比较` ("comparing with first parent 08b4b88d"); side-by-side Python with red/green lines, hunk checkboxes and the `当前版本` ("current version") checkbox. |
| 4 | **Git Log** | Tabs `日志` (Log), `贮藏` (Stash), `工作区` (Worktrees), `子模块` (Submodules), `LFS (大文件存储)`; the branch tree, commit list with a graph rail, filters, and the commit-detail pane. |
| 5 | **Status bar** | Left: `ai-test: backend/app/modules/audit/models.py`. Right: the current branch `main`, `2 项变更` ("2 changes") and Tasks. |

Without the call-outs: [main.png](assets/screenshots/main.png).

### Branch menu

The branch selector in the top bar is the IDEA branch popup, rebuilt: every
operation on a branch is gathered into one menu that opens from the branch name.

![Branch menu: checkout list plus new branch, rename, delete, update, push, fetch, set upstream, new tag, manage remotes, compare, copy branch name, show in log](assets/screenshots/branch-menu.png)

From top to bottom the screenshot shows:

- **Checkout** (`检出`) — the checked-out branch `main` is ticked,
  followed by `backup/pre-scrub-main`.
- **Create and tidy up** — New Branch…, Rename Current Branch…, Delete Branch…,
  New Tag….
- **Sync** — Update (Pull)…, Push…, Fetch, Set Upstream…, Manage Remotes.
- **Inspect** — Compare…, Copy Branch Name, Show in Log.

Every entry is an action on the repository in context, so there is no separate
branch-management dialog to open and close.

### Commit tool window (left)

`commit-panel.png` shows the left dock on its own:

![Commit tool window: toolbar, untracked files list, amend checkbox, commit message box and commit buttons](assets/screenshots/commit-panel.png)

How to read it:

- The title is `提交` (Commit), with the `⋮` more menu.
- The icon toolbar: refresh, rollback, stash changes, export patch, preview
  selected file, view options, expand / collapse.
- The change tree: `未版本控制文件 2 个文件` ("2 untracked files") lists the
  two `browser-screenshots/...` files. The box on the left is the include
  checkbox; the `U` on the right is the status.
- `修补上次提交` (Amend last commit) has its own options popup; the clock is
  commit-message history, the ✨ button is AI message generation, and 👤 chooses
  the author for this commit.
- The `提交信息` ("Commit message") field and the two actions `提交` and
  `提交并推送…` ("Commit" and "Commit and Push…").

Working the panel is the IDEA changelist loop. Tick a file — or a folder, where
the three-state checkbox shows a partial selection — to say what goes into the
next commit; a checkbox on a hunk in the diff does the same at block level.
Ctrl+K focuses the message, Ctrl+Enter commits, Ctrl+O opens commit options.
View options switch the tree between directories and modules and reveal ignored
files (shown dimmed and italic). Rollback previews its diff before it runs and
can also remove the local copy of a new file; Stash sets work aside; Export
Patch… writes the staged and unstaged changes as one `.patch`; Preview
shows the selected file.

The message box offers history, template insertion and a per-commit author. The
✨ AI-message button is present but disabled in this version; the UI says so in
its tooltip ("AI message generation is not available in this version.").

### Diff viewer (centre)

![Diff viewer: commit tab, toolbar, breadcrumb, side-by-side diff with hunk checkboxes, change counter and current-version checkbox](assets/screenshots/diff-view.png)

- Active tab: `提交 08b4b88d: backend/app/modules/audit/models.py`.
- Toolbar: `↑ ↓` previous / next change, `← →` diff back / forward,
  `双栏视图` (side-by-side view), `不忽略` (whitespace: do not ignore),
  `高亮单词` (highlight words), then close, history, edit, settings and
  other view actions.
- Breadcrumb: `08b4b88d backend / app / modules / audit / models.py`.
- `2 处差异，已包含 2` — "2 changes, 2 included" — and
  `正在与第一父提交 08b4b88d 比较` — "comparing with first parent
  08b4b88d". `当前版本` ("current version") is ticked on the right.
- Python's `AuditLog` model, with line numbers, a hunk heading, red removed
  and green added lines. Every added block carries a checkbox: ticked hunks are
  included in the next commit. `LF` in the corner is the line-ending
  indicator.

The same viewer is the place for unified or side-by-side layout, the
ignore-whitespace modes, word-level highlight, change-block navigation and
in-place editing (Ctrl+S saves the file being edited). Unresolved conflicts get
a block-by-block conflict editor with previous / next conflict navigation;
image diffs and Git blame annotations use the same area; the breadcrumb switches
path segments. Opening a comparison from the Log lands in another tab here.

### Git Log (bottom)

![Git Log: branch tree, graph rail, commit filters, commit detail and Stash / Worktrees / Submodules / LFS tabs](assets/screenshots/log-graph.png)

- Tabs: `日志` (Log, active), `贮藏` (Stash), `工作区` (Worktrees),
  `子模块` (Submodules), `LFS (大文件存储)`.
- Left sidebar: a `分支或标签` ("branch or tag") search field, then
  `HEAD (当前分支)` → `本地` (Local: `main`, `backup/pre-scrub-main`)
  → `远程` (Remote: `origin/main`) → tags.
- The list header has a `文本或哈希` ("text or hash") search box, the
  filter chips `.* Cc` (regex), `分支` (branch), `用户` (user),
  `日期` (date) and `路径` (path), the count `724 个提交`
  ("724 commits"), and refresh / pause controls.
- Each row draws its graph lane, a ref badge (`main`), the commit message,
  the author `TestPilot Dev` and the timestamp — for example
  `feat(web): …` dated 2026-12-20 17:57.
- The detail pane on the right shows the refs, author and date, a changed-file
  tree (`backend → app → modules → audit` with `models.py` and
  `services.py`, plus change counts) and the commit message.

The Log is the navigation centre: pick a commit to read its files on the right,
filter by branch, user, date or path, type part of a hash, or compare commits
into the diff viewer. The list is virtualized and the graph rail is drawn on a
canvas, so the 1M-commit budget above is a product requirement rather than a
hope. The Stash, Worktrees, Submodules and LFS tabs live alongside the Log in
the same bottom dock.

### Settings

![Settings dialog: Appearance tab with theme, language, UI scale, font size, density, contrast; tabs for Git, Diff, external tools, behavior, updates, privacy, per-repository overrides and third-party notices](assets/screenshots/settings.png)

The **设置** (Settings) dialog has tabs for 外观 (Appearance), Git, Diff,
外部工具 (External tools), 行为 (Behavior), 更新 (Updates), 隐私 (Privacy),
本仓库覆盖 (Per-repository overrides) and 第三方声明 (Third-party notices).

The screenshot is the Appearance tab:

- 主题 (theme): 浅色 (Light), 深色 (Dark), 跟随系统 (System);
  语言 (language): 跟随系统 (System);
- 界面缩放 (UI scale) 100% (range 80–200%) and 界面字号 (UI font size) 13 px
  (range 11–20 px);
- 密度 (density): 紧凑 (Compact); 对比度 (contrast): 跟随系统 / 标准 / 高对比
  (System / Standard / High contrast);
- the 查看引导 (View the tour) button;
- footer: 恢复默认 / 导入 / 导出 / 取消 / 保存 (Restore defaults / Import /
  Export / Cancel / Save), next to the note that global settings apply on save
  and per-repository overrides apply only to the open repository.

Settings is a dialog rather than a second application: after you pick a look
(theme, language, scale, font size, density, contrast) the same tabs cover Git
behavior, diff options, external tools, update channel, privacy, repository
overrides and third-party notices. Credentials trust git's helper, not the
app's own store: Session mode keeps them in memory only (never in app files or
logs), while the default Keyring mode delegates to git's credential helper,
which may persist them in the OS keychain or on disk (DESIGN.md §4.10).

### Command palette

Press **Ctrl+Shift+P** for a floating command palette — the quickest way to reach
a command whose shortcut you do not remember.

![Command palette: input field and rows for Open Repository, Clone, Initialize, Fetch, Fetch All Remotes, Update (Ctrl+T), Push (Ctrl+Shift+K), Refresh (F5), Rollback, Stash](assets/screenshots/command-palette.png)

- The search field is `输入命令…` ("type a command…").
- The visible results: 打开仓库… (Open Repository…), 克隆仓库… (Clone
  Repository…), 初始化仓库… (Initialize Repository…), 获取（更新选项）… (Fetch
  (Update Options)…), 获取全部远程 (Fetch All Remotes), 更新（拉取）… (Update
  (Pull)…), 推送… (Push…), 刷新仓库 (Refresh Repository), 回滚变更… (Rollback
  Changes…), 贮藏变更… (Stash Changes…).
- Shortcut badges sit on the right of commands that have one, and the footer
  reads `命令面板` (Command palette).
- The badges come from the same shortcut table the key handler reads, so the
  palette cannot advertise a key that does not fire.

### Keyboard shortcut reference

Press **?** while you are not typing to open the shortcut reference. Its groups
are Global, View, Zoom, Diff view and Commit.

![Keyboard shortcut reference: Global shortcuts, view shortcuts, zoom, Diff view navigation, commit; Esc closes](assets/screenshots/shortcuts.png)

| Group | Action | Keys |
| --- | --- | --- |
| Global | Open command palette | `Ctrl+Shift+P` |
| Global | Push… | `Ctrl+Shift+K` |
| Global | Update (Pull)… | `Ctrl+T` |
| Global | Refresh repository | `F5` |
| Global | Close active diff, else the repository tab | `Ctrl+W` |
| Global | Keyboard shortcuts… | `?` |
| Global | Reopen closed tab | `Ctrl+Shift+T` |
| View | Focus commit message | `Ctrl+K` |
| View | Focus log search | `Ctrl+F` |
| View | Group by directory | `Ctrl+P` |
| View | Group by module | `Ctrl+M` |
| Zoom | Zoom in | `Ctrl++` or `Ctrl+=` |
| Zoom | Zoom out | `Ctrl+-` |
| Zoom | Reset zoom | `Ctrl+0` |
| Diff view | Back | `←` |
| Diff view | Forward | `→` |
| Diff view | Save the file being edited | `Ctrl+S` |
| Commit | Commit options | `Ctrl+O` |
| Commit | Commit changes | `Ctrl+Enter` |

Esc closes the dialog. Every row is rendered from the same shortcut table that
the key handler dispatches from, so a listed binding always matches behaviour.

## Requirements

- Rust (see `rust-toolchain.toml`) with the MSVC toolchain on Windows
- Node.js 20+ and npm
- A system `git` on `PATH` (network operations and hooks run through it)
- WebView2 runtime on Windows (preinstalled on Windows 11)

## Layout

| Path | Contents |
| --- | --- |
| `core/` | Git engine: `api` / `app` / `domain` / `ports` / `adapters` (DESIGN.md 4.12) |
| `src-tauri/` | Tauri v2 shell: IPC commands, settings, single instance, scheduler |
| `ui/` | React 18 + TypeScript + Ant Design 5 frontend |
| `bench/` | Performance fixtures and budgets (DESIGN.md 3) |
| `docs/` | Release-gating procedures that no CI job can observe (DESIGN.md 3, decision D37) |

## Develop

```bash
npm ci --prefix ui
npm run dev --prefix ui            # Vite on :1450
cargo run -p git-desktop-app            # Tauri window loads the dev server
```

The frontend can also be built and embedded (no dev server):

```bash
npm run build --prefix ui
cargo build -p git-desktop-app --features custom-protocol
```

## Gates

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
npm run typecheck --prefix ui
npm run check-i18n --prefix ui
npm run check-bindings --prefix ui
npm run build --prefix ui
```

The quality gates above run in the GitHub Actions workflow
(`.github/workflows/ci.yml`). The performance gates are separate jobs in that
workflow and in `.github/workflows/bench.yml`; see Performance benchmarks below
for which DESIGN.md §3 rows they gate and how. Procedures CI cannot observe are
in `docs/manual-smoke-checklist.md` (DESIGN.md decision D37).

`check-i18n` verifies that every engine message key the Rust crates can emit
has copy in both `en-US` and `zh-CN` (DESIGN.md decision D28).

`check-bindings` re-derives the wire shape of every Rust DTO and enum from
the sources (applying serde's own rename rules) and diffs it against
`ui/src/api/types.ts`, the file the UI actually imports. Regenerate the
TypeScript bindings after changing a DTO with:

```bash
cargo test -p git-desktop-app export_typescript_bindings
npm run check-bindings --prefix ui
```

### Windows build notes

Building the workspace needs the MSVC environment in the same shell as cargo,
so the commands above assume you ran `vcvars64.bat` first (from a Developer
Prompt this is already the case). If Git operations inside the test binaries
fail with `sh.exe` / hooks errors, the workspace target directory is the
usual culprit: set `CARGO_TARGET_DIR` to a short path on a local volume
(`set CARGO_TARGET_DIR=C:\ct`) and build again.

### Performance benchmarks

The budgets from the top of this file are checked by the `bench` crate (release
build, best of three on the shared `ubuntu-22.04` runner; thresholds are priced
for that machine class only). Each command prints whether it measures the row or
is a declared proxy:

```bash
cargo build --release -p git-desktop-bench
./target/release/bench status 100000        # measured: hot 100k-file status < 2s
./target/release/bench incremental 100000   # measured: engine-side scoped status < 300ms
./target/release/bench rss                  # measured: engine-process RSS < 150MB (no webview)
./target/release/bench log 1000000          # PROXY for 60fps scrolling: 1000-row page < 100ms
./target/release/bench open 100000          # PROXY open-warm (warm engine open), NOT cold-start TTI
./target/release/bench cold-open 100000     # PROXY cold-start TTI: cache-cold engine open + skeleton paint
./target/release/bench diff 10000           # PROXY for diff rendering: gix read + Myers compute, no React paint
./target/release/bench switch 5             # PROXY for repo switch: cache-first engine reopen, no repaint
./target/release/bench coverage             # all 13 rows: measured / proxy / manual
```

`bench coverage` is the authoritative classification (`DESIGN.md` §3). The four
webview-only rows — click feedback < 50 ms, theme switch < 100 ms, layout drag
60 fps, language switch < 100 ms — are not measurable in CI and are checked in
`docs/manual-smoke-checklist.md`.

## Packaging

```bash
npm run build --prefix ui
npx tauri build                                  # installers per DESIGN.md 4.11
npx tauri build --no-bundle                      # executable only
```

Release builds use `.github/workflows/release.yml`: pushing a `v<version>` tag
(matching the version in `src-tauri/tauri.conf.json`) builds six platform
targets, signs the updater archives, writes `latest.json` and opens a **draft**
GitHub Release; a manual `workflow_dispatch` run defaults to a preflight only
(`dry_run: true`). Signing, notarization and the required GitHub variables and
secrets are documented in [docs/release.md](docs/release.md). The pipeline has
not been exercised on GitHub's runners yet, and a draft is published only after
the candidate artifacts pass `docs/manual-smoke-checklist.md` groups A and B.
Background: DESIGN.md 4.11.

## License

Licensed under either of Apache License, Version 2.0 or the MIT license, at
your option (see the workspace metadata in `Cargo.toml`).

Security reports: [docs/SECURITY.md](docs/SECURITY.md). Change history:
[CHANGELOG.md](CHANGELOG.md).
