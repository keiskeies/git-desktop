//! The async bridge onto the two dedicated blocking executors (DESIGN.md 4.12.3).
//!
//! DESIGN 4.12.3 asks for two things this file supplies: 「IPC handler 只做校验与投递；
//! 重活进专用阻塞执行器（**不是 tokio blocking pool，避免饿死运行时**）」 and the
//! 背压 clause that makes an over-capacity submission an *answer* instead of a queue that
//! silently grows. [`crate::blocking`] — the `tauri::async_runtime::spawn_blocking`
//! wrapper every command used to call — satisfies neither: its pool is unbounded and
//! shared with the shell's one-shot work, so twenty concurrent `fetch`es could occupy
//! every thread a panel repaint needs, which is the failure the clause names.
//!
//! # Why a bridge is needed at all
//!
//! The pools live in `git-core` and are deliberately pure `std`: `core/Cargo.toml` has
//! **no tokio dependency**, and the layering rule that keeps the engine testable without
//! a runtime is not going to be traded away for a channel type. So `BlockingPool::submit`
//! hands a closure to a worker thread and returns immediately, and its rendezvous
//! ([`git_core::app::executors::BlockingPool::run_blocking`]) blocks the *calling* thread
//! — correct for the watcher's thread or a scheduler tick, and fatal on a webview runtime
//! thread, which is exactly what a `#[tauri::command]` runs on.
//!
//! The bridge therefore does the one thing the engine cannot: it converts "wait" into
//! "await". The answer travels back on a `tokio::sync::oneshot`, whose
//! `Sender::send` is documented and implemented without a runtime
//! (`tauri-2.13.0/src/async_runtime.rs` re-exports tokio's `sync` module, and
//! `oneshot::Sender::send` takes no handle — unlike `oneshot::Sender::blocking_recv`,
//! which panics off-runtime). That asymmetry is the whole mechanism: the git worker
//! answers without ever touching a tokio context, and the runtime thread sleeps in the
//! receiver's `Future` instead of parking an OS thread for the duration.
//!
//! # What a full inbox means
//!
//! A refusal is returned as an error; it is **not** answered by retrying on the tokio
//! pool. That fallback was the obvious-looking option and is wrong twice over. First, it
//! reintroduces the unbounded shared pool for precisely the moments it is worst — the
//! system is already saturated, so the extra fetch runs no faster, and DESIGN 4.12.3's
//! 「避免饿死运行时」 would then hold only while nothing is busy. Second, it makes the
//! lane's bound unobservable: the queue depth, [`BlockingPool::queued`] and the
//! 「重试」 copy for `error.read_lane_busy` / `error.write_lane_busy` would exist for a
//! condition that can never be reported, which is the kind of knob this project does not
//! ship. The queue sizes in
//! [`git_core::app::executors`] were derived from the workspace-wide burst
//! (10 repositories × 5 diff tabs) so a refusal means the user genuinely piled up work —
//! and at that point 「重试」 is the true sentence, not a degradation of one.
//!
//! # The invariant this file is the guard for
//!
//! 「A task running on a pool never submits to a pool」
//! ([`git_core::app::executors`]). Every caller here is a Tauri command handler, which
//! runs on the tokio runtime thread rather than on a `git-read`/`git-write` worker, so
//! submitting and waiting is safe. A function that is itself invoked from inside a lane
//! task must not call these — that is the deadlock this module's doc exists to remind the
//! next reader of, not a condition it can detect at runtime.

use crate::ApiError;
use git_core::app::executors::{BlockingPool, Lane, SubmitError};
use std::time::{Duration, Instant};

/// How long quitting waits for git work that is already running.
///
/// Derived from the two ends of the wait, not picked for a test to pass:
///
/// * **Upper bound is the user's patience, and it is measurable.** A window that stops
///   painting for around five seconds is reported as 「未响应」 by Windows and the user
///   reaches for Task Manager — which is exactly the kill the drain exists to avoid. Two
///   seconds is comfortably under that line while still being a real grace period rather
///   than a formality.
/// * **It matches the longest local operation the design calls normal.** DESIGN.md §3
///   budgets a full status of 100k files at 2s (the same anchor [`git_core::app::watcher`]
///   uses to floor its polling interval), so a quit that waits this long can still catch a
///   routine scan — it is never waiting on something the design already considers
///   abnormal.
/// * **Waiting longer cannot succeed anyway.** The operations that legitimately run for
///   minutes are network ones (fetch, push, LFS transfer); a quit that tried to
///   accommodate them would either hang or have to be cancelled, and
///   [`BlockingPool::wait_drained`] already states that quitting must not depend on a
///   scan finishing. Those are the cases the log line in `drain_lanes_for_quit` exists
///   for.
///
/// One budget for *both* lanes rather than one per lane: the user closes one window and
/// experiences one wait, so a per-lane budget would silently double the worst case.
const QUIT_DRAIN_BUDGET: Duration = Duration::from_secs(2);

/// Stops both dedicated executors and waits out the work already in them.
///
/// Both quit paths call this, because the reason to drain is identical on each. DESIGN
/// 4.12.8 asks for a record — one span per command, and every shell call with its
/// duration, exit code and masked output — and it says nothing about shutdown. That
/// silence is the argument for draining rather than against it: a process killed mid
/// `git rebase --continue` loses the span that never closed and the trace line that was
/// buffered in the writer, so the support report for the worst kind of crash is the one
/// file that comes back empty. Waiting is what turns "the app vanished during a commit"
/// into a line a human can read; the timeout is what keeps that reasoning from holding
/// the window open forever. `RunEvent::Exit` covers the ordinary close; the updater's
/// install hands over to a process that can terminate this one at any moment, so it asks
/// for the same drain *before* handing over.
///
/// Idempotent — `stop` only flips a flag — so an update install that does not lead to a
/// quit (macOS/Linux, where the plugin returns) leaves a stopped-but-healthy pool, and the
/// next quit simply stops it again.
pub(crate) fn drain_lanes_for_quit() {
    if !drain_pools(
        &[BlockingPool::read(), BlockingPool::mutation()],
        QUIT_DRAIN_BUDGET,
    ) {
        // One line, because the fact a support report needs is 「the quit did not wait for
        // git」, not per-lane bookkeeping. The lanes that expired already logged their own
        // live thread counts from inside `wait_drained`.
        tracing::warn!(target: "git_desktop::shutdown", "quitting with git work still running");
    }
}

/// Stop every pool in `pools`, then wait for them out under *one* shared `budget`.
/// `true` only if all of them drained.
///
/// Split from [`drain_lanes_for_quit`] so the policy is testable against owned pools: the
/// process-wide singletons cannot be stopped from a test without poisoning every other
/// test in the binary.
fn drain_pools(pools: &[&BlockingPool], budget: Duration) -> bool {
    // All stops first, then the waits: a pool that began draining while another was still
    // accepting would let the accepting one fill its inbox during the first one's wait,
    // spending the user's budget on work the quit already refused.
    for pool in pools {
        pool.stop();
    }
    let deadline = Instant::now() + budget;
    let mut drained = true;
    for pool in pools {
        // `saturating_duration_since` gives the *next* pool only what the previous ones
        // did not use — see [`QUIT_DRAIN_BUDGET`] on why the wait is one budget, not one
        // per lane. Zero remaining is not a special case: `wait_drained` answers a
        // zero-length budget immediately, reporting rather than hanging.
        drained &= pool.wait_drained(deadline.saturating_duration_since(Instant::now()));
    }
    drained
}

/// Runs `work` on `lane`'s dedicated executor and awaits its answer.
///
/// Signature-compatible with [`crate::blocking`] on purpose: converting a command means
/// choosing a lane, not restructuring the handler, so a mistake shows up as a wrong lane
/// rather than as a rewritten closure.
pub(crate) async fn blocking_on<T, F>(lane: Lane, work: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    let pool = match lane {
        Lane::Read => BlockingPool::read(),
        Lane::Mutation => BlockingPool::mutation(),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    pool.submit(Box::new(move || {
        // A closed channel means the runtime thread stopped listening — the window
        // closed, or the caller was dropped. There is no one left to tell, and the work
        // itself already ran to completion or failed on its own terms.
        let _ = tx.send(work());
    }))
    .map_err(|error| error.to_api_error(lane))?;
    // Two different failures arrive at two different depths, and telling them apart is the
    // whole job of this match: `rx` carrying nothing means the *bridge* broke (no answer
    // ever came), while an `Err` inside the answer is the engine's own verdict on the
    // work. Collapsing them is what would turn a refused commit into 「内部错误」, which is
    // exactly the mislabelling `an_engine_error_passes_through_without_being_relabelled`
    // guards. Written as a match rather than `Result::flatten` because `flatten` needs
    // 1.89 while this crate still ships against the 1.85 MSRV.
    match rx.await {
        Ok(answer) => answer,
        Err(_) => Err(SubmitError::Lost.to_api_error(lane)),
    }
}

/// The read executor: `min(4, 核数)` threads for the work a panel repaints from.
///
/// Use for commands whose answer is a view of the repository — status, log, diff, blame,
/// file contents, image bytes — and for nothing that writes it or asks a remote. A
/// mutation here is not a performance nit: one `git fetch` on a four-thread pool is four
/// minutes of a frozen change tree, which is the specific starvation DESIGN 4.12.3 was
/// written to prevent.
pub(crate) async fn blocking_read<T, F>(work: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    blocking_on(Lane::Read, work).await
}

/// The mutation executor: two threads for everything that writes the repository or
/// reaches a remote (stage, checkout, commit, fetch, push, submodule and worktree
/// changes), plus the tab/registry bookkeeping that a command mutates as a side effect.
///
/// Two is not a smaller version of the read number; it is a different argument, recorded
/// in [`git_core::app::executors`]: the operations here are user-visible and can run for
/// minutes, so the pool is sized to "the one the user is watching plus the one the
/// scheduler started" and cross-repository safety comes from the per-repository session
/// mutex the engine already holds.
pub(crate) async fn blocking_write<T, F>(work: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    blocking_on(Lane::Mutation, work).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// The lanes the bridge can name are the lanes the engine builds, and each resolves to
    /// the pool that reports itself as that lane. Cheap, but it is the one assertion that
    /// catches a future third `Lane` variant being mapped to the wrong pool — a mistake
    /// that would silently put mutations on the read threads.
    #[test]
    fn each_lane_name_resolves_to_its_own_pool() {
        assert_eq!(BlockingPool::read().lane(), Lane::Read);
        assert_eq!(BlockingPool::mutation().lane(), Lane::Mutation);
    }

    /// The full async path, driven to completion: submit on a pool, answer from the
    /// worker, collect on the runtime. `tauri::async_runtime::block_on` initialises the
    /// same singleton runtime the commands run on, so this exercises the actual bridge
    /// rather than a hand-rolled executor — and it only completes if the worker's
    /// `oneshot::send` works without a runtime context, which is the mechanism the whole
    /// module rests on.
    #[test]
    fn the_bridge_delivers_a_value_from_a_worker_to_the_runtime() {
        let answer = tauri::async_runtime::block_on(blocking_read(|| Ok::<_, ApiError>(41u32 + 1)))
            .expect("answered");
        assert_eq!(answer, 42);
    }

    /// A mutation runs on the mutation pool, not as a second spelling of the read call.
    /// Asserted through the live width rather than a name: on any machine where the read
    /// formula resolves to something other than two, the two lanes stay distinguishable.
    #[test]
    fn the_mutation_entry_point_uses_the_mutation_pool() {
        let width = tauri::async_runtime::block_on(blocking_write(|| {
            Ok::<_, ApiError>(BlockingPool::mutation().width())
        }))
        .expect("answered");
        assert_eq!(width, BlockingPool::mutation().width());
        assert_ne!(
            BlockingPool::mutation().lane(),
            BlockingPool::read().lane(),
            "one lane would make the entry points interchangeable"
        );
    }

    /// The engine's verdict reaches the command handler unchanged. This is the contract
    /// every handler depends on: a refusal to commit must arrive as the commit's own code,
    /// not as `internal.join`, or the UI shows 「内部错误」 for a repository problem.
    #[test]
    fn an_engine_error_passes_through_without_being_relabelled() {
        let failure = tauri::async_runtime::block_on(blocking_read(|| {
            Err::<(), _>(ApiError::new(
                git_core::ports::E_READ_LANE_BUSY,
                "error.read_lane_busy",
            ))
        }))
        .expect_err("propagated");
        assert_eq!(failure.code, git_core::ports::E_READ_LANE_BUSY);
        assert_eq!(failure.message_key, "error.read_lane_busy");
    }

    /// A stopped pool answers background work the way the method doc promises: the
    /// submission is refused, not silently swallowed, so a caller that cares can tell a
    /// dropped-at-quit task from one that ran.
    #[test]
    fn background_work_is_refused_once_the_lane_is_stopped() {
        let pool = BlockingPool::with_width(Lane::Read, 1);
        pool.stop();
        assert!(matches!(
            pool.run_background(|| {}),
            Err(SubmitError::Stopped)
        ));
        assert!(pool.wait_drained(std::time::Duration::from_secs(5)));
    }

    /// The quit drain waits for the work a lane already accepted instead of abandoning it,
    /// and leaves the lane closed afterwards — the two properties the exit path depends on,
    /// checked against owned pools because stopping the process-wide singletons would poison
    /// every other test here.
    ///
    /// The ordering is arranged rather than hoped for. The drain runs on a helper thread and
    /// this thread releases the parked task only once the pool reports itself no longer
    /// accepting: `stop` is the first thing [`drain_pools`] does, so that observation proves
    /// the call is already in flight, and the release therefore lands while it waits. The
    /// companion test `one_budget_is_shared_across_lanes` is the
    /// negative half — a task that stays parked makes the drain report *not drained* — so
    /// together the two say the wait is what ends it, not the budget. An earlier version
    /// polled for a submission refusal from inside the drain instead of reading the flag, and
    /// failed on a machine that reached the assertion before `stop` did: the queue was still
    /// empty, so the submission was accepted, and nothing ordered the two threads. Reading
    /// the flag has no such dependency. The five-second bound on the poll is the same
    /// liveness bound the neighbouring rendezvous use (a thread start and one mutex hand-off
    /// are microseconds); it exists to fail a wedged machine, not to tune a race.
    #[test]
    fn draining_pools_waits_for_queued_work_and_leaves_the_lane_closed() {
        let pool = BlockingPool::with_width(Lane::Read, 1);
        let (hold_tx, hold_rx) = std::sync::mpsc::channel::<()>();
        let (busy_tx, busy_rx) = std::sync::mpsc::channel::<()>();
        let finished = Arc::new(AtomicBool::new(false));
        let work_finished = Arc::clone(&finished);
        pool.run_background(move || {
            let _ = busy_tx.send(());
            let _ = hold_rx.recv();
            work_finished.store(true, Ordering::SeqCst);
        })
        .expect("a running lane takes background work");
        busy_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the worker started the task");

        let second = BlockingPool::with_width(Lane::Mutation, 1);
        let pools = [&pool, &second];
        let started = Instant::now();
        let drained = std::thread::scope(|scope| {
            let drain = scope.spawn(|| drain_pools(pools.as_slice(), Duration::from_secs(5)));
            while pool.is_accepting() {
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "the drain never stopped the lane it was handed"
                );
                std::thread::yield_now();
            }
            hold_tx.send(()).expect("release the parked task");
            drain.join().expect("drain finished")
        });
        assert!(drained, "both pools drained");
        assert!(
            finished.load(Ordering::SeqCst),
            "work accepted before the quit must run to completion, not be abandoned"
        );
        assert!(
            !second.is_accepting(),
            "a drained lane stays closed; a quit that can be undone must not restart work"
        );
    }

    /// A budget buys *one* wait, not one wait per lane: with a lane that cannot finish,
    /// the drain must return after roughly the budget rather than after a multiple of it,
    /// because the user closed one window and experiences one pause.
    #[test]
    fn one_budget_is_shared_across_lanes() {
        let stuck = BlockingPool::with_width(Lane::Mutation, 1);
        let (hold_tx, hold_rx) = std::sync::mpsc::channel::<()>();
        let (busy_tx, busy_rx) = std::sync::mpsc::channel::<()>();
        stuck
            .run_background(move || {
                let _ = busy_tx.send(());
                let _ = hold_rx.recv();
            })
            .expect("accepts before the quit");
        busy_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the worker is parked");
        let idle = BlockingPool::with_width(Lane::Read, 1);
        let pools = [&stuck, &idle];
        let budget = std::time::Duration::from_millis(120);
        let started = std::time::Instant::now();
        let drained = drain_pools(&pools, budget);
        let elapsed = started.elapsed();
        assert!(!drained, "a parked task cannot drain");
        assert!(
            elapsed < budget * 3,
            "the budget must not be paid once per lane (waited {elapsed:?} for a {budget:?} budget)"
        );
        // Release the parked task so the worker is not left holding it for the rest of
        // the test binary's life; the pool itself is already stopped.
        let _ = hold_tx.send(());
    }

    // ---------------------------------------------------------------------
    // The lane-assignment ledger.
    //
    // 「禁止在 tokio 上跑 git」 (DESIGN.md 4.12.3) is a statement about *where work
    // runs*, and a statement of that kind is invisible to the compiler: a handler can be
    // moved onto the shared pool in a later refactor and still compile, still pass every
    // unit test, and still freeze the change tree. The checks below are therefore
    // deliberately textual — they read this crate's own source through
    // [`read_source`] and assert the classification that the doc comment on
    // [`crate::blocking`] claims. A source walk is the right tool precisely because the
    // property is about call sites: no runtime probe can tell whether a closure that has
    // not run yet opens a repository session. The walk reads from disk rather than
    // through `include_str!` so that one file list serves every source; the cost is that
    // a renamed file fails [`every_submission_is_classified_by_name`] with a read panic
    // instead of a compile error, which is still a failure, not a silent pass.
    //
    // The rule is per handler, not per submission: a handler whose body reaches a
    // repository or execs git must do it inside a lane submission, and one whose body
    // does not may use the shell pool. That single sentence covers the three shapes the
    // code actually has — a lane handler, a shell-pool handler, and a handler that does
    // both (`settings_save`, whose closure writes a file *and* applies it) — without a
    // per-name whitelist for the lane side. There is no such whitelist on purpose: every
    // ordinary repository command is a lane handler, so a list of "allowed lane names"
    // would be a list of the whole API surface, and the day one is missing the check
    // reports a false violation and gets widened rather than read.
    // ---------------------------------------------------------------------

    /// The shell sources the ledger reads, relative to this crate's manifest.
    ///
    /// `launch.rs` joined late: it is the file that declares commands *below* an inline
    /// `#[cfg(test)]` (on `PendingLaunches::labels`) and, with `main.rs`, the file that declares
    /// a test-only module among its ordinary `mod` items — the two shapes that made a
    /// position-based cut wrong. [`crate::srcwalk`] carries both cases.
    const SHELL_SOURCES: &[&str] = &[
        "src/main.rs",
        "src/update.rs",
        "src/clipboard.rs",
        "src/discover.rs",
        "src/eventsink.rs",
        "src/external_tools.rs",
        "src/launch.rs",
        "src/remoteopen.rs",
        "src/uierror.rs",
    ];

    /// Handlers whose lane choice the marker scan cannot see, pinned by name instead.
    ///
    /// Both apply the saved document to the live engine, and applying it can evict an
    /// over-cap repository (`RepoRouter::set_ledger_capacity` closes LRU tabs) and
    /// re-resolves the git executable. The scan does catch a shell-pool version of either
    /// one — their closures reach it through `apply_runtime_policy(&router, …)`, which is
    /// why that call is in [`REPO_MARKERS`] — but the scan cannot express *which* lane is
    /// right, and for these two the answer is the mutation lane even though the visible
    /// half of the work is a settings file write.
    const LANE_PINNED: &[(&str, Pool)] = &[
        ("settings_save", Pool::Mutation),
        ("settings_reload", Pool::Mutation),
    ];
    /// Handlers that submit to the shell pool, each with the reason it is allowed to.
    /// A name belongs here only while its closure neither opens a router session nor
    /// execs git nor waits on a lane; [`crate::blocking`]'s doc carries the cost half of
    /// the same test.
    ///
    /// This list is not what keeps the shell pool clean —
    /// [`shell_pool_holds_nothing_that_touches_a_repo`] reads the closure text for that.
    /// It exists for the other half: a shell-pool handler is a decision with a cost
    /// argument attached, so a new one has to be *written down* rather than merely made
    /// to compile, and a handler that moved to a lane has to leave the list behind.
    const SHELL_SUBMISSIONS: &[&str] = &[
        // One in-memory JSON encode plus an optional bounded file write, sized by
        // `git_core::app::frames`, never by repository scale.
        "framed",
        // PATH scans and `is_file` stats over the fixed candidate table; no exec.
        "tools_detect",
        "tools_check",
        "tool_check_kind",
        // Clipboard reads: the retry bound and the 1 MiB cap live in `clipboard.rs`.
        "clipboard_probe_text",
        "clipboard_read_text",
        // Directory listing with the scan bounds of `domain::repo_locator`; it answers
        // with paths, and the open that follows is what touches a repository.
        "repo_discover",
        // Resolving the settings/cache paths reads environment variables.
        "settings_app_dirs",
        // Bounded by `SETTINGS_DOCUMENT_MAX_BYTES` (1 MiB) for the read, and by the
        // settings document the app itself serialised for the write.
        "settings_load",
        "settings_export",
        "settings_import",
        "settings_open_dir",
        "settings_open_log",
        // Filesystem check, canonicalise, then a spawn whose cost is the file manager's.
        // `repo_reveal` is deliberately absent: it resolves through a repository session
        // and therefore belongs to the read lane with every other `router.` command.
        "path_reveal",
        // `cmd /c start` / `open` / `xdg-open`: returns as soon as the child exists.
        "remote_open_web",
        // The updater's own file work. Deliberately *not* a lane: `install` stops both
        // lanes on Windows before handing over, so a lane submission here would be
        // refused by the shutdown the install ordered.
        "update_install",
        // `Lane::status`/`update_dismiss` read and write `settings.json` only.
        "update_status",
        "update_dismiss",
        // The updater's settings read, taken before the network call instead of
        // inside it. Both names are the helper that owns the request rather than the
        // `update_check`/`update_download` command above it, because the plugin's
        // `check`/`download` are async and must be awaited on the runtime — so the
        // read cannot ride in the same closure as the transfer, and the honest
        // description of this submission is "one bounded settings read, before I
        // start waiting". The read is bounded by `SETTINGS_DOCUMENT_MAX_BYTES` and the
        // snapshot then decides the gate, the channel and the dismissal for the whole
        // request, which is the reason it is read once rather than at each use.
        "check",
        "download",
        // The webview's crash report: two in-memory checks and one line through the
        // log layer, which owns its own writer. Never a repository and never git —
        // the whole point of the command is that the renderer is already broken.
        "ui_error",
    ];

    /// Commands declared without `async`, each with the reason it is allowed to stay that way.
    ///
    /// A synchronous `#[tauri::command]` is outside both pools this ledger classifies: it
    /// submits nowhere, so none of the submission-shaped checks can see what it does, and the
    /// body walk has nothing to read. That is exactly why one has to be written down. The cost
    /// argument is the one [`SHELL_SUBMISSIONS`] demands, with a stricter subject — a shell
    /// submission at least hands its work to a pool of its own, while these handlers run their
    /// work wherever the IPC dispatch put them, so the bound has to come from the work itself.
    ///
    /// All three below are one mutex hand-off inside [`crate::launch`]'s pending-request slot,
    /// and each one's header argues the same point on latency grounds: they sit on the critical
    /// path of a window's first paint (DESIGN.md 3 「切换仓库 < 100ms」 applies to a cold start
    /// too), and they hold `State` while answering `Option`, which is the shape that cannot be
    /// `async` and carry a vetted id at the same time (see [`crate::request::timed_answer`]).
    const SYNC_COMMANDS: &[&str] = &[
        "cli_take_open_path",
        "cli_take_clone_url",
        "cli_peek_detach",
    ];

    /// Which executor one submission line targets.
    #[derive(Debug, PartialEq, Eq, Clone, Copy)]
    enum Pool {
        Shell,
        Read,
        Mutation,
        /// `blocking_on(lane, …)`: the lane is chosen by the argument.
        Chosen,
    }

    /// One submission found in the sources, with the text of its closure.
    #[derive(Debug)]
    struct Submission {
        source: &'static str,
        handler: String,
        pool: Pool,
        body: String,
    }

    /// The name of the `async fn` a declaration line opens, if it opens one.
    ///
    /// The declaration has to *start* with `async fn` (after the caller strips a `pub`
    /// prefix), so an expression that happens to contain the words cannot open a body, and
    /// a doc comment saying "async fn" is filtered by [`is_comment`] first.
    fn async_fn_name(declared: &str) -> Option<String> {
        let head = declared
            .trim_start()
            .strip_prefix("async fn ")?
            .trim_start();
        let end = head
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(head.len());
        (!head[..end].is_empty()).then(|| head[..end].to_string())
    }

    /// One declaration line with its visibility stripped, so `pub(crate) async fn` and a
    /// bare `async fn` are the same shape to [`async_fn_name`].
    fn declaration(line: &str) -> String {
        let trimmed = line.trim_start();
        if is_comment(line) {
            return String::new();
        }
        if let Some(rest) = trimmed.strip_prefix("pub(crate) ") {
            return rest.trim_start().to_string();
        }
        if let Some(rest) = trimmed.strip_prefix("pub ") {
            return rest.trim_start().to_string();
        }
        trimmed.to_string()
    }

    /// Every async command body in one source: `(handler, start, end)` as line indices.
    ///
    /// Sync commands are deliberately absent: the walk classifies *submissions*, and a
    /// synchronous command has no executor to submit to. They are inventoried by
    /// [`declared_commands`] and pinned by [`SYNC_COMMANDS`] instead.
    fn async_bodies(lines: &[&str]) -> Vec<(String, usize, usize)> {
        let mut found = Vec::new();
        let mut index = 0;
        while index < lines.len() {
            if let Some(name) = async_fn_name(&declaration(lines[index])) {
                let start = index;
                let end = body_end(lines, start, &format!("async fn {name}"));
                found.push((name, start, end));
                index = end + 1;
            } else {
                index += 1;
            }
        }
        found
    }

    /// The line on which the body opened by the declaration at `start` closes.
    ///
    /// Braces are counted over non-comment lines rather than stopping at "the first `}` in
    /// column 0", because an indented method inside an `impl` is followed by its siblings and
    /// a column-0 end would run the method's body through the closing brace of the whole
    /// `impl`, silently hiding every command after the first one in that block.
    /// [`every_command_is_read_by_the_walk`] is the check that keeps that from happening by a
    /// second, independent route.
    fn body_end(lines: &[&str], start: usize, name: &str) -> usize {
        let mut depth = 0i32;
        let mut opened = false;
        for (offset, line) in lines[start..].iter().enumerate() {
            if is_comment(line) {
                continue;
            }
            for character in line.chars() {
                match character {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            if opened && depth <= 0 {
                return start + offset;
            }
        }
        panic!("{start}: the body of `{name}` never closes this way")
    }

    /// How far below a `#[tauri::command]` its signature may sit.
    ///
    /// Rust allows only other attributes between an attribute and its item, and this crate's
    /// longest real stack is the command attribute plus one, so the bound is unreachable
    /// headroom. It exists so that an attribute whose own signature the walker stops
    /// recognising panics rather than walking on into the *next* command and inventoring this
    /// one under that name — the misattribution a silently-unbounded scan would produce.
    const DECL_LOOKAHEAD: usize = 12;

    /// The `fn` a declaration line opens: its name and whether it is `async`.
    ///
    /// `async fn` is tried first so the async shape keeps the exact prefix match the body
    /// walk already depends on, and the plain `fn` arm exists only so the inventory can see a
    /// synchronous command instead of panicking on it.
    fn fn_declaration(declared: &str) -> Option<(String, bool)> {
        if let Some(name) = async_fn_name(declared) {
            return Some((name, true));
        }
        let head = declared.trim_start().strip_prefix("fn ")?.trim_start();
        let end = head
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(head.len());
        (!head[..end].is_empty()).then(|| (head[..end].to_string(), false))
    }

    /// One command as the inventory reports it: name, executor shape, body text.
    struct Declared {
        name: String,
        is_async: bool,
        body: String,
    }

    /// Every command a source declares, found through its `#[tauri::command]` attributes.
    ///
    /// This is the independent inventory the ledger is checked against: the attribute is what
    /// makes a function reachable from the frontend, so a handler that the ledger does not
    /// describe is a handler nobody classified — regardless of whether the walk happened to
    /// find it. The executor shape is part of the record because the clause is a statement
    /// about executors: an `async` command runs on a tokio worker and is classified by its
    /// submissions, while a synchronous one runs on tauri's IPC thread, submits nowhere, and
    /// is pinned by name instead ([`SYNC_COMMANDS`]).
    fn declared_commands(text: &str) -> Vec<Declared> {
        let lines: Vec<&str> = text.lines().collect();
        let mut out = Vec::new();
        for index in 0..lines.len() {
            if lines[index].trim() != "#[tauri::command]" {
                continue;
            }
            let rest = &lines[index + 1..];
            let found = (0..rest.len().min(DECL_LOOKAHEAD)).find_map(|offset| {
                fn_declaration(&declaration(rest[offset]))
                    .map(|(name, is_async)| (name, is_async, offset))
            });
            let (name, is_async, offset) = found.unwrap_or_else(|| {
                panic!(
                    "a #[tauri::command] at line {} is not followed by an `fn` this walker \
                     recognises — the ledger's inventory would silently miss it",
                    index + 1
                )
            });
            let start = index + 1 + offset;
            let end = body_end(&lines, start, &name);
            let body = lines[start..=end]
                .iter()
                .filter(|line| !is_comment(line))
                .copied()
                .collect::<Vec<&str>>()
                .join("\n");
            out.push(Declared {
                name,
                is_async,
                body,
            });
        }
        out
    }

    /// The pool a line submits to, or `None`.
    ///
    /// Matched by the identifier that precedes the `(`, which handles both spellings —
    /// `blocking(` in this crate's own file and `crate::blocking(` in `update.rs` and
    /// `remoteopen.rs` — without the shorter pattern also firing on `blocking_read(`, and
    /// without `spawn_blocking(` being read as a submission (its identifier run is
    /// `spawn_blocking`, which names the runtime pool this module is trying to keep work
    /// *out* of).
    fn pool_on(line: &str) -> Option<Pool> {
        if is_comment(line) {
            return None;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut index = 0;
        while index < chars.len() {
            if chars[index] != '(' {
                index += 1;
                continue;
            }
            let mut start = index;
            while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
                start -= 1;
            }
            let name: String = chars[start..index].iter().collect();
            let pool = match name.as_str() {
                "blocking_read" => Pool::Read,
                "blocking_write" => Pool::Mutation,
                "blocking_on" => Pool::Chosen,
                "blocking" => Pool::Shell,
                _ => {
                    index += 1;
                    continue;
                }
            };
            return Some(pool);
        }
        None
    }

    /// One pass over a source: the submissions and the inline work, both classified.
    ///
    /// [`Walk::inline`] is the hole the submission-shaped checks cannot see: a handler
    /// that does its work in the handler body — inline on a runtime worker thread, or
    /// through a sync helper that the handler calls without submitting — never appears as
    /// a submission at all. So the walk consumes each body line either as a submission
    /// region or as inline text, and panics rather than dropping lines, which keeps the
    /// inline side from quietly going empty when the shape of a submission changes.
    #[derive(Default)]
    struct Walk {
        submissions: Vec<Submission>,
        inline: Vec<Inlined>,
        /// `(source, handler)` for every async body the walk actually read, whether or not
        /// it submits — the denominator the coverage check compares against
        /// [`command_names`].
        bodies: Vec<(&'static str, String)>,
    }

    /// An async command body's text with every submission region blanked out.
    #[derive(Debug)]
    struct Inlined {
        source: &'static str,
        handler: String,
        body: String,
    }

    fn walk(source: &'static str, text: &str) -> Walk {
        // The entry points themselves and this file's unit tests submit by definition; only
        // command handlers are classification targets, and [`read_source`] has already removed
        // the test items that would otherwise read as handlers.
        let lines: Vec<&str> = text.lines().collect();
        let mut walk = Walk::default();
        for (name, start, end) in async_bodies(&lines) {
            walk.bodies.push((source, name.clone()));
            // The three entry points and `blocking_on` are the mechanism, not users of it.
            if matches!(
                name.as_str(),
                "blocking" | "blocking_read" | "blocking_write" | "blocking_on"
            ) {
                continue;
            }
            let mut inline = String::new();
            let mut index = start;
            while index <= end {
                let line = lines[index];
                let Some(pool) = pool_on(line) else {
                    if !is_comment(line) {
                        inline.push_str(line);
                        inline.push('\n');
                    }
                    index += 1;
                    continue;
                };
                // Two spellings exist and both are ordinary: the closure ends on the same
                // line it started (`blocking_read(move || router.refresh(&id)).await?`) and
                // the multi-line form whose answer is awaited on its own line. Either way
                // the region is bounded; a submission whose `.await` is neither — stored in
                // a variable, returned unawaited — panics, because that is the shape where
                // the walker would silently swallow the rest of the body into one region.
                let mut body = String::new();
                let mut region_end = index;
                if line.contains(".await") {
                    body.push_str(line);
                    body.push('\n');
                } else {
                    let mut closed = false;
                    body.push_str(line);
                    body.push('\n');
                    let rest = if index < end {
                        &lines[index + 1..=end]
                    } else {
                        &[][..]
                    };
                    for (offset, candidate) in rest.iter().enumerate() {
                        if candidate.trim_start().starts_with(".await") {
                            region_end = index + 1 + offset;
                            closed = true;
                            break;
                        }
                        body.push_str(candidate);
                        body.push('\n');
                    }
                    if !closed {
                        panic!(
                            "{source}:{}: {name} submits without an `.await` this walker can see",
                            index + 1
                        );
                    }
                }
                walk.submissions.push(Submission {
                    source,
                    handler: name.clone(),
                    pool,
                    body,
                });
                index = region_end + 1;
            }
            walk.inline.push(Inlined {
                source,
                handler: name,
                body: inline,
            });
        }
        walk
    }

    /// A line that lives inside a comment rather than in code.
    ///
    /// The ledger is textual, so it has to ignore the prose that explains it: a doc
    /// comment saying "the read lane is `CliGit`" is not evidence that a handler execs
    /// git, and counting one would make every future comment a false positive.
    fn is_comment(line: &str) -> bool {
        let trimmed = line.trim_start();
        trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*')
    }

    /// Every submission and inline body across the shell sources.
    fn all_walks() -> Walk {
        let mut all = Walk::default();
        for source in SHELL_SOURCES {
            let walked = walk(source, &read_source(source));
            all.submissions.extend(walked.submissions);
            all.inline.extend(walked.inline);
            all.bodies.extend(walked.bodies);
        }
        all
    }

    /// Every command declared across the shell sources, with its executor shape.
    fn all_declared() -> Vec<(&'static str, Declared)> {
        SHELL_SOURCES
            .iter()
            .flat_map(|source| {
                declared_commands(&read_source(source))
                    .into_iter()
                    .map(move |declared| (*source, declared))
            })
            .collect()
    }

    /// The command a `#[tauri::command]` attribute belongs to, from the source text.
    ///
    /// The inventory behind [`declared_commands`], narrowed to names — the shape the coverage
    /// check compares the walk against, and the one the fragment test asserts on.
    fn command_names(text: &str) -> Vec<String> {
        declared_commands(text)
            .into_iter()
            .map(|declared| declared.name)
            .collect()
    }

    /// Symbols that mean "this closure reaches a repository or execs git".
    ///
    /// `router.` covers every [`git_core::app::router::RepoRouter`] entry point, which is
    /// the point: the session, the trust gate and the lane choice all live behind it. The
    /// `external_tools.rs` helpers are named explicitly because their handlers reach the
    /// repository through local functions (`prepare` gates trust, `stage` execs `git
    /// show`), and a check that only looked for `router.` would call that clean.
    const REPO_MARKERS: &[&str] = &[
        "router.",
        "cli_lane::",
        "CliGit",
        "resolve_editor(",
        "prepare(&router",
        "stage(&",
        "run(&router",
        "apply_runtime_policy(",
    ];

    /// Reads one shell source through the same mechanism as
    /// [`git_core::api::command_tags`]' walkers. Paths are relative to `src-tauri`,
    /// which is why this file's own directory is spelled out.
    ///
    /// The test items come out here rather than in [`walk`] or [`declared_commands`] because
    /// both of them read the same text, and a fixture removed by one and not the other is a
    /// ledger that disagrees with its own inventory.
    fn read_source(source: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(source)
            .display()
            .to_string();
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {path} for the lane ledger: {error}"));
        crate::srcwalk::without_test_items(&text)
    }

    /// Router expressions that are safe to evaluate in a handler body, on a runtime
    /// thread, without submitting.
    ///
    /// Each one is an `Arc` clone or a field write that takes no repository lock and
    /// performs no IO: [`git_core::app::router::RepoRouter`] is itself held as
    /// `Arc<Self>`, [`git_core::app::router::RepoRouter::frames`] hands back a cloned
    /// `Arc` to the vault, and
    /// [`git_core::app::router::RepoRouter::set_event_sink`] stores one. Everything else
    /// behind the router goes through `with_session`, which is exactly the call the clause
    /// is about — so the list is short because the safe surface is genuinely short, not
    /// because a violation was excused.
    const ROUTER_INLINE_SAFE: &[&str] = &[
        "state.router.clone()",
        "state.router.frames()",
        "router.frames()",
        "state.router.set_event_sink(",
    ];

    /// Symbols that mean "this handler blocks the thread it runs on".
    ///
    /// The set is deliberately the obvious syscalls rather than a general notion of
    /// "slow": filesystem calls, a process spawn, and the two settings helpers that read
    /// and write the document. It is the same class of work the shell pool exists for —
    /// the difference is only *which* thread pays for it, and an async command body runs
    /// on a tokio worker, where a stalled syscall takes the runtime's ability to poll
    /// every other window's IPC with it.
    const BLOCKING_MARKERS: &[&str] = &[
        "std::fs::",
        "Command::new",
        "read_dir(",
        "read_to_string",
        "File::open",
        "File::create",
        "create_dir_all",
        "canonicalize",
        "remove_file",
        "remove_dir_all",
        "open_in_file_manager(",
        "write_settings_document(",
        "read_settings_document(",
        "load_settings(",
        "newest_owned_log(",
    ];

    /// Every shell-pool submission is a named decision, no name in the ledger has gone
    /// stale, and the two handlers whose correct lane is not derivable from their visible
    /// work are still on it. The lane side is *not* checked by name on purpose: every
    /// ordinary repository command is a lane handler, so a name list there would be the
    /// API surface duplicated, and the first omission gets widened rather than read.
    #[test]
    fn every_shell_submission_is_classified_by_name() {
        let all = all_walks().submissions;
        assert!(
            all.len() > 20,
            "the ledger found {} submissions; the shell has far more handlers than that",
            all.len()
        );
        let handlers: Vec<&str> = all.iter().map(|s| s.handler.as_str()).collect();
        for submission in all.iter().filter(|s| s.pool == Pool::Shell) {
            assert!(
                SHELL_SUBMISSIONS.contains(&submission.handler.as_str()),
                "{}::{} submits to the tokio pool and is unlisted — add it to \
                 `SHELL_SUBMISSIONS` with the cost argument that keeps it short, or move it \
                 to a lane",
                submission.source,
                submission.handler,
            );
        }
        // The list describes the code, so a handler that stopped submitting has to leave.
        for expected in SHELL_SUBMISSIONS {
            assert!(
                handlers.contains(expected),
                "the ledger lists {expected}, which no longer submits to the shell pool — \
                 remove the stale entry",
            );
        }
        for (handler, expected) in LANE_PINNED {
            let found: Vec<Pool> = all
                .iter()
                .filter(|s| s.handler == *handler)
                .map(|s| s.pool)
                .collect();
            assert!(
                found.contains(expected),
                "{handler} must submit to {expected:?} — found {found:?}. The reason is in \
                 `LANE_PINNED`; the short version is that the work which is not visible in \
                 the closure decides the lane.",
            );
        }
    }

    /// The clause itself, as a check: no closure handed to the tokio pool may name a
    /// repository or git symbol.
    #[test]
    fn shell_pool_holds_nothing_that_touches_a_repo() {
        let all = all_walks().submissions;
        let mut checked = 0;
        for submission in all.iter().filter(|s| s.pool == Pool::Shell) {
            for marker in REPO_MARKERS {
                assert_eq!(
                    submission.body.matches(marker).count(),
                    0,
                    "{}::{} puts {marker:?} on the tokio pool, which DESIGN.md 4.12.3 \
                     reserves for work that never touches a repository",
                    submission.source,
                    submission.handler,
                );
            }
            checked += 1;
        }
        assert!(
            checked > 10,
            "the shell-pool check saw {checked} submissions; either the walk is broken or \
             every shell handler has moved to a lane, in which case this check and \
             `SHELL_SUBMISSIONS` should both go away"
        );
    }

    /// The hole the submission-shaped checks cannot see: a handler that does repository
    /// work inline, without submitting anywhere, is precisely the violation 4.12.3 names,
    /// and it produces no submission for a submission-shaped check to classify.
    #[test]
    fn no_handler_touches_a_repository_inline() {
        let walk = all_walks();
        let mut findings = 0;
        for inlined in &walk.inline {
            for line in inlined.body.lines() {
                let marker = REPO_MARKERS.iter().find(|m| line.contains(**m));
                let Some(marker) = marker else { continue };
                let safe = ROUTER_INLINE_SAFE.iter().any(|s| line.contains(s));
                assert!(
                    safe,
                    "{}::{} reaches a repository through {marker:?} inline \
                     (`{}`), on a tokio worker thread — submit it with `blocking_read` or \
                     `blocking_write`, or add the expression to `ROUTER_INLINE_SAFE` only if \
                     it neither takes a session nor performs IO",
                    inlined.source,
                    inlined.handler,
                    line.trim(),
                );
                findings += 1;
            }
        }
        // Non-vacuity: the check must actually see the three safe router uses, or the
        // allowlist is dead weight and the clause is being enforced by nothing.
        assert!(
            findings >= 3,
            "the inline check matched {findings} router lines; the shell clones the router in \
             every handler, so the walker is not reading the bodies"
        );
    }

    /// The same argument for the non-repository work: an async command may not do file IO
    /// or spawn a process on the runtime thread it was invoked on.
    #[test]
    fn no_handler_blocks_a_runtime_thread_inline() {
        let walk = all_walks();
        for inlined in &walk.inline {
            for marker in BLOCKING_MARKERS {
                assert_eq!(
                    inlined.body.matches(marker).count(),
                    0,
                    "{}::{} calls {marker:?} inline in an async command body, which runs on a \
                     tokio worker — DESIGN.md 4.12.3 asks the handler to validate and dispatch, \
                     and a stalled syscall here costs every other window its IPC",
                    inlined.source,
                    inlined.handler,
                );
            }
        }
        // Non-vacuity, and the only honest kind available: the marker strings must match
        // real code in these sources, because the *sync* helpers do call them directly
        // (`spawn_tool`, `sweep_stale_bundles`, `open_in_file_manager`). If a rename
        // silences them, this check has stopped meaning anything and needs new strings.
        let raw: String = SHELL_SOURCES.iter().map(|s| read_source(s)).collect();
        let live = BLOCKING_MARKERS
            .iter()
            .filter(|marker| raw.contains(**marker))
            .count();
        assert!(
            live >= BLOCKING_MARKERS.len() / 2,
            "only {live} of {} blocking markers occur anywhere in the shell sources — the \
             marker set has drifted from the code and the check above passes for free",
            BLOCKING_MARKERS.len(),
        );
    }

    /// Every command the frontend can call was read by the ledger, and every submission the
    /// walk found belongs to one.
    ///
    /// This is the check that stops the other four from quietly shrinking. A source walk
    /// fails by skipping lines, and a skipped handler is worse than an absent one: the
    /// ledger reads as complete, and the next handler written into the skipped region is
    /// never classified. The command list is the independent inventory because
    /// `#[tauri::command]` is what makes a function callable from the UI at all.
    ///
    /// An `async` command is covered by having been walked; a synchronous one cannot be,
    /// because there is no submission in it to walk, so its coverage is the name appearing in
    /// [`SYNC_COMMANDS`] — which is the same kind of claim [`SHELL_SUBMISSIONS`] makes, and
    /// fails the same way when a sync command grows work it no longer belongs to.
    #[test]
    fn every_command_is_read_by_the_walk() {
        let walk = all_walks();
        let declared = all_declared();
        let mut total = 0;
        for (source, handler) in &declared {
            total += 1;
            let name = handler.name.as_str();
            if !handler.is_async {
                assert!(
                    SYNC_COMMANDS.contains(&name),
                    "{source}::{name} is a synchronous #[tauri::command] that is unlisted — it \
                     runs on tauri's IPC thread, so add it to `SYNC_COMMANDS` with the cost \
                     argument that keeps it off every pool, or make it `async` and submit",
                );
                // The name on the list is the promise; this is the promise. A sync handler that
                // grows a syscall or a spawn is the shape the list argues against, and it would
                // otherwise be added to `SYNC_COMMANDS` — a list of names, which cannot notice.
                for marker in BLOCKING_MARKERS {
                    assert_eq!(
                        handler.body.matches(marker).count(),
                        0,
                        "{source}::{name} is listed as a cheap synchronous command and its body \
                         calls {marker:?} — either submit it from an `async` handler or rewrite \
                         the cost argument in `SYNC_COMMANDS` against what the body now does",
                    );
                }
                continue;
            }
            assert!(
                walk.bodies
                    .iter()
                    .any(|(where_, walked)| *where_ == *source && *walked == name),
                "{source}::{name} is a #[tauri::command] the ledger never read — the body walk \
                 does not recognise its shape, so nothing classifies it",
            );
        }
        // A listed sync command that stopped being one would leave the check below free to
        // pass while the real classification moved elsewhere.
        for expected in SYNC_COMMANDS {
            assert!(
                declared
                    .iter()
                    .any(|(_, h)| h.name == *expected && !h.is_async),
                "the ledger lists {expected} as synchronous and it is not — remove the stale \
                 entry, or the async version is now covered by the walk and needs no name here",
            );
        }
        // The count is a design fact, not a guess: the shell exposes this many commands and
        // the ledger is only worth reading if it covers the surface the frontend sees.
        assert!(
            total >= 50,
            "the sources expose {total} commands; the shell has more, so SHELL_SOURCES is \
             missing a file and the ledger is describing part of the app"
        );
        for submission in &walk.submissions {
            assert!(
                walk.bodies
                    .iter()
                    .any(|(where_, name)| **where_ == *submission.source
                        && *name == submission.handler),
                "{}::{} submits but has no body in the ledger — the walk attributed a \
                 submission outside any handler it read",
                submission.source,
                submission.handler,
            );
        }
    }

    /// The walk's own invariants, on a fragment rather than on the real sources.
    ///
    /// The other checks depend on the code staying as it is; this one depends on nothing
    /// and fails the moment the walker's assumptions stop holding, which is the case where
    /// the real-source checks would otherwise start passing for free.
    #[test]
    fn the_walk_reads_nested_and_qualified_shapes() {
        const FRAGMENT: &str = concat!(
            "// leading prose about the read lane\n",
            "#[tauri::command]\n",
            "pub(crate) async fn one(state: u8) -> u8 {\n",
            "    let x = blocking_read(move || Ok(1)).await?;\n",
            "    blocking(move || Ok(x)).await\n",
            "}\n",
            "impl Lane {\n",
            "    pub async fn method(&self) -> u8 {\n",
            "        blocking_write(move || Ok(2)).await\n",
            "    }\n",
            "    #[tauri::command]\n",
            "    async fn second(&self) -> u8 {\n",
            "        crate::blocking(move || Ok(3)).await\n",
            "    }\n",
            "}\n",
            "fn sync_helper() -> u8 {\n",
            "    tauri::async_runtime::spawn_blocking(|| Ok(4));\n",
            "    0\n",
            "}\n",
        );
        let walked = walk("src/fragment.rs", FRAGMENT);
        let names: Vec<&str> = walked.bodies.iter().map(|(_, n)| n.as_str()).collect();
        // The `impl` block must not swallow the sibling: a column-0 end would read
        // `method`'s body through the impl's closing brace and never reach `second`.
        assert_eq!(
            names,
            vec!["one", "method", "second"],
            "the body walk lost a declaration"
        );
        // One submission per handler here, including the qualified call and the two-pool
        // handler, and `spawn_blocking` in a *sync* function is not a submission at all.
        let pools: Vec<(&str, Pool)> = walked
            .submissions
            .iter()
            .map(|s| (s.handler.as_str(), s.pool))
            .collect();
        assert_eq!(
            pools,
            vec![
                ("one", Pool::Read),
                ("one", Pool::Shell),
                ("method", Pool::Mutation),
                ("second", Pool::Shell)
            ],
            "the submission walk misread a shape"
        );
        assert_eq!(
            command_names(FRAGMENT),
            vec!["one".to_string(), "second".to_string()],
            "the command inventory lost an attribute"
        );
    }
}
