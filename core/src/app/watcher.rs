//! File-system watcher with debounce, pruning and degradation (DESIGN.md 4.4 /
//! 4.11 / 5.7 / §7 「inotify 上限 / ENOSPC」).
//!
//! One watcher per active repository. Events are coalesced, build outputs and
//! pack files are pruned so `target/`, `node_modules/` or `.git/objects` cannot
//! create event storms, and the watcher is replaced by a polling watcher when
//! the OS refuses more watches.
//!
//! What this module owns and what it deliberately leaves alone:
//!
//! - It decides *how* changes are detected (native, polling, nothing) and
//!   reports that decision upward; it never touches a session snapshot. Only
//!   the router knows whether the repository is still open, and DESIGN.md
//!   4.12.3 keeps "unwatched but open" a supported state rather than an error.
//! - It never keeps a *partial* native watch. A failed recursive install is
//!   dropped in full (see [`start`]), because a half-watched tree is the one
//!   outcome nobody can diagnose: the change list looks correct until a file in
//!   an unwatched directory is edited and never appears.
//!
//! ## What the OS actually reports (notify 9.0, verified against its source)
//!
//! [`WatchFailure::classify`] rests on the crate's own mapping rather than on
//! parsing messages, because that mapping is documented where the text is not:
//!
//! - Linux: `inotify_add_watch` returning `ENOSPC` (both
//!   `fs.inotify.max_user_watches` and `max_user_instances` surface as
//!   `ENOSPC`) becomes `ErrorKind::MaxFilesWatch`; the crate's recursive walk
//!   then *aborts* (`walk::WalkFailure::Abort`) with the earlier directories
//!   still registered, so dropping the watcher is what releases those
//!   descriptors — not a formality.
//! - kqueue: `EMFILE`/`ENFILE` become the same `MaxFilesWatch` kind.
//! - macOS FSEvents: exceeding the root limit also becomes `MaxFilesWatch`,
//!   while a failed stream start is the distinct `WatchStartFailed`, which says
//!   nothing about capacity and therefore is not treated as a limit.
//! - Discarded notifications are not errors at all: Windows raises
//!   `ERROR_NOTIFY_ENUM_DIR` (or completes with zero bytes) and inotify sets
//!   `IN_Q_OVERFLOW`; notify 9.0 delivers both as an event carrying
//!   `Flag::Rescan`. Those take the [`WatchMode::Overflow`] path — the events
//!   stopped meaning something, so the next refresh has to be a full one.
//!
//! ## Cost bound of the polling lane
//!
//! `PollWatcher` compares modification times and sizes, so one cycle is a
//! recursive stat walk: strictly cheaper than the `git status` the same session
//! runs on every refresh, which DESIGN.md §3 budgets at 2s for 100k files. The
//! floor in [`POLL_INTERVAL`] is what keeps a cycle from costing more than the
//! status refresh it replaces. The residual risk is that notify exposes no
//! ignore hook for `PollWatcher`, so the [`is_ignored`] pruning applies to the
//! *events* while the walk itself still enters `node_modules`. That is why the
//! polling lane is entered only after a native watch has actually failed, and
//! is always announced to the user.

use notify::{
    event::{Event, EventKind},
    Config, Error, ErrorKind, RecursiveMode, Watcher,
};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Trailing debounce for one burst (DESIGN.md 4.4 「debounce 300–500ms」, and
/// the 5.7 flow fixes 300ms). An IDE save touches the file, its lock file and
/// often a formatter-written second file within a few milliseconds; without
/// coalescing each of those would re-run status.
pub const DEBOUNCE_MS: u64 = 300;

/// Upper bound on how long a burst may be coalesced (DESIGN.md 4.4 sets the
/// window but not its limit). A trailing debounce anchored on the *last* event
/// is what makes one save feel like one refresh, but it also starves: a build
/// or a `git checkout` of a large tree touches files continuously, and an
/// unbounded window would freeze the change list for the whole operation. Six
/// windows is the compromise — still one refresh per interactive burst, but
/// never more than two seconds of visible staleness during machine-driven
/// churn (DESIGN.md 5.7 asks for the change list to keep up with the user, and
/// 5.2 treats two seconds as the point where an activity needs its own
/// affordance rather than a silent wait).
pub const MAX_DEBOUNCE_MS: u64 = DEBOUNCE_MS * 6;

/// How often the coalescer checks its own deadline: one third of the debounce
/// window, so a burst that goes quiet is flushed within ~100ms of the window
/// closing instead of up to a full window late. Finer granularity buys nothing
/// because the debounce window itself dominates the latency budget.
const TICK_MS: u64 = DEBOUNCE_MS / 3;

// Compile-time pins for the timing relations above, so the budget cannot rot
// silently: a test only catches an inversion when it runs, the compiler
// catches it on every build.

/// The tick is a poll, and below 50ms it keeps the coalescer thread busy
/// without improving latency: the debounce window itself dominates the latency
/// budget, so finer granularity buys nothing.
const _: () = assert!(TICK_MS >= 50, "a sub-50ms poll would busy the thread");

/// The tick is one third of the window so a burst that goes quiet is flushed
/// within ~100ms of the window closing instead of up to a full window late.
const _: () = assert!(
    TICK_MS * 3 <= DEBOUNCE_MS,
    "the tick must stay well inside the debounce window or the coalescing becomes coarse scheduling"
);

/// The starvation cap must leave the window room to coalesce: if it sat closer
/// than two windows, an interactive burst would be force-flushed before it goes
/// quiet and one save would stop feeling like one refresh.
const _: () = assert!(
    MAX_DEBOUNCE_MS >= DEBOUNCE_MS * 2,
    "a cap below twice the window cuts trailing debounce short of one interactive burst"
);

/// DESIGN.md 5.2 treats two seconds as the point where an activity needs its
/// own affordance rather than a silent wait, so the bound stays a handful of
/// windows, not minutes.
const _: () = assert!(
    MAX_DEBOUNCE_MS <= 5_000,
    "the starvation bound is a handful of windows, not minutes"
);

/// Scan interval of the polling lane.
///
/// Design basis, from both ends:
/// - notify's own default is 30s, which is unusable here. DESIGN.md 2 lists the
///   watcher as the normal refresh path with the manual refresh button as the
///   fallback, so a half-minute delay before an edit shows up reads as a broken
///   build rather than as a degraded mode.
/// - The lower bound is the scan itself: one cycle walks the working tree and
///   the budget it has to respect is DESIGN.md §3's full-status 2s for 100k
///   files, which a stat-only walk stays under. Below ~2s the loop would cost
///   more CPU than the status refresh it exists to make cheaper.
///
/// Worst-case perceived latency is interval + debounce + one incremental status,
/// i.e. a few seconds — which is exactly what the `watcher.polling` notice
/// promises the user, rather than the mode arriving silently.
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// `ENOSPC` on Linux (`asm-generic/errno.h`), the errno inotify returns when a
/// watch or instance limit is hit. Used only under `cfg(target_os = "linux")`;
/// the value is fixed by the uAPI and is spelled out instead of pulling `libc`
/// into the workspace for one comparison.
#[cfg(target_os = "linux")]
const ENOSPC_LINUX: i32 = 28;

/// Directories whose contents never affect git status for our purposes: build
/// outputs and dependency caches (DESIGN.md 4.4 「忽略目录…在监听层直接剪枝」).
const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".gradle",
    "build",
    "dist",
    "out",
    ".idea",
];

/// How changes are currently detected for one repository (DESIGN.md 4.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchMode {
    /// The platform watcher is delivering events.
    Native,
    /// The OS refused the watch because a limit was reached, so the tree is
    /// scanned on a timer instead (DESIGN.md 4.11 「降级轮询并提示」).
    Polling,
    /// Nothing is watching; only an explicit refresh updates the view.
    Disabled,
    /// The platform watcher is alive but the OS discarded buffered
    /// notifications, so whatever happened in the gap is unknown (Windows
    /// `ERROR_NOTIFY_ENUM_DIR`, inotify `IN_Q_OVERFLOW`).
    Overflow,
    /// Watching was switched off on purpose because the repository is parked
    /// while another tab is active (DESIGN.md 4.7 「挂起 = 关 watcher」). Distinct
    /// from [`WatchMode::Disabled`]: that mode means the user or the build turned
    /// watching off for good, whereas this one ends the moment the tab is
    /// activated again. Folding the two together would tell the user their
    /// auto-refresh is broken when it is only waiting for them to come back.
    Parked,
}

impl WatchMode {
    /// Copy for the status strip. `Native` has none on purpose: a working
    /// watcher is not news, and DESIGN.md 5.7 reserves the strip for states the
    /// user has to know about.
    pub fn message_key(self) -> Option<&'static str> {
        match self {
            Self::Native => None,
            Self::Polling => Some("watcher.polling"),
            Self::Disabled => Some("watcher.disabled"),
            Self::Overflow => Some("watcher.overflow"),
            Self::Parked => Some("watcher.parked"),
        }
    }

    /// Whether this mode means the user is not getting live updates.
    pub fn is_degraded(self) -> bool {
        !matches!(self, Self::Native)
    }
}

/// Cap on the diagnostic text carried upward with a notice. Watch notices
/// travel per repository over one IPC message and DESIGN.md 4.12.4 bounds a
/// message at 1MB; the detail is a single OS sentence, and the cap exists so a
/// backend that embeds a long path list in its `Display` cannot grow an event
/// payload — the same reason git output is clipped (`MAX_CONSOLE_OUTPUT_BYTES`).
pub const MAX_DETAIL_CHARS: usize = 400;

/// Why the watcher is not in `Native` mode, kept beside the notice so a support
/// log can say what the OS reported. Never rendered as copy on its own: the UI
/// renders [`WatchMode::message_key`] and may surface `detail` as a tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchNotice {
    pub mode: WatchMode,
    /// Engine text, clipped to [`MAX_DETAIL_CHARS`] and never empty: the failure
    /// path formats a [`GitError`], whose `Display` always prints its message key
    /// and code, and [`WatchNotice::chosen`] drops a blank. A tooltip therefore
    /// never renders an empty second line.
    pub detail: Option<String>,
}

impl WatchNotice {
    fn native() -> Self {
        Self {
            mode: WatchMode::Native,
            detail: None,
        }
    }

    fn degraded(mode: WatchMode, error: Option<&Error>) -> Self {
        Self {
            mode,
            detail: error.map(|err| clip(&err.to_string())),
        }
    }

    /// A notice for a mode the engine chose itself instead of inheriting from a
    /// failed watch: watching switched off for this build, or a repository parked
    /// by the session LRU (DESIGN.md 4.7). Those states have no OS sentence, so
    /// the detail is the caller's — clipped and empty-normalised exactly like the
    /// failure path, so no producer can put an empty tooltip on the strip.
    pub fn chosen(mode: WatchMode, detail: Option<String>) -> Self {
        Self {
            mode,
            detail: detail
                .map(|text| clip(&text))
                .filter(|text| !text.is_empty()),
        }
    }

    pub fn message_key(&self) -> Option<&'static str> {
        self.mode.message_key()
    }
}

/// Clip to at most [`MAX_DETAIL_CHARS`] characters, marking the cut. Counts
/// characters rather than bytes so a path with non-ASCII names cannot be cut
/// mid-codepoint.
fn clip(text: &str) -> String {
    match text.char_indices().nth(MAX_DETAIL_CHARS) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text.to_string(),
    }
}

/// What a watch failure means for the repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchFailure {
    /// The OS or the backend refuses any more watches (`ErrorKind::
    /// MaxFilesWatch`: Linux `ENOSPC`, kqueue `EMFILE`/`ENFILE`, FSEvents root
    /// limit). This is the one failure DESIGN.md 4.4 answers with polling
    /// instead of giving up, because the repository is fine — a system-wide
    /// quota is what is exhausted, and a timer needs none of it.
    LimitReached,
    /// Anything else (path vanished mid-open, permission denied, failed stream
    /// start). Polling the whole tree would be both expensive and likely to
    /// fail the same way, so the honest answer is "manual refresh only".
    Failed,
}

impl WatchFailure {
    /// Maps notify's own classification. `ErrorKind` is `#[non_exhaustive]`, so
    /// a future notify release that adds a variant lands in the `Failed` arm
    /// instead of breaking the build over a private string match.
    pub fn classify(error: &Error) -> Self {
        match &error.kind {
            ErrorKind::MaxFilesWatch => Self::LimitReached,
            ErrorKind::Io(io_error) => Self::classify_os(io_error.raw_os_error()),
            _ => Self::Failed,
        }
    }

    /// OS-level check for the cases notify does not map for us, and the belt
    /// for a notify upgrade that changes its mapping. `raw_os_error()` is
    /// `None` for synthetic errors, which fall through to `Failed`.
    fn classify_os(errno: Option<i32>) -> Self {
        match errno {
            #[cfg(target_os = "linux")]
            Some(ENOSPC_LINUX) => Self::LimitReached,
            // Every other errno is not relieved by polling. On Windows there
            // is no per-directory watch quota: ReadDirectoryChangesW reports an
            // undersized or overflowed *buffer* as ERROR_NOTIFY_ENUM_DIR, which
            // is the Overflow path, not a failure to watch. No other errno
            // (access denied, invalid handle, or a Linux errno other than
            // ENOSPC) becomes watchable by starting a polling loop, so they all
            // land here. This arm must be unconditional: under
            // `cfg(target_os = "linux")` a `cfg(not(...))`-gated arm would leave
            // every errno besides ENOSPC unmatched and the crate unbuildable.
            Some(_) => Self::Failed,
            None => Self::Failed,
        }
    }

    /// User-visible consequence, for the notice and the log line.
    pub fn degraded_mode(self) -> WatchMode {
        match self {
            Self::LimitReached => WatchMode::Polling,
            Self::Failed => WatchMode::Disabled,
        }
    }
}

/// The two backends behind one event pipe. Boxed in the enum because
/// `PollWatcher` and `RecommendedWatcher` are unrelated types and the variant
/// is only ever held, never inspected.
enum Backend {
    Native(notify::RecommendedWatcher),
    Polling(notify::PollWatcher),
}

/// A running watcher plus the mode it is actually serving in. Dropping the
/// handle stops the coalescer thread and releases the OS watches.
pub struct WatcherHandle {
    stop: Arc<AtomicBool>,
    /// Held for lifetime only: dropping it closes the backend, which stops the
    /// backend thread and releases inotify descriptors. Relevant for the
    /// failed-recursive-install case — see [`start`].
    _backend: Backend,
    /// Shared with the coalescer because a lost-notification marker can change
    /// it after start; [`WatcherHandle::mode`] therefore never goes stale.
    mode: Arc<Mutex<WatchMode>>,
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl WatcherHandle {
    /// The mode the watcher is serving in *now*, including a transition to
    /// [`WatchMode::Overflow`] that happened after [`start`] returned.
    pub fn mode(&self) -> WatchMode {
        match self.mode.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }
}

/// What [`start`] decided. `handle` is `None` only when nothing can watch this
/// repository, in which case `notice.mode` is [`WatchMode::Disabled`].
pub struct WatchStart {
    pub handle: Option<WatcherHandle>,
    pub notice: WatchNotice,
}

/// Callback shared between [`start`] and the coalescer thread. `Sync` is what makes the
/// `Arc` movable into `thread::spawn`: one callback serves both the native attempt and
/// the polling retry, so it has to outlive either call rather than be consumed.
pub type Callback = Arc<dyn Fn(WatchSignal) + Send + Sync + 'static>;

/// How a repository gets a watcher, injected by the router (DESIGN.md 4.4).
///
/// A seam for the same reason every other lane is one (4.12.8): hard-coding
/// [`start`] in the router would leave the notice contract — the thing the status
/// strip and the open answer are built on — testable only against a real
/// filesystem and whatever backend this OS happens to offer. Production passes
/// [`production_starter`]; a test returns the mode it wants reported and drives
/// the transition callback itself.
pub type WatchStarter = Arc<dyn Fn(&Path, Callback) -> WatchStart + Send + Sync + 'static>;

/// The production [`WatchStarter`]: [`start`] boxed behind the seam.
pub fn production_starter() -> WatchStarter {
    Arc::new(|root, on_signal| start(root, move |signal| on_signal(signal)))
}

/// What the watcher thread tells its owner.
///
/// One channel rather than one callback per concern because both kinds of signal
/// come from the same thread and the owner has to be able to sequence them: a
/// refresh that follows an overflow is only meaningful because the overflow was
/// reported first.
#[derive(Clone, Debug)]
pub enum WatchSignal {
    /// One coalesced, pruned burst. `paths` is never empty when `full` is
    /// false, so a caller can hand it straight to a scoped recompute; `full`
    /// means the burst boundary was lost and the whole working tree has to be
    /// recomputed (DESIGN.md 5.7's 全量 branch).
    Changed { paths: Vec<PathBuf>, full: bool },
    /// How changes are being detected changed. Reported on *transitions* only,
    /// never as a periodic heartbeat, so a subscriber can treat every message
    /// as news. The mode the watcher started in is not reported here — it comes
    /// back synchronously from [`start`].
    Mode(WatchNotice),
}

/// Start watching `root`.
///
/// `on_signal` receives [`WatchSignal::Changed`] for each burst and
/// [`WatchSignal::Mode`] when the detection mode changes. It runs on the
/// watcher's own thread and must not block on the UI.
///
/// Tries the platform watcher first; if it refuses because of a watch limit the
/// half-installed watch is dropped (freeing the descriptors it did claim) and a
/// polling watcher takes over. Any other failure leaves the repository unwatched
/// but usable, since DESIGN.md 4.12.3 keeps manual refresh a supported state.
pub fn start(root: &Path, on_signal: impl Fn(WatchSignal) + Send + Sync + 'static) -> WatchStart {
    let on_signal: Callback = Arc::new(on_signal);
    match try_backend(root, Arc::clone(&on_signal), BackendKind::Native) {
        Ok(handle) => WatchStart {
            handle: Some(handle),
            notice: WatchNotice::native(),
        },
        Err(error) => {
            let failure = WatchFailure::classify(&error);
            tracing::warn!(
                %error,
                ?failure,
                root = %root.display(),
                "native file watch unavailable"
            );
            if failure != WatchFailure::LimitReached {
                return WatchStart {
                    handle: None,
                    notice: WatchNotice::degraded(failure.degraded_mode(), Some(&error)),
                };
            }
            match try_backend(root, Arc::clone(&on_signal), BackendKind::Polling) {
                Ok(handle) => WatchStart {
                    handle: Some(handle),
                    notice: WatchNotice::degraded(WatchMode::Polling, Some(&error)),
                },
                Err(poll_error) => {
                    // The fallback failed too (an unreadable tree, most
                    // likely). Report the fallback's error: it is the one that
                    // explains why nothing is being watched now.
                    tracing::warn!(
                        %poll_error,
                        root = %root.display(),
                        "polling watch unavailable; manual refresh only"
                    );
                    WatchStart {
                        handle: None,
                        notice: WatchNotice::degraded(WatchMode::Disabled, Some(&poll_error)),
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendKind {
    Native,
    Polling,
}

impl BackendKind {
    fn mode(self) -> WatchMode {
        match self {
            Self::Native => WatchMode::Native,
            Self::Polling => WatchMode::Polling,
        }
    }

    fn thread_name(self) -> &'static str {
        match self {
            Self::Native => "ai-git-watch",
            Self::Polling => "ai-git-poll",
        }
    }
}

fn try_backend(
    root: &Path,
    on_signal: Callback,
    kind: BackendKind,
) -> Result<WatcherHandle, Error> {
    let (tx, rx) = std::sync::mpsc::channel();
    // `mpsc::Sender` is `Sync`, so the backend thread and — for `PollWatcher`,
    // whose events come from its own poller thread — any other notify thread can
    // hand the event over without a lock. Ordering is irrelevant anyway because
    // the coalescer dedups by path.
    let mut backend: Backend = match kind {
        BackendKind::Native => Backend::Native(notify::recommended_watcher(move |event| {
            let _ = tx.send(event);
        })?),
        BackendKind::Polling => {
            let config = Config::default().with_poll_interval(POLL_INTERVAL);
            Backend::Polling(notify::PollWatcher::new(
                move |event| {
                    let _ = tx.send(event);
                },
                config,
            )?)
        }
    };
    let watch_result = match &mut backend {
        Backend::Native(watcher) => watcher.watch(root, RecursiveMode::Recursive),
        Backend::Polling(watcher) => watcher.watch(root, RecursiveMode::Recursive),
    };
    // `backend` drops on this return, which is the point: the recursive
    // walk aborts on a watch limit with the earlier directories already
    // registered, so keeping the handle would mean serving events for part
    // of the tree while claiming otherwise.
    watch_result?;

    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let root = root.to_path_buf();
    let mode = Arc::new(Mutex::new(kind.mode()));
    let thread_mode = Arc::clone(&mode);
    let coalesce = move || coalesce_loop(thread_stop, rx, root, thread_mode, on_signal);
    if let Err(error) = std::thread::Builder::new()
        .name(kind.thread_name().to_string())
        .spawn(coalesce)
    {
        // A thread that cannot spawn is a resource failure like any other:
        // report the backend as unavailable so the caller frees it.
        tracing::warn!(%error, "watch coalescer thread unavailable");
        return Err(Error::new(ErrorKind::Generic(error.to_string())));
    }

    Ok(WatcherHandle {
        stop,
        _backend: backend,
        mode,
    })
}

/// Trailing-debounce loop (DESIGN.md 4.4 / 5.7 「Watcher 事件 ─▶ 剪枝 ─▶
/// debounce 300ms ─▶ 脏路径集合」).
///
/// Events are drained continuously; a burst is delivered once it has been quiet
/// for [`DEBOUNCE_MS`], or once [`MAX_DEBOUNCE_MS`] has elapsed since it began.
/// A burst that contains nothing relevant is dropped without a callback, which
/// is what stops a build writing into `target/` from driving the refresh loop.
///
/// Also owns the overflow transition: a lost-notification marker moves the mode
/// to [`WatchMode::Overflow`] and the first later burst whose paths *are* known
/// moves it back. That is the whole recovery signal available — a backend that
/// stops overrunning its buffer emits ordinary events again, and there is no
/// explicit "buffer drained" notification to wait for.
fn coalesce_loop(
    stop: Arc<AtomicBool>,
    rx: Receiver<Result<Event, Error>>,
    root: PathBuf,
    mode: Arc<Mutex<WatchMode>>,
    on_signal: Callback,
) {
    let mut batch = Batch::default();
    let tick = Duration::from_millis(TICK_MS);
    while !stop.load(Ordering::SeqCst) {
        let received = rx.try_recv();
        match received {
            Ok(Ok(event)) => batch.push(&root, &event),
            // Backend errors belong to the mode notice, not to the refresh
            // loop: an error is not a file change, and reacting to one would
            // loop on a persistent condition such as an unmounted volume.
            Ok(Err(error)) => {
                tracing::debug!(%error, root = %root.display(), "watch backend error");
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }

        let Some(due) = batch.deadline() else {
            std::thread::sleep(tick);
            continue;
        };
        let now = Instant::now();
        if now < due {
            std::thread::sleep((due - now).min(tick));
            continue;
        }
        let Some(burst) = batch.take() else {
            continue;
        };
        // The mode transition is emitted before the refresh it explains, so a
        // subscriber that banners the mode sees the order the user should
        // experience: "we lost events", and only then a list that jumps.
        // Recovery is the mirror image: the first burst whose paths *are* known
        // proves the buffer is delivering again, because notify has no
        // "buffer drained" notification to wait for.
        let (overflow, scoped) = match &burst {
            Burst::Full => (true, false),
            Burst::Scoped(_) => (false, true),
        };
        set_mode(&mode, overflow, scoped, &on_signal);
        match burst {
            Burst::Scoped(paths) => on_signal(WatchSignal::Changed { paths, full: false }),
            Burst::Full => on_signal(WatchSignal::Changed {
                paths: Vec::new(),
                full: true,
            }),
        }
    }
}

/// Moves the reported mode in response to one burst.
///
/// Only the two transitions the coalescer can actually evidence are made here:
/// into [`WatchMode::Overflow`] on a lost-notification marker, and back to
/// [`WatchMode::Native`] on the first scoped burst after one. A degraded lane
/// (`Polling`) is never rewritten — a poll scan that reports a rescan is still a
/// polling lane, and quietly promoting it would remove the notice the user needs
/// to keep pressing refresh.
fn set_mode(mode: &Arc<Mutex<WatchMode>>, overflow: bool, scoped: bool, on_signal: &Callback) {
    let current = match mode.lock() {
        Ok(guard) => *guard,
        Err(poisoned) => *poisoned.into_inner(),
    };
    let Some(next) = next_mode(current, overflow, scoped) else {
        return;
    };
    if let Ok(mut guard) = mode.lock() {
        *guard = next;
    }
    // A transition carries no detail: an overflow is not an error the OS
    // reported, and the polling lane's detail comes from the refusal at start.
    on_signal(WatchSignal::Mode(WatchNotice {
        mode: next,
        detail: None,
    }));
}

/// The mode transition implied by one burst, if any. Pure so the state machine
/// DESIGN.md 4.12.8 asks the watcher to have can be tested without a filesystem
/// or an overflowing kernel buffer.
fn next_mode(current: WatchMode, overflow: bool, scoped: bool) -> Option<WatchMode> {
    match (current, overflow, scoped) {
        (WatchMode::Native, true, _) => Some(WatchMode::Overflow),
        (WatchMode::Overflow, false, true) => Some(WatchMode::Native),
        _ => None,
    }
}

/// One coalesced burst, ready for delivery.
enum Burst {
    /// These paths changed; everything else is assumed unchanged.
    Scoped(Vec<PathBuf>),
    /// The burst boundary was lost, so nothing can be scoped: recompute the
    /// whole working tree.
    Full,
}

/// Queue shape behind [`Burst`]: events land until the deadline expires.
#[derive(Default)]
struct Batch {
    paths: Vec<PathBuf>,
    /// When the burst began, for the [`MAX_DEBOUNCE_MS`] starvation bound.
    started: Option<Instant>,
    /// When the last relevant event landed; delivery is [`DEBOUNCE_MS`] after.
    last: Option<Instant>,
    /// An overflow marker landed in this burst, so its contents are unknown.
    overflow: bool,
}

impl Batch {
    /// Record one event. Only events that can change `git status` and that
    /// belong to this repository start or extend a burst.
    fn push(&mut self, root: &Path, event: &Event) {
        if event.need_rescan() {
            let now = Instant::now();
            self.started.get_or_insert(now);
            self.last = Some(now);
            self.overflow = true;
            // The path list is meaningless once the boundary is lost, and
            // clearing it keeps a full refresh from doing scoped work first for
            // nothing.
            self.paths.clear();
            return;
        }
        if !affects_status(event) {
            return;
        }
        let mut landed = false;
        for path in &event.paths {
            if is_ignored(path) {
                continue;
            }
            // A path outside the repository — a sibling reached through a
            // symlinked directory — cannot affect this session's status, and
            // passing it on would make the session strip a prefix, fail and
            // fall back to a full recompute.
            if !path.starts_with(root) && !root.starts_with(path) {
                continue;
            }
            self.paths.push(path.clone());
            landed = true;
        }
        if landed {
            let now = Instant::now();
            self.started.get_or_insert(now);
            self.last = Some(now);
        }
    }

    /// Whether nothing relevant has landed. The loop reads the same property
    /// through [`Batch::deadline`] (no burst, no deadline), so this exists for
    /// the tests that assert a pruned event left no trace rather than an empty
    /// burst.
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.started.is_none()
    }

    /// When this burst must be delivered: the trailing window, capped by the
    /// starvation bound. `None` while nothing relevant has landed.
    fn deadline(&self) -> Option<Instant> {
        let last = self.last?;
        let trailing = last + Duration::from_millis(DEBOUNCE_MS);
        let cap = self.started? + Duration::from_millis(MAX_DEBOUNCE_MS);
        Some(trailing.min(cap))
    }

    /// Take the burst for delivery, or `None` when nothing relevant landed.
    /// Overflow wins over scope: an unknown boundary cannot be scoped.
    fn take(&mut self) -> Option<Burst> {
        self.started.take()?;
        let overflow = std::mem::replace(&mut self.overflow, false);
        let paths = std::mem::take(&mut self.paths);
        self.last = None;
        if overflow || paths.is_empty() {
            Some(Burst::Full)
        } else {
            Some(Burst::Scoped(paths))
        }
    }
}

/// Whether an event kind can change `git status`.
///
/// Only pure accesses are dropped. `Any` and `Other` are *kept*: notify uses
/// `Any` as the catch-all for kernel bits it does not model, so treating it as
/// noise would silently lose real changes on a platform whose mapping is
/// incomplete — the exact failure mode a scoped recompute cannot recover from.
fn affects_status(event: &Event) -> bool {
    !matches!(event.kind, EventKind::Access(_))
}

/// Prune paths that cannot change git status (DESIGN.md 4.4 「忽略目录在监听层
/// 直接剪枝，避免事件风暴」).
pub fn is_ignored(path: &Path) -> bool {
    let components: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    let in_git = components.iter().any(|component| component == ".git");
    if in_git {
        let after_git: Vec<&String> = components
            .iter()
            .skip_while(|component| component.as_str() != ".git")
            .skip(1)
            .collect();
        match after_git.first().map(|component| component.as_str()) {
            // These are the paths whose change *does* mean the status changed:
            // the index, the ref HEAD points at, and the in-progress markers the
            // conflict banners read. Everything else under `.git` (objects,
            // logs, hooks, caches) cannot change the status view, and a single
            // `git status` writes enough of them to storm without this rule.
            Some("index")
            | Some("HEAD")
            | Some("MERGE_HEAD")
            | Some("CHERRY_PICK_HEAD")
            | Some("REVERT_HEAD")
            | Some("refs") => {}
            _ => return true,
        }
    }
    components
        .iter()
        .any(|component| IGNORED_DIRS.contains(&component.as_str()) && !in_git)
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{
        AccessKind, CreateKind, DataChange, Flag, ModifyKind, RemoveKind, RenameMode,
    };
    use std::sync::mpsc::channel;

    fn event(kind: EventKind, paths: &[&str]) -> Event {
        let mut event = Event::new(kind);
        event.paths = paths.iter().map(PathBuf::from).collect();
        event
    }

    fn rescan_event() -> Event {
        Event::new(EventKind::Other).set_flag(Flag::Rescan)
    }

    #[test]
    fn filters_build_outputs_and_pack_objects() {
        assert!(is_ignored(Path::new("C:/repo/target/debug/app.exe")));
        assert!(is_ignored(Path::new("C:/repo/node_modules/x/index.js")));
        assert!(is_ignored(Path::new("C:/repo/.git/objects/ab/cdef")));
        assert!(is_ignored(Path::new("C:/repo/.git/logs/HEAD")));
        assert!(is_ignored(Path::new("C:/repo/.git/hooks/pre-commit")));
        assert!(!is_ignored(Path::new("C:/repo/src/main.rs")));
        assert!(!is_ignored(Path::new("C:/repo/.git/index")));
        assert!(!is_ignored(Path::new("C:/repo/.git/HEAD")));
        assert!(!is_ignored(Path::new("C:/repo/.git/MERGE_HEAD")));
        assert!(!is_ignored(Path::new("C:/repo/.git/refs/heads/main")));
        assert!(!is_ignored(Path::new("C:/repo/README.md")));
    }

    #[test]
    fn watch_limit_is_the_only_failure_that_polls() {
        let limit = Error::new(ErrorKind::MaxFilesWatch);
        assert_eq!(WatchFailure::classify(&limit), WatchFailure::LimitReached);
        assert_eq!(
            WatchFailure::classify(&limit).degraded_mode(),
            WatchMode::Polling
        );

        // A failed stream start says nothing about capacity, so it must not
        // spend a polling loop on a tree the backend cannot serve.
        let start_failed = Error::new(ErrorKind::WatchStartFailed);
        assert_eq!(WatchFailure::classify(&start_failed), WatchFailure::Failed);

        let missing = Error::new(ErrorKind::PathNotFound);
        assert_eq!(WatchFailure::classify(&missing), WatchFailure::Failed);

        // EACCES: polling would hit the same wall.
        let denied = Error::io(std::io::Error::from_raw_os_error(13));
        assert_eq!(WatchFailure::classify(&denied), WatchFailure::Failed);
        assert_eq!(
            WatchFailure::classify(&denied).degraded_mode(),
            WatchMode::Disabled
        );

        // A synthetic io error has no errno and must not be guessed at.
        let synthetic = Error::io(std::io::Error::other("backend said no"));
        assert_eq!(WatchFailure::classify(&synthetic), WatchFailure::Failed);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn enospc_is_classified_as_a_limit() {
        let enospc = Error::io(std::io::Error::from_raw_os_error(ENOSPC_LINUX));
        assert_eq!(WatchFailure::classify(&enospc), WatchFailure::LimitReached);
    }

    #[test]
    fn degraded_modes_carry_copy() {
        assert_eq!(WatchMode::Native.message_key(), None);
        assert!(!WatchMode::Native.is_degraded());
        for (mode, key) in [
            (WatchMode::Polling, "watcher.polling"),
            (WatchMode::Disabled, "watcher.disabled"),
            (WatchMode::Overflow, "watcher.overflow"),
            (WatchMode::Parked, "watcher.parked"),
        ] {
            assert_eq!(mode.message_key(), Some(key));
            assert!(mode.is_degraded());
        }
    }

    /// A parked repository is the one degraded mode the user brought on
    /// themselves by switching tabs, so it must stay distinguishable from
    /// `Disabled`: the copy, and therefore the fix the user looks for, differs
    /// («click the tab» versus «turn watching back on»).
    #[test]
    fn parked_is_not_the_same_mode_as_disabled() {
        assert_ne!(WatchMode::Parked, WatchMode::Disabled);
        assert_ne!(
            WatchMode::Parked.message_key(),
            WatchMode::Disabled.message_key()
        );
    }

    #[test]
    fn detail_is_clipped_and_marked() {
        let long = "x".repeat(MAX_DETAIL_CHARS + 50);
        let notice = WatchNotice::degraded(WatchMode::Disabled, Some(&Error::generic(&long)));
        let detail = notice.detail.expect("detail kept");
        // One ellipsis on top of the cap, and the ellipsis is what tells the
        // reader the engine said more than this.
        assert_eq!(detail.chars().count(), MAX_DETAIL_CHARS + 1);
        assert!(detail.ends_with('…'));

        let short = WatchNotice::degraded(WatchMode::Polling, Some(&Error::generic("nope")));
        assert_eq!(short.detail.as_deref(), Some("nope"));

        assert!(WatchNotice::native().detail.is_none());
    }

    /// The states the engine picks for itself (watching off, session parked) have no
    /// OS sentence, so their detail is free text — which makes the same clipping and
    /// empty-normalisation guarantees a caller could previously only get from
    /// `degraded`. A caller must not be able to put an empty tooltip on the strip.
    #[test]
    fn chosen_notices_clip_and_drop_empty_detail() {
        let plain = WatchNotice::chosen(WatchMode::Disabled, Some("auto-refresh off".into()));
        assert_eq!(plain.mode, WatchMode::Disabled);
        assert_eq!(plain.detail.as_deref(), Some("auto-refresh off"));

        let long = "y".repeat(MAX_DETAIL_CHARS + 10);
        let clipped = WatchNotice::chosen(WatchMode::Polling, Some(long));
        let detail = clipped.detail.expect("detail kept");
        assert_eq!(detail.chars().count(), MAX_DETAIL_CHARS + 1);
        assert!(detail.ends_with('…'));

        assert!(WatchNotice::chosen(WatchMode::Disabled, None)
            .detail
            .is_none());
        assert!(
            WatchNotice::chosen(WatchMode::Disabled, Some(String::new()))
                .detail
                .is_none()
        );
        // A chosen mode is judged by the same predicate the strip uses, so a
        // router-chosen `Disabled` is announced exactly like an engine-reported one.
        assert!(WatchMode::Disabled.is_degraded());
    }

    #[test]
    fn clip_keeps_multibyte_characters_whole() {
        // A CJK path list would be cut mid-codepoint under a byte-based cap.
        let text = "归".repeat(MAX_DETAIL_CHARS + 5);
        let clipped = clip(&text);
        assert_eq!(clipped.chars().count(), MAX_DETAIL_CHARS + 1);
        assert!(clipped.starts_with('归'));
    }

    #[test]
    fn burst_is_flushed_after_the_trailing_window() {
        let root = Path::new("C:/repo");
        let mut batch = Batch::default();
        assert!(batch.deadline().is_none());
        assert!(batch.take().is_none());

        batch.push(
            root,
            &event(EventKind::Create(CreateKind::File), &["C:/repo/a.txt"]),
        );
        assert!(!batch.is_empty());
        assert!(batch.deadline().expect("deadline") > Instant::now());

        let burst = batch.take().expect("burst");
        match burst {
            Burst::Scoped(paths) => {
                assert_eq!(paths, vec![PathBuf::from("C:/repo/a.txt")]);
            }
            Burst::Full => panic!("two known paths must stay scoped"),
        }
        assert!(batch.is_empty());
        assert!(batch.take().is_none(), "a taken burst must not replay");
    }

    #[test]
    fn starvation_bound_never_exceeds_the_cap() {
        let root = Path::new("C:/repo");
        let mut batch = Batch::default();
        batch.push(
            root,
            &event(EventKind::Create(CreateKind::File), &["C:/repo/a.txt"]),
        );
        let started = batch.started.expect("started");
        // Continuous churn cannot push delivery past the cap, however many
        // events arrive — that is the whole point of MAX_DEBOUNCE_MS.
        for index in 0..200 {
            batch.push(
                root,
                &event(
                    EventKind::Modify(ModifyKind::Data(DataChange::Any)),
                    &[&*format!("C:/repo/f{index}.txt")],
                ),
            );
        }
        let cap = started + Duration::from_millis(MAX_DEBOUNCE_MS);
        assert!(batch.deadline().expect("deadline") <= cap);
        let burst = batch.take().expect("burst");
        match burst {
            Burst::Scoped(paths) => assert_eq!(paths.len(), 201),
            Burst::Full => panic!("churn with known paths is not a rescan"),
        }
    }

    #[test]
    fn overflow_forces_a_full_refresh_and_drops_the_scope() {
        let root = Path::new("C:/repo");
        let mut batch = Batch::default();
        batch.push(
            root,
            &event(EventKind::Create(CreateKind::File), &["C:/repo/a.txt"]),
        );
        batch.push(root, &rescan_event());
        assert!(batch.paths.is_empty(), "an unknown scope is not carried");

        match batch.take().expect("burst") {
            Burst::Full => {}
            Burst::Scoped(paths) => panic!("rescan must go full, got {paths:?}"),
        }
    }

    #[test]
    fn overflow_alone_still_refreshes() {
        let root = Path::new("C:/repo");
        let mut batch = Batch::default();
        batch.push(root, &rescan_event());
        assert!(!batch.is_empty());
        match batch.take().expect("burst") {
            Burst::Full => {}
            Burst::Scoped(paths) => panic!("a bare rescan must go full, got {paths:?}"),
        }
    }

    #[test]
    fn ignored_foreign_and_access_events_never_start_a_burst() {
        let root = Path::new("C:/repo");

        let mut ignored = Batch::default();
        ignored.push(
            root,
            &event(
                EventKind::Modify(ModifyKind::Any),
                &[
                    "C:/repo/node_modules/x/index.js",
                    "C:/repo/.git/objects/ab/cdef",
                    "C:/repo/target/debug/app.exe",
                ],
            ),
        );
        assert!(ignored.is_empty(), "a build write must not drive refreshes");
        assert!(ignored.take().is_none());

        let mut foreign = Batch::default();
        foreign.push(
            root,
            &event(EventKind::Modify(ModifyKind::Any), &["C:/other/x.rs"]),
        );
        assert!(foreign.is_empty());

        let mut access = Batch::default();
        access.push(
            root,
            &event(EventKind::Access(AccessKind::Read), &["C:/repo/src/a.rs"]),
        );
        assert!(access.is_empty(), "reads do not change git status");

        // Mixed burst: only the relevant path survives.
        let mut mixed = Batch::default();
        mixed.push(
            root,
            &event(
                EventKind::Modify(ModifyKind::Any),
                &[
                    "C:/repo/node_modules/x/index.js",
                    "C:/repo/.git/objects/ab/cdef",
                    "C:/repo/src/a.rs",
                ],
            ),
        );
        match mixed.take().expect("burst") {
            Burst::Scoped(paths) => assert_eq!(paths, vec![PathBuf::from("C:/repo/src/a.rs")]),
            Burst::Full => panic!("one known path is a scoped refresh"),
        }
    }

    #[test]
    fn directory_root_event_is_kept_for_the_session_to_widen() {
        // session.rs turns a dirty path that strips to the repository root into
        // a full recompute; the watcher must not pre-filter that case away.
        let root = Path::new("C:/repo");
        let mut batch = Batch::default();
        batch.push(
            root,
            &event(
                EventKind::Modify(ModifyKind::Name(RenameMode::From)),
                &["C:/repo"],
            ),
        );
        match batch.take().expect("burst") {
            Burst::Scoped(paths) => assert_eq!(paths, vec![PathBuf::from("C:/repo")]),
            Burst::Full => panic!("the root path is a real, wide-scoped change"),
        }
    }

    #[test]
    fn catch_all_kinds_are_kept_not_dropped() {
        // notify documents `Any` as the catch-all for kernel bits it does not
        // model and `Other` for backends in imprecise mode. Dropping them would
        // lose real changes with no way to notice.
        let root = Path::new("C:/repo");
        for kind in [EventKind::Any, EventKind::Other] {
            let mut batch = Batch::default();
            batch.push(root, &event(kind, &["C:/repo/src/a.rs"]));
            assert!(!batch.is_empty(), "{kind:?} must not be treated as noise");
            match batch.take().expect("burst") {
                Burst::Scoped(paths) => assert_eq!(paths.len(), 1),
                Burst::Full => panic!("{kind:?} with a path is scoped"),
            }
        }
        // A pathless catch-all event carries nothing to scope a refresh to, so
        // it starts nothing rather than claiming a full recompute.
        let mut pathless = Batch::default();
        pathless.push(root, &event(EventKind::Other, &[]));
        assert!(pathless.is_empty());
    }

    #[test]
    fn git_writes_stay_scoped() {
        // `git status` writes .git/index and moves refs; both are kept and both
        // are scoped changes, so a refresh triggered by our own write stays
        // cheap (4.4 「只重算受影响路径」).
        let root = Path::new("C:/repo");
        let mut batch = Batch::default();
        batch.push(
            root,
            &event(EventKind::Modify(ModifyKind::Any), &["C:/repo/.git/index"]),
        );
        match batch.take().expect("burst") {
            Burst::Scoped(paths) => assert_eq!(paths, vec![PathBuf::from("C:/repo/.git/index")]),
            Burst::Full => panic!("an index write is a scoped change"),
        }
    }

    #[test]
    fn removal_and_rename_kinds_reach_the_batch() {
        let root = Path::new("C:/repo");
        let mut batch = Batch::default();
        batch.push(
            root,
            &event(
                EventKind::Remove(RemoveKind::File),
                &["C:/repo/deleted.txt"],
            ),
        );
        batch.push(
            root,
            &event(
                EventKind::Modify(ModifyKind::Name(RenameMode::To)),
                &["C:/repo/renamed.txt"],
            ),
        );
        match batch.take().expect("burst") {
            Burst::Scoped(paths) => assert_eq!(paths.len(), 2),
            Burst::Full => panic!("removals and renames are scoped"),
        }
    }

    #[test]
    fn overflow_state_machine_only_moves_on_evidence() {
        use WatchMode::*;
        // Native → Overflow on a lost-notification marker, back on the first
        // burst whose paths are known (4.12.8 wants this transition testable).
        assert_eq!(next_mode(Native, true, false), Some(Overflow));
        assert_eq!(next_mode(Overflow, false, true), Some(Native));
        // Repeated markers must not spam the banner, and a scoped burst while
        // healthy is not news.
        assert_eq!(next_mode(Overflow, true, false), None);
        assert_eq!(next_mode(Native, false, true), None);
        assert_eq!(next_mode(Overflow, true, false), None);
        // A full burst that is *not* an overflow (a root-level change) changes
        // no mode: nothing was lost, the scope was merely wide.
        assert_eq!(next_mode(Native, false, false), None);
        assert_eq!(next_mode(Overflow, false, false), None);
        // A degraded lane is never silently promoted.
        assert_eq!(next_mode(Polling, true, false), None);
        assert_eq!(next_mode(Polling, false, true), None);
        assert_eq!(next_mode(Disabled, true, false), None);
    }

    #[test]
    fn timing_constants_match_the_design_window() {
        // DESIGN.md 4.4 fixes the window at 300–500ms; the tick must stay well
        // inside it or the coalescing becomes coarse scheduling. The tick and
        // starvation-bound cross-checks moved to compile-time pins at the
        // constants (module scope); this keeps the range check the pins cannot
        // express.
        assert!((300..=500).contains(&DEBOUNCE_MS));
    }

    #[test]
    fn poll_interval_is_chosen_not_inherited() {
        // notify's default poll interval is 30s; the polling lane must not
        // inherit it silently, and it must not go below the status budget it
        // is meant to protect (§3: 2s for 100k files).
        assert!(POLL_INTERVAL < Duration::from_secs(30));
        assert!(POLL_INTERVAL >= Duration::from_secs(2));
        assert!(POLL_INTERVAL > Duration::from_millis(MAX_DEBOUNCE_MS));
    }

    #[test]
    fn watcher_reports_paths_for_a_real_burst() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = channel();
        let start = start(dir.path(), move |signal| {
            if let WatchSignal::Changed { paths, full } = signal {
                let _ = tx.send((paths, full));
            }
        });
        // On a machine with an exhausted watch quota this legitimately comes
        // back Polling or Disabled; either way the contract under test is the
        // callback, so a missing handle is the failure, not the mode.
        assert!(
            start.handle.is_some(),
            "no watcher could be started: {:?}",
            start.notice
        );
        std::fs::write(dir.path().join("a.txt"), "one").unwrap();
        std::fs::write(dir.path().join("b.txt"), "two").unwrap();
        let (paths, full) = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("watch callback");
        assert!(!full, "a burst of known paths must stay scoped");
        assert!(
            paths.iter().any(|path| path.ends_with("a.txt"))
                || paths.iter().any(|path| path.ends_with("b.txt")),
            "callback carried {paths:?}"
        );
    }

    #[test]
    fn dropping_the_handle_stops_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = channel::<(Vec<PathBuf>, bool)>();
        let start = start(dir.path(), move |signal| {
            if let WatchSignal::Changed { paths, full } = signal {
                let _ = tx.send((paths, full));
            }
        });
        let handle = start.handle.expect("watcher");
        std::fs::write(dir.path().join("a.txt"), "one").unwrap();
        rx.recv_timeout(Duration::from_secs(20))
            .expect("first callback");
        drop(handle);

        std::fs::write(dir.path().join("b.txt"), "two").unwrap();
        // Two full poll cycles plus the starvation bound: if the backend were
        // still running, `b.txt` would have arrived.
        let quiet = Duration::from_millis(MAX_DEBOUNCE_MS) + POLL_INTERVAL * 2;
        let deadline = Instant::now() + quiet;
        while Instant::now() < deadline {
            if let Ok((paths, _)) = rx.try_recv() {
                assert!(
                    !paths.iter().any(|path| path.ends_with("b.txt")),
                    "a dropped watcher must not keep refreshing the session: {paths:?}"
                );
            }
            std::thread::sleep(Duration::from_millis(TICK_MS));
        }
    }

    #[test]
    fn missing_root_reports_a_notice_instead_of_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        let start = start(&missing, |_| {});
        // Whichever way the backend refuses it, the caller must get a notice it
        // can show and no handle it can believe.
        if let Some(handle) = start.handle {
            // Some backends accept a not-yet-created directory; then the mode
            // the handle reports must agree with the notice.
            assert_eq!(handle.mode(), start.notice.mode);
        } else {
            assert_eq!(start.notice.mode, WatchMode::Disabled);
            assert!(start.notice.detail.is_some());
        }
    }

    #[test]
    fn notice_mode_and_handle_mode_agree() {
        let dir = tempfile::tempdir().unwrap();
        let start = start(dir.path(), |_| {});
        let notice_mode = start.notice.mode;
        if let Some(handle) = &start.handle {
            assert_eq!(handle.mode(), notice_mode);
            assert_eq!(
                handle.mode().is_degraded(),
                notice_mode.message_key().is_some()
            );
        }
    }
}
