use crate::api::advanced::JobStatusDto;
use crate::api::advanced::{
    BlameDto, CloneResultDto, CommitListDto, CommitTemplateDto, ConflictContentDto,
    CredentialInputDto, DropChangesDto, FetchResultDto, GitOpStateDto, MergeOutcomeDto, OkDto,
    PatchPreviewDto, PatchRequestDto, PullOptionsDto, PullResultDto, PushOptionsDto, PushResultDto,
    RebaseStateDto, RebaseTodoDto, ReflogDto, RemoteDto, RemoteListDto, ResetModeDto, StashListDto,
    UndoEligibilityDto, UndoHistoryDto, UndoRecordDto, UndoStateDto,
};
use crate::api::{
    ApiError, BranchTreeDto, CheckoutOutcomeDto, CommitAndPushResultDto, CommitDetailDto,
    CommitResultDto, FileDiffDto, IgnoreResultDto, IgnoredListDto, LogFilterDto, LogFrontierDto,
    LogPageDto, OpenRepositoryResultDto, RecentMessagesDto, RepoCommand, RollbackResultDto,
    ShellEvent, Snapshot, SnapshotNotice, StashApplyOutcomeDto, StashShowDto, TabLifecycleDto,
    TabStateDto, TabsStateDto, WatchModeDto, WatchNoticeDto, WatchStatusEvent,
};
use crate::app::executors::BlockingPool;
use crate::app::frames::serialize_error;
use crate::app::jobs::{Cancelled, JobHandle, JobManager};
use crate::app::oplog::{Oplog, RefSnapshot, UndoEligibility, UndoKind, UndoRecord};
use crate::app::session::RepoSession;
use crate::app::snapshot_cache::SnapshotCache;
use crate::app::watcher::{WatchNotice, WatchStarter, WatcherHandle};
use crate::app::{
    CloneFactory, DetectorFactory, LfsFactory, ReadFactory, ReadFallbackFactory, SubmoduleFactory,
    SyncFactory, WorktreeFactory, WriteFactory,
};
use crate::domain::ids::{RepoId, RepoPath};
use crate::domain::protected::{
    ProtectedBranches, ProtectedRefusal, ProtectedScope, ProtectionLayer,
};
use crate::domain::state::RepoSessionState;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The cap and its eviction policy have exactly one home —
/// [`suspension`](crate::app::suspension) — so the router holds a ledger rather
/// than a second constant. Re-exported here because the shell's window budget
/// (`src-tauri/src/cmdline.rs::MAX_EXTRA_WINDOWS`) reads the capacity through
/// this path, and two definitions drifting apart is precisely the failure
/// DESIGN.md 4.7's single tab cap exists to prevent.
pub use crate::app::suspension::{Admission, SuspensionLedger, MAX_OPEN_REPOS};

type EventSink = Arc<dyn Fn(ShellEvent) + Send + Sync>;

pub struct RepoRouter {
    /// Registry of open sessions. The lock guards the *map*, never a session's work:
    /// each session is reached through its own `Mutex`, so a long operation in one
    /// repository (a rebase, a fetch, a 100k-file status) cannot stall a reader of
    /// another (DESIGN.md 4.12.3 「跨仓库并发」 and 4.7 「不同仓库可并行」). Holding
    /// one lock across an action was the earlier shape and it silently made the whole
    /// app single-threaded — the second repository's tab froze while the first was
    /// working, which is exactly the multi-repository case 4.7 exists to serve.
    ///
    /// The registry guard is never held while another lock is taken, and a session guard
    /// is never held across a registry or ledger call, so this lock cannot propagate
    /// contention to any other subsystem.
    sessions: Mutex<HashMap<RepoId, Arc<Mutex<RepoSession>>>>,
    /// One snapshot-generation counter per repository, handed to every session that
    /// serves it and *not* dropped when a session closes.
    ///
    /// The UI keeps one snapshot per repository and drops any event whose generation
    /// is lower than what it already painted, so the numbers must stay ordered for
    /// the repository rather than for whichever session is serving it. DESIGN 4.7's
    /// LRU eviction can close a tab while one of its commands is still running —
    /// that freedom is exactly what DESIGN 4.12.3 「跨仓库并发」 asks for — so a
    /// session-local counter lets a late snapshot from the closed session arrive with
    /// a number above the reopened one, after which every legitimate event is
    /// discarded as stale and the tab freezes on dead data with no error shown. One
    /// never-reset cell per repository makes emission order and event order the same
    /// statement again.
    ///
    /// The entry therefore outlives the session on purpose. The set is bounded by the
    /// repositories one process has opened — a few dozen keys of eight bytes each —
    /// and it is released with the process, which is also the only moment the counter
    /// legitimately restarts.
    generations: Mutex<HashMap<RepoId, Arc<Mutex<u64>>>>,
    /// The last snapshot published per open repository (DESIGN 4.6 「写期间新读请求可
    /// 取消重发，不阻塞 UI」). `fetch_snapshot` answers a pinned repository from here
    /// without touching the session mutex a long job holds; `close` prunes. Unlike
    /// [`Self::generations`], entries die with the repository: the cell mirrors session
    /// state, so keeping it past `close` would only age a snapshot nothing can advance.
    published: Mutex<crate::app::published::PublishedSnapshots>,
    read_factory: ReadFactory,
    read_fallback_factory: Option<ReadFallbackFactory>,
    write_factory: WriteFactory,
    sync_factory: SyncFactory,
    detector_factory: DetectorFactory,
    clone_factory: Option<CloneFactory>,
    /// Worktree registry lane (2.9.2). Optional for the reason on
    /// [`WorktreeFactory`]: with no factory, the panel says the capability is
    /// unavailable instead of listing zero worktrees.
    worktree_factory: Option<WorktreeFactory>,
    /// Submodule mutation lane (2.9.2). Optional for the reason on
    /// [`SubmoduleFactory`]: a mutation with no lane must answer
    /// `submodule.unavailable`, never "done".
    submodule_factory: Option<SubmoduleFactory>,
    /// Git LFS lane (2.10.4). Optional for the reason on [`LfsFactory`]: git-lfs is a
    /// separate binary and routinely absent. Unlike the two lanes above, a missing LFS
    /// factory costs the *whole* panel rather than its actions, because the availability
    /// probe, tracked set, object cache and head reads all live on this lane — see
    /// [`crate::app::session::RepoSession::lfs_lane`].
    lfs_factory: Option<LfsFactory>,
    /// Event sinks, behind an `Arc` so a [`JobHandle`](crate::app::jobs::JobHandle) can
    /// publish its own progress updates without holding a borrow of the router: a job out
    /// lives in the operation's stack frame, not in the router's.
    listeners: Arc<Mutex<Vec<EventSink>>>,
    cache: Option<SnapshotCache>,
    watchers: Mutex<HashMap<RepoId, WatcherHandle>>,
    /// Latest watcher notice per repository, including for repositories whose
    /// watcher could not start. Kept beside `watchers` rather than inside
    /// `RepoSession` because the watcher is the router's resource — it is
    /// started by `open` and dropped by `close`, and a session that never made
    /// it into `sessions` still needs somewhere to record why it is unwatched.
    watch_notices: Mutex<HashMap<RepoId, WatchNotice>>,
    /// Watching is enabled exactly when this is `Some`, and the value decides how a
    /// repository is watched. One cell rather than a flag plus a factory: a flag that
    /// names no starter can only mean "use the real one", which would hide the
    /// production dependency behind a boolean and leave the notice contract
    /// untestable (DESIGN.md 4.12.8).
    watch_starter: Option<WatchStarter>,
    /// The single capacity authority (DESIGN.md 4.7). `open` asks it for an
    /// [`Admission`] instead of comparing `sessions.len()` to a constant, the
    /// job lane pins/unpins it around every job (4.12.3: a running job has a
    /// mailbox and a cancellation token but no way to resume elsewhere, so its
    /// repository is unevictable), and tab activation drives suspend/resume
    /// (DESIGN.md's state diagram: `Active ──切走标签──▶ Suspended`).
    ///
    /// Lock order: no path holds this lock and the sessions lock at the same time any
    /// more. `open` used to consult both views under one guard, which is what forced the
    /// documented `sessions → ledger` nesting; splitting the registry lock from the
    /// session lock moved the ledger calls out to unguarded code, so the two are now
    /// independent and `open` closes the resulting race by re-checking under the
    /// registry lock instead.
    ledger: Mutex<SuspensionLedger>,
    /// Which repository the user is looking at, if any. DESIGN 4.7 「任一时刻只有
    /// 1 个 Active」: the tab that activation names becomes `Active`, the tab it
    /// leaves becomes `Suspended`, and a router without this cell could not tell
    /// the two apart because a Suspended session stays in `sessions`.
    /// `None` until the first `activate_tab`; opens that predate shell
    /// activation stay Active, which is what `open` has always meant.
    active: Mutex<Option<RepoId>>,
    protected: Mutex<ProtectedBranches>,
    /// Per-repository protection lists (2.13.1 作用域, `repositories.*.protectedBranches`).
    ///
    /// A second layer over `protected` rather than a per-session copy, matching the
    /// credential policy's reasoning above: the settings page saves one document that
    /// must apply to the already-open tabs, so the answer is one store per layer.
    /// Present key = that repository is answered by its own list *only*, which is what
    /// lets a user un-protect `main` in one repository while it stays protected
    /// everywhere else; an absent key falls through to the global list.
    protected_overrides: Mutex<HashMap<RepoId, ProtectedBranches>>,
    jobs: JobManager,
    /// Per-job record of every child process the engine spawned (DESIGN.md 4.12.8, D90).
    ///
    /// One ledger for the whole router rather than one per session: a trace is keyed by
    /// *job*, and a job outlives no session but is armed across whichever lane it happens
    /// to use, so a per-session store would either re-key on a job the session never owned
    /// or lose the trace when a repository tab closes. `TraceRegistry` enforces its own
    /// process-wide byte ceiling, which is only meaningful if there is exactly one of them.
    ///
    /// Cloned-cheap (`Arc` inside), so the async job closures capture it without a lifetime.
    traces: crate::domain::trace::TraceRegistry,
    oplog: Option<Mutex<OplogStore>>,
    /// Repositories with an interactive rebase this router started and has not
    /// seen end, each carrying the ref state from before that rebase
    /// (DESIGN.md 2.9.4, [`UndoKind::Rebase`]).
    ///
    /// # Why the payload travels here
    ///
    /// A rebase that stops on a conflict moves HEAD — it detaches at the
    /// first upstream commit while the branch ref stays put (measured on git
    /// 2.56.0.windows.2, `.tmp/rebaseundo/probe.log` case 2) — so a record
    /// taken at that stop would see `before != after`, pass the
    /// [`record_undo`] skip, and hand undo a paused mid-sequence state that
    /// `restore_refs` must never replay onto a live sequencer. And when
    /// `rebase_continue`/`rebase_skip` finally finishes, the undo record must
    /// restore the state from before the *whole* rebase — not from before the
    /// last chunk. So the start lane parks its `before` snapshot here instead
    /// of recording, and the completing step spends it on the single
    /// [`UndoKind::Rebase`] record.
    ///
    /// # Why a router cell rather than a sequencer probe
    ///
    /// The session lane cannot answer "is a rebase running from the oplog
    /// snapshot" — refs-only eligibility cannot tell "rebase finished" from
    /// "rebase paused on a conflict whose detached HEAD happens to match". The
    /// undo lane closes that gap with a cheap [`RepoSession::rebase_state`]
    /// probe; this map is the payload carrier and the ownership record ("this
    /// process started it"), not the guard itself. Rebases not started here (an
    /// external `git rebase -i`, or a start before an app restart) simply have
    /// no entry, and their completion records nothing — an honest missing undo
    /// beats a fabricated one.
    pending_rebase: Mutex<HashMap<RepoId, PendingRebase>>,
    last_fetch: Mutex<HashMap<RepoId, i64>>,
    auto_fetch_minutes: Mutex<Option<u32>>,
    trusted: Mutex<HashSet<RepoId>>,
    /// The process-wide 「运行 Git 提交钩子」 policy (2.11.2 「Git hooks 开关」).
    ///
    /// A [`HookPolicy`](crate::domain::hooks::HookPolicy) cell rather than the
    /// `AtomicBool` this field used to be, because the switch stopped being the router's
    /// alone to answer: the spawn sites live in the write lane, three helper calls below
    /// the entry point that knows whether *this* request said 「本次不运行」. The cell is
    /// the shared handle — [`Self::set_run_hooks`] writes the setting half, the lanes read
    /// it at spawn time, and [`RepoSession::scope_hook_intent`]
    /// (`core/src/app/session.rs`) declares the per-request half for the operation in
    /// flight. Keeping a plain bool here as well would put a second authority over one
    /// setting, which is the drift this type exists to prevent.
    ///
    /// Process-wide, like the other settings cells around it: `settings.git.run_hooks` is
    /// one switch, and a per-repository hook policy would contradict its own label. The
    /// trust audit (2.13.2) stays the gate on *whether* this repository may execute
    /// anything at all; this cell decides only whether hooks run when something is spawned.
    hooks: crate::domain::hooks::HookPolicy,
    /// The process-wide 「Git 文件监听」 policy (DESIGN.md 4.4 「结合 git 自身的
    /// `core.fsmonitor` / untracked cache」), same shape and same reason as the hooks
    /// cell above: the consumer is a spawn site inside the read lane, not the entry
    /// point, so the answer travels as a shared handle rather than as an argument.
    ///
    /// Not the [`Self::watchers`] map, and not to be read as a cousin of it. This field
    /// is git's own watcher (a `git fsmonitor--daemon` child process the read lane asks
    /// for); `watchers` is this app's directory watch that decides *when* to re-run a
    /// status. One makes each run cheaper, the other decides how often it runs, and
    /// either works with the other switched off — which is why they are two fields with
    /// two names rather than one setting the user has to reason about twice.
    ///
    /// Process-wide because the setting is one switch (`settings.git.file_watch`) and
    /// because the thing it asks for is a background process per repository — a
    /// per-repository answer would be invisible in the UI and unpredictable in the
    /// process list. The repository-level fact (does *this* repository answer the
    /// watcher query at all) is deliberately not stored here; it lives in the
    /// lane's [`CapabilityCell`](crate::domain::watchlane::CapabilityCell) because only
    /// the lane that spawns git can observe it.
    file_watch: crate::domain::watchlane::WatchPolicy,
    /// Global commit-signing switch (`settings.git.sign_commits`, DESIGN.md 2.13.1
    /// 「Git: 签名」), with the same resolution rule as the hooks cell above: a per-commit
    /// `sign: Some(_)` always wins over this cell.
    ///
    /// It stays a plain `AtomicBool` where hooks grew into a
    /// [`crate::domain::hooks::HookPolicy`], and the difference is worth stating because it is the
    /// test for whether the next settings cell needs the same treatment. Hooks needed a
    /// shared cell because the consumer is a *spawn site* inside the write lane, three
    /// helper calls below the entry point that knows the request's answer — an argument
    /// cannot reach it. Signing has no such site: the only spawn that signs is the
    /// `commit-tree -S` lane, and it takes the resolved bool from the request it was handed.
    /// So the fill in [`Self::effective_commit_options`] is the whole story there, and a
    /// policy cell would be machinery with nothing to feed.
    ///
    /// Default `false`, matching the settings default: signing by default would make
    /// every commit fail in every repository that has no signing key configured, so
    /// the safe default is the one that keeps the common path working (the same
    /// reasoning `settings::defaults_match_design_baseline` records).
    sign_commits: AtomicBool,
    /// The CRLF guard switch (`settings.behavior.crlf_guard`, 2.10.5 「相同；设置可
    /// 关闭」), kept as the setting's own three states rather than flattened to a bool.
    ///
    /// `Mutex<Option<bool>>` rather than an `AtomicU8` encoding of the same three
    /// values because the setting's shape *is* `Option<bool>` and `auto_fetch_minutes`
    /// above already establishes the pattern for an optional settings cell; encoding
    /// `None`/`Some(false)`/`Some(true)` as 0/1/2 would put a second vocabulary in
    /// charge of a value the settings document owns, and every use would need a
    /// comment explaining which number means what.
    ///
    /// `None` means "follow the repository's own configuration" — including its
    /// unusable values, which then report as
    /// [`crate::api::EolAssessmentDto::Unusable`] instead of being masked.
    crlf_guard: Mutex<Option<bool>>,
    /// The disk-space advisory switch (`settings.behavior.space_guard`, D119).
    ///
    /// [`AtomicBool`](std::sync::atomic::AtomicBool) like its other one-value neighbours
    /// (`sign_commits`) rather than a `Mutex<Option<bool>>` like the one above: the setting
    /// has two states, not three, because no repository-side git key exists for a volume's
    /// free space. (The hooks switch above is the counter-example: it looks like a bool and
    /// is not, because a per-request answer also has to reach the spawn site.)
    ///
    /// Default `true`, matching the settings default — the guard's failure costs one
    /// click on a dialog that commits on the primary button, while the failure it
    /// guards against is a commit that dies partway with a half-written object store.
    /// `main.rs` applies the persisted setting before any repository can be assessed.
    space_guard: AtomicBool,
    /// The process-wide credential policy (settings.git.credential_mode, 2.13.1).
    ///
    /// One cell for every repository rather than one per session because the setting is
    /// global: flipping it must take effect on the already-open tabs too, and with a
    /// shared cell that is one store rather than a rebuild of each sync lane. A
    /// per-repository override is a registered P2 gap (DESIGN.md 2.13.1) and would add a
    /// second layer of cells here, not replace this one.
    credential_policy: crate::domain::credentials::PolicyCell,
    /// Session-scoped credentials, keyed by repository and target (settings.git
    /// .credential_mode = Session, DESIGN.md 2.11.1 「本次不保存」).
    ///
    /// Lives on the router rather than inside a session so that a retry after a failed
    /// push can read what the user just typed without re-opening anything, while `close`
    /// drops the repository's entries: closing the tab is the closest thing this app has
    /// to a "done with this repository" gesture, and a secret still sitting in RAM after
    /// that gesture would be the opposite of what "不保存" promises. Re-opening therefore
    /// costs one re-entry, which is the cheaper of the two failures.
    credential_store: Arc<Mutex<crate::domain::credentials::SessionCredentialStore>>,
    /// Answers over 「单条消息上限 1MB」 that the host parked for the UI to pull in pieces
    /// (DESIGN.md 4.10, [`crate::app::frames::FrameVault`]).
    ///
    /// Owned here rather than held by the shell beside the router, for one reason: the event
    /// that proves a parked answer is dead is this router's [`Self::close`], and a store the
    /// closer has to remember to notify is a store that leaks whenever a close path forgets.
    /// Two of the three closes are internal already — the LRU victim inside [`Self::open`] and
    /// the one inside [`Self::set_ledger_capacity`] — so a shell-side reap would be provably
    /// incomplete, and a leak in this store is invisible until memory is gone.
    ///
    /// `Arc` because the host hands it to the chunk-pull commands, which answer from the shell's
    /// own thread pool: a chunk read takes the vault's lock and nothing else, so a large diff
    /// stays readable while its repository's status pass is running on the session lane.
    frames: Arc<crate::app::frames::FrameVault>,
    /// The process-wide diff answer cache (DESIGN.md 4.12.7 「Diff 缓存 | 内存 | LRU」).
    ///
    /// One instance for every session, held here for the same reason
    /// [`Self::frames`] is: the row is a total budget, and the only event that proves
    /// a repository's entries are dead is this router's [`Self::close`] — two of the
    /// three closes are internal (the LRU victim in [`Self::open`] and the one in
    /// [`Self::set_ledger_capacity`]), so an owner outside the closer could not reap
    /// them completely.
    ///
    /// Unlike the frame vault this one *is* reachable from a command on its own
    /// merits (every diff read), which is why the shell is given it through
    /// [`Self::diff_cache`] only for status reporting and never a release handle.
    diff_cache: Arc<crate::app::side::DiffCache>,
}

struct OplogStore {
    path: PathBuf,
    oplog: Oplog,
    loaded: bool,
}

/// An interactive rebase started through this router whose end has not been
/// observed yet; the payload and lifecycle are documented at
/// [`RepoRouter::pending_rebase`].
struct PendingRebase {
    before: RefSnapshot,
    summary: Option<String>,
}

impl OplogStore {
    fn ensure_loaded(&mut self) {
        if !self.loaded {
            self.oplog = Oplog::load(&self.path, now_ms()).unwrap_or_default();
            self.loaded = true;
        }
    }
}

/// Holds one ledger slot unevictable for the lifetime of a job (DESIGN.md 4.12.3).
///
/// A guard rather than a pin/unpin pair at the call sites: the release half of a
/// pair only runs if the code reaches the end, and the operations being protected
/// here are the ones that spawn child processes and read the network — precisely
/// where a panic or an early `?` is plausible. A slot that stays pinned forever
/// would be silently unevictable, which is the failure mode the cap exists to
/// avoid, so the release belongs to the type system instead of to discipline.
///
/// Takes and releases the ledger lock without holding anything else, which is what keeps
/// a job's pin/unpin out of the router's lock ordering entirely.
struct JobPin<'a> {
    ledger: &'a Mutex<SuspensionLedger>,
    repo_id: RepoId,
}

impl<'a> JobPin<'a> {
    fn new(ledger: &'a Mutex<SuspensionLedger>, repo_id: RepoId) -> Self {
        if let Ok(mut guard) = ledger.lock() {
            guard.pin(&repo_id);
        }
        Self { ledger, repo_id }
    }
}

impl Drop for JobPin<'_> {
    fn drop(&mut self) {
        // A poisoned ledger still has to lose the pin, hence `into_inner`: the
        // ledger holds only counters and flags, so its state after a panic is
        // inconsistent at worst in recency order — far cheaper than a permanent pin.
        let Ok(mut guard) = self.ledger.lock() else {
            return;
        };
        guard.release_pin(&self.repo_id);
    }
}

impl RepoRouter {
    pub fn new(
        read_factory: ReadFactory,
        write_factory: WriteFactory,
        sync_factory: SyncFactory,
        detector_factory: DetectorFactory,
    ) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            generations: Mutex::new(HashMap::new()),
            published: Mutex::new(crate::app::published::PublishedSnapshots::default()),
            read_factory,
            read_fallback_factory: None,
            write_factory,
            sync_factory,
            detector_factory,
            clone_factory: None,
            worktree_factory: None,
            submodule_factory: None,
            lfs_factory: None,
            listeners: Arc::new(Mutex::new(Vec::new())),
            cache: None,
            watchers: Mutex::new(HashMap::new()),
            watch_notices: Mutex::new(HashMap::new()),
            watch_starter: None,
            ledger: Mutex::new(SuspensionLedger::new()),
            active: Mutex::new(None),
            protected: Mutex::new(ProtectedBranches::default()),
            protected_overrides: Mutex::new(HashMap::new()),
            jobs: JobManager::new(),
            traces: crate::domain::trace::TraceRegistry::new(),
            oplog: None,
            pending_rebase: Mutex::new(HashMap::new()),
            last_fetch: Mutex::new(HashMap::new()),
            auto_fetch_minutes: Mutex::new(None),
            trusted: Mutex::new(HashSet::new()),
            hooks: crate::domain::hooks::HookPolicy::with_settings_default(),
            // Baseline only, like the hooks cell: `main.rs` applies the persisted
            // setting before the first repository can be opened. The version floor is
            // deliberately *not* consulted here — the router outlives
            // `settings.git.git_path`, every lane shares one `GitProgram` handle, and a
            // cached answer about a since-replaced executable is the exact staleness
            // `WatchPolicy::status_env_for` exists to avoid. The panel reads the
            // effective state through the probe command instead.
            file_watch: crate::domain::watchlane::WatchPolicy::with_settings_default(),
            // `false` until the settings document says otherwise (see the field doc):
            // an unsigned-by-default commit is the only shape that works in a
            // repository whose user has never set up a signing key.
            sign_commits: AtomicBool::new(false),
            // Default `None` = follow the repository, matching
            // `settings::BehaviorSettings::default`. `main.rs` applies the persisted
            // setting before any repository can be assessed.
            crlf_guard: Mutex::new(None),
            // Default `true` = the advisory runs, matching
            // `settings::BehaviorSettings::default` (see the field doc).
            space_guard: AtomicBool::new(true),
            // The default matches settings.git.credential_mode's default (Keyring), so a
            // router built without an explicit call behaves like terminal git. `main.rs`
            // applies the persisted setting before any repository can be opened.
            credential_policy: crate::domain::credentials::CredentialHandle::policy_cell(
                crate::domain::credentials::CredentialPolicy::default(),
            ),
            credential_store: Arc::new(Mutex::new(
                crate::domain::credentials::SessionCredentialStore::new(),
            )),
            frames: Arc::new(crate::app::frames::FrameVault::new()),
            diff_cache: Arc::new(crate::app::side::DiffCache::new()),
        }
    }

    /// Applies the credential policy (settings.git.credential_mode, 2.13.1) to every
    /// open and future repository at once.
    ///
    /// One store of truth rather than a per-session setter: the setting is global, and a
    /// per-session write would leave whichever tab the user is not looking at on the old
    /// policy — the failure mode being a tab that silently offers the OS credential
    /// provider after the user asked for "session only" (D11).
    pub fn set_credential_policy(&self, policy: crate::domain::credentials::CredentialPolicy) {
        let mut guard = match self.credential_policy.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = policy;
    }

    /// The policy currently in force (settings page, diagnostics).
    pub fn credential_policy(&self) -> crate::domain::credentials::CredentialPolicy {
        match self.credential_policy.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    /// The handle a repository-less operation (clone) needs. `repo_id: None` means the
    /// policy answers alone: there is no repository to key a session credential against
    /// yet, and inventing a key from a URL would let two different URLs on the same host
    /// share one entry.
    fn clone_credential_handle(&self) -> Arc<crate::domain::credentials::CredentialHandle> {
        Arc::new(crate::domain::credentials::CredentialHandle::new(
            None,
            Arc::clone(&self.credential_policy),
            Arc::clone(&self.credential_store),
        ))
    }

    /// The handle for one opened repository. Same policy cell and store as every other
    /// repository's handle — the policy is global (2.13.1) and the store is one table keyed
    /// by repository — differing only in the `repo_id` that decides which "session only"
    /// entry a push is allowed to pick up.
    fn repo_credential_handle(
        &self,
        repo_id: &str,
    ) -> Arc<crate::domain::credentials::CredentialHandle> {
        Arc::new(crate::domain::credentials::CredentialHandle::new(
            Some(repo_id.to_string()),
            Arc::clone(&self.credential_policy),
            Arc::clone(&self.credential_store),
        ))
    }

    /// Global Git-hooks switch (2.11.2 settings). A per-commit
    /// `runHooks: Some(false)` always wins over this value.
    ///
    /// Writes the shared cell rather than a router-local copy, so a settings save reaches
    /// the lanes of an already-open repository on its next spawn. That is the whole reason
    /// the `hooks` field is a cell: this method is called at startup and on every save
    /// (`src-tauri/src/main.rs`), while sessions are opened once per repository tab and are
    /// not reopened when a setting changes.
    pub fn set_run_hooks(&self, enabled: bool) {
        self.hooks.set_setting(enabled);
    }

    pub fn run_hooks(&self) -> bool {
        self.hooks.setting()
    }

    /// Global 「Git 文件监听」 switch (DESIGN.md 4.4). Applied on startup and on every
    /// settings save, like [`Self::set_run_hooks`], because the consumer is a spawn site
    /// in the read lane holding a handle to the same cell — a router-local copy would
    /// only reach repositories opened after the save.
    ///
    /// Note what turning it off does *not* mean. The lane keeps injecting
    /// `core.fsmonitor=false` either way, because the neutralising half is the GitSpawn
    /// mitigation and not a resource decision; what this switch removes is the request to
    /// *use* a watcher. See [`crate::domain::watchlane::WatchPolicy::status_env`].
    pub fn set_file_watch(&self, enabled: bool) {
        self.file_watch.set_setting(enabled);
    }

    pub fn file_watch(&self) -> bool {
        self.file_watch.setting()
    }

    /// Global commit-signing switch (DESIGN.md 2.13.1 「Git: 签名」). Applied on
    /// startup and on every settings save, like [`Self::set_run_hooks`], so the
    /// settings page can never show one state while the next commit acts on another.
    ///
    /// Deliberately a process-wide cell rather than a per-repository one: the setting
    /// is global (`settings.git.sign_commits`), and a per-repository signing identity
    /// is a *git config* decision (`commit.gpgsign` in that repository) that git
    /// itself already resolves. A second override layer here would be a second
    /// authority over the same question, and this lane intentionally writes no git
    /// config (see [`crate::domain::gpg`] for why the UI does not pick a key).
    pub fn set_sign_commits(&self, enabled: bool) {
        self.sign_commits.store(enabled, Ordering::Relaxed);
    }

    pub fn sign_commits(&self) -> bool {
        self.sign_commits.load(Ordering::Relaxed)
    }

    /// Configures the CRLF guard from settings (2.10.5 「CRLF 提交前警告：…；设置可
    /// 关闭」). Applied on startup and on every settings save, like [`Self::set_run_hooks`].
    pub fn set_crlf_guard(&self, guard: Option<bool>) {
        if let Ok(mut cell) = self.crlf_guard.lock() {
            *cell = guard;
        }
    }

    pub fn crlf_guard(&self) -> Option<bool> {
        self.crlf_guard.lock().map(|cell| *cell).unwrap_or(None)
    }

    /// Configures the disk-space advisory from settings (D119). Applied on startup and
    /// on every settings save, like [`Self::set_crlf_guard`].
    pub fn set_space_guard(&self, enabled: bool) {
        self.space_guard.store(enabled, Ordering::Relaxed);
    }

    pub fn space_guard(&self) -> bool {
        self.space_guard.load(Ordering::Relaxed)
    }

    /// Ask the CRLF guard about the paths a commit is about to stage (2.10.4).
    ///
    /// Trust-gated because it shells out to `git config` and `git check-attr` — the
    /// same two spawns the commit itself will cause, but an untrusted repository must
    /// not be able to run its own attribute configuration (2.13.2) just because a
    /// panel opened. A suppressed or quiet answer costs the panel nothing, so unlike
    /// [`Self::ignored_files`] this one is not exempt from the gate.
    pub fn assess_eol(
        &self,
        repo_id: &str,
        paths: &[String],
    ) -> Result<crate::api::EolAssessmentDto, ApiError> {
        let guard = self.crlf_guard();
        self.with_trusted_session(repo_id, move |session| session.assess_eol(paths, guard))
    }

    /// Ask the disk-space advisory about the paths about to be committed
    /// (DESIGN.md 2.10.3 「预检提示，避免半途失败」, D119).
    ///
    /// Off is answered here rather than inside the session, because the point of the
    /// switch is that nothing is read: the stat walk over the selected paths and the
    /// volume probe are exactly the work an "off" must cancel, and answering from the
    /// session would mean doing them and hiding the result. `settings.behavior.space_guard`
    /// is process-wide for the same reason `run_hooks` is — a volume's free space is not
    /// a per-repository property.
    ///
    /// Trust-gated for the same reason as [`Self::assess_eol`]: the sizes read reaches
    /// the filesystem through the read lane and the volume probe is an OS call, and an
    /// untrusted repository must not be able to make the app stat paths (2.13.2) merely
    /// because a panel opened. Gating costs nothing here in a way it does not elsewhere:
    /// the refusal an untrusted repository gets is turned into silence by the caller,
    /// because this advisory has no negative state to report — see
    /// [`crate::api::SpaceAdviceDto`].
    pub fn assess_space(
        &self,
        repo_id: &str,
        paths: &[String],
    ) -> Result<crate::api::SpaceAdviceDto, ApiError> {
        if !self.space_guard() {
            return Ok(crate::api::SpaceAdviceDto::Silent);
        }
        self.with_trusted_session(repo_id, move |session| session.assess_space(paths))
    }

    /// 「修复并提交」 (2.10.4). Rewrites working-tree files, so it is trust-gated and —
    /// unlike the read-only assessment — emits a snapshot: the changes panel has to
    /// show the newly staged rows the same way it does after 「暂存」.
    pub fn apply_eol_fix(
        &self,
        repo_id: &str,
        paths: &[String],
    ) -> Result<crate::api::EolFixDto, ApiError> {
        let result = self.with_trusted_session(repo_id, |session| session.apply_eol_fix(paths))?;
        if !result.fixed.is_empty() {
            if let Ok(snapshot) = self.snapshot(repo_id) {
                self.emit(ShellEvent::Snapshot(SnapshotNotice::from(&snapshot)));
            }
        }
        Ok(result)
    }

    /// Per-commit `runHooks` wins; otherwise the global setting applies.
    ///
    /// Signing resolves the same way for the same reason (see
    /// [`crate::api::CommitOptionsDto::sign`]): the panel's answer is about one commit,
    /// the settings answer is about every commit, and only the panel's absence means
    /// "ask the settings".
    fn effective_commit_options(
        &self,
        mut options: crate::api::CommitOptionsDto,
    ) -> crate::api::CommitOptionsDto {
        if options.run_hooks.is_none() {
            options.run_hooks = Some(self.run_hooks());
        }
        if options.sign.is_none() {
            options.sign = Some(self.sign_commits());
        }
        options
    }

    /// Replaces the engine's trust authority from the settings document (2.13.2),
    /// as every decision the document carries — both directions, see
    /// [`crate::settings::Settings::repository_trust_decisions`].
    ///
    /// Already-open sessions are re-decided in the same call, which is the point of
    /// this method: the settings page's trust row is a *security* control, so a
    /// checkbox that only took effect after a restart would leave a repository
    /// running its own hooks for the rest of the process while the UI claims the
    /// opposite. Same 「保存后立即生效」 contract the protected-branch and git-path
    /// setters honour (D32/D40).
    ///
    /// A session whose repository carries no decision in the document is reset to
    /// *not granted*. That is deliberate and fail-closed: the settings write lands
    /// before any push, so reaching this method at all means the document is now the
    /// truth -- and a document without the key means the decision is gone (restored
    /// to global, or a hand-edited settings.json). Keeping an un-persisted security
    /// grant alive across a landed save is the one failure mode this lane must not
    /// have. The repository then re-shows the banner, where the user can decide again;
    /// a *failed* write never reaches this method, so a grant the user just made in
    /// the banner survives its own failed persistence rather than silently vanishing.
    pub fn set_trusted_repositories(&self, decisions: impl IntoIterator<Item = (String, bool)>) {
        let mut trusted: HashSet<RepoId> = HashSet::new();
        let mut answered: HashMap<RepoId, bool> = HashMap::new();
        for (path, decision) in decisions {
            let id = RepoId::new(path);
            if decision {
                trusted.insert(id.clone());
            }
            answered.insert(id, decision);
        }
        if let Ok(mut set) = self.trusted.lock() {
            *set = trusted;
        }
        // One lock for the whole sweep: this is a policy change, not user activity, so
        // it deliberately does not touch the LRU ledger — a background tab must not
        // become "recently used" because the user edited a setting.
        // One registry pass, but a per-session lock inside it: a repository busy in a
        // long command is not asked to answer a policy change until its work lands, and
        // it must not be *skipped* either — the point of the sweep is that the setting
        // applies to every open tab. This is a policy change, not user activity, so it
        // deliberately does not touch the LRU ledger: a background tab must not become
        // "recently used" because the user edited a setting.
        let handles: Vec<(RepoId, Arc<Mutex<RepoSession>>)> = match self.sessions.lock() {
            Ok(sessions) => sessions
                .iter()
                .map(|(id, session)| (id.clone(), Arc::clone(session)))
                .collect(),
            Err(_) => return,
        };
        for (id, handle) in handles {
            let decision = answered.get(&id).copied().unwrap_or(false);
            if let Ok(mut session) = handle.lock() {
                session.set_trusted(decision);
            }
        }
    }

    fn is_trusted(&self, repo_id: &RepoId) -> bool {
        self.trusted
            .lock()
            .map(|set| set.contains(repo_id))
            .unwrap_or(false)
    }

    fn with_trusted_session<T>(
        &self,
        repo_id: &str,
        action: impl FnOnce(&mut RepoSession) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        self.with_session(repo_id, |session| {
            session.ensure_trusted()?;
            action(session)
        })
    }

    pub fn trust_report(
        &self,
        repo_id: &str,
    ) -> Result<crate::api::advanced::TrustReportDto, ApiError> {
        self.with_session(repo_id, |session| Ok(session.trust_report()))
    }

    pub fn accept_trust(
        &self,
        repo_id: &str,
    ) -> Result<crate::api::advanced::TrustReportDto, ApiError> {
        let id = Self::repo_id(repo_id)?;
        let report = self.with_session(repo_id, |session| {
            // Repair first, grant second — that order is the button's whole meaning
            // (DESIGN.md 2.10.4 「信任此仓库（写入 safe.directory）」, DESIGN.md 2.13.2
            // 「信任并启用」):「启用」 is the setting, not the flag in this process.
            // A repository git
            // refuses for ownership stays unusable until the entry exists, so a grant
            // that skipped the write would un-block the UI while every git command kept
            // dying with 「detected dubious ownership」 — the tab would look trusted and
            // behave broken. Repositories restricted for some *other* reason (executable
            // config, hooks) are not touched: writing a global git entry they never asked
            // for is a side effect the button did not promise.
            if session.trust_report().unsafe_ownership {
                session.apply_repair(&crate::api::RecoveryActionDto::TrustRepository)?;
            }
            session.set_trusted(true);
            Ok(session.trust_report())
        })?;
        // Recorded only after the session accepted, so a refused repair cannot leave the
        // router granting a repository the session still refuses. The UI mirrors this:
        // `trustStore.accept` persists the settings decision only when this command
        // resolves, so nothing lands in settings.json either.
        if let Ok(mut set) = self.trusted.lock() {
            set.insert(id);
        }
        Ok(report)
    }

    /// Performs the config write one recovery action entitles the app to make
    /// (DESIGN.md 2.10.4 「可一键修复」).
    ///
    /// Not a job: the work is one `git config` spawn (plus two short reads), well
    /// inside the 「操作反馈 < 50ms」 budget, and a job the task center shows for it would
    /// compete with the confirmation line the dialog needs to show instead.
    ///
    /// Deliberately does *not* run through [`Router::with_trusted_session`]: the trust
    /// repair is the cure for the refusal that gate enforces, and measured, the global
    /// write succeeds inside a repository git refuses (see
    /// [`RepoSession::apply_repair`]). The repository-scoped repair applies the gate
    /// itself, where the scope decides it.
    pub fn repair_action(
        &self,
        repo_id: &str,
        action: &crate::api::RecoveryActionDto,
    ) -> Result<crate::api::advanced::ConfigRepairResultDto, ApiError> {
        self.with_session(repo_id, |session| session.apply_repair(action))
    }

    /// Runs the read-only integrity scan behind 「对象损坏 → 检查仓库是否损坏」
    /// (DESIGN.md 2.10.4), as a cancellable job.
    ///
    /// A job even though it touches no network: `git fsck --connectivity-only` walks
    /// every reachable object, which is minutes on a real repository, and DESIGN.md
    /// 4.12.3 requires every long operation to be stoppable. Nothing here is undoable —
    /// the scan reads the object database and writes only to the log — so this goes
    /// through [`Router::run_job`] rather than [`Router::with_undo`].
    ///
    /// The trailing [`JobHandle::check`] is the reason this operation is written out
    /// rather than passed straight to the session: [`crate::adapters::cli`]'s
    /// cancellable spawn returns an *ordinary* output for a killed child, so a scan cut
    /// short looks like a scan that found almost nothing. Without the check the runner
    /// marks the job Cancelled while the dialog is handed a healthy verdict — and
    /// `domain::repair::classify_fsck` would read a truncated report as damage for the
    /// opposite reason. Either way the user must not be shown a verdict about a scan
    /// that did not finish.
    pub fn fsck(&self, repo_id: &str) -> Result<crate::api::advanced::FsckResultDto, ApiError> {
        self.run_job(Some(repo_id), "fsck", "job.fsck", true, |job| {
            let result = self.with_armed_session(repo_id, job, |session| session.fsck())?;
            job.check()?;
            Ok(result)
        })
    }

    /// Probes one remote's ssh host key for the host-key dialog (DESIGN.md 2.11),
    /// as a cancellable job under fetch's gate.
    ///
    /// A job because `ssh-keyscan` is the one network step of the dialog (a real
    /// connect to the server's port, `-T 5` at worst) and DESIGN.md 4.12.3 makes
    /// every network call stoppable; the adapter polls the armed Stop flag inside
    /// that spawn. The trailing [`JobHandle::check`] follows [`Router::fsck`]
    /// rather than [`Router::fetch`]: a keyscan killed mid-flight leaves a probe
    /// that answered nothing, and the dialog must hear "cancelled", not an empty
    /// or partial offer. Fetch's shape does not fit because fetch ends in
    /// `emit_snapshot` — a probe changes no repository state, so a snapshot per
    /// probe is refresh churn over a dialog whose whole job is to *not* touch
    /// anything (2.11 「只读探测」).
    pub fn probe_host_key(
        &self,
        repo_id: &str,
        remote: Option<String>,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, ApiError> {
        self.run_job(
            Some(repo_id),
            "fetch",
            "job.probe_host_key",
            true,
            move |job| {
                let result = self.with_armed_session(repo_id, job, |session| {
                    session.probe_host_key(remote.as_deref())
                })?;
                job.check()?;
                Ok(result)
            },
        )
    }

    /// The Accept press of the host-key dialog (DESIGN.md 2.11): append one
    /// validated line to the user's known_hosts.
    ///
    /// Not a job, following [`Router::repair_action`]'s precedent: two local
    /// `ssh-keygen` calls and one file append — there is no long step to cancel,
    /// and a write the user just confirmed should not queue behind the job
    /// runner. Not undoable and not snapshot-emitting for the same reasons as
    /// [`RepoSession::record_host_key`]; the trust gate is the same one the
    /// adjacent fetch uses.
    pub fn record_host_key(&self, repo_id: &str, line: &str) -> Result<(), ApiError> {
        self.with_trusted_session(repo_id, |session| session.record_host_key(line))
    }

    /// [`Router::probe_host_key`] for a repository that does not exist yet — the clone
    /// dialog's fingerprint probe (DESIGN.md 2.10.4 「SSH host key」 row).
    ///
    /// Same job shape and for the same reasons as [`Router::probe_host_key`]:
    /// `ssh-keyscan` is a real connect, DESIGN.md 4.12.3 makes every network call
    /// stoppable, and the trailing [`JobHandle::check`] is mandatory because a keyscan
    /// killed mid-flight leaves a probe that answered nothing.
    ///
    /// `repo_id` stays `None` at the [`super::jobs`] layer, which is the whole point and
    /// what makes this lane safe to run at all: a job with no repository cannot be
    /// caught by [`super::jobs::interruptible_on_checkout`]'s branch-switch cancel, so a
    /// probe of host A is never silently killed by an unrelated checkout of host B. The
    /// kind is `"fetch"` because the concurrency envelope DESIGN.md 2.10.5 states for
    /// network reads is the envelope this probe belongs to — one more short ssh
    /// connection, no more.
    ///
    /// The lane is armed with the job's Stop flag and trace sink exactly like
    /// [`Router::with_armed_session`] arms a session: the sink is cleared afterwards
    /// because the clone executor outlives this job, and a sink left installed would
    /// append the *next* clone's spawns to this probe's transcript (a fabricated
    /// history, which is worse than a missing one).
    pub fn probe_host_key_url(
        &self,
        url: &str,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, ApiError> {
        self.run_job(None, "fetch", "job.probe_host_key", true, |job| {
            let lane = self.clone_lane()?;
            lane.set_cancellation(job.flag());
            lane.set_trace_sink(self.traces.sink_for(job.id()));
            let result = lane
                .probe_host_key_for_url(url, None)
                .map_err(ApiError::from);
            lane.set_trace_sink(crate::domain::trace::TraceSink::empty());
            let result = result?;
            job.check()?;
            Ok(result)
        })
    }

    /// [`Router::record_host_key`] for the clone dialog.
    ///
    /// Not a job, for the identical reason as [`Router::record_host_key`] — two local
    /// keygen calls and one append. Not trust-gated either, and that is a decision
    /// rather than an oversight: [`Router::with_trusted_session`] gates a *repository*
    /// (DESIGN.md 4.10), and this call has none — the authorisation for a write under
    /// `~/.ssh` is the dialog that just displayed the fingerprint, which is exactly what
    /// the repo-scoped door's trust gate is standing in for.
    pub fn record_host_key_url(self: &Arc<Self>, line: &str) -> Result<(), ApiError> {
        let lane = self.clone_lane()?;
        lane.record_host_key_line(line).map_err(ApiError::from)
    }

    /// The repository-less executor, or the same refusal every other clone-lane
    /// operation gives (2.11.1).
    ///
    /// A fresh lane per call rather than a shared one: [`super::CloneFactory`]'s product
    /// is a per-operation holder for the Stop flag and the trace sink, and sharing it
    /// between a clone and a probe would let the probe arm the flag a running clone is
    /// polling. The cost is one allocation; the alternative is two operations steering
    /// one another's cancellation.
    fn clone_lane(&self) -> Result<Box<dyn crate::ports::GitClone>, ApiError> {
        let factory = self
            .clone_factory
            .as_ref()
            .ok_or_else(|| ApiError::new("clone.unavailable", "clone.unavailable"))?;
        Ok(factory())
    }

    /// Configures the auto-fetch interval from settings (2.10.5 / 2.13.1).
    /// `None` disables it; values are clamped to 1..=1440 minutes.
    pub fn set_auto_fetch(&self, minutes: Option<u32>) {
        if let Ok(mut interval) = self.auto_fetch_minutes.lock() {
            *interval = minutes.map(|value| value.clamp(1, 24 * 60));
        }
    }

    /// Called by the shell's scheduler tick. Fetches every open repository whose
    /// interval elapsed. A tick is silent on success and never pops a dialog: the point of
    /// auto-fetch is that the user is not asked to do anything (2.10.4). A failure surfaces
    /// where the user goes to look — the task center entry this same call writes, plus the
    /// log — rather than as an interruption, and the attempt timestamp advances either way
    /// so a broken remote cannot hammer the network every tick.
    ///
    /// Takes `&Arc<Self>` rather than `&self` for one reason: the fetches run on the
    /// mutation executor (4.12.3), and a `'static` lane task owns what it runs. Every
    /// existing call site passes an `Arc<RepoRouter>` already, so the stronger receiver
    /// costs nothing at the boundary and buys the real thing inside it.
    ///
    /// The tick *waits* for each fetch instead of firing and returning. That is deliberate
    /// and it is what makes the two-thread mutation pool meaningful for background work:
    /// a tick can hold at most one background slot at a time, so a laptop waking with ten
    /// overdue repositories cannot fill the mutation inbox with fetches the user never
    /// asked for and leave their own push queueing behind them. The alternative — one
    /// background submission per repository — was the obvious shape and is the worse
    /// product: it would need a priority distinction that does not exist in the lane today
    /// in order to avoid exactly that outcome, and DESIGN 4.12.3's own sizing already
    /// describes the background share as *one* slot (「one the app started」). Because the
    /// tick's own thread is the only caller, blocking here delays nothing the user sees.
    pub fn run_auto_fetch(self: &Arc<Self>, now_ms: i64) {
        let interval_minutes = match self.auto_fetch_minutes.lock() {
            Ok(guard) => *guard,
            Err(_) => None,
        };
        let Some(interval_minutes) = interval_minutes else {
            return;
        };
        let interval_ms = i64::from(interval_minutes) * 60_000;
        // The tick reads state through each session's own lock, and *tries*: a
        // repository in the middle of a synchronous command is skipped rather than
        // waited on, because auto-fetch is a background nicety (2.10.4 — the user is
        // not asked to do anything) and a tick that blocks would make the scheduler
        // wait on whatever the user happens to be doing.
        //
        // The timestamp is deliberately *not* advanced for a repository that is
        // skipped here, parked or busy alike: the interval measures time since the
        // last real fetch, so it is reconsidered on the next tick instead of waiting
        // out another full interval.
        let handles: Vec<(RepoId, Arc<Mutex<RepoSession>>)> = match self.sessions.lock() {
            Ok(sessions) => sessions
                .iter()
                .map(|(id, session)| (id.clone(), Arc::clone(session)))
                .collect(),
            Err(_) => return,
        };
        let last = match self.last_fetch.lock() {
            Ok(last) => last,
            Err(_) => return,
        };
        let due: Vec<String> = handles
            .into_iter()
            .filter(|(_id, handle)| match handle.try_lock() {
                // A parked tab is not fetched (DESIGN.md 5.6's Suspended row:
                // 「status 停」). The row is about more than CPU — a tick that fetched a
                // parked repository would also emit a snapshot for it, which revives
                // the change cache the suspension just released and quietly defeats the
                // ≤10 MB-per-repository ceiling the suspension exists to hold.
                Ok(session) => session.state() != RepoSessionState::Suspended,
                Err(_) => false,
            })
            .filter(|(id, _)| now_ms.saturating_sub(*last.get(id).unwrap_or(&0)) >= interval_ms)
            .map(|(id, _)| id.as_str().to_string())
            .collect();
        drop(last);
        for repo_id in due {
            let router = Arc::clone(self);
            let background_id = repo_id.clone();
            // The fetch itself runs on the mutation executor and the tick thread waits
            // for it (see the method doc). `run_blocking` is the correct bridge here
            // precisely because this caller owns its thread: no tokio is involved, and
            // the refusals mean the background work was skipped this tick.
            let outcome = BlockingPool::mutation().run_blocking(move || {
                let _ = router.run_job(
                    Some(&background_id),
                    "fetch",
                    "job.auto_fetch",
                    // A scheduler tick has no UI affordance to stop it, so the job must not
                    // claim it has one (2.13.1 "no control without effect").
                    false,
                    // A fresh token, not "no token": the lane still holds whatever flag the
                    // last user-triggered job armed, and re-arming with an unset flag is what
                    // stops an already-cancelled token from killing this tick. The same call
                    // also puts the trust gate in front of the tick — `git fetch` reads
                    // repository config, and an unaccepted repository's local
                    // `credential.helper` is the exact poisoning vector D36 documents.
                    |job| {
                        router
                            .with_armed_session(&background_id, job, |session| session.fetch(None))
                    },
                );
                if let Ok(snapshot) = router.snapshot(&background_id) {
                    router.emit(ShellEvent::Snapshot(SnapshotNotice::from(&snapshot)));
                }
                Ok::<(), ApiError>(())
            });
            // The timestamp marks an *attempt that reached the lane*, so it advances only
            // on acceptance — the same policy as the busy/parked skips above (the interval
            // measures time since the last real fetch). A lane refusal is rare enough that
            // reconsidering next tick cannot hammer: it needs the mutation inbox full at
            // the minute boundary, and the tick itself is 60 seconds wide.
            match outcome {
                Ok(()) | Err(crate::app::executors::SubmitError::Lost) => {
                    if let Ok(mut last) = self.last_fetch.lock() {
                        last.insert(RepoId::new(repo_id.clone()), now_ms);
                    }
                }
                Err(_) => {}
            }
        }
    }

    /// Called by the shell's scheduler tick to keep the commit-graph present where it earns its
    /// keep (DESIGN.md 4.5 「缺失时后台生成」).
    ///
    /// **There is no task-centre entry, and that is the product decision.** [`Router::run_job`]
    /// turns every `Err` into a red row and every `Ok` into a completed row. This work is neither:
    /// a write that fails on a read-only volume, an unmounted drive or a `.git` another process
    /// holds would raise a red row for an operation the user never asked for and cannot act on, and
    /// a *successful* one adds a row — plus a `JobProgress` emit at each end — for a file appearing
    /// in a directory they never look in. Measured, the write costs 19 ms + 4.04 µs per commit, so
    /// on a 500 000-commit repository a row also costs that long of the single background mutation
    /// slot DESIGN.md 4.12.3 gives the app (「one the app started」), behind which the user's own
    /// push would queue. So the outcome goes to the log file only (4.12.8 / D93), which is the
    /// channel a user is actually sent to when something is wrong.
    ///
    /// **The tick does not spawn to decide.** [`RepoSession::commit_graph_intent`] answers from the
    /// walks the session already timed, so a repository with a healthy graph — every repository the
    /// feature has already helped — is rejected here for one integer comparison. The filesystem
    /// question is answered by the lane, at the instant it writes, which is the only moment the
    /// answer is trustworthy and the only place that can see a chain another tool owns.
    ///
    /// **Trust is a filter here, not an error inside the job** — see
    /// [`RepoSession::graph_maintenance_trusted`]. `commit-graph write` reads repository config, so
    /// the 2.10.4 gate applies to a read-only-looking background spawn exactly as it applies to a
    /// commit.
    ///
    /// Unlike [`Router::run_auto_fetch`], this tick does *not* wait for each write, and does not
    /// need an interval or a timestamp map. Auto-fetch waits because a network fetch is unbounded
    /// and the tick must not stack ten of them; a commit-graph write is bounded by the size of the
    /// repository (worst measured case: 2.04 s at 498 806 commits), stops after two refusals per
    /// repository per open (`MAX_GRAPH_WRITE_ATTEMPTS`, session.rs), and cannot recur until a *new*
    /// slow walk rebuilds the evidence — so
    /// there is no backlog to bound, and blocking the shared tick for 2 s per repository would delay
    /// the auto-fetch that runs on the same thread. Submission refusals are therefore not retried by
    /// any bookkeeping: the evidence is still unspent, so the next tick offers it again, which is
    /// self-limiting because a full mutation inbox at the same minute boundary every minute is a
    /// busy machine that does not need this file yet.
    pub fn run_commit_graph_maintenance(self: &Arc<Self>) {
        // No `now_ms` argument, unlike `run_auto_fetch`: this pass has no interval to compare
        // against. The trigger is evidence, not a clock — the walks themselves decide whether the
        // file pays for itself, and the tick only supplies the opportunity to act on it.
        // Same snapshot-then-iterate discipline as `run_auto_fetch`: the registry guard is dropped
        // before any session lock is taken, and each session is reached with `try_lock` so a tick
        // never waits on whatever the user is doing in that repository.
        let handles: Vec<(RepoId, Arc<Mutex<RepoSession>>)> = match self.sessions.lock() {
            Ok(sessions) => sessions
                .iter()
                .map(|(id, session)| (id.clone(), Arc::clone(session)))
                .collect(),
            Err(_) => return,
        };
        for (id, handle) in handles {
            let Some(reason) = handle.try_lock().ok().and_then(|session| {
                // A parked tab has no walks and will not have any: suspension released its
                // caches and its snapshot stream (5.6 「status 停」), so waking it to write a file
                // for a graph nobody is reading would spend the mutation slot on a tab the user
                // deliberately put to sleep.
                if session.state() == RepoSessionState::Suspended {
                    return None;
                }
                // Asked first, because it is the only question here that never costs a spawn, and
                // it is the one that answers "no" for every repository this feature has already
                // helped. Repositories with no evidence leave the loop before the trust gate
                // below, which matters: an un-audited tab's first audit is two `git` spawns, and
                // paying them every minute for repositories that want nothing would be exactly
                // the per-tick spawn this design refuses. Nothing is counted on this path, so a
                // repository that gains evidence later is not penalised for the ticks it spent
                // without it.
                let reason = session.commit_graph_intent()?;
                // Trust is checked against the router's own set first because it is a set
                // lookup; the session's audit is the fallback for a repository the user has not
                // accepted but which is demonstrably unrestricted, and that one is memoised for
                // the session's life. Placed *after* the intent rather than before — an untrusted
                // tab is skipped here without spending `MAX_GRAPH_WRITE_ATTEMPTS`,
                // so accepting the repository later still gets it its graph. See
                // [`RepoSession::graph_maintenance_trusted`] for why the gate applies to a
                // write-only-looking background spawn at all.
                (self.is_trusted(&id) || session.graph_maintenance_trusted()).then_some(reason)
            }) else {
                continue;
            };

            let router = Arc::clone(self);
            let repo_id = id.as_str().to_string();
            let outcome = BlockingPool::mutation().run_background(move || {
                // A fresh unset flag, armed and left armed — the same convention
                // `with_armed_session` follows, and for the same reason: the sync lane keeps
                // whatever flag the last user-triggered job armed, so re-arming is what stops an
                // already-cancelled token from killing this write. Nothing can cancel a scheduler
                // tick, so nothing ever sets this one — which is also why the write is not
                // presented as cancellable anywhere (2.13.1 「no control without effect」).
                match router.with_trusted_session(&repo_id, |session| {
                    session.set_cancellation(Arc::new(AtomicBool::new(false)));
                    let answer = session.write_commit_graph();
                    match &answer {
                        Ok(crate::ports::CommitGraphWrite::Written { covered_commits }) => {
                            // `?` rather than `unwrap_or(0)`: the size law is the only source for
                            // this number and a chain-covered repository has no answer, and a log
                            // line saying "0 commits" would be a claim the app did not make.
                            tracing::info!(
                                repo = %repo_id,
                                ?reason,
                                covered = ?covered_commits,
                                "commit-graph written"
                            );
                        }
                        Ok(crate::ports::CommitGraphWrite::AlreadyPresent) => {
                            tracing::debug!(
                                repo = %repo_id,
                                ?reason,
                                "commit-graph already present, nothing written"
                            );
                        }
                        Ok(crate::ports::CommitGraphWrite::Refused) => {
                            // The repository owner switched commit-graph off. Silent by design —
                            // the honest advice would be "edit your repository's git config", which
                            // is not an action a user should take because a Git GUI asked.
                            tracing::debug!(
                                repo = %repo_id,
                                "commit-graph disabled in repository config"
                            );
                        }
                        Err(error) => {
                            tracing::warn!(
                                repo = %repo_id,
                                code = %error.code,
                                "background commit-graph write did not land"
                            );
                        }
                    }
                    // The refusal is counted here rather than by a second trip through the router:
                    // `RepoSession::write_commit_graph` returns before its own bookkeeping on the
                    // `Err` path, and this closure already holds the session — reaching for it again
                    // through `with_session` would block on the lock this thread owns. An unmounted
                    // volume must not be re-probed every minute for the life of the tab.
                    if answer.is_err() {
                        session.note_graph_refusal();
                    }
                    answer.map(|_| ())
                }) {
                    Ok(()) => {}
                    Err(error) => {
                        // Reached when the trust gate or the session lookup refused *inside* the
                        // bracket — most often a repository that lost its trust acceptance between
                        // this tick's filter and this call. Not logged as a fault, and deliberately
                        // not counted: the repository was not tried, so it has not failed.
                        tracing::debug!(
                            repo = %repo_id,
                            code = %error.code,
                            "commit-graph maintenance skipped"
                        );
                    }
                }
            });
            if let Err(error) = outcome {
                tracing::debug!(repo = %id, ?error, "commit-graph maintenance not accepted by the mutation lane");
            }
        }
    }

    /// Enables the persistent undo log under `dir/oplog.jsonl` (4.12.7).
    pub fn with_oplog_dir(mut self, dir: PathBuf) -> Self {
        self.oplog = Some(Mutex::new(OplogStore {
            path: dir.join("oplog.jsonl"),
            oplog: Oplog::default(),
            loaded: false,
        }));
        self
    }

    /// Runs a job-wrapped operation and emits progress events around it.
    ///
    /// `cancellable` decides whether the Stop button exists for this operation, which is
    /// why it is a required parameter of the only job constructor rather than a default:
    /// a network operation that silently inherits "non-cancellable" is invisible in
    /// review, and DESIGN.md 4.12.3 requires every long operation to be stoppable. It is
    /// `true` for fetch / fetch-all / pull / push / push-tag / delete-remote-branch /
    /// clone, and `false` for the auto-fetch tick (nothing in the UI can point at a
    /// scheduler tick to stop it, and a job that advertises a button which does nothing
    /// is worse than no button — 2.13.1's "no control without effect") and for credential
    /// save/forget (a half-applied credential change is indistinguishable from a failed
    /// one in a security flow, so the operation must run to a definite end).
    ///
    /// `action` receives a [`JobHandle`]. Two things are expected of a cancellable
    /// operation: hand `handle.flag()` to the lane that will poll it, and honour
    /// `handle.check()` at its boundaries. The check is what turns "the child was killed"
    /// into a job whose status says Cancelled — without it, a killed fetch is reported as
    /// a plain failure and the user retries instead of moving on.
    fn run_job<T>(
        &self,
        repo_id: Option<&str>,
        kind: &str,
        title_key: &str,
        cancellable: bool,
        action: impl FnOnce(&JobHandle) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let record = self.jobs.start(
            repo_id.map(str::to_string),
            kind,
            title_key,
            cancellable,
            now_ms(),
        );
        let id = record.dto.id;
        let publish = {
            let sink = Arc::clone(&self.listeners);
            Arc::new(move |dto: &crate::api::advanced::JobDto| {
                emit_to(&sink, ShellEvent::JobProgress(dto.clone()))
            })
        };
        let handle = JobHandle::new(self.jobs.clone(), id, record.token, publish);
        // The repository is unevictable for as long as this frame runs (DESIGN.md
        // 4.12.3): a running job has a mailbox and a cancellation token but no way to
        // resume against a session that has been closed or had its watcher pulled.
        // Pinned here rather than at each call site so a job the shell cannot see —
        // the auto-fetch tick, a future background scan — cannot forget it, and
        // through a guard so a panicking adapter cannot leave a slot pinned for the
        // rest of the process's life.
        let _pin = repo_id.map(|id| JobPin::new(&self.ledger, RepoId::new(id)));
        if let Some(dto) = self.jobs.get(id) {
            self.emit(ShellEvent::JobProgress(dto));
        }
        let result = action(&handle);
        // `JobManager::cancel` already wrote Cancelled the moment the Stop button was
        // pressed, so a terminal write from here would overwrite the one status the user
        // caused. Only a job that nobody cancelled gets Succeeded/Failed.
        let (status, message_key) = if handle.is_cancelled() {
            (JobStatusDto::Cancelled, Some(Cancelled::MESSAGE_KEY))
        } else {
            match &result {
                Ok(_) => (JobStatusDto::Succeeded, None),
                Err(error) => (JobStatusDto::Failed, Some(error.message_key.as_str())),
            }
        };
        self.jobs.finish(id, status, message_key, now_ms());
        self.reap_traces();
        if let Some(updated) = self.jobs.get(id) {
            self.emit(ShellEvent::JobProgress(updated));
        }
        result
    }

    /// Arms the sync lane of `repo_id` with this job's Stop flag and execution-trace sink,
    /// inside the same session lock as the operation that follows. Keeping both under one
    /// lock is what makes the pairing atomic: a second operation on the same repository
    /// cannot swap the flag out from under a spawn that already started.
    ///
    /// The trace sink is armed and cleared here and nowhere else, because this is the only
    /// bracket that spans a whole operation. Clearing matters as much as arming: an adapter
    /// outlives the job, so a sink left installed would keep appending the *next*
    /// operation's spawns to this job's trace — a fabricated history, which is worse than a
    /// missing one. The clear runs on the error path too (a failed `action` still returns
    /// through here), so a push that dies mid-network cannot leave the lane armed.
    fn with_armed_session<T>(
        &self,
        repo_id: &str,
        job: &JobHandle,
        action: impl FnOnce(&mut RepoSession) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        self.with_trusted_session(repo_id, |session| {
            session.set_cancellation(job.flag());
            session.set_trace_sink(self.traces.sink_for(job.id()));
            let result = action(session);
            session.set_trace_sink(crate::domain::trace::TraceSink::empty());
            result
        })
    }

    pub fn jobs_list(&self) -> Vec<crate::api::advanced::JobDto> {
        self.jobs.list()
    }

    /// The Git Console answer for one job (DESIGN.md 4.12.8, D90).
    ///
    /// `job_known` comes from the job list rather than the ledger so the three states stay
    /// three states: a job the manager never heard of, a job that predates trace
    /// collection, and a job that ran and spawned nothing are three different sentences to a
    /// user trying to work out whether their credentials were sent twice.
    ///
    /// The snapshot is read once, here, so the transcript and the count the panel numbers its
    /// rows from cannot come from different generations of the store.
    pub fn job_trace(&self, id: u64) -> crate::api::trace::JobTraceDto {
        crate::api::trace::answer(
            id,
            self.traces.snapshot_for(id),
            self.jobs.get(id).is_some(),
        )
    }

    /// Drops the traces of jobs the manager has stopped retaining.
    ///
    /// Called after a job finishes rather than from a timer: [`super::jobs::prune`] only
    /// fires once the list passes [`super::jobs::MAX_RETAINED_JOBS`], so "after every
    /// finish" is the cheapest point that is guaranteed to see a prune, and a ledger that
    /// outlived the job list would hold up to 512 KiB per dead job against the 150 MB
    /// idle budget of DESIGN.md 3 for rows the task centre can no longer show.
    ///
    /// Reconciled by set difference rather than "release the id prune just removed" because
    /// `prune` is `jobs`-private and returns nothing; the ledger is small (≤ one entry per
    /// retained job), so re-deriving the difference is both cheaper and impossible to
    /// desynchronise from a change in pruning policy.
    fn reap_traces(&self) {
        let live: std::collections::BTreeSet<u64> =
            self.jobs.list().into_iter().map(|job| job.id).collect();
        let stale: Vec<u64> = self
            .traces
            .job_ids()
            .into_iter()
            .filter(|id| !live.contains(id))
            .collect();
        for id in stale {
            self.traces.release(id);
        }
    }

    pub fn job_cancel(&self, id: u64) -> bool {
        self.jobs.cancel(id)
    }

    /// DESIGN.md 4.10 「关闭标签时批量取消」 — the whole-repository half, issued by the shell
    /// *before* [`Self::close`] rather than from inside it.
    ///
    /// The order is the feature: the mutation executor is two threads (`blocking.rs`), so a
    /// close submitted while a fetch is running waits for it, and a cancel performed inside
    /// `close` would run exactly when the cancellation can no longer matter. On the read
    /// executor with the registry lock untouched (the same reason `job_cancel` can land during
    /// a spawn), the flip reaches the running child within the adapter's cancellation poll
    /// interval (`CANCEL_POLL_MS` in `adapters/cli.rs`), and the close then tears down a lane
    /// that is already stopping.
    ///
    /// Returning the flipped jobs rather than a count keeps the answer honest about *which*
    /// work ended; the caller that logs or reports does not have to race the manager for a
    /// follow-up read that may already show the next generation.
    pub fn jobs_cancel_repo(&self, repo_id: &str) -> Vec<crate::api::advanced::JobDto> {
        self.jobs.cancel_repo(repo_id)
    }

    /// DESIGN.md 4.2 「切换分支时能取消正在跑的 status」 — issued by the shell before the
    /// checkout is submitted, for the same lane reason as [`Self::jobs_cancel_repo`].
    /// Narrower by design: a branch switch interrupts only the idempotent kinds, so a push
    /// that is halfway across the network is never killed by a click that meant "show me
    /// another branch". See [`crate::app::jobs::interruptible_on_checkout`].
    pub fn jobs_cancel_repo_reads(&self, repo_id: &str) -> Vec<crate::api::advanced::JobDto> {
        self.jobs.cancel_repo_reads(repo_id)
    }

    fn snapshot_refs(&self, repo_id: &str) -> Result<RefSnapshot, ApiError> {
        self.with_session(repo_id, |session| session.ref_snapshot())
    }

    /// Runs an undoable mutation and records the before/after ref state.
    fn with_undo<T>(
        &self,
        repo_id: &str,
        kind: UndoKind,
        summary: Option<String>,
        action: impl FnOnce(&mut RepoSession) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let before = self.snapshot_refs(repo_id)?;
        let result = self.with_session(repo_id, |session| {
            session.ensure_trusted()?;
            action(session)
        })?;
        if let Ok(after) = self.snapshot_refs(repo_id) {
            self.record_undo(repo_id, kind, summary, before, after);
        }
        Ok(result)
    }

    fn record_undo(
        &self,
        repo_id: &str,
        kind: UndoKind,
        summary: Option<String>,
        before: RefSnapshot,
        after: RefSnapshot,
    ) {
        if before == after {
            return;
        }
        let Some(store) = &self.oplog else { return };
        let Ok(mut guard) = store.lock() else { return };
        guard.ensure_loaded();
        let mut record = UndoRecord::new(kind, repo_id, before, after, now_ms());
        if let Some(summary) = summary {
            record = record.with_summary(summary);
        }
        let path = guard.path.clone();
        if let Err(error) = guard.oplog.append(&path, record, now_ms()) {
            tracing::warn!(%error, "failed to append undo record");
        }
    }

    /// Reports whether a multi-step operation (or a blocked index) is live in
    /// this repository, reusing the same answer the operation banner renders.
    ///
    /// Used by the undo lane as the guard that refs-only eligibility cannot
    /// provide: [`UndoRecord::eligibility`] compares ref state, and a paused
    /// sequencer's detached HEAD can match a recorded `after` by accident.
    /// `restore_refs` moves refs *and checks a branch out*, which git refuses to
    /// do mid-operation — and refusing here is what stops the app from
    /// corrupting the operation the user is in the middle of. A probe failure
    /// answers "not running" because every caller reads the repository again
    /// immediately afterwards (`snapshot_refs` in the undo lane fails that call
    /// outright when the repository cannot be read), so the pessimistic answer
    /// would only remove a working undo without adding any safety.
    ///
    /// `blocked` rather than the operation-specific flags on purpose: stale
    /// unmerged index stages block a checkout just as a running sequencer does
    /// (`GitOpFlags::detect` treats them as a blocked state for the same reason).
    fn operation_running(&self, repo_id: &str) -> bool {
        self.with_session(repo_id, |session| session.operation_state())
            .map(|state| state.blocked)
            .unwrap_or(false)
    }

    /// Parks the pre-rebase ref state for [`Self::settle_rebase_undo`] to spend
    /// (DESIGN.md 2.9.4, [`RepoRouter::pending_rebase`]).
    fn park_rebase(&self, id: &RepoId, before: RefSnapshot, summary: Option<String>) {
        if let Ok(mut pending) = self.pending_rebase.lock() {
            pending.insert(id.clone(), PendingRebase { before, summary });
        }
    }

    /// Spends the parked pre-rebase snapshot once the sequencer is gone.
    ///
    /// Called after every rebase step (start / continue / skip / abort) and
    /// after the generic continue/abort lanes, because either lane can end a
    /// rebase (DESIGN.md 2.10.2 routes the user to the dedicated buttons, but
    /// `continue_operation` is reachable from the Commit box while a rebase is
    /// paused). While the sequencer is still running the entry stays parked: the
    /// intermediate state is a detached HEAD that `restore_refs` must never be
    /// pointed at, so the undo only exists once the operation has really ended.
    /// An abort lands in the same place — its `before == after` (probe case 2c:
    /// the branch ref is restored) — so [`Self::record_undo`] skips it and the
    /// entry is dropped, which is what keeps an aborted rebase from offering an
    /// undo of nothing.
    fn settle_rebase_undo(&self, repo_id: &str) {
        if self.operation_running(repo_id) {
            return;
        }
        let Ok(id) = Self::repo_id(repo_id) else {
            return;
        };
        let pending = match self.pending_rebase.lock() {
            Ok(mut pending) => pending.remove(&id),
            Err(_) => return,
        };
        let Some(pending) = pending else { return };
        let Ok(after) = self.snapshot_refs(repo_id) else {
            return;
        };
        self.record_undo(
            repo_id,
            UndoKind::Rebase,
            pending.summary,
            pending.before,
            after,
        );
    }

    pub fn undo_state(&self, repo_id: &str) -> Result<UndoStateDto, ApiError> {
        let Some(store) = &self.oplog else {
            return Ok(UndoStateDto {
                record: None,
                eligibility: UndoEligibilityDto::NotUndoable,
            });
        };
        let mut guard = store.lock().map_err(lock_error)?;
        guard.ensure_loaded();
        let record = guard.oplog.latest_for(repo_id).cloned();
        drop(guard);
        let current = self.snapshot_refs(repo_id)?;
        let eligibility = record
            .as_ref()
            .map(|record| self.eligibility_of(repo_id, record, &current))
            .unwrap_or(UndoEligibility::NoChange);
        Ok(UndoStateDto {
            record: record.as_ref().map(undo_record_dto),
            eligibility: eligibility_dto(eligibility),
        })
    }

    /// Refs eligibility plus the one guard the snapshot comparison cannot make.
    ///
    /// Only a [`UndoKind::Rebase`] record needs the probe: every other kind is a
    /// single completed command, so if the refs still match there is nothing in
    /// flight to collide with. A rebase record is different because the
    /// repository may have started *another* rebase after it was written — that
    /// new sequencer can leave refs that happen to match `after`, and rewinding
    /// under it is the corruption the guard exists to prevent.
    fn eligibility_of(
        &self,
        repo_id: &str,
        record: &UndoRecord,
        current: &RefSnapshot,
    ) -> UndoEligibility {
        let eligibility = record.eligibility(current);
        if eligibility == UndoEligibility::Allowed
            && record.kind == UndoKind::Rebase
            && self.operation_running(repo_id)
        {
            return UndoEligibility::NotUndoable;
        }
        eligibility
    }

    pub fn undo_history(&self, repo_id: &str, limit: u32) -> Result<UndoHistoryDto, ApiError> {
        let Some(store) = &self.oplog else {
            return Ok(UndoHistoryDto {
                records: Vec::new(),
                has_more: false,
            });
        };
        let Ok(mut guard) = store.lock() else {
            return Ok(UndoHistoryDto {
                records: Vec::new(),
                has_more: false,
            });
        };
        guard.ensure_loaded();
        // The clamp is a named ceiling with a payload derivation (4.12.7), not a
        // local preference — see `oplog::MAX_OPLOG_PAGE`.
        let limit = limit.clamp(1, crate::app::oplog::MAX_OPLOG_PAGE) as usize;
        let (records, has_more) = guard.oplog.for_repo(repo_id, limit);
        Ok(UndoHistoryDto {
            records: records.iter().map(undo_record_dto).collect(),
            has_more,
        })
    }

    pub fn undo_last(self: &Arc<Self>, repo_id: &str) -> Result<Snapshot, ApiError> {
        let Some(store) = &self.oplog else {
            return Err(ApiError::new("undo.unavailable", "undo.unavailable"));
        };
        let record = {
            let Ok(mut guard) = store.lock() else {
                return Err(ApiError::new("undo.unavailable", "undo.unavailable"));
            };
            guard.ensure_loaded();
            guard.oplog.latest_for(repo_id).cloned()
        };
        let Some(record) = record else {
            return Err(ApiError::new("undo.nothing", "undo.nothing"));
        };
        let current = self.snapshot_refs(repo_id)?;
        match self.eligibility_of(repo_id, &record, &current) {
            UndoEligibility::Allowed => {}
            UndoEligibility::StaleRefs => {
                return Err(ApiError::new("undo.stale", "undo.stale"));
            }
            UndoEligibility::NoChange => {
                return Err(ApiError::new("undo.no_change", "undo.no_change"));
            }
            UndoEligibility::NotUndoable => {
                return Err(ApiError::new("undo.unavailable", "undo.unavailable"));
            }
        }
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.restore_refs(&record.before))?;
        if let Ok(mut guard) = store.lock() {
            guard.oplog.remove_latest_for(repo_id);
            let path = guard.path.clone();
            if let Err(error) = guard.oplog.prune(&path, now_ms()) {
                tracing::warn!(%error, "failed to prune undo log");
            }
        }
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn set_protected_branches(&self, branches: ProtectedBranches) {
        if let Ok(mut protected) = self.protected.lock() {
            *protected = branches;
        }
    }

    /// Replaces the per-repository protection lists from the settings document
    /// (2.13.1 作用域). Called by `settings_save` and at startup with
    /// `Settings::repository_protected_branches`, so a save changes what the open
    /// tabs enforce without rebuilding any session.
    ///
    /// Replacing the whole map rather than merging is what makes 恢复全局 work: the
    /// document no longer carries the key, so the entry must disappear here or the
    /// engine would keep enforcing a list the settings page no longer shows.
    pub fn set_protected_branch_overrides(
        &self,
        entries: impl IntoIterator<Item = (String, ProtectedBranches)>,
    ) {
        if let Ok(mut map) = self.protected_overrides.lock() {
            map.clear();
            for (path, branches) in entries {
                map.insert(RepoId::new(path), branches);
            }
        }
    }

    /// The protection list one repository is answered by, and which layer supplied
    /// it (2.13.1 作用域). Returns an owned snapshot rather than a guard on purpose:
    /// the two undo-style lanes need the answer *inside* a session closure that can
    /// take seconds, and holding the settings lock across that would let a long
    /// rewrite stall `settings_save`. The snapshot is also what lets a lane report the
    /// same refusal it would have reported at check time even if the settings page was
    /// saved while the job ran -- the user's protection decision at click time is the
    /// one that gets enforced.
    ///
    /// The layer travels with the answer because a refusal has to say which list
    /// blocked the user: reading "protected" and then finding the branch absent from
    /// the global list is a dead end unless the message names the repository override
    /// that answered.
    pub fn protected_scope(&self, repo_id: &str) -> ProtectedScope {
        let overridden = self
            .protected_overrides
            .lock()
            .ok()
            .and_then(|map| map.get(&RepoId::new(repo_id)).cloned());
        match overridden {
            Some(list) => ProtectedScope::new(list, ProtectionLayer::Repository),
            None => ProtectedScope::new(self.protected_branches(), ProtectionLayer::Global),
        }
    }

    /// The single place protection turns into an `ApiError` (2.10.4 受保护分支).
    ///
    /// Every enforcement site used to repeat the same two-line mapping, which is how
    /// a new write lane ends up forgetting the check or reporting it under a
    /// different key; one helper makes "ask the repository's own list" the cheapest
    /// correct thing to do when adding a command.
    pub fn ensure_branch_writable(&self, repo_id: &str, branch: &str) -> Result<(), ApiError> {
        match self.protected_scope(repo_id).refusal(branch) {
            Some(refusal) => Err(Self::protected_error(refusal)),
            None => Ok(()),
        }
    }

    /// Renders a refusal. The key drives the translated sentence; `context` is the
    /// developer-facing detail the shell shows under "show details" and writes to the
    /// log, and it carries the answering layer plus the rule that matched because both
    /// change the fix: `global`/`repository` says which settings list to open, and the
    /// pattern says which line in it to edit — a list carrying `release/*` is
    /// incomprehensible to the user who is told `release/2.0` is protected and sees no
    /// such entry.
    fn protected_error(refusal: ProtectedRefusal) -> ApiError {
        ApiError::new("branch.protected", "branch.protected").with_context(refusal.render())
    }

    /// The one place that reads HEAD and asks the protected list.
    ///
    /// HEAD can only be resolved through the session, and resolving it outside the
    /// session lock would let a checkout slip between the read and the decision, so
    /// the answer is a helper over `&mut RepoSession` rather than a name-based check
    /// the caller performs first.
    fn refuse_if_head_protected(
        session: &mut RepoSession,
        scope: &ProtectedScope,
    ) -> Result<(), ApiError> {
        if let Some(head) = session.head()? {
            if let Some(branch) = head.branch {
                if let Some(refusal) = scope.refusal(&branch) {
                    return Err(Self::protected_error(refusal));
                }
            }
        }
        Ok(())
    }

    /// Undo capture plus the protected-branch refusal, for every lane that moves a
    /// branch ref backwards or rewrites commits already on it (2.10.4 受保护分支).
    ///
    /// Where the line sits: protection exists to stop losing or rewriting shared
    /// history, which is exactly what a backward ref move does. Appending is left
    /// alone on purpose — a new commit cannot displace anything the branch already
    /// had, and even an unwanted append stays in the reflog, so refusing it would
    /// cost the user their normal workflow without protecting anything. Measured on
    /// this machine (git 2.56): merging an ancestor answers "Already up to date" and
    /// cherry-pick strictly appends, so those lanes cannot rewind a ref and are not
    /// routed here.
    ///
    /// This is the single undo-based enforcement point ([`Self::ensure_branch_writable`]
    /// covers lanes that already hold a branch name); the guard runs inside the action
    /// closure so a refusal short-circuits [`Self::with_undo`] before `record_undo`,
    /// leaving no oplog entry for a write that never happened — the same ordering every
    /// previously guarded lane had by hand.
    fn head_branch_guarded<T>(
        &self,
        repo_id: &str,
        kind: UndoKind,
        summary: Option<String>,
        action: impl FnOnce(&mut RepoSession) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        // Snapshot the settings before entering the session lock so a settings save
        // mid-job cannot change the decision: the protection list at click time is the
        // one enforced.
        let scope = self.protected_scope(repo_id);
        self.with_undo(repo_id, kind, summary, |session| {
            Self::refuse_if_head_protected(session, &scope)?;
            action(session)
        })
    }

    fn protected_branches(&self) -> ProtectedBranches {
        self.protected
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Enables the system-git read fallback (DESIGN.md 4.12.1 / O5).
    pub fn with_read_fallback(mut self, factory: ReadFallbackFactory) -> Self {
        self.read_fallback_factory = Some(factory);
        self
    }

    /// Enables Clone (2.11.1).
    pub fn with_clone(mut self, factory: CloneFactory) -> Self {
        self.clone_factory = Some(factory);
        self
    }

    /// Enables the worktree registry lane (2.9.2). Kept separate from
    /// [`Self::with_read_fallback`] even though production uses the same git binary,
    /// because the capabilities are unrelated: a build may have a git available for the
    /// read fallback and still want worktree management switched off, and the panel needs
    /// one authoritative answer rather than inferring availability from whether some
    /// other lane happened to be wired.
    pub fn with_worktree(mut self, factory: WorktreeFactory) -> Self {
        self.worktree_factory = Some(factory);
        self
    }

    /// Enables the submodule mutation lane (2.9.2). A separate setter from
    /// [`Self::with_worktree`] for the same reason the worktree lane is separate from
    /// the read fallback: availability has to be one authoritative answer. Submodule
    /// update also has a materially larger blast radius than a worktree add — it
    /// clones child repositories into the user's working tree and can run child hooks
    /// — so a build that ships the read side (the listing works on the gix lane) must
    /// still be able to ship without the write side.
    pub fn with_submodule(mut self, factory: SubmoduleFactory) -> Self {
        self.submodule_factory = Some(factory);
        self
    }

    /// Enables the Git LFS lane (2.10.4). A separate setter from
    /// [`Self::with_worktree`] / [`Self::with_submodule`] — and from the sync lane, which
    /// in production is served by the *same* adapter type — because availability is a
    /// fact about a second binary, not about this session: git-lfs is installed
    /// separately from git and is absent on a real share of machines. Keeping it a
    /// distinct lane is also what lets the UI distinguish 「推送失败」 from 「LFS 对象上传
    /// 失败」; if both were the sync lane, one failing spawn would have to speak for both.
    pub fn with_lfs(mut self, factory: LfsFactory) -> Self {
        self.lfs_factory = Some(factory);
        self
    }

    /// Enables the disk snapshot cache (production; tests leave it off).
    pub fn with_cache_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.cache = Some(SnapshotCache::new(dir));
        self
    }

    /// Enables the file watcher / auto-refresh (production; tests leave it off
    /// so background threads do not race assertions).
    pub fn with_watching(mut self) -> Self {
        self.watch_starter = Some(crate::app::watcher::production_starter());
        self
    }

    /// Enables watching through an injected starter (DESIGN.md 4.4 / 4.12.8).
    ///
    /// Separate from [`Self::with_watching`] because the two answers a test wants are
    /// "which mode did this repository start in" and "what happens when the mode
    /// changes", and only the second one arrives asynchronously. A test therefore
    /// keeps the callback the router handed it and drives the transition itself —
    /// with a real filesystem that moment belongs to the OS, so the notice contract
    /// the status strip is built on would be unobservable.
    pub fn with_watch_starter(mut self, starter: WatchStarter) -> Self {
        self.watch_starter = Some(starter);
        self
    }

    /// Rebuilds the capacity ledger at an explicit cap.
    ///
    /// [`SuspensionLedger::with_capacity`] already documents why the cap is
    /// data rather than a second constant; this is the router-side door for it.
    /// Tests use it to reach the boundary without allocating ten sessions, and
    /// the `behavior.maxOpenRepos` setting applies through it at startup —
    /// rebuilding is safe only before any session exists, which both uses are.
    /// A change *after* the first open goes through [`Self::set_ledger_capacity`]
    /// for the same reason.
    pub fn with_ledger_capacity(mut self, capacity: usize) -> Self {
        self.ledger = Mutex::new(SuspensionLedger::with_capacity(capacity));
        self
    }

    /// Re-applies the open-tab cap mid-session (`behavior.maxOpenRepos` saved
    /// while the app runs — 「保存后立即生效」, 2.13.1, same contract as the other
    /// policy pushes in `settings_save`).
    ///
    /// Growing is just the new number: sessions that could not be admitted
    /// before arrive on the next `open`. Shrinking runs the *same* LRU release
    /// pass `open` uses when admission says `EvictThenAdmit` — [`Self::pick_victim`]
    /// through the ledger, then [`Self::close`] after the ledger lock is released,
    /// because `close` takes the sessions lock itself. Reusing that pass rather than
    /// inventing a second
    /// one is the point: the tab that goes is the same tab the cap would have
    /// chosen at open time (oldest *Suspended*, nothing Active, nothing with a job
    /// in flight), and the shell sees the same `Closed` tab event the eviction
    /// during an open emits.
    ///
    /// The count may end up above the cap anyway when no more session is
    /// evictable — the Active tab plus anything a job pins are priced into the
    /// memory budget as exceptions (4.7/5.6), and forcing them out would punish
    /// work in progress, which the ledger's pin design refuses everywhere else.
    /// The plan is taken up front so a failing close cannot re-point the loop at
    /// the same victim forever; a close that loses a race leaves one slot of
    /// overshoot, which is the tolerance the open-time eviction path already
    /// documents at its own `repo.not_found`.
    pub fn set_ledger_capacity(&self, capacity: usize) -> Result<(), ApiError> {
        let victims = {
            let mut ledger = self.ledger.lock().map_err(lock_error)?;
            ledger.set_capacity(capacity);
            let mut planned: Vec<RepoId> = Vec::new();
            while ledger.len() - planned.len() > ledger.capacity() {
                // Both borrows are shared: `pick_victim` and `is_evictable` take
                // `&self`, and the closure's borrow of `planned` ends when
                // `pick_victim` returns, so the push below is legal. A victim
                // already in the plan is excluded so one stubborn close cannot
                // re-point the loop at the same id forever.
                let Some(victim) = ledger.pick_victim(|candidate| {
                    ledger.is_evictable(candidate) && !planned.contains(candidate)
                }) else {
                    break;
                };
                planned.push(victim);
            }
            planned
        };
        for victim in victims {
            if let Err(error) = self.close(victim.as_str()) {
                tracing::warn!(repo = %victim, code = %error.code, "eviction close after capacity change did not land");
            }
        }
        Ok(())
    }

    /// The cap currently in force. Read from the ledger rather than from
    /// [`MAX_OPEN_REPOS`] so the refusal message and the admission decision cannot
    /// drift apart once a setting can change the cap.
    fn ledger_capacity(&self) -> usize {
        self.ledger
            .lock()
            .map(|ledger| ledger.capacity())
            .unwrap_or(MAX_OPEN_REPOS)
    }

    /// The cap in force, for the shell's window budget and the settings page.
    pub fn capacity(&self) -> usize {
        self.ledger_capacity()
    }

    pub fn subscribe(&self, sink: EventSink) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.push(sink);
        }
    }

    /// One window has exactly one active event channel; replacing avoids
    /// duplicate delivery after re-subscribing (tab switches).
    pub fn set_event_sink(&self, sink: EventSink) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.clear();
            listeners.push(sink);
        }
    }

    fn emit(&self, event: ShellEvent) {
        emit_to(&self.listeners, event);
    }

    fn repo_id(value: &str) -> Result<RepoId, ApiError> {
        if value.is_empty() {
            return Err(ApiError::repo_not_found(value));
        }
        Ok(RepoId::new(value))
    }

    /// The parked-answer store, for the shell's chunk-pull commands.
    ///
    /// Returns a clone of the `Arc` rather than borrowing, because a chunk pull runs on the
    /// shell's blocking pool and outlives the `State` guard it was reached through.
    ///
    /// Deliberately the only way the shell touches the store: the reap half belongs to
    /// [`Self::close`] and is not exposed, so a handler cannot "helpfully" release a transfer
    /// that another lane is still pulling.
    pub fn frames(&self) -> Arc<crate::app::frames::FrameVault> {
        Arc::clone(&self.frames)
    }

    /// Entries currently held by the published-snapshot ledger. Test surface for the
    /// close-prune invariant (DESIGN 4.6): the count must track the live session
    /// registry, and only the two ends of a session's life — first publication and
    /// `close` — move it, so a drift here means an entry outlived its repository.
    pub fn published_len(&self) -> usize {
        self.published
            .lock()
            .map(|published| published.len())
            .unwrap_or_default()
    }

    /// This repository's snapshot-generation cell, created on first sight and never
    /// removed. See the `generations` field for why the authority is per repository
    /// and outlives the session that currently holds it.
    fn generation_for(&self, id: &RepoId) -> Result<Arc<Mutex<u64>>, ApiError> {
        let mut cells = self.generations.lock().map_err(lock_error)?;
        Ok(Arc::clone(
            cells
                .entry(id.clone())
                .or_insert_with(|| Arc::new(Mutex::new(0))),
        ))
    }

    /// Runs `action` against a live session and stamps the ledger slot.
    ///
    /// # What drives LRU recency (touch drivers, decided here)
    ///
    /// A slot is registered by `open` and refreshed by three things:
    /// `activate_tab` (the tab the user is looking at), *every command that runs
    /// successfully through this method* — which is every read/write the UI can
    /// issue against a repository — and every job that finishes for that
    /// repository, including the watcher's background refresh, because the
    /// watcher's `Changed` signal arrives through `refresh_paths`, i.e. this
    /// same path.
    ///
    /// Failed commands deliberately do not stamp: a repository that keeps
    /// answering `repo.not_found` or a failing path must not stay warm in the
    /// eviction pool on the strength of being broken. Touching only on success
    /// also keeps the touch count exactly equal to "work actually done here",
    /// which is what DESIGN 4.7's 「最近最少使用」 ordering means in practice.
    /// A pinned-but-idle repository is safe regardless of ordering, because
    /// DESIGN 4.12.3 removes pinned slots from the victim pool entirely.
    fn with_session<T>(
        &self,
        repo_id: &str,
        action: impl FnOnce(&mut RepoSession) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let id = Self::repo_id(repo_id)?;
        // Clone the handle out under the registry lock, then release it before the
        // work runs — the registry is a map lookup, not the thing being serialized.
        let handle = {
            let sessions = self.sessions.lock().map_err(lock_error)?;
            sessions
                .get(&id)
                .cloned()
                .ok_or_else(|| ApiError::repo_not_found(repo_id))?
        };
        let output = {
            let mut session = handle.lock().map_err(lock_error)?;
            action(&mut session)
        };
        if output.is_ok() {
            if let Ok(mut ledger) = self.ledger.lock() {
                ledger.touch(&id);
            }
        }
        output
    }

    pub fn open(self: &Arc<Self>, path: &str) -> Result<OpenRepositoryResultDto, ApiError> {
        let canonical = std::fs::canonicalize(path)
            .map_err(|error| ApiError::invalid_path(path).with_context(error.to_string()))?;
        let watch_root = canonical.clone();
        let repo_id = RepoId::new(crate::app::display_path(&canonical));

        // Capacity is decided before anything is opened, because the answer may be
        // "release another repository first" and that release has to run without the
        // sessions lock held (`close` takes it itself). DESIGN.md 4.7 「超出按 LRU
        // 关闭最久未用的 Suspended 会话」 is explicit that the cap is enforced by
        // closing the least recently used *background* tab, not by refusing the
        // open the user just asked for: refusing punishes the action in front of the
        // user for tabs they abandoned, and a workspace that silently stops accepting
        // repositories reads as broken. Only the ones the ledger considers evictable
        // — suspended and with no job in flight — are candidates, so the tab that
        // goes is never the one being read or written.
        let admission = {
            let ledger = self.ledger.lock().map_err(lock_error)?;
            ledger.admit(&repo_id, |victim| ledger.is_evictable(victim))
        };
        if let Admission::EvictThenAdmit(victim) = admission {
            // `repo.not_found` is ignored: two concurrent opens may pick the same
            // victim, and the loser's second close is a no-op, not a failed open.
            if let Err(error) = self.close(victim.as_str()) {
                tracing::warn!(repo = %victim, code = %error.code, "eviction close during open did not land");
            }
        }

        // The registry lock is only ever held for a map operation. Opening a
        // repository means running the factories and a full first status, which on a
        // large repository is exactly the kind of work DESIGN 4.12.3 wants confined to
        // one repository; holding the registry across it would freeze every other tab's
        // command for the duration. The cost is a race window between the lookup and
        // the insert, which the second lookup below closes rather than ignores.
        let existing = {
            let sessions = self.sessions.lock().map_err(lock_error)?;
            sessions.get(&repo_id).cloned()
        };
        if let Some(handle) = existing {
            let snapshot = {
                let mut session = handle.lock().map_err(lock_error)?;
                session.snapshot()?
            };
            // Re-opening an open repository brings it forward (DESIGN 4.7's LRU
            // ordering is about what the user asked for last) but does *not* wake it
            // here: resuming belongs to `claim_active`/`activate_tab`, so that a
            // restore which opens ten repositories leaves nine of them parked rather
            // than silently un-parking every one.
            if let Ok(mut ledger) = self.ledger.lock() {
                ledger.register(&repo_id);
            }
            // Re-selecting an open repository still owns the Active slot: the shell
            // does not send `activate_tab` for a tab it adopts in place, so without
            // this the previously active repository would keep scanning. Claiming may
            // wake this one, so the watch notice is read afterwards — the answer then
            // matches the state the call actually produced.
            self.claim_active(&repo_id);
            let dto = OpenRepositoryResultDto {
                repo_id: repo_id.as_str().to_string(),
                snapshot: snapshot.clone(),
                watch: self.current_watch_notice(&repo_id),
            };
            self.emit_snapshot(snapshot);
            return Ok(dto);
        }
        let read = (self.read_factory)(&canonical).map_err(ApiError::from)?;
        let fallback = match &self.read_fallback_factory {
            Some(factory) => Some(factory(&canonical).map_err(ApiError::from)?),
            None => None,
        };
        let write = (self.write_factory)(&canonical).map_err(ApiError::from)?;
        let sync = (self.sync_factory)(&canonical).map_err(ApiError::from)?;
        let detector = (self.detector_factory)();
        let (mut session, cached) = RepoSession::open_with_cache(
            repo_id.clone(),
            canonical,
            read,
            fallback,
            write,
            sync,
            detector,
            self.cache.clone(),
            self.is_trusted(&repo_id),
            self.generation_for(&repo_id)?,
        )?;
        let stale = cached.is_some();
        // Credentials are attached before the session becomes reachable, so the first
        // network operation a user can trigger after opening the tab already runs behind
        // the D36 helper reset. Attaching after `insert` would leave a window where a
        // freshly opened, never-reviewed repository could reach the network with git's own
        // helper chain — including whatever its own `.git/config` names.
        session.attach_credentials(self.repo_credential_handle(repo_id.as_str()));
        // A failing worktree factory degrades the panel instead of the tab: the listing
        // reports `worktree.unavailable` while every other capability of this session
        // keeps working. Dropping the whole open over it would be the wrong trade — a
        // repository the user can read and commit in is worth more than a panel.
        let worktree_lane = match &self.worktree_factory {
            Some(factory) => factory(session.root()).ok(),
            None => None,
        };
        if let Some(lane) = worktree_lane {
            session.attach_worktree(lane);
        }
        // Same degradation rule as the worktree lane: a submodule factory that fails to
        // build costs the panel its actions, not the tab. The listing itself is a read
        // and already answered from the read lanes, so the user still sees every child —
        // only Init/Update/Sync come back `submodule.unavailable`.
        let submodule_lane = match &self.submodule_factory {
            Some(factory) => factory(session.root()).ok(),
            None => None,
        };
        if let Some(lane) = submodule_lane {
            session.attach_submodule(lane);
        }
        // Same degradation shape as the two lanes above — a factory that fails to build
        // costs the panel, not the tab — but with the wider consequence documented on
        // [`LfsFactory`]: every LFS reading lives on this lane, so with no factory each
        // LFS entry point answers `lfs.unavailable`. That is still the correct answer
        // rather than an empty list, because "this repository has no LFS files" is a
        // claim about the repository and we have not asked it.
        //
        // Deliberately *after* `attach_credentials`: the LFS lane needs the handle to
        // authenticate a push, and [`RepoSession::attach_lfs`] copies whatever handle
        // exists at the moment it runs.
        let lfs_lane = match &self.lfs_factory {
            Some(factory) => factory(session.root()).ok(),
            None => None,
        };
        if let Some(lane) = lfs_lane {
            session.attach_lfs(lane);
        }
        // The hooks policy is attached last among the open-time handoffs but before the
        // registry insert, for the same reason as the credential handle above: once the
        // session is in the registry another thread may serve a write from it, and a
        // write lane that has not been told the app's policy answers from its own
        // baseline. That baseline happens to be the same value the app starts with, so
        // the window is invisible today — but it is a *second* source of truth for one
        // switch, and the next settings cell added to `HookPolicy` would silently be
        // missed by every repository opened before the first `set_run_hooks`.
        //
        // Not a factory-style degradation: there is nothing to degrade. A session that
        // is never attached keeps the documented baseline behaviour (「跟随设置」), which
        // is exactly what an un-attached write lane does.
        session.attach_hook_policy(self.hooks.clone());
        // Same placement argument: before the registry insert, because a session that is
        // visible can already serve a status. And with the baseline now `false` this attach is
        // what makes the *security* half run at all: an unattached CLI lane injects nothing, so a
        // cloned repository naming a script in `core.fsmonitor` would have that script spawned
        // by our own `git status` (the GitSpawn class, DESIGN.md 2.13.2). Injection of
        // 「false」 is what [`WatchPolicy::status_env`]’s off branch does unconditionally, and it
        // only fires for a lane that was told the app’s answer — so the neutralising default
        // depends on this line exactly as the opt-in speed-up does.
        session.attach_watch_policy(self.file_watch.clone());
        // Same placement rule as the two attaches above: before the registry insert,
        // because a session that is visible can already serve a diff. The difference
        // is what is at stake — an unattached write lane answers one switch from the
        // wrong cell, whereas an unattached diff read answers *correctly* and simply
        // never enters the budget, so the 64 MB ceiling would silently become 64 MB
        // plus whatever the sessions that opened first had cached. There is nothing to
        // degrade here: the cache has no failure mode at open, and a session that is
        // never attached computes every diff itself, which is the pre-cache behaviour.
        session.attach_diff_cache(Arc::clone(&self.diff_cache));
        let snapshot = match cached {
            Some(snapshot) => snapshot,
            None => session.snapshot()?,
        };
        // Take the slot atomically with the capacity backstop. The earlier admission
        // decision ran against the ledger and could not hold a lock across the
        // factories, so between it and here a concurrent open may have taken the free
        // place it counted — or the very victim it chose to release. Re-checking both
        // facts under the registry lock is what makes "at most `capacity` sessions"
        // true rather than merely intended: the memory budget in DESIGN 5.6 is priced
        // against the cap, so overshooting it is a budget violation, not a cosmetic
        // slip. A repository racing into the last free place is rare enough that
        // answering `repo.too_many` beats overshooting; the user's next open succeeds
        // because the racer's `claim_active` parked its predecessor.
        let insert_result = {
            let mut sessions = self.sessions.lock().map_err(lock_error)?;
            match sessions.get(&repo_id) {
                Some(handle) => Err(Some(handle.clone())),
                None if sessions.len() >= self.ledger_capacity() => Err(None),
                None => {
                    sessions.insert(repo_id.clone(), Arc::new(Mutex::new(session)));
                    Ok(())
                }
            }
        };
        match insert_result {
            Ok(()) => {}
            Err(Some(handle)) => {
                // Lost the race to an identical open: answer with that session rather
                // than a second one built from the same path, because two sessions
                // would mean two watchers, two caches and two ledger entries for one
                // tab. The half-built session drops here, releasing its lanes.
                let snapshot = {
                    let mut session = handle.lock().map_err(lock_error)?;
                    session.snapshot()?
                };
                self.claim_active(&repo_id);
                return Ok(OpenRepositoryResultDto {
                    repo_id: repo_id.as_str().to_string(),
                    snapshot: snapshot.clone(),
                    watch: self.current_watch_notice(&repo_id),
                });
            }
            Err(None) => {
                return Err(
                    ApiError::new("repo.too_many", "error.too_many_repositories")
                        .with_context(self.ledger_capacity().to_string()),
                );
            }
        }
        // The slot is taken the moment the session is reachable, and recorded before
        // anything else can observe the tab: a ledger that lagged `sessions` would let
        // the next `admit` count a free place that is not free.
        if let Ok(mut ledger) = self.ledger.lock() {
            ledger.register(&repo_id);
        }
        // The new tab is the one the user is about to look at, so it takes the Active
        // slot and the tab before it is parked. Claiming before the watcher starts is
        // what keeps a ten-tab restore inside DESIGN 5.6's budget: each open parks
        // its predecessor, so exactly one repository ends the restore watched.
        self.claim_active(&repo_id);
        if let Ok(mut last) = self.last_fetch.lock() {
            last.insert(repo_id.clone(), now_ms());
        }

        if self.watch_starter.is_some() {
            self.start_watcher(&repo_id, &watch_root);
        }

        if stale {
            // First paint used the disk snapshot; recompute status in the
            // background and let the subscribed UI patch itself (4.3).
            //
            // This runs on the read executor rather than a fresh thread (4.12.3), which
            // both bounds concurrent recomputes and stops a ten-tab restore from spawning
            // ten status scans on top of the pool that is already answering their first
            // paints. `open` itself is on the mutation executor, so this is a
            // *fire-and-forget* submit across lanes — legal precisely because it never
            // waits (see the module invariant in `executors`): the mutation worker pushes
            // onto the read inbox and returns to its own loop without blocking, so no
            // worker is ever held while it waits on another. A `Full` refusal costs only
            // freshness — the next watcher tick or an explicit refresh recomputes it, which
            // is the same outcome as the dropped `std::thread` this replaces.
            let router = Arc::clone(self);
            let background_id = repo_id.clone();
            let _ = BlockingPool::read().run_background(move || {
                let _ = router.refresh(background_id.as_str());
            });
        }

        self.emit_snapshot(snapshot.clone());
        Ok(OpenRepositoryResultDto {
            repo_id: repo_id.as_str().to_string(),
            snapshot,
            watch: self.current_watch_notice(&repo_id),
        })
    }

    /// Closes a tab. The session-scoped credential goes with it (2.10.4 "本次不保存"):
    /// "this session" means this opened repository, so keeping the secret in the store after
    /// the user closed the tab would quietly extend a choice they made for one working
    /// session. Windows Credential Manager entries are deliberately left alone — those were
    /// saved by an explicit opt-in and belong to the machine, not to a tab.
    pub fn close(&self, repo_id: &str) -> Result<(), ApiError> {
        let id = Self::repo_id(repo_id)?;
        // DESIGN.md 4.10 「关闭标签时批量取消」, as the backstop to
        // [`Self::jobs_cancel_repo`]. That call is what makes the close arrive promptly; this
        // one is what makes the engine's own invariant true rather than a client convention.
        // The gap it closes is real: the shell's cancel and its close are two invokes, and a
        // second window on the same workspace can start a job between them — without this flip
        // that job would outlive the repository it belongs to, still holding a `git` child,
        // the suspension slot and the credential entry the lines below are about to drop.
        //
        // Before the session is removed, so an in-flight spawn starts dying while the lane is
        // still intact enough to reap it. `cancellable` is honoured inside the manager, so a
        // scheduler tick — which has no Stop affordance — is left alone here exactly as it is
        // by the command.
        let orphaned = self.jobs.cancel_repo(repo_id);
        if !orphaned.is_empty() {
            tracing::info!(
                repo_id = %id,
                cancelled = orphaned.len(),
                "running jobs cancelled by repository close"
            );
        }
        if let Ok(mut watchers) = self.watchers.lock() {
            watchers.remove(&id);
        }
        // The notice describes a live watch, so it dies with the watch; a stale entry would
        // be replayed if the same path were opened again before the new decision landed.
        if let Ok(mut notices) = self.watch_notices.lock() {
            notices.remove(&id);
        }
        if let Ok(mut last) = self.last_fetch.lock() {
            last.remove(&id);
        }
        // A parked pre-rebase snapshot belongs to a live session: once the tab is
        // gone nobody can continue the sequencer through this router, so the
        // entry would hold a `RefSnapshot` for a repository that is closed — and
        // if the same path were reopened, a completing rebase would spend a
        // `before` from a session that no longer exists.
        if let Ok(mut pending) = self.pending_rebase.lock() {
            pending.remove(&id);
        }
        // Stop the fsmonitor daemon this repository's lane may have started, *before* the
        // session leaves the registry — a daemon whose lane has been dropped can no longer be
        // asked politely. Deliberately placed with the registry lock released, unlike the reaps
        // below: `stop_watch_lane` spawns `git fsmonitor--daemon stop` (~9 ms,
        // `.tmp/r81u-daemoncost.log`), and every other repository's status read needs this lock;
        // close-all-folders with ten opted-in repositories would otherwise stall the whole
        // application for ~90 ms with a lock held across child-process waits. Best-effort by
        // design (see [`RepoSession::stop_watch_lane`]): a poisoned session lock or a failing
        // stop leaves one idle daemon, which is strictly better than a close that fails.
        //
        // Suspension does not stop it. 4.7's 「挂起 = 关 watcher」 names the *app's* watcher,
        // and the ownership claim is consumable — stopping on park would leave the resumed
        // repository unable to re-claim, silently killing the opt-in the user asked for, over a
        // saving of one idle process in a state the tab can leave by one click.
        let handle = {
            let sessions = self.sessions.lock().map_err(lock_error)?;
            sessions.get(&id).cloned()
        };
        if let Some(handle) = handle {
            if let Ok(session) = handle.lock() {
                session.stop_watch_lane();
            }
        }
        let mut sessions = self.sessions.lock().map_err(lock_error)?;
        let removed = sessions
            .remove(&id)
            .map(|_| ())
            .ok_or_else(|| ApiError::repo_not_found(repo_id));
        // Only after the session is gone, so a network call still holding the lane cannot
        // be mid-`fill` against an already-forgotten entry.
        if removed.is_ok() {
            if let Ok(mut store) = self.credential_store.lock() {
                store.forget_repo(repo_id);
            }
            // The slot dies with the tab: a ledger entry left behind would occupy a
            // place in the cap forever, and `SuspensionLedger::touch` deliberately
            // refuses to resurrect one, so nothing else would ever clear it.
            if let Ok(mut ledger) = self.ledger.lock() {
                ledger.forget(&id);
            }
            // Parked over-cap answers go with the session for the same reason the credential
            // does: nothing about a *later* large answer proves this repository's parked diff is
            // still wanted, whereas closing the tab proves it is not. Left alone they would hold
            // up to [`crate::app::frames::FRAME_VAULT_BUDGET_BYTES`] for a repository the user
            // already shut, and the only other reaper is the byte budget — which by design fires
            // only when a *later* answer needs the room.
            //
            // Lock order: this nests `sessions → frames`, exactly as the credential and ledger
            // reaps above already do. The nesting is safe because the vault is a *leaf* — its own
            // lock is taken and released inside `release_owned`, and no path from the vault
            // reaches back into a router lock — so it cannot close a cycle with any existing
            // edge. The chunk-pull lane takes the vault alone, which is what keeps a large diff
            // readable while its repository's status pass holds the session lane. The
            // diff cache reap below takes the same shape and the same edge direction:
            // `crate::app::side::DiffCache` is a leaf lock too, and its own doc
            // explains why the release must not be nested the other way round.
            let reaped = self.frames.release_owned(id.as_str());
            if reaped > 0 {
                tracing::debug!(repo_id = %id, reaped, "frame transfers reaped with repository");
            }
            // The diff cache follows the session out for the same reason, with one
            // extra one: a parked frame can still be pulled by a viewer that opened it,
            // whereas a cached *answer* has no consumer once the tab is gone — the next
            // open of this repository reads content that may not even exist yet. And
            // unlike the vault, this store is reached through a lock the diff lanes
            // also take, so leaving entries behind would let a closed tab keep costing
            // the open ones room. `release_owned` is a no-op on an id nobody stored, so
            // the eviction and capacity paths need no special case.
            let cached = self.diff_cache.release(id.as_str());
            if cached > 0 {
                tracing::debug!(repo_id = %id, cached, "diff cache entries reaped with repository");
            }
            // The published-snapshot cell dies with the tab too: the fast path must never
            // answer a repository with a snapshot from a session that no longer exists,
            // and the cell only mirrors session state, so nothing can advance it again.
            // Pruning by the live registry (rather than deleting just `id`) also reaps
            // any entry whose session was replaced by an open-race loser. Lock order:
            // `sessions → published`, and the ledger is a leaf — no path from it reaches
            // back into a router lock.
            if let Ok(mut published) = self.published.lock() {
                let active: HashSet<RepoId> = sessions.keys().cloned().collect();
                published.prune_active(&active);
            }
            // The Active cell must not outlive the tab it names, or the next
            // activation would park a repository that is already gone and treat this
            // one as still being looked at.
            self.clear_active_if(&id);
            // Pushed rather than left to the caller's own bookkeeping: the shell that
            // asked for the close already knows, but a second window showing the same
            // workspace does not (4.12.4 — the event stream is the only cross-window
            // truth).
            self.emit_tab_state(&id, TabLifecycleDto::Closed);
        }
        removed
    }

    /// Makes `repo_id` the one Active repository (DESIGN.md 4.7 「任一时刻只有 1 个
    /// Active」, state diagram 「Active ──切走标签──▶ Suspended ◀──切回标签──」).
    ///
    /// # Why this is a command and not a UI-side flag
    ///
    /// Only the engine can release the resources 挂起 is defined to release, and the
    /// shell's tab order is not evidence of which repository the *engine* last
    /// served: a session restore opens several repositories in sequence, a second
    /// window can activate a tab the first window is not looking at, and a repository
    /// with a job in flight cannot be parked at all. So the shell asks, and the
    /// engine's answer — the returned [`TabStateDto`] — is what the tab renders.
    ///
    /// # What the engine may decline to do
    ///
    /// Parking the repository being left is skipped while a job runs on it (see
    /// [`SuspensionLedger::is_pinned`]), and the returned state then says `active`.
    /// That is why the answer is a lifecycle enum rather than a boolean or `()`: the
    /// shell needs to know that its click did *not* produce a parked tab, or it would
    /// draw a parked badge over a live watcher.
    ///
    /// An unknown `repo_id` is `repo.not_found`; a repository the ledger has never
    /// heard of is registered first, because activation is also how a session restore
    /// adopts a repository it opened before any tab existed.
    pub fn activate_tab(self: &Arc<Self>, repo_id: &str) -> Result<TabStateDto, ApiError> {
        let id = Self::repo_id(repo_id)?;
        let known = self
            .sessions
            .lock()
            .map(|sessions| sessions.contains_key(&id))
            .map_err(lock_error)?;
        if !known {
            return Err(ApiError::repo_not_found(repo_id));
        }

        {
            // Register before the claim, so a first-time activation of a repository
            // the ledger has never heard of (a session restore that opened tabs
            // before any tab existed) is counted in the LRU order it deserves.
            let mut ledger = self.ledger.lock().map_err(lock_error)?;
            ledger.register(&id);
            // Resuming is a use, so the ledger stamps it; parking is not (see
            // `SuspensionLedger::suspend` for why the ordering depends on that). The
            // stamp happens here rather than inside the claim because `open` also
            // claims, and an open that merely re-selects an already-active
            // repository should still move it forward without implying a wake.
            ledger.resume(&id);
        }

        // Both tabs are announced by the claim, so this command and an engine-side
        // claim cannot describe the same transition two different ways.
        self.claim_active(&id);
        self.tab_state(&id)
    }

    /// Gives the Active slot to `repo_id` and parks whoever held it, without waiting
    /// for the shell to ask.
    ///
    /// `open` is itself a claim on the single Active slot: the repository the user
    /// just opened is the one they are about to look at. Leaving the slot untouched
    /// would mean every repository opened before the first tab switch keeps its
    /// watcher and its scanning, and DESIGN.md 5.6 prices the budget (100–150MB, one
    /// live status engine) at *one* Active repository — a ten-tab restore would blow
    /// it before the user clicked anything. The shell's later `activate_tab` for the
    /// tab it actually shows stays authoritative; this only guarantees the invariant
    /// holds in the meantime, including for a repository opened by the CLI
    /// `open-path` path or a second window, where no tab announcement is coming.
    ///
    /// Both halves of the swap are pushed: the parked predecessor and the claimed
    /// tab. A shell that only heard about the park would show a live repository as
    /// selected-and-active when the engine has already moved the slot, and the tab
    /// badge is the only place that state is visible.
    ///
    /// Returns the repository that was parked, if any.
    fn claim_active(self: &Arc<Self>, repo_id: &RepoId) -> Option<RepoId> {
        let previous = {
            let Ok(mut active) = self.active.lock() else {
                return None;
            };
            active
                .replace(repo_id.clone())
                .filter(|prior| prior != repo_id)
        };
        if let Some(prior) = previous.as_ref() {
            self.park_tab(prior);
            if let Ok(prior_state) = self.tab_state(prior) {
                self.emit_tab_state_raw(prior_state);
            }
        }
        // Best effort: the slot is already reassigned, and a session that vanished
        // between the two locks is not something the caller can act on.
        if let Err(error) = self.wake_tab(repo_id) {
            tracing::debug!(repo = %repo_id, code = %error.code, "could not wake claimed repository");
        }
        if let Ok(state) = self.tab_state(repo_id) {
            self.emit_tab_state_raw(state);
        }
        previous
    }

    /// The engine's whole view of the open tabs, for a shell that missed the events.
    pub fn tabs_state(&self) -> Result<TabsStateDto, ApiError> {
        let ids: Vec<RepoId> = self
            .sessions
            .lock()
            .map(|sessions| sessions.keys().cloned().collect())
            .map_err(lock_error)?;
        let mut tabs = Vec::with_capacity(ids.len());
        for id in ids {
            // `tab_state` answers from the ledger plus one session lookup, so the
            // only way it fails here is a tab closed between the two locks. Skipping
            // a repository that vanished mid-read is correct: it is not in the state.
            if let Ok(state) = self.tab_state(&id) {
                tabs.push(state);
            }
        }
        let active = self
            .active
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|id| id.as_str().to_string()));
        Ok(TabsStateDto { tabs, active })
    }

    /// Releases one repository's watcher and change cache (DESIGN.md 5.6's Suspended
    /// row) and records the parked notice in its place.
    ///
    /// A no-op when the repository is already parked, has a job in flight, or is no
    /// longer open — all three mean "leave it alone", and all three are reachable:
    /// the shell may double-click a tab, the job lane pins independently of the tab
    /// lane, and a close can land between the two locks.
    fn park_tab(&self, repo_id: &RepoId) {
        let pinned = self
            .ledger
            .lock()
            .map(|ledger| ledger.is_pinned(repo_id))
            .unwrap_or(false);
        if pinned {
            tracing::debug!(repo = %repo_id, "keeping repository active: job in flight");
            return;
        }
        let suspended = {
            let handle = {
                let Ok(sessions) = self.sessions.lock() else {
                    return;
                };
                sessions.get(repo_id).cloned()
            };
            // A session reached here is already busy in a command, so parking it would
            // suspend a repository whose work is about to emit — the same "leave it
            // alone" answer as the pinned and closed cases above.
            let mut session = match &handle {
                Some(handle) => match handle.lock() {
                    Ok(session) => session,
                    Err(_) => return,
                },
                None => return,
            };
            if session.state() != RepoSessionState::Active {
                None
            } else {
                match session.suspend() {
                    // The session answers for what a parked repository reports,
                    // so the query and the push cannot drift to two different
                    // copies of "parked".
                    Ok(()) => session.park_notice(),
                    Err(error) => {
                        // `suspend` only fails on an illegal edge, which means two
                        // paths raced this session. Report and keep the tab usable:
                        // the state machine already says something, and guessing
                        // here would corrupt it.
                        tracing::error!(repo = %repo_id, code = %error.code, "could not suspend session");
                        None
                    }
                }
            }
        };
        let Some(notice) = suspended else {
            return;
        };
        if let Ok(mut ledger) = self.ledger.lock() {
            ledger.suspend(repo_id);
        }
        // Dropping the handle is what stops the watcher: `WatcherHandle::Drop` flips
        // the stop flag every backend polls, so the thread exits and the OS watch
        // descriptors are freed (4.7 「挂起 = 关 watcher」). The `Parked` notice
        // replaces the one the dead watcher left behind, so `watch_status` keeps
        // answering truthfully while the tab is in the background.
        if let Ok(mut watchers) = self.watchers.lock() {
            watchers.remove(repo_id);
        }
        self.record_watch_notice(repo_id, &notice);
        self.emit_watch_status(repo_id, &notice);
    }

    /// The mirror of [`Self::park_tab`]: re-open the watcher and clear the parked
    /// state, leaving a repository that was never parked untouched.
    ///
    /// No snapshot is emitted here, and none is pre-warmed. DESIGN 4.7's
    /// 「切回先渲染快照再后台刷新」 splits across the two halves: the shell paints the
    /// rows it already holds and then pulls, and [`Self::fetch_snapshot`] is the pull
    /// that makes that honest — a woken session has an empty change cache
    /// ([`RepoSession::suspend`] released it), so the pull does the one real scan the
    /// tab needs, while a tab that never parked answers from memory at zero git cost.
    /// Emitting here instead would put the engine in charge of *when* the shell looks,
    /// which loses the case this exists for: a tab activated while the window was
    /// hidden would notify into a shell that is not reading yet.
    fn wake_tab(self: &Arc<Self>, repo_id: &RepoId) -> Result<(), ApiError> {
        let resumed = {
            let handle = {
                let Ok(sessions) = self.sessions.lock() else {
                    return Ok(());
                };
                sessions.get(repo_id).cloned()
            };
            let Some(handle) = handle else {
                return Err(ApiError::repo_not_found(repo_id.as_str()));
            };
            let mut session = handle.lock().map_err(lock_error)?;
            if session.state() != RepoSessionState::Suspended {
                return Ok(());
            }
            session.resume()?;
            // Read under the same lock as the transition: the root is what the
            // watcher is pointed at, so it must be the one this session owns.
            (true, session.root().to_path_buf())
        };
        if !resumed.0 {
            return Ok(());
        }
        if let Ok(mut ledger) = self.ledger.lock() {
            ledger.resume(repo_id);
        }
        // The notice recorded for a parked repository says `Parked`; if the watcher
        // could not be restarted that would be a lie, and `start_watcher` replaces it
        // with whatever mode actually came up. The guard on an existing handle keeps
        // a repository that was never parked (so never lost its watcher) from being
        // watched twice, which would double every refresh.
        if self.watch_starter.is_some() && !self.is_watched(repo_id) {
            self.start_watcher(repo_id, &resumed.1);
        }
        Ok(())
    }

    /// Whether a live watcher handle exists for this repository.
    fn is_watched(&self, repo_id: &RepoId) -> bool {
        self.watchers
            .lock()
            .map(|watchers| watchers.contains_key(repo_id))
            .unwrap_or(false)
    }

    /// One repository's lifecycle state, read from the ledger and the session.
    fn tab_state(&self, repo_id: &RepoId) -> Result<TabStateDto, ApiError> {
        let suspended = {
            let handle = {
                let Ok(sessions) = self.sessions.lock() else {
                    return Err(ApiError::repo_not_found(repo_id.as_str()));
                };
                sessions.get(repo_id).cloned()
            };
            match handle {
                Some(handle) => {
                    handle.lock().map_err(lock_error)?.state() == RepoSessionState::Suspended
                }
                None => return Err(ApiError::repo_not_found(repo_id.as_str())),
            }
        };
        Ok(TabStateDto {
            repo_id: repo_id.as_str().to_string(),
            state: if suspended {
                TabLifecycleDto::Suspended
            } else {
                TabLifecycleDto::Active
            },
        })
    }

    fn clear_active_if(&self, repo_id: &RepoId) {
        if let Ok(mut active) = self.active.lock() {
            if active.as_ref() == Some(repo_id) {
                *active = None;
            }
        }
    }

    fn emit_tab_state(&self, repo_id: &RepoId, state: TabLifecycleDto) {
        self.emit_tab_state_raw(TabStateDto {
            repo_id: repo_id.as_str().to_string(),
            state,
        });
    }

    fn emit_tab_state_raw(&self, state: TabStateDto) {
        self.emit(ShellEvent::TabChanged(state));
    }

    /// Init a repository then open it (2.11.1 P2).
    pub fn init_repository(
        self: &Arc<Self>,
        path: &str,
    ) -> Result<OpenRepositoryResultDto, ApiError> {
        let factory = self
            .clone_factory
            .as_ref()
            .ok_or_else(|| ApiError::new("init.unavailable", "init.unavailable"))?;
        let destination = std::path::PathBuf::from(path);
        factory()
            .init_repository(&destination)
            .map_err(ApiError::from)?;
        self.open(path)
    }

    /// Clone then open (2.11.1). The destination must not exist; git itself is
    /// the authority on that error.
    ///
    /// The clone lane is armed with this job's Stop flag and handed a repository-less
    /// credential handle (2.11.1 / D36): a clone is the longest network wait in the app and
    /// the one the user is most likely to abort, and it is also the flow where a private
    /// repository asks for a credential before any repository exists to key it against.
    ///
    /// `credential` is that credential, for this clone only. It is resolved *before* the job
    /// is spawned so a blank form answers immediately instead of after a network round trip,
    /// and it is dropped when this call returns — the clone's own [`CredentialHandle`] dies
    /// with the lane, so nothing is kept for the repository that the clone opens afterwards.
    pub fn clone_repository(
        self: &Arc<Self>,
        url: &str,
        destination: &str,
        options: crate::domain::clone::CloneOptions,
        credential: Option<CredentialInputDto>,
    ) -> Result<CloneResultDto, ApiError> {
        let credential = match credential {
            Some(input) => Some(input.into_session().ok_or_else(|| {
                ApiError::new("E_CREDENTIAL_INCOMPLETE", "credential.incomplete")
                    .with_remote(url.to_string())
            })?),
            None => None,
        };
        self.run_job(None, "clone", "job.clone", true, |job| {
            let factory = self
                .clone_factory
                .as_ref()
                .ok_or_else(|| ApiError::new("clone.unavailable", "clone.unavailable"))?;
            let mut origin = factory();
            origin.set_cancellation(job.flag());
            origin.attach_credentials(self.clone_credential_handle());
            let destination_path = std::path::PathBuf::from(destination);
            let outcome = origin
                .clone_repo_with_credential(url, &destination_path, &options, credential.as_ref())
                .map_err(ApiError::from)?;
            // The open is not a courtesy after a partial clone: the parent is a complete
            // repository (D53②, probe53 `N3`), and the user's next action is inside it. Showing
            // a list of missing children without the repository they belong to would leave the
            // user with nothing to act on.
            let open = self.open(destination)?;
            Ok(CloneResultDto::new(open, &outcome))
        })
    }

    fn start_watcher(self: &Arc<Self>, repo_id: &RepoId, root: &std::path::Path) {
        // `open` gates on the starter being present, so `None` here means a new call
        // site forgot the check; returning quietly is safer than unwrapping in the
        // middle of an open that has already succeeded.
        let Some(starter) = self.watch_starter.clone() else {
            return;
        };
        let router = Arc::clone(self);
        let id = repo_id.clone();
        let watch_id = repo_id.clone();
        let start = starter(
            root,
            Arc::new(move |signal| match signal {
                crate::app::watcher::WatchSignal::Changed { paths, full } => {
                    // A lost burst boundary has no scope to offer, so hand the
                    // session an empty scope: session.rs reads that as "recompute
                    // everything", which is the only correct answer (4.4).
                    let empty = [];
                    let dirty: &[std::path::PathBuf] = if full { &empty } else { &paths };
                    let _ = router.refresh_paths(id.as_str(), dirty);
                }
                crate::app::watcher::WatchSignal::Mode(notice) => {
                    // A transition is worth a message even back to `native`: the
                    // banner has to come *down*, and a UI that only ever saw
                    // degraded notices would otherwise leave it up forever.
                    tracing::debug!(repo = %id, ?notice, "file watch mode changed");
                    router.record_watch_notice(&id, &notice);
                    router.emit_watch_status(&id, &notice);
                }
            }),
        );
        // Recorded before the event is emitted so a UI that answers the notice
        // by asking for the current status cannot read a stale cell.
        self.record_watch_notice(&watch_id, &start.notice);
        if let Some(handle) = start.handle {
            if let Ok(mut watchers) = self.watchers.lock() {
                watchers.insert(watch_id.clone(), handle);
            }
        }
        // The *starting* mode is announced only when it needs saying: the strip's
        // default state is native watching, so announcing a healthy open would be
        // noise on every tab (DESIGN.md 5.7 reserves the strip for states the user
        // has to know about). Transitions below have no such filter.
        //
        // `is_degraded` is the same predicate the status strip applies, so the
        // engine cannot push a notice the UI would render nothing for. It is
        // deliberately not `detail.is_some()`: a notice with detail always has a
        // degraded mode ([`WatchNotice::native`] carries none), so a disjunction
        // here would only be a second, drift-prone answer to one question.
        if start.notice.mode.is_degraded() {
            self.emit_watch_status(&watch_id, &start.notice);
        }
    }

    /// Stores the notice a query about this repository should answer with.
    ///
    /// One writer for every producer — the starter's synchronous answer, the
    /// watcher's transitions, and the states the engine chooses for itself (watching
    /// off, session parked) — so [`Self::watch_status`] can never disagree with what
    /// the strip was last told.
    fn record_watch_notice(&self, repo_id: &RepoId, notice: &WatchNotice) {
        if let Ok(mut guards) = self.watch_notices.lock() {
            guards.insert(repo_id.clone(), notice.clone());
        }
    }

    /// Pushes a watcher notice to the UI unconditionally.
    ///
    /// Only ever called for a *change* of mind (the noise filter is at the call
    /// site that reports the mode a repository started in). A recovery back to
    /// `native` has to travel too: the notice it carries is `native` with no
    /// detail, which any "is this worth showing?" filter would drop — and then the
    /// indicator the overflow put on the strip could never come down.
    fn emit_watch_status(&self, repo_id: &RepoId, notice: &WatchNotice) {
        self.emit(ShellEvent::WatchChanged(WatchStatusEvent {
            repo_id: repo_id.as_str().to_string(),
            notice: WatchNoticeDto::from(notice),
        }));
    }

    /// Current live-update state for a repository (DESIGN.md 4.4). The UI needs
    /// it when it attaches to a tab it did not open — a notice emitted before a
    /// window subscribed must still show, or the second window silently looks
    /// healthy on a repository that is only being polled.
    pub fn watch_status(&self, repo_id: &str) -> Result<WatchNoticeDto, ApiError> {
        let id = Self::repo_id(repo_id)?;
        // Resolve the repository first, so an unknown tab reports the same
        // `repo.not_found` as every other command rather than a made-up
        // "nothing is watching".
        let known = self
            .sessions
            .lock()
            .map(|sessions| sessions.contains_key(&id))
            .map_err(lock_error)?;
        if !known {
            return Err(ApiError::repo_not_found(repo_id));
        }
        Ok(self.current_watch_notice(&id))
    }

    /// The last notice recorded for a repository. Repositories with no entry
    /// have no watcher — auto-refresh off, or an open that failed before the
    /// watcher started — which is exactly what [`WatchModeDto::Disabled`] says.
    fn current_watch_notice(&self, repo_id: &RepoId) -> WatchNoticeDto {
        if let Ok(notices) = self.watch_notices.lock() {
            if let Some(notice) = notices.get(repo_id) {
                return WatchNoticeDto::from(notice);
            }
        }
        WatchNoticeDto {
            mode: WatchModeDto::Disabled,
            detail: None,
        }
    }

    pub fn snapshot(&self, repo_id: &str) -> Result<Snapshot, ApiError> {
        self.with_session(repo_id, RepoSession::snapshot)
    }

    /// The pull that answers a [`SnapshotNotice`] (DESIGN.md 4.10 「UI 按需拉取」).
    ///
    /// **This method must never emit.** Every other snapshot-returning lane on the router
    /// notifies, because each one reports a change the engine just caused; a pull reports
    /// a change the engine already notified about, so notifying here would answer the
    /// notice that caused it and loop forever. It is also the reason the lane is a
    /// `RepoCommand` variant rather than another flag on [`Self::refresh`]: "give me what
    /// you have" and "go and check" differ in whether an event follows, and a caller that
    /// gets an event it did not ask for re-enters the pull from its own handler.
    ///
    /// Framing comes from `repo_dispatch`, which owns the vault entry by repository id —
    /// the same `owner` the close path reaps, so a pull that outruns a tab close cannot
    /// strand a payload.
    ///
    /// A pinned repository is answered from [`Self::published`] without touching the
    /// session mutex (DESIGN 4.6 「写期间新读请求可取消重发，不阻塞 UI」): the pin says a
    /// job holds the session for as long as minutes, and this lane runs on one of the
    /// four read-lane threads, so waiting here is one fetching repository starving every
    /// other tab. The published cell holds exactly the snapshot the UI was last notified
    /// of, so the answer is what "give me what you have" means while the write runs. The
    /// ledger is consulted first and the lock never outlives the lookup — same shape as
    /// [`Self::park_tab`]'s pinned check, and a ledger that fails to answer is treated as
    /// unpinned: the conservative direction is today's blocking path.
    pub fn fetch_snapshot(&self, repo_id: &str) -> Result<Snapshot, ApiError> {
        let id = Self::repo_id(repo_id)?;
        let pinned = self
            .ledger
            .lock()
            .map(|mut ledger| {
                let pinned = ledger.is_pinned(&id);
                if pinned {
                    // Same recency stamp `with_session` would have applied; the fast path
                    // must not make an actively-read repository look idle to the LRU.
                    ledger.touch(&id);
                }
                pinned
            })
            .unwrap_or(false);
        if pinned {
            if let Some(snapshot) = self
                .published
                .lock()
                .ok()
                .and_then(|published| published.get(&id))
            {
                return Ok(snapshot);
            }
            // No publication yet (job started before anything was ever published — e.g. an
            // auto-fetch tick on a cold tab): fall through and wait like today.
        }
        self.with_session(repo_id, RepoSession::fetch_snapshot)
    }

    pub fn refresh(&self, repo_id: &str) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_session(repo_id, RepoSession::snapshot)?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Watcher-driven incremental refresh (4.4).
    pub fn refresh_paths(
        &self,
        repo_id: &str,
        dirty: &[std::path::PathBuf],
    ) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_session(repo_id, |session| session.refresh_paths(dirty))?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn stage(
        &self,
        repo_id: &str,
        paths: &[String],
        stage: bool,
    ) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| session.stage(paths, stage))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Hunk-level stage. `context`/`strategy` are the viewer's partition inputs
    /// and are passed through untouched — the session owns their meaning (see
    /// [`crate::app::RepoSession::stage_hunks`]), and this wrapper must not
    /// default them, because "the client sent nothing" and "the client sent the
    /// default" are the same answer only if the router does not invent one.
    pub fn stage_hunks(
        &self,
        repo_id: &str,
        path: &str,
        hunks: &[u32],
        context: Option<u8>,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| {
            session.stage_hunks(path, hunks, context, strategy)
        })?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Hunk-level unstage. Trusted and snapshot-emitting for the same two
    /// reasons as the `unstage_lines` wrapper below: an index mutation on the
    /// `apply_patch(cached)` lane, and the staged row can shrink or vanish
    /// (partial unstage shows `MM`, a full one removes the staged row) while the
    /// staged-diff tab re-reads off the same event.
    pub fn unstage_hunks(
        &self,
        repo_id: &str,
        path: &str,
        hunks: &[u32],
        context: Option<u8>,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| {
            session.unstage_hunks(path, hunks, context, strategy)
        })?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// 「还原此 Hunk」 (DESIGN.md D101): the one hunk-grain write that answers with an
    /// outcome rather than a snapshot, so the wrapper's job is to decide what each arm
    /// *is* — a refusal, a question, or work that happened.
    ///
    /// Refusals cross as error frames (`RevertOutcomeDto::as_result`), which is how
    /// every other hunk lane reports `stage.unmerged_path` / `stage.stale_selection`:
    /// the app's one toast path renders the engine sentence plus the path, and a new
    /// arm the webview forgot to `switch` on would otherwise vanish silently. The two
    /// arms that carry data the user must see before deciding — the region list behind
    /// 「可能覆盖暂存更改」 and the counts of a finished write — travel as values, which
    /// is the split [`crate::api::hunk_revert`] documents.
    ///
    /// The snapshot is emitted for `Done` alone, which is *not* the same test as
    /// `as_result(..).is_ok()`: `ChangedNothing` and `NeedsConfirmation` are honest
    /// answers that wrote nothing, and refreshing every pane for them is the noise the
    /// staging lanes already avoid by emitting after a write rather than after a
    /// refusal.
    pub fn revert_hunks(
        &self,
        repo_id: &str,
        path: &str,
        hunks: &[u32],
        context: Option<u8>,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        viewed_token: Option<&str>,
        confirm: bool,
    ) -> Result<crate::api::hunk_revert::RevertOutcomeDto, ApiError> {
        let outcome = self.with_trusted_session(repo_id, |session| {
            session.revert_hunks(path, hunks, context, strategy, viewed_token, confirm)
        })?;
        outcome.as_result(path)?;
        if matches!(
            outcome,
            crate::api::hunk_revert::RevertOutcomeDto::Done { .. }
        ) {
            if let Ok(snapshot) = self.snapshot(repo_id) {
                self.emit_snapshot(snapshot);
            }
        }
        Ok(outcome)
    }

    pub fn stage_lines(
        &self,
        repo_id: &str,
        path: &str,
        lines: &[crate::api::advanced::StageLineDto],
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.stage_lines(path, lines))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Line-level unstage (TASK-line-unstage): the snapshot event matters more
    /// here than for most writes — the staged row can shrink or vanish
    /// (partial unstage shows `MM`, a full one removes the staged row), and the
    /// staged-diff tab re-reads off the same event.
    pub fn unstage_lines(
        &self,
        repo_id: &str,
        path: &str,
        lines: &[crate::api::advanced::StageLineDto],
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.unstage_lines(path, lines))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// 3-way staging read (DESIGN.md 2.11.2). A plain read: the alignment is derived
    /// from content the caller could already fetch pane by pane, so it needs no
    /// trust gate — unlike the write below.
    pub fn three_way_read(
        &self,
        repo_id: &str,
        path: &str,
    ) -> Result<crate::api::advanced::ThreeWayReadDto, ApiError> {
        self.with_session(repo_id, |session| session.three_way_read(path))
    }

    /// 3-way staging write. Trusted like every other index mutation: this is the
    /// same `apply_patch(cached)` lane `stage_lines` uses, so it inherits the same
    /// gate rather than inventing a weaker one. The snapshot event is what closes
    /// the dialog's loop — the staged row's badge changes as soon as regions land.
    pub fn three_way_stage(
        &self,
        repo_id: &str,
        path: &str,
        choices: &[crate::api::advanced::ThreeWayChoiceDto],
    ) -> Result<crate::api::advanced::ThreeWayStageResultDto, ApiError> {
        let result =
            self.with_trusted_session(repo_id, |session| session.three_way_stage(path, choices))?;
        // Emitted from the DTO's own snapshot rather than a fresh read: the session
        // already produced the post-write snapshot, and a second one would be a
        // second answer to "what is staged now" for the same write.
        self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }

    pub fn commit(
        &self,
        repo_id: &str,
        message: &str,
        paths: &[String],
        amend: bool,
        amend_options: Option<crate::api::AmendOptionsDto>,
        options: crate::api::CommitOptionsDto,
    ) -> Result<CommitResultDto, ApiError> {
        let before = if amend {
            Some(self.snapshot_refs(repo_id)?)
        } else {
            None
        };
        let options = self.effective_commit_options(options);
        let scope = self.protected_scope(repo_id);
        let result = self.with_trusted_session(repo_id, move |session| {
            // A plain commit only appends, which protection deliberately allows; an
            // amend *replaces* the tip the remote already has. Force push is itself
            // refused on a protected branch, so letting the amend through would hand
            // the user a branch that can never be pushed again — a worse trap than the
            // refusal, because it is discovered later and is harder to undo
            // (2.10.4 已交付 ①). Inside the session so no checkout can move HEAD
            // between the read and the decision.
            if amend {
                Self::refuse_if_head_protected(session, &scope)?;
            }
            session.commit(message, paths, amend, amend_options, options)
        })?;
        if let Some(before) = before {
            if let Ok(after) = self.snapshot_refs(repo_id) {
                self.record_undo(
                    repo_id,
                    UndoKind::Amend,
                    Some(crate::app::oplog::summary_oid(&result.id)),
                    before,
                    after,
                );
            }
        }
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    pub fn commit_and_push(
        &self,
        repo_id: &str,
        message: &str,
        paths: &[String],
        amend: bool,
        amend_options: Option<crate::api::AmendOptionsDto>,
        options: crate::api::CommitOptionsDto,
    ) -> Result<CommitAndPushResultDto, ApiError> {
        let options = self.effective_commit_options(options);
        let scope = self.protected_scope(repo_id);
        let result = self.with_trusted_session(repo_id, move |session| {
            // Same rule as [`Self::commit`]: only the amend half rewrites a tip that
            // already exists. Refusing here rather than after the write also avoids the
            // worse failure of this lane — a protected tip rewritten *and* the push
            // attempted, which on a protected branch is the one combination that
            // produces a diverged branch on both sides at once.
            if amend {
                Self::refuse_if_head_protected(session, &scope)?;
            }
            session.commit_and_push(message, paths, amend, amend_options, options)
        })?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    pub fn rollback(
        &self,
        repo_id: &str,
        paths: &[String],
        delete_added: bool,
    ) -> Result<RollbackResultDto, ApiError> {
        let result =
            self.with_trusted_session(repo_id, |session| session.rollback(paths, delete_added))?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    /// 「取得此版本」 (DESIGN.md 2.12). Trust-gated like `rollback` — this write
    /// replaces worktree files, so an untrusted repository must not run it.
    ///
    /// `run_hooks` comes from the 2.11.2 「Git hooks 开关」 settings cell here, not from the
    /// request: this write has no per-request hooks field (there is no dialog asking), so the
    /// global switch is the only answer, and reading it at this layer keeps the resolved value
    /// on the call rather than buried in the lane. (The session *can* now see the policy — the
    /// hooks cell is attached to it — but restore passes the bool explicitly because its
    /// argv builder in `domain/restore.rs` is gated on the value, so making it read the cell
    /// instead would just move the same read one layer down for no gain.) The snapshot emit
    /// is best-effort like every other write arm: the lane already refreshed the session
    /// cache, so a failed re-read only costs the push, not the truth.
    pub fn restore_from_commit(
        &self,
        repo_id: &str,
        commit: &str,
        paths: &[String],
        confirm: bool,
    ) -> Result<crate::api::RestoreOutcomeDto, ApiError> {
        let run_hooks = self.run_hooks();
        let result = self.with_trusted_session(repo_id, move |session| {
            session.restore_from_commit(commit, paths, confirm, run_hooks)
        })?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    pub fn ignore(
        &self,
        repo_id: &str,
        paths: &[String],
        target: crate::api::IgnoreTargetDto,
    ) -> Result<IgnoreResultDto, ApiError> {
        let result = self.with_trusted_session(repo_id, |session| session.ignore(paths, target))?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    /// Ignored-path listing (DESIGN.md 2.11.1). Deliberately `with_session`, not
    /// `with_trusted_session`: the listing is read-only and is the explanation a
    /// user needs *before* deciding whether to trust a repository. The write side
    /// (`ignore`) keeps its trust gate because it edits `.gitignore`.
    pub fn list_ignored(&self, repo_id: &str) -> Result<IgnoredListDto, ApiError> {
        self.with_session(repo_id, |session| session.ignored_files())
    }

    /// Read one ignore file's body (DESIGN.md gap ④). Same `with_session`
    /// reasoning as `list_ignored`: opening the file is a read the user needs
    /// before trusting the repository, and the read lanes refuse oversized
    /// bodies before allocating, so an untrusted repo cannot cost more than a
    /// stat here.
    pub fn read_ignore_file(
        &self,
        repo_id: &str,
        address: &str,
    ) -> Result<crate::api::IgnoreFileDto, ApiError> {
        self.with_session(repo_id, |session| session.read_ignore_file(address))
    }

    /// Replace one ignore file's body (DESIGN.md gap ④). `with_trusted_session`
    /// because this writes a worktree file, exactly like `ignore` above; the
    /// snapshot re-emit matters more here than for the append lane — editing
    /// `.gitignore` can change which paths the change list shows, which is the
    /// whole point of the editor.
    pub fn save_ignore_file(
        &self,
        repo_id: &str,
        address: &str,
        body: &str,
        token: Option<&str>,
    ) -> Result<crate::api::IgnoreFileDto, ApiError> {
        let result = self.with_trusted_session(repo_id, |session| {
            session.save_ignore_file(address, body, token)
        })?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    /// Read one worktree file for the inline editor (DESIGN.md 2.3 「✎ 编辑」).
    /// `with_session`, for the same reason as `read_ignore_file`: opening a file
    /// is a read the user needs *before* trusting the repository, and the read
    /// lane refuses an over-limit file from its `stat` alone, so an untrusted repo
    /// cannot make this cost more than one `stat` plus one bounded read.
    pub fn read_file_body(
        &self,
        repo_id: &str,
        path: &str,
    ) -> Result<crate::api::WorktreeFileReadDto, ApiError> {
        self.with_session(repo_id, |session| session.read_file_body(path))
    }

    /// Write one worktree file from the inline editor (DESIGN.md 2.3).
    /// `with_trusted_session` because it writes, exactly like `save_ignore_file`;
    /// the snapshot re-emit is the point rather than a courtesy — the change list
    /// is the surface the user came from, and a file whose content just changed
    /// while its row still says what it said before is the state that makes people
    /// distrust a Git client.
    #[allow(clippy::too_many_arguments)]
    pub fn save_file_body(
        &self,
        repo_id: &str,
        path: &str,
        text: &str,
        terminator: crate::api::EditTerminatorDto,
        final_newline: crate::api::EditFinalNewlineDto,
        bom: bool,
        eol: crate::api::EolProfileDto,
        token: Option<&str>,
    ) -> Result<crate::api::WorktreeFileSaveDto, ApiError> {
        let result = self.with_trusted_session(repo_id, |session| {
            session.save_file_body(path, text, terminator, final_newline, bom, eol, token)
        })?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    pub fn delete_untracked(&self, repo_id: &str, paths: &[String]) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.delete_untracked(paths))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Baseline-aimed single-file read behind the Diff header (gap ⑦). No
    /// snapshot is emitted: a read that changes nothing must not invalidate the
    /// caches the change list is built from.
    pub fn diff(
        &self,
        repo_id: &str,
        path: &str,
        baseline: &crate::api::DiffBaselineDto,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<FileDiffDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.diff(path, baseline, strategy, context)
        })
    }

    /// Staged-scope read (HEAD vs index) behind `kind: 'staged'` tabs.
    pub fn staged_diff(
        &self,
        repo_id: &str,
        path: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<FileDiffDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.staged_diff(path, strategy, context)
        })
    }

    pub fn commit_diff(
        &self,
        repo_id: &str,
        id: &str,
        path: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<FileDiffDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.commit_diff(id, path, strategy, context)
        })
    }

    /// Raw bytes of one image side (2.12.4 image viewer). The only accessor in
    /// this file that returns `Vec<u8>` rather than a DTO — see
    /// [`RepoSession::image_bytes`] for why the payload skips serialisation.
    pub fn image_bytes(
        &self,
        repo_id: &str,
        path: &str,
        side: crate::api::ImageSideDto,
        rev: Option<&str>,
    ) -> Result<Vec<u8>, ApiError> {
        self.with_session(repo_id, |session| session.image_bytes(path, side, rev))
    }

    pub fn log(
        &self,
        repo_id: &str,
        frontier: &[LogFrontierDto],
        roots: &[String],
        limit: u32,
        filter: &LogFilterDto,
    ) -> Result<LogPageDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.log(frontier, roots, limit, filter)
        })
    }

    pub fn log_detail(&self, repo_id: &str, id: &str) -> Result<CommitDetailDto, ApiError> {
        self.with_session(repo_id, |session| session.commit_detail(id))
    }

    pub fn branch_tree(&self, repo_id: &str) -> Result<BranchTreeDto, ApiError> {
        self.with_session(repo_id, |session| session.branch_tree())
    }

    pub fn recent_messages(
        &self,
        repo_id: &str,
        limit: u32,
    ) -> Result<RecentMessagesDto, ApiError> {
        self.with_session(repo_id, |session| session.recent_messages(limit))
    }

    /// What `commit.template` would prefill (DESIGN.md 2.2 ✎ 提交模板). Read-only
    /// and not trust-gated as a whole — the per-layer gate lives in
    /// [`RepoSession::commit_template`], where the layer that chose the path is
    /// known. The commit panel asks this on open, so a refusal here would leave a
    /// configured user with no affordance and no explanation.
    pub fn commit_template(&self, repo_id: &str) -> Result<CommitTemplateDto, ApiError> {
        self.with_session(repo_id, |session| session.commit_template())
    }

    pub fn checkout_revision(&self, repo_id: &str, id: &str) -> Result<Snapshot, ApiError> {
        let summary = crate::app::oplog::summary_oid(id);
        let snapshot = self.with_undo(repo_id, UndoKind::Checkout, Some(summary), |session| {
            session.checkout_revision(id)
        })?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn checkout_branch(&self, repo_id: &str, name: &str) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_undo(
            repo_id,
            UndoKind::Checkout,
            Some(name.to_string()),
            |session| session.checkout_branch(name),
        )?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Pre-checked switch (DESIGN.md 2.10.4). Undo is only recorded when HEAD
    /// actually moved: a blocked request changed nothing and would otherwise offer
    /// an undo that undoes the user's next operation.
    pub fn checkout_branch_smart(
        &self,
        repo_id: &str,
        name: &str,
    ) -> Result<CheckoutOutcomeDto, ApiError> {
        self.run_checkout(repo_id, name, |session| session.checkout_branch_smart(name))
    }

    /// Smart Checkout: Stash and Switch (DESIGN.md 2.10.4).
    pub fn checkout_branch_stashing(
        &self,
        repo_id: &str,
        name: &str,
    ) -> Result<CheckoutOutcomeDto, ApiError> {
        self.run_checkout(repo_id, name, |session| {
            session.checkout_branch_stashing(name)
        })
    }

    /// Discard Checkout (DESIGN.md 2.10.4). The shell is responsible for the
    /// confirmation - the settings gate (behavior.confirmDangerousActions) lives
    /// client-side because the engine has no user to ask.
    pub fn checkout_branch_discarding(
        &self,
        repo_id: &str,
        name: &str,
    ) -> Result<CheckoutOutcomeDto, ApiError> {
        self.run_checkout(repo_id, name, |session| {
            session.checkout_branch_discarding(name)
        })
    }

    /// Unstage-and-Switch (DESIGN.md 2.10.4 「已暂存的删除」): the only exit offered when a
    /// row is blocked because the index already recorded its removal. Undo is recorded the
    /// same way as the other verbs — the undoable event is the ref move, and the unstage
    /// itself needs no undo record because it is the reversible half: `reset -- <path>`
    /// leaves the worktree alone (measured `CC2`/`CC5`), so the user can stage the removal
    /// again from the changed list.
    pub fn checkout_branch_unstaging(
        &self,
        repo_id: &str,
        name: &str,
    ) -> Result<CheckoutOutcomeDto, ApiError> {
        self.run_checkout(repo_id, name, |session| {
            session.checkout_branch_unstaging(name)
        })
    }

    /// Re-read of the untracked blockers a checkout 「改名」 would move (DESIGN.md 2.10.4
    /// 「未跟踪文件将被覆盖」 / D123). Read-only, so it skips the trust gate like
    /// [`Self::stash_rename_blockers`]: the dialog is asking what is in the way, and an
    /// untrusted repository is entitled to that answer before it is asked to trust anything.
    pub fn checkout_rename_blockers(
        &self,
        repo_id: &str,
        name: &str,
    ) -> Result<crate::api::CheckoutRenameBlockersDto, ApiError> {
        self.with_session(repo_id, |session| session.checkout_rename_blockers(name))
    }

    /// 「改名」 then the refused switch (DESIGN.md 2.10.4 / D123). Trust-gated as a write,
    /// and run through [`Self::with_undo`] so the switch records the same undo entry the
    /// other checkout verbs do.
    ///
    /// It composes through `with_undo` rather than [`Self::run_checkout`] because the payload
    /// is wider than a checkout outcome: the rename list has to survive to the shell, and
    /// `run_checkout` is typed to the outcome alone. The emit condition is therefore spelled
    /// out here instead of inherited — `Switched` behaves exactly as in `run_checkout`, and
    /// the extra arm is the reason this is not `run_checkout` at all: a rename that landed and
    /// a switch that refused again moved files on disk — each one is now an untracked row in
    /// the changed list — while returning no `Switched` arm. Emitting only on `Switched` would
    /// leave the shell painting the pre-rename tree under a dialog that just told the user the
    /// files were renamed. Same rule as [`Self::stash_rename_and_apply`]: the engine repaints
    /// whenever its command touched the disk.
    pub fn checkout_rename_and_switch(
        &self,
        repo_id: &str,
        name: &str,
    ) -> Result<crate::api::CheckoutRenameSwitchDto, ApiError> {
        let result = self.with_undo(
            repo_id,
            UndoKind::Checkout,
            Some(name.to_string()),
            |session| session.checkout_rename_and_switch(name),
        )?;
        match &result.outcome {
            CheckoutOutcomeDto::Switched { snapshot, .. } => {
                self.emit_snapshot(snapshot.clone());
            }
            CheckoutOutcomeDto::Blocked { .. } if !result.renamed.is_empty() => {
                // Re-read rather than reuse: the refusal carries a plan, not a snapshot,
                // and the honest picture is the one that includes the renames that did land.
                let snapshot = self.snapshot(repo_id)?;
                self.emit_snapshot(snapshot);
            }
            CheckoutOutcomeDto::Blocked { .. } => {}
        }
        Ok(result)
    }

    /// Shared shape of the three checkout requests: trust gate, one undo record
    /// for the ref move, snapshot event only when work actually moved.
    fn run_checkout(
        &self,
        repo_id: &str,
        name: &str,
        action: impl FnOnce(&mut RepoSession) -> Result<CheckoutOutcomeDto, ApiError>,
    ) -> Result<CheckoutOutcomeDto, ApiError> {
        let outcome =
            self.with_undo(repo_id, UndoKind::Checkout, Some(name.to_string()), action)?;
        // A Smart Checkout that reported conflicts on restore still emits: HEAD moved,
        // the worktree carries the markers and the shell has to show both. The undo
        // record below only describes the ref move, so undoing such a switch moves back
        // to the branch and leaves the conflict state to the conflict banner, which is
        // why the outcome keeps the stash entry rather than dropping it.
        if let CheckoutOutcomeDto::Switched { snapshot, .. } = &outcome {
            self.emit_snapshot(snapshot.clone());
        }
        Ok(outcome)
    }

    /// Core keeps the repository root authoritative; the shell only opens the
    /// returned absolute path (2.12.4 Reveal).
    pub fn reveal(&self, repo_id: &str, path: &str) -> Result<String, ApiError> {
        let relative = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        self.with_session(repo_id, |session| {
            let root: PathBuf = session.root().to_path_buf();
            Ok(root.join(relative.as_str()).to_string_lossy().to_string())
        })
    }

    /// Absolute path of a file for the external-tool lane, gated on repository
    /// trust (2.13.2). A tool template is user configuration that *executes*, so
    /// 4.10 refuses it inside a repository that still carries unreviewed
    /// executable configuration: the same gate the write lane uses.
    pub fn tool_path(&self, repo_id: &str, path: &str) -> Result<String, ApiError> {
        let relative = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        self.with_trusted_session(repo_id, |session| {
            let root: PathBuf = session.root().to_path_buf();
            Ok(root.join(relative.as_str()).to_string_lossy().to_string())
        })
    }

    /// The repository root for the external-tool lane's read handle, under the same
    /// trust gate as [`Self::tool_path`].
    ///
    /// This exists because the alternative was measured. The lane needs a root to
    /// build its `CliGit` handle, and it used to take one out of
    /// [`Self::snapshot`] — a full working-tree scan (`merged_changes` plus up to
    /// two `git diff --numstat` spawns, 54.0 ms + 79.8 ms on a 580-file tree against
    /// a 5.9 ms floor, `.tmp/probe89.log`) that also mints a generation and writes
    /// the snapshot cache, all paid per preview and per launch to read one string.
    /// A root is repository state the session already holds, so it is answered from
    /// there.
    pub fn tool_root(&self, repo_id: &str) -> Result<PathBuf, ApiError> {
        self.with_trusted_session(repo_id, |session| Ok(session.root().to_path_buf()))
    }

    /// The router's single publication point: every snapshot the UI is told about is
    /// first offered to the published-snapshot ledger (DESIGN 4.6 「写期间新读请求可
    /// 取消重发，不阻塞 UI」), so the cell `fetch_snapshot` answers a pinned repository
    /// from always holds the very value the UI last painted.
    ///
    /// A rejected publication is only a debug line: the reject means the ledger already
    /// holds a *newer* generation, so the fast path would answer better than this call
    /// could, and the notice is emitted regardless — the ledger must never change what
    /// the UI is told, only what a blocked reader may be spared.
    fn emit_snapshot(&self, snapshot: Snapshot) -> Snapshot {
        let published = self
            .published
            .lock()
            .ok()
            .map(|published| published.publish(&snapshot));
        if matches!(published, Some(false)) {
            tracing::debug!(
                repo = %snapshot.repo_id,
                generation = snapshot.generation,
                "keeping the newer published snapshot: stale publication refused"
            );
        }
        self.emit(ShellEvent::Snapshot(SnapshotNotice::from(&snapshot)));
        snapshot
    }

    // ---- M4/M5 operation facade ----

    pub fn operation_state(&self, repo_id: &str) -> Result<GitOpStateDto, ApiError> {
        self.with_session(repo_id, |session| session.operation_state())
    }

    pub fn stash_list(&self, repo_id: &str) -> Result<StashListDto, ApiError> {
        self.with_session(repo_id, |session| session.stash_list())
    }

    pub fn remotes(&self, repo_id: &str) -> Result<RemoteListDto, ApiError> {
        self.with_session(repo_id, |session| session.remotes())
    }

    pub fn add_remote(&self, repo_id: &str, remote: &RemoteDto) -> Result<OkDto, ApiError> {
        self.with_trusted_session(repo_id, |session| session.add_remote(remote))
    }

    /// Removing a remote is deliberately available in a restricted repository
    /// (2.13.2): it is the repair path for the poisoned `.git/config` that made the
    /// repository restricted. Gating it behind the same trust decision the payload
    /// is waiting on would strand the user — accepting trust to delete one remote
    /// also enables every other executable key in that file. The `GIT_TRACE`
    /// measurement that shows removal spawns no external program is documented on
    /// the adapter implementation in [`crate::adapters::cli`].
    pub fn remove_remote(&self, repo_id: &str, name: &str) -> Result<OkDto, ApiError> {
        self.with_session(repo_id, |session| session.remove_remote(name))
    }

    pub fn set_remote_url(&self, repo_id: &str, name: &str, url: &str) -> Result<OkDto, ApiError> {
        self.with_trusted_session(repo_id, |session| session.set_remote_url(name, url))
    }

    pub fn rename_remote(&self, repo_id: &str, old: &str, new: &str) -> Result<OkDto, ApiError> {
        self.with_trusted_session(repo_id, |session| session.rename_remote(old, new))
    }

    /// Per-remote credential situation (2.11 credential panel). Read-only and
    /// deliberately not trust-gated: the panel is the *diagnosis* surface for a poisoned
    /// configuration too, and `credential_present` only runs the helper chain the user's
    /// own global config names — never a helper the repository supplies, which is what
    /// [`crate::domain::credentials::CredentialHelperScope`] guarantees.
    pub fn credential_targets(
        &self,
        repo_id: &str,
    ) -> Result<crate::api::advanced::CredentialTargetsDto, ApiError> {
        self.with_session(repo_id, |session| session.credential_targets())
    }

    /// Saves a credential for one remote's host. Not trust-gated: the payload is typed by
    /// the user about a *host*, not about this repository's content, and refusing it in a
    /// restricted repository would block the one action (authenticate to my own remote)
    /// that a user reaching a login dialog is trying to take. The repository's config is
    /// still not consulted for which helper runs.
    pub fn credential_save(
        &self,
        repo_id: &str,
        remote: &str,
        credential: crate::api::advanced::CredentialInputDto,
        keep: bool,
    ) -> Result<crate::api::advanced::CredentialActionDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.credential_save(remote, credential, keep)
        })
    }

    pub fn credential_forget(
        &self,
        repo_id: &str,
        remote: &str,
    ) -> Result<crate::api::advanced::CredentialActionDto, ApiError> {
        self.with_session(repo_id, |session| session.credential_forget(remote))
    }

    /// Linked working copies (DESIGN.md 2.9.2 "Worktree"). Read-only and not
    /// trust-gated: the listing is the evidence a user weighs *before* trusting a
    /// repository, and it prints only paths and ref names the user already knows.
    pub fn worktrees(
        &self,
        repo_id: &str,
    ) -> Result<crate::api::advanced::WorktreeListDto, ApiError> {
        self.with_session(repo_id, |session| session.worktrees())
    }

    /// Dirty badges for the worktree panel (DESIGN.md 2.9.2 「路径 + 分支 + dirty 标记」).
    ///
    /// Trust-gated inside the session, not here: the gate belongs next to the measurement
    /// that requires it, and [`Self::worktrees`] beside it must stay ungated so an
    /// untrusted repository can still be inspected (see [`Self::submodules`] for the same
    /// split).
    pub fn worktree_dirties(
        &self,
        repo_id: &str,
    ) -> Result<crate::api::advanced::WorktreeDirtiesDto, ApiError> {
        self.with_session(repo_id, |session| session.worktree_dirties())
    }

    /// Submodule rows (DESIGN.md 2.9.2, 采纳 3). Read-only and not trust-gated,
    /// for the same reasons as [`Self::worktrees`] and the identity read: every
    /// spawn is a listing command that executes nothing, and the manifest's URLs
    /// reach only the pure parser (the write lanes that would connect anywhere
    /// are not on this wire).
    pub fn submodules(
        &self,
        repo_id: &str,
    ) -> Result<crate::api::advanced::SubmoduleListDto, ApiError> {
        self.with_session(repo_id, |session| session.submodules())
    }

    /// Initialises and/or updates the selected children (2.9.2 "Update / Init").
    ///
    /// A job, unlike the worktree actions, because of what it spawns: `submodule
    /// update --init` clones every selected child, and a child with real history is a
    /// network download of unbounded size. The task center exists for exactly the
    /// operation whose duration the user cannot predict.
    ///
    /// `cancellable: false`, and that is a measured statement about the current
    /// adapters rather than a shortcut: [`crate::adapters::cli::CliGit`]'s spawn path
    /// takes no cancellation flag (only [`crate::adapters::cli::CliSync`] carries the
    /// [`super::session::RepoSession::set_cancellation`] authority), so a Stop button
    /// here would flip a bit nothing polls, mark the job "Cancelled" and leave git
    /// cloning into the user's working tree. A missing Stop is an honest limitation; a
    /// Stop that lies about a partially cloned child is not. Wiring the flag into this
    /// lane's spawn is the prerequisite for changing this argument, not the button.
    ///
    /// `run_hooks` is resolved here for the same reason the commit lane's is: this is the
    /// layer that sees the settings document as a whole, and filling an absent field keeps
    /// the tri-state honest on the way to the task center. The session no longer needs this
    /// fill to be correct — it reads the same [`crate::domain::hooks::HookPolicy`] cell — so
    /// what this line still buys is that the resolved value is *visible on the request* the
    /// job records, rather than being decided inside a lane after the fact.
    pub fn submodule_update(
        &self,
        repo_id: &str,
        mut request: crate::api::advanced::SubmoduleUpdateRequestDto,
    ) -> Result<crate::api::advanced::SubmoduleMutationDto, ApiError> {
        if request.run_hooks.is_none() {
            request.run_hooks = Some(self.run_hooks());
        }
        // `local_transport` is deliberately absent from this resolution: no setting may
        // enable it, because the whole point of the per-call override is that it is
        // chosen for one visible refusal the user has just read (D53③). A global
        // "allow local submodule transport" toggle would turn a per-click security
        // decision into an ambient one.
        let mutation = self.run_job(
            Some(repo_id),
            "submodule-update",
            "job.submodule_update",
            false,
            // Not `with_armed_session`: arming would install this job's flag on the
            // *sync* lane, and this operation never touches that lane. A flag that
            // nothing in this call polls is worse than no flag — it would outlive the
            // call and be read by the next fetch's spawn. `with_session` rather than
            // `with_trusted_session` for the same reason as [`Self::worktree_add`]: the
            // session applies the gate next to the measurement that justifies it, and a
            // second owner in the router would only obscure which layer decides.
            |_job| self.with_session(repo_id, |session| session.submodule_update(request)),
        )?;
        // The listing is not part of the snapshot, so the snapshot the shell shows is
        // refreshed separately — and it genuinely changes: an update that populates a
        // child adds a gitlink whose state the commit panel displays.
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(mutation)
    }

    /// Copies the manifest URL into this clone's config for the selected children
    /// (2.9.2 "Sync").
    ///
    /// Not a job and not trust-gated — see [`super::session::RepoSession::submodule_sync`]
    /// for the measurements behind both choices. It rewrites config in two files and
    /// spawns once, so the panel's own busy state covers its duration; putting it in the
    /// task center would cost the user a click to open a list to read an entry that was
    /// finished before they got there.
    pub fn submodule_sync(
        &self,
        repo_id: &str,
        request: crate::api::advanced::SubmoduleSyncRequestDto,
    ) -> Result<crate::api::advanced::SubmoduleMutationDto, ApiError> {
        let mutation = self.with_session(repo_id, |session| session.submodule_sync(request))?;
        // A sync moves a child's remote URL, which is what the row's `url_sync` badge
        // reports; the working tree is untouched, so no gitlink state changes. The
        // snapshot is still refreshed for the same reason every other mutation
        // refreshes it: not because a change is expected, but because "nothing
        // happened" must be an observation rather than an assumption.
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(mutation)
    }

    /// Creates a linked working copy (2.9.2).
    ///
    /// Uses plain `with_session` even though it is a write: the trust gate is applied
    /// inside [`RepoSession::worktree_add`], next to the measurement that explains why it
    /// is needed (`git worktree add` fires `post-checkout`, so it can run
    /// repository-authored code). Moving the check here would separate the decision from
    /// its evidence, and the gate is idempotent, so a second one would only obscure which
    /// layer owns it.
    pub fn worktree_add(
        &self,
        repo_id: &str,
        mut request: crate::api::advanced::WorktreeAddRequestDto,
    ) -> Result<crate::api::advanced::WorktreeMutationDto, ApiError> {
        // Same resolution order as the commit lane: an explicit request wins, otherwise the
        // global "Run Git hooks" setting decides. The session could resolve this itself now
        // (its lanes carry the policy cell), and the fill stays anyway because this lane's
        // request is the worktree lane's only hooks input — an argv builder in
        // `domain/worktree.rs` that reads no policy — so the value has to be concrete on the
        // request regardless of who computes it. Filling here makes the resolved answer
        // visible in the command that gets logged.
        if request.run_hooks.is_none() {
            request.run_hooks = Some(self.run_hooks());
        }
        self.with_session(repo_id, move |session| session.worktree_add(request))
    }

    /// Removes one linked working copy (2.9.2). `force` arrives from a confirmation dialog
    /// that has to spell out what it discards; nothing upstream defaults it.
    pub fn worktree_remove(
        &self,
        repo_id: &str,
        path: &str,
        force: bool,
    ) -> Result<crate::api::advanced::WorktreeMutationDto, ApiError> {
        self.with_session(repo_id, |session| session.worktree_remove(path, force))
    }

    /// Forgets registrations whose directory is gone (2.9.2 "Prune"). Not trust-gated and
    /// not a job: it drops no user data (the working copy is already missing), spawns git
    /// once, and is the recovery action a user reaches for precisely when a repository has
    /// become unusable.
    pub fn worktree_prune(
        &self,
        repo_id: &str,
        dry_run: bool,
    ) -> Result<crate::api::advanced::WorktreeMutationDto, ApiError> {
        self.with_session(repo_id, move |session| session.worktree_prune(dry_run))
    }

    // ---- Git LFS (DESIGN.md 2.10.4 / D88) ----

    /// The LFS panel read: gate plus one page of pointer rows (2.10.4 状态表
    /// 「LFS 不可用 → 以指针展示」).
    ///
    /// Read-only and deliberately **not** trust-gated, on the same reasoning the
    /// worktree and submodule listings already give: this is the evidence a user weighs
    /// *before* accepting a repository, and refusing it would hide exactly the state that
    /// explains why the repository is restricted. What it spawns is three listing reads
    /// (`git lfs env`, `version`, `ls-files -l`) plus in-process file reads of the first
    /// [`crate::domain::lfs::POINTER_SCAN_CUTOFF`] bytes of candidate paths; no filter,
    /// hook or remote is contacted. When git-lfs itself is missing this still answers —
    /// with `lfs.binary_missing` in the gate — because a blank table would claim the
    /// repository has no LFS content, which is a different fact.
    pub fn lfs_status(&self, repo_id: &str) -> Result<crate::api::lfs::LfsStatusDto, ApiError> {
        self.with_session(repo_id, |session| session.lfs_status())
    }

    /// Preview of `git lfs install --local` (2.10.4's 「安装 LFS」 advice).
    ///
    /// `Ok(None)` means there is nothing to install, and the panel hides the action on
    /// that answer rather than showing a button whose only demonstration is that it lies.
    /// A preview is a read, so unlike [`Self::lfs_install`] it is not trust-gated: a user
    /// needs to see *what an install would change* — including that `core.hooksPath`
    /// points outside this working copy — before deciding to accept the repository.
    pub fn lfs_install_preview(
        &self,
        repo_id: &str,
    ) -> Result<Option<crate::api::lfs::LfsInstallPreviewDto>, ApiError> {
        self.with_session(repo_id, |session| session.lfs_install_preview())
    }

    /// Decide a fetch — download objects without touching the working tree.
    ///
    /// A decision is a read: it spawns nothing and writes nothing, so it is not
    /// trust-gated. Gating the *preview* behind trust would force the user to accept a
    /// repository in order to learn what the transfer would do, which is the order of
    /// operations DESIGN 2.7 forbids. The refusal reasons (`blocked`, `nothing_to_do`,
    /// `empty_scope`) travel inside the answer rather than as errors precisely so the
    /// dialog can show them: a refused transfer is an outcome, not a malfunction.
    pub fn lfs_plan_fetch(
        &self,
        repo_id: &str,
        scope: crate::api::lfs::LfsScopeDto,
    ) -> Result<crate::api::lfs::LfsPlanDecisionDto, ApiError> {
        self.with_session(repo_id, move |session| session.lfs_plan_fetch(&scope))
    }

    /// Decide a pull — download **and** materialise the real content.
    ///
    /// Same non-gating as [`Self::lfs_plan_fetch`], and worth stating separately because
    /// the *run* this preview leads to is the one that executes the repository's
    /// `filter.lfs.smudge` (see [`Self::lfs_run`]). Previewing it must stay cheap and
    /// permission-free; running it must not be.
    pub fn lfs_plan_pull(
        &self,
        repo_id: &str,
        scope: crate::api::lfs::LfsScopeDto,
    ) -> Result<crate::api::lfs::LfsPlanDecisionDto, ApiError> {
        self.with_session(repo_id, move |session| session.lfs_plan_pull(&scope))
    }

    /// Decide a push, optionally pinned to a named remote.
    ///
    /// `remote: None` resolves exactly the way the Push button resolves — upstream first,
    /// then a listed `origin`, else [`crate::ports::E_LFS_NO_REMOTE`] — because a panel
    /// that shows 「推送」 next to 「推送 LFS 对象」 must not have them mean two different
    /// repositories. The resolution lives in the session
    /// ([`RepoSession::lfs_plan_push`]) and is shared with the run, so a plan and the
    /// transfer that follows it cannot name different remotes.
    pub fn lfs_plan_push(
        &self,
        repo_id: &str,
        scope: crate::api::lfs::LfsScopeDto,
        remote: Option<&str>,
    ) -> Result<crate::api::lfs::LfsPlanDecisionDto, ApiError> {
        self.with_session(repo_id, move |session| {
            session.lfs_plan_push(&scope, remote)
        })
    }

    /// Run a plan the engine just produced.
    ///
    /// # Why this is trust-gated
    ///
    /// [`Self::with_armed_session`] enforces trust, and for this lane that is not
    /// belt-and-braces: `git lfs pull` smudges through `filter.lfs.smudge`, and a
    /// repository's own `.git/config` is what names that program — the exact key
    /// [`crate::domain::trust`] lists among the executable settings (its
    /// `filter.lfs.clean` fixture). `fetch` and `push` are gated for the same reason even
    /// though they do not smudge: git-lfs re-reads that same config for the endpoint and
    /// concurrency settings, and a lane with two arms where only one is gated is a lane
    /// where the gate can be forgotten. This is also why the *preview* commands above are
    /// not gated — the check belongs on the side effect, not on the reading.
    ///
    /// # Why it is a job, and a cancellable one
    ///
    /// One fetch addresses every object a selection points at, which is a network
    /// transfer of a size neither this client nor the user can predict; DESIGN.md 4.12.3
    /// requires long operations to live in the task center. `cancellable: true` is
    /// honest here in a way it could not be for [`Self::submodule_update`]: this lane's
    /// adapter *is* [`crate::adapters::cli::CliSync`], whose spawn path polls the flag
    /// [`RepoSession::set_cancellation`] installs — and the session hands the same flag to
    /// the LFS lane
    /// ([`RepoSession::attach_lfs`]'s sibling in `session.rs`), so one Stop press kills
    /// the child that is actually running.
    ///
    /// # `dry_run`
    ///
    /// Passed through to git-lfs's own `--dry-run`, which `fetch` and `push` accept and
    /// `pull` does not (measured: `pull --dry-run` exits 127 `unknown flag`, which
    /// [`crate::domain::lfs_fetch::SpawnError::NoDryRun`] reports as its own message key).
    /// Refusing rather than silently substituting a `fetch` preview is deliberate: the
    /// user asked what the *pull* would do, and a fetch preview omits the checkout half —
    /// the half that overwrites working-tree files.
    ///
    /// # Snapshot
    ///
    /// The report carries a fresh [`Snapshot`] exactly when the run rewrote working-tree
    /// files, and the router forwards it to the shell as a snapshot event rather than
    /// recomputing one. A fetch that only filled the object cache deliberately carries
    /// `None`: re-walking 100k files to announce that nothing a change row describes has
    /// changed would cost ~289 ms of measured status time for no new fact.
    pub fn lfs_run(
        &self,
        repo_id: &str,
        plan: crate::api::lfs::LfsPlanDto,
        dry_run: bool,
    ) -> Result<crate::api::lfs::LfsRunReportDto, ApiError> {
        // The job kind groups rows in the task center by what they touch, and the verb is
        // already in the plan's tag — a `kind` invented here would be a second, drift-prone
        // answer to a question the DTO already settles. Kebab-case to match every existing
        // kind (`push-tag`, `submodule-update`), which is also the string the task center
        // falls back to when a message key is missing.
        let kind = match plan {
            crate::api::lfs::LfsPlanDto::FetchAll
            | crate::api::lfs::LfsPlanDto::FetchPaths { .. } => "lfs-fetch",
            crate::api::lfs::LfsPlanDto::PullAll
            | crate::api::lfs::LfsPlanDto::PullPaths { .. } => "lfs-pull",
            crate::api::lfs::LfsPlanDto::PushAll { .. }
            | crate::api::lfs::LfsPlanDto::PushObjectIds { .. } => "lfs-push",
        };
        // One title per verb: the row is the only sign of life during a download the user
        // cannot size, and 「Download files」 versus 「Update files」 is the difference
        // between 「I can keep working」 and 「my working tree is changing」.
        let title_key = match plan {
            crate::api::lfs::LfsPlanDto::FetchAll
            | crate::api::lfs::LfsPlanDto::FetchPaths { .. } => "job.lfs_fetch",
            crate::api::lfs::LfsPlanDto::PullAll
            | crate::api::lfs::LfsPlanDto::PullPaths { .. } => "job.lfs_pull",
            crate::api::lfs::LfsPlanDto::PushAll { .. }
            | crate::api::lfs::LfsPlanDto::PushObjectIds { .. } => "job.lfs_push",
        };
        let report = self.run_job(Some(repo_id), kind, title_key, true, |job| {
            self.with_armed_session(repo_id, job, move |session| {
                session.run_lfs_plan(&plan, dry_run)
            })
        })?;
        if let Some(snapshot) = report.snapshot.clone() {
            self.emit_snapshot(snapshot);
        }
        Ok(report)
    }

    /// Install the LFS filters and hooks for *this repository only* (2.10.4's 「安装 LFS」
    /// action, whose preview [`Self::lfs_install_preview`] produces).
    ///
    /// `force` replaces hooks git-lfs does not own, so it has no default anywhere in the
    /// pipeline: the dialog sets it only after naming the files in the way, taken from
    /// [`crate::api::lfs::LfsInstallPreviewDto::foreign_hooks`] — the same engine scan
    /// that decides whether the option is offered at all
    /// ([`crate::api::lfs::LfsInstallPreviewDto::force_available`]).
    ///
    /// Trust-gated through [`Self::with_trusted_session`] rather than
    /// [`Self::with_armed_session`], and the difference is the whole point: arming
    /// installs a Stop flag, and a flag nothing polls is worse than no flag — it outlives
    /// this call and is read by the next fetch's spawn. There is nothing to poll here:
    /// `git lfs install --local` is one short local spawn (measured to finish in the same
    /// spawn-bound cost class as `git lfs env`), so the panel's busy state covers it and a
    /// task-center row would be a list to open in order to read a line that finished
    /// before it rendered — the reasoning [`Self::submodule_sync`] already applies. What
    /// *is* required is the trust check, because this writes both `.git/config` and
    /// `.git/hooks/*`, and a hook is executable code the next user to touch this
    /// repository will run.
    pub fn lfs_install(
        &self,
        repo_id: &str,
        force: bool,
    ) -> Result<Option<crate::api::lfs::LfsInstallPreviewDto>, ApiError> {
        let preview =
            self.with_trusted_session(repo_id, move |session| session.install_lfs_local(force))?;
        // Writing `filter.lfs.*` into `.git/config` is a config change of the kind the
        // restricted-state scan reads, so the snapshot is refreshed for the same reason
        // every other mutation refreshes it: not because a change is expected, but so that
        // "nothing happened" stays an observation rather than an assumption.
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(preview)
    }

    /// Fetches one remote, or every remote when `remote` is `None` (2.4.1 toolbar "Fetch"
    /// and the branch menu's per-remote fetch). Returns what the fetch actually did, so the
    /// UI can tell an interrupted fetch apart from a refused one instead of showing a
    /// snapshot and letting the user guess.
    pub fn fetch(&self, repo_id: &str, remote: Option<&str>) -> Result<FetchResultDto, ApiError> {
        let result = self.run_job(Some(repo_id), "fetch", "job.fetch", true, |job| {
            self.with_armed_session(repo_id, job, |session| session.fetch(remote))
        })?;
        self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }

    /// Unshallow, under the same job kind as a fetch: the task center groups by
    /// kind, and to the user this *is* a fetch — one that happens to be the
    /// expensive, do-it-once kind. Only the title differs, so the Stop button,
    /// the notification and the eviction guard all behave exactly as they do for
    /// the fetch the user could have run instead.
    pub fn fetch_unshallow(
        &self,
        repo_id: &str,
        remote: Option<&str>,
    ) -> Result<FetchResultDto, ApiError> {
        let result = self.run_job(Some(repo_id), "fetch", "job.fetch_unshallow", true, |job| {
            self.with_armed_session(repo_id, job, |session| session.unshallow(remote))
        })?;
        self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }

    /// "Fetch all remotes" (2.11.1). The per-remote progress callback is this job's
    /// progress line, so the task center bar moves before each remote is contacted — a
    /// fetch that stalls on the third of five is the case the bar exists for.
    pub fn fetch_all(&self, repo_id: &str) -> Result<FetchResultDto, ApiError> {
        let result = self.run_job(Some(repo_id), "fetch", "job.fetch_all", true, |job| {
            self.with_armed_session(repo_id, job, |session| {
                session.fetch_all(Some(&|fraction| job.progress(fraction)))
            })
        })?;
        self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }

    pub fn pull(
        &self,
        repo_id: &str,
        mut options: PullOptionsDto,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<PullResultDto, ApiError> {
        // The hook answer is resolved at this layer because this is the layer holding the
        // `git.runHooks` cell; the DTO's `None` means "the user expressed no opinion", and
        // only a setting can turn that into a yes or a no (2.13.1 作用域, D27).
        if options.run_hooks.is_none() {
            options.run_hooks = Some(self.run_hooks());
        }
        let result = self.run_job(Some(repo_id), "pull", "job.pull", true, |job| {
            self.with_armed_session(repo_id, job, |session| {
                session.pull(options, remote, branch)
            })
        })?;
        self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }

    pub fn push(&self, repo_id: &str, options: PushOptionsDto) -> Result<PushResultDto, ApiError> {
        if options.force_with_lease {
            // An explicit target is a branch this force push will rewrite too:
            // guarding only the local source name would let a protected target
            // be force-pushed from an unprotected source branch. Trim the same
            // way the session does so leading/trailing spaces cannot dodge the
            // pattern check.
            self.ensure_branch_writable(repo_id, &options.branch)?;
            if let Some(target) = options.remote_branch.as_deref().map(str::trim) {
                if target != options.branch {
                    self.ensure_branch_writable(repo_id, target)?;
                }
            }
        }
        let result = self.run_job(Some(repo_id), "push", "job.push", true, |job| {
            self.with_armed_session(repo_id, job, |session| session.push(options))
        })?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    /// Opens the Update Project dialog (DESIGN.md 2.9.7, audit ②).
    ///
    /// Read-only against the repository — the prune half is a dry run — and
    /// deliberately *not* wrapped in a job row. The task center exists for operations
    /// the user has to decide about while they wait; a row per dialog opening would
    /// bury the fetches and pushes that actually matter, and Stop would be offered for
    /// a call that writes nothing. That exemption has a cost: the dry run contacts
    /// every remote, so the dialog can wait on the network with no Stop button. It is
    /// still the right trade — the same wait already happens behind 「Fetch Now」's
    /// sibling paths, the answer degrades honestly
    /// ([`crate::domain::update::PRUNE_UNAVAILABLE`] travels in the payload rather than
    /// becoming an empty list), and a cancellable preview would need a job row for the
    /// one thing the row was removed to avoid.
    ///
    /// The protected list is snapshotted here rather than inside the session so the
    /// dialog's refusal reasons — and the update the user then confirms — are decided
    /// by the list as it read when they opened it (D40).
    pub fn update_preview(
        &self,
        repo_id: &str,
    ) -> Result<crate::api::advanced::UpdatePreviewResultDto, ApiError> {
        let scope = self.protected_scope(repo_id);
        let mut result =
            self.with_trusted_session(repo_id, |session| session.update_preview(&scope))?;
        // The preview reads the repository through lanes the watcher may not have seen
        // yet (a prune dry run does not invalidate the snapshot cache, and the dialog is
        // opened from a toolbar button the user may have pressed seconds after an
        // external change). Emitting the snapshot it carried keeps the rest of the
        // window — the change tree behind the dialog, the ↑/↓ counts — on the same read
        // the checkboxes are computed from, instead of showing two generations at once.
        result.snapshot = self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }

    /// Update Project proper (DESIGN.md 2.9.7 「merge / rebase / 是否 stash 本地变更 /
    /// 是否清理已删除分支」): one cancellable job wrapping park → pull → restore → clean.
    ///
    /// # Why a job, and why this one is stoppable
    ///
    /// Its middle half is a fetch plus a merge, i.e. exactly the network operation
    /// 4.12.3 makes stoppable. The difference from a plain pull is the tail: a loop of
    /// local `branch -d` calls that never re-enters the sync lane, so the adapter's own
    /// polling cannot see Stop. The flag therefore also travels into the session
    /// ([`RepoSession::set_cancellation`] → [`RepoSession::cancel_requested`]), and the
    /// session asks it *between* deletes — after the restore, which is the point where
    /// stopping has no cost. An earlier cut-off point would leave the parked work in the
    /// stash, i.e. turn 「I want it to stop」 into 「your changes disappeared」.
    ///
    /// # Why the undo capture is written out by hand
    ///
    /// [`Self::with_undo`] cannot be used here: it takes the session through
    /// [`Self::with_session`], which does not arm the Stop flag, and arming from outside
    /// the lock would let a second operation on the same repository swap the flag under
    /// a spawn that already started. So this lane does what `with_undo` does — before
    /// snapshot, run, after snapshot, [`Self::record_undo`] — around
    /// [`Self::with_armed_session`], and pays for the duplication with the two things
    /// `with_undo` cannot express: a payload that must be read *before* the run and a
    /// refusal to record at all mid-operation (below).
    ///
    /// # When nothing is recorded, and why that is the safe answer
    ///
    /// A pull that stops on a conflict has already moved refs — measured for rebase,
    /// HEAD detaches at the first upstream commit while the branch ref stays put and
    /// `.git/rebase-merge` appears — so a naive before/after pair differs and would be
    /// stored as a resumable state. While a sequencer or an unmerged index lives,
    /// `restore_refs` is exactly the wrong tool: its branch loop rewrites branch refs
    /// *before* it tries the checkout git refuses, corrupting the operation the user is
    /// mid-way through. So the record is skipped while [`Self::operation_running`] says
    /// blocked, and the user finishes or aborts the conflict first — the same resolution
    /// order D52 gives the rebase lane ([`Self::park_rebase`]). Skipping is also honest
    /// about the other half of what an update did: the file-level result was never
    /// undoable, so the record only ever promised the refs.
    ///
    /// The summary is HEAD's branch, read from the before-snapshot rather than re-read
    /// after the run: an update never checks anything out, so both snapshots name the
    /// same branch, and re-reading after a half-failed run risks naming nothing while the
    /// undo row has to say what it did. Detached HEAD has no name in the snapshot, so the
    /// record carries no summary — the row then shows the kind label alone, which is
    /// truthful, rather than a placeholder the engine invented.
    pub fn update_project(
        &self,
        repo_id: &str,
        mut options: crate::api::advanced::UpdateOptionsDto,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<crate::api::advanced::UpdateResultDto, ApiError> {
        // Same resolution as [`Self::pull`], and it has to happen here rather than in the
        // pull call this lane makes internally: the update's merge commit is the run the
        // user is actually approving, so the settings cell must speak for it.
        if options.pull.run_hooks.is_none() {
            options.pull.run_hooks = Some(self.run_hooks());
        }
        // Snapshot the protection answer once, before the job row exists: a settings
        // save during a long update must not change which branches this run deletes
        // (2.10.4, D40 — the list at click time is the one enforced).
        let scope = self.protected_scope(repo_id);
        let before = self.snapshot_refs(repo_id)?;
        let result = self.run_job(Some(repo_id), "update", "job.update", true, |job| {
            self.with_armed_session(repo_id, job, |session| {
                session.update_project(options, remote, branch, &scope)
            })
        })?;
        // Only a run that ended settled is undoable. A run whose restore left the work in
        // the stash still moved refs, and the record describes exactly those refs, so
        // `stash_failed` does not suppress it; a run that landed inside a conflict or a
        // paused sequencer must not record (see the doc above).
        if !self.operation_running(repo_id) {
            if let Ok(after) = self.snapshot_refs(repo_id) {
                self.record_undo(
                    repo_id,
                    UndoKind::Update,
                    before.head_ref.clone(),
                    before,
                    after,
                );
            }
        }
        self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }

    pub fn create_branch(
        &self,
        repo_id: &str,
        name: &str,
        at: Option<&str>,
        checkout: bool,
    ) -> Result<Snapshot, ApiError> {
        let snapshot = self
            .with_trusted_session(repo_id, |session| session.create_branch(name, at, checkout))?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn rename_branch(&self, repo_id: &str, old: &str, new: &str) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.rename_branch(old, new))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Deletes a local branch (2.4.1 branch context menu).
    ///
    /// The protected list is consulted by name, like [`Self::delete_remote_branch`]:
    /// deleting the local half of a protected branch is the same loss the remote half
    /// is refused for, and an unguarded local row made the protection look decorative —
    /// the menu says 「受保护」while the command still worked (2.10.4 已交付 ②). Checked
    /// before the undo capture so a refusal leaves no oplog entry.
    pub fn delete_branch(
        &self,
        repo_id: &str,
        name: &str,
        force: bool,
    ) -> Result<Snapshot, ApiError> {
        self.ensure_branch_writable(repo_id, name)?;
        let snapshot = self.with_undo(
            repo_id,
            UndoKind::DeleteBranch,
            Some(name.to_string()),
            |session| session.delete_branch(name, force),
        )?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn set_upstream(
        &self,
        repo_id: &str,
        branch: &str,
        upstream: &str,
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.set_upstream(branch, upstream))?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn create_tag(
        &self,
        repo_id: &str,
        name: &str,
        at: Option<&str>,
        message: Option<&str>,
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.create_tag(name, at, message))?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn delete_tag(&self, repo_id: &str, name: &str) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| session.delete_tag(name))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Branch/commit compare (2.14.2); read-only, so no trust gate.
    pub fn compare(
        &self,
        repo_id: &str,
        left: &str,
        right: &str,
        mode: crate::api::CompareModeDto,
        limit: u32,
        cursor: Option<u32>,
    ) -> Result<crate::api::CompareDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.compare(left, right, mode, limit, cursor)
        })
    }

    /// Commit-vs-local-checkout compare (DESIGN.md 2.14.2 「Compare with Local」).
    /// Read-only like [`Self::compare`], so no trust gate.
    pub fn compare_local(
        &self,
        repo_id: &str,
        rev: &str,
    ) -> Result<crate::api::CompareLocalDto, ApiError> {
        self.with_session(repo_id, |session| session.compare_local(rev))
    }

    /// Pushes one tag as a network job so the Task Center can show progress.
    pub fn push_tag(
        &self,
        repo_id: &str,
        name: &str,
    ) -> Result<crate::api::advanced::OkDto, ApiError> {
        crate::domain::refname::validate_ref_name(name).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(name)
        })?;
        let result = self.run_job(Some(repo_id), "push-tag", "job.pushTag", true, |job| {
            self.with_armed_session(repo_id, job, |session| {
                session.push_tag(name)?;
                Ok(crate::api::advanced::OkDto::new())
            })
        })?;
        Ok(result)
    }

    /// Deletes a branch on the remote (2.4.1 remote branch context menu), as a
    /// network job so the Task Center reports progress like push/fetch do.
    ///
    /// Ref-name and protected-branch rules are enforced here, before the trust
    /// gate touches the network: deleting the remote half of a protected branch
    /// is the most destructive form of the operation, so it obeys the same
    /// `branch.protected` rule the force-push path applies (2.11.3).
    ///
    /// Deliberately NOT routed through `with_undo` (unlike local `delete_branch`):
    /// a remote ref is not restorable by this app -- another client can push over
    /// or past the removed branch between now and any undo, so an undo entry would
    /// be a false promise, which the undo contract (DESIGN.md 2.9.4 "禁止: push
    /// 结果 / 他人远程分支不提供撤销") explicitly forbids.
    pub fn delete_remote_branch(
        &self,
        repo_id: &str,
        name: &str,
        remote: Option<&str>,
    ) -> Result<Snapshot, ApiError> {
        crate::domain::refname::validate_ref_name(name).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(name)
        })?;
        self.ensure_branch_writable(repo_id, name)?;
        let snapshot = self.run_job(
            Some(repo_id),
            "delete-remote-branch",
            "job.deleteRemoteBranch",
            true,
            |job| {
                self.with_armed_session(repo_id, job, |session| {
                    session.delete_remote_branch(name, remote)
                })
            },
        )?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn stash_push(
        &self,
        repo_id: &str,
        message: Option<&str>,
        include_untracked: bool,
        keep_index: bool,
        paths: &[String],
    ) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| {
            session.stash_push(message, include_untracked, keep_index, paths)
        })?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Apply/pop outcome: the snapshot event is emitted only when work actually
    /// moved (the clean and the conflicted case both moved it), the same guard
    /// [`RepoRouter::run_checkout`] uses. A pre-check refusal touched nothing, so
    /// emitting a snapshot for it would repaint the shell from a state that has not
    /// changed and imply the operation ran. The outcome object additionally carries
    /// the paths this apply turned conflicted so the shell can pick the
    /// qualified-success copy without guessing (2.14.1 冲突路由).
    pub fn stash_apply(
        &self,
        repo_id: &str,
        id: &str,
        pop: bool,
    ) -> Result<StashApplyOutcomeDto, ApiError> {
        let outcome = self.with_trusted_session(repo_id, |session| session.stash_apply(id, pop))?;
        if let StashApplyOutcomeDto::Applied { snapshot, .. } = &outcome {
            self.emit_snapshot(snapshot.clone());
        }
        Ok(outcome)
    }

    /// Re-read of the 「改名」 blockers for one entry (2.10.4 / D123). Read-only, so
    /// it skips the trust gate like the other stash readers — the dialog is asking
    /// what is in the way, and an untrusted repository is entitled to that answer
    /// before it is asked to trust anything.
    pub fn stash_rename_blockers(
        &self,
        repo_id: &str,
        id: &str,
    ) -> Result<crate::api::StashBlockersDto, ApiError> {
        self.with_session(repo_id, |session| session.stash_rename_blockers(id))
    }

    /// 「改名」 then the refused verb (2.10.4 / D123). Trust-gated as a write.
    ///
    /// Two snapshot cases, and the second is the reason this method is not just
    /// [`RepoRouter::stash_apply`] with a prefix: a rename that succeeded and a
    /// retry that refused again moved files (each one is now an untracked row in the
    /// changed list — measured, `.tmp/stashprobe-1212/out12.log`) while returning no
    /// `Applied` arm. Emitting only on `Applied` would leave the shell painting the
    /// pre-rename tree under a dialog that says the files were moved. The rule the
    /// method therefore keeps is the one every other write keeps — *the engine
    /// repaints whenever its command touched the disk* — instead of making each
    /// caller remember that `renamed.len() > 0` means "refresh too".
    pub fn stash_rename_and_apply(
        &self,
        repo_id: &str,
        id: &str,
        pop: bool,
    ) -> Result<crate::api::StashRenameApplyDto, ApiError> {
        let result =
            self.with_trusted_session(repo_id, |session| session.stash_rename_and_apply(id, pop))?;
        match &result.outcome {
            StashApplyOutcomeDto::Applied { snapshot, .. } => {
                self.emit_snapshot(snapshot.clone());
            }
            StashApplyOutcomeDto::Blocked { .. } if !result.renamed.is_empty() => {
                // Re-read rather than reuse: nothing in this call carries a snapshot
                // (the retry declined before its own one), and the honest picture is
                // the one that includes the renames that did land.
                let snapshot = self.snapshot(repo_id)?;
                self.emit_snapshot(snapshot);
            }
            StashApplyOutcomeDto::Blocked { .. } => {}
        }
        Ok(result)
    }

    /// File list of one entry (2.14.1 双击看 diff): read-only, so no trust gate
    /// and no snapshot event — the viewer renders each path through
    /// [`RepoRouter::stash_diff`].
    pub fn stash_show(&self, repo_id: &str, id: &str) -> Result<StashShowDto, ApiError> {
        self.with_session(repo_id, |session| session.stash_show(id))
    }

    /// One file of one entry, rendered (2.14.1 双击看 diff). Read-only for the
    /// same reason as [`RepoRouter::stash_show`], and it takes the `untracked`
    /// flag from the listing rather than re-deriving it: the listing already had
    /// to enumerate the third parent to know the path, and re-resolving it per
    /// file would repeat that walk for every click.
    pub fn stash_diff(
        &self,
        repo_id: &str,
        id: &str,
        path: &str,
        untracked: bool,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<crate::api::FileDiffDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.stash_diff(id, path, untracked, strategy, context)
        })
    }

    /// Export one entry as a `.patch` (2.14.3). Read-only like the other stash
    /// readers, so an untrusted repository can still be inspected and its work
    /// handed to someone else (the same stance as `commit_patch`).
    pub fn stash_patch(
        &self,
        repo_id: &str,
        id: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        self.with_session(repo_id, |session| session.stash_patch(id, strategy))
    }

    /// Create Branch from Stash (2.14.1). Ref-name rules are validated here,
    /// matching the other surfaces that name a new branch; protected-branch
    /// rules do not apply because the branch is newly created and nothing the
    /// user protects gets rewritten (same reasoning as plain `create_branch`).
    pub fn stash_create_branch(
        &self,
        repo_id: &str,
        id: &str,
        name: &str,
    ) -> Result<StashApplyOutcomeDto, ApiError> {
        crate::domain::refname::validate_ref_name(name).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(name)
        })?;
        let outcome =
            self.with_trusted_session(repo_id, |session| session.stash_create_branch(id, name))?;
        // HEAD moved and the entry was popped (or kept on conflict): the shell
        // shows the new branch state either way. A pre-check refusal returns
        // before the ref is even created, so there is nothing new to show.
        if let StashApplyOutcomeDto::Applied { snapshot, .. } = &outcome {
            self.emit_snapshot(snapshot.clone());
        }
        Ok(outcome)
    }

    pub fn stash_drop(&self, repo_id: &str, id: &str) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| session.stash_drop(id))?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn reset_to(
        &self,
        repo_id: &str,
        id: &str,
        mode: ResetModeDto,
        ack: bool,
    ) -> Result<Snapshot, ApiError> {
        // Guarded in every mode, `Soft` included: keeping the changes staged says
        // nothing about the ref, and the ref still moves backwards -- which is the
        // exact loss protection exists to prevent.
        let summary = crate::app::oplog::summary_oid(id);
        let snapshot =
            self.head_branch_guarded(repo_id, UndoKind::Reset, Some(summary), |session| {
                session.reset_to(id, mode, ack)
            })?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn undo_commit(&self, repo_id: &str) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.head_branch_guarded(repo_id, UndoKind::Reset, Some("undo".into()), |session| {
                session.undo_commit()
            })?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Revert commits, whole or file-by-file (2.11.4 `:535`/`:536`).
    ///
    /// The commit options are resolved here rather than sent: a revert commit is a commit
    /// like any other, so 「运行 Git 提交钩子」 and 「Git: 签名」 have to apply to it
    /// whether the caller passed them or not (a log context menu has no commit panel to
    /// carry them). An absent option means "follow the setting", which is what
    /// [`Self::effective_commit_options`] exists to say.
    pub fn revert(
        &self,
        repo_id: &str,
        ids: &[String],
        no_commit: bool,
        paths: Option<&[String]>,
        mainline: Option<usize>,
        options: crate::api::CommitOptionsDto,
    ) -> Result<Snapshot, ApiError> {
        let options = self.effective_commit_options(options);
        let snapshot = self.with_trusted_session(repo_id, |session| {
            session.revert(ids, no_commit, paths, mainline, options)
        })?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn cherry_pick(
        &self,
        repo_id: &str,
        ids: &[String],
        no_commit: bool,
        mainline: Option<usize>,
    ) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| {
            session.cherry_pick(ids, no_commit, mainline)
        })?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn drop_commit(&self, repo_id: &str, id: &str) -> Result<Snapshot, ApiError> {
        let summary = crate::app::oplog::summary_oid(id);
        let snapshot =
            self.head_branch_guarded(repo_id, UndoKind::DropCommit, Some(summary), |session| {
                session.drop_commit(id)
            })?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// DESIGN.md 2.11.4 「Drop Selected Changes」.
    ///
    /// Returns the engine's answer instead of only a snapshot, because the status list cannot
    /// show a history rewrite: without `route`/`replayed`/`conflictPending` the toast can only
    /// say "done", which is the wrong sentence when the commit was removed entirely and the
    /// wrong reassurance when a replay stopped on a conflict. The snapshot is still emitted, so
    /// every other pane converges on the same state the toast describes.
    pub fn drop_commit_paths(
        &self,
        repo_id: &str,
        id: &str,
        paths: &[String],
    ) -> Result<DropChangesDto, ApiError> {
        let summary = crate::app::oplog::summary_oid(id);
        let (changes, snapshot) =
            self.head_branch_guarded(repo_id, UndoKind::DropCommit, Some(summary), |session| {
                // Snapshot *after* the write: a rewrite is invisible until the status and log are
                // re-read, and a partial drop's `conflictPending` is only knowable once the
                // sequencer has had its turn.
                let changes = session.drop_commit_paths(id, paths)?;
                Ok((changes, session.snapshot()?))
            })?;
        self.emit_snapshot(snapshot);
        Ok(changes)
    }

    pub fn reword(&self, repo_id: &str, id: &str, message: &str) -> Result<Snapshot, ApiError> {
        // Guarded even when HEAD has moved past `id`: rewording an old commit replays
        // every child onto a new branch line, which rewrites the shared history the
        // protected ref points at either way.
        let summary = crate::app::oplog::summary_oid(id);
        let snapshot =
            self.head_branch_guarded(repo_id, UndoKind::Reword, Some(summary), |session| {
                session.reword(id, message)
            })?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn merge(
        &self,
        repo_id: &str,
        id: &str,
        no_ff: bool,
        message: Option<&str>,
    ) -> Result<MergeOutcomeDto, ApiError> {
        let outcome =
            self.with_trusted_session(repo_id, |session| session.merge(id, no_ff, message))?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(outcome)
    }

    pub fn rebase_state(&self, repo_id: &str) -> Result<RebaseStateDto, ApiError> {
        self.with_session(repo_id, |session| session.rebase_state())
    }

    pub fn start_rebase(
        &self,
        repo_id: &str,
        upstream: &str,
        new_base: Option<&str>,
        todo: Option<RebaseTodoDto>,
    ) -> Result<Snapshot, ApiError> {
        // Snapshot before the sequencer exists: a rebase that stops on a
        // conflict leaves this as the only record of where the branch was
        // (probe case 2), and `settle_rebase_undo` needs it when the operation
        // finally ends — possibly several user steps from now.
        let before = self.snapshot_refs(repo_id)?;
        let summary = crate::app::oplog::summary_oid(new_base.unwrap_or(upstream));
        // A rebase replays the branch's commits onto a new base, rewriting every ref
        // it touches, so it goes through the same refusal. Not routed through
        // `head_branch_guarded`: a rebase's undo entry is parked and settled when the
        // sequencer ends, not captured by `with_undo` here -- but the HEAD read reuses
        // the one guarded ladder. A refusal returns before `park_rebase`, so a
        // protected branch leaves no parked state behind.
        let scope = self.protected_scope(repo_id);
        let snapshot = self.with_session(repo_id, |session| {
            session.ensure_trusted()?;
            Self::refuse_if_head_protected(session, &scope)?;
            session.start_rebase(upstream, new_base, todo)
        })?;
        if let Ok(id) = Self::repo_id(repo_id) {
            self.park_rebase(&id, before, Some(summary));
        }
        self.settle_rebase_undo(repo_id);
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn rebase_continue(&self, repo_id: &str) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| session.rebase_continue())?;
        self.settle_rebase_undo(repo_id);
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn rebase_skip(&self, repo_id: &str, ack: bool) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| session.rebase_skip(ack))?;
        self.settle_rebase_undo(repo_id);
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn rebase_abort(&self, repo_id: &str, ack: bool) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| session.rebase_abort(ack))?;
        self.settle_rebase_undo(repo_id);
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn mark_resolved(&self, repo_id: &str, paths: &[String]) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.mark_resolved(paths))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Resolve conflicts by removing the paths — see
    /// [`RepoSession::resolve_by_removal`](super::session::RepoSession::resolve_by_removal)
    /// for why this is its own verb rather than `mark_resolved` with a flag.
    ///
    /// Trusted-session gated like every other write, and the snapshot is emitted for
    /// the same reason: the row the user acted on is gone from the tree, and a panel
    /// that keeps offering the item after it succeeded is a panel that invites a
    /// second deletion.
    pub fn resolve_by_removal(
        &self,
        repo_id: &str,
        paths: &[String],
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.resolve_by_removal(paths))?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn continue_operation(
        &self,
        repo_id: &str,
        message: Option<&str>,
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.continue_operation(message))?;
        // The generic lane can finish a rebase (the Commit box offers it while a
        // rebase is paused), so the parked pre-rebase snapshot is settled here
        // too — otherwise the undo would only appear when the user happens to
        // use the banner's dedicated 继续 button.
        self.settle_rebase_undo(repo_id);
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn abort_operation(&self, repo_id: &str) -> Result<Snapshot, ApiError> {
        let snapshot = self.with_trusted_session(repo_id, |session| session.abort_operation())?;
        self.settle_rebase_undo(repo_id);
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn conflict_content(
        &self,
        repo_id: &str,
        path: &str,
    ) -> Result<ConflictContentDto, ApiError> {
        self.with_session(repo_id, |session| session.conflict_content(path))
    }

    pub fn conflict_detail(
        &self,
        repo_id: &str,
        path: &str,
    ) -> Result<crate::api::advanced::ConflictDetailDto, ApiError> {
        self.with_session(repo_id, |session| session.conflict_detail(path))
    }

    /// Read-only edit pass (2.9.2/2.10.2): splices the caller's choices into the
    /// text it is showing without touching disk, so `with_session` (not
    /// `with_trusted_session`) is the right gate — nothing here can mutate a
    /// repository the user has not trusted.
    pub fn edit_conflicts(
        &self,
        repo_id: &str,
        path: &str,
        text: &str,
        edits: &[crate::api::advanced::ConflictEditDto],
    ) -> Result<crate::api::advanced::ConflictEditOutcomeDto, ApiError> {
        self.with_session(repo_id, |session| session.edit_conflicts(path, text, edits))
    }

    /// Read-only batch pass (2.10.3): computes the scoped non-conflicting
    /// decisions and the spliced text without touching disk, so `with_session`
    /// (not `with_trusted_session`) is the right gate — nothing here can mutate
    /// a repository the user has not trusted.
    pub fn auto_apply_conflicts(
        &self,
        repo_id: &str,
        path: &str,
        text: &str,
        scope: crate::api::advanced::ConflictScopeDto,
    ) -> Result<crate::api::advanced::ConflictAutoApplyDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.auto_apply_conflicts(path, text, scope)
        })
    }

    /// 「Resolve All Simple Conflicts」 as a repository-wide scan (DESIGN.md 2.11.4
    /// 登记项 ⑥). `with_session`, for the same reason as
    /// [`Self::auto_apply_conflicts`] and the LFS previews: the pass reads the
    /// conflicted set and the worktree texts, writes nothing and emits no snapshot, so
    /// an untrusted repository must still be able to ask 「what could you do for me?」 —
    /// refusing the *question* until trust would push the user into a write they have
    /// not agreed to just to see an explanation.
    ///
    /// Nothing here is applied. The user accepts candidates one at a time through
    /// [`Self::save_resolution`], which is the trusted write lane.
    pub fn conflict_scan_batch(
        &self,
        repo_id: &str,
        scope_paths: Option<Vec<String>>,
    ) -> Result<crate::api::conflictscan::ConflictScanDto, ApiError> {
        self.with_session(repo_id, |session| {
            session.conflict_scan_batch(scope_paths.as_deref())
        })
    }

    pub fn save_resolution(
        &self,
        repo_id: &str,
        path: &str,
        content: &str,
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.save_resolution(path, content))?;
        Ok(self.emit_snapshot(snapshot))
    }

    pub fn apply_patch(
        &self,
        repo_id: &str,
        request: &PatchRequestDto,
    ) -> Result<Snapshot, ApiError> {
        let snapshot =
            self.with_trusted_session(repo_id, |session| session.apply_patch(request))?;
        Ok(self.emit_snapshot(snapshot))
    }

    /// Read-only preview of [`Self::apply_patch`] (DESIGN.md 2.14.3 「预览」).
    ///
    /// Trusted-gated even though it writes nothing: the verdict is computed by
    /// `git apply --check` *inside the repository*, and that read path runs the
    /// repo's own clean/smudge filters — `filter.lfs.clean` is one of the
    /// executable keys the audit reports (2.13.2). A "safe because it is only a
    /// preview" lane would be the one hole through which an untrusted repository
    /// executes a binary at the exact moment the user is deciding whether to
    /// trust it.
    pub fn preview_patch(
        &self,
        repo_id: &str,
        request: &PatchRequestDto,
    ) -> Result<PatchPreviewDto, ApiError> {
        self.with_trusted_session(repo_id, |session| session.preview_patch(request))
    }

    pub fn blame(
        &self,
        repo_id: &str,
        path: &str,
        rev: Option<&str>,
    ) -> Result<BlameDto, ApiError> {
        self.with_session(repo_id, |session| session.blame(path, rev))
    }

    pub fn file_history(
        &self,
        repo_id: &str,
        path: &str,
        rev: Option<&str>,
        limit: u32,
    ) -> Result<CommitListDto, ApiError> {
        self.with_session(repo_id, |session| session.file_history(path, rev, limit))
    }

    pub fn reflog(&self, repo_id: &str, limit: u32) -> Result<ReflogDto, ApiError> {
        self.with_session(repo_id, |session| session.reflog(limit))
    }

    pub fn push_preview(
        &self,
        repo_id: &str,
        branch: &str,
        limit: u32,
    ) -> Result<crate::api::advanced::PushPreviewDto, ApiError> {
        self.with_session(repo_id, |session| session.push_preview(branch, limit))
    }

    pub fn console(
        &self,
        repo_id: &str,
        args: &[String],
    ) -> Result<crate::api::advanced::ConsoleResultDto, ApiError> {
        let result = self.with_session(repo_id, |session| session.console(args))?;
        if let Ok(snapshot) = self.snapshot(repo_id) {
            self.emit_snapshot(snapshot);
        }
        Ok(result)
    }

    pub fn worktree_patch(
        &self,
        repo_id: &str,
        paths: &[String],
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        self.with_session(repo_id, |session| session.worktree_patch(paths, strategy))
    }

    pub fn staged_patch(
        &self,
        repo_id: &str,
        paths: &[String],
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        self.with_session(repo_id, |session| session.staged_patch(paths, strategy))
    }

    pub fn commit_patch(
        &self,
        repo_id: &str,
        id: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        self.with_session(repo_id, |session| session.commit_patch(id, strategy))
    }

    /// Reads the commit identity (DESIGN.md 2.10.3 / 2.11.1 / 5.5). Deliberately
    /// on the *untrusted* read path: the surfaces that consume it (the Log's
    /// `User ▸ me`, the settings page, the wizard's prefill) have to answer for a
    /// repository the user has not trusted yet, and reading two string keys
    /// executes nothing.
    pub fn identity(&self, repo_id: &str) -> Result<crate::api::advanced::IdentityDto, ApiError> {
        self.with_session(repo_id, |session| session.identity())
    }

    pub fn set_identity(
        &self,
        repo_id: &str,
        name: &str,
        email: &str,
        scope: crate::api::advanced::IdentityScopeDto,
    ) -> Result<OkDto, ApiError> {
        self.with_trusted_session(repo_id, |session| session.set_identity(name, email, scope))
    }

    /// Single dispatch path used by transport tests and the future command
    /// palette. Tauri handlers call the typed helpers above.
    pub fn dispatch(self: &Arc<Self>, command: RepoCommand) -> Result<serde_json::Value, ApiError> {
        use RepoCommand::*;
        let value = match command {
            Open { path } => serde_json::to_value(self.open(&path)?).map_err(serialize_error)?,
            Close { repo_id } => {
                self.close(&repo_id)?;
                serde_json::Value::Null
            }
            ActivateTab { repo_id } => {
                serde_json::to_value(self.activate_tab(&repo_id)?).map_err(serialize_error)?
            }
            TabsStatus => serde_json::to_value(self.tabs_state()?).map_err(serialize_error)?,
            RefreshStatus { repo_id } => {
                serde_json::to_value(self.refresh(&repo_id)?).map_err(serialize_error)?
            }
            FetchSnapshot { repo_id } => {
                serde_json::to_value(self.fetch_snapshot(&repo_id)?).map_err(serialize_error)?
            }
            WatchStatus { repo_id } => {
                serde_json::to_value(self.watch_status(&repo_id)?).map_err(serialize_error)?
            }
            Log {
                repo_id,
                frontier,
                starts,
                limit,
                filter,
            } => serde_json::to_value(self.log(&repo_id, &frontier, &starts, limit, &filter)?)
                .map_err(serialize_error)?,
            LogDetail { repo_id, id } => {
                serde_json::to_value(self.log_detail(&repo_id, &id)?).map_err(serialize_error)?
            }
            BranchTree { repo_id } => {
                serde_json::to_value(self.branch_tree(&repo_id)?).map_err(serialize_error)?
            }
            Diff {
                repo_id,
                path,
                base,
                strategy,
                context,
            } => serde_json::to_value(self.diff(&repo_id, &path, &base, strategy, context)?)
                .map_err(serialize_error)?,
            Stage {
                repo_id,
                paths,
                stage,
            } => serde_json::to_value(self.stage(&repo_id, &paths, stage)?)
                .map_err(serialize_error)?,
            StageHunks {
                repo_id,
                path,
                hunks,
                context,
                strategy,
            } => {
                serde_json::to_value(self.stage_hunks(&repo_id, &path, &hunks, context, strategy)?)
                    .map_err(serialize_error)?
            }
            UnstageHunks {
                repo_id,
                path,
                hunks,
                context,
                strategy,
            } => serde_json::to_value(
                self.unstage_hunks(&repo_id, &path, &hunks, context, strategy)?,
            )
            .map_err(serialize_error)?,
            RevertHunks {
                repo_id,
                path,
                hunks,
                context,
                strategy,
                viewed_token,
                confirm,
            } => serde_json::to_value(self.revert_hunks(
                &repo_id,
                &path,
                &hunks,
                context,
                strategy,
                viewed_token.as_deref(),
                confirm,
            )?)
            .map_err(serialize_error)?,
            StageLines {
                repo_id,
                path,
                lines,
            } => serde_json::to_value(self.stage_lines(&repo_id, &path, &lines)?)
                .map_err(serialize_error)?,
            UnstageLines {
                repo_id,
                path,
                lines,
            } => serde_json::to_value(self.unstage_lines(&repo_id, &path, &lines)?)
                .map_err(serialize_error)?,
            StagedDiff {
                repo_id,
                path,
                strategy,
                context,
            } => serde_json::to_value(self.staged_diff(&repo_id, &path, strategy, context)?)
                .map_err(serialize_error)?,
            ThreeWayRead { repo_id, path } => {
                serde_json::to_value(self.three_way_read(&repo_id, &path)?)
                    .map_err(serialize_error)?
            }
            ThreeWayStage {
                repo_id,
                path,
                choices,
            } => serde_json::to_value(self.three_way_stage(&repo_id, &path, &choices)?)
                .map_err(serialize_error)?,
            Ignore {
                repo_id,
                paths,
                target,
            } => serde_json::to_value(self.ignore(&repo_id, &paths, target)?)
                .map_err(serialize_error)?,
            ListIgnored { repo_id } => {
                serde_json::to_value(self.list_ignored(&repo_id)?).map_err(serialize_error)?
            }
            ReadIgnore { repo_id, address } => {
                serde_json::to_value(self.read_ignore_file(&repo_id, &address)?)
                    .map_err(serialize_error)?
            }
            SaveIgnore {
                repo_id,
                address,
                body,
                token,
            } => serde_json::to_value(self.save_ignore_file(
                &repo_id,
                &address,
                &body,
                token.as_deref(),
            )?)
            .map_err(serialize_error)?,
            ReadFile { repo_id, path } => {
                serde_json::to_value(self.read_file_body(&repo_id, &path)?)
                    .map_err(serialize_error)?
            }
            SaveFile {
                repo_id,
                path,
                text,
                terminator,
                final_newline,
                bom,
                eol,
                token,
            } => serde_json::to_value(self.save_file_body(
                &repo_id,
                &path,
                &text,
                terminator,
                final_newline,
                bom,
                eol,
                token.as_deref(),
            )?)
            .map_err(serialize_error)?,
            DeleteUntracked { repo_id, paths } => {
                serde_json::to_value(self.delete_untracked(&repo_id, &paths)?)
                    .map_err(serialize_error)?
            }
            Reveal { repo_id, path } => serde_json::Value::String(self.reveal(&repo_id, &path)?),
            Rollback {
                repo_id,
                paths,
                delete_added,
            } => serde_json::to_value(self.rollback(&repo_id, &paths, delete_added)?)
                .map_err(serialize_error)?,
            RestoreFromCommit {
                repo_id,
                commit,
                paths,
                confirm,
            } => {
                serde_json::to_value(self.restore_from_commit(&repo_id, &commit, &paths, confirm)?)
                    .map_err(serialize_error)?
            }
            AssessEol { repo_id, paths } => {
                serde_json::to_value(self.assess_eol(&repo_id, &paths)?).map_err(serialize_error)?
            }
            AssessSpace { repo_id, paths } => {
                serde_json::to_value(self.assess_space(&repo_id, &paths)?)
                    .map_err(serialize_error)?
            }
            ApplyEolFix { repo_id, paths } => {
                serde_json::to_value(self.apply_eol_fix(&repo_id, &paths)?)
                    .map_err(serialize_error)?
            }
            Commit {
                repo_id,
                message,
                paths,
                amend,
                amend_options,
                options,
            } => serde_json::to_value(self.commit(
                &repo_id,
                &message,
                &paths,
                amend,
                amend_options,
                options,
            )?)
            .map_err(serialize_error)?,
            CommitAndPush {
                repo_id,
                message,
                paths,
                amend,
                amend_options,
                options,
            } => serde_json::to_value(self.commit_and_push(
                &repo_id,
                &message,
                &paths,
                amend,
                amend_options,
                options,
            )?)
            .map_err(serialize_error)?,
            RecentMessages { repo_id, limit } => {
                serde_json::to_value(self.recent_messages(&repo_id, limit)?)
                    .map_err(serialize_error)?
            }
            CommitTemplate { repo_id } => {
                serde_json::to_value(self.commit_template(&repo_id)?).map_err(serialize_error)?
            }
            CheckoutBranch { repo_id, name } => {
                serde_json::to_value(self.checkout_branch(&repo_id, &name)?)
                    .map_err(serialize_error)?
            }
            CheckoutBranchSmart { repo_id, name } => {
                serde_json::to_value(self.checkout_branch_smart(&repo_id, &name)?)
                    .map_err(serialize_error)?
            }
            CheckoutRenameBlockers { repo_id, name } => {
                serde_json::to_value(self.checkout_rename_blockers(&repo_id, &name)?)
                    .map_err(serialize_error)?
            }
            CheckoutRenameAndSwitch { repo_id, name } => {
                serde_json::to_value(self.checkout_rename_and_switch(&repo_id, &name)?)
                    .map_err(serialize_error)?
            }
            CheckoutRevision { repo_id, id } => {
                serde_json::to_value(self.checkout_revision(&repo_id, &id)?)
                    .map_err(serialize_error)?
            }
            OperationState { repo_id } => {
                serde_json::to_value(self.operation_state(&repo_id)?).map_err(serialize_error)?
            }
            StashList { repo_id } => {
                serde_json::to_value(self.stash_list(&repo_id)?).map_err(serialize_error)?
            }
            Remotes { repo_id } => {
                serde_json::to_value(self.remotes(&repo_id)?).map_err(serialize_error)?
            }
            AddRemote { repo_id, remote } => {
                serde_json::to_value(self.add_remote(&repo_id, &remote)?)
                    .map_err(serialize_error)?
            }
            RemoveRemote { repo_id, name } => {
                serde_json::to_value(self.remove_remote(&repo_id, &name)?)
                    .map_err(serialize_error)?
            }
            RenameRemote { repo_id, old, new } => {
                serde_json::to_value(self.rename_remote(&repo_id, &old, &new)?)
                    .map_err(serialize_error)?
            }
            SetRemoteUrl { repo_id, name, url } => {
                serde_json::to_value(self.set_remote_url(&repo_id, &name, &url)?)
                    .map_err(serialize_error)?
            }
            CredentialTargets { repo_id } => {
                serde_json::to_value(self.credential_targets(&repo_id)?).map_err(serialize_error)?
            }
            CredentialSave {
                repo_id,
                remote,
                credential,
                keep,
            } => serde_json::to_value(self.credential_save(&repo_id, &remote, credential, keep)?)
                .map_err(serialize_error)?,
            CredentialForget { repo_id, remote } => {
                serde_json::to_value(self.credential_forget(&repo_id, &remote)?)
                    .map_err(serialize_error)?
            }
            Worktrees { repo_id } => {
                serde_json::to_value(self.worktrees(&repo_id)?).map_err(serialize_error)?
            }
            WorktreeDirties { repo_id } => {
                serde_json::to_value(self.worktree_dirties(&repo_id)?).map_err(serialize_error)?
            }
            WorktreeAdd { repo_id, request } => {
                serde_json::to_value(self.worktree_add(&repo_id, request)?)
                    .map_err(serialize_error)?
            }
            WorktreeRemove {
                repo_id,
                path,
                force,
            } => serde_json::to_value(self.worktree_remove(&repo_id, &path, force)?)
                .map_err(serialize_error)?,
            WorktreePrune { repo_id, dry_run } => {
                serde_json::to_value(self.worktree_prune(&repo_id, dry_run)?)
                    .map_err(serialize_error)?
            }
            Submodules { repo_id } => {
                serde_json::to_value(self.submodules(&repo_id)?).map_err(serialize_error)?
            }
            SubmoduleUpdate { repo_id, request } => {
                serde_json::to_value(self.submodule_update(&repo_id, request)?)
                    .map_err(serialize_error)?
            }
            SubmoduleSync { repo_id, request } => {
                serde_json::to_value(self.submodule_sync(&repo_id, request)?)
                    .map_err(serialize_error)?
            }
            LfsStatus { repo_id } => {
                serde_json::to_value(self.lfs_status(&repo_id)?).map_err(serialize_error)?
            }
            LfsInstallPreview { repo_id } => {
                serde_json::to_value(self.lfs_install_preview(&repo_id)?)
                    .map_err(serialize_error)?
            }
            LfsInstall { repo_id, force } => {
                serde_json::to_value(self.lfs_install(&repo_id, force)?).map_err(serialize_error)?
            }
            LfsPlanFetch { repo_id, scope } => {
                serde_json::to_value(self.lfs_plan_fetch(&repo_id, scope)?)
                    .map_err(serialize_error)?
            }
            LfsPlanPull { repo_id, scope } => {
                serde_json::to_value(self.lfs_plan_pull(&repo_id, scope)?)
                    .map_err(serialize_error)?
            }
            LfsPlanPush {
                repo_id,
                scope,
                remote,
            } => serde_json::to_value(self.lfs_plan_push(&repo_id, scope, remote.as_deref())?)
                .map_err(serialize_error)?,
            LfsRun {
                repo_id,
                plan,
                dry_run,
            } => serde_json::to_value(self.lfs_run(&repo_id, plan, dry_run)?)
                .map_err(serialize_error)?,
            Fetch { repo_id, remote } => {
                serde_json::to_value(self.fetch(&repo_id, remote.as_deref())?)
                    .map_err(serialize_error)?
            }
            FetchAll { repo_id } => {
                serde_json::to_value(self.fetch_all(&repo_id)?).map_err(serialize_error)?
            }
            FetchUnshallow { repo_id, remote } => {
                serde_json::to_value(self.fetch_unshallow(&repo_id, remote.as_deref())?)
                    .map_err(serialize_error)?
            }
            Pull {
                repo_id,
                options,
                remote,
                branch,
            } => serde_json::to_value(self.pull(
                &repo_id,
                options,
                remote.as_deref(),
                branch.as_deref(),
            )?)
            .map_err(serialize_error)?,
            UpdatePreview { repo_id } => {
                serde_json::to_value(self.update_preview(&repo_id)?).map_err(serialize_error)?
            }
            UpdateProject {
                repo_id,
                options,
                remote,
                branch,
            } => serde_json::to_value(self.update_project(
                &repo_id,
                options,
                remote.as_deref(),
                branch.as_deref(),
            )?)
            .map_err(serialize_error)?,
            Push { repo_id, options } => {
                serde_json::to_value(self.push(&repo_id, options)?).map_err(serialize_error)?
            }
            CreateBranch {
                repo_id,
                name,
                at,
                checkout,
            } => serde_json::to_value(self.create_branch(
                &repo_id,
                &name,
                at.as_deref(),
                checkout,
            )?)
            .map_err(serialize_error)?,
            RenameBranch { repo_id, old, new } => {
                serde_json::to_value(self.rename_branch(&repo_id, &old, &new)?)
                    .map_err(serialize_error)?
            }
            DeleteBranch {
                repo_id,
                name,
                force,
            } => serde_json::to_value(self.delete_branch(&repo_id, &name, force)?)
                .map_err(serialize_error)?,
            SetUpstream {
                repo_id,
                branch,
                upstream,
            } => serde_json::to_value(self.set_upstream(&repo_id, &branch, &upstream)?)
                .map_err(serialize_error)?,
            CreateTag {
                repo_id,
                name,
                at,
                message,
            } => serde_json::to_value(self.create_tag(
                &repo_id,
                &name,
                at.as_deref(),
                message.as_deref(),
            )?)
            .map_err(serialize_error)?,
            PushTag { repo_id, name } => {
                serde_json::to_value(self.push_tag(&repo_id, &name)?).map_err(serialize_error)?
            }
            DeleteRemoteBranch {
                repo_id,
                name,
                remote,
            } => serde_json::to_value(self.delete_remote_branch(
                &repo_id,
                &name,
                remote.as_deref(),
            )?)
            .map_err(serialize_error)?,
            Compare {
                repo_id,
                left,
                right,
                mode,
                limit,
                cursor,
            } => serde_json::to_value(self.compare(&repo_id, &left, &right, mode, limit, cursor)?)
                .map_err(serialize_error)?,
            CompareLocal { repo_id, rev } => {
                serde_json::to_value(self.compare_local(&repo_id, &rev)?)
                    .map_err(serialize_error)?
            }
            DeleteTag { repo_id, name } => {
                serde_json::to_value(self.delete_tag(&repo_id, &name)?).map_err(serialize_error)?
            }
            StashPush {
                repo_id,
                message,
                include_untracked,
                paths,
                keep_index,
            } => serde_json::to_value(self.stash_push(
                &repo_id,
                message.as_deref(),
                include_untracked,
                keep_index,
                &paths,
            )?)
            .map_err(serialize_error)?,
            StashApply { repo_id, id, pop } => {
                serde_json::to_value(self.stash_apply(&repo_id, &id, pop)?)
                    .map_err(serialize_error)?
            }
            StashDrop { repo_id, id } => {
                serde_json::to_value(self.stash_drop(&repo_id, &id)?).map_err(serialize_error)?
            }
            StashRenameBlockers { repo_id, id } => {
                serde_json::to_value(self.stash_rename_blockers(&repo_id, &id)?)
                    .map_err(serialize_error)?
            }
            StashRenameAndApply { repo_id, id, pop } => {
                serde_json::to_value(self.stash_rename_and_apply(&repo_id, &id, pop)?)
                    .map_err(serialize_error)?
            }
            StashShow { repo_id, id } => {
                serde_json::to_value(self.stash_show(&repo_id, &id)?).map_err(serialize_error)?
            }
            StashPatch {
                repo_id,
                id,
                strategy,
            } => serde_json::to_value(self.stash_patch(&repo_id, &id, strategy)?)
                .map_err(serialize_error)?,
            StashDiff {
                repo_id,
                id,
                path,
                untracked,
                strategy,
                context,
            } => serde_json::to_value(
                self.stash_diff(&repo_id, &id, &path, untracked, strategy, context)?,
            )
            .map_err(serialize_error)?,
            StashCreateBranch { repo_id, id, name } => {
                serde_json::to_value(self.stash_create_branch(&repo_id, &id, &name)?)
                    .map_err(serialize_error)?
            }
            ResetTo {
                repo_id,
                id,
                mode,
                ack,
            } => serde_json::to_value(self.reset_to(&repo_id, &id, mode, ack)?)
                .map_err(serialize_error)?,
            UndoCommit { repo_id } => {
                serde_json::to_value(self.undo_commit(&repo_id)?).map_err(serialize_error)?
            }
            Revert {
                repo_id,
                ids,
                no_commit,
                paths,
                mainline,
            } => {
                // The command carries no commit options: the log context menu has no
                // commit panel, so every option starts as "follow the setting" and
                // [`Self::revert`] resolves hooks and signing from settings. The wire type
                // is `u32` only because specta refuses `usize`; the cast back matches the
                // `as usize` convention used for every other paged count in this layer.
                serde_json::to_value(self.revert(
                    &repo_id,
                    &ids,
                    no_commit,
                    paths.as_deref(),
                    mainline.map(|mainline| mainline as usize),
                    crate::api::CommitOptionsDto::default(),
                )?)
                .map_err(serialize_error)?
            }
            CherryPick {
                repo_id,
                ids,
                no_commit,
                mainline,
            } => serde_json::to_value(self.cherry_pick(
                &repo_id,
                &ids,
                no_commit,
                mainline.map(|mainline| mainline as usize),
            )?)
            .map_err(serialize_error)?,
            DropCommit { repo_id, id } => {
                serde_json::to_value(self.drop_commit(&repo_id, &id)?).map_err(serialize_error)?
            }
            DropCommitPaths { repo_id, id, paths } => {
                serde_json::to_value(self.drop_commit_paths(&repo_id, &id, &paths)?)
                    .map_err(serialize_error)?
            }
            Reword {
                repo_id,
                id,
                message,
            } => serde_json::to_value(self.reword(&repo_id, &id, &message)?)
                .map_err(serialize_error)?,
            Merge {
                repo_id,
                id,
                no_ff,
                message,
            } => serde_json::to_value(self.merge(&repo_id, &id, no_ff, message.as_deref())?)
                .map_err(serialize_error)?,
            RebaseState { repo_id } => {
                serde_json::to_value(self.rebase_state(&repo_id)?).map_err(serialize_error)?
            }
            StartRebase {
                repo_id,
                upstream,
                new_base,
                todo,
            } => serde_json::to_value(self.start_rebase(
                &repo_id,
                &upstream,
                new_base.as_deref(),
                todo,
            )?)
            .map_err(serialize_error)?,
            RebaseContinue { repo_id } => {
                serde_json::to_value(self.rebase_continue(&repo_id)?).map_err(serialize_error)?
            }
            RebaseSkip { repo_id, ack } => {
                serde_json::to_value(self.rebase_skip(&repo_id, ack)?).map_err(serialize_error)?
            }
            RebaseAbort { repo_id, ack } => {
                serde_json::to_value(self.rebase_abort(&repo_id, ack)?).map_err(serialize_error)?
            }
            MarkResolved { repo_id, paths } => {
                serde_json::to_value(self.mark_resolved(&repo_id, &paths)?)
                    .map_err(serialize_error)?
            }
            ResolveByRemoval { repo_id, paths } => {
                serde_json::to_value(self.resolve_by_removal(&repo_id, &paths)?)
                    .map_err(serialize_error)?
            }
            ContinueOperation { repo_id, message } => {
                serde_json::to_value(self.continue_operation(&repo_id, message.as_deref())?)
                    .map_err(serialize_error)?
            }
            AbortOperation { repo_id } => {
                serde_json::to_value(self.abort_operation(&repo_id)?).map_err(serialize_error)?
            }
            ConflictContent { repo_id, path } => {
                serde_json::to_value(self.conflict_content(&repo_id, &path)?)
                    .map_err(serialize_error)?
            }
            ConflictDetail { repo_id, path } => {
                serde_json::to_value(self.conflict_detail(&repo_id, &path)?)
                    .map_err(serialize_error)?
            }
            SaveResolution {
                repo_id,
                path,
                content,
            } => serde_json::to_value(self.save_resolution(&repo_id, &path, &content)?)
                .map_err(serialize_error)?,
            EditConflicts {
                repo_id,
                path,
                text,
                edits,
            } => serde_json::to_value(self.edit_conflicts(&repo_id, &path, &text, &edits)?)
                .map_err(serialize_error)?,
            AutoApplyConflicts {
                repo_id,
                path,
                text,
                scope,
            } => serde_json::to_value(self.auto_apply_conflicts(&repo_id, &path, &text, scope)?)
                .map_err(serialize_error)?,
            ConflictScanBatch {
                repo_id,
                scope_paths,
            } => serde_json::to_value(self.conflict_scan_batch(&repo_id, scope_paths)?)
                .map_err(serialize_error)?,
            ApplyPatch { repo_id, request } => {
                serde_json::to_value(self.apply_patch(&repo_id, &request)?)
                    .map_err(serialize_error)?
            }
            PreviewPatch { repo_id, request } => {
                serde_json::to_value(self.preview_patch(&repo_id, &request)?)
                    .map_err(serialize_error)?
            }
            Blame { repo_id, path, rev } => {
                serde_json::to_value(self.blame(&repo_id, &path, rev.as_deref())?)
                    .map_err(serialize_error)?
            }
            FileHistory {
                repo_id,
                path,
                rev,
                limit,
            } => serde_json::to_value(self.file_history(&repo_id, &path, rev.as_deref(), limit)?)
                .map_err(serialize_error)?,
            Reflog { repo_id, limit } => {
                serde_json::to_value(self.reflog(&repo_id, limit)?).map_err(serialize_error)?
            }
            WorktreePatch {
                repo_id,
                paths,
                strategy,
            } => serde_json::to_value(self.worktree_patch(&repo_id, &paths, strategy)?)
                .map_err(serialize_error)?,
            StagedPatch {
                repo_id,
                paths,
                strategy,
            } => serde_json::to_value(self.staged_patch(&repo_id, &paths, strategy)?)
                .map_err(serialize_error)?,
            CommitPatch {
                repo_id,
                id,
                strategy,
            } => serde_json::to_value(self.commit_patch(&repo_id, &id, strategy)?)
                .map_err(serialize_error)?,
            Identity { repo_id } => {
                serde_json::to_value(self.identity(&repo_id)?).map_err(serialize_error)?
            }
            SetIdentity {
                repo_id,
                name,
                email,
                scope,
            } => serde_json::to_value(self.set_identity(&repo_id, &name, &email, scope)?)
                .map_err(serialize_error)?,
            TrustReport { repo_id } => {
                serde_json::to_value(self.trust_report(&repo_id)?).map_err(serialize_error)?
            }
            AcceptTrust { repo_id } => {
                serde_json::to_value(self.accept_trust(&repo_id)?).map_err(serialize_error)?
            }
            ApplyRepair { repo_id, action } => {
                serde_json::to_value(self.repair_action(&repo_id, &action)?)
                    .map_err(serialize_error)?
            }
            Fsck { repo_id } => {
                serde_json::to_value(self.fsck(&repo_id)?).map_err(serialize_error)?
            }
            ProbeHostKey { repo_id, remote } => {
                serde_json::to_value(self.probe_host_key(&repo_id, remote)?)
                    .map_err(serialize_error)?
            }
            // Null like `Close`: the DTO mirror types the result as `null`, and
            // the answer the user cares about is the dialog closing.
            RecordHostKey { repo_id, line } => {
                self.record_host_key(&repo_id, &line)?;
                serde_json::Value::Null
            }
            ProbeHostKeyUrl { url } => {
                serde_json::to_value(self.probe_host_key_url(&url)?).map_err(serialize_error)?
            }
            RecordHostKeyUrl { line } => {
                self.record_host_key_url(&line)?;
                serde_json::Value::Null
            }
            UndoState { repo_id } => {
                serde_json::to_value(self.undo_state(&repo_id)?).map_err(serialize_error)?
            }
            UndoLast { repo_id } => {
                serde_json::to_value(self.undo_last(&repo_id)?).map_err(serialize_error)?
            }
            UndoHistory { repo_id, limit } => {
                serde_json::to_value(self.undo_history(&repo_id, limit)?)
                    .map_err(serialize_error)?
            }
            GitConsole { repo_id, args } => {
                serde_json::to_value(self.console(&repo_id, &args)?).map_err(serialize_error)?
            }
            PushPreview {
                repo_id,
                branch,
                limit,
            } => serde_json::to_value(self.push_preview(&repo_id, &branch, limit)?)
                .map_err(serialize_error)?,
            Init { path } => {
                serde_json::to_value(self.init_repository(&path)?).map_err(serialize_error)?
            }
            Clone {
                url,
                destination,
                depth,
                credential,
                submodules,
            } => serde_json::to_value(self.clone_repository(
                &url,
                &destination,
                crate::domain::clone::CloneOptions::for_request(depth, submodules),
                credential,
            )?)
            .map_err(serialize_error)?,
            JobsList => serde_json::to_value(self.jobs_list()).map_err(serialize_error)?,
            JobCancel { id } => serde_json::Value::Bool(self.job_cancel(id)),
            JobTrace { id } => serde_json::to_value(self.job_trace(id)).map_err(serialize_error)?,
            JobsCancelRepo { repo_id } => {
                serde_json::to_value(self.jobs_cancel_repo(repo_id.as_str()))
                    .map_err(serialize_error)?
            }
            JobsCancelRepoReads { repo_id } => {
                serde_json::to_value(self.jobs_cancel_repo_reads(repo_id.as_str()))
                    .map_err(serialize_error)?
            }
        };
        Ok(value)
    }
}

/// Delivers one event to every registered sink.
///
/// The list is copied out before the first listener runs. A listener that finds itself
/// back here — an event sink that forwards through another router method, which is what
/// the Tauri bridge does — would otherwise take the same non-reentrant mutex recursively
/// and deadlock, showing up as a frozen window rather than an error. Copying also keeps a
/// sink that unsubscribes from inside its own handler from invalidating an iterator.
fn emit_to(sinks: &Mutex<Vec<EventSink>>, event: ShellEvent) {
    let listeners: Vec<EventSink> = match sinks.lock() {
        Ok(listeners) => listeners.clone(),
        Err(_) => return,
    };
    for listener in listeners {
        listener(event.clone());
    }
}

fn lock_error<T>(error: std::sync::PoisonError<T>) -> ApiError {
    ApiError::new("internal.lock", "error.internal").with_context(error.to_string())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn undo_kind_str(kind: UndoKind) -> &'static str {
    match kind {
        UndoKind::Checkout => "checkout",
        UndoKind::Reset => "reset",
        UndoKind::Rollback => "rollback",
        UndoKind::DeleteBranch => "delete_branch",
        UndoKind::Amend => "amend",
        UndoKind::DropCommit => "drop_commit",
        UndoKind::Reword => "reword",
        UndoKind::Rebase => "rebase",
        UndoKind::Update => "update",
    }
}

fn ref_snapshot_dto(snapshot: &RefSnapshot) -> crate::api::advanced::RefSnapshotDto {
    crate::api::advanced::RefSnapshotDto {
        head: snapshot.head.clone(),
        head_ref: snapshot.head_ref.clone(),
        branches: snapshot.branches.clone(),
    }
}

fn undo_record_dto(record: &UndoRecord) -> UndoRecordDto {
    UndoRecordDto {
        id: record.id.clone(),
        kind: undo_kind_str(record.kind).to_string(),
        repo_id: record.repo_id.clone(),
        timestamp_ms: record.timestamp_ms,
        before: ref_snapshot_dto(&record.before),
        after: ref_snapshot_dto(&record.after),
        summary: record.summary.clone(),
    }
}

fn eligibility_dto(eligibility: UndoEligibility) -> UndoEligibilityDto {
    match eligibility {
        UndoEligibility::Allowed => UndoEligibilityDto::Allowed,
        UndoEligibility::StaleRefs => UndoEligibilityDto::StaleRefs,
        UndoEligibility::NoChange => UndoEligibilityDto::NoChange,
        UndoEligibility::NotUndoable => UndoEligibilityDto::NotUndoable,
    }
}
