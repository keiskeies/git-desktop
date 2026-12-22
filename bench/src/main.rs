//! Performance benchmarks for DESIGN.md section 3 budgets.
//!
//! Usage:
//!   bench status [files]     full status over a generated repository
//!   bench log [commits]      fetch of one 1000-commit page over a linear history
//!   bench open [files]       engine open + HEAD resolution on a warm repo
//!                            (prints the `open-warm` proxy row — NOT the
//!                            DESIGN.md 3 cold-start TTI; the `#` scope line
//!                            printed next to the number says what it is not)
//!   bench diff [lines]       two-sided diff of a [lines]-line file (gix + Myers)
//!   bench diff-rss [lines]   peak private bytes of a child holding one
//!                            engine-side diff model over a [lines]-line file
//!                            (DESIGN.md 3 "打开 Diff 后内存"; the webview
//!                            half is not measured — there is no webview in CI)
//!   bench diff-rss-child <root>
//!                            internal: the child spawned by bench diff-rss
//!   bench cold-open [files]  first open from cold in a fresh child process,
//!                            with the on-disk snapshot cache deleted before
//!                            every measured pass (the `cold-open` row, the
//!                            DESIGN.md 3 cold-start TTI row's closest honest
//!                            measurement here — see `bench_cold_open` for
//!                            exactly what stays outside the timed region)
//!   bench cold-open-child <root> <cache-dir>
//!                            internal: the first-paint child spawned by cold-open
//!   bench switch [repos]     cache-first reopen of [repos] suspended repos
//!   bench rss                private memory of a child process holding one repo
//!   bench rss-child <root>   internal: the idle child spawned by bench rss
//!   bench suspend [repos]    resident-memory cost of [repos] suspended repos
//!   bench coverage           the 13 DESIGN.md 3 budget rows, each marked
//!                            `measured (<bench row>)` / `proxy (<bench row>)`
//!                            / `manual (<reason>)`; exit code is always 0 —
//!                            this is the CI log's coverage statement, the
//!                            gates are the measured rows themselves
//!   bench all                every budget above except rss, diff-rss and
//!                            cold-open: rss is gated by ci.yml's
//!                            memory-budgets job, diff-rss and cold-open by
//!                            bench.yml (the two are child-spawning too, and
//!                            cold-open builds the 500k-commit + 100k-file
//!                            fixture its DESIGN row names — dearer than every
//!                            other row in this list combined), so each has
//!                            its own CI step. `all` additionally prints the
//!                            four webview-side rows as `not measurable in
//!                            bench` lines: they state the coverage gap and
//!                            never affect the exit code
//!
//! Environment: BENCH_FILES (default 100_000), BENCH_COMMITS (default 1_000_000;
//! `cold-open` ignores it — its history size is the DESIGN row's fixture
//! invariant `COLD_OPEN_COMMITS`), BENCH_ENGINE (`gix` default, or `cli`),
//! BENCH_DIR (a
//! user-named directory to prepare if absent and then keep — a supplied
//! directory is never deleted, so the next run reuses it; see `workdir`),
//! BENCH_DIFF_LINES (default 10_000, sizes `diff` and `diff-rss`),
//! BENCH_SWITCH_REPOS / BENCH_SUSPEND_REPOS (default 5).
//! Output rows are machine-readable: `status <files> <ms> <changes>`,
//! `log <commits> <ms> <page>`, `open-warm <files> <ms>`, `cold-open <files> <ms>`,
//! `diff <lines> <ms> <changes>`, `diff-rss <lines> <bytes>`,
//! `switch <repos> <ms> <hits>`, `rss <subject> <bytes>`, `suspend <repos> <delta_bytes> <per_repo_bytes>`.
//! Lines starting with `#` are declarations, not rows: scenario scope lines
//! and one `# <row> timing: best/median/worst (N passes)` line per timed row.
//! The `diff` row additionally prints one `# diff <stage>: …` line per stage
//! (`open` / `read` / `compute`) — the split the 4.12.7 diff-cache row is
//! judged against; see `print_diff_split`.
//! `all` additionally prints the four webview-side DESIGN.md rows as visible
//! `<token> not measurable in bench: <reason> — covered by …` statements and
//! `coverage` prints the full 13-row coverage table as `#` declarations;
//! neither affects the exit code.
//! Exit code 1 on budget miss or on an unmeasurable platform (`rss
//! unsupported`, `suspend unsupported`, `diff-rss unsupported`,
//! `cold-open unsupported`); exit code 2 on a usage error.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::{DiffStatusDto, Snapshot};
use git_core::app::diff::compute_pair_dto;
use git_core::app::display_path;
use git_core::app::session::RepoSession;
use git_core::app::snapshot_cache::SnapshotCache;
use git_core::domain::diff::{WhitespaceStrategy, DEFAULT_CONTEXT, MAX_MYERS_LINES};
use git_core::domain::ids::{RepoId, RepoPath};
use git_core::ports::{GitRead, GitSync, GitWrite, ModuleRootDetector};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

mod process_memory;

/// DESIGN.md section 3 budgets.
const BUDGET_STATUS_MS: u128 = 2_000;
/// Proxy gate for the DESIGN.md 3 row "Log 滚动 | 100 万 commit 仓库 | 稳定
/// 60fps". The row's quantity is the webview's frame rate, which CI cannot
/// observe, so what this gate times is one page fetch feeding the scroller
/// (`bench_log`, `PAGE_SIZE` rows). The threshold is deliberately not the
/// frame budget — one frame at 60fps is 16.7ms and a page fetch does not run
/// inside a frame slot: it runs on the worker lane while the virtual list
/// keeps painting the rows it already holds. 100ms is instead derived from
/// DESIGN.md 3 itself: the table prices every off-frame one-shot UI operation
/// at < 100ms ("Diff 渲染", "切换仓库", "主题切换"), and a page refill is
/// exactly that class of work. The row is a proxy of the 60fps promise and
/// the ci.yml step names it as one; it is never proof of the frame rate.
const BUDGET_LOG_PAGE_MS: u128 = 100;
/// Threshold for the `open-warm` proxy row (see `bench_open`). It reuses the
/// DESIGN.md 3 cold-TTI number so the proxy is priced at the same 300ms the
/// promise carries; reusing the number does not make the warm measurement a
/// proof of that §3 row — the `#` scope line printed with it says what the
/// row is not.
const BUDGET_OPEN_MS: u128 = 300;
const BUDGET_INCREMENTAL_MS: u128 = 300;
/// DESIGN.md 3 "Diff 渲染 | 10k 行文件 | < 100ms".
const BUDGET_DIFF_MS: u128 = 100;
/// DESIGN.md 3 "切换仓库 | Suspended → Active 快照首屏 | < 100ms".
const BUDGET_SWITCH_MS: u128 = 100;
/// DESIGN.md 3 "空闲内存 RSS | 打开仓库、无操作 | < 150MB", in bytes. The §3
/// row writes "150MB" without disambiguating MB/MiB; this threshold uses
/// 150 MiB, the looser reading, matching the binary units Windows Task
/// Manager reports `PrivateUsage` in. Windows caveat: `Child::kill()` kills
/// only the direct child, so a cancelled network operation's surviving
/// `git-remote-https.exe` grandchild is outside this row (see `bench_rss`).
const BUDGET_IDLE_RSS_BYTES: u64 = 150 * 1024 * 1024;
/// DESIGN.md 3 "挂起仓库成本 | 每个非活动仓库（无监听、无内存缓存） | ≤ 10MB",
/// in bytes. Binary MiB for the same unit reason as `BUDGET_IDLE_RSS_BYTES`.
const BUDGET_SUSPEND_BYTES_PER_REPO: u64 = 10 * 1024 * 1024;
/// DESIGN.md 3 "打开 Diff 后内存 | 10k 行文件双栏 | < 300MB", in bytes; binary
/// MiB for the same unit reason as `BUDGET_IDLE_RSS_BYTES`. What this gate
/// measures (`bench_diff_rss`) is the engine-side half: the private bytes of a
/// child process holding one 10k-line two-pane diff model — the `FileDiffDto`
/// pair `compute_pair_dto` produces for exactly the `diff` fixture — after the
/// diff computation. It is NOT the row's webview half: the two-pane React
/// render of that DTO lives in the Tauri webview process, and there is no
/// webview in CI, so the frontend's paint memory stays outside this number
/// (the scope `#` line printed with the row says so in the log itself). A pass
/// therefore prices the backend's contribution to the 300MB promise, and only
/// that; the manual smoke checklist covers the webview side.
const BUDGET_DIFF_RSS_BYTES: u64 = 300 * 1024 * 1024;
/// Threshold for the `cold-open` row (`bench_cold_open`): DESIGN.md 3 "冷启动
/// TTI | 10 万文件、50 万 commit 仓库 | < 300ms", the engine half. Unlike
/// `BUDGET_OPEN_MS` — the warm open-warm proxy priced at the same 300ms — this
/// row times a genuine cold pass: a fresh child process, the on-disk snapshot
/// cache deleted before every pass, on the row's own fixture (100k files over
/// a 500k-commit history, see `COLD_OPEN_COMMITS`). What stays outside the
/// timed region is declared in `bench_cold_open`'s scope line: the OS page
/// cache cannot be dropped in CI and the window paint is not in a headless
/// bench.
const BUDGET_COLD_OPEN_MS: u128 = 300;

/// Fixture size for `bench diff`: DESIGN.md 3 sizes the diff row at "10k 行
/// 文件", so the default fixture is a 10 000-line file. The core Myers guard
/// (`MAX_MYERS_LINES`) counts both sides together, so the default stays under
/// half of it and the measured path is the real Myers algorithm, not the
/// coarse fallback.
const DEFAULT_DIFF_LINES: usize = 10_000;
/// Scenario size for `bench suspend`: DESIGN.md 3 phrases the budget per
/// non-active repository, and DESIGN.md 4.7 caps the product at 10 repository
/// tabs, so the default set is 5 repos (half the tab cap, two stay "active").
const DEFAULT_SUSPEND_REPOS: usize = 5;
/// Fixture width for the multi-repo scenarios (`switch`, `suspend`, `rss`):
/// enough tracked files that per-repo resident metadata (status entries,
/// snapshot DTO, loose-object index) is measurable against the 10 MB per-repo
/// budget, while keeping fixture generation fast enough for CI.
const SMALL_REPO_FILES: usize = 200;
/// Handshake wait for the `rss` child before the parent gives up: the child
/// only opens one small repo and builds one snapshot — bounded, small work.
/// 30 s is deliberate generous headroom, not a measured figure and not a
/// budget (D37 ④ registers no measured numbers); hitting it means the child
/// hung, which is a bench failure, not a budget miss.
const RSS_CHILD_READY_TIMEOUT: Duration = Duration::from_secs(30);

/// Edit sites on the staged side of the `diff` fixture. With
/// `DIFF_GROUP_LINES` and `DIFF_WORKTREE_GROUPS` the fixture rewrites at most
/// (15 + 3) × 20 = 360 lines, keeping the Myers edit distance near 720 — far
/// below core's coarse-fallback threshold (`domain/diff::MAX_MYERS_EDIT_DISTANCE`
/// = 4 000) at any allowed fixture size, so the row always measures the exact
/// diff algorithm.
const DIFF_EDIT_GROUPS: usize = 15;
/// Lines rewritten per edit site: the shape of a typical function-level edit.
const DIFF_GROUP_LINES: usize = 20;
/// Start-to-start distance between edit sites: 12× the group size leaves
/// unchanged context between hunks, matching scattered edits rather than a
/// rewrite.
const DIFF_GROUP_SPACING: usize = DIFF_GROUP_LINES * 12;
/// Worktree-side edit sites, placed after the staged groups so the worktree
/// differs from the index just as the index differs from HEAD — the
/// "two-sided" change the measured pair has to carry.
const DIFF_WORKTREE_GROUPS: usize = 3;
/// Smallest fixture whose last worktree group is fully present: groups start
/// every `DIFF_GROUP_SPACING` lines, so without the final
/// `DIFF_GROUP_LINES` block the file would miss unstaged edits and the
/// two-sided shape (and the ≥ 18-block validity check) is gone.
const DIFF_MIN_LINES: usize =
    (DIFF_EDIT_GROUPS + DIFF_WORKTREE_GROUPS - 1) * DIFF_GROUP_SPACING + DIFF_GROUP_LINES;

/// History size of the `cold-open` fixture. Deliberate, not an accident of
/// reuse: the DESIGN.md 3 cold-TTI row names its scenario "10 万文件、50 万
/// commit 仓库", so the row's fixture carries exactly 500 000 commits even
/// though `bench log` defaults to 1 000 000 (that row's scenario names 100 万).
/// The fixture reuses `bench log`'s generator (`prepare_history`, the same
/// `git fast-import` linear history) and then lays `prepare_files`' 100k-file
/// working set on top: fast-import checked `main` out, `prepare_files`'
/// `init_repo` is a no-op re-init, and its seed commit lands on `main` — one
/// repo with both halves of the row's scenario. `BENCH_COMMITS` does not
/// override this: the commit count is part of the row's named scenario, not a
/// tuning knob, so it is a const here rather than an argument.
const COLD_OPEN_COMMITS: usize = 500_000;
/// Log-page fetch size for `bench_log` — exactly the page DESIGN.md 4.5
/// specifies ("提交时间线分页：每次 1000 条"), mirrored by core's ceiling
/// (`app::MAX_LOG_PAGE` = 1000) and the UI's per-query budget
/// (`ui/src/store/logStore.ts` `LOG_ROW_BUDGET` = 1000), so the row times the
/// fetch the product actually issues against the 1M-commit §3 fixture.
const PAGE_SIZE: usize = 1_000;
/// Fixture knobs for the status/incremental repositories: one in `DIRTY_EVERY`
/// tracked files is rewritten and one in `UNTRACKED_EVERY` gets a sibling
/// `.untracked` file (each 1/20 = 5%). DESIGN.md 3 fixes the row's file count
/// (100k) but never fixes the pending-change ratio, so these two are labelled
/// knobs, not budget figures: they shape *which* 100k-file working set the row
/// prices (a working repo with a small dirty set plus untracked noise, which
/// forces the status path through tracked+untracked work rather than a pure
/// clean-scan fast path). The 2s budget and the engine-vs-git count
/// cross-check hold at any ratio; changing these changes the row's meaning,
/// so they are named constants rather than inline numbers.
const DIRTY_EVERY: usize = 20;
const UNTRACKED_EVERY: usize = 20;
/// Fan-out of the status fixture: two directory levels of 64, so a path is
/// always `dNN/sNN/fNNNNNN.txt` — 19 fixed chars plus the root, whatever the
/// file count (the `{:06}` names address up to 1M files). The real constraint
/// being met is Windows' 260-byte MAX_PATH from a temp-dir root: the fixture
/// must survive on the OS the product ships on, so path length may not grow
/// with file count; 64 × 64 = 4 096 leaf directories also keep every leaf
/// listing small (≈ 25 files per leaf at the 100k default), so the row stays
/// a test of git/gix scanning rather than of pathological one-mega-directory
/// `readdir`. The 64 itself (two levels, powers of two for the index split)
/// is the fixture knob inside that constraint.
const DIR_FAN_OUT: usize = 64;
/// Epoch seconds stamped on the first fixture commit; each commit adds one
/// second (`git fast-import` requires nondecreasing author times and rejects
/// absurd far-future dates loosely, so a fixed past epoch is the safe shape).
/// The value is a fixture knob — the design basis is *determinism*: fixture
/// commit hashes (and therefore snapshot-cache keys and re-measurement
/// comparability) must be byte-identical across runs and machines, so no
/// wall-clock time may enter the history. Any epoch that keeps the whole
/// range positive is equivalent; 1 700 000 000 is 2023-11-14, and the
/// 1 000 000-commit default spans ≈ 11.6 days from it, comfortably inside
/// sane git-history territory.
const BENCH_SEED: i64 = 1_700_000_000;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("all");
    let mut failed = false;
    match command {
        "status" => {
            let files = files_arg(&args);
            let (ms, changes) = bench_status(files);
            println!("status {files} {ms} {changes}");
            failed |= ms > BUDGET_STATUS_MS;
        }
        "log" => {
            let commits = commits_arg(&args);
            let (ms, page) = bench_log(commits);
            println!("log {commits} {ms} {page}");
            failed |= ms > BUDGET_LOG_PAGE_MS;
        }
        "open" => {
            let files = files_arg(&args);
            let (ms, _) = bench_open(files);
            println!("open-warm {files} {ms}");
            failed |= ms > BUDGET_OPEN_MS;
        }
        "incremental" => {
            let files = files_arg(&args);
            let (ms, changes) = bench_incremental(files);
            println!("incremental {files} {ms} {changes}");
            failed |= ms > BUDGET_INCREMENTAL_MS;
        }
        "diff" => {
            let lines = diff_lines_arg(&args);
            let (ms, changes) = bench_diff(lines);
            println!("diff {lines} {ms} {changes}");
            failed |= ms > BUDGET_DIFF_MS;
        }
        "diff-rss" => {
            let lines = diff_lines_arg(&args);
            let bytes = bench_diff_rss(lines);
            println!("diff-rss {lines} {bytes}");
            failed |= bytes > BUDGET_DIFF_RSS_BYTES;
        }
        // Internal mode spawned by `diff-rss`: builds the diff model for the
        // fixture the parent prepared, then idles until stdin closes. The
        // parent samples it from outside.
        "diff-rss-child" => diff_rss_child_arg(&args),
        "cold-open" => {
            let files = files_arg(&args);
            let ms = bench_cold_open(files);
            println!("cold-open {files} {ms}");
            failed |= ms > BUDGET_COLD_OPEN_MS;
        }
        // Internal mode spawned per measured pass by `cold-open`: cache-miss
        // session open + skeleton first paint, then exit. The parent times it
        // from spawn to the `ready` line.
        "cold-open-child" => cold_open_child_arg(&args),
        "coverage" => bench_coverage(),
        "switch" => {
            let repos = repos_arg(&args, "BENCH_SWITCH_REPOS");
            let (ms, hits) = bench_switch(repos);
            println!("switch {repos} {ms} {hits}");
            failed |= ms > BUDGET_SWITCH_MS;
        }
        "rss" => {
            let bytes = bench_rss();
            println!("rss child {bytes}");
            failed |= bytes > BUDGET_IDLE_RSS_BYTES;
        }
        // Internal mode spawned by `rss`: opens one repo, paints one snapshot,
        // then idles until stdin closes. The parent measures it from outside.
        "rss-child" => rss_child_arg(&args),
        "suspend" => {
            let repos = repos_arg(&args, "BENCH_SUSPEND_REPOS");
            let (delta, per_repo) = suspend_bytes(repos);
            println!("suspend {repos} {delta} {per_repo}");
            failed |= per_repo > BUDGET_SUSPEND_BYTES_PER_REPO;
        }
        "all" => {
            let files = files_arg(&args);
            let commits = commits_arg(&args);
            let lines = diff_lines_arg(&args);
            let repos = repos_arg(&args, "BENCH_SWITCH_REPOS");
            let (status_ms, changes) = bench_status(files);
            println!("status {files} {status_ms} {changes}");
            let (log_ms, page) = bench_log(commits);
            println!("log {commits} {log_ms} {page}");
            let (open_ms, _) = bench_open(files);
            println!("open-warm {files} {open_ms}");
            let (incremental_ms, _) = bench_incremental(files);
            println!("incremental {files} {incremental_ms}");
            let (diff_ms, diff_changes) = bench_diff(lines);
            println!("diff {lines} {diff_ms} {diff_changes}");
            let (switch_ms, hits) = bench_switch(repos);
            println!("switch {repos} {switch_ms} {hits}");
            let (delta, per_repo) = suspend_bytes(repos);
            println!("suspend {repos} {delta} {per_repo}");
            // The four webview-side rows print here so every `all` run carries
            // the same coverage statement as `coverage` and the CI logs: rows
            // nothing gates must be visible in the log, never silently absent.
            report_webview_rows();
            // `rss`, `diff-rss` and `cold-open` are deliberately not part of
            // `all`: the first two spawn a child and exit non-zero on platforms
            // without a process-memory counter, which would make `all` unusable
            // there; `cold-open` builds its row's 500k-commit + 100k-file
            // fixture, dearer than every row above combined. None is therefore
            // ungated: `rss` runs in ci.yml's memory-budgets job, `diff-rss`
            // and `cold-open` in bench.yml's own steps.
            failed = status_ms > BUDGET_STATUS_MS
                || log_ms > BUDGET_LOG_PAGE_MS
                || open_ms > BUDGET_OPEN_MS
                || incremental_ms > BUDGET_INCREMENTAL_MS
                || diff_ms > BUDGET_DIFF_MS
                || switch_ms > BUDGET_SWITCH_MS
                || per_repo > BUDGET_SUSPEND_BYTES_PER_REPO;
        }
        other => {
            eprintln!("unknown bench command: {other}");
            std::process::exit(2);
        }
    }
    if failed {
        eprintln!("bench budget exceeded");
        std::process::exit(1);
    }
}

/// Repeats per timed scenario, every timing row reporting the best pass.
/// The count is derived, not chosen: DESIGN.md 3's budgets are steady-state
/// (the status/log rows are explicitly "热"), so the first pass — which pays
/// the one-off cold costs (OS page cache, gix lazy init) — must be excluded,
/// requiring ≥ 2 passes; two scored passes are the minimum from which a
/// single scheduler spike (CI CPU steal, an AV scan, a boost-state switch)
/// can hit one sample without dictating the reported row, since the best of
/// the remaining pass survives it. A fourth pass would not reject two
/// independent spikes (only a median would), it would only multiply fixture
/// time per gated row. Rationale lives here once; the six timing scenarios
/// all go through `best_of_repeats`, which also prints every pass as a `#`
/// timing declaration so the stricter statistics (median, worst) and the
/// sample count reach the reader alongside the best-pass row.
const BENCH_REPEATS: usize = 3;

/// Run `work` `BENCH_REPEATS` times, print a `# {tag} timing` declaration
/// with best/median/worst over all passes (`tag` is the scenario's row
/// token), and return the fastest pass — the value the budget check uses.
/// `work` receives the pass index, times its own measured region with the
/// returned `Duration` (fixture mutation between passes —
/// `bench_incremental`'s file write — stays outside that region), and writes
/// scenario results back through captured state.
fn best_of_repeats(tag: &str, mut work: impl FnMut(usize) -> Duration) -> Duration {
    let mut samples: Vec<Duration> = Vec::with_capacity(BENCH_REPEATS);
    for index in 0..BENCH_REPEATS {
        samples.push(work(index));
    }
    // `BENCH_REPEATS` is 3, so index 1 is the true median of the passes.
    samples.sort();
    println!(
        "# {tag} timing: best {}ms median {}ms worst {}ms ({} passes)",
        samples[0].as_millis(),
        samples[BENCH_REPEATS / 2].as_millis(),
        samples[BENCH_REPEATS - 1].as_millis(),
        BENCH_REPEATS,
    );
    samples[0]
}

fn files_arg(args: &[String]) -> usize {
    args.get(1)
        .and_then(|value| value.parse().ok())
        .or_else(|| {
            std::env::var("BENCH_FILES")
                .ok()
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(100_000)
}

fn commits_arg(args: &[String]) -> usize {
    args.get(1)
        .and_then(|value| value.parse().ok())
        .or_else(|| {
            std::env::var("BENCH_COMMITS")
                .ok()
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(1_000_000)
}

fn diff_lines_arg(args: &[String]) -> usize {
    args.get(1)
        .and_then(|value| value.parse().ok())
        .or_else(|| {
            std::env::var("BENCH_DIFF_LINES")
                .ok()
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(DEFAULT_DIFF_LINES)
}

/// Repository count for the multi-repo scenarios, positional first, then the
/// scenario-specific environment variable, then `DEFAULT_SUSPEND_REPOS`.
/// Zero repositories is not a scenario: the per-repo divisions downstream
/// require at least one.
fn repos_arg(args: &[String], env_name: &str) -> usize {
    let repos = args
        .get(1)
        .and_then(|value| value.parse().ok())
        .or_else(|| {
            std::env::var(env_name)
                .ok()
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(DEFAULT_SUSPEND_REPOS);
    if repos == 0 {
        eprintln!("bench: repository count must be at least 1");
        std::process::exit(2);
    }
    repos
}

fn engine() -> String {
    std::env::var("BENCH_ENGINE").unwrap_or_else(|_| "gix".into())
}

fn run_git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap_or_else(|error| panic!("failed to run git {args:?}: {error}"));
    assert!(status.success(), "git {args:?} failed");
}

fn init_repo(root: &Path) {
    run_git(root, &["init", "--quiet"]);
    run_git(root, &["config", "user.name", "Bench"]);
    run_git(root, &["config", "user.email", "bench@example.com"]);
    run_git(root, &["config", "core.autocrlf", "false"]);
    // Bench fixtures are disposable; auto-gc would repack 100k loose objects and
    // deadlock the concurrent open/status measurement.
    run_git(root, &["config", "gc.auto", "0"]);
}

/// Work directory for a scenario tag. Returns the root plus whether the caller
/// owns it (may delete it). `BENCH_DIR` names a user directory and the harness
/// must never destroy user data: an existing directory is reused as-is and
/// reported not-owned; a missing one is prepared by `prepare` and — because
/// the user chose that path — also kept, so the next run reuses it (this is
/// what makes repeat measurement cheap and deterministic; deleting a
/// user-pointed directory at exit would be data loss). Without `BENCH_DIR` the
/// root is a per-pid temp directory the harness created, owns and removes.
fn workdir(tag: &str, prepare: impl FnOnce(&Path)) -> (PathBuf, bool) {
    if let Ok(path) = std::env::var("BENCH_DIR") {
        let path = PathBuf::from(path);
        if path.is_dir() {
            return (path, false);
        }
        prepare(&path);
        // Supplied by the user: prepared now, kept afterwards — never delete a
        // path the user pointed the harness at (see the doc above).
        return (path, false);
    }
    let path = std::env::temp_dir().join(format!("ai-git-bench-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    prepare(&path);
    (path, true)
}

fn bench_status(files: usize) -> (u128, usize) {
    let (root, owned) = workdir("status", |root| prepare_files(root, files));
    // Best pass over `BENCH_REPEATS` — the first pass warms the OS page cache
    // and gix caches (see the constant for the full derivation).
    let mut count = 0usize;
    let best = best_of_repeats("status", |_| {
        let start = Instant::now();
        if engine() == "cli" {
            let repo = CliGit::new(&root);
            count = repo.status().expect("status cli").len();
        } else {
            let repo = GixRepo::open(&root).expect("open gix");
            count = repo.status().expect("status gix").len();
        }
        start.elapsed()
    })
    .as_millis();
    println!("# {} changes {count}", engine());
    // Cross-check the engine count against git's own porcelain output; a
    // mismatch means the adapter is lying about status, not a perf issue.
    let expected = changes_count(&root);
    if count != expected {
        eprintln!("bench: engine counted {count}, git counted {expected}");
        std::process::exit(1);
    }
    if owned {
        let _ = std::fs::remove_dir_all(&root);
    }
    (best, count)
}

fn changes_count(root: &Path) -> usize {
    let output = Command::new("git")
        .args(["status", "--porcelain=v2", "-z"])
        .current_dir(root)
        .output()
        .expect("git status");
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .count()
}

fn prepare_files(root: &Path, files: usize) {
    std::fs::create_dir_all(root).unwrap();
    init_repo(root);
    let mut content = String::new();
    for index in 0..files {
        let dir = root
            .join(format!("d{:02}", index % DIR_FAN_OUT))
            .join(format!("s{:02}", (index / DIR_FAN_OUT) % DIR_FAN_OUT));
        if index < DIR_FAN_OUT * DIR_FAN_OUT || index == 0 {
            std::fs::create_dir_all(&dir).unwrap();
        }
        let path = dir.join(format!("f{index:06}.txt"));
        content.clear();
        content.push_str(&format!("seed {index}\n"));
        std::fs::write(&path, &content).unwrap();
    }
    run_git(root, &["add", "-A"]);
    run_git(root, &["commit", "--quiet", "-m", "seed"]);
    // Dirty and untracked subsets. Change the byte length so git/gix cannot
    // mistake the edit for a racy stat-only match (same size + same mtime).
    for index in (0..files).step_by(DIRTY_EVERY) {
        let path = file_path(root, index);
        let _ = std::fs::write(&path, format!("dirty {index} changed\n"));
    }
    for index in (1..files).step_by(UNTRACKED_EVERY) {
        let path = file_path(root, index);
        let untracked = path.with_extension("untracked");
        let _ = std::fs::write(untracked, "untracked\n");
    }
}

fn file_path(root: &Path, index: usize) -> PathBuf {
    root.join(format!("d{:02}", index % DIR_FAN_OUT))
        .join(format!("s{:02}", (index / DIR_FAN_OUT) % DIR_FAN_OUT))
        .join(format!("f{index:06}.txt"))
}

fn bench_log(commits: usize) -> (u128, usize) {
    let (root, owned) = workdir("log", |root| prepare_history(root, commits));
    let mut page = 0usize;
    let best = best_of_repeats("log", |_| {
        let start = Instant::now();
        if engine() == "cli" {
            let repo = CliGit::new(&root);
            let head = repo.head().expect("head").expect("head present");
            page = repo.log(Some(head.id), PAGE_SIZE).expect("log").len();
        } else {
            let repo = GixRepo::open(&root).expect("open gix");
            let head = repo.head().expect("head").expect("head present");
            page = repo.log(Some(head.id), PAGE_SIZE).expect("log").len();
        }
        start.elapsed()
    })
    .as_millis();
    println!("# {} page {page}", engine());
    if owned {
        let _ = std::fs::remove_dir_all(&root);
    }
    (best, page)
}

/// One-file change after a warm snapshot: watcher-triggered refresh budget
/// (DESIGN.md 3 "incremental status < 300ms").
fn bench_incremental(files: usize) -> (u128, usize) {
    use git_core::domain::ids::RepoPath;
    let (root, owned) = workdir("status", |root| prepare_files(root, files));
    // Warm caches once with a full status before measuring the scoped path.
    {
        let repo = GixRepo::open(&root).expect("open gix");
        let _ = repo.status().expect("warm status");
    }
    let target = file_path(&root, 0);
    let relative = RepoPath::new(format!("d00/s00/f{:06}.txt", 0)).expect("path");
    let mut changes = 0usize;
    let best = best_of_repeats("incremental", |iteration| {
        // The fixture mutation is outside the timed region; `iteration` keeps
        // every pass's content distinct so no pass can ride a stale stat cache.
        std::fs::write(
            &target,
            format!(
                "incremental change {iteration}
"
            ),
        )
        .unwrap();
        let start = Instant::now();
        let repo = GixRepo::open(&root).expect("open gix");
        changes = repo
            .status_scoped(std::slice::from_ref(&relative))
            .expect("scoped")
            .len();
        start.elapsed()
    })
    .as_millis();
    if owned {
        let _ = std::fs::remove_dir_all(&root);
    }
    (best, changes)
}

/// Prints the `open-warm` proxy row. What it times: `GixRepo::open` plus a
/// HEAD resolution on the `files`-file fixture, best of `BENCH_REPEATS` passes
/// — the first pass pays gix's cold costs and is excluded by construction, and
/// the fixture was just written by this very process, so its pages are in the
/// OS page cache on every pass. It is NOT the DESIGN.md 3 cold-start TTI row
/// ("冷启动 TTI | 10 万文件 / 50 万 commit 仓库 | < 300ms"): there is no process
/// start or window-first-paint in the timed region and the fixture has one
/// commit and no 500k-commit history. (A cold-TTI measurement is also not
/// CI-repeatable: shared runners cannot drop their page cache between steps.)
/// The row therefore says what warm engine-open latency is; it never claims
/// the cold TTI budget holds. D37 ①: the scope declaration goes next to the
/// number so the CI log carries it with the measurement.
fn bench_open(files: usize) -> (u128, ()) {
    println!(
        "# open-warm scope: warm gix open + HEAD on a 1-commit fixture; no process start, \
         no 500k-commit history, warm page cache — not the DESIGN.md 3 cold-start TTI"
    );
    let (root, owned) = workdir("open", |root| prepare_files(root, files));
    let best = best_of_repeats("open-warm", |_| {
        let start = Instant::now();
        let repo = GixRepo::open(&root).expect("open gix");
        let _ = repo.head().expect("head");
        start.elapsed()
    });
    if owned {
        let _ = std::fs::remove_dir_all(&root);
    }
    (best.as_millis(), ())
}

/// Own temporary root for the multi-repo and memory scenarios. Unlike
/// `workdir`, every tag gets its own directory under the OS temp dir: the
/// switch/suspend/rss fixtures mix several repos and a snapshot cache inside
/// one root, a layout `BENCH_DIR` reuse is not meant to describe. The caller
/// removes the root when done.
fn temp_root(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("ai-git-bench-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("create bench temp root");
    path
}

/// Small fixture repo for the memory and cache scenarios: `SMALL_REPO_FILES`
/// tracked, committed files, then a few dirtied (byte-length changed, so gix
/// cannot mistake the edit for a racy stat-only match) so the snapshot's
/// change list and the merged status pass have real work to do.
fn prepare_small_repo(root: &Path) {
    std::fs::create_dir_all(root).expect("create small repo dir");
    init_repo(root);
    for index in 0..SMALL_REPO_FILES {
        let path = root.join(format!("f{index:04}.txt"));
        std::fs::write(&path, format!("seed {index}\n")).expect("write small repo file");
    }
    run_git(root, &["add", "-A"]);
    run_git(root, &["commit", "--quiet", "-m", "seed"]);
    for index in (0..SMALL_REPO_FILES).step_by(DIRTY_EVERY) {
        let path = root.join(format!("f{index:04}.txt"));
        std::fs::write(&path, format!("dirty {index} changed\n")).expect("dirty small repo file");
    }
}

/// Production-shaped session wiring, mirroring src-tauri/src/main.rs (the
/// gix read lane with the git-CLI fallback, git2 write lane, CLI sync lane,
/// filesystem module detector). `initially_trusted` is true because bench
/// fixtures are unsigned local repositories; the trust gate itself is not
/// what DESIGN.md 3's timing rows measure.
fn open_session(root: &Path, cache: Option<SnapshotCache>) -> RepoSession {
    open_session_with_cache(root, cache).0
}

/// HEAD of a small fixture repo, as the hex string the snapshot cache keys on.
fn head_hex(root: &Path) -> String {
    let repo = GixRepo::open(root).expect("open gix for head");
    repo.head()
        .expect("head query")
        .expect("fixture has a HEAD")
        .id
        .to_hex()
}

/// Shared argument guard for the two diff rows (`diff`, `diff-rss`). Below the
/// minimum the fixture has no complete unstaged group (see `DIFF_MIN_LINES`);
/// above it core's Myers guard (`MAX_MYERS_LINES` counts both sides of the
/// pair together, so the file gets half) switches to the coarse fallback and
/// the row stops measuring the budgeted algorithm.
fn require_diff_lines(command: &str, lines: usize) {
    if !(DIFF_MIN_LINES..=MAX_MYERS_LINES / 2).contains(&lines) {
        eprintln!(
            "bench {command}: lines must be in {DIFF_MIN_LINES}..={max}, got {lines}",
            max = MAX_MYERS_LINES / 2
        );
        std::process::exit(2);
    }
}

/// Enforces the DESIGN.md 3 row "Diff 渲染 | 10k 行文件 | < 100ms". The row
/// names the budgeted quantity as the render latency of a 10k-line file; the
/// backend half the app controls is the diff computation on exactly such a
/// file: `GixRepo::diff_content` (HEAD blob vs worktree file, with the staged
/// rewrite in between) plus `compute_pair_dto` — the exact pair of calls the
/// diff viewer's request path runs before the frontend receives a
/// `FileDiffDto`. What remains unmeasured here: the React diff viewer's own
/// render of that DTO.
///
/// Returns the best pass over `BENCH_REPEATS` and the DTO's change count.
fn bench_diff(lines: usize) -> (u128, u32) {
    require_diff_lines("diff", lines);
    // D37: the entry must not claim to measure "render". The declaration
    // belongs in the output next to the timing, not only in this comment.
    println!("# diff compute proxy: gix read + Myers DTO compute; webview paint not measured");
    let root = temp_root("diff");
    prepare_diff_fixture(&root, lines);

    let path = RepoPath::new(DIFF_FIXTURE_FILE).expect("repo path");
    let mut changes = 0u32;
    let mut passes: Vec<(Duration, Duration, Duration)> = Vec::with_capacity(BENCH_REPEATS);
    let best = best_of_repeats("diff", |_| {
        let start = Instant::now();
        let opened_at = Instant::now();
        let repo = GixRepo::open(&root).expect("open gix");
        let open = opened_at.elapsed();
        let read_at = Instant::now();
        let pair = repo
            .diff_content(&path, None, None)
            .expect("diff content pair");
        let read = read_at.elapsed();
        let computed_at = Instant::now();
        let dto = compute_pair_dto(&pair, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT)
            .expect("compute pair dto");
        let compute = computed_at.elapsed();
        let elapsed = start.elapsed();
        if dto.status != DiffStatusDto::Text {
            // Anything but Text means the fixture tripped a size/binary guard
            // and the timing measured a classification, not a diff.
            eprintln!("bench diff: fixture classified as {:?}", dto.status);
            std::process::exit(1);
        }
        changes = dto.change_count;
        passes.push((open, read, compute));
        elapsed
    });
    print_diff_split(&passes);
    // `change_count` counts contiguous change blocks, not changed lines
    // (domain/diff.rs `change_blocks`). The fixture lays out exactly
    // DIFF_EDIT_GROUPS + DIFF_WORKTREE_GROUPS edit runs, each separated by
    // far more unchanged lines than the block counter could merge across, so
    // anything below that total means the fixture lost edits and the timing
    // measured a smaller diff than the scenario promises.
    if changes < (DIFF_EDIT_GROUPS + DIFF_WORKTREE_GROUPS) as u32 {
        eprintln!(
            "bench diff: fixture produced {changes} change blocks, expected at least {}",
            DIFF_EDIT_GROUPS + DIFF_WORKTREE_GROUPS
        );
        std::process::exit(1);
    }
    let _ = std::fs::remove_dir_all(&root);
    (best.as_millis(), changes)
}

/// Print the read/compute split of the `diff` row's passes.
///
/// The row's budget is the *sum*, so nothing in CI gates on these parts; they
/// exist because the DESIGN.md 4.12.7 "Diff 缓存 | 内存 | LRU" row is only
/// worth its memory for the part a cache can actually skip. A cache answers
/// from the DTO, so it skips `compute_pair_dto` — and it skips `diff_content`
/// only if the key can be built without touching the bytes, which is a separate
/// question from how long each stage takes. Attributing the total to one number
/// cannot answer either, and a 64MB budget spent to skip the smaller stage is a
/// design error the total hides.
///
/// `open` is reported apart from both: the app holds its repo handles open, so
/// the request path a user waits on is read + compute, not open + read + compute.
fn print_diff_split(passes: &[(Duration, Duration, Duration)]) {
    let mut parts: [Vec<Duration>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for pass in passes {
        parts[0].push(pass.0);
        parts[1].push(pass.1);
        parts[2].push(pass.2);
    }
    let names = ["open", "read", "compute"];
    for (index, name) in names.iter().enumerate() {
        let part = &mut parts[index];
        part.sort();
        println!(
            "# diff {name}: best {}ms median {}ms worst {}ms ({} passes)",
            part[0].as_millis(),
            part[part.len() / 2].as_millis(),
            part[part.len() - 1].as_millis(),
            part.len(),
        );
    }
}

/// The `diff` fixture's file name inside its root, shared by the `diff` row
/// and the `diff-rss` child (both call `prepare_diff_fixture`).
const DIFF_FIXTURE_FILE: &str = "file.txt";

/// Build the `diff` scenario's fixture in `root`: a `lines`-line file
/// committed as the seed, `DIFF_EDIT_GROUPS` scattered 20-line rewrites staged
/// on top, and `DIFF_WORKTREE_GROUPS` more edits in the worktree only — the
/// two-sided working tree both `diff` and `diff-rss` measure against. Owned by
/// the caller: `bench_diff` removes the root itself, the `diff-rss` parent
/// removes it after the child exits.
fn prepare_diff_fixture(root: &Path, lines: usize) {
    let file = root.join(DIFF_FIXTURE_FILE);
    std::fs::write(&file, diff_fixture(lines, 0)).expect("write diff fixture");
    init_repo(root);
    run_git(root, &["add", "-A"]);
    run_git(root, &["commit", "--quiet", "-m", "seed"]);
    // Staged side: scattered 20-line rewrites on top of the seed commit.
    std::fs::write(&file, diff_fixture(lines, 1)).expect("write staged edits");
    run_git(root, &["add", DIFF_FIXTURE_FILE]);
    // Worktree side: further edits on top of the index, so the measured pair
    // carries both staged and unstaged hunks like a real editing session.
    std::fs::write(&file, diff_fixture(lines, 2)).expect("write worktree edits");
}

/// Deterministic fixture for `bench_diff`: a `lines`-line file (both sides of
/// the measured pair carry `lines` lines — the §3 row budgets "10k 行文件",
/// and core's `MAX_MYERS_LINES` counts both sides together, so `lines` stays
/// under half of it), roughly 27 bytes per line — 270 KB per side at the
/// 10 000-line default, 405 KB at the 15 000-line maximum, far below core's
/// 1 MiB per-side oversized guard (`domain/diff::LARGE_FILE_BYTES`). Pass 0 is
/// the committed seed, pass 1 rewrites `DIFF_EDIT_GROUPS` scattered groups
/// (staged), pass 2 keeps the staged rewrites and adds
/// `DIFF_WORKTREE_GROUPS` more groups after them (worktree only).
fn diff_fixture(lines: usize, pass: u8) -> String {
    let total = lines;
    let mut text = String::with_capacity(total * 27);
    for index in 0..total {
        let position = index % DIFF_GROUP_SPACING;
        let group = index / DIFF_GROUP_SPACING;
        let staged = position < DIFF_GROUP_LINES && group < DIFF_EDIT_GROUPS;
        let unstaged = position < DIFF_GROUP_LINES
            && (DIFF_EDIT_GROUPS..DIFF_EDIT_GROUPS + DIFF_WORKTREE_GROUPS).contains(&group);
        let tag = match pass {
            0 => "seed",
            2 if unstaged => "unstaged",
            _ if staged => "staged",
            _ => "seed",
        };
        text.push_str(&format!("line {index} {tag} filler text\n"));
    }
    text
}

/// Enforces the DESIGN.md 3 row "切换仓库 | Suspended → Active 快照首屏 | <
/// 100ms". The row budgets the first paint when a suspended repository becomes
/// active again; the router's Suspended state itself does not exist yet
/// (router.rs defers the session LRU to M4), so the bench measures the
/// cache-first open the M4 implementation will use: `RepoSession::open_with_cache`
/// against a snapshot seeded by an earlier pass — engine open + HEAD check +
/// snapshot load, the exact synchronous half of the first paint. What remains
/// unmeasured here: the frontend repaint from the loaded snapshot, and the
/// watcher re-arm the router will add around it.
///
/// Returns the best pass over `BENCH_REPEATS` and the number of repos that hit
/// the cache; a miss would make the timing meaningless (measured as a failure).
fn bench_switch(repos: usize) -> (u128, usize) {
    let root = temp_root("switch");
    let cache = SnapshotCache::new(root.join("snapshots"));
    let mut roots = Vec::new();
    for index in 0..repos {
        let repo = root.join(format!("repo_{index}"));
        prepare_small_repo(&repo);
        // Seed the snapshot exactly the way the app produces first-paint
        // cache entries: production-shaped session, one full snapshot pass.
        let mut session = open_session(&repo, Some(cache.clone()));
        session.snapshot().expect("seed snapshot");
        let head = head_hex(&repo);
        if cache.load(&display_path(&repo), Some(&head)).is_none() {
            // `SnapshotCache::save` swallows fs errors; verify the entry is
            // really on disk before measuring reads against it.
            eprintln!("bench switch: snapshot for {repo:?} did not persist");
            std::process::exit(1);
        }
        roots.push(repo);
    }
    let mut hits = 0usize;
    let best = best_of_repeats("switch", |_| {
        let start = Instant::now();
        hits = 0;
        for repo in &roots {
            let (_, snapshot) = open_session_with_cache(repo, Some(cache.clone()));
            if snapshot.is_some() {
                hits += 1;
            }
        }
        start.elapsed()
    });
    if hits != roots.len() {
        let total = roots.len();
        eprintln!(
            "bench switch: only {hits}/{total} snapshots loaded; not measuring a cache-first path"
        );
        std::process::exit(1);
    }
    let _ = std::fs::remove_dir_all(&root);
    // Per-repo average over the best pass: the budget prices one repository's
    // switch, and one pass across `repos` repos is too noisy to gate on.
    (best.as_millis() / repos as u128, hits)
}

/// `open_session` plus the cached-snapshot half of `open_with_cache`'s return
/// value — the `switch` scenario measures that snapshot load directly.
#[allow(clippy::type_complexity)]
fn open_session_with_cache(
    root: &Path,
    cache: Option<SnapshotCache>,
) -> (RepoSession, Option<Snapshot>) {
    let id = RepoId::new(display_path(root));
    let read = Box::new(GixRepo::open(root).expect("open gix read lane"));
    let fallback: Option<Box<dyn GitRead>> = Some(Box::new(CliGit::new(root)));
    let write: Box<dyn GitWrite> = Box::new(Git2Repo::open(root).expect("open git2 write lane"));
    let sync: Box<dyn GitSync> = Box::new(CliSync::new(root));
    let detector: Box<dyn ModuleRootDetector> = Box::new(FsModuleDetector::new());
    RepoSession::open_with_cache(
        id,
        root.to_path_buf(),
        read,
        fallback,
        write,
        sync,
        detector,
        cache,
        true,
        std::sync::Arc::new(std::sync::Mutex::new(0)),
    )
    .expect("open session with cache")
}

/// Settle wait before sampling the `rss` child: the child reports `ready`
/// after its first paint, but the allocator returns first-paint scratch pages
/// slightly later. 200 ms is a generous, non-measured settle margin (D37 ④
/// registers no measured numbers, so no "typical timing" is claimed here); it
/// biases the sample late, never toward a fake pass.
const RSS_CHILD_SETTLE: Duration = Duration::from_millis(200);

/// Enforces the DESIGN.md 3 row "空闲内存 RSS | 打开仓库、无操作 | < 150MB".
/// The row budgets the idle memory of a running app with one repository open.
/// This bench measures its own spawned child (`rss-child`): the child wires
/// the production adapter stack, opens one small repo, paints one snapshot,
/// then idles — the child's private memory (the D37 counter: Windows
/// `PrivateUsage`, Linux resident pages) is the *backend half* of the row. The
/// Tauri shell plus the WebView2 frontend (the process tree's other half) is
/// not part of this process and remains unmeasured here; on Windows the app
/// tree adds the webview/renderer processes Task Manager shows separately.
/// Windows kill-semantics caveat: cancelling a git child with `Child::kill()`
/// (core/src/adapters/cli.rs) kills only that child — a `git-remote-https.exe`
/// grandchild survives and charges memory outside any process this row
/// samples — so a cancelled-network-operation state is always understated by
/// this counter, never overstated.
///
/// Where the OS exposes no process-memory counter this prints
/// `rss unsupported 0`, exits 1, and never fakes a pass. Returns the child's
/// private memory in bytes.
fn bench_rss() -> u64 {
    if process_memory::self_private_usage().is_none() {
        println!("rss unsupported 0");
        eprintln!("bench rss: no OS process-memory counter on this platform; budget unmeasurable");
        std::process::exit(1);
    }
    // D37 ①/④: the scope declaration goes next to the number, not only into
    // the doc comment, so the CI log carries it with the measurement.
    println!(
        "# rss scope: bench child's private bytes only; the Tauri/WebView processes and \
         Windows grandchildren surviving Child::kill() are excluded"
    );
    let root = temp_root("rss");
    prepare_small_repo(&root);
    // Seed a snapshot so the child's first paint loads from cache the way an
    // app reopen does, then let the child hold the post-paint steady state.
    let cache = SnapshotCache::new(root.join("snapshots"));
    {
        let mut session = open_session(&root, Some(cache));
        session.snapshot().expect("seed rss snapshot");
    }
    let exe = std::env::current_exe().expect("own exe path");
    let mut child = Command::new(exe)
        .arg("rss-child")
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn rss child");
    // The child prints one "ready" line after its first paint. Reading stdout
    // on a helper thread rules out a full-pipe deadlock while the parent
    // waits, and flipping the shared flag publishes "paint done" to the parent.
    let stdout = child.stdout.take().expect("child stdout");
    RSS_CHILD_READY.store(false, Ordering::SeqCst);
    RSS_CHILD_KILLED.store(false, Ordering::SeqCst);
    thread::spawn(|| {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        // `Ok(0)` is EOF: the child died before printing anything, and its
        // exit status is checked after the wait below. Any byte means the
        // handshake line arrived — re-parsing its text would be theater,
        // since the flag plus the exit protocol is the whole contract.
        if reader.read_line(&mut line).unwrap_or(0) > 0 {
            RSS_CHILD_READY.store(true, Ordering::SeqCst);
        }
    });
    let pid = child.id();
    let deadline = Instant::now() + RSS_CHILD_READY_TIMEOUT;
    while !RSS_CHILD_READY.load(Ordering::SeqCst) {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!("bench rss: child did not become ready within {RSS_CHILD_READY_TIMEOUT:?}");
            std::process::exit(1);
        }
        // Handshake poll cadence — a liveness knob, not a measurement input:
        // 5 ms is 40× below the 200 ms settle wait and 6 000× below the 30 s
        // timeout it must stay under, so the poll adds no observable delay to
        // any sampled quantity (the settle dominates the ready→sample path).
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(RSS_CHILD_SETTLE);
    let Some(bytes) = process_memory::child_private_usage(pid) else {
        let _ = child.kill();
        let _ = child.wait();
        eprintln!("bench rss: child counter vanished mid-measurement");
        std::process::exit(1);
    };
    // Closing stdin is the child's idle-exit signal; a child that ignores it
    // gets killed, and a non-zero exit surfaces as a failed bench.
    let mut stdin = child.stdin.take().expect("child stdin");
    if stdin.write_all(b"quit\n").is_err() {
        RSS_CHILD_KILLED.store(true, Ordering::SeqCst);
        let _ = child.kill();
    }
    drop(stdin);
    let status = child.wait().expect("wait rss child");
    let _ = std::fs::remove_dir_all(&root);
    if RSS_CHILD_KILLED.load(Ordering::SeqCst) || !status.success() {
        eprintln!("bench rss: child exited abnormally: {status:?}");
        std::process::exit(1);
    }
    bytes
}

/// Handshake and stop flags for the process-spawning scenarios' children
/// (`rss`, `diff-rss`, `cold-open` — see `bench_rss`, `bench_diff_rss`,
/// `bench_cold_open`; the handshake code paths never overlap because each
/// parent awaits its own child before any other spawns).
static RSS_CHILD_READY: AtomicBool = AtomicBool::new(false);
static RSS_CHILD_KILLED: AtomicBool = AtomicBool::new(false);
static RSS_CHILD_STOP: AtomicBool = AtomicBool::new(false);

/// Argument wrapper for the internal `rss-child` mode.
fn rss_child_arg(args: &[String]) {
    let Some(root) = args.get(1) else {
        eprintln!("usage: bench rss-child <repo-root>");
        std::process::exit(2);
    };
    rss_child(Path::new(root));
}

/// The idle subject measured by `bench_rss`: production-shaped session on one
/// already-seeded repo, one snapshot (the first paint), then a hold loop —
/// "打开仓库、无操作" in bench form. The engine handle and the painted
/// snapshot stay referenced on the main thread so the optimizer cannot elide
/// the state the budget is about. Idle loop watches stdin: EOF or a line means
/// the parent is done and the process should exit for the wait status.
fn rss_child(root: &Path) {
    let cache = SnapshotCache::new(root.join("snapshots"));
    let mut session = open_session(root, Some(cache));
    let snapshot = session.snapshot().expect("child first paint");
    // Hold the painted snapshot (and through the session the whole adapter
    // stack) for the lifetime of the idle loop.
    let held: Snapshot = snapshot;
    RSS_CHILD_STOP.store(false, Ordering::SeqCst);
    thread::spawn(|| {
        let mut stdin = std::io::stdin();
        let mut sink = [0u8; 64];
        // One read covers every shutdown signal the parent sends: a written
        // line, the EOF of a closed pipe, or a read error — each one means
        // "measurement done, exit". A dead parent closes its pipe handles,
        // so even a crashed parent unblocks the child.
        let _ = stdin.read(&mut sink);
        RSS_CHILD_STOP.store(true, Ordering::SeqCst);
    });
    println!("ready");
    let _ = std::io::stdout().flush();
    while !RSS_CHILD_STOP.load(Ordering::SeqCst) {
        // Idle-loop park interval — a liveness knob, not a measurement input:
        // the child holds no timer or buffer that a 25 ms round could fill, so
        // the wakeups keep the process "running, no operation" without adding
        // allocator or cache work the counter would charge; any interval in
        // tens of ms measures the same steady state.
        thread::sleep(Duration::from_millis(25));
    }
    // Keep the held snapshot referenced until after the loop exits.
    let _ = &held;
}

/// Enforces the DESIGN.md 3 row "打开 Diff 后内存 | 10k 行文件双栏 | < 300MB".
/// This bench measures its own spawned child (`diff-rss-child`), copying
/// `bench_rss`' handshake pattern and platform-dispatched counter: the child
/// wires the production adapter stack, computes the two-sided diff DTO for
/// exactly the `diff` fixture's `lines`-line file, holds the model, then
/// idles — the child's private bytes (Windows `PrivateUsage`, Linux resident
/// pages) are the *engine-side half* of the row: one 10k-line two-pane diff
/// model living inside a process next to its open session. The webview half —
/// the two-pane React render of that DTO — is NOT measured and cannot be:
/// there is no webview in CI (and none in this bench), which the scope `#`
/// line states next to the number. The child opens its session *before* the
/// diff and holds both, so the baseline the increment rides on is the same
/// steady state the `rss` row budgets; this row prices the whole held process
/// against the row's 300MB, exactly as that row prices the whole held process
/// against 150MB.
///
/// Where the OS exposes no process-memory counter this prints
/// `diff-rss unsupported 0`, exits 1, and never fakes a pass. Returns the
/// child's private memory in bytes.
fn bench_diff_rss(lines: usize) -> u64 {
    require_diff_lines("diff-rss", lines);
    if process_memory::self_private_usage().is_none() {
        println!("diff-rss unsupported 0");
        eprintln!(
            "bench diff-rss: no OS process-memory counter on this platform; budget unmeasurable"
        );
        std::process::exit(1);
    }
    // D37 ①/④: the scope declaration goes next to the number, not only into
    // the doc comment, so the CI log carries it with the measurement.
    println!(
        "# diff-rss scope: engine-side diff model only (child holds session + FileDiffDto); \
         the webview's two-pane render is not present in CI and is not measured"
    );
    let root = temp_root("diff-rss");
    prepare_diff_fixture(&root, lines);
    let exe = std::env::current_exe().expect("own exe path");
    let mut child = Command::new(exe)
        .arg("diff-rss-child")
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn diff-rss child");
    // Same handshake as `bench_rss`: one "ready" line from the child, read on
    // a helper thread so a full pipe can never deadlock the parent's wait.
    let stdout = child.stdout.take().expect("child stdout");
    RSS_CHILD_READY.store(false, Ordering::SeqCst);
    RSS_CHILD_KILLED.store(false, Ordering::SeqCst);
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) > 0 {
            RSS_CHILD_READY.store(true, Ordering::SeqCst);
        }
    });
    let pid = child.id();
    let deadline = Instant::now() + RSS_CHILD_READY_TIMEOUT;
    while !RSS_CHILD_READY.load(Ordering::SeqCst) {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!(
                "bench diff-rss: child did not become ready within {RSS_CHILD_READY_TIMEOUT:?}"
            );
            std::process::exit(1);
        }
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(RSS_CHILD_SETTLE);
    let Some(bytes) = process_memory::child_private_usage(pid) else {
        let _ = child.kill();
        let _ = child.wait();
        eprintln!("bench diff-rss: child counter vanished mid-measurement");
        std::process::exit(1);
    };
    let mut stdin = child.stdin.take().expect("child stdin");
    if stdin.write_all(b"quit\n").is_err() {
        RSS_CHILD_KILLED.store(true, Ordering::SeqCst);
        let _ = child.kill();
    }
    drop(stdin);
    let status = child.wait().expect("wait diff-rss child");
    let _ = std::fs::remove_dir_all(&root);
    if RSS_CHILD_KILLED.load(Ordering::SeqCst) || !status.success() {
        eprintln!("bench diff-rss: child exited abnormally: {status:?}");
        std::process::exit(1);
    }
    bytes
}

/// Argument wrapper for the internal `diff-rss-child` mode.
fn diff_rss_child_arg(args: &[String]) {
    let Some(root) = args.get(1) else {
        eprintln!("usage: bench diff-rss-child <repo-root>");
        std::process::exit(2);
    };
    diff_rss_child(Path::new(root));
}

/// The held-diff subject measured by `bench_diff_rss`: production-shaped
/// session on the already-prepared diff fixture, one two-sided diff compute
/// (the exact `diff_content` + `compute_pair_dto` pair the viewer's request
/// path runs), then the same stdin-driven idle loop `rss_child` uses. The
/// computed DTO stays referenced on the main thread for the loop's whole
/// lifetime so the sample captures the process *with* the diff model alive —
/// "打开 Diff 后" in bench form.
fn diff_rss_child(root: &Path) {
    let session = open_session(root, None);
    let path = RepoPath::new(DIFF_FIXTURE_FILE).expect("repo path");
    let repo = GixRepo::open(root).expect("child open gix");
    let pair = repo
        .diff_content(&path, None, None)
        .expect("child diff content pair");
    let dto = compute_pair_dto(&pair, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT)
        .expect("child compute pair dto");
    if dto.status != DiffStatusDto::Text {
        // Same fixture guard as `bench_diff`: a non-Text classification means
        // the held model is not the budgeted diff.
        eprintln!("diff-rss-child: fixture classified as {:?}", dto.status);
        std::process::exit(1);
    }
    // Hold the painted model (and through the session the whole adapter
    // stack) for the lifetime of the idle loop.
    let held = (session, dto);
    RSS_CHILD_STOP.store(false, Ordering::SeqCst);
    thread::spawn(|| {
        let mut stdin = std::io::stdin();
        let mut sink = [0u8; 64];
        let _ = stdin.read(&mut sink);
        RSS_CHILD_STOP.store(true, Ordering::SeqCst);
    });
    println!("ready");
    let _ = std::io::stdout().flush();
    while !RSS_CHILD_STOP.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(25));
    }
    // Keep the held diff referenced until after the loop exits.
    let _ = &held;
}

/// Enforces the DESIGN.md 3 row "挂起仓库成本 | 每个非活动仓库（无监听、无
/// 内存缓存） | ≤ 10MB". The row budgets the resident memory a suspended
/// repository keeps charging the process. The router's Suspended state (watch
/// off, caches released) is not implemented yet — router.rs defers the session
/// LRU to M4 — so this bench measures an upper bound instead: `repos` sessions
/// are opened and painted, kept alive together, and the peak private memory
/// during their coexistence is charged against `repos × 10MB`. The bench never
/// starts filesystem watchers (the row's "无监听" clause) and the retained
/// snapshot DTO is all an M4 suspended entry could plausibly keep (the LRU's
/// last snapshot); a pass therefore proves the budget for any smaller
/// suspended state. What remains unmeasured here: the frontend half (per-tab
/// React state) and the watcher handles the row releases.
///
/// Returns the raw peak delta and the per-repo figure (delta / repos), or
/// `None` where the OS exposes no process-memory counter — the caller must
/// then report the row as `unsupported` and never fake a pass.
fn bench_suspend(repos: usize) -> Option<(u64, u64)> {
    // Probe the counter before building any fixture: where none exists the
    // caller reports the row unsupported and no fixture work is wasted.
    process_memory::self_private_usage()?;
    let root = temp_root("suspend");
    let cache = SnapshotCache::new(root.join("warm-cache"));
    let mut roots = Vec::new();
    for index in 0..repos {
        let repo = root.join(format!("repo_{index}"));
        prepare_small_repo(&repo);
        roots.push(repo);
    }
    // Warm pass outside the measurement: the first repo pays gix lazy
    // initialisation and cold page cache; the budget is about steady-state
    // repos, so that one-off cost belongs to the baseline, not the delta.
    for repo in &roots {
        let mut session = open_session(repo, Some(cache.clone()));
        session.snapshot().expect("warm suspend snapshot");
    }
    // Release the warm pass's freed pages before sampling the baseline (see
    // `process_memory::trim_working_set`). Platform behaviour differs and the
    // honest direction differs with it: on Windows the trim empties the
    // working set but the D37 counter is `PrivateUsage` (commit charge), which
    // the trim does not shrink — the baseline is the committed floor and the
    // delta errs conservative. On glibc Linux (what the CI gate runs on) the
    // counter is the resident set and `malloc_trim` genuinely returns the warm
    // pass's freed heap pages to the OS, so they stop inflating the baseline —
    // without that trim the resident baseline would keep those freed pages and
    // the delta would be biased DOWNWARD, hiding true per-repo growth toward a
    // fake pass. Residual bias after the trim is two-directional and small
    // (allocator fragments the trim cannot reclaim push the baseline up;
    // fixture pages faulted in between baseline and peak push the peak up);
    // on non-glibc Linux the trim is a no-op and the downward bias returns, so
    // there the row must be read as a lower bound only.
    process_memory::trim_working_set();
    let baseline = process_memory::self_private_usage().expect("baseline private usage");
    // Load every repo and keep the whole session alive: engine handles,
    // write/sync lanes and the painted snapshot all stay charged, which is
    // the upper bound documented above. The peak over the loop is the
    // budgeted quantity; no post-loop reading is taken, because freed
    // allocations would hide the coexistence peak the row budgets.
    let mut peak = baseline;
    let mut held: Vec<(RepoSession, Snapshot)> = Vec::with_capacity(repos);
    for repo in &roots {
        let mut session = open_session(repo, None);
        let snapshot = session.snapshot().expect("suspend snapshot");
        held.push((session, snapshot));
        peak = peak.max(process_memory::self_private_usage()?);
    }
    let _ = std::fs::remove_dir_all(&root);
    let delta = peak.saturating_sub(baseline);
    Some((delta, delta / repos as u64))
}

/// Dispatch-time wrapper around `bench_suspend`: an unmeasurable platform gets
/// a machine-readable `unsupported` row and exit 1, mirroring `rss`.
fn suspend_bytes(repos: usize) -> (u64, u64) {
    bench_suspend(repos).unwrap_or_else(|| {
        println!("suspend unsupported 0 0");
        eprintln!("bench suspend: no OS process-memory counter on this platform; unmeasurable");
        std::process::exit(1);
    })
}

/// The `cold-open` child's self-reported first-paint time in microseconds,
/// written by the stdout reader thread (`u64::MAX` = no value yet) — the
/// `RSS_CHILD_READY` flag publishes when it became valid (same handshake shape
/// as `bench_rss`; see the statics above).
static COLD_OPEN_MICROS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// Enforces the DESIGN.md 3 row "冷启动 TTI | 10 万文件、50 万 commit 仓库 | <
/// 300ms" as honestly as a headless bench can: the `cold-open` row. The
/// scenario is the row's own fixture (`COLD_OPEN_COMMITS` commits under a
/// `files`-file working set). Every measured pass deletes the on-disk snapshot
/// cache and verifies the deletion, then spawns a fresh `cold-open-child`
/// process that self-times the two synchronous steps of a cache-miss open:
/// `RepoSession::open_with_cache` (all four adapter lanes + module-root
/// detection) and `skeleton_snapshot()` — the first paint DESIGN.md 4.3/5.10
/// define for exactly this moment ("skeleton first, the background status pass
/// replaces it"). The child then runs a full `snapshot()` outside the timed
/// region, the way the app's background refresh does, so its cache entry
/// really exists on disk and the next pass's deletion (and the child's
/// cache-miss assertion) are load-bearing rather than ceremonial.
///
/// What stays outside the timed region, and why the row is still not the
/// row's literal TTI: the OS page cache cannot be dropped on a shared CI
/// runner (same caveat `bench_open` states for its fixture); the child's
/// process start and dynamic linking are excluded by self-timing inside the
/// process; and there is no window or webview paint in a headless bench. The
/// full status pass is deliberately outside too — DESIGN.md 3 prices it as
/// its own row ("全量 status（热） < 2s"), folding it into a 300ms TTI gate
/// would make the two budgets contradict each other. The scope line printed
/// with the number states all of this in the log.
///
/// Any pass that cannot honestly produce a number (child fails to spawn, dies,
/// reports a cache hit after an invalidation, or never prints its line)
/// prints `cold-open unsupported 0`, exits 1, and never fakes a pass.
/// Returns the best pass in milliseconds over `BENCH_REPEATS`.
fn bench_cold_open(files: usize) -> u128 {
    println!(
        "# cold-open scope: engine half of a cache-miss open on the row's fixture \
         ({files} files, {commits} commits): adapter-stack open + skeleton first paint in a \
         fresh process; warm OS page cache, child process start and window/webview paint \
         excluded, background status pass priced by its own 2s row",
        commits = COLD_OPEN_COMMITS
    );
    let root = temp_root("cold-open");
    // The row's scenario, both halves: the fast-import history first (its
    // `checkout main` leaves HEAD on main), then the working set and its seed
    // commit on top (see `COLD_OPEN_COMMITS`).
    prepare_history(&root, COLD_OPEN_COMMITS);
    prepare_files(&root, files);
    let cache_dir = root.join("snapshots");
    let best = best_of_repeats("cold-open", |_| {
        invalidate_snapshot_cache(&cache_dir);
        spawn_cold_open_child(&root, &cache_dir)
    });
    let _ = std::fs::remove_dir_all(&root);
    best.as_millis()
}

/// Delete the snapshot cache before a pass. `SnapshotCache` documents its
/// entries as "safe to discard" (`core/src/app/snapshot_cache.rs`), so
/// removing the directory is the correct invalidation; but a deletion that
/// silently failed would turn the pass into a warm cache hit reported as
/// cold, so the removal is verified — the retry loop only absorbs transient
/// file locks (AV scanners on Windows), and a cache that still exists after
/// them fails the row instead of measuring the wrong thing.
fn invalidate_snapshot_cache(cache_dir: &Path) {
    for attempt in 1..=3u64 {
        let _ = std::fs::remove_dir_all(cache_dir);
        if !cache_dir.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(50 * attempt));
    }
    println!("cold-open unsupported 0");
    eprintln!("bench cold-open: snapshot cache {cache_dir:?} survives deletion; cannot measure a cold pass");
    std::process::exit(1);
}

/// One measured pass: spawn the first-paint child, wait for its handshake,
/// and return the duration it self-reported for its timed region. The wall
/// time of spawn-to-exit is deliberately NOT the measured quantity — process
/// start is loader/OS work outside the budgeted engine path; the child times
/// its own open + skeleton paint between its argument parsing and its report.
/// The 30 s handshake budget is the same liveness knob as in `bench_rss`: a
/// child that misses it hung, which is a bench failure, not a budget miss.
fn spawn_cold_open_child(root: &Path, cache_dir: &Path) -> Duration {
    let exe = std::env::current_exe().expect("own exe path");
    let mut child = match Command::new(exe)
        .arg("cold-open-child")
        .arg(root)
        .arg(cache_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => cold_open_failed(&format!("cannot spawn first-paint child: {error}")),
    };
    // The child's stdout carries only its `ok <us>` line — one line far below
    // the pipe buffer — so a plain blocking read on a helper thread cannot
    // deadlock; the parse result travels through the statics so the deadline
    // poll below can time the wait.
    let stdout = child.stdout.take().expect("child stdout");
    RSS_CHILD_READY.store(false, Ordering::SeqCst);
    RSS_CHILD_KILLED.store(false, Ordering::SeqCst);
    COLD_OPEN_MICROS.store(u64::MAX, Ordering::SeqCst);
    thread::spawn(|| {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        // `Ok(0)` is EOF: the child died before reporting, and the exit-status
        // check below catches that. Anything else must parse as `ok <us>` —
        // unparsable output leaves the sentinel and fails the pass.
        if reader.read_line(&mut line).unwrap_or(0) > 0 {
            if let Some(micros) = line
                .strip_prefix("ok ")
                .and_then(|value| value.trim().parse::<u64>().ok())
            {
                COLD_OPEN_MICROS.store(micros, Ordering::SeqCst);
            }
            RSS_CHILD_READY.store(true, Ordering::SeqCst);
        }
    });
    let deadline = Instant::now() + RSS_CHILD_READY_TIMEOUT;
    loop {
        if RSS_CHILD_READY.load(Ordering::SeqCst) {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            cold_open_failed(&format!(
                "child did not report within {RSS_CHILD_READY_TIMEOUT:?}"
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }
    let status = child.wait().expect("wait cold-open child");
    let micros = COLD_OPEN_MICROS.load(Ordering::SeqCst);
    if RSS_CHILD_KILLED.load(Ordering::SeqCst) || !status.success() || micros == u64::MAX {
        cold_open_failed(&format!(
            "child exited abnormally: {status:?} (ok line: {micros} us)"
        ));
    }
    Duration::from_micros(micros)
}

/// The one failure door of `cold-open`: a visible row, a diagnostic, exit 1.
/// A cold number that cannot be produced honestly is reported as
/// unsupported — the row never silently passes.
fn cold_open_failed(reason: &str) -> ! {
    println!("cold-open unsupported 0");
    eprintln!("bench cold-open: {reason}; refusing to fake the cold number");
    std::process::exit(1);
}

/// Argument wrapper for the internal `cold-open-child` mode.
fn cold_open_child_arg(args: &[String]) {
    let (Some(root), Some(cache_dir)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: bench cold-open-child <repo-root> <cache-dir>");
        std::process::exit(2);
    };
    cold_open_child(Path::new(root), Path::new(cache_dir));
}

/// The first-paint subject of `bench_cold_open`. Timed region: the production-
/// shaped cache-miss open (gix read lane + CLI fallback + git2 write lane +
/// CLI sync + module detection) plus the skeleton paint, then the elapsed time
/// is published on stdout. A cache HIT here would mean the parent's cache
/// invalidation silently failed and the pass would measure a warm open, so the
/// miss is asserted, loudly. The authoritative `snapshot()` (full status, then
/// the cache write the app's background refresh performs) runs after the
/// report — outside the timed region, but inside this process, seeding the
/// entry the next pass must delete.
fn cold_open_child(root: &Path, cache_dir: &Path) {
    let cache = SnapshotCache::new(cache_dir.to_path_buf());
    let start = Instant::now();
    let (mut session, snapshot) = open_session_with_cache(root, Some(cache));
    let skeleton = session.skeleton_snapshot().expect("child skeleton paint");
    let elapsed = start.elapsed();
    if snapshot.is_some() {
        // The parent deleted the cache dir before spawning: a hit means the
        // deletion lied, so this "cold" pass is really warm — fail loudly.
        cold_open_failed("child loaded a snapshot after the parent invalidated the cache");
    }
    println!("ok {}", elapsed.as_micros());
    let _ = std::io::stdout().flush();
    let full = session.snapshot().expect("child background snapshot");
    // Keep both paints alive until after the cache write above completed.
    let _ = (&skeleton, &full);
}

/// Prints the `bench coverage` table: every DESIGN.md 3 budget row, the bench
/// row that gates it (or the statement that nothing here gates it), in the
/// table's own scenario words. Classifications (D37 ①): `measured` = the row's
/// own quantity, same fixture the row names, measured on the engine process
/// the project controls (`rss`/`diff-rss`/`suspend` price the whole engine
/// process, with the app's webview half excluded by the same scope rule `rss`
/// has always carried); `proxy` = the row's quantity is not CI-measurable
/// (frame rate, paint, cold TTI's window half), so a declared stand-in is
/// gated instead and names itself as one; `manual` = nothing in this repo's
/// CI observes the quantity at all, and the honest owner is the manual smoke
/// checklist (the `ui` job only type-checks and builds — no timing — and the
/// nightly `ui-e2e-preconditions` job is dispatch-only and currently asserts
/// that the e2e preconditions do NOT yet exist, so neither is a timing gate).
/// This is the CI log's coverage statement: every line is a `#` declaration
/// (not a row), the exit code is always 0, and the gates remain the measured
/// and proxied rows themselves.
fn bench_coverage() {
    println!("# coverage: DESIGN.md 3's 13 perf rows against this bench");
    println!("# coverage: 全量 status（热） | 10 万文件 | < 2s — measured (status)");
    println!("# coverage: 增量 status | 监听到 1 个文件变更 → UI 更新 | < 300ms — measured (incremental; engine half, event→UI tail is webview)");
    println!("# coverage: 空闲内存 RSS | 打开仓库、无操作 | < 150MB — measured (rss; engine process, webview process excluded by scope line)");
    println!("# coverage: 打开 Diff 后内存 | 10k 行文件双栏 | < 300MB — measured (diff-rss; engine process holding the diff model, webview excluded by scope line)");
    println!("# coverage: 挂起仓库成本 | 每个非活动仓库 | ≤ 10MB — measured (suspend; upper-bound shape, see bench_suspend)");
    println!("# coverage: 冷启动 TTI | 10 万文件、50 万 commit | < 300ms — proxy (cold-open; cache-cold engine open + skeleton paint on the row's fixture — window paint and OS page-cache drop stay outside CI)");
    println!("# coverage: 冷启动 TTI | warm-side companion row — proxy (open-warm; warm engine open only, explicitly NOT the TTI row)");
    println!("# coverage: Log 滚动 | 100 万 commit | 稳定 60fps — proxy (log; 1000-row page fetch — CI has no frame clock)");
    println!("# coverage: Diff 渲染 | 10k 行文件 | < 100ms — proxy (diff; diff compute — the React paint is not CI-measurable)");
    println!("# coverage: 切换仓库 | Suspended → Active 快照首屏 | < 100ms — proxy (switch; cache-first engine open + snapshot load — router LRU is M4, repaint excluded)");
    println!("# coverage: 操作反馈 | 点击后 UI 乐观响应 | < 50ms — manual (webview optimistic UI; no CI webview; manual smoke checklist)");
    println!("# coverage: 主题切换 | light ↔ dark | < 100ms 无刷新 — manual (webview repaint; no CI webview; manual smoke checklist)");
    println!("# coverage: 布局拖拽 | 拖动分隔条 | 60fps — manual (webview frame rate; no CI frame clock; manual smoke checklist)");
    println!("# coverage: 语言切换 | zh ↔ en | < 100ms 无刷新 — manual (webview re-render; no CI webview; manual smoke checklist)");
}

/// The four DESIGN.md 3 rows whose budgeted quantity is a webview-side
/// behaviour. `all` prints these as visible statements so every CI bench log
/// names the gap; they are statements, not rows, and never affect the exit
/// code. The "covered by" half is the honest one as of this writing: the
/// `ui` job in ci.yml type-checks and builds the frontend but measures no
/// timing, and nightly.yml's `ui-e2e-preconditions` job is dispatch-only and
/// currently asserts that the e2e harness these rows need does NOT exist — so
/// no CI gate covers them and the manual smoke checklist is the owner.
fn report_webview_rows() {
    println!(
        "operation-feedback not measurable in bench: the 50ms budget is the webview's \
         optimistic-UI response and CI runs no webview — covered by manual smoke checklist"
    );
    println!(
        "theme-switch not measurable in bench: the 100ms budget is the webview repaint on a \
         light/dark toggle and CI runs no webview — covered by manual smoke checklist"
    );
    println!(
        "layout-drag not measurable in bench: the 60fps promise is the webview's frame rate \
         while dragging a splitter and CI runs no frame clock — covered by manual smoke checklist"
    );
    println!(
        "locale-switch not measurable in bench: the 100ms budget is the webview re-render on a \
         zh/en toggle and CI runs no webview — covered by manual smoke checklist"
    );
}

/// Generates a linear history with a shared blob using `git fast-import`. A
/// million commits stay compact because every commit references the same file
/// blob mark.
fn prepare_history(root: &Path, commits: usize) {
    std::fs::create_dir_all(root).unwrap();
    init_repo(root);
    let mut child = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn fast-import");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "blob").unwrap();
        writeln!(stdin, "mark :1").unwrap();
        writeln!(stdin, "data 2").unwrap();
        writeln!(stdin, "x").unwrap();
        for index in 0..commits {
            let time = BENCH_SEED + index as i64;
            let message = format!("commit {index}");
            writeln!(stdin, "commit refs/heads/main").unwrap();
            writeln!(stdin, "mark :{}", index + 2).unwrap();
            writeln!(stdin, "author Bench <bench@example.com> {time} +0000").unwrap();
            writeln!(stdin, "committer Bench <bench@example.com> {time} +0000").unwrap();
            writeln!(stdin, "data {}", message.len()).unwrap();
            writeln!(stdin, "{message}").unwrap();
            if index > 0 {
                writeln!(stdin, "from :{}", index + 1).unwrap();
            }
            writeln!(stdin, "M 100644 :1 file.txt").unwrap();
            writeln!(stdin).unwrap();
        }
    }
    let status = child.wait().expect("fast-import");
    assert!(status.success(), "fast-import failed");
    run_git(root, &["checkout", "--quiet", "main"]);
}
