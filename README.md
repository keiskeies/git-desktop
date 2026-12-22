# ai-git

<p align="left">
  <strong>English</strong> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a>
</p>

A desktop Git client modeled on the JetBrains IDEA Git tool window —
built on the principle of **not rewriting Git, only rewriting the experience of
using Git**. Rust engine (gix + libgit2 + system `git`), Tauri v2 shell,
React frontend. The product and engineering specification lives in
[DESIGN.md](DESIGN.md) (Chinese); this file covers what the project is and how
to build and run it.

## Why

Existing JVM-based clients pay for startup and memory that a native shell does
not need. This project puts hard budgets in place from day one and gates them
in CI:

| Budget | Target |
| --- | --- |
| Cold start to interactive | < 300 ms |
| Idle resident memory | < 150 MB |
| `git status` on 100k-file repo | < 2 s |
| Log query on 1M commits | < 100 ms |

## Features (roadmap-driven, see DESIGN.md §2)

- IDEA-style Commit tool window: changelist tree, amend, stash, shelf-style rollback
- Side-by-side diff viewer with virtualized, incremental status on huge repos
- Git Log tool window: branch graph, commit list, commit detail
- Multi-repository tabs, branch picker with checkout / update / push / compare
- Credential handling that never writes secrets to disk
- Release gating docs for what CI cannot observe (see `docs/`)

## Interface

The layout follows the IDEA Git tool window: Commit tool window on the left,
a diff viewer in the center, the Git Log tool window at the bottom, and a status
bar below everything.

![Main window](assets/screenshots/main.png)

### Commit tool window (left)

The changelist tree groups staged / unstaged / untracked files, with per-file
inclusion checkboxes, rollback and stash in the toolbar, and an amend toggle,
commit-message history and AI message generation next to the commit button.

![Commit panel](assets/screenshots/commit-panel.png)

### Diff viewer (center)

Side-by-side and unified views, word-level highlighting, hunk navigation,
per-hunk inclusion in the next commit, in-place editing, three-way conflict
resolution and image diff. The breadcrumb bar jumps between path segments.

![Diff viewer](assets/screenshots/diff-view.png)

### Git Log (bottom)

Branch tree on the left (local / remote / tags), virtualized commit list with a
graph rail, ref/author/date/path filters and hash search, and a commit-detail
pane with the changed-file tree. Tabs alongside cover Stash, Worktrees,
Submodules and LFS.

![Git log](assets/screenshots/log-graph.png)

### Settings

Appearance (theme, language, scale, font size, density, contrast), Git behavior,
diff options, external tools, update channel, privacy and per-repository
overrides. Credentials are never written to disk.

![Settings](assets/screenshots/settings.png)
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
cargo run -p ai-git-app            # Tauri window loads the dev server
```

The frontend can also be built and embedded (no dev server):

```bash
npm run build --prefix ui
cargo build -p ai-git-app --features custom-protocol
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

`check-i18n` verifies that every engine message key the Rust crates can emit has
copy in both `en-US` and `zh-CN` (DESIGN.md decision D28).

`check-bindings` re-derives the wire shape of every Rust DTO and enum from the
sources (applying serde's own rename rules) and diffs it against
`ui/src/api/types.ts`, the file the UI actually imports. Regenerate the
TypeScript bindings after changing a DTO with:

```bash
cargo test -p ai-git-app export_typescript_bindings
npm run check-bindings --prefix ui
```

### Windows build notes

Building the workspace needs the MSVC environment in the same shell as cargo, so
the commands above assume you ran `vcvars64.bat` first (from a Developer Prompt
this is already the case). If Git operations inside the test binaries fail with
`sh.exe`/hooks errors, the workspace target directory is the usual culprit: set
`CARGO_TARGET_DIR` to a short path on a local volume (`set CARGO_TARGET_DIR=C:\ct`)
and build again.

Performance budgets (release build, best of three):

```bash
cargo build --release -p ai-git-bench
./target/release/bench status 100000        # < 2s
./target/release/bench log 1000000          # < 100ms
./target/release/bench open 100000          # < 300ms
./target/release/bench incremental 100000   # < 300ms
```

## Packaging

```bash
npm run build --prefix ui
npx tauri build                                  # installers per DESIGN.md 4.11
npx tauri build --no-bundle                      # executable only
```

Signing, auto-update and the macOS notarization pipeline are described in
DESIGN.md 4.11 and are not wired in this repository.

## License

Licensed under either of Apache License, Version 2.0 or the MIT license, at
your option (see `Cargo.toml` workspace metadata).