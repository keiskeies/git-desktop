//! The dedicated blocking executors for repository work (DESIGN.md 4.12.3).
//!
//! 4.12.3 says two things about where git work may run — 「IPC handler 只做校验与
//! 投递；重活进专用阻塞执行器（不是 tokio blocking pool，避免饿死运行时）」 and
//! 「读并发：全局读线程数 `min(4, 核数)`」 — and neither was implemented before this
//! module: every command in the shell handed its closure to
//! `tauri::async_runtime::spawn_blocking`, which *is* the tokio blocking pool, and no
//! code in the tree consulted [`std::thread::available_parallelism`] — while
//! [`crate::settings::MAX_RESTORE_TABS`] justified its own value by a read lane that had
//! no implementation behind it.
//!
//! # Two pools, one mechanism
//!
//! The clause sizes reads and writes differently, and they need different pools rather
//! than one pool with a rule:
//!
//! * **Reads** are what the panels repaint from. They are short, they arrive in bursts
//!   (one React commit fans out a snapshot plus its diff tabs), and the user notices a
//!   slow one. [`read_lane`] gets the clause's `min(4, 核数)`.
//! * **Writes and network** are minutes-long (a push over a VPN, an LFS transfer) and
//!   the user watches a job for them. Putting them on the read pool would mean a
//!   background fetch occupying a read thread for its whole duration — four of those and
//!   every panel in the app stops repainting, which is a worse experience than the
//!   unbounded tokio pool it replaces. So [`mutation_lane`] is sized by a different
//!   argument, and the two cannot starve each other.
//!
//! Splitting them is also what makes 「避免饿死运行时」 hold: the tokio blocking pool is
//! shared with the runtime's own users and grows to a large default ceiling, so nothing
//! in the previous shape bounded how many git operations ran at once — the real
//! starvation risk for a product budgeting 「打开 Diff 后内存 RSS `< 300MB`」 (DESIGN.md 3)
//! is fifty concurrent status scans, not four.
//!
//! # Why the pools live here and how the shell reaches them
//!
//! A [`BlockingPool`] is **pure `std`**: owned [`std::thread::Thread`]s, a
//! [`Mutex`]-and-[`Condvar`] inbox, no futures. It has to be, because `core` has no
//! tokio dependency (4.12.2's 「domain 不依赖 Tauri、tokio、serde」 extended across the
//! engine crate), and because the pool is the *engine's* resource: it bounds how much
//! git work the process runs at once, which is an engine property, not a windowing one.
//!
//! Awaiting a result is therefore the shell's job: a command handler that wants an
//! answer wraps its call in a one-slot channel of whatever its runtime provides — see
//! `src-tauri/src/blocking.rs`. Engine-internal callers that are already on a thread of
//! their own use [`BlockingPool::run_blocking`] or [`BlockingPool::submit`].
//!
//! The invariant that keeps this deadlock-free, stated once because it is the only way a
//! future change can break it: **a task running on a pool never *waits* for a task on a
//! pool.** The hazard is a worker held while it blocks on another worker — with two
//! mutation threads, two tasks that each wait on the other is a deadlock a bounded inbox
//! cannot rescue. It is the *wait* that is forbidden, not the hand-off: a worker may
//! *submit without waiting* (`run_background`/[`Self::submit`], which push and return),
//! because the pushing worker goes straight back to its own loop and no worker ends up
//! parked on another. That distinction is load-bearing — `RepoRouter::open`, running on
//! the mutation executor, fire-and-forgets its stale-snapshot recompute onto the read
//! executor, and is correct exactly because it never blocks. What no pool task may do is
//! call [`Self::run_blocking`] or await a submission (the shell's `blocking_on`) that lands
//! on a pool. Callers that do wait — the shell's command handlers and the auto-fetch tick
//! thread — are themselves never pool workers.
//!
//! # Threads outlive whoever created them
//!
//! A worker is never `join()`-ed while a task may still be running: joining blocks the
//! calling thread, and the calling thread is usually the one the UI is waiting on, so
//! shutdown would become the starvation this module exists to prevent. Each worker holds
//! its own strong `Arc<PoolShared>`, so the pool quiesces on its own after
//! [`BlockingPool::stop`] flips the accepting flag and the inbox drains.
//! [`BlockingPool::wait_drained`] exists for the process-exit path only, where blocking
//! is the right thing.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// Upper bound of the read pool: the `4` in 4.12.3 「全局读线程数 `min(4, 核数)`」.
///
/// The value is the clause's own ceiling, and the clause chose it because this workload
/// is disk- and decompression-bound — a `Log` walk or a full status scan is mostly zlib
/// inflate over random reads — so throughput flattens long before one thread per core,
/// while each *extra* concurrent scan multiplies peak RSS against DESIGN.md 3's
/// 「空闲内存 RSS `< 150MB`」 and takes I/O bandwidth from the write lane of every other
/// repository. A machine with 64 cores gets 4 read threads for the same reason a machine
/// with 2 cores gets 2: the fifth concurrent scan does not make the user's own operation
/// finish sooner.
const READ_LANE_MAX_THREADS: usize = 4;

/// Lower bound of any pool — see [`read_lane_width`] and [`BlockingPool::with_width`].
const LANE_MIN_THREADS: usize = 1;

/// Threads in the mutation pool, derived from what the user can be doing at once rather
/// than from the machine.
///
/// Writes and network are already serialised *within* a repository — every mutation
/// reaches the session through `RepoRouter::with_session`, which holds that repository's
/// mutex across the action — so this number only governs **cross-repo** overlap, and the
/// design asks for that to stay usable (4.12.3 「跨仓库可并行」) without letting it run
/// away. Two, because the overlap that has to be served is exactly one operation per
/// side of the app's promise:
///
/// * **one the user is watching** — the push, checkout or stash they pressed and are
///   waiting on, which must start immediately rather than queue behind something they
///   did not ask for;
/// * **one the app started** — the scheduled auto-fetch tick (2.10.5), which must not be
///   refused just because the user happened to be pushing, and must not delay the user's
///   push either.
///
/// More than two does not serve a real scenario: concurrent heavy pushes of *different*
/// repositories are not a workflow a person performs by hand, and each one is the most
/// memory-hungry thing this app can do (libgit2's delta window and git's pack builder
/// both hold large windows per operation), which is what the 「打开 Diff 后 `< 300MB`」
/// budget has to leave room for. A third and fourth due fetch simply waits for a free
/// slot, which is what a background job is for — whereas today all of them spawn at once
/// because nothing bounded the pool at all.
const MUTATION_LANE_THREADS: usize = 2;

/// Tasks the read inbox holds *in addition* to the ones already on workers.
///
/// Derived from two numbers the design already commits to, not chosen to make a test
/// pass:
///
/// * **Demand per burst.** One opened repository can have at most about
///   `snapshot + one log page + its diff tabs` in flight when the UI repaints. The
///   diff-tab count is capped at [`crate::settings::DEFAULT_RESTORE_DIFF_TABS`] (5), and
///   `Settings::normalize` clamps anything larger back to it, so the per-repo burst is
///   single-digit.
/// * **Refusal has a user cost.** An over-cap submission is refused with
///   [`crate::ports::E_READ_LANE_BUSY`], whose honest UI answer is 「重试」. A queue sized
///   near the thread count would refuse during ordinary gestures — switching back to a
///   parked tab fans out a snapshot plus its diff tabs in one React commit — and an error
///   the user cannot explain is worse than a few milliseconds of waiting.
///
/// So the inbox is sized to the *whole workspace*, not one repository:
/// [`crate::app::suspension::MAX_OPEN_REPOS`] (the design default tab count, 10) times
/// the per-repo burst, rounded down to the nearest power of two so the number stays
/// cheap to re-derive by hand: `10 × 5 = 50 → 32`. With the workers taken, the read side
/// can hold up to `32 + min(4, 核数)` outstanding operations before it starts saying no.
/// Refusal being visible and retryable is what makes a *bounded* queue correct here: an
/// unbounded one would grow past what the machine can serve and answer the last request
/// minutes later, or not at all.
const READ_LANE_QUEUE_MAX_TASKS: usize = 32;

/// Tasks the mutation inbox holds. Smaller than the read inbox on purpose, and still
/// generous enough that a refusal means the user has genuinely piled up work.
///
/// The bound is the tick that fills it: the auto-fetch scheduler can find every open
/// repository due at once — [`crate::app::suspension::MAX_OPEN_REPOS`] (10) fetches — and
/// those arrive as one burst from one tick. A queue below that would turn a
/// machine-wide-sleep scenario (laptop opens, ten repositories all overdue) into visible
/// refusals for background work the user never asked to cancel. Rounded up to the next
/// power of two above 10 to leave room for the operations the user is actually pressing
/// during the same window: `10 → 16`.
const MUTATION_LANE_QUEUE_MAX_TASKS: usize = 16;

/// How many reads one repository may have in flight: **1**, recorded as a deviation from
/// 4.12.3 「同一仓库最多 2 个并行读，避免抖动」.
///
/// Not implemented as written, deliberately, and not because of effort. The engine's
/// real per-repo concurrency was already 1 before this module existed: every read
/// command reaches the session through `RepoRouter::with_session`, which runs the action
/// while holding that repository's session mutex. Two reads of one repository cannot be
/// in flight whatever this pool does, so a second per-repo permit would be a semaphore
/// that can never bind — dead configuration, which is the kind of placeholder 「冗余设计」
/// this project refuses to ship.
///
/// Making 2 reachable is not a knob change. It means lifting the read lanes out from
/// under the session mutex, and they are `Box<dyn GitRead>` precisely because a gix
/// `Repository` is `!Send`/`!Sync`: the honest shape is per-worker `Repository` handles
/// (4.12.3 「线程内句柄」) plus a read-side view of the session state the diff path
/// actually touches (`module_roots`, the last scan rows, the generation cell). That
/// changes what a read may race with — an index/worktree correctness question, not a
/// threading one — so it is recorded here rather than slipped into this round.
///
/// The user-visible cost, stated plainly: while one repository is inside a full status
/// scan or a deep `Log` walk, a second read on that *same* repository waits instead of
/// running beside it. Cross-repo work is unaffected, and the clause's stated goal
/// (「避免抖动」) is met by the mutex more strictly than a cap of 2 would meet it.
pub const LANE_MAX_CONCURRENT_READS_PER_REPO: usize = 1;

/// One submitted unit of blocking work.
type Job = Box<dyn FnOnce() + Send + 'static>;

/// Which pool, so a refusal can name the right thing. The two refusals are different
/// sentences because the two waits are: a refused read is usually invisible a moment
/// later (the next refresh answers it), while a refused mutation is a button the user
/// pressed and expects an answer about.
///
/// Defined in [`crate::api::lanes`] and re-exported here, not declared here: the table
/// that decides a command's lane has to sit beside the command enum (4.12.2 「依赖方向只
/// 允许向内」 rules out `api` → `app`), and one type named from both layers beats two
/// types bridged by a conversion that can only be `match`-ed twice.
pub use crate::api::lanes::Lane;

impl Lane {
    /// Pool width this lane runs with.
    fn width(self) -> usize {
        match self {
            Lane::Read => read_lane_width(),
            Lane::Mutation => MUTATION_LANE_THREADS,
        }
    }

    /// Inbox capacity this lane runs with.
    fn queue_capacity(self) -> usize {
        match self {
            Lane::Read => READ_LANE_QUEUE_MAX_TASKS,
            Lane::Mutation => MUTATION_LANE_QUEUE_MAX_TASKS,
        }
    }

    /// Thread name prefix, so a dump shows which lane a parked git call belongs to.
    fn name(self) -> &'static str {
        match self {
            Lane::Read => "git-read",
            Lane::Mutation => "git-write",
        }
    }
}

/// The pool width for reads: `min(4, 核数)`, floored at one.
///
/// The floor is load-bearing. [`std::thread::available_parallelism`] documents that it
/// returns `Ok(1)` when the value cannot be detected, but a container quota that rounds
/// to zero, or an implementation returning `Ok(0)`, would otherwise build a pool with no
/// threads: every submission would sit in an inbox nothing reads, and every command
/// would wait forever on an answer that can never come. One thread is the smallest
/// configuration that still answers — reads get slower, none of them fail.
fn read_lane_width() -> usize {
    let cores = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(LANE_MIN_THREADS);
    cores.clamp(LANE_MIN_THREADS, READ_LANE_MAX_THREADS)
}

struct PoolShared {
    accepting: AtomicBool,
    /// Workers started and not yet exited. A worker decrements it as its loop ends,
    /// which is how [`BlockingPool::wait_drained`] can observe quiescence without
    /// joining, and how a test can assert that a panicking task did not shrink the pool.
    live: AtomicUsize,
    inbox: Mutex<VecDeque<Job>>,
    /// Notified when work arrives and when the last worker exits.
    change: Condvar,
    lane: Lane,
}

/// A bounded pool of owned OS threads running blocking closures in submission order.
///
/// Cheap to clone (one `Arc` plus the sizing), so a caller can hand it around instead of
/// reaching for a global. Width and inbox are fixed at construction: a pool that resized
/// under load would change the meaning of a measurement taken a minute earlier, and the
/// whole point is that these numbers are design decisions.
pub struct BlockingPool {
    shared: Arc<PoolShared>,
    width: usize,
    queue_capacity: usize,
    /// Kept so the handles have an owner instead of being detached-and-forgotten. Never
    /// read; a pool that outlives its creator still has live workers because each one
    /// holds its own `Arc<PoolShared>`.
    _workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl BlockingPool {
    /// Build the pool a lane is specified to run with.
    pub fn new(lane: Lane) -> Self {
        Self::with_sizing(lane, lane.width(), lane.queue_capacity())
    }

    /// Build a pool of exactly `width` threads and capacity `queue_capacity`.
    ///
    /// `width` is clamped up to [`LANE_MIN_THREADS`] for the reason given on
    /// [`read_lane_width`]: a zero-thread pool accepts work that can never run, so every
    /// caller would block forever, and a panic at the construction site would be a worse
    /// report of a caller's arithmetic error than a working pool plus this line. Public
    /// so a test can own an isolated pool; production uses [`read_lane`] and
    /// [`mutation_lane`].
    pub fn with_width(lane: Lane, width: usize) -> Self {
        Self::with_sizing(lane, width, lane.queue_capacity())
    }

    fn with_sizing(lane: Lane, width: usize, queue_capacity: usize) -> Self {
        let width = width.max(LANE_MIN_THREADS);
        let shared = Arc::new(PoolShared {
            accepting: AtomicBool::new(true),
            live: AtomicUsize::new(width),
            inbox: Mutex::new(VecDeque::with_capacity(queue_capacity.min(width.max(1)))),
            change: Condvar::new(),
            lane,
        });
        let mut workers = Vec::with_capacity(width);
        for index in 0..width {
            match Worker::spawn(shared.clone(), lane, index) {
                Ok(handle) => workers.push(handle),
                Err(error) => {
                    // A thread that cannot start is resource exhaustion at startup.
                    // Every later submission would then wait on a pool with a hole in
                    // it, and the eventual symptom would be a timed-out command rather
                    // than this line. Fail where the cause is still legible.
                    panic!("{} worker {index} could not start: {error}", lane.name());
                }
            }
        }
        // Record what the sizing evaluated to on this machine: `min(4, 核数)` is a
        // formula, and a formula whose resolved value is nowhere visible is the same kind
        // of unverifiable constant this project rejects elsewhere.
        tracing::info!(
            lane = lane.name(),
            width,
            queue = queue_capacity,
            "blocking executor started (DESIGN.md 4.12.3)"
        );
        Self {
            shared,
            width,
            queue_capacity,
            _workers: Mutex::new(workers),
        }
    }

    /// The process-wide read pool (DESIGN.md 4.12.3 「全局读线程数 `min(4, 核数)`」).
    pub fn read() -> &'static BlockingPool {
        static POOL: OnceLock<BlockingPool> = OnceLock::new();
        POOL.get_or_init(|| BlockingPool::new(Lane::Read))
    }

    /// The process-wide mutation pool (DESIGN.md 4.12.3 「写并发：同一仓库 1，跨仓库可并行」).
    pub fn mutation() -> &'static BlockingPool {
        static POOL: OnceLock<BlockingPool> = OnceLock::new();
        POOL.get_or_init(|| BlockingPool::new(Lane::Mutation))
    }

    /// Which lane this pool serves.
    pub fn lane(&self) -> Lane {
        self.shared.lane
    }

    /// Threads in this pool — for the read lane that is the resolved `min(4, 核数)`, so a
    /// bench log or the diagnostics panel can state what the clause meant on the machine
    /// that ran it.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Inbox capacity, so the derivation of the queue constants is assertable from a
    /// test instead of living only in prose.
    pub fn queue_capacity(&self) -> usize {
        self.queue_capacity
    }

    /// Workers that have not exited. [`BlockingPool::width`] is the promise; this is the
    /// observation, and a panic in one task must leave the two equal.
    pub fn live_workers(&self) -> usize {
        self.shared.live.load(Ordering::SeqCst)
    }

    /// `true` while the pool still accepts work.
    pub fn is_accepting(&self) -> bool {
        self.shared.accepting.load(Ordering::SeqCst)
    }

    /// Tasks waiting in the inbox right now (excludes the ones already on workers).
    pub fn queued(&self) -> usize {
        self.shared.inbox.lock().expect("lane inbox").len()
    }

    /// Submit `job` without waiting.
    ///
    /// `Err(SubmitError)` the moment the pool is stopped or its inbox is full — never a
    /// block, and never a silent drop. Backpressure has to be a *visible* answer the
    /// caller can render as 「重试」: an awaited submission would turn it into a hang the
    /// user reads as a dead click, and an unbounded queue would answer the last request
    /// after the user moved on.
    pub fn submit(&self, job: Job) -> Result<(), SubmitError> {
        if !self.is_accepting() {
            return Err(SubmitError::Stopped);
        }
        let mut inbox = self.shared.inbox.lock().expect("lane inbox");
        if inbox.len() >= self.queue_capacity {
            return Err(SubmitError::Full);
        }
        if !self.shared.accepting.load(Ordering::SeqCst) {
            // `stop` may have flipped the flag between the check above and this lock.
            return Err(SubmitError::Stopped);
        }
        inbox.push_back(job);
        self.shared.change.notify_one();
        Ok(())
    }

    /// Run `work` on the pool and block this thread for its answer.
    ///
    /// For callers that are already on a thread of their own (the watcher's callback, a
    /// startup restore, a background tick). Subject to the module-level invariant: a task
    /// that is itself running on a pool must not call this.
    pub fn run_blocking<T, F>(&self, work: F) -> Result<T, SubmitError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, crate::api::ApiError> + Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel();
        self.submit(Box::new(move || {
            // The receive side may have gone away if the caller gave up; there is
            // nothing to report to a caller that is no longer listening.
            let _ = tx.send(work());
        }))?;
        rx.recv()
            .map_err(|_| SubmitError::Lost)
            .and_then(|result| result.map_err(SubmitError::Failed))
    }

    /// Runs background work whose *answer* is discarded, which is why it can afford to be
    /// fire-and-forget where [`Self::submit`] would hide a failure.
    ///
    /// [`Self::run_blocking`] is the right call when somebody is waiting: it propagates the
    /// refusal, so the caller can say 「重试」. Background work has nobody waiting, and the
    /// refusals say opposite things about the one fact that matters — [`SubmitError::Full`]
    /// means the work was not done *this time*, [`SubmitError::Stopped`] means it never will
    /// be because the process is quitting. Only the second is worth a log line; recording a
    /// warning for every refusal at shutdown would fill the file this app's own diagnosis
    /// depends on (4.12.8) with lines that describe the quit rather than a fault. A dropped
    /// background refresh is also not a data problem: the next watcher tick, tab switch or
    /// explicit refresh recomputes it, which is exactly why the operation was background in
    /// the first place.
    pub fn run_background<F>(&self, work: F) -> Result<(), SubmitError>
    where
        F: FnOnce() + Send + 'static,
    {
        let result = self.submit(Box::new(work));
        if let Err(SubmitError::Stopped) = &result {
            tracing::debug!(
                lane = self.shared.lane.name(),
                "dropped background work: the process is quitting"
            );
        }
        result
    }

    /// Stop accepting. In-flight and already-queued work still runs; new submissions get
    /// [`SubmitError::Stopped`]. Idempotent and non-blocking.
    pub fn stop(&self) {
        self.shared.accepting.store(false, Ordering::SeqCst);
        self.shared.change.notify_all();
    }

    /// Wait until every worker has exited, or `limit` elapses. `true` if drained.
    ///
    /// For the process-exit path only — it blocks, which a UI thread must not do. The
    /// wait is a bounded poll on the live count rather than a `join`: a `Log` walk on a
    /// million-commit repository can outlast any sane quit timeout, and forcing the issue
    /// would mean abandoning a thread mid-git-call. When the limit expires the threads
    /// are left to the process exit, which is what the OS does anyway; the difference is
    /// that quitting stops depending on a scan finishing.
    pub fn wait_drained(&self, limit: std::time::Duration) -> bool {
        let started = std::time::Instant::now();
        loop {
            let live = self.shared.live.load(Ordering::SeqCst);
            if live == 0 {
                return true;
            }
            if started.elapsed() >= limit {
                tracing::warn!(
                    lane = self.shared.lane.name(),
                    "blocking executor still had {live} worker thread(s) after {:?}; leaving them to the process exit",
                    limit
                );
                return false;
            }
            std::thread::sleep(WAIT_DRAINED_POLL);
        }
    }
}

/// How often [`BlockingPool::wait_drained`] re-reads the live count.
///
/// A poll interval, not a deadline, so the only cost of a small value is a few extra
/// atomic reads while quitting. Two milliseconds is below the frame period the app itself
/// uses for event coalescing (4.12.3 「16ms 帧合并」), which makes it impossible for the
/// poll to be the slowest thing on the quit path; a larger value would make quitting
/// feel slower than the work that actually needs the time.
const WAIT_DRAINED_POLL: std::time::Duration = std::time::Duration::from_millis(2);

/// Why a submission was refused. Kept separate from [`crate::api::ApiError`] because
/// `submit` is also used by engine-internal callers that have their own error mapping,
/// and because the refusals deserve different sentences.
#[derive(Debug)]
pub enum SubmitError {
    /// The inbox is at capacity: too much work is already outstanding.
    Full,
    /// [`BlockingPool::stop`] has been called.
    Stopped,
    /// The task ran but nobody collected its answer (the caller stopped waiting).
    Lost,
    /// The task produced the engine's own error, carried through unchanged.
    Failed(crate::api::ApiError),
}

impl SubmitError {
    /// The refusal a UI-facing caller shows. `Full` and `Stopped` name the app's own
    /// queue rather than pretending the repository was at fault, and which code applies
    /// comes from the lane that refused, so the sentence matches the wait the user saw.
    pub fn to_api_error(self, lane: Lane) -> crate::api::ApiError {
        match self {
            SubmitError::Full | SubmitError::Stopped => match lane {
                Lane::Read => crate::api::ApiError::new(
                    crate::ports::E_READ_LANE_BUSY,
                    "error.read_lane_busy",
                ),
                Lane::Mutation => crate::api::ApiError::new(
                    crate::ports::E_WRITE_LANE_BUSY,
                    "error.write_lane_busy",
                ),
            },
            // The work ran and answered; this is the engine's verdict, not the lane's.
            SubmitError::Failed(error) => error,
            SubmitError::Lost => crate::api::ApiError::new("internal.join", "error.internal")
                .with_context("the caller stopped waiting before the git lane answered"),
        }
    }
}

/// One pool worker.
struct Worker {
    shared: Arc<PoolShared>,
}

impl Worker {
    fn spawn(
        shared: Arc<PoolShared>,
        lane: Lane,
        index: usize,
    ) -> std::io::Result<std::thread::JoinHandle<()>> {
        std::thread::Builder::new()
            .name(format!("{}-{index}", lane.name()))
            .spawn(move || Self { shared }.run())
    }

    fn run(&self) {
        loop {
            let job = match self.take() {
                Some(job) => job,
                None => break,
            };
            // A panic inside one task must not take the worker with it. `catch_unwind`
            // is what makes that true: the task's own thread continues, so the pool keeps
            // the width the design promised — which matters in both directions, because
            // spawning a replacement *on top of* a surviving worker would exceed
            // `min(4, 核数)` on every panic, and letting the thread die would strand the
            // inbox. Legal because the release profile does not set `panic = "abort"`.
            //
            // The panicked task's answer is dropped as the panic unwinds, so its caller
            // observes `internal.join` — the same answer a failed blocking join gave
            // before this module existed. Logging is what makes it findable.
            if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
                // The payload is what makes the panic findable: `panic` names the
                // panic site's own text (a `split_at` char-boundary message, say),
                // because the default hook's stderr output never reaches the app log.
                // Extraction is total — a payload that is neither `&str` nor `String`
                // degrades to a marker, never to a second panic here.
                let panic_message = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("<non-string panic payload>");
                tracing::error!(
                    lane = self.shared.lane.name(),
                    panic = panic_message,
                    "a blocking executor task panicked; the worker survives and its caller is answered with internal.join"
                );
            }
        }
        self.shared.live.fetch_sub(1, Ordering::SeqCst);
        // Wake [`BlockingPool::wait_drained`] a beat early instead of letting it sit out
        // its poll interval after the final exit.
        self.shared.change.notify_all();
    }

    /// Next job, or `None` when the pool is stopped and drained.
    fn take(&self) -> Option<Job> {
        let mut inbox = self.shared.inbox.lock().expect("lane inbox");
        loop {
            if let Some(job) = inbox.pop_front() {
                return Some(job);
            }
            if !self.shared.accepting.load(Ordering::SeqCst) {
                return None;
            }
            // Wait with a timeout rather than indefinitely, even though `stop` notifies:
            // a notify delivered while this thread happens to be between two
            // `wait_timeout` calls must not strand it.
            let (next, wait) = self
                .shared
                .change
                .wait_timeout(inbox, WORKER_IDLE_WAKE)
                .expect("lane inbox");
            inbox = next;
            if wait.timed_out() {
                continue;
            }
        }
    }
}

/// How often an idle worker re-checks the accepting flag. Same reasoning as
/// [`WAIT_DRAINED_POLL`], scaled to what a quit may take: two hundred milliseconds is
/// imperceptible against the operations these threads run (seconds, per DESIGN.md 3's
/// budgets) and bounds the shutdown delay at a value far below the quit budget, so the
/// flag can never be the reason a window feels slow to close.
const WORKER_IDLE_WAKE: std::time::Duration = std::time::Duration::from_millis(200);

/// The process-wide read pool (DESIGN.md 4.12.3 「全局读线程数 `min(4, 核数)`」).
pub fn read_lane() -> &'static BlockingPool {
    BlockingPool::read()
}

/// The process-wide mutation pool (DESIGN.md 4.12.3 「写并发：同一仓库 1，跨仓库可并行」).
pub fn mutation_lane() -> &'static BlockingPool {
    BlockingPool::mutation()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicI64;

    /// Width resolution *is* the clause, so the test reads the formula rather than a
    /// second hard-coded 4: on a 2-core machine the lane is 2, on an 8-core machine it is
    /// still 4, and on a machine that cannot report cores it is 1 — never 0, which is the
    /// configuration where work is accepted and never run.
    #[test]
    fn the_read_width_is_min_four_cores_floor_one() {
        let reported = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(0);
        let width = read_lane_width();
        assert!(
            width >= LANE_MIN_THREADS,
            "a pool of {width} threads accepts work that can never run"
        );
        assert!(
            width <= READ_LANE_MAX_THREADS,
            "the clause caps the read lane at {READ_LANE_MAX_THREADS}; got {width}"
        );
        if reported > 0 {
            assert_eq!(width, reported.min(READ_LANE_MAX_THREADS));
        }
        assert_eq!(Lane::Read.width(), width);
    }

    /// `with_width` clamps instead of building a dead pool or panicking, and both named
    /// pools carry the sizings their derivations argue for.
    #[test]
    fn pools_clamp_to_a_working_width_and_keep_their_documented_sizing() {
        let small = BlockingPool::with_width(Lane::Read, 0);
        assert_eq!(small.width(), LANE_MIN_THREADS);
        // A clamped pool is still a working pool, not a queue nothing drains.
        let counter = Arc::new(AtomicI64::new(0));
        let slot = counter.clone();
        small
            .submit(Box::new(move || {
                slot.fetch_add(1, Ordering::SeqCst);
            }))
            .expect("a clamped pool still takes work");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while counter.load(Ordering::SeqCst) == 0 && deadline.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        small.stop();

        let read = BlockingPool::new(Lane::Read);
        assert_eq!(read.queue_capacity(), READ_LANE_QUEUE_MAX_TASKS);
        let write = BlockingPool::new(Lane::Mutation);
        assert_eq!(write.width(), MUTATION_LANE_THREADS);
        assert_eq!(write.queue_capacity(), MUTATION_LANE_QUEUE_MAX_TASKS);
        // The two lanes must stay separate resources: one is latency-bound, the other is
        // long-running, and a shared pool is the starvation this split exists to prevent.
        assert_ne!(read.lane(), write.lane());
        read.stop();
        write.stop();
    }

    /// `run_blocking` carries both the value and the engine's own error back unchanged —
    /// the lane must not become a second error vocabulary.
    #[test]
    fn run_blocking_returns_the_works_answer_untouched() {
        let pool = BlockingPool::with_width(Lane::Read, 2);
        assert_eq!(
            pool.run_blocking(|| Ok::<i64, crate::api::ApiError>(7))
                .ok(),
            Some(7)
        );
        let failure = pool
            .run_blocking(|| Err::<i64, _>(crate::api::ApiError::new("x.one", "x.one")))
            .expect_err("the engine's error travels through");
        match failure {
            SubmitError::Failed(error) => assert_eq!(error.code, "x.one"),
            other => panic!("expected the engine's own error, got {other:?}"),
        }
        pool.stop();
    }

    /// The bounded inbox is the spec's 「mailbox 与事件通道有界」, and the refusal has to be
    /// a refusal rather than a hang: with the only worker parked on a latch, every
    /// further submission must come back `Full` immediately. Both lanes are checked
    /// because each has its own capacity constant and its own refusal sentence.
    #[test]
    fn a_full_inbox_refuses_instead_of_parking_the_caller() {
        for lane in [Lane::Read, Lane::Mutation] {
            let pool = BlockingPool::with_width(lane, 1);
            let (hold_tx, hold_rx) = std::sync::mpsc::channel::<()>();
            let (busy_tx, busy_rx) = std::sync::mpsc::channel::<()>();
            pool.submit(Box::new(move || {
                let _ = busy_tx.send(());
                let _ = hold_rx.recv();
            }))
            .expect("the first task takes the worker");
            busy_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("the worker started the blocking task");

            let capacity = pool.queue_capacity();
            let mut accepted = 0usize;
            let mut refusal = None;
            for _ in 0..(capacity + 4) {
                match pool.submit(Box::new(|| {})) {
                    Ok(()) => accepted += 1,
                    Err(error) => {
                        refusal = Some(error);
                        break;
                    }
                }
            }
            assert_eq!(
                accepted, capacity,
                "{:?}: the inbox must hold exactly its documented capacity",
                lane
            );
            assert_eq!(pool.queued(), capacity, "{:?}: queued count drifted", lane);
            assert!(
                matches!(refusal, Some(SubmitError::Full)),
                "{:?}: a submission past capacity must be refused, not queued",
                lane
            );

            let _ = hold_tx.send(());
            pool.stop();
            // After `stop`, even an empty inbox is refused: quitting must not keep
            // collecting work that will never be answered.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while pool.queued() > 0 && deadline.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert!(
                matches!(pool.submit(Box::new(|| {})), Err(SubmitError::Stopped)),
                "{:?}: a stopped pool must refuse",
                lane
            );
            assert!(
                pool.wait_drained(std::time::Duration::from_secs(5)),
                "{:?}: a drained pool must report drained",
                lane
            );
        }
    }

    /// Refusals must name the lane that refused, and only the busy/stopped states get a
    /// lane sentence: an engine error from the task itself must keep its own code, and a
    /// lost answer must stay `internal.join` (the contract every command had before this
    /// module, which the shell's `internal.join` handling depends on).
    #[test]
    fn refusals_name_their_lane_and_never_overwrite_the_engines_verdict() {
        let read = SubmitError::Full.to_api_error(Lane::Read);
        assert_eq!(read.code, crate::ports::E_READ_LANE_BUSY);
        assert_eq!(read.message_key, "error.read_lane_busy");
        let write = SubmitError::Stopped.to_api_error(Lane::Mutation);
        assert_eq!(write.code, crate::ports::E_WRITE_LANE_BUSY);
        assert_eq!(write.message_key, "error.write_lane_busy");

        let inner = SubmitError::Failed(crate::api::ApiError::new("E_EDIT_STALE", "edit.stale"))
            .to_api_error(Lane::Read);
        assert_eq!(inner.code, "E_EDIT_STALE");
        assert_eq!(inner.message_key, "edit.stale");

        let lost = SubmitError::Lost.to_api_error(Lane::Read);
        assert_eq!(lost.code, "internal.join");
        assert_eq!(lost.message_key, "error.internal");
    }

    /// A panicking task must neither shrink nor grow the pool. The panic is caught inside
    /// the worker loop, so the same threads keep serving; spawning a replacement would
    /// break `min(4, 核数)` on every panic, and letting the thread die would strand the
    /// inbox. Both failure modes are asserted against the live count.
    #[test]
    fn a_panicking_task_neither_shrinks_nor_grows_the_pool() {
        let pool = BlockingPool::with_width(Lane::Read, 2);
        let width = pool.width();
        assert_eq!(pool.live_workers(), width, "the pool starts at its promise");
        // Silence the default panic hook so the test log stays readable; the panic itself
        // is the thing under test.
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        for round in 0..4 {
            let counter = Arc::new(AtomicI64::new(0));
            let slot = counter.clone();
            pool.submit(Box::new(move || {
                slot.fetch_add(1, Ordering::SeqCst);
                panic!("synthetic lane panic {round}");
            }))
            .expect("the lane still accepts work");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while counter.load(Ordering::SeqCst) == 0 && deadline.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert_eq!(
                counter.load(Ordering::SeqCst),
                1,
                "round {round}: the panicking task never reached its panic"
            );
        }
        std::panic::set_hook(previous);
        assert_eq!(
            pool.live_workers(),
            width,
            "a panic must not change the pool width the design promises"
        );
        assert_eq!(
            pool.run_blocking(|| Ok::<&str, crate::api::ApiError>("still alive"))
                .ok(),
            Some("still alive"),
            "the pool must still have a working thread"
        );
        pool.stop();
    }

    /// Work runs in submission order, so the app's own ordering assumptions (a refresh
    /// issued after a stage sees the staged state when they are the same repository's
    /// only worker) hold. This is a property of a FIFO inbox, and nothing else in the
    /// module would notice if it became a stack.
    #[test]
    fn work_runs_in_submission_order() {
        let pool = BlockingPool::with_width(Lane::Read, 1);
        let order = Arc::new(Mutex::new(Vec::<usize>::new()));
        let (hold_tx, hold_rx) = std::sync::mpsc::channel::<()>();
        let (busy_tx, busy_rx) = std::sync::mpsc::channel::<()>();
        let parked = hold_rx;
        pool.submit(Box::new(move || {
            let _ = busy_tx.send(());
            let _ = parked.recv();
        }))
        .expect("the latch takes the worker");
        busy_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the latch is holding the only worker");
        for index in 0..8 {
            let slot = order.clone();
            pool.submit(Box::new(move || slot.lock().expect("order").push(index)))
                .expect("8 tasks fit in either lane's inbox");
        }
        let _ = hold_tx.send(());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while order.lock().expect("order").len() < 8 && deadline.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let seen = order.lock().expect("order").clone();
        assert_eq!(
            seen,
            (0..8).collect::<Vec<usize>>(),
            "the inbox must stay FIFO"
        );
        pool.stop();
    }
}
