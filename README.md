<p align="center">
  <img src="./assets/app-icon.png" width="112" height="112" alt="git-desktop logo" />
</p>

<h1 align="center">git-desktop</h1>

<p align="center"><strong>A desktop Git client modeled on the JetBrains IDEA Git tool window.</strong></p>

<p align="center">
  <a href="https://github.com/keiskeies/git-desktop/releases">Releases</a> ·
  <a href="https://github.com/keiskeies/git-desktop/issues">Issues</a> ·
  <a href="https://github.com/keiskeies/git-desktop/security/advisories/new">Report a vulnerability</a>
</p>

<p align="center">
  <img src="https://img.shields.io/github/v/release/keiskeies/git-desktop?style=flat-square&amp;label=version&amp;color=orange" alt="Version" />
  <img src="https://img.shields.io/badge/Rust-1.96-000?style=flat-square&amp;logo=rust" alt="Rust 1.96" />
  <img src="https://img.shields.io/badge/Tauri-2-24C8D8?style=flat-square&amp;logo=tauri" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-blue?style=flat-square" alt="Platforms: Windows, macOS, Linux" />
  <img src="https://img.shields.io/badge/UI%20languages-9-blue?style=flat-square" alt="UI languages: 9" />
  <img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square" alt="License: MIT OR Apache-2.0" />
</p>

**Language:** [简体中文](./README.zh-CN.md) | **English** | [日本語](./README.ja.md)

**Navigate:** [Highlights](#highlights) · [Interface](#interface) · [Download](#download) · [Run from
source](#run-from-source) · [Security model](#security-model) · [Star History](#star-history)

---

<p align="center">
  <img src="./assets/screenshots/main-overview.png" width="960" alt="git-desktop main window: top bar, Commit tool window on the left, diff viewer in the centre, Git Log at the bottom, status bar; numbered call-outs 1 to 5" />
  <br />
  <sub>Captured from the running build — dark theme, Chinese UI, a demo repository named <code>ai-test</code>. The numbers 1–5 were added for this README.</sub>
</p>

<p align="center">
  <a href="https://github.com/keiskeies/git-desktop/releases/latest"><strong>Download v0.1.0</strong></a>
</p>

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

## Why git-desktop

| The IDEA Git habit | How git-desktop keeps it |
| --- | --- |
| Commit is a docked **tool window**, not a dialog that covers the code | The Commit window stays on the left while the diff is open in the centre and the Log sits below; tick files and commit without losing context. |
| A **changelist tree**, not a flat file list | Changes are grouped into staged / unstaged / untracked, grouped by directory (Ctrl+P) or module (Ctrl+M), with three-state checkboxes and dimmed ignored files. |
| **Diff lives in the editor** | Diffs open as centre tabs with breadcrumbs, word-level highlighting, hunk checkboxes and in-place editing. |
| **History is a tool window** | The Log sits in the bottom dock: branch tree, graph rail, filter chips, commit detail, plus Stash, Worktrees, Submodules and LFS tabs. |
| **The branch is the command** | Click the branch name in the top bar for checkout, new branch/tag, rename, delete, update, push, fetch, upstream, remotes, compare. |
| **The keyboard is a main path** | Ctrl+K, Ctrl+Shift+K, Ctrl+T, Ctrl+F and Ctrl+W — plus a command palette (Ctrl+Shift+P), a shortcut reference (?) and keyboard navigation through every list. |
| **Configure the room** | Theme, language, scale, font size, density, contrast, Git and diff behavior, external tools, protected branches, updates and per-repository overrides in Settings. |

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

## At a glance

`6 platform targets` · `9 UI languages` · `47 palette commands` · `19 keyboard shortcuts` · `9-step tour` · `13
performance budgets`

## New in 0.1.0

0.1.0 (2026-12-31) is the first public release. It ships the IDEA Git window
described above together with a round of parity work on the Log, the Push
dialog and the guided tour.

- **Log and history tooling closer to IDEA Git.** Graph options gain **Show first parent** and **No merges**; the commit
  context menu adds **Reword…**, **Interactive Rebase from Here…**, **Fixup**, **Squash Into**, **Squash Commits**,
  **Reset Current Branch to Here** and **Push All up to Here…**, and a selected range can be compared, cherry-picked or
  reverted as a batch. Squash, Fixup and Squash Into build a validated todo list and confirm in the existing Interactive
  Rebase dialog. **Go to Hash / Branch / Tag** jumps to any ref that is loaded.
- **File History with a scope selector.** Follow a file on Current HEAD, a local branch, a remote branch or a tag;
  compare two of its revisions, and take one version — with the local changes it would replace listed first and an
  optional stash copy.
- **Branch list operations.** From the branch list you can **Show Diff with Working Tree** or choose **Checkout and
  Rebase onto «branch»…**, which checks out the branch (creating a local tracking branch when needed) and rebases it
  onto the branch you are on. A protected branch refuses to be the target.
- **A rebuilt Push dialog.** One target row with inline editing of the remote branch name, a **Force push** split button
  that uses `--force-with-lease` and is disabled for protected branches, **Push and set upstream**, opt-in **Push tags**
  (None / All / Current branch) and an expandable **Commits to push** preview that flags commits authored by someone
  else.
- **Push rejection recovery.** When the remote refuses a push because it holds commits you do not have, a **Push
  rejected** dialog offers **Fetch & rebase, then push**, **Fetch & merge, then push**, **Update and push** or **Force
  with lease**, plus **Remember this choice** and "Update and retry automatically next time".
- **Protected branches.** Settings → Git takes one pattern per line (for example `main`, `release/*`). A protected
  branch blocks force push, deleting the branch (local or remote), reset in every mode, undo / drop / reword commit,
  interactive rebase and amend; a plain commit still works. The **This repository** tab can replace the list per
  repository.
- **A nine-step guided tour.** Launch it from the welcome screen or from Settings → Appearance → Interface tour → **Take
  the tour**. It points at the main window, closing Settings first, and skips any step whose anchor is not on screen.
- **Keyboard list navigation.** Moving through a list with the keyboard washes the current row with the active-row
  background instead of drawing a focus ring, matching IDEA's list highlight.
- **Credential-helper failures are named.** When `git` cannot start the credential helper, push, fetch, pull and clone
  fail with `E_CREDENTIAL_HELPER_FAILED` and a message that points at `credential.helper` — no login dialog opens,
  because no credential was ever sent.
- **Fixes.** Diff gutter digits and hunk-checkbox alignment; settings export now writes a sibling temporary file, syncs
  it and renames it into place.

## Highlights

### Commit tool window

A docked changelist tree with three-state checkboxes, directory (Ctrl+P) or
module (Ctrl+M) grouping, amend, message history and templates, commit options
(Ctrl+O: sign-off, GPG signing, hooks, author), Commit and Push, rollback with a
diff preview, stash and patch export. The ✨ AI-message button is present but
disabled in this version, and its tooltip says so.

### Diff viewer

Side-by-side and unified views; whitespace handling from **Do not ignore** to
**Ignore formatting**, with **Show Whitespaces**; highlighting level (lines,
words, split changes, characters); change navigation; per-hunk inclusion; in-place
editing (Ctrl+S); a block-by-block conflict editor; image diff; Git blame
annotations; File History; and Compare Staged and Local.

### Git Log and history

Local / remote / tag branch tree, a canvas-drawn graph rail and a virtualized
commit list; branch, user, date, path and regex filters; hash search; graph
options **Show first parent** and **No merges**; a context menu that reads like
IDEA's — diff, compare, checkout, branch or tag here, cherry-pick, revert,
reword, interactive rebase, fixup, squash, reset, push up to here — and batch
actions on a selected range. Stash, Worktrees, Submodules and LFS tabs live in
the same dock.

### Push, fetch and merge

Push is a dialog with one editable target row, a `--force-with-lease` force
split button, opt-in tag pushing and a commit preview. When the remote rejects a
push, the recovery dialog offers rebase, merge, update-and-push or force-with-lease
and can remember the choice for this repository or as the default. A protected
branch refuses force push, deletion, reset, rewording, rebase and amend.

### Shell: tour, palette, shortcuts

Multi-repository tabs, the IDEA branch popup rebuilt as a menu, a 47-command
palette (Ctrl+Shift+P), a shortcut reference (?), and keyboard navigation
through lists. The command line follows a small contract: `git-desktop .`,
`git-desktop <path>`, `git-desktop clone <url>` and `git-desktop --new-window`;
a second launch opens a new tab in the running window.

### Git is still Git

Three lanes behind one engine: **gix** reads (opened isolated, so host config and
`GIT_*` environment cannot leak in), **libgit2** writes (index, commit, checkout,
merge, branches, tags, stash, reset), and the **system git** for the operations
that are best left to git itself — rebase, cherry-pick, revert, `reset --keep`,
`apply --3way`, and all network sync (push, fetch, pull, remotes), which never
touches the index or HEAD. Arguments are passed as arrays, never through a
shell. Session-mode credentials live only in this process's memory and are
never written to app files or logs; the default Keyring mode hands them to git's
credential helper, which may store them in the OS keychain or on disk. Hooks and
executable configuration of a repository stay disabled until you trust it.

The full feature specification and roadmap are in DESIGN.md §2.

## Interface

> All screenshots below are captures of the running build — dark theme, Chinese
> UI, a demo repository named `ai-test`. The numbers in the first image
> were added for this README; the rest is the app itself. The captures date from
> 2026-12-22 and predate some of the 0.1.0 additions (graph options, the new Push
> dialog, the nine-step tour) described above; the app's own wording is quoted
> alongside each image.

### Main window at a glance

One frame contains the whole IDEA surface. The numbered call-outs are the legend
for the table below.

![Main window with numbered call-outs: 1 top bar, 2 Commit tool window, 3 Diff viewer, 4 Git Log, 5 status
bar](assets/screenshots/main-overview.png)

| # | Region | What the call-out points at |
| :-: | --- | --- |
| 1 | **Top bar** | The repository tab `ai-test` (close ×, another tab with +), the branch selector `main`, and on the right Fetch, Update, Commit Ctrl+K, Push and the settings gear. |
| 2 | **Commit tool window** | Title `提交` (Commit); the `未版本控制文件 2 个文件` ("2 untracked files") group with per-file checkboxes; `修补上次提交` (amend); the `提交信息` message box; the Commit / Commit and Push… buttons. |
| 3 | **Diff viewer** | The commit tab `提交 08b4b88d: backend/app/modules/audit/models.py`; `2 处差异，已包含 2` ("2 changes, 2 included"); `正在与第一父提交 08b4b88d 比较` ("comparing with first parent 08b4b88d"); side-by-side Python with red/green lines, hunk checkboxes and the `当前版本` ("current version") checkbox. |
| 4 | **Git Log** | Tabs `日志` (Log), `贮藏` (Stash), `工作区` (Worktrees), `子模块` (Submodules), `LFS (大文件存储)`; the branch tree, commit list with a graph rail, filters, and the commit-detail pane. |
| 5 | **Status bar** | Left: the breadcrumb `ai-test › backend › app › modules › audit › models.py`. Right: the current branch `main`, `2 项变更` ("2 changes") and Tasks. |

Without the call-outs: [main.png](assets/screenshots/main.png).

### Branch menu

The branch selector in the top bar is the IDEA branch popup, rebuilt: every
operation on a branch is gathered into one menu that opens from the branch name.

![Branch menu: checkout list plus new branch, rename, delete, update, push, fetch, set upstream, new tag, manage
remotes, compare, copy branch name, show in log](assets/screenshots/branch-menu.png)

From top to bottom the screenshot shows:

- **Checkout** (`检出`) — the checked-out branch `main` is ticked,
  followed by `backup/pre-scrub-main`.
- **Create and tidy up** — New Branch…, Rename Current Branch…, Delete Branch…,
  New Tag….
- **Sync** — Update (Pull)…, Push…, Fetch, Set Upstream…, Manage Remotes.
- **Inspect** — Compare…, Copy Branch Name, Show in Log.

Every entry is an action on the repository in context, so there is no separate
branch-management dialog to open and close. The branch list in the Log sidebar
adds **Show Diff with Working Tree** and **Checkout and Rebase onto «branch»…**
for any branch.

### Commit tool window (left)

`commit-panel.png` shows the left dock on its own:

![Commit tool window: toolbar, untracked files list, amend checkbox, commit message box and commit
buttons](assets/screenshots/commit-panel.png)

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

![Diff viewer: commit tab, toolbar, breadcrumb, side-by-side diff with hunk checkboxes, change counter and
current-version checkbox](assets/screenshots/diff-view.png)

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

The same viewer is the place for Side-by-side viewer or Unified viewer; the
Whitespace menu — Do not ignore, Trim whitespaces, Ignore whitespaces, Ignore
whitespaces and empty lines, Ignore formatting — and the Show Whitespaces
toggle; highlighting level (Highlight lines, Highlight words, Highlight split
changes, Highlight characters, Do not highlight); change-block navigation and
in-place editing (Ctrl+S saves the file being edited). Unresolved conflicts get
a block-by-block conflict editor with previous / next conflict navigation;
image diffs and Git blame annotations use the same area; the breadcrumb switches
path segments. Compare Staged and Local… and File History open here, and
opening a comparison from the Log lands in another tab.

### Git Log (bottom)

![Git Log: branch tree, graph rail, commit filters, commit detail and Stash / Worktrees / Submodules / LFS
tabs](assets/screenshots/log-graph.png)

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

Since 0.1.0 the Log also carries the IDEA-style history tools: **Go to Hash /
Branch / Tag**, graph options **Show first parent** and **No merges**, the commit
context menu (Show Diff, Compare with Local, Compare with Branch…, Checkout
Revision, New Branch Here…, New Tag Here…, Cherry-Pick, Revert Commit…, Copy
Hash, Reword…, Interactive Rebase from Here…, Fixup, Squash Into, Reset Current
Branch to Here, Push All up to Here…), batch actions on a selected range and
**File History** with a scope selector. Rows that would rewrite a protected
branch, or that are paused on a conflict, are disabled with the reason shown.

### Settings

![Settings dialog: Appearance tab with theme, language, UI scale, font size, density, contrast; tabs for Git, Diff,
external tools, behavior, updates, privacy, per-repository overrides and third-party
notices](assets/screenshots/settings.png)

The **设置** (Settings) dialog has tabs for 外观 (Appearance), Git, Diff,
外部工具 (External tools), 行为 (Behavior), 更新 (Updates), 隐私 (Privacy),
本仓库覆盖 (This repository) and 第三方声明 (Third-party notices).

The screenshot is the Appearance tab:

- 主题 (theme): 浅色 (Light), 深色 (Dark), 跟随系统 (System);
  语言 (language): 跟随系统 (System);
- 界面缩放 (UI scale) 100% (range 80–200%) and 界面字号 (UI font size) 13 px
  (range 11–20 px);
- 密度 (density): 紧凑 (Compact); 对比度 (contrast): 跟随系统 / 标准 / 高对比
  (System / Standard / High contrast);
- the 界面导览 (**Interface tour**) field, whose button 看看引导 is
  **Take the tour**;
- footer: 恢复默认 / 导入 / 导出 / 取消 / 保存 (Restore defaults / Import /
  Export / Cancel / Save), next to the note that global settings apply on save
  and per-repository overrides apply only to the open repository.

The screenshot's helper text under 界面导览 still reads "six-step tour" (六步引导)
because the captures predate the nine-step tour; the current hint simply says the
tour is replayed for the main window.

Settings is a dialog rather than a second application: after you pick a look
(theme, language, scale, font size, density, contrast) the same tabs cover Git
behavior (update strategy, commit options, hooks, push auto-update and
**Protected branches**), diff options, external tools, update channel, privacy,
per-repository overrides and third-party notices. Credentials trust git's
helper, not the app's own store: Session mode keeps them in memory only (never
in app files or logs), while the default Keyring mode delegates to git's
credential helper, which may persist them in the OS keychain or on disk
(DESIGN.md §4.10).

### Guided tour

The tour walks through nine steps; a step whose anchor is absent is skipped:

1. Open a repository, or clone one
2. The branch you are on
3. Stage, then commit
4. Read the change before you keep it
5. History, and everything parked
6. Where the repository reports itself
7. Narrow the log without rewriting it
8. History is also a menu
9. Fetch, update, push — in that order

### Command palette

Press **Ctrl+Shift+P** for a floating command palette — the quickest way to reach
a command whose shortcut you do not remember. It lists 47 commands, including
Go to Hash / Branch / Tag, Interactive Rebase from Here…, Show Reflog… and Apply
Patch….

![Command palette: input field and rows for Open Repository, Clone, Initialize, Fetch, Fetch All Remotes, Update
(Ctrl+T), Push (Ctrl+Shift+K), Refresh (F5), Rollback, Stash](assets/screenshots/command-palette.png)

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

![Keyboard shortcut reference: Global shortcuts, view shortcuts, zoom, Diff view navigation, commit; Esc
closes](assets/screenshots/shortcuts.png)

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

## Download

The releases page lists every build:
[github.com/keiskeies/git-desktop/releases](https://github.com/keiskeies/git-desktop/releases/latest).
**v0.1.0** was published on 2026-12-31.

| Platform | File |
| --- | --- |
| Windows x64 — NSIS installer | `git-desktop_0.1.0_x64-setup.exe` |
| Windows x64 — MSI | `git-desktop_0.1.0_x64_en-US.msi` |
| Windows arm64 — NSIS installer | `git-desktop_0.1.0_arm64-setup.exe` |
| Windows arm64 — MSI | `git-desktop_0.1.0_arm64_en-US.msi` |
| macOS Intel (macOS 13.0+) | `git-desktop_0.1.0_x64.dmg` |
| macOS Apple silicon (macOS 13.0+) | `git-desktop_0.1.0_aarch64.dmg` |
| Linux x86_64 — Debian / Ubuntu | `git-desktop_0.1.0_amd64.deb` |
| Linux x86_64 — Fedora / openSUSE | `git-desktop-0.1.0-1.x86_64.rpm` |
| Linux x86_64 — portable AppImage | `git-desktop_0.1.0_amd64.AppImage` |
| Linux arm64 — Debian / Ubuntu | `git-desktop_0.1.0_arm64.deb` |
| Linux arm64 — Fedora / openSUSE | `git-desktop-0.1.0-1.aarch64.rpm` |
| Linux arm64 — portable AppImage | `git-desktop_0.1.0_aarch64.AppImage` |

Each release also carries `SHA256SUMS.txt`, a CycloneDX SBOM (`sbom.cdx.json`),
GitHub build-provenance attestations, `latest.json` and the `.sig` signatures
used by the in-app updater. The updater archives are the `.app.tar.gz` files for
macOS and the AppImage, NSIS and MSI bundles.

**The builds are not code-signed.** Windows SmartScreen may warn about the
installers (More info → Run anyway), and macOS Gatekeeper will refuse the app
until you clear the quarantine flag:

```bash
xattr -cr "/Applications/git-desktop.app"
```

**Updates.** Release builds include an in-app updater whose endpoints and
minisign public key are compiled in at release time; development and source
builds have no update channel of their own. A downloaded update is verified
against the minisign signature before it is offered, and nothing installs until
you press **Install and restart** — on Windows the installer takes over and the
window closes. AppImage, Windows NSIS / MSI and macOS `.app` builds update in the
app; `.deb` and `.rpm` copies report that they are managed by the system package
manager. In Settings → Updates you choose **Update checks** (Automatically, at
most once every 24 hours; Only when I ask; or Never, which contacts no server at
all) and the **Release channel** (Stable or Beta). Beta accepts pre-releases;
with the single endpoint list provisioned today both channels read the same
release feed.

## Run from source

### Requirements

- Rust 1.96.0 (pinned in `rust-toolchain.toml`) with the MSVC toolchain on
  Windows
- Node.js 20+ and npm (CI uses Node 24)
- A system `git` on `PATH` (network operations and hooks run through it)
- WebView2 runtime on Windows (preinstalled on Windows 11)

### Development build

```bash
git clone https://github.com/keiskeies/git-desktop.git
cd git-desktop
npm ci --prefix ui
npm run dev --prefix ui            # Vite on 127.0.0.1:1450
cargo run -p git-desktop-app       # Tauri window loads the dev server
```

The frontend can also be built and embedded (no dev server):

```bash
npm run build --prefix ui
cargo build -p git-desktop-app --features custom-protocol
```

### Linux packages

Building on Debian / Ubuntu needs the Tauri system libraries; the CI workflow
installs them with:

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf rpm
```

### Windows build notes

Building the workspace needs the MSVC environment in the same shell as cargo,
so the commands above assume you ran `vcvars64.bat` first (from a Developer
Prompt this is already the case). If Git operations inside the test binaries
fail with `sh.exe` / hooks errors, the workspace target directory is the
usual culprit: set `CARGO_TARGET_DIR` to a short path on a local volume
(`set CARGO_TARGET_DIR=C:\ct`) and build again.

### Packaging a release

```bash
npm run build --prefix ui
cargo install tauri-cli --version "^2" --locked
cargo tauri build                                  # installers for this platform
cargo tauri build --no-bundle                      # executable only
cargo tauri build --no-bundle --config '{"build":{"beforeBuildCommand":""}}'   # after a UI build, as CI does
```

Release builds use `.github/workflows/release.yml`: pushing a `v<version>` tag
(matching the version in `src-tauri/tauri.conf.json`) runs a preflight, then
builds six platform targets (Windows x64 / arm64 NSIS + MSI, macOS x64 / arm64
DMG, Linux x64 / arm64 deb, rpm and AppImage), signs the updater archives,
writes `latest.json`, `SHA256SUMS.txt`, a CycloneDX SBOM and provenance
attestations, and opens a **draft** GitHub Release. A manual `workflow_dispatch`
run defaults to a preflight only (`dry_run: true`); unchecking it rehearses the
builds without publishing. A draft is published only after the candidate
artifacts pass `docs/manual-smoke-checklist.md` groups A and B.

The workflow needs the repository variables `UPDATER_PUBKEY` and
`UPDATER_ENDPOINTS` and the secret `TAURI_SIGNING_PRIVATE_KEY` (plus
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` when the key has a password). Windows and
macOS code-signing secrets are optional and are not currently configured, so
the published binaries are unsigned. v0.1.0 was built and published by this
workflow on 2026-12-31. Signing, notarization and the full procedure are
documented in [docs/release.md](docs/release.md) (Chinese).

## Security model

- **Credentials.** The default Keyring mode delegates to your git credential
  helper (see `git config --get-all credential.helper`); the app owns no
  credential store of its own, and whether a secret lands in the OS keychain or
  on disk is the helper's decision. Session mode keeps secrets in process memory
  only, wrapped in `Zeroizing` buffers, and never writes them to app files or
  the settings document. Secrets never appear in logs.
- **Repository trust.** Executable Git configuration and hooks —
  `core.sshCommand`, `core.hooksPath`, `diff.external`, filters, credential
  helpers, and the prefixes `diff.`, `merge.`, `pager.` — stay disabled for
  read-only operations. A repository that carries them opens in a restricted
  state until you explicitly trust it (the dialog names the keys it found).
  The gix read lane opens the repository isolated, so the host's system and
  global config and `GIT_*` environment variables cannot leak in.
- **No shell.** System git is invoked with argument arrays, never a shell
  string, with `GIT_TERMINAL_PROMPT=0`, `LC_ALL` / `LC_MESSAGES` / `LANG=C` and
  `CREATE_NO_WINDOW` on Windows. Most hooks are suppressed for operations the
  app drives itself; `pre-push` is deliberately kept as a guard, and force push
  uses `--force-with-lease=<ref>:<expected-oid>` so it aborts if the remote
  branch moved.
- **SSH host keys.** An unknown host key is shown for confirmation before the
  connection continues, and a changed key produces a stronger warning; the key
  is written to `known_hosts` only when you accept it.
- **No telemetry.** The app collects nothing and sends nothing except the
  network operations you start against the remotes you configured. The
  diagnostic log stays on your machine (the Privacy tab shows its directory),
  is rotated by size — 2 MiB per file, up to 5 files, 10 MiB in total — with
  field caps and path masking, and is never uploaded automatically.
- **Updates.** The updater plugin is registered only in provisioned release
  builds; its endpoints must be HTTPS and are compiled in. Downloading and
  installing are separate steps, the downloaded file is verified against the
  minisign public key before it is offered, and nothing installs without your
  click.
- **Reporting.** Please report vulnerabilities privately through
  [GitHub security advisories](https://github.com/keiskeies/git-desktop/security/advisories/new).
  This is a volunteer project: there is no bug bounty, no service-level
  agreement and no guaranteed response time. The full policy is in
  [docs/SECURITY.md](docs/SECURITY.md).

## Architecture

```text
src-tauri/   git-desktop-app — Tauri v2 shell: IPC commands, settings, single instance,
             window state, updater provisioning, diagnostic log, scheduler, command line
core/        git-core — the engine
               api / app / domain / ports / adapters
               gix      read lane (isolated, never panics on SHA-256 repositories)
               git2     write lane: index, commit, checkout, merge, branches, tags, stash, reset
               cli      system-git fallback reads and the network sync lane (push, fetch, pull)
               fsread, pause, subprocess, modules, volume — path guard, cancellation, process trees
ui/          git-desktop-ui — React 18 + TypeScript + Ant Design 5 + Vite 6 + i18next (9 locales)
bench/       git-desktop-bench — performance fixtures and the DESIGN.md §3 budgets
docs/        security policy, release procedure, manual smoke checklist, licence audit
```

| Path | Contents |
| --- | --- |
| `core/` | Git engine: `api` / `app` / `domain` / `ports` / `adapters` (DESIGN.md 4.12) |
| `src-tauri/` | Tauri v2 shell: IPC commands, settings, single instance, scheduler |
| `ui/` | React 18 + TypeScript + Ant Design 5 frontend |
| `bench/` | Performance fixtures and budgets (DESIGN.md 3) |
| `docs/` | Release-gating procedures that no CI job can observe (DESIGN.md 3, decision D37) |

The three lanes in `core/src/adapters` are chosen per operation, not per
repository: reads go through gix, local write operations through libgit2, and
anything that needs git's own semantics or the network through the system `git`
binary. The UI never talks to a repository directly; it calls the Rust commands
and imports their wire types from `ui/src/api/types.ts`, which `check-bindings`
keeps in sync with the Rust DTOs.

## Tests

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

On the last run in this checkout, `npm test --prefix ui` reported **1,595
passing / 0 failing** and `cargo test --workspace` reported **2,422 passed /
0 failed / 1 ignored** across 21 suites.

Coverage includes:

- **Engine against real repositories and fixtures** (`core/tests`, 17 integration
  files): app router, compare, edit lane, encoding fixtures, history order
  operations, host key, operation matrices, mainline post-spawn, octopus-merge
  fixture, panic guard, real adapters, rebase and undo, re-clone recovery,
  revert subsets, settings parity, special repositories and submodule fixtures.
- **UI contracts** (`ui/src/**/__tests__`): i18n key resolution, generated
  bindings, style and value gates, pseudolocale, tour steps, rebase todo
  validation, Go to ref, push preview, list navigation, update policy and more.
- **Gate scripts with self-tests**: `check-bindings`, `check-i18n`,
  `check-styles`, `check-values`, `check-pseudolocale` and the repository-level
  `check-citations`, `check-coordinates`, `check-tables`, `check-csp` and
  `check-metrics` each accept `--self-test` and verify that their rules fire on
  injected fixtures.

`check-i18n` verifies that every engine message key the Rust crates can emit has
copy in every one of the nine UI locales (DESIGN.md decision D28), and that
screen-copy keys resolve. `check-bindings` re-derives the wire shape of every
Rust DTO and enum from the sources (applying serde's own rename rules) and
diffs it against `ui/src/api/types.ts`. Regenerate the TypeScript bindings after
changing a DTO with:

```bash
cargo test -p git-desktop-app export_typescript_bindings
npm run check-bindings --prefix ui
```

The gates run in the GitHub Actions workflow `.github/workflows/ci.yml`:
`rust` on windows-latest, ubuntu-22.04 and macos-14, `ui build`, `tauri build
smoke` on Windows and Linux, `platform smoke`, memory gates, a supply-chain
gate (pinned lock sources, baselined advisories, reproducible SBOM) and the
performance gates. `.github/workflows/bench.yml` runs the DESIGN.md §3 rows
that `ci.yml` does not, and a nightly workflow repeats the benchmarks and slow
property tests. The status of those workflows is not claimed here: at the time
of writing, the latest `ci.yml` run on `main` had failing `rust (ubuntu-22.04)`,
supply-chain and performance-gate jobs (with `ui build`, `rust (windows-latest)`,
the memory gates, the document / licence / CSP gates, the Windows and Linux
Tauri build smoke and the Windows arm64 smoke succeeding, and the macOS jobs
cancelled), `bench.yml` was green, and the nightly run was failing its bench
trend and slow proptest jobs and skipping its UI E2E job because no WebDriver
harness exists yet. Procedures CI cannot observe are in
`docs/manual-smoke-checklist.md` (DESIGN.md decision D37).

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

## Known limits

- **The published builds are unsigned.** Windows installers trigger
  SmartScreen, and macOS bundles are neither signed nor notarized (see the
  `xattr` command under Download).
- **AI message generation is disabled.** The ✨ button in the commit tool
  window is visible but does nothing in this version.
- **No native crash reporter.** A React error boundary and a report path exist,
  but there is no Rust panic hook that writes a crash file; a report relies on
  the rotated diagnostic log and the OS crash record.
- **A failing `post-commit` hook is a warning, not an error.** The commit is
  already made, so the hook failure is logged and shown, not rolled back.
- **Declared versus pinned Rust version.** `Cargo.toml` declares
  `rust-version = "1.85"`; the toolchain, CI and the release builds use 1.96.0.
- **Cancelling a system-git process.** On Windows the process job object kills
  the whole tree; on Unix only the immediate child is cancelled, so a helper
  started by a hook may keep running.
- **Updates cover the in-app builds only.** `.deb` and `.rpm` copies defer to
  the system package manager, and portable or source builds have no update
  channel. The Beta channel currently reads the same release feed as Stable and
  only adds pre-releases.
- **No patch-id cherry-pick detection.** The Log does not compute patch IDs, so
  it offers no "already cherry-picked" filter or marker.
- **No UI end-to-end tests yet.** The nightly workflow's UI E2E job is
  dispatch-only until a WebDriver harness exists; UI behaviour is covered by
  unit and contract tests and the manual smoke checklist.
- **READMEs exist in three of the nine UI languages.** The app itself ships
  nine locales; this file, `README.zh-CN.md` and `README.ja.md` are the
  translated READMEs.
- **Screenshots lag the app.** The captures under `assets/screenshots` date from
  2026-12-22 and predate the newest Log options, Push dialog and nine-step tour.
- **Licence review is pending for a few crates.** `docs/license-audit.md`
  records 2 crates with unrecognised licence metadata and one MPL-2.0 crate
  missing its local licence text; the audit is an engineering review, not a
  legal sign-off.

## Star History

<a href="https://www.star-history.com/?repos=keiskeies%2Fgit-desktop&type=date&legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)"
srcset="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&theme=dark&legend=top-left" />
    <source media="(prefers-color-scheme: light)"
srcset="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&legend=top-left" />
    <img alt="Star History Chart"
src="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&legend=top-left" />
  </picture>
</a>

## Links

- [Releases](https://github.com/keiskeies/git-desktop/releases)
- [Issues](https://github.com/keiskeies/git-desktop/issues)
- [Report a vulnerability](https://github.com/keiskeies/git-desktop/security/advisories/new)
- [Security policy](docs/SECURITY.md)
- [Release procedure](docs/release.md) (Chinese)
- [Manual smoke checklist](docs/manual-smoke-checklist.md) (Chinese)
- [Licence audit](docs/license-audit.md) (Chinese)
- [Changelog](CHANGELOG.md)
- [DESIGN.md](DESIGN.md) (Chinese)
- [IDEA Git plugin parity audit and design](docs/IDEA%20Git%20插件对标审计与优化设计.md) (Chinese)
- [NOTICE](NOTICE)

## License

Licensed under either of Apache License, Version 2.0 or the MIT license, at
your option — `MIT OR Apache-2.0` (see the workspace metadata in `Cargo.toml`,
[LICENSE](LICENSE), [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)
and [NOTICE](NOTICE)).

Third-party components are inventoried in
`ui/src/data/third-party-rust.json` (642 crates) and
`ui/src/data/third-party-node.json` (85 packages), generated from `Cargo.lock`
and `ui/package-lock.json` and checked by `node scripts/licenses.mjs --check`.
[docs/license-audit.md](docs/license-audit.md) is an engineering review of those
licences, not a legal opinion and not a legal sign-off.

---

<p align="center">If this project helps you, please consider giving it a star.</p>
