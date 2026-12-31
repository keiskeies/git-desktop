use crate::api::advanced::{
    AutoMergeDto, BlameDto, CommitListDto, CommitTemplateDto, ConflictContentDto,
    CredentialActionDto, CredentialInputDto, CredentialTargetsDto, DropChangesDto, FetchResultDto,
    GitOpStateDto, IdentityDto, IdentityHalfDto, IncomingRangeDto, MergeOutcomeDto, OkDto,
    PatchPreviewDto, PatchRequestDto, PullOptionsDto, PullResultDto, PushOptionsDto, PushResultDto,
    RebaseActionDto, RebaseStateDto, RebaseTodoDto, ReflogDto, RemoteCredentialDto, RemoteDto,
    RemoteEntryDto, RemoteListDto, ResetModeDto, StashDto, StashListDto, SubmoduleListDto,
    SubmoduleMutationDto, SubmoduleRowDto, SubmoduleSyncRequestDto, SubmoduleUpdateRequestDto,
    UpdateCleanModeDto, UpdateOptionsDto, UpdatePreviewResultDto, UpdateResultDto,
    WorktreeAddRequestDto, WorktreeDirtiesDto, WorktreeDirtyDto, WorktreeDirtyStateDto,
    WorktreeDto, WorktreeListDto, WorktreeMutationDto,
};
use crate::api::conflictscan;
use crate::api::hunk_revert as hunk_revert_api;
use crate::api::lfs as lfs_api;
use crate::api::{
    edit_line_count, edit_submit_refusal, AmendOptionsDto, ApiError, BranchTreeDto, ChangeKindDto,
    CheckoutBlockedDto, CheckoutOutcomeDto, CommitAndPushResultDto, CommitDetailDto, CommitDto,
    CommitResultDto, CompareDto, CompareLocalDto, CompareModeDto, ComparedFileDto, DiffBaseDto,
    EditFinalNewlineDto, EditRefuseDto, EditTerminatorDto, EolAssessmentDto, EolFixDto,
    EolFlaggedDto, EolPolicyDto, EolProfileDto, EolUnreadableDto, FileDiffDto, IgnoreFileDto,
    IgnoreResultDto, IgnoredFileDto, IgnoredListDto, LogFilterDto, LogFrontierDto, LogPageDto,
    PushHintDto, PushStatusDto, RecentMessagesDto, RecoveryDto, RestoreOutcomeDto,
    RollbackResultDto, Snapshot, SpaceAdviceDto, SpaceVolumeDto, StashApplyOutcomeDto,
    StashFileDto, StashShowDto, StatusDto, WorktreeFileReadDto, WorktreeFileSaveDto,
};
use crate::app::eol::{assess_inputs, may_convert, resolve_policy, EolInput, EolPolicy};
use crate::app::side::context_lines;
use crate::app::snapshot_cache::SnapshotCache;
use crate::app::{branchtree, diff as diff_service};
use crate::domain::bounded;
use crate::domain::change::{Change, ChangeKey, ChangeKind, Stage, StatusSummary};
use crate::domain::checkout::{self, BlockReason, CheckoutPlan};
use crate::domain::commit::{
    AmendOptions, CommitExtras, CommitRequest, CommitRequestError, Signature,
};
use crate::domain::config::{
    decode_template, is_repository_controlled, read_template_bytes, resolve_relative_path,
    CommitTemplate, CommitTemplateOrigin,
};
use crate::domain::credentials::{
    self, CredentialHandle, CredentialOperation, CredentialOutcome, HttpsCredentialTarget,
};
use crate::domain::diff::WhitespaceStrategy;
use crate::domain::eol::{EolAttributes, EolConfig, Platform};
use crate::domain::errorscan::Recovery;
use crate::domain::history_order::{self, Order, Unordered, ORDER_WALK_ROW_BUDGET};
use crate::domain::ids::{Oid, RepoId, RepoPath};
use crate::domain::ignore::{parse_ignore_address, patterns_for_paths, IgnoreTarget};
use crate::domain::lfs_fetch;
use crate::domain::lfs_probe;
use crate::domain::logwalk::{
    self, sort_ref_badges, CommitMeta, LogFilter, LogFrontierEntry, LogWalkRead, PathTouchReport,
    RefBadge, RefKind,
};
use crate::domain::patch::IndexMode;
use crate::domain::protected::ProtectedScope;
use crate::domain::rebase::{RebaseAction, RebaseEntry, RebaseTodo};
use crate::domain::refname::validate_ref_name;
use crate::domain::remote::RemoteConfig;
use crate::domain::restore::{self, RestoreDecision, RestoreRequest, RestoreTargets, TreeEntry};
use crate::domain::revert;
use crate::domain::rollback::{RollbackError, RollbackRequest};
use crate::domain::scope::CommitScope;
use crate::domain::stash::{self, default_stash_message, StashError, StashPushRequest};
use crate::domain::state::RepoSessionState;
use crate::domain::sync::{merge_tally, MergeInputs, MergeTally, PullOptions, PullStrategy};
use crate::domain::update::{
    self, UpdateCleanupDto, UpdateCleanupEntryDto, UpdateCleanupSkipDto, UpdateFailure,
};
use crate::ports::{
    BlobBytes, GitError, GitRead, GitSync, GitWrite, HeadInfo, ModeSource, ModuleRootDetector,
    PushOutcome, WorktreeUnreadable, E_BLOB_TOO_LARGE,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

/// How many commit-graph write refusals a repository accumulates before this process stops asking.
///
/// Two: one to fail, one to confirm the failure is not transient. The distinction the second attempt
/// buys is real but narrow — a write that failed because `.git/objects/info/commit-graph.lock` was
/// held by a `git gc` running elsewhere answers differently a minute later, while a repository-local
/// `core.commitGraph=false`, a read-only `.git`, or an artefact the write cannot dislodge answer the
/// same way forever. A third attempt draws no distinction the second did not: both answers come from
/// the same config and the same filesystem.
///
/// The bound matters because the alternative is unbounded. The tick is one minute wide (the
/// auto-fetch scheduler), so "keep trying" is one spawn per minute per repository for as long as the
/// tab is open — and on this platform the price is not the 19 ms spawn floor but the work itself,
/// 2.04 s measured at 498 806 commits, which a scanner treats as a new process every time. Two
/// minutes of trying, then silence, is the whole budget.
const MAX_GRAPH_WRITE_ATTEMPTS: u8 = 2;

/// A completed status scan kept in memory: its rows and the generation it published.
///
/// See [`RepoSession::changes_cache`] for why the two halves are one value.
#[derive(Clone)]
struct CachedChanges {
    generation: u64,
    changes: Vec<Change>,
}

pub struct RepoSession {
    id: RepoId,
    root: PathBuf,
    read: Box<dyn GitRead>,
    fallback: Option<Box<dyn GitRead>>,
    write: Box<dyn GitWrite>,
    sync: Box<dyn GitSync>,
    detector: Box<dyn ModuleRootDetector>,
    cache: Option<SnapshotCache>,
    state: RepoSessionState,
    /// This repository's generation counter, an authority the router owns and every
    /// session for that repository shares.
    ///
    /// The UI keeps one snapshot per repository and treats `generation` as a
    /// monotonic sequence: an event with a lower number than what it already painted
    /// is a late arrival and gets dropped (`applySnapshot` in the store). That rule
    /// only holds while the numbers stay ordered for the *repository*, across every
    /// session that ever serves it. A session-local counter cannot promise that:
    /// DESIGN 4.7's LRU eviction can close a tab while one of its commands is still
    /// in flight (DESIGN 4.12.3 「跨仓库并发」 makes the lock per-repository, so close
    /// no longer queues behind it), and the in-flight snapshot then carries a number
    /// from the old sequence — on a reopened tab it beats the new session's numbers,
    /// after which every legitimate event is dropped as "stale" and the tab freezes
    /// on dead data with no error anywhere. One counter per repository, never
    /// reset — not even on close — is what keeps emission order and event order the
    /// same statement. The disk cache seeds this cell the way it used to seed the
    /// session field, so a cached first paint still ranks below the first scan.
    generation: std::sync::Arc<std::sync::Mutex<u64>>,
    module_roots: Vec<RepoPath>,
    /// The rows of the most recent real scan, prices included, tagged with the
    /// generation that scan published.
    ///
    /// `None` and `Some` with an empty list are different answers and must never be
    /// folded together: the empty list is 「我查过了，干净」, while `None` is 「这里没有可用
    /// 的扫描」 — the state after [`RepoSession::suspend`] releases the cache (DESIGN 4.7
    /// 「内存缓存释放」), and the state of a session whose first paint came from the disk
    /// cache. Every incremental path keys on that difference: [`Self::refresh_paths`]
    /// can only splice onto a scan it has, and [`Self::fetch_snapshot`] must rescan
    /// rather than answer a parked tab's pull with an empty list.
    ///
    /// The generation travels *with* the rows rather than being re-read from the shared
    /// cell, so that [`Self::fetch_snapshot`] labels the rows with the number of the scan
    /// that produced them by construction. Reading the cell instead would be right for
    /// every path that mints a generation and fills this field in the same call, and wrong
    /// in exactly one case — a scan that minted and then failed — where the rows would be
    /// republished under a number they never held. Deriving it from the data removes the
    /// case instead of tracking it.
    ///
    /// The rows are the *priced* ones: [`Self::attach_counts`] runs before they are
    /// stored, so a pull that answers from here returns the same +/- badges the
    /// notice counted. Caching unpriced rows would make the second answer to the same
    /// question differ from the first, which is the「同一问题只许有一个答案」 rule the
    /// badge reading of this same field exists to protect.
    changes_cache: Option<CachedChanges>,
    trust: std::sync::Mutex<Option<crate::domain::trust::TrustReport>>,
    trusted_override: bool,
    /// This repository's credential handle, installed by
    /// [`RepoSession::attach_credentials`] immediately after open. An `Option` rather
    /// than a constructor argument because the handle needs the process-wide store and
    /// policy cell that the router — not the lane factories — owns; every production
    /// open installs it, and `None` means "this session cannot authenticate an HTTPS
    /// remote", which the credential actions report honestly rather than pretending to
    /// save.
    credentials: Option<std::sync::Arc<crate::domain::credentials::CredentialHandle>>,
    /// This repository's worktree lane, installed by [`RepoSession::attach_worktree`].
    ///
    /// Same reason as `credentials`: the lane needs the process-wide git-executable
    /// handle that the router owns, not the path-keyed lane factories, and growing the
    /// already-long `open_with_cache` by another positional `Option` would be less
    /// readable than the setter. `None` means "this session cannot list or change
    /// worktrees", which the panel reports as an unavailable feature rather than as an
    /// empty list — an empty list would tell the user their worktrees are gone.
    worktree: Option<Box<dyn crate::ports::GitWorktree>>,
    /// Submodule write lane (2.9.2 "Submodule"). Same optional-lane reasoning as
    /// `worktree`, with a different reason for existing separately: the *read* of
    /// this feature rides `GitRead::submodule_listing` through the normal
    /// fallback path, so a session can have a fully working Submodule panel and
    /// still be unable to update anything. Folding the two would make a missing
    /// write lane erase the panel too, and the panel is exactly where the user
    /// needs to see what is wrong.
    submodule: Option<Box<dyn crate::ports::GitSubmodule>>,
    /// Git LFS transfer lane (2.10.4 / D88). Same optional-lane reasoning as
    /// `submodule`, and it earns its own field for the same reason: the *read*
    /// half — pointer detection inside a diff — already works through
    /// [`crate::domain::lfs`] on data the normal read lane supplies, so a
    /// session can show pointer cards and still be unable to fetch a byte. A
    /// missing lane must therefore degrade the transfer buttons, never the
    /// pointer information the user is looking at.
    ///
    /// It is a separate lane from `sync` even though one adapter implements
    /// both ports: the LFS spawn is the only place `git lfs` runs, and keeping
    /// it behind its own handle is what lets a machine without git-lfs disable
    /// four buttons instead of the whole repository.
    lfs: Option<Box<dyn crate::ports::GitLfs>>,
    /// The Stop flag of the job currently running against this session, installed next
    /// to the forward to the sync lane by [`RepoSession::set_cancellation`].
    ///
    /// The sync lane already polls its own copy, which is enough for fetch/pull/push —
    /// every one of them is a single child process the lane kills. The Update Project
    /// cleanup half is different: it is a *loop of local writes* (`branch -d` per
    /// candidate) that never re-enters the sync lane, so a Stop pressed with forty
    /// branches queued would otherwise be ignored until the whole loop finished. This
    /// copy lets the loop itself check. `None` is "nobody pressed Stop", which is the
    /// answer for every lane that is not a cancellable job — including every read.
    cancellation: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// The repository's 「运行 Git 提交钩子」 policy, installed by
    /// [`RepoSession::attach_hook_policy`] next to the copy handed to the write lane.
    ///
    /// This is the session's handle on the *same* cells the write lane reads, and it
    /// exists for one reason: the per-request answer is known here, at the entry point
    /// that received `CommitOptionsDto::run_hooks`, while it is consumed three helper
    /// calls deep inside the lane. A field rather than a parameter because the answer
    /// has to survive that depth without becoming a port argument (see
    /// [`crate::ports::GitWrite::attach_hook_policy`] for why an argument per method
    /// was rejected). `None` is "nobody scoped anything for this session", which keeps
    /// every lane on the app-wide baseline — the same behaviour as before this field.
    ///
    /// Not a `HookPolicy` value: an unattached session must not invent a second policy
    /// that could silently disagree with the router's cell.
    hooks: Option<crate::domain::hooks::HookPolicy>,
    /// This session's handle on the 「Git 文件监听」 policy, installed by
    /// [`RepoSession::attach_watch_policy`] and handed straight to the read lanes.
    ///
    /// `Option` for the same reason as `hooks` above: an unattached session must not
    /// invent a policy that could disagree with the router's cell, and the lanes' own
    /// answer for "nobody told me otherwise" is to inject nothing. It is kept here as
    /// well as in the lane because [`RepoSession::stop_watch_lane`] has to know whether
    /// this repository was ever part of the feature — a watcher this app was never asked
    /// for is a watcher it must not stop.
    watch: Option<crate::domain::watchlane::WatchPolicy>,
    /// This repository's handle on the process-wide diff cache (DESIGN.md 4.12.7
    /// 「Diff 缓存 | 内存 | LRU」), installed by [`RepoSession::attach_diff_cache`].
    ///
    /// `Option` and an `Arc` for the same two reasons, which point in opposite
    /// directions and are both load-bearing:
    ///
    /// - *`Arc`*: the 「LRU 64MB」 row is one total for the process, not a
    ///   per-repository allowance, so ten open repositories must contend for one
    ///   budget. A plain field would be ten budgets and a memory ceiling that only
    ///   holds while one tab is open.
    /// - *`Option`*: a session has no way to obtain that shared instance itself —
    ///   constructing one here would be the ten-budgets bug again. So the owner is
    ///   [`RepoRouter`], which hands the same `Arc` to every session at open. A
    ///   session built without a router (unit tests, and any future
    ///   router-standalone embedding) therefore computes exactly as it did before
    ///   this field existed, rather than silently joining a budget nobody sized it
    ///   into.
    ///
    /// Nothing is invalidated when the repository changes — see
    /// [`crate::app::side::key_for`] for why the key is the content's own digest,
    /// which makes a stale answer unreachable instead of merely unlikely. What the
    /// session does do is *return* its entries on [`Self::suspend`], because a
    /// parked tab is not being diffed and DESIGN 4.7's 挂起 means 内存缓存已释放.
    diff_cache: Option<std::sync::Arc<crate::app::side::DiffCache>>,
    /// Cross-page dedup memory for the Log, one ledger per walk (D94 ①).
    ///
    /// Keyed by [`logwalk::LogWalkIdentity`] — the walk's start tips plus its
    /// filter — rather than kept as a single `Option` slot per session, because
    /// one repository pages several walks at the same time: the Log's branch
    /// multi-select requests a page for *every* selected tip in one round trip,
    /// and each tip's first page arrives with an empty frontier. One shared slot
    /// would mean tip B's first page calling
    /// [`logwalk::LogWalkLedger::reset`] on the ledger that holds tip A's rows —
    /// the exact self-reset that is correct *within* one walk and destructive
    /// across two. Keying by identity is also what makes the empty-frontier reset
    /// safe: it can only ever clear the walk that is restarting.
    ///
    /// The identity is rebuilt from the same `start` the walk itself uses, so the
    /// engine's rule that a non-empty frontier ignores `start` (see
    /// [`logwalk::walk_page_core`]) cannot desynchronize the key from the walk.
    ///
    /// Bounded by [`crate::app::MAX_TRACKED_LOG_ROWS`], the session's total
    /// ledger-entry budget; the map holds at most that divided by
    /// [`logwalk::MAX_LEDGER_ENTRIES`] walks, so the per-walk cap and the
    /// session cap stay one number (see [`crate::app::MAX_TRACKED_LOG_ROWS`]
    /// for why it is worth ≈32 MiB). An evicted ledger is not a bug, it is
    /// the documented degradation — later pages of that walk report
    /// [`logwalk::LogPage::may_repeat`], which the UI's own id-keyed merge already
    /// absorbs. That is also why `may_repeat` stays off the wire: the client cannot
    /// act on it (it suppresses repeats by id regardless), so putting it on
    /// [`LogPageDto`] would add a field, a copy string and a promise to keep them
    /// in sync for a signal nothing reads.
    log_walks: HashMap<logwalk::LogWalkIdentity, logwalk::LogWalkLedger>,
    /// What this repository's ordering walks have proved about their own cost (DESIGN.md 4.5
    /// 「依赖仓库内的 `commit-graph` 文件（缺失时后台生成）」).
    ///
    /// The session *observes*; it never decides. Two facts force that split, and neither is taste:
    ///
    /// - The walk is the only thing that ever sees its own duration, and the price of the file is
    ///   derived from that duration ([`crate::domain::commitgraph::WalkEvidence::price_for`])
    ///   precisely so the decision needs no extra spawn to ask how big the repository is. The
    ///   execution trace in [`crate::domain::trace`] cannot be the accumulator: it is per-job, off
    ///   by default, and byte-capped — a transcript, not a counter.
    /// - The write must not ride the user's job. [`super::router::RepoRouter::run_job`] turns any
    ///   `Err` into a red task-centre row, so a background repair attempted inside a revert would
    ///   announce itself as a failed revert. The scheduler tick reads this cell instead.
    ///
    /// A [`Cell`] rather than a lock or a shared handle, because nothing reads it concurrently: the
    /// tick reaches it through the same session `Mutex` it must hold to spawn anything, and one
    /// session serves one repository. `Cell<T>` is `Send`/`Sync` for `T: Copy`, so this costs the
    /// walk path one load and one store, which is the point — the field sits on the path the
    /// feature exists to make faster.
    ///
    /// Recording is unconditional, including when a usable graph already exists, because checking
    /// first would need a `rev-parse --git-common-dir` spawn (~19 ms measured) inside the very walk
    /// this feature speeds up. The arithmetic self-corrects instead: a graphed walk of ~20-35 ms
    /// leaves [`crate::domain::commitgraph::WalkEvidence::saving_of`] at zero and never repays the
    /// file, so a healthy repository costs this field nothing but a store.
    graph_walks: std::cell::Cell<crate::domain::commitgraph::WalkEvidence>,
    /// How many commit-graph writes this repository has been refused, by this process
    /// ([`RepoSession::note_graph_outcome`]).
    ///
    /// Bounds the retry loop, not the feature. A refusal that repeats is structural: a
    /// repository-local `core.commitGraph=false` answers the same way forever, and so does a
    /// read-only `.git` or a corrupt artefact that the write cannot dislodge. Retrying that once a
    /// minute for as long as the tab is open is background work the user can never see succeed —
    /// and on Windows every retry is a real process the OS, and any virus scanner, has to notice.
    /// The count resets when the session is reopened, which is the granularity at which such a
    /// configuration actually changes in practice (the user edits the config, then comes back).
    graph_refusals: std::cell::Cell<u8>,
}

/// Adapter between the domain DAG walker and a GitRead engine.
struct ReadWalk<'a> {
    read: &'a dyn GitRead,
    /// Path probe fallback, same lane pair as [`RepoSession::read_with_fallback`].
    ///
    /// It is a field rather than a session-level retry because the probe is
    /// batched: the walker asks for a whole page of commits at once, so retrying
    /// here keeps the one-call-per-page cost. Retrying inside the walker instead
    /// would need `&mut dyn GitRead` for a capability that takes `&self`, and
    /// retrying per commit would turn a filter into a spawn per row.
    fallback: Option<&'a dyn GitRead>,
    badges: HashMap<Oid, Vec<RefBadge>>,
}

impl LogWalkRead for ReadWalk<'_> {
    fn meta(&mut self, id: &Oid) -> Option<CommitMeta> {
        self.read.commit_meta(*id).ok().flatten()
    }

    fn refs_at(&mut self, id: &Oid) -> Vec<RefBadge> {
        self.badges.get(id).cloned().unwrap_or_default()
    }

    fn touches_paths(&mut self, ids: &[Oid], paths: &[RepoPath]) -> PathTouchReport {
        let probe = |engine: &dyn GitRead| engine.commits_touch_paths(ids, paths);
        let report = match probe(self.read) {
            Err(error) if error.code == crate::ports::E_NOT_IMPLEMENTED => match self.fallback {
                Some(fallback) => probe(fallback),
                None => Err(error),
            },
            other => other,
        };
        match report {
            Ok(report) => report,
            // The page still renders: the walker keeps the rows any engine
            // confirmed and reports the filter as possibly incomplete. A probe
            // failure is a degraded answer, never a reason to fail the Log window.
            Err(error) => {
                tracing::warn!(%error, "path filter probe failed; reporting filter as incomplete");
                PathTouchReport::all_unknown(ids)
            }
        }
    }
}

/// State read before an inbound run so its result can be attributed to the run. See
/// [`RepoSession::probe_merge`] for why both readings must be taken first.
struct MergeProbe {
    strategy: PullStrategy,
    head_before: Option<Oid>,
    staged_before: BTreeSet<RepoPath>,
}

impl RepoSession {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        id: RepoId,
        root: PathBuf,
        read: Box<dyn GitRead>,
        write: Box<dyn GitWrite>,
        sync: Box<dyn GitSync>,
        detector: Box<dyn ModuleRootDetector>,
    ) -> Result<Self, ApiError> {
        Self::open_with_cache(
            id,
            root,
            read,
            None,
            write,
            sync,
            detector,
            None,
            false,
            std::sync::Arc::new(std::sync::Mutex::new(0)),
        )
        .map(|(session, _)| session)
    }

    /// Cache-first open (4.3): when a snapshot matching HEAD exists, the caller
    /// can paint it immediately and run `refresh()` in the background. Returns
    /// the cached snapshot alongside the session.
    #[allow(clippy::too_many_arguments)]
    pub fn open_with_cache(
        id: RepoId,
        root: PathBuf,
        read: Box<dyn GitRead>,
        fallback: Option<Box<dyn GitRead>>,
        write: Box<dyn GitWrite>,
        sync: Box<dyn GitSync>,
        detector: Box<dyn ModuleRootDetector>,
        cache: Option<SnapshotCache>,
        initially_trusted: bool,
        generation: std::sync::Arc<std::sync::Mutex<u64>>,
    ) -> Result<(Self, Option<Snapshot>), ApiError> {
        let repo_root = id.as_str().to_string();
        if let Some(store) = &cache {
            let head = read.head().map_err(api_error)?;
            let head_hex = head.as_ref().map(|info| info.id.to_hex());
            if let Some(snapshot) = store.load(&repo_root, head_hex.as_deref()) {
                let module_roots = snapshot
                    .module_roots
                    .iter()
                    .filter_map(|value| RepoPath::new(value.as_str()).ok())
                    .collect();
                // Seed the authority upward from the cached snapshot so the first
                // live scan outranks the cached first paint the UI is about to
                // show (4.3) — the same job the session-local field used to do.
                // Only upward: the cell may already sit ahead of the cache because
                // an earlier session served this repository, and rewinding it
                // would let this session's numbers collide with ones already
                // published. A poisoned cell seeds nothing; the counter itself
                // stays usable through [`RepoSession::next_generation`].
                if let Ok(mut cell) = generation.lock() {
                    *cell = (*cell).max(snapshot.generation);
                }
                let session = Self {
                    id,
                    root,
                    read,
                    fallback,
                    write,
                    sync,
                    detector,
                    cache: cache.clone(),
                    state: RepoSessionState::Active,
                    generation,
                    module_roots,
                    changes_cache: None,
                    trust: std::sync::Mutex::new(None),
                    trusted_override: initially_trusted,
                    credentials: None,
                    worktree: None,
                    submodule: None,
                    lfs: None,
                    cancellation: None,
                    hooks: None,
                    watch: None,
                    diff_cache: None,
                    log_walks: HashMap::new(),
                    graph_walks: std::cell::Cell::default(),
                    graph_refusals: std::cell::Cell::new(0),
                };
                return Ok((session, Some(snapshot)));
            }
        }
        let module_roots = detector.detect(&root).unwrap_or_default();
        let session = Self {
            id,
            root,
            read,
            fallback,
            write,
            sync,
            detector,
            cache,
            state: RepoSessionState::Active,
            generation,
            module_roots,
            changes_cache: None,
            trust: std::sync::Mutex::new(None),
            trusted_override: initially_trusted,
            credentials: None,
            worktree: None,
            submodule: None,
            lfs: None,
            cancellation: None,
            hooks: None,
            watch: None,
            diff_cache: None,
            log_walks: HashMap::new(),
            graph_walks: std::cell::Cell::default(),
            graph_refusals: std::cell::Cell::new(0),
        };
        Ok((session, None))
    }

    pub fn id(&self) -> &RepoId {
        &self.id
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub fn state(&self) -> RepoSessionState {
        self.state
    }

    /// Moves the session into `Suspended`, releasing the in-memory change cache.
    ///
    /// DESIGN.md 4.7 defines 挂起 as: watcher off, status engine stopped,
    /// in-memory caches released, disk snapshot kept. The watcher shutdown and
    /// the watch-notice replacement are the router's job (it owns the watcher
    /// handles); this method performs the session-side half: the state-machine
    /// edge and the one in-memory cache the session itself holds.
    ///
    /// The disk snapshot deliberately survives — the `cache` handle and the
    /// router's `SnapshotCache` own it, and clearing `changes_cache` here is
    /// exactly the "in-memory caches released" half of 4.7. A suspended
    /// repository still answers `snapshot()` with a fresh read when asked, which
    /// is what makes DESIGN 5.6's ≤10 MB ceiling about resident memory rather
    /// than about stored state.
    ///
    /// The illegal-transition arm maps to `internal` because the router is the
    /// only caller and it checks `state()` through the ledger before calling:
    /// reaching this error means two code paths raced the same session, which is
    /// a bug, not user input.
    pub fn suspend(&mut self) -> Result<(), ApiError> {
        self.state = self
            .state
            .transition(RepoSessionState::Suspended)
            .map_err(|error| {
                ApiError::new("repo.illegal_transition", "error.internal")
                    .with_context(error.to_string())
            })?;
        self.changes_cache = None;
        // Releasing the log ledgers here is what lets [`crate::app::MAX_TRACKED_LOG_ROWS`]
        // budget ≈32 MiB for one Active repository instead of one per open tab: a
        // suspended tab is not being scrolled, so the only walk it could resume from
        // is the one it re-walks on activation. Keeping these would push a background
        // tab over the 挂起仓库成本 ≤ 10 MB line (DESIGN 3, 4.7) on a long walk alone.
        self.log_walks.clear();
        // Same argument as the ledgers one line above, and the reason the cache is a
        // shared `Arc` rather than a per-session map: a parked tab's diff answers are
        // the largest thing it holds (the budget is sized in megabytes, the tab's
        // 挂起成本 line is 10 MB) and nothing will read them until the user returns.
        // Returning them here is what makes 「LRU 64MB」 a budget the Active tab
        // actually gets to use instead of something ten background tabs divide up.
        // Re-walking is a recompute, which is exactly what a suspended tab accepted.
        if let Some(cache) = &self.diff_cache {
            let released = cache.release(self.id.as_str());
            if released > 0 {
                tracing::debug!(repo = %self.id, released, "diff cache entries released on suspend");
            }
        }
        Ok(())
    }

    /// Moves a suspended session back to `Active`.
    ///
    /// The mirror edge of [`RepoSession::suspend`] under DESIGN.md 4.7's state
    /// diagram (`Active ◀──切回标签── Suspended`). Nothing is pre-warmed here:
    /// the fresh snapshot re-read that 4.7 promises on re-visit happens on the
    /// next `snapshot()`/refresh, and restarting the watcher is again the
    /// router's side of the same boundary.
    pub fn resume(&mut self) -> Result<(), ApiError> {
        self.state = self
            .state
            .transition(RepoSessionState::Active)
            .map_err(|error| {
                ApiError::new("repo.illegal_transition", "error.internal")
                    .with_context(error.to_string())
            })?;
        Ok(())
    }

    /// The watch notice a suspended repository reports instead of the one its
    /// dead watcher left behind.
    ///
    /// A parked repository has no watcher handle any more, so the notice the
    /// router cached when the watch was started would be a lie: it still says
    /// `native`, and DESIGN.md 4.4 asks the status strip to tell the user how
    /// changes are *currently* detected. Answering from `state()` instead keeps
    /// `watch_status` truthful without a new field to invalidate, and gives every
    /// producer — the query, the open dedupe, the resync — the same answer.
    ///
    /// No detail text: nothing failed, so there is nothing for a tooltip to say
    /// beyond the mode's own copy.
    pub fn park_notice(&self) -> Option<crate::app::watcher::WatchNotice> {
        (self.state == RepoSessionState::Suspended).then(|| {
            crate::app::watcher::WatchNotice::chosen(crate::app::watcher::WatchMode::Parked, None)
        })
    }

    /// Hands the sync lane its credential handle, once, at open time.
    ///
    /// The session keeps its own clone because the credential *actions* (the login
    /// dialog's save, the panel's forget) are session methods: they have to validate
    /// the URL against a real remote of *this* repository before a secret is accepted,
    /// and only the session can answer "is `origin` one of my remotes?".
    pub fn attach_credentials(
        &mut self,
        handle: std::sync::Arc<crate::domain::credentials::CredentialHandle>,
    ) {
        self.sync.attach_credentials(std::sync::Arc::clone(&handle));
        self.credentials = Some(handle);
    }

    pub fn refresh_module_roots(&mut self) {
        self.module_roots = self.detector.detect(&self.root).unwrap_or_default();
    }

    /// Arming the Stop button for the network operation about to run on this session.
    ///
    /// Called by the router from inside the job closure, immediately before the sync
    /// call, so the flag the adapter polls is the flag `JobManager::cancel` flips for
    /// *this* job. Two tabs sharing nothing but a process can therefore never stop each
    /// other's work, and a session whose job was never armed is "nobody pressed Stop".
    ///
    /// Deliberately a plain setter rather than a guard object: the session mutex already
    /// serialises operations on one lane, so the flag cannot be swapped out from under a
    /// running spawn by a second caller.
    pub fn set_cancellation(&mut self, cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.cancellation = Some(std::sync::Arc::clone(&cancelled));
        self.sync
            .set_cancellation(std::sync::Arc::clone(&cancelled));
        // The LFS lane is a second adapter instance over the same repository, so
        // it needs its own copy of the flag. Both get it rather than "whichever
        // lane this job uses", because the router arms the session before it
        // knows which verb will be spawned — and one Stop press must stop the
        // child that is actually running, not the one the armer guessed at.
        if let Some(lane) = self.lfs.as_mut() {
            lane.set_cancellation(cancelled);
        }
    }

    /// Installs this job's execution-trace sink on every lane that can spawn a child
    /// process (DESIGN.md 4.12.8 「Git 控制台记录所有 shell 调用」, D90).
    ///
    /// Mirrors [`RepoSession::set_cancellation`] for the same reason: the router arms the
    /// session *before* it knows which verb will run, so arming "whichever lane this job
    /// probably uses" would silently attribute a fetch's spawns to nobody when the operation
    /// turns out to go through the LFS lane. One call, every spawner.
    ///
    /// Callers owe the clear-after-use contract that
    /// [`crate::ports::GitRead::set_trace_sink`] states: an adapter outlives the job, so a
    /// sink left installed would keep appending to a finished job's trace.
    /// [`crate::app::router::RepoRouter::with_armed_session`] owns that bracket, which is
    /// why no other call site should exist.
    pub fn set_trace_sink(&mut self, sink: crate::domain::trace::TraceSink) {
        self.read.set_trace_sink(sink.clone());
        // The fallback read lane is a second adapter instance over the same repository,
        // reachable mid-operation when the primary lane fails a capability probe. Skipping
        // it would make "the trace stopped after the first command" the normal answer for
        // exactly the repositories whose adapter is already known to be flaky.
        if let Some(fallback) = self.fallback.as_mut() {
            fallback.set_trace_sink(sink.clone());
        }
        self.sync.set_trace_sink(sink.clone());
        if let Some(lane) = self.worktree.as_mut() {
            lane.set_trace_sink(sink.clone());
        }
        if let Some(lane) = self.submodule.as_mut() {
            lane.set_trace_sink(sink.clone());
        }
        if let Some(lane) = self.lfs.as_mut() {
            lane.set_trace_sink(sink);
        }
        // `write` is deliberately absent: `GitWrite` has no `set_trace_sink` because every
        // write in this engine is either a libgit2 call (no child process to record) or
        // routed through `sync`. Adding a no-op to that trait to make this list look
        // complete would advertise a trace that cannot exist.
    }

    /// Whether Stop was pressed for the job that owns this session right now.
    ///
    /// Only the *local* half of a multi-step command polls this — every network call
    /// already polls the same flag inside the sync lane. Checked at a point where the
    /// repository is in a state the user can live with: Update Project asks between
    /// branch deletes, after the restore, because that is the only loop whose
    /// remaining iterations are all skippable (DESIGN.md 2.9.7, 2.9.7).
    fn cancel_requested(&self) -> bool {
        self.cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub fn head(&self) -> Result<Option<HeadInfo>, ApiError> {
        self.read.head().map_err(api_error)
    }

    /// Both lanes merged into row keys: read lane = unstaged/untracked/conflict,
    /// write lane = staged half (M1 Step 5). Conflicts are kept once.
    pub fn merged_changes(&self) -> Result<Vec<Change>, ApiError> {
        let mut merged: BTreeMap<ChangeKey, Change> = BTreeMap::new();
        for change in self.read.status().map_err(api_error)? {
            merged.insert(change.key(), change);
        }
        for change in self.write.staged_changes().map_err(api_error)? {
            merged.insert(change.key(), change);
        }
        Ok(merged.into_values().collect())
    }

    /// Attach per-file +/- counts to status rows (DESIGN.md change-list row,
    /// task lane "diffstat badges"). Eager, and affordable because the cost is
    /// bounded by *stages*, not files: at most two `git diff --numstat` spawns
    /// per snapshot (one per side), measured on a 580-file repository in
    /// `.tmp/probe89.log` at best 54.0 ms (staged) + 79.8 ms (worktree) and,
    /// once the same repository is clean, 31.6 ms + 28.8 ms (`.tmp/probe90.log`)
    /// — against a `git --version` floor of 5.9 ms, so a per-file loop would
    /// still cost seconds. Stages with no rows are skipped, so an all-staged
    /// repo pays one call.
    ///
    /// Counts are keyed by (path, stage) and only overwrite rows that exist:
    /// a numstat row with no status row (e.g. a submodule edge case) is
    /// dropped, and a status row with no numstat row (untracked files, which
    /// appear in no diff at all — `.tmp/probe72.log` §Q3) keeps `None`. A
    /// failing or unimplemented counts call keeps that side at `None`:
    /// missing numbers must never fail the snapshot, and never become a
    /// fabricated 0 (绿色不许撒谎). Rows produced by the gix lane still get
    /// CLI counts: both lanes read the same index and worktree, so the
    /// numbers are honest for either row source — the alternative, gating on
    /// row provenance, would make one repo display two different postures.
    fn attach_counts(&self, mut changes: Vec<Change>) -> Vec<Change> {
        if changes.is_empty() {
            return changes;
        }
        let mut counts: std::collections::BTreeMap<(RepoPath, Stage), (Option<u64>, Option<u64>)> =
            BTreeMap::new();
        for stage in [Stage::Staged, Stage::Unstaged] {
            if !changes.iter().any(|change| change.stage == stage) {
                continue;
            }
            // `read_with_fallback` routes the gix primary's
            // `E_NOT_IMPLEMENTED` (native stats would mean re-diffing every
            // blob — see the port doc) to the system-git lane. Any error,
            // including "no lane implements this", degrades to no numbers.
            let Ok(rows) = self.read_with_fallback(|read| read.change_counts(stage)) else {
                continue;
            };
            for (path, row_stage, adds, dels) in rows {
                counts.insert((path, row_stage), (adds, dels));
            }
        }
        for change in &mut changes {
            if let Some((adds, dels)) = counts.get(&(change.path.clone(), change.stage)) {
                change.additions = *adds;
                change.deletions = *dels;
            }
        }
        changes
    }

    /// Take the next generation number from the repository's authority.
    ///
    /// A poisoned cell is survived rather than propagated: the counter's only job is
    /// to order events, a panic mid-increment leaves it consistent at worst in
    /// having skipped one number, and failing the user's status read over a panic in
    /// an unrelated thread would turn one dead command into a dead tab.
    fn next_generation(&self) -> u64 {
        let mut cell = self
            .generation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cell = cell.wrapping_add(1);
        *cell
    }

    fn build_snapshot(&self, generation: u64, changes: Vec<Change>) -> Result<Snapshot, ApiError> {
        let head = self.read.head().map_err(api_error)?;
        // Shallow-ness goes through the fallback chain for the same reason the
        // other optional reads do: a lane without a native answer says
        // `E_NOT_IMPLEMENTED` and the system-git lane gets the chance to
        // answer. The `unwrap_or(false)` is a deliberate availability trade:
        // `shallow` is a disclosure flag, not a precondition — failing the
        // whole snapshot because *no* lane can answer one flag file would hide
        // the status list too, and a session with zero implementing read lanes
        // only exists in test harnesses. Production opens with the gix lane,
        // which overrides the port default with a one-stat native answer.
        let shallow = self
            .read_with_fallback(|read| read.is_shallow())
            .unwrap_or(false);
        let status = StatusSummary::from_changes(&changes);
        Ok(Snapshot {
            schema_version: crate::api::SCHEMA_VERSION,
            repo_id: self.id.as_str().to_string(),
            repo_root: self.id.as_str().to_string(),
            head: head.as_ref().map(|info| info.id.to_hex()),
            head_branch: head.as_ref().and_then(|info| info.branch.clone()),
            detached: head.as_ref().is_some_and(|info| info.detached),
            generation,
            status: StatusDto::from(status),
            changes: changes.iter().map(|change| change.into()).collect(),
            module_roots: self
                .module_roots
                .iter()
                .map(|root| root.as_str().to_string())
                .collect(),
            shallow,
        })
    }

    /// First paint without a status scan: HEAD/branch/module roots from the
    /// cache (or empty on a cold open). Never written to the disk cache because
    /// it is not an authoritative change list; the background refresh replaces
    /// it within one status pass (4.3 / 5.10 skeleton).
    ///
    /// Leaves [`RepoSession::changes_cache`] alone on purpose: an empty list here is
    /// the *shape* of the answer, not a scanned one, and the worktree badge reads the
    /// cache. Publishing an empty cache would paint「干净」for a repository nobody has
    /// looked at — the posture 「no badge yet」 exists to refuse, and an absent cache is
    /// exactly that answer ([`RepoSession::current_worktree_dirty`]).
    pub fn skeleton_snapshot(&mut self) -> Result<Snapshot, ApiError> {
        let generation = self.next_generation();
        self.build_snapshot(generation, Vec::new())
    }

    pub fn snapshot(&mut self) -> Result<Snapshot, ApiError> {
        let changes = self.attach_counts(self.merged_changes()?);
        let generation = self.next_generation();
        let snapshot = self.build_snapshot(generation, changes.clone())?;
        self.changes_cache = Some(CachedChanges {
            generation,
            changes,
        });
        if let Some(cache) = &self.cache {
            cache.save(&snapshot);
        }
        Ok(snapshot)
    }

    /// The pull half of DESIGN.md 4.10 「事件只带 oid / 路径，UI 按需拉取」: the change list a
    /// [`crate::api::SnapshotNotice`] counted but did not carry, without a second scan.
    ///
    /// # Why this exists next to [`Self::snapshot`] instead of being it
    ///
    /// The notice the shell is answering came from a scan the engine already paid for —
    /// measured at 54.0 ms + 79.8 ms of `git diff --numstat` on a 580-file tree, against a
    /// 5.9 ms floor (`.tmp/probe89.log`, `.tmp/probe90.log`). Answering a pull by rescanning
    /// would double the price of every save in the working tree, and would *also* be wrong:
    /// the rescan sees edits made since the notice, so the rows would no longer match the
    /// `status` totals the shell just painted from it. The pull therefore replays the cached
    /// scan under the generation that scan published — see
    /// [`RepoSession::changes_cache`] for why the number travels with the rows.
    ///
    /// # When there is nothing cached
    ///
    /// A parked tab had its cache released by [`Self::suspend`] (DESIGN 4.7 「内存缓存释放」),
    /// so `None` means "no scan to hand over" and this falls back to a real [`Self::snapshot`].
    /// That is not a wasted scan: the re-activated tab has to be told its current state
    /// anyway, and 4.7's 「切回先渲染快照再后台刷新」 promises exactly one re-read there.
    ///
    /// A replay writes no disk cache and mints no number: the scan it answers is already
    /// stored, and a second number for one scan would outrank the notice the shell is still
    /// applying and make it discard that notice's badge update as stale.
    pub fn fetch_snapshot(&mut self) -> Result<Snapshot, ApiError> {
        let Some(cached) = self.changes_cache.clone() else {
            return self.snapshot();
        };
        self.build_snapshot(cached.generation, cached.changes)
    }

    /// Incremental refresh for watcher dirty paths (4.4 / 5.7). Only the dirty
    /// paths are rescanned; untouched rows come from the previous snapshot.
    pub fn refresh_paths(&mut self, dirty: &[std::path::PathBuf]) -> Result<Snapshot, ApiError> {
        if self.changes_cache.is_none() || dirty.is_empty() {
            return self.snapshot();
        }
        let mut dirty_paths: Vec<RepoPath> = Vec::new();
        for path in dirty {
            let relative = path.strip_prefix(&self.root).unwrap_or(path);
            let text = relative.to_string_lossy().replace('\\', "/");
            if text.is_empty() || text == "." {
                // A directory root change can affect anything below it.
                return self.snapshot();
            }
            if let Ok(path) = RepoPath::new(text) {
                dirty_paths.push(path);
            }
        }
        dirty_paths.sort();
        dirty_paths.dedup();
        if dirty_paths.is_empty() {
            return self.snapshot();
        }
        let scoped = self.read_with_fallback(|read| read.status_scoped(&dirty_paths))?;
        let staged = self.write.staged_changes().map_err(api_error)?;
        let mut merged: BTreeMap<ChangeKey, Change> = BTreeMap::new();
        let is_dirty = |path: &RepoPath| {
            dirty_paths.iter().any(|dirty| {
                path == dirty || path.as_str().starts_with(&format!("{}/", dirty.as_str()))
            })
        };
        for change in self
            .changes_cache
            .as_ref()
            .map(|cached| cached.changes.as_slice())
            .unwrap_or_default()
        {
            if !is_dirty(&change.path) {
                merged.insert(change.key(), change.clone());
            }
        }
        for change in scoped {
            merged.insert(change.key(), change);
        }
        for change in staged {
            merged.insert(change.key(), change);
        }
        // Priced again in full, not just for the dirty paths: the counts lane answers per
        // *stage* (one `git diff --numstat` spawn per side), so a path-scoped price list is
        // not something the port can be asked for — see [`Self::attach_counts`]. Carrying the
        // cached rows' existing prices and skipping the call would save two spawns and leave
        // every row of a stale-but-untouched path priced from the revision it was last
        // diffed against, which for a staged file the user just amended with `git commit
        // --amend` outside the app is the wrong number.
        let changes = self.attach_counts(merged.into_values().collect());
        let generation = self.next_generation();
        let snapshot = self.build_snapshot(generation, changes.clone())?;
        self.changes_cache = Some(CachedChanges {
            generation,
            changes,
        });
        if let Some(cache) = &self.cache {
            cache.save(&snapshot);
        }
        Ok(snapshot)
    }

    fn parse_paths(&self, paths: &[String]) -> Result<Vec<RepoPath>, ApiError> {
        paths
            .iter()
            .map(|path| {
                RepoPath::new(path.as_str()).map_err(|_| ApiError::invalid_path(path.as_str()))
            })
            .collect()
    }

    fn selection_for_paths(changes: &[Change], paths: &BTreeSet<RepoPath>) -> BTreeSet<ChangeKey> {
        changes
            .iter()
            .filter(|change| paths.contains(&change.path))
            .map(|change| change.key())
            .collect()
    }

    pub fn stage(&mut self, paths: &[String], stage: bool) -> Result<Snapshot, ApiError> {
        let paths = self.parse_paths(paths)?;
        if paths.is_empty() {
            return Err(ApiError::new(
                "stage.nothing_selected",
                "stage.nothing_selected",
            ));
        }
        let changes = self.merged_changes()?;
        let wanted = if stage {
            Stage::Unstaged
        } else {
            Stage::Staged
        };
        for path in &paths {
            let present = changes
                .iter()
                .any(|change| change.path == *path && change.stage == wanted);
            if !present {
                return Err(
                    ApiError::new("session.path_not_changed", "session.path_not_changed")
                        .with_context(path.as_str()),
                );
            }
        }
        if stage {
            self.write.stage_worktree(&paths).map_err(api_error)?;
        } else {
            self.write.reset_paths(&paths).map_err(api_error)?;
        }
        self.snapshot()
    }

    pub fn commit(
        &mut self,
        message: &str,
        paths: &[String],
        amend: bool,
        amend_options: Option<AmendOptionsDto>,
        options: crate::api::CommitOptionsDto,
    ) -> Result<CommitResultDto, ApiError> {
        let paths = self.parse_paths(paths)?;
        let selected: BTreeSet<RepoPath> = paths.into_iter().collect();
        let changes = self.merged_changes()?;
        let selection = Self::selection_for_paths(&changes, &selected);
        if selection.is_empty() {
            return Err(commit_error(CommitRequestError::NothingSelected));
        }
        let scope = CommitScope::from_selection(&changes, &selection);
        // D1: the UI may select only the STAGED row of a path that also has an
        // unstaged row (`MM a.txt`). `selection_for_paths` is path-shaped and so
        // picks up both rows; `staged_only` tells the write lane not to re-stage
        // the work tree for the path, so the commit carries the index content and
        // the unstaged half survives. Intersected with paths that really are in
        // this scope and really have a staged row, so a malformed or stale list
        // cannot change the meaning of the request.
        let staged_only: Vec<RepoPath> = {
            let in_scope: BTreeSet<RepoPath> = scope.paths().into_iter().collect();
            options
                .staged_only
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .filter_map(|path| RepoPath::new(path.as_str()).ok())
                .filter(|path| {
                    in_scope.contains(path)
                        && changes
                            .iter()
                            .any(|change| change.path == *path && change.stage == Stage::Staged)
                })
                .collect()
        };
        let options_amend: AmendOptions = amend_options.map(Into::into).unwrap_or_default();
        let previous = if amend && options_amend.keep_message {
            self.write.head_message().map_err(api_error)?
        } else {
            None
        };
        let identity = self.write.identity().map_err(api_error)?;
        let author_override = options.author.as_ref().map(|author| {
            // The author time mirrors git: "now" with the committer's offset.
            Signature::new(
                author.name.clone(),
                author.email.clone(),
                identity.time_seconds,
                identity.offset_minutes,
            )
        });
        let extras = CommitExtras {
            sign_off: options.sign_off,
            sign_off_signature: options.sign_off.then(|| identity.clone()),
            author: author_override.clone(),
            run_hooks: self.hook_run(options.run_hooks),
            // Same resolution rule as `run_hooks` above, with the opposite resting
            // value: a caller that bypasses the router gets an unsigned commit,
            // because signing is the branch that can fail (no key, no pinentry) and
            // the safe default is the one that keeps the happy path working
            // (2.13.1). The router normally fills this from `git.signCommits`.
            sign: options.sign.unwrap_or(false),
        };
        let mut request = CommitRequest::from_scope_with(
            &scope,
            message,
            amend,
            options_amend,
            previous.as_deref(),
            extras,
        )
        .map_err(commit_error)?;
        request.staged_only = staged_only;
        let has_head = self.head()?.is_some();
        request
            .validate_against_head(has_head)
            .map_err(commit_error)?;
        let author = author_override.as_ref().unwrap_or(&identity);
        let id = self
            .write
            .commit_paths(&request, author, &identity)
            .map_err(api_error)?;
        // Refresh so subsequent reads see the new HEAD before the caller renders.
        self.snapshot()?;
        Ok(CommitResultDto { id: id.to_hex() })
    }

    pub fn commit_and_push(
        &mut self,
        message: &str,
        paths: &[String],
        amend: bool,
        amend_options: Option<AmendOptionsDto>,
        options: crate::api::CommitOptionsDto,
    ) -> Result<CommitAndPushResultDto, ApiError> {
        let commit = self.commit(message, paths, amend, amend_options, options)?;
        let head = self.head()?;
        let Some(head) = head else {
            return Err(ApiError::new("push.no_head", "push.no_head").with_context(&commit.id));
        };
        let Some(branch) = head.branch.clone() else {
            // The commit exists locally; the push phase is impossible without a
            // symbolic HEAD. Two-phase contract: never roll back the commit.
            return Err(ApiError::new("push.detached", "push.detached").with_context(&commit.id));
        };
        match self.sync.push(&branch, None, false) {
            Ok(report) => match report.outcome {
                crate::ports::PushOutcome::Pushed => Ok(CommitAndPushResultDto {
                    commit,
                    push: PushStatusDto::Pushed,
                    push_hint: None,
                    push_error: None,
                }),
                crate::ports::PushOutcome::NoUpstream { remote, branch } => {
                    Ok(CommitAndPushResultDto {
                        commit,
                        push: PushStatusDto::SkippedNoUpstream,
                        push_hint: Some(PushHintDto { remote, branch }),
                        push_error: None,
                    })
                }
            },
            Err(error) => Ok(CommitAndPushResultDto {
                commit,
                push: PushStatusDto::Failed,
                push_hint: None,
                push_error: Some(error.into()),
            }),
        }
    }

    pub fn rollback(
        &mut self,
        paths: &[String],
        delete_added: bool,
    ) -> Result<RollbackResultDto, ApiError> {
        let paths = self.parse_paths(paths)?;
        let selected: BTreeSet<RepoPath> = paths.into_iter().collect();
        let changes = self.merged_changes()?;
        let selection = Self::selection_for_paths(&changes, &selected);
        let request = RollbackRequest::from_selection(&changes, &selection, delete_added)
            .map_err(rollback_error)?;
        self.write.rollback_paths(&request).map_err(api_error)?;
        self.snapshot()?;
        Ok(RollbackResultDto {
            tracked_count: request.tracked.len() as u32,
            added_count: request.added.len() as u32,
        })
    }

    /// 「取得此版本」 (DESIGN.md 2.12 file history): restore exact files out of one
    /// commit. The pure decision lives in [`crate::domain::restore::assess`]; this
    /// lane is its only authorised caller, so every branch — including the empty
    /// selection the UI already disables — is answered from live state, never from a
    /// UI-side guess. Everything runs inside the one session lock the router holds:
    /// the status read the decision used and the write that follows cannot describe
    /// two different working trees.
    ///
    /// `run_hooks` is a parameter rather than a field because the value is the
    /// 2.11.2 「Git hooks 开关」 setting the *router* owns (same source as checkout and worktree add),
    /// and a session that invented its own default would silently disagree with the
    /// user's hook policy.
    pub fn restore_from_commit(
        &mut self,
        commit: &str,
        paths: &[String],
        confirm: bool,
        run_hooks: bool,
    ) -> Result<RestoreOutcomeDto, ApiError> {
        // 1. The clicked row is already a resolved oid; anything that does not
        // parse is a malformed request, answered before any spawn (the domain
        // RestoreRequest doc gives the resolution-before-dialog reason).
        let commit = Oid::from_hex(commit).map_err(|_| ApiError::invalid_oid(commit))?;
        // 2. Invalid path shapes are the caller's bug; an *empty* list is a legal
        // request the engine answers with EmptySelection below, deliberately not
        // short-circuited here — same reasoning as the domain variant's doc.
        let requested = self.parse_paths(paths)?;
        // 3. One batched read answers "what does this commit hold at each exact
        // path" for the whole selection; the fallback chain gives the system-git
        // lane the chance when the primary lane cannot ask.
        let entries = self.read_with_fallback(|read| read.tree_entries(commit, &requested))?;
        // 4. Split the selection by that answer: restorable / absent / not-a-file.
        let targets = RestoreTargets::classify_from_entries(&requested, &entries.entries);
        // 5. The merged status is the risk list; conflicts and untracked
        // collisions become refusals inside assess, dirty paths become the
        // confirmation.
        let changes = self.merged_changes()?;
        // 6. `creates` (paths that *appear* rather than change) needs "does HEAD
        // hold this path". No dedicated port method exists — `tree_entries` is the
        // only per-commit per-path capability — so HEAD's tree is asked through the
        // same contract once, and an unborn HEAD simply holds nothing. This is one
        // batched read, never one spawn per path, and it is used by assess only for
        // reporting, never to decide whether to run (its doc says so).
        let head_paths: BTreeSet<RepoPath> = match self.read.head().map_err(api_error)? {
            Some(head) => self
                .read_with_fallback(|read| read.tree_entries(head.id, &targets.files))?
                .entries
                .into_iter()
                .filter(|(_, kind)| *kind == TreeEntry::File)
                .map(|(path, _)| path)
                .collect(),
            None => BTreeSet::new(),
        };
        let in_head = |path: &RepoPath| head_paths.contains(path);
        // 7. The decision, order included (unusable before refusals before the
        // confirmation question) — all inside the pure core.
        let decision = restore::assess(&commit, &targets, &changes, &in_head, confirm);
        // 8. Every branch except Execute writes nothing and crosses IPC as-is.
        let plan = match &decision {
            RestoreDecision::Execute(plan) => plan,
            other => return Ok(RestoreOutcomeDto::from(other.clone())),
        };
        // 9. The parked safety copy runs *first* and its errors bubble untouched: a
        // failed stash means the at-risk work is still on disk and the restore must
        // not proceed, exactly like the Smart Checkout lane refuses to switch after
        // parking failed. `stash_scope` is the engine's own uncapped path list, so
        // the entry holds every at-risk file, not the dialog's capped preview.
        if plan.stashed {
            self.write
                .stash_push_scoped(&plan.stash_scope())
                .map_err(api_error)?;
        }
        let request = RestoreRequest {
            commit,
            paths: plan.paths.clone(),
            run_hooks,
        };
        self.write
            .restore_from_commit(&request)
            .map_err(api_error)?;
        // 10. Refresh the cached snapshot so the follow-up emit shows the written
        // files, then quote the plan — the numbers the engine acted on, not a
        // re-verification read that would only measure git a second time.
        self.snapshot()?;
        Ok(RestoreOutcomeDto::from_plan(plan, true))
    }

    fn untracked_only(&self, changes: &[Change], paths: &[RepoPath]) -> Result<usize, ApiError> {
        if paths.is_empty() {
            return Err(ApiError::new(
                "ignore.nothing_selected",
                "ignore.nothing_selected",
            ));
        }
        for path in paths {
            let untracked = changes
                .iter()
                .any(|change| change.path == *path && change.kind == ChangeKind::Untracked);
            if !untracked {
                return Err(
                    ApiError::new("ignore.not_untracked", "ignore.not_untracked")
                        .with_context(path.as_str()),
                );
            }
        }
        Ok(paths.len())
    }

    /// Ask the CRLF guard about the paths a commit is about to stage
    /// (DESIGN.md 2.10.4 「CRLF 警告」, 2.10.5 「相同；设置可关闭」).
    ///
    /// Read-only by contract: the dialog's two buttons are separate commands
    /// (`commit` and [`Self::apply_eol_fix`]), so dismissing the dialog cannot leave
    /// the repository changed. The scope is derived through [`CommitScope`] — the
    /// same primitive `commit` uses — because the question the dialog answers is
    /// "what will *this* commit do"; a gate that widened or narrowed the selection
    /// relative to the commit would be answering a different question than the one
    /// the user is about to act on.
    ///
    /// Every read goes through [`Self::read_with_fallback`]: `eol_config` and
    /// `eol_attributes` are answered by parsing git's own output rather than
    /// reimplemented here, because an attribute resolver that disagrees with
    /// `git check-attr` on one precedence rule would silently disagree about whether
    /// a user's bytes survive their own commit.
    pub fn assess_eol(
        &mut self,
        paths: &[String],
        guard: Option<bool>,
    ) -> Result<EolAssessmentDto, ApiError> {
        let changes = self.merged_changes()?;
        let selected = Self::selection_for_scope_paths(&changes, &self.parse_paths(paths)?);
        let scope = CommitScope::from_selection(&changes, &selected);
        if scope.is_empty() {
            // Nothing to commit means nothing to predict. Reported as a quiet
            // assessment rather than an error: the panel can disable the button,
            // but a race between deselection and click must not surface as a
            // failure toast for a commit that was simply empty.
            return Ok(EolAssessmentDto::Suppressed);
        }

        let raw = self.read_with_fallback(|read| read.eol_config())?;
        match resolve_policy(&raw, guard, Platform::from_host()) {
            EolPolicy::Suppressed => Ok(EolAssessmentDto::Suppressed),
            EolPolicy::Unusable(unusable) => Ok(EolAssessmentDto::Unusable {
                key: unusable.key.to_string(),
                raw: unusable.raw,
            }),
            EolPolicy::Live(config) => {
                let report = self.assess_scope(config, &scope, &changes)?;
                Ok(EolAssessmentDto::Assessed {
                    policy: EolPolicyDto::from_live(&config),
                    flagged: report.flagged.iter().map(EolFlaggedDto::from).collect(),
                    unreadable: report
                        .unreadable
                        .iter()
                        .map(EolUnreadableDto::from)
                        .collect(),
                    blocks_commit: report.blocks_commit,
                })
            }
        }
    }

    /// 「修复并提交」 (DESIGN.md 2.10.4): rewrite the listed working-tree files to the
    /// line endings the plan already resolves them to, then stage them so the commit
    /// the dialog leads into cannot fail on `core.safecrlf`.
    ///
    /// Re-reads config, attributes and bytes at click time instead of reusing the
    /// dialog's assessment. That is deliberate: the dialog may sit open while the
    /// user's editor saves, and writing an older snapshot's "fixed" bytes over newer
    /// content would be data loss invented by the guard meant to prevent data loss.
    /// A path that no longer needs a fix simply is not flagged, and a path that
    /// cannot be reached lands in [`EolFixDto::skipped`] — which is why the DTO
    /// answers paths rather than a bare verdict.
    ///
    /// The set of files written comes from [`assess_inputs`], the same pure function
    /// that produced the dialog's list, so the dialog can never offer to fix a file
    /// the engine then declines to touch (or vice versa) — the two screens would
    /// drift the moment either one grew its own judgement.
    ///
    /// Staging is part of this command and not left to the following commit: with
    /// `core.safecrlf=true` the write lane refuses an irreversible file *while
    /// staging it* — libgit2 runs the clean filter inside `add`
    /// ([`crate::adapters::git2`]'s `stage_request_paths`) and system git's `add`
    /// aborts the whole batch — so "fix the files and let the commit stage them"
    /// would walk straight back into the refusal this command exists to clear.
    pub fn apply_eol_fix(&mut self, paths: &[String]) -> Result<EolFixDto, ApiError> {
        let paths = self.parse_paths(paths)?;
        if paths.is_empty() {
            return Err(ApiError::new(
                "eol.nothing_selected",
                "eol.nothing_selected",
            ));
        }
        let changes = self.merged_changes()?;
        let config = self.eol_fix_config()?;
        let inputs = self.gate_inputs(&config, &paths, &changes)?;
        let report = assess_inputs(config, &inputs);

        let mut fixed: Vec<RepoPath> = Vec::new();
        for flagged in report.flagged.iter() {
            // The path is re-derived through the reader's own guard rather than
            // joined straight onto the root: the bytes about to be overwritten are
            // the most sensitive write in the application, and the traversal rules
            // must stay single-sourced (DESIGN 2.13.2).
            let absolute = crate::adapters::fsread::worktree_path(&self.root, &flagged.path)
                .map_err(api_error)?;
            std::fs::write(&absolute, &flagged.fixed_bytes).map_err(|error| {
                ApiError::new("eol.write_failed", "eol.write_failed")
                    .with_context(format!("{}: {error}", flagged.path))
            })?;
            fixed.push(flagged.path.clone());
        }

        if !fixed.is_empty() {
            self.write.stage_worktree(&fixed).map_err(api_error)?;
            self.snapshot()?;
        }
        Ok(EolFixDto {
            fixed: fixed.iter().map(|path| path.as_str().to_string()).collect(),
            skipped: report
                .unreadable
                .iter()
                .map(EolUnreadableDto::from)
                .collect(),
        })
    }

    /// The config an explicit 「修复并提交」 runs under.
    ///
    /// [`resolve_policy`] is asked with the guard forced on, because the user clicked
    /// the button: a settings switch that suppresses the *warning* must not turn the
    /// action they just chose into a silent no-op. `Suppressed` is therefore
    /// unreachable by construction, and the arm returns a refusal instead of an
    /// answer so that a future change to `resolve_policy` shows up as an error code in
    /// the console lane rather than as a fix that quietly fixed nothing.
    fn eol_fix_config(&self) -> Result<EolConfig, ApiError> {
        let raw = self.read_with_fallback(|read| read.eol_config())?;
        match resolve_policy(&raw, Some(true), Platform::from_host()) {
            EolPolicy::Live(config) => Ok(config),
            EolPolicy::Unusable(unusable) => {
                Err(ApiError::new("eol.config_unusable", "eol.config_unusable")
                    .with_context(format!("{}={}", unusable.key, unusable.raw)))
            }
            EolPolicy::Suppressed => Err(ApiError::new(
                "eol.config_unreachable",
                "eol.config_unreachable",
            )),
        }
    }

    /// Read the gate's inputs for one set of paths and fold them into [`EolInput`]
    /// rows. Shared by the assessment and the fix so the two can never disagree about
    /// a path's answer *or* about why it has none.
    ///
    /// Returns no rows at all when [`may_convert`] says no conversion is reachable:
    /// that keeps the file reads off the critical path for the common
    /// `core.autocrlf=false` + no-attributes repository, and returning an empty list
    /// (rather than rows with no bytes) is what stops the short-circuit from being
    /// reported to the user as unreadable files. "The gate decided not to look" and
    /// "the file could not be opened" must never render with the same sentence.
    ///
    /// An input's [`ChangeKind`] comes from `changes`; a request path absent from them
    /// is treated as [`ChangeKind::Modified`] rather than skipped, because a file that
    /// appeared or changed since the caller built its scope is a real file the gate
    /// should look at, not a deletion.
    fn gate_inputs(
        &self,
        config: &EolConfig,
        paths: &[RepoPath],
        changes: &[Change],
    ) -> Result<Vec<EolInput>, ApiError> {
        let rows = self.read_with_fallback(|read| read.eol_attributes(paths))?;
        let mut attributes: HashMap<RepoPath, EolAttributes> = rows.entries.into_iter().collect();
        for path in &rows.incomplete {
            // Drop the placeholder answer the adapter has to emit for its invariant
            // ("every requested path appears once") so the gap reads as a gap.
            attributes.remove(path);
        }

        // Whether an attribute could change a plan. `.git/info/attributes` and
        // `core.attributesFile` live outside the worktree, so the read lane is the
        // only party that can establish "nothing applies" — and only for the paths it
        // answered for. Defaulting to *true* keeps the gate live for every path the
        // attribute read failed on; defaulting to false would let a transient
        // `check-attr` failure switch the guard off for exactly the repositories that
        // most need it.
        let attributes_may_apply = paths
            .iter()
            .any(|path| attributes.get(path).is_none_or(EolAttributes::has_effect));
        if !may_convert(config, attributes_may_apply) {
            return Ok(Vec::new());
        }

        let bytes = self.read_with_fallback(|read| read.worktree_bytes(paths))?;
        let mut contents: HashMap<RepoPath, Option<Vec<u8>>> = bytes.entries.into_iter().collect();
        let mut skipped: HashMap<RepoPath, WorktreeUnreadable> =
            bytes.unreadable.into_iter().collect();
        let kinds: HashMap<&RepoPath, ChangeKind> = changes
            .iter()
            .map(|change| (&change.path, change.kind))
            .collect();

        Ok(paths
            .iter()
            .map(|path| EolInput {
                path: path.clone(),
                attributes: attributes.get(path).copied(),
                // `flatten` also covers the only case the port forbids — a path
                // missing from `entries` entirely — and it degrades to the same
                // honest answer as "no content on disk": nothing was read.
                bytes: contents.remove(path).flatten(),
                kind: kinds.get(path).copied().unwrap_or(ChangeKind::Modified),
                skipped: skipped.remove(path),
            })
            .collect())
    }

    /// Run the pure gate over a commit scope. The scope's paths — not the whole
    /// working tree — are what the assessment answers about.
    fn assess_scope(
        &self,
        config: EolConfig,
        scope: &CommitScope,
        changes: &[Change],
    ) -> Result<crate::app::eol::EolReport, ApiError> {
        let inputs = self.gate_inputs(&config, &scope.paths(), changes)?;
        Ok(assess_inputs(config, &inputs))
    }

    /// Map the paths a command was given onto the change rows they name, using the
    /// same "every row for this path" rule as [`Self::selection_for_paths`].
    ///
    /// A path absent from the current changes produces no row, which
    /// [`CommitScope::from_selection`] drops. That is the honest answer: a file the
    /// user deselected, reverted, or that the watcher has not caught up with is not
    /// part of the commit, and the gate inventing a row for it would warn about a
    /// file the commit will not touch.
    fn selection_for_scope_paths(
        changes: &[Change],
        paths: &[RepoPath],
    ) -> std::collections::BTreeSet<ChangeKey> {
        let wanted: std::collections::BTreeSet<&RepoPath> = paths.iter().collect();
        changes
            .iter()
            .filter(|change| wanted.contains(&change.path))
            .map(|change| change.key())
            .collect()
    }

    /// Ask the disk-space advisory about the write a commit is about to perform
    /// (DESIGN.md 2.10.3 「磁盘空间 / 权限不足 | 写操作 | 预检提示，避免半途失败」, D119).
    ///
    /// Read-only, and the answer can never block the commit it precedes — see
    /// [`crate::domain::space::Advice`] for why no measurement we have makes failure
    /// predictable. What it costs is one `stat` per selected path and two volume probes;
    /// no file content is read, which is why [`crate::ports::GitRead::worktree_sizes`]
    /// exists next to the content-reading batch read the CRLF gate uses.
    ///
    /// Three inputs, each from the layer that owns it:
    ///
    /// * **Which paths** — [`CommitScope::paths`], the same primitive [`Self::commit`]
    ///   stages and [`Self::assess_eol`] reads, so the advisory, the gate and the write
    ///   cannot disagree about what "this commit" contains. A rename contributes its
    ///   destination; the source it deletes *frees* space, and that is deliberately not
    ///   netted off — an advisory may overestimate.
    /// * **How big** — sizes only, one object per path (no content, so no hash and no
    ///   dedupe; [`crate::domain::space::object_write_cost`] owns that rule).
    /// * **Where** — [`crate::domain::space::volume_for`], which for this arm is the
    ///   object store rather than the checkout, because a commit writes loose objects
    ///   into the store and a linked worktree's store is elsewhere. The allocation unit
    ///   is probed on that same store volume for the same reason: it prices the store's
    ///   files, not the user's source tree.
    ///
    /// The one failure that is *not* folded into silence is a read-lane error: "the
    /// engine cannot stat this repository" is a broken request, whereas "the volume will
    /// not answer" is a normal state of the world. The UI treats both as no advisory —
    /// unlike the CRLF gate, whose failure the user must see, because that one changes
    /// what bytes end up in their commit.
    pub fn assess_space(&mut self, paths: &[String]) -> Result<SpaceAdviceDto, ApiError> {
        let changes = self.merged_changes()?;
        let selected = Self::selection_for_scope_paths(&changes, &self.parse_paths(paths)?);
        let scope = CommitScope::from_selection(&changes, &selected);
        if scope.is_empty() {
            return Ok(SpaceAdviceDto::Silent);
        }

        let sizes = self.read_with_fallback(|read| read.worktree_sizes(&scope.paths()))?;
        let store = crate::adapters::volume::object_store_dir(&self.root);
        let cost = crate::domain::space::object_write_cost(
            sizes.sizes.iter().map(|(_, size)| *size),
            sizes.unreadable.len(),
            crate::adapters::volume::allocation_unit(&store),
        );
        let (role, volume) = crate::domain::space::volume_for(&cost, &self.root, &store);
        Ok(
            match crate::domain::space::advise(&cost, crate::adapters::volume::free_bytes(volume)) {
                crate::domain::space::Advice::Silent => SpaceAdviceDto::Silent,
                crate::domain::space::Advice::Tight { needed, free } => SpaceAdviceDto::Tight {
                    needed_bytes: needed,
                    free_bytes: free,
                    volume: match role {
                        crate::domain::space::VolumeRole::Store => SpaceVolumeDto::Store,
                        crate::domain::space::VolumeRole::Worktree => SpaceVolumeDto::Worktree,
                    },
                },
            },
        )
    }

    /// Ignored paths with the rule that hid them (DESIGN.md 2.11.1 "Ignored
    /// Files").
    ///
    /// Read-only and never trust-gated: explaining why files are missing from
    /// the change list is the first thing someone inspecting an untrusted
    /// repository wants, and it must not cost them a trust dialog. The gix read
    /// lane returns `E_NOT_IMPLEMENTED`, so `read_with_fallback` answers this one
    /// query with system git; with no fallback configured the caller gets
    /// `E_NOT_IMPLEMENTED` rather than an empty list that looks like "nothing is
    /// ignored".
    ///
    /// The payload is bounded by the engine (`IgnoredListing::cap`); the
    /// `truncated` flag is what keeps that bound honest instead of silent.
    pub fn ignored_files(&mut self) -> Result<IgnoredListDto, ApiError> {
        // The adapter owns the cap (see `IgnoredListing::cap`); forwarding both
        // fields keeps the ceiling in one place, so a second reader cannot
        // disagree with the first about how many rows are honest.
        let listing = self.read_with_fallback(|read| read.ignored_files())?;
        Ok(IgnoredListDto {
            entries: listing
                .entries
                .into_iter()
                .map(IgnoredFileDto::from)
                .collect(),
            truncated: listing.truncated,
        })
    }

    pub fn ignore(
        &mut self,
        paths: &[String],
        target: crate::api::IgnoreTargetDto,
    ) -> Result<IgnoreResultDto, ApiError> {
        let paths = self.parse_paths(paths)?;
        let changes = self.merged_changes()?;
        let written = self.untracked_only(&changes, &paths)?;
        let patterns = patterns_for_paths(&paths);
        let ignore_target: IgnoreTarget = target.into();
        self.write
            .add_to_ignore(&patterns, ignore_target)
            .map_err(api_error)?;
        self.snapshot()?;
        Ok(IgnoreResultDto {
            written: written as u32,
            target: ignore_target.repo_relative_path().to_string(),
        })
    }

    /// Read one ignore file's body for the editor (DESIGN.md gap ④).
    ///
    /// Read-only, so — like `ignored_files` above — it is deliberately usable
    /// on an untrusted session: opening `.gitignore` is how a user decides
    /// whether to trust a repository. The address string is parsed by the
    /// domain, never trusted: a spelling the parser rejects is refused before
    /// any lane resolves a path, which is what keeps the absolute spellings
    /// (the global `core.excludesFile`) from being edited through this lane.
    ///
    /// The staleness token is minted here rather than in the adapter: every
    /// read lane can answer this query, but the gate only works if one single
    /// function hashes "what the editor saw", so session code calls
    /// `blob_token` exactly once per read no matter which engine produced the
    /// bytes. A read of past-cap bytes never reaches here — the lanes refuse
    /// with `E_IGNORE_TOO_LARGE` before allocating.
    pub fn read_ignore_file(&mut self, address: &str) -> Result<IgnoreFileDto, ApiError> {
        let address = parse_ignore_address(address).map_err(|_| {
            ApiError::new(
                crate::ports::E_IGNORE_ADDRESS_UNSUPPORTED,
                "ignore.address.unsupported",
            )
            .with_context(address)
        })?;
        let content = self.read_with_fallback(|read| read.read_ignore_body(&address))?;
        Ok(IgnoreFileDto {
            address: address.display_path(),
            exists: content.exists,
            body: text_lossy(&content.bytes),
            token: if content.exists {
                Some(crate::adapters::git2::blob_token(&content.bytes).map_err(api_error)?)
            } else {
                None
            },
        })
    }

    /// Replace one ignore file's body, gated on the token the read handed out
    /// (DESIGN.md gap ④). The body crosses to the write lane as bytes exactly
    /// as the editor holds them — a whole-file replace that re-serialised its
    /// input would silently rewrite comments, ordering and line endings the
    /// user never touched. The staleness check lives in the lane (last moment
    /// before the atomic rename); this side only maps the refusal into an API
    /// error the editor can offer "reload and re-apply" for.
    pub fn save_ignore_file(
        &mut self,
        address: &str,
        body: &str,
        token: Option<&str>,
    ) -> Result<IgnoreFileDto, ApiError> {
        let address = parse_ignore_address(address).map_err(|_| {
            ApiError::new(
                crate::ports::E_IGNORE_ADDRESS_UNSUPPORTED,
                "ignore.address.unsupported",
            )
            .with_context(address)
        })?;
        self.write
            .save_ignore_body(&address, body.as_bytes(), token)
            .map_err(api_error)?;
        // Refresh the cached snapshot: `.gitignore` appearing or changing can
        // flip which paths the change list shows, and the router re-emits from
        // the session's view after this call.
        self.snapshot()?;
        // Answer with the post-save facts (new token included) so the editor
        // can keep saving without a second round trip. The bytes just written
        // are the body — the lane replaced the file with them verbatim.
        Ok(IgnoreFileDto {
            address: address.display_path(),
            exists: true,
            body: body.to_string(),
            token: Some(crate::adapters::git2::blob_token(body.as_bytes()).map_err(api_error)?),
        })
    }

    /// Read one worktree file for the inline editor (DESIGN.md 2.3 「✎ 编辑」).
    ///
    /// Read-only, so like [`Self::read_ignore_file`] it is usable on an untrusted
    /// session: opening a file is how a user decides whether a repository is worth
    /// trusting, and a restricted tab still shows its diff.
    ///
    /// The lane choice is deliberate even though the answer cannot vary. Every
    /// read engine resolves the same path through the same
    /// [`crate::adapters::fsread`] helper, so no engine can answer this query
    /// differently and no fallback is needed; going through
    /// [`Self::read_with_fallback`] anyway would imply that a gix failure has a
    /// CLI answer, which it does not — the bytes are on the filesystem. What *is*
    /// shared with the other lanes is the traversal guard and the stat-before-read
    /// size gate, which is the reason the port exists at all (2.13.2 forbids a
    /// second, weaker copy of either).
    ///
    /// Two refusals happen here rather than in the adapter, and the split is
    /// "what the bytes *are*" versus "what the path *holds*": a directory or an
    /// over-limit file is the adapter's business (it is the one that measured),
    /// while binary/encoding/lone-CR are properties of bytes that only the domain
    /// has a model of. The order follows that: an answer that is not bytes gets
    /// reported before anything inspects content.
    ///
    /// The staleness token is minted here, once, for the same reason the ignore
    /// editor's is: several lanes can produce these bytes, and the gate only works
    /// if one function hashes "what the editor saw".
    pub fn read_file_body(&mut self, path: &str) -> Result<WorktreeFileReadDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let display = path.as_str().to_string();
        let answer = self.read.worktree_file_body(&path).map_err(api_error)?;
        if let Some(reason) = EditRefuseDto::from_answer(&answer) {
            return Ok(WorktreeFileReadDto::Refuse {
                path: display,
                reason,
            });
        }
        // `from_answer` returned `None`, so this is `Present` or `Absent`; the
        // absent case has no bytes to classify, and classifying an empty slice
        // would report an editable *empty file* — the one confusion this DTO's
        // two arms exist to make unrepresentable.
        let bytes = match &answer {
            crate::ports::WorktreeFileBody::Present(bytes) => bytes.as_slice(),
            _ => {
                return Ok(WorktreeFileReadDto::Ready {
                    path: display,
                    exists: false,
                    body: String::new(),
                    // No file, so no convention observed: an empty document
                    // inherits LF (git's stored convention) and no trailing
                    // break, which is what [`Self::save_file_body`] would write
                    // verbatim if the user saved without typing.
                    bom: false,
                    eol: EolProfileDto::from(crate::domain::eol::WorktreeEol::Empty),
                    final_newline: false,
                    line_count: 0,
                    policy: EditTerminatorDto::from(
                        crate::domain::editable::TerminatorPolicy::for_profile(
                            crate::domain::eol::WorktreeEol::Empty,
                        ),
                    ),
                    token: None,
                });
            }
        };
        match crate::domain::editable::EditableText::classify(bytes) {
            crate::domain::editable::EditableBody::Editable(text) => {
                Ok(WorktreeFileReadDto::Ready {
                    exists: true,
                    policy: EditTerminatorDto::from(
                        crate::domain::editable::TerminatorPolicy::for_profile(text.eol),
                    ),
                    eol: EolProfileDto::from(text.eol),
                    line_count: edit_line_count(text.line_count),
                    final_newline: text.final_newline,
                    bom: text.bom,
                    body: text.body,
                    token: Some(crate::adapters::git2::blob_token(bytes).map_err(api_error)?),
                    path: display,
                })
            }
            refusal => Ok(WorktreeFileReadDto::Refuse {
                path: display,
                reason: EditRefuseDto::from_body(&refusal)
                    // `Editable` was the other arm, so a refusal exists.
                    .unwrap_or(EditRefuseDto::NotText),
            }),
        }
    }

    /// Write one worktree file from the inline editor (DESIGN.md 2.3).
    ///
    /// The bytes are assembled here, from the submitted text plus the four facts
    /// the read DTO carried, and *then* handed to the lane with the token. That
    /// order is the safety argument: the lane re-mints the token from disk
    /// immediately before its atomic rename, so by the time the assembled bytes
    /// land, disk is proven to still hold the file these facts describe — which is
    /// what licenses an assembly that never re-reads anything
    /// (`domain::editable::SubmitDocument::assemble`).
    ///
    /// No clean-filter pass and no index write, on purpose: the check-in line-ending
    /// conversion stays git's, at commit time (DESIGN.md 7 「统一走 git 的
    /// autocrlf 配置，不做二次转换」), and staging is a separate user action with
    /// its own row in the change list.
    ///
    /// Refusals answer rather than error — see [`EditRefuseDto`] — while an io or
    /// lock failure stays an `ApiError`, because that distinction is the difference
    /// between 「这个文件不能这样编辑」 and 「现在写不进去」.
    #[allow(clippy::too_many_arguments)]
    pub fn save_file_body(
        &mut self,
        path: &str,
        text: &str,
        terminator: EditTerminatorDto,
        final_newline: EditFinalNewlineDto,
        bom: bool,
        eol: EolProfileDto,
        token: Option<&str>,
    ) -> Result<WorktreeFileSaveDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let display = path.as_str().to_string();
        let document = crate::domain::editable::SubmitDocument {
            text,
            policy: terminator.into(),
            final_newline: final_newline.into(),
            bom,
            eol: eol.into(),
        };
        let bytes = match document.assemble() {
            Ok(bytes) => bytes,
            Err(error) => {
                return Ok(WorktreeFileSaveDto::Refuse {
                    path: display,
                    reason: edit_submit_refusal(error),
                });
            }
        };
        // The viewer's budget applied to the *assembled* bytes, before the lane is
        // reached: a user may legally keep typing until the panel can no longer
        // show the file, and the refusal has to name the budget that actually
        // bound. The lane's own ceiling (larger, and about process memory rather
        // than about this product's display) stays a lane concern — see
        // [`EditRefuseDto::from_error_code`] for why it is not translated here.
        if bytes.len() > crate::domain::diff::LARGE_FILE_BYTES {
            return Ok(WorktreeFileSaveDto::Refuse {
                path: display,
                reason: EditRefuseDto::too_large(bytes.len() as u64),
            });
        }
        if let Err(error) = self.write.save_worktree_file_body(&path, &bytes, token) {
            if let Some(reason) = EditRefuseDto::from_error_code(&error) {
                return Ok(WorktreeFileSaveDto::Refuse {
                    path: display,
                    reason,
                });
            }
            return Err(api_error(error));
        }
        // Refresh the cached snapshot: this write changes exactly what the change
        // list shows, and the router re-emits from the session's view afterwards.
        self.snapshot()?;
        // Answer with the facts of the bytes that were written, re-derived from
        // them rather than echoed from the request, so a normalization pass reseeds
        // the panel's controls from the engine's numbers. The bytes just written
        // are the bytes the lane replaced the file with, verbatim.
        let written = crate::domain::editable::EditableText::classify(&bytes);
        let written_bytes = bytes.len() as u64;
        match written {
            crate::domain::editable::EditableBody::Editable(text) => {
                Ok(WorktreeFileSaveDto::Saved {
                    line_count: edit_line_count(text.line_count),
                    final_newline: text.final_newline,
                    eol: EolProfileDto::from(text.eol),
                    written_bytes,
                    token: crate::adapters::git2::blob_token(&bytes).map_err(api_error)?,
                    path: display,
                })
            }
            // Unreachable: `assemble` cannot produce NULs (the text is UTF-8) and
            // the size gate ran above. A lone CR here would mean the assembled
            // bytes contradict the refusal `assemble` exists to raise, which is a
            // defect in this module, not a user situation — so it is reported as
            // the engine fault it is rather than dressed up as a refusal.
            other => Err(
                ApiError::new("edit.save.unexpected_body", "edit.save.unexpected_body")
                    .with_context(format!("{display}: {other:?}")),
            ),
        }
    }

    pub fn delete_untracked(&mut self, paths: &[String]) -> Result<Snapshot, ApiError> {
        let paths = self.parse_paths(paths)?;
        let changes = self.merged_changes()?;
        self.untracked_only(&changes, &paths)?;
        self.write.delete_untracked(&paths).map_err(api_error)?;
        self.snapshot()
    }

    /// Diff for one path (5.4), aimed at the baseline the pane's header names
    /// (gap ⑦, DESIGN.md 2.3 「右侧 `Current version` 决定对比基」). The viewer
    /// options travel per request from `settings.diff` (2.13.1): `strategy`
    /// decides what counts as a change, `context` how much unchanged text
    /// surrounds it. `None` means the caller has no viewer and falls back to the
    /// design defaults.
    ///
    /// The change-list guard applies to the two structural baselines only, and
    /// there it means what it always meant — "the row you clicked has drifted
    /// away since the render" — because HEAD and the index are the two locations
    /// those rows are computed from. Both use the same row test rather than
    /// [`Self::staged_diff`]'s stricter staged-row test: an unstaged-only file
    /// has an index equal to HEAD, so the index baseline is a valid (and empty
    /// on the staged side) answer, and refusing it would make the picker unable
    /// to explain why nothing is staged. For a chosen revision the guard cannot
    /// apply at all: the main reason to pick one is to ask what an *unchanged*
    /// file looked like at `v2.9.0`, and a file with no changes has no row.
    /// Refusing that read would make the picker dead for the files it is
    /// interesting on, and both sides are real objects either way, so there is
    /// no stale-render risk to guard — an untouched path renders as no changes.
    ///
    /// The baseline the answer was produced against is reported back
    /// ([`DiffBaseDto`]) rather than assumed from the request: the header states
    /// it, and a resolved id that moves between two refreshes (rebase, branch
    /// move) is the fact that makes an old line selection untrustworthy — the
    /// same reason [`Self::stage_lines`] refuses a stale selection.
    ///
    /// Line and hunk staging stay HEAD↔worktree / HEAD↔index reads
    /// ([`Self::stage_lines`], [`Self::unstage_lines`]): the selection a custom
    /// baseline displays was computed against a pair the index has no equivalent
    /// of, so writing it would corrupt content rather than merely fail to apply.
    /// A non-default baseline renders without staging affordances.
    pub fn diff(
        &self,
        path: &str,
        baseline: &crate::api::DiffBaselineDto,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<FileDiffDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        if !matches!(baseline, crate::api::DiffBaselineDto::Revspec { .. }) {
            let changes = self.merged_changes()?;
            if !changes.iter().any(|change| change.path == path) {
                return Err(ApiError::new("diff.not_changed", "diff.not_changed")
                    .with_context(path.as_str()));
            }
        }
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        let (pair, base) = self.baseline_pair(&path, baseline)?;
        // Minted before the pair moves into the renderer, from the same bytes the
        // hunks are about to be computed from — that coincidence *is* the guarantee the
        // revert lane relies on: the token describes the file the hunk list describes.
        // All three baselines put the worktree file in the pair's current side
        // (`HeadToWorktree`, `IndexToWorktree`, and `diff_content(.., None)`), so one
        // mint covers every arm; [`Self::staged_diff`] is deliberately not given one.
        let token = side_token(&pair)?;
        let dto = self
            .cached_diff(&pair, strategy, context, diff_service::compute_pair_dto)
            .map(|dto| dto.with_base(base))?;
        Ok(match token {
            Some(token) => dto.with_worktree_token(token),
            None => dto,
        })
    }

    /// Reads one content pair through the shared diff cache, or straight through
    /// when this session has no cache attached.
    ///
    /// The single funnel every diff *read* lane must use, for the reason
    /// [`crate::app::side::DiffCache::read`] gives: a lane that renders directly is
    /// correct but outside the budget, and a lane that looks up without storing never
    /// hits twice — neither drift is visible in review. Write-lane renders
    /// (`stage_lines`, `unstage_lines`, hunk revert) deliberately do **not** come
    /// through here: they compute a patch to apply, and routing them through the
    /// cache would make "the line numbers I am about to write with" depend on what a
    /// previous read happened to store.
    ///
    /// `owner` is the repository id, which is what [`Self::suspend`] and
    /// [`RepoRouter::close`] release by — an entry nobody can name is an entry that
    /// leaves only through the byte budget.
    fn cached_diff(
        &self,
        pair: &crate::ports::FileContentPair,
        strategy: WhitespaceStrategy,
        context: Option<u8>,
        compute: impl FnOnce(
            &crate::ports::FileContentPair,
            WhitespaceStrategy,
            usize,
        ) -> Result<FileDiffDto, ApiError>,
    ) -> Result<FileDiffDto, ApiError> {
        let context = context_lines(context);
        let Some(cache) = &self.diff_cache else {
            return compute(pair, strategy, context);
        };
        let key = crate::app::side::key_for(pair, strategy, context);
        // The closure borrows the pair rather than cloning it. This is the whole
        // reason the funnel takes a function instead of a pair: cloning the pair
        // would copy up to 2 MiB per side on exactly the requests the cache fails to
        // help (the first render of a large file), turning a cache miss into work the
        // uncached path never did.
        cache.read(key, self.id.as_str(), move || {
            compute(pair, strategy, context)
        })
    }

    /// The two content sides one baseline asks for, plus the answer half of the
    /// same fact. Split out of [`Self::diff`] because the 3-way view and any
    /// future whole-file export need the pair for a chosen revision without
    /// wanting the change-list guard or the DTO projection.
    fn baseline_pair(
        &self,
        path: &RepoPath,
        baseline: &crate::api::DiffBaselineDto,
    ) -> Result<(crate::ports::FileContentPair, DiffBaseDto), ApiError> {
        match baseline {
            // The worktree file against HEAD — the pair the change list's rows are
            // computed from, so the picker's default and the row's own number
            // cannot disagree (the D40 class of claim-vs-content bug).
            crate::api::DiffBaselineDto::Head => {
                let pair = self.read_with_fallback(|read| {
                    read.diff_scope(path, crate::ports::DiffScope::HeadToWorktree)
                })?;
                // Unborn HEAD is a state, not a failure: there is no baseline
                // commit to name, and the pair already answers "no left side".
                let resolved_oid = self.head()?.map(|head| head.id.to_hex());
                Ok((
                    pair,
                    DiffBaseDto {
                        baseline: crate::api::DiffBaselineDto::Head,
                        resolved_oid,
                    },
                ))
            }
            // The worktree file against the index: "what would staging more
            // change?" — the index side of the split, and the reason
            // `DiffScope::IndexToWorktree` was reserved before it had a caller.
            crate::api::DiffBaselineDto::Index => {
                let pair = self.read_with_fallback(|read| {
                    read.diff_scope(path, crate::ports::DiffScope::IndexToWorktree)
                })?;
                // The index is not a commit and has no id: `None` here is the
                // honest answer, and the UI must not fabricate one.
                Ok((
                    pair,
                    DiffBaseDto {
                        baseline: crate::api::DiffBaselineDto::Index,
                        resolved_oid: None,
                    },
                ))
            }
            crate::api::DiffBaselineDto::Revspec { spec } => {
                let resolved = self.resolve_baseline(spec)?;
                // `to = None` is the worktree side, which is what the right column
                // of the header promises ("Current version"). The left column is
                // the resolved revision — the one read that needs no new port
                // primitive because `diff_content` is already "two revisions of one
                // path", size-gated on both sides of both lanes.
                let pair =
                    self.read_with_fallback(|read| read.diff_content(path, Some(resolved), None))?;
                Ok((
                    pair,
                    DiffBaseDto {
                        baseline: baseline.clone(),
                        resolved_oid: Some(resolved.to_hex()),
                    },
                ))
            }
        }
    }

    /// Staged-scope diff for one path: HEAD vs index (TASK-line-unstage §3, the
    /// read behind `kind: 'staged'` tabs and the entry point for line-level
    /// unstage). Guarded by the *staged* half of the change rows only — a file
    /// whose staged row is absent has nothing to show here, and answering with
    /// an empty diff would tell the user the index is clean when the row simply
    /// drifted away (the same stale-render race `stage.stale_selection` refuses
    /// to write through).
    ///
    /// Both blobs missing answers the Absent notice from `compute_pair_dto`
    /// rather than an error code: gitlinks and unmerged paths read no stage-0
    /// bytes at all (probe `.tmp/lu-probe/probe.log` §Q4/§Q6), and the write
    /// path rejects those shapes with their own codes when a selection arrives.
    pub fn staged_diff(
        &self,
        path: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<FileDiffDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let changes = self.merged_changes()?;
        let staged = changes
            .iter()
            .find(|change| change.path == path && change.stage == Stage::Staged);
        let staged = staged.ok_or_else(|| {
            ApiError::new("diff.not_changed", "diff.not_changed").with_context(path.as_str())
        })?;
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        // A staged rename is the one case this read can name, and the row that
        // proves it is the same row the guard above just matched on — no second
        // change-list read, no new engine fact.
        let rename_from = match (staged.kind, staged.old_path.as_ref()) {
            (ChangeKind::Renamed, Some(old)) => Some(old),
            _ => None,
        };
        // For a rename the left column is HEAD's copy of the SOURCE. Reading the
        // destination at HEAD answers Absent — the path did not exist there — so
        // the pane would show every line as added under a header that says
        // 「由 … 改名而来」: right bytes, wrong story, and the exact
        // one-word-status-over-right-content failure D106 ⑤ names. With the source
        // as the base a pure rename renders an empty diff plus the rename notice
        // (git's own answer under `-M`: the bytes did not change) and a
        // rename-with-edit shows only the lines that changed.
        //
        // `diff_scope` cannot express this: its three variants are all "one path,
        // two sides" (see [`crate::ports::DiffScope`]), and a rename is "two paths,
        // one side each". So each side is read on its own — both through the
        // size-capped readers, which is why [`GitRead::staged_bytes`] exists rather
        // than reaching the index half through `IndexToWorktree` (that would also
        // read the worktree file the user just renamed, for nothing).
        let pair = match rename_from {
            None => self.read_with_fallback(|read| {
                read.diff_scope(&path, crate::ports::DiffScope::HeadToIndex)
            })?,
            Some(old) => {
                let head = self.head()?.ok_or_else(|| {
                    ApiError::new("diff.not_changed", "diff.not_changed")
                        .with_context(path.as_str())
                })?;
                let base = self.read.read_blob_at(old, head.id).map_err(api_error)?;
                let index = self.read.staged_bytes(&path).map_err(api_error)?;
                crate::ports::FileContentPair {
                    base,
                    worktree: index,
                }
            }
        };
        let dto = self.cached_diff(&pair, strategy, context, diff_service::compute_pair_dto)?;
        Ok(match rename_from {
            Some(old) => dto.with_rename_from(old),
            None => dto,
        })
    }

    /// Resolve a baseline typed or picked by the user into a commit.
    ///
    /// Two refusals, one code. "No such revision" is the obvious one. The second
    /// is a spec that resolves to a *non-commit* object — `HEAD:src/main.rs` names
    /// a blob and `HEAD^{tree}` a tree, both measured on git 2.56.0.windows.2
    /// (`.tmp/g7probe` rc table: plain `rev-parse` answers them, `^{commit}`
    /// refuses them). They must not reach the pair read, where the blob oid would
    /// be interpolated as `<oid>:<path>` and fail as a nonsense revision two
    /// layers deeper.
    ///
    /// The check is `commit_meta`, which both read lanes implement as "is this a
    /// commit": gix fails `find_commit`, and the CLI lane's `show -s --format`
    /// record for a blob or a tree has far fewer than the ten fields a commit
    /// record carries (`parse_meta` returns `None`). Measured, so the two lanes
    /// cannot answer the same spec differently — the divergence
    /// [`Self::read_with_fallback`] could never detect at the hop.
    fn resolve_baseline(&self, spec: &str) -> Result<Oid, ApiError> {
        let unknown = || {
            ApiError::new("compare.unknown_revision", "compare.unknown_revision").with_context(spec)
        };
        let oid = self
            .read_with_fallback(|read| read.rev_parse(spec))?
            .ok_or_else(unknown)?;
        if self
            .read_with_fallback(|read| read.commit_meta(oid))?
            .is_none()
        {
            return Err(unknown());
        }
        Ok(oid)
    }

    /// Commit-vs-first-parent diff for the Log details pane (2.4.3 / M3).
    pub fn commit_diff(
        &self,
        id: &str,
        path: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<FileDiffDto, ApiError> {
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        // Rename provenance is read FIRST, because it decides which path the left
        // column is even taken from. The source comes from `commit_detail` rather
        // than from a rename test on these two blobs, for the reason that decides
        // the whole field: the Log details pane already lists this commit's rows
        // from that read, so the header and the list answer 「是不是改名」 from one
        // answer. A second detector here — "both sides exist and the paths differ,
        // call it a rename" — would be a weaker copy that disagrees with the list
        // beside it whenever git's similarity score declines to pair the two (D52③'s
        // honesty rule, D60's inference rule).
        //
        // Cost: one extra `diff-tree --name-status` spawn per commit-file read, on
        // a lane where the user clicked a row and the diff itself already costs a
        // pair of blob reads. Not paid on the log walk, which uses `commit_meta`.
        let provenance = match self.read.commit_detail(oid) {
            Ok(detail) => detail
                .changed_files
                .iter()
                .find(|file| file.path == path && file.kind == ChangeKind::Renamed)
                .and_then(|file| file.old_path.clone()),
            // A lane that cannot answer "which files did this commit touch" cannot
            // answer "was this one a rename", and that is not the diff reader's
            // problem: the pane renders the hunks and simply states no provenance.
            // Failing the whole read would trade a missing label for a dead pane.
            Err(_) => None,
        };
        // For a rename the left column is the SOURCE at the parent, not the
        // destination (which never existed there). Reading `parent@destination`
        // would answer Absent and render the pane as "every line added" beside a
        // header that says 「由 … 改名而来」 — right hunks, wrong story, and the
        // exact one-word-status-over-right-content failure D106 ⑤ names. With the
        // source as the base, a pure rename shows an empty diff plus the rename
        // notice (git's own answer: the bytes did not change) and a rename-with-edit
        // shows only the lines that actually changed.
        let base_path = provenance.as_ref().unwrap_or(&path);
        let meta = self
            .read
            .commit_meta(oid)
            .map_err(api_error)?
            .ok_or_else(|| {
                ApiError::new("log.commit_not_found", "log.commit_not_found").with_context(id)
            })?;
        // The pair takes `BlobBytes` directly now: an over-limit side renders
        // as the `Oversized` notice from the waterfall, which is a better
        // answer here than `take_blob`'s error — the pane can say "this side
        // is N bytes" instead of failing the whole diff.
        let base = match meta.parents.first() {
            Some(parent) => self
                .read
                .read_blob_at(base_path, *parent)
                .map_err(api_error)?,
            None => BlobBytes::Absent,
        };
        let target = self.read.read_blob_at(&path, oid).map_err(api_error)?;
        let pair = crate::ports::FileContentPair {
            base,
            worktree: target,
        };
        let dto = self.cached_diff(&pair, strategy, context, diff_service::compute_pair_dto)?;
        Ok(match provenance.as_ref() {
            Some(old) => dto.with_rename_from(old),
            None => dto,
        })
    }

    /// Raw bytes of one side of an image pair (imagediff plan S1).
    ///
    /// This is a separate entry point rather than a field on `FileDiffDto`
    /// because of the transport: the diff travels as JSON through the generic
    /// command dispatch, and base64-ing a megabyte of PNG into JSON costs ~33 %
    /// of the payload plus a parse pass, on the exact files the memory budget is
    /// tightest on. So the bytes ride the one channel that can carry them raw
    /// (`src-tauri`'s `tauri::ipc::Response`), and *that* channel cannot reach
    /// `RepoCommand` — see the note in `.tmp/imagediff-decision.md` §实施切片.
    ///
    /// Which bytes, in priority order:
    /// - `rev` present → that revision's blob, whatever the side says. The
    ///   viewer resolves the scope itself (`lib/imageDiff.ts` `imageByteScope`)
    ///   so the commit and stash tabs pin exactly the revisions whose metadata
    ///   produced the `Image` status. No `stash@{N}` selector is ever resolved
    ///   here: the stash tab sends the entry's oid, so `rev_parse`'s `<oid>^`
    ///   cannot drift onto the HEAD reflog (the measured failure mode behind
    ///   `stash::qualified_selector`).
    /// - `Base` with no rev → HEAD, the same default the worktree diff's left
    ///   pane uses.
    /// - `Worktree` with no rev → the file on disk. The index is deliberately
    ///   unreachable from here: nothing resolves to it, which is why
    ///   `imageByteScope` answers `null` for the staged tab instead of letting
    ///   one scope's bytes render under another's title.
    ///
    /// The gate runs on the bytes actually handed over, not on the status that
    /// promised them. A file can change between the diff read and the click, and
    /// then `Image` (which only means "previewable when I looked") is stale —
    /// re-checking is one header parse and turns that race into the card that
    /// explains it, instead of a truncated image or a webview decode failure.
    pub fn image_bytes(
        &self,
        path: &str,
        side: crate::api::ImageSideDto,
        rev: Option<&str>,
    ) -> Result<Vec<u8>, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let bytes = self.read_image_side(&path, side, rev)?;
        diff_service::image_gate(&bytes, &path)?;
        Ok(bytes)
    }

    /// Read one side's bytes, before any image judgement. Every refusal here is
    /// about *availability* (no such revision, no such side, unreadable file);
    /// size and format belong to [`image_gate`], which is the only place that
    /// knows what a preview costs.
    fn read_image_side(
        &self,
        path: &RepoPath,
        side: crate::api::ImageSideDto,
        rev: Option<&str>,
    ) -> Result<Vec<u8>, ApiError> {
        if let Some(rev) = rev {
            let oid = self.resolve_image_rev(rev)?;
            return self.image_blob(path, oid);
        }
        match side {
            crate::api::ImageSideDto::Base => {
                let oid = self.head_oid()?;
                self.image_blob(path, oid)
            }
            crate::api::ImageSideDto::Worktree => {
                // The batched port call with one path, rather than a second
                // "read a single file" port method: the limit, the symlink
                // posture and the `unreadable` reporting already exist here and
                // are unit-tested, and a new method would fork that contract.
                let answer = self
                    .read_with_fallback(|read| read.worktree_bytes(std::slice::from_ref(path)))?;
                if let Some((_, reason)) = answer.unreadable.first() {
                    return Err(match reason {
                        WorktreeUnreadable::TooLarge => {
                            ApiError::new("image.file_too_large", "image.file_too_large")
                                .with_context(path.as_str())
                        }
                        WorktreeUnreadable::Io => {
                            ApiError::new("image.file_unreadable", "image.file_unreadable")
                                .with_context(path.as_str())
                        }
                    });
                }
                answer
                    .entries
                    .into_iter()
                    .next()
                    .and_then(|(_, bytes)| bytes)
                    .ok_or_else(|| {
                        ApiError::new("image.missing_side", "image.missing_side")
                            .with_context(path.as_str())
                    })
            }
        }
    }

    /// Revspec → commit id for a byte fetch. Unresolvable is a refusal with its
    /// own code, never an empty success: the viewer's card then names the
    /// revision that went away (a rebase or a reset between click and fetch)
    /// rather than showing a blank pane.
    fn resolve_image_rev(&self, rev: &str) -> Result<Oid, ApiError> {
        self.read_with_fallback(|read| read.rev_parse(rev))?
            .ok_or_else(|| {
                ApiError::new("compare.unknown_revision", "compare.unknown_revision")
                    .with_context(rev)
            })
    }

    /// Blob content at one commit, with absence as a refusal.
    ///
    /// Deliberately *not* [`take_blob`]: that helper folds `Absent` into
    /// `Ok(None)` because its callers render a diff, where "neither side has it"
    /// is the Absent notice's job. Here there is no pair to reason about — one
    /// side answered "no content", and handing the viewer zero bytes would draw
    /// an empty image frame for a file that does not exist at that revision.
    fn image_blob(&self, path: &RepoPath, commit: Oid) -> Result<Vec<u8>, ApiError> {
        match self.read_with_fallback(|read| read.read_blob_at(path, commit))? {
            BlobBytes::Bytes(bytes) => Ok(bytes),
            BlobBytes::Absent => Err(ApiError::new("image.missing_side", "image.missing_side")
                .with_context(path.as_str())),
            BlobBytes::TooLarge { size } => Err(ApiError::new(E_BLOB_TOO_LARGE, "blob.too_large")
                .with_context(format!("{}: {size} bytes", path.as_str()))),
        }
    }

    fn ref_badges(&self, head_branch: Option<&str>) -> HashMap<Oid, Vec<RefBadge>> {
        let mut badges: HashMap<Oid, Vec<RefBadge>> = HashMap::new();
        if let Ok(refs) = self.read.refs() {
            for reference in refs {
                let (name, kind) = match reference.category {
                    crate::ports::RefCategory::LocalBranch => (
                        reference
                            .name
                            .strip_prefix("refs/heads/")
                            .unwrap_or(&reference.name)
                            .to_string(),
                        RefKind::LocalBranch,
                    ),
                    crate::ports::RefCategory::RemoteBranch => (
                        reference
                            .name
                            .strip_prefix("refs/remotes/")
                            .unwrap_or(&reference.name)
                            .to_string(),
                        RefKind::RemoteBranch,
                    ),
                    crate::ports::RefCategory::Tag => (
                        reference
                            .name
                            .strip_prefix("refs/tags/")
                            .unwrap_or(&reference.name)
                            .to_string(),
                        RefKind::Tag,
                    ),
                    crate::ports::RefCategory::Other => continue,
                };
                if name == "HEAD" {
                    continue;
                }
                // The checked-out branch is a distinct display class: the Log
                // window marks that chip so "which line am I on" is answerable
                // without reading the name.
                let kind = match kind {
                    RefKind::LocalBranch if head_branch == Some(name.as_str()) => {
                        RefKind::CurrentBranch
                    }
                    other => other,
                };
                badges
                    .entry(reference.target)
                    .or_default()
                    .push(RefBadge { name, kind });
            }
        }
        for names in badges.values_mut() {
            sort_ref_badges(names);
            names.dedup_by(|left, right| left.name == right.name && left.kind == right.kind);
        }
        badges
    }

    /// One page of the Log window's walk.
    ///
    /// `roots` are the commits the walk starts *from* — the tips the user selected
    /// in `Branch ⌄`, or empty for HEAD. They are reachability, not a filter: every
    /// commit reachable from any root is a candidate row, and the filter narrows
    /// candidates without changing which commits are reachable (DESIGN.md D94 ② is
    /// why the branch axis lives here and not in [`LogFilterDto`]). One call walks
    /// all of them as ONE walk, so a multi-branch log pages with one cursor and one
    /// dedup ledger rather than one per branch.
    pub fn log(
        &mut self,
        frontier: &[LogFrontierDto],
        roots: &[String],
        limit: u32,
        filter: &LogFilterDto,
    ) -> Result<LogPageDto, ApiError> {
        let head = self.head()?;
        // An empty `roots` is HEAD, resolved once here rather than in the walker:
        // the UI's "no branch selected" state, a `git log` with no revs and this
        // engine's default all mean the same walk, and keying the ledger on the
        // *resolved* oid is what keeps page 2 (which also sends no roots) in the
        // same ledger as page 1.
        let mut root_oids: Vec<Oid> = Vec::with_capacity(roots.len() + 1);
        for value in roots {
            root_oids.push(Oid::from_hex(value).map_err(|_| ApiError::invalid_oid(value))?);
        }
        if root_oids.is_empty() {
            root_oids.extend(head.as_ref().map(|info| info.id));
        }
        if frontier.is_empty() && root_oids.is_empty() {
            return Err(ApiError::new("log.no_start", "log.no_start"));
        }
        let mut frontier_entries = Vec::with_capacity(frontier.len());
        for entry in frontier {
            let id = Oid::from_hex(&entry.id).map_err(|_| ApiError::invalid_oid(&entry.id))?;
            frontier_entries.push(LogFrontierEntry {
                time: entry.time,
                id,
            });
        }
        let limit = limit.clamp(1, crate::app::MAX_LOG_PAGE) as usize;
        let filter: LogFilter = filter.into();
        // One ledger per walk, keyed before the walk runs so the key cannot depend
        // on anything the walk decides. `LogWalkIdentity` sorts and dedups the tips,
        // which is what makes the selection's *order* irrelevant: picking main then
        // dev and picking dev then main are the same walk, and a second page must not
        // miss its ledger because the UI enumerated its branches differently.
        //
        // The ledger is taken out of the map *before* `walk` is built. `walk` borrows
        // `self.read`/`self.fallback` for its whole life, so every `&mut self` here —
        // the eviction and the `remove` — has to happen first; holding `ledger` as a
        // plain local afterwards leaves only immutable borrows of `self` alive across
        // the walk. Getting this order wrong is a borrow-check error, not a silent bug.
        let identity = logwalk::LogWalkIdentity::new(&root_oids, &filter);
        self.retain_log_walks();
        let mut ledger = self
            .log_walks
            .remove(&identity)
            .unwrap_or_else(|| logwalk::LogWalkLedger::new(identity.clone()));
        let badges = self.ref_badges(head.as_ref().and_then(|info| info.branch.as_deref()));
        let mut walk = ReadWalk {
            read: self.read.as_ref(),
            fallback: self.fallback.as_deref(),
            badges,
        };
        let page = logwalk::walk_page_with_ledger(
            &mut walk,
            &frontier_entries,
            &root_oids,
            &filter,
            limit,
            &mut ledger,
        )
        .map_err(|error| match error {
            logwalk::LogWalkError::InvalidRegex(detail) => {
                ApiError::new("log.invalid_regex", "log.invalid_regex").with_context(detail)
            }
            logwalk::LogWalkError::InvalidPath => {
                ApiError::new("log.invalid_path", "log.invalid_path")
            }
            logwalk::LogWalkError::NoStart => ApiError::new("log.no_start", "log.no_start"),
        })?;
        // Re-insert by *size*, not unconditionally. An empty frontier resets the
        // ledger (that page is the start of a run, not a continuation), so the
        // transient states — an aborted page 1, a first page of a walk the user
        // immediately switches away from — would otherwise accumulate one
        // allocated map each per filter ever typed, all of them at the memory cost
        // [`MAX_TRACKED_LOG_ROWS`] budgets as live walks. `is_empty` is false from
        // the first recorded row onward, which is precisely when the ledger has
        // something worth keeping.
        if !ledger.is_empty() {
            self.log_walks.insert(identity, ledger);
        }
        let current_branch = head.as_ref().and_then(|info| info.branch.as_deref());
        Ok(LogPageDto {
            commits: page
                .commits
                .iter()
                .map(|commit| CommitDto::from_meta(&commit.meta, &commit.refs, current_branch))
                .collect(),
            frontier: page.frontier.iter().map(Into::into).collect(),
            has_more: page.has_more,
            path_filter: page.path_filter.into(),
            scan_truncated: page.scan_truncated,
        })
    }

    /// Drops the oldest-walked ledgers until the session is back inside its budget.
    ///
    /// Called before a new ledger may be created, so the cap covers the map this
    /// call is about to grow. Ranking by [`logwalk::LogWalkLedger::len`] — rows
    /// remembered, which is rows *scanned* — is what makes this LRU by walk age
    /// without a clock: a walk advances monotonically within one filter, so the
    /// smallest ledger is the least-progressed one, which is the walk the user
    /// is least likely to return to. The one exception (a long walk that then
    /// restarts on a filter with few matches) resets to a small ledger and gets
    /// evicted; that costs a `may_repeat` on a walk the user has demonstrably
    /// just abandoned.
    ///
    /// Eviction is degradation, never loss: the walker treats a missing ledger as
    /// inert and flags resumed pages, and the Log list already merges by commit id.
    fn retain_log_walks(&mut self) {
        let budget = crate::app::MAX_TRACKED_LOG_ROWS / logwalk::MAX_LEDGER_ENTRIES;
        let budget = if budget == 0 { 1 } else { budget };
        while self.log_walks.len() >= budget {
            // Collect-then-remove: `min_by` borrows the map, so the eviction key
            // cannot be taken out of the same borrow that ranks it.
            let oldest = self
                .log_walks
                .iter()
                .min_by_key(|(_, ledger)| ledger.len())
                .map(|(identity, _)| identity.clone());
            match oldest {
                Some(identity) => {
                    self.log_walks.remove(&identity);
                }
                None => break,
            }
        }
    }

    pub fn commit_detail(&self, id: &str) -> Result<CommitDetailDto, ApiError> {
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        let detail = self.read.commit_detail(oid).map_err(api_error)?;
        let head_branch = self
            .head()
            .ok()
            .and_then(|info| info.and_then(|info| info.branch));
        let badges = self.ref_badges(head_branch.as_deref());
        // A detached or not-yet-paged commit still gets its full ref list: the
        // details pane is the only surface that promises "every ref here" (5.5).
        Ok(CommitDetailDto::new(
            detail,
            badges.get(&oid).map(Vec::as_slice).unwrap_or_default(),
        ))
    }

    pub fn branch_tree(&self) -> Result<BranchTreeDto, ApiError> {
        branchtree::build(self.read.as_ref())
    }

    /// Branch/commit compare (2.14.2). Three-dot uses the merge base; two-dot
    /// diffs the left tip directly. Files are computed on every page because the
    /// list is cheap and the dialog renders it before scrolling commits.
    pub fn compare(
        &self,
        left: &str,
        right: &str,
        mode: CompareModeDto,
        limit: u32,
        cursor: Option<u32>,
    ) -> Result<CompareDto, ApiError> {
        let left_oid = self
            .read_with_fallback(|read| read.rev_parse(left))?
            .ok_or_else(|| {
                ApiError::new("compare.unknown_revision", "compare.unknown_revision")
                    .with_context(left)
            })?;
        let right_oid = self
            .read_with_fallback(|read| read.rev_parse(right))?
            .ok_or_else(|| {
                ApiError::new("compare.unknown_revision", "compare.unknown_revision")
                    .with_context(right)
            })?;
        let base = if mode.is_three_dots() {
            self.read_with_fallback(|read| read.merge_base(left_oid, right_oid))?
                .ok_or_else(|| ApiError::new("compare.unrelated", "compare.unrelated"))?
        } else {
            left_oid
        };
        let limit = limit.clamp(1, crate::app::MAX_LOG_PAGE) as usize;
        let skip = cursor.unwrap_or(0) as usize;
        let page = bounded::Page::from_overfetch(
            self.read_with_fallback(|read| {
                read.range_commits(base, right_oid, skip, bounded::overfetch(limit))
            })?,
            limit,
        );
        let commits = page.items;
        let has_more = page.has_more;
        let files = self.read_with_fallback(|read| read.changed_files_between(base, right_oid))?;
        let head = self.head()?;
        let current_branch = head.as_ref().and_then(|info| info.branch.as_deref());
        Ok(CompareDto {
            left: left_oid.to_hex(),
            right: right_oid.to_hex(),
            base: base.to_hex(),
            mode,
            commits: commits
                .iter()
                .map(|meta| CommitDto::from_meta(meta, &[], current_branch))
                .collect(),
            files: files
                .into_iter()
                .map(|file| ComparedFileDto {
                    path: file.path.as_str().to_string(),
                    kind: file.kind.into(),
                })
                .collect(),
            has_more,
            next: (skip + commits.len().min(limit)) as i64,
        })
    }

    /// One commit compared against the **local checkout** (DESIGN.md 2.14.2
    /// 「Compare with Local」).
    ///
    /// There is no mode argument because there is nothing to choose: with one
    /// commit and one state there is no merge base, so the three-dot/two-dot
    /// question of [`Self::compare`] does not arise — the relation *is* the
    /// two-dot one. Resolve-then-diff is load-bearing order: a commit object the
    /// repository does not hold yet (e.g. a sha copied from another clone before
    /// fetching) fails `rev_parse` and answers `compare.unknown_revision`,
    /// whereas diffing first would surface git's raw 128 `bad object` (measured
    /// against git 2.56 on an unborn HEAD).
    ///
    /// A bare repository needs no special case here: every session is built with
    /// the write lane, and `Git2Repo::open` refuses bare repositories, so the
    /// command is unreachable for one rather than answering it.
    pub fn compare_local(&self, rev: &str) -> Result<CompareLocalDto, ApiError> {
        let commit = self
            .read_with_fallback(|read| read.rev_parse(rev))?
            .ok_or_else(|| {
                ApiError::new("compare.unknown_revision", "compare.unknown_revision")
                    .with_context(rev)
            })?;
        let meta = self.read_with_fallback(|read| read.commit_meta(commit))?;
        let head = self.head()?;
        // Two lanes by deliberate division, not by accident:
        //
        // * Content differences come from the diff read, which reports the
        //   staged *and* unstaged half as one row per path and ignores untracked
        //   content entirely.
        // * [`ChangeKind::Untracked`] and [`ChangeKind::Conflict`] come from the
        //   *primary* status read — the same call the Commit panel renders — so
        //   the untracked rows here cannot disagree with the unversioned list the
        //   user is looking at two panes away. Re-reading status through the
        //   fallback would let a gix/CLI difference in ignore handling change
        //   which files the two surfaces show.
        let mut files: BTreeMap<&str, ChangeKind> = BTreeMap::new();
        let diff_files = self.read_with_fallback(|read| read.changed_files_vs_worktree(commit))?;
        for file in &diff_files {
            files.insert(file.path.as_str(), file.kind);
        }
        let changes = self.read.status().map_err(api_error)?;
        for change in &changes {
            // Precedence, newest write wins: untracked and conflict outrank
            // whatever the diff lane said about the path.
            //
            // Untracked: measured on git 2.56, `git rm --cached f` reports the
            // path to the diff lane as `D` while the bytes are still on disk — a
            // row saying 「已删除」 would contradict the file the user can see, and
            // opening it shows two identical sides. "Not under version control"
            // is the fact the row should carry.
            //
            // Conflict: a mid-merge `UU` path is reported by the diff lane as an
            // ordinary `M` (measured: the conflict is invisible in
            // `--name-status`), while the change list badges it `!`. The
            // unresolved-merge fact is the one that changes what the user does
            // next, and it is the answer the other surface already gives.
            if matches!(change.kind, ChangeKind::Untracked | ChangeKind::Conflict) {
                files.insert(change.path.as_str(), change.kind);
            }
        }
        // A `BTreeMap` iterates in key order, so the rows arrive path-sorted
        // without a second pass.
        let files: Vec<ComparedFileDto> = files
            .into_iter()
            .map(|(path, kind)| ComparedFileDto {
                path: path.to_string(),
                kind: kind.into(),
            })
            .collect();
        Ok(CompareLocalDto {
            commit: commit.to_hex(),
            commit_subject: meta.map(|meta| meta.summary).unwrap_or_default(),
            // An unborn HEAD is neither attached nor detached: `git symbolic-ref`
            // still names a branch, `git rev-parse HEAD` has nothing to resolve
            // (measured rc 1), so `head()` is `None`. Naming that "detached" would
            // push the header to 「工作区」 when the real reason there is no branch
            // name to show is that the branch has no commits yet.
            detached: head.as_ref().is_some_and(|info| info.detached),
            branch: head
                .as_ref()
                .filter(|info| !info.detached)
                .and_then(|info| info.branch.clone()),
            unborn_head: head.is_none(),
            files,
        })
    }

    pub fn recent_messages(&self, limit: u32) -> Result<RecentMessagesDto, ApiError> {
        let limit = limit.clamp(1, crate::app::RECENT_MESSAGES_LIMIT) as usize;
        let messages = self.read.recent_messages(limit).map_err(api_error)?;
        Ok(RecentMessagesDto { messages })
    }

    pub fn checkout_branch(&mut self, name: &str) -> Result<Snapshot, ApiError> {
        self.write.checkout_branch(name).map_err(api_error)?;
        self.snapshot()
    }

    pub fn checkout_revision(&mut self, id: &str) -> Result<Snapshot, ApiError> {
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        self.write.checkout(oid).map_err(api_error)?;
        self.snapshot()
    }

    /// Pre-checked branch switch (DESIGN.md 2.10.4). The refusal is a value and
    /// not an error: a dirty worktree is the everyday case, and the shell needs the
    /// list of at-risk paths to offer the two recoveries the design names. Pre-check
    /// and switch share this session lock, so the list cannot go stale before the
    /// command is sent - a plain command is never issued after a failed pre-check.
    ///
    /// Undo note: the recorded undo action restores the previous HEAD and then
    /// checks out the old branch through the write lane, so undoing a switch that
    /// the worktree would again block fails with git's own conflict error and the
    /// oplog entry stays. Surfacing that error is deliberate - silently resetting
    /// the worktree on the way back would destroy the very work the pre-check
    /// exists to protect.
    pub fn checkout_branch_smart(&mut self, name: &str) -> Result<CheckoutOutcomeDto, ApiError> {
        match self.checkout_plan(name) {
            Ok(plan) if plan.is_blocked() => Ok(CheckoutOutcomeDto::Blocked {
                plan: CheckoutBlockedDto::from(plan),
            }),
            Ok(_) => self.switch_branch(name),
            Err(error) if error.code == crate::ports::E_NOT_IMPLEMENTED => {
                // No lane can compute the diff (no system git, or an engine without
                // rev-parse). Falling back to the bare switch keeps the behaviour of
                // an application without this pre-check - git still refuses and the
                // shell still shows its error - instead of bricking checkout.
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "checkout pre-check unavailable, switching without it"
                );
                self.switch_branch(name)
            }
            Err(error) => Err(error),
        }
    }

    /// Smart Checkout (DESIGN.md 2.10.4 "Stash and Switch"): park the tracked work
    /// that blocks the switch, switch, then bring it back on the target branch.
    ///
    /// Three measured boundaries shape this flow. Untracked collisions are refused
    /// rather than parked, and so is a removal the index already recorded (see the two
    /// guards below). A restore that lands in conflict is
    /// reported as a successful switch carrying the conflicted paths, not as an error:
    /// HEAD is already on the target branch so the shell has to move with it, 2.10.3
    /// asks for a conflict state rather than a discard ("恢复时冲突则进入冲突态，不丢弃"),
    /// and the write lane keeps the entry whenever the index ends up conflicted, so the
    /// parked work stays recoverable.
    pub fn checkout_branch_stashing(&mut self, name: &str) -> Result<CheckoutOutcomeDto, ApiError> {
        let plan = self.checkout_plan(name)?;
        // Nothing at risk: no entry is created, so no unrelated stash entry can
        // ever be popped by this flow.
        if !plan.is_blocked() {
            return self.switch_branch(name);
        }
        // An untracked collision is never parked. 2.10.4 gives it an error row of its
        // own whose actions are rename / delete / cancel (line 452) rather than stash
        // and restore, and the measurement says why: parking the tracked half leaves
        // the file in the way so the switch is refused anyway (git refuses even when
        // the untracked file is byte-identical to the version the target tracks), while
        // parking it too makes the two lanes disagree - libgit2 restores the stashed
        // copy over the target version and marker-merges them into a plain modification
        // with no index stages, which the status cannot report as a conflict, and then
        // drops the entry. Refusing with the plan the user is already looking at leaves
        // every file exactly where it is, and the non-destructive exit for this row is
        // 「改名」.
        //
        // The question goes to `by_reason`, not to `blocked.iter().any(...)`: the
        // display window is sorted across the mixed reasons and cut at
        // `MAX_BLOCKED_PATHS`, so a hundred locally modified paths under `a/` push an
        // untracked `z.txt` out of it, and a scan of the window would call this plan
        // parkable. That is precisely the state this guard exists to refuse, so reading
        // the guard off a reading limit would make the data loss conditional on how many
        // files the user happens to have touched. See `domain::checkout::BlockCounts`.
        if plan.by_reason.has(BlockReason::Untracked) {
            return Ok(CheckoutOutcomeDto::Blocked {
                plan: CheckoutBlockedDto::from(plan),
            });
        }
        // A removal the index already recorded is never parked either, for the same kind
        // of reason: the park is measured to destroy the very thing it claims to keep.
        // Popping such an entry answers `Already up to date` and silently drops the staged
        // removal (`.tmp/checkoutprobe-1213/matrix32.log` FF1); when the target also
        // touched the name, the pop instead leaves an unmerged `UD` row (same log, FF2).
        // And the park is not even reliable on the way in — the stash lane drops a staged
        // mode change (`matrix33.log` II2) and `git stash push` on a staged gitlink creates
        // no entry at all (`matrix24.log` AA-plain). So this flow would report a successful
        // switch that quietly undid a decision the user had already recorded. Refusing with
        // the plan the user is looking at keeps every byte in place, and the exit that is
        // measured to clear this row is unstaging it (`matrix25.log` BB4/BB8,
        // `matrix26.log` CC1/CC4) — 「取消暂存并切换」 below.
        // `by_reason` for the same reason as the untracked guard above, and the case it
        // closes is the one this exit exists for: 「已暂存的删除」 rows are the rarest of
        // the three reasons, so a busy worktree is exactly the plan that sorts them out of
        // the window — and parking such a removal is measured to destroy it
        // (`matrix32.log` FF1/FF2, `matrix33.log` II2).
        if plan.by_reason.has(BlockReason::StagedRemoval) {
            return Ok(CheckoutOutcomeDto::Blocked {
                plan: CheckoutBlockedDto::from(plan),
            });
        }
        let origin = self.stash_branch_label()?;
        let message = checkout::smart_stash_message(name, &origin);
        if let Err(error) = self.write.stash_push(&message, false) {
            // Nothing moved and no entry exists: reporting the bare stash failure
            // would send the user looking for changes that are still in the
            // worktree, so the message names the branch that was not switched.
            tracing::warn!(
                code = %error.code,
                key = %error.message_key,
                branch = %name,
                "smart checkout could not park the work"
            );
            return Err(ApiError::new(
                crate::ports::E_CHECKOUT_STASH_FAILED,
                "checkout.stash_failed",
            ));
        }
        if let Err(error) = self.write.checkout_branch(name) {
            let failure = api_error(error);
            // The entry exists and holds the work; say where it is instead of
            // reporting an anonymous checkout failure. Nothing is lost by this: the
            // selector names the entry and the stash panel lists it.
            //
            // The lookup is not allowed to replace the failure, though. A missing entry
            // here means the park created nothing (a worktree whose changes are all
            // filtered out) or that the list could not be read, and in either case
            // propagating `stash.not_found` would report a stash problem for a branch
            // switch that was never performed — and drop git's real reason for refusing
            // it. So the checkout failure is what travels, with the lookup's own answer
            // kept where support can find it.
            match self.stash_selector(&message) {
                Ok(selector) => return Err(restore_conflict_error(&selector, &failure)),
                Err(lookup) => {
                    tracing::warn!(
                        code = %lookup.code,
                        key = %lookup.message_key,
                        cause = %failure.message_key,
                        "smart checkout refused without a park to point at"
                    );
                    return Err(failure);
                }
            }
        }
        // An absent selector means no entry was created (a worktree whose changes
        // are all ignored by the filters, say). The switch worked and nothing was
        // parked, which is not a condition worth an error.
        let Some(selector) = self.stash_selector(&message).ok() else {
            return Ok(CheckoutOutcomeDto::Switched {
                snapshot: self.snapshot()?,
                restore_conflicts: Vec::new(),
            });
        };
        // Conflicts already present on the target branch belong to the conflict
        // banner (2.10.2); only paths this restore turned conflicted are ours to
        // report, so the status is sampled on both sides of the apply.
        let before = conflict_paths(&self.merged_changes()?);
        if let Err(error) = self.write.stash_apply(&selector, true) {
            return Err(restore_conflict_error(&selector, &api_error(error)));
        }
        let snapshot = self.snapshot()?;
        let restore_conflicts = conflict_paths(&self.merged_changes()?)
            .into_iter()
            .filter(|path| !before.contains(path))
            .collect();
        Ok(CheckoutOutcomeDto::Switched {
            snapshot,
            restore_conflicts,
        })
    }

    /// Unstage-and-Switch: clear the removals the index recorded, then switch
    /// (DESIGN.md 2.10.4 「已暂存的删除」, the third exit beside 暂存并切换 / 放弃).
    ///
    /// This is the primary action for a [`BlockReason::StagedRemoval`] row, and it is the
    /// only one of the three exits that is measured to keep every byte in place. Unstaging
    /// re-materialises the file from HEAD and switches clean (`matrix26.log` CC1 turns the
    /// refusal into rc=0, and CC4 shows the child checkout is left alone when the name is a
    /// mount). The other two fail here for reasons already stated on
    /// [`Self::checkout_branch_stashing`]: 「暂存并切换」 either drops the removal on pop or
    /// leaves an unmerged row, and 「放弃」 is allowed but is the destructive choice — the
    /// user staged that removal on purpose, and unstaging is reversible while discarding is
    /// not. Only the staged removals the pre-check named are reset, so no work it did not
    /// report can be touched, and the re-plan proves the promise the dialog makes the same
    /// way [`Self::checkout_branch_discarding`] does.
    ///
    /// The removals are collected from the **uncapped** list for the reason
    /// [`CheckoutPlan::blocked`] cannot serve: unstaging half of them and coming back
    /// "still blocked" would leave the user's index changed and their switch refused,
    /// which is worse than either outcome the button promised. The refusal that reports
    /// this plan stays capped, because that one is a reading limit for the dialog.
    pub fn checkout_branch_unstaging(
        &mut self,
        name: &str,
    ) -> Result<CheckoutOutcomeDto, ApiError> {
        let blocked = self.checkout_plan_uncapped(name)?;
        let staged: Vec<RepoPath> = blocked
            .iter()
            .filter(|row| row.reason == BlockReason::StagedRemoval)
            .map(|row| row.path.clone())
            .collect();
        if staged.is_empty() {
            // Called on a plan this exit cannot serve. Nothing is reset — an unstage the
            // pre-check did not ask for is a write with no purpose — and the refusal is
            // returned unchanged so the shell keeps showing the reasons it already named.
            return Ok(CheckoutOutcomeDto::Blocked {
                plan: CheckoutBlockedDto::from(CheckoutPlan::cap(blocked)),
            });
        }
        if let Err(error) = self.write.reset_paths(&staged) {
            return Err(unstage_failed_error(error.message_key));
        }
        let after = self.checkout_plan(name)?;
        if after.is_blocked() {
            // The removals are cleared but something else still refuses. Reporting that
            // fresh plan is honest and loses nothing: `git reset -- <path>` leaves the
            // worktree side of every other row exactly as it was (measured, `matrix26.log`
            // CC2/CC5), so what the shell now lists is still accurate.
            return Ok(CheckoutOutcomeDto::Blocked {
                plan: CheckoutBlockedDto::from(after),
            });
        }
        self.switch_branch(name)
    }

    /// Discard Checkout (DESIGN.md 2.10.4 "Force Checkout"): give up the work that
    /// blocks the switch, then switch. Composed from the two write operations that
    /// already implement exactly this - restore paths from HEAD, delete untracked
    /// paths - rather than a new forced checkout that would also override files the
    /// pre-check never reported. The second pre-check proves the promise the dialog
    /// makes: if anything still blocks, nothing is switched and the shell shows the
    /// remaining list.
    ///
    /// The write runs on the **uncapped** blocking list while the report stays capped.
    /// Running it off [`CheckoutPlan::blocked`] would discard the first
    /// `MAX_BLOCKED_PATHS` rows, leave the rest in the way, and come back with "still
    /// blocked" — a partial destruction that achieves neither of the two things the user
    /// pressed the button for. Their intent, stated by the header count the confirmation
    /// quotes (`blockedCount`, the pre-cap total), is "give up the blocking work so the
    /// switch can happen", so the write and the count agree; the dialog names only the
    /// first `DISCARD_PATHS_NAMED` of them and counts the rest, which is the same
    /// name-a-window-count-the-remainder rule 「改名」 follows.
    pub fn checkout_branch_discarding(
        &mut self,
        name: &str,
    ) -> Result<CheckoutOutcomeDto, ApiError> {
        let blocked = self.checkout_plan_uncapped(name)?;
        if !blocked.is_empty() {
            self.discard_blocked(&blocked)?;
            let after = self.checkout_plan(name)?;
            if after.is_blocked() {
                return Ok(CheckoutOutcomeDto::Blocked {
                    plan: CheckoutBlockedDto::from(after),
                });
            }
        }
        self.switch_branch(name)
    }

    /// Write half of a discard, split out so the discard command can be reused and
    /// tested without a second checkout.
    ///
    /// Takes the blocking rows rather than a [`CheckoutPlan`] so that a caller cannot hand
    /// it a display window: the parameter type has no cap to forget about.
    fn discard_blocked(&mut self, blocked: &[checkout::BlockedPath]) -> Result<(), ApiError> {
        let changes = self.merged_changes()?;
        let mut tracked = Vec::new();
        let mut added = Vec::new();
        let mut untracked = Vec::new();
        for entry in blocked {
            if entry.reason == BlockReason::Untracked {
                untracked.push(entry.path.clone());
                continue;
            }
            // A path staged as new is not in HEAD, so restoring it from HEAD would
            // leave the file on disk and still block the switch; it belongs in the
            // added bucket, which removes it from the index and from disk.
            let staged_new = changes
                .iter()
                .any(|change| change.path == entry.path && change.kind == ChangeKind::Added);
            if staged_new {
                added.push(entry.path.clone());
            } else {
                tracked.push(entry.path.clone());
            }
        }
        let request = RollbackRequest {
            tracked,
            added,
            // Deleting the added files is deliberate and matches the confirmation the
            // shell showed: leaving them on disk would block the switch again.
            delete_added: true,
        };
        if !(request.tracked.is_empty() && request.added.is_empty()) {
            if let Err(error) = self.write.rollback_paths(&request) {
                return Err(discard_failed_error(error.message_key));
            }
        }
        if !untracked.is_empty() {
            if let Err(error) = self.write.delete_untracked(&untracked) {
                return Err(discard_failed_error(error.message_key));
            }
        }
        Ok(())
    }

    fn switch_branch(&mut self, name: &str) -> Result<CheckoutOutcomeDto, ApiError> {
        self.write.checkout_branch(name).map_err(api_error)?;
        Ok(CheckoutOutcomeDto::Switched {
            snapshot: self.snapshot()?,
            restore_conflicts: Vec::new(),
        })
    }

    /// Branch name recorded in stash messages, shared with the plain stash command
    /// so both produce the same look in the stash list.
    fn stash_branch_label(&self) -> Result<String, ApiError> {
        Ok(self
            .head()?
            .and_then(|head| head.branch)
            .unwrap_or_else(|| "(no branch)".to_string()))
    }

    /// Selector of the newest entry this application parked. Index selectors are
    /// only stable inside one list read, which is why the lookup and the pop happen
    /// with no intervening write. Ownership goes through the caller's predicate,
    /// never through a position in the list: an entry the user stashed earlier has
    /// to survive a Smart Checkout or an Update Project untouched.
    fn entry_selector(&self, owned: impl Fn(&str) -> bool) -> Result<String, ApiError> {
        self.stash_list()?
            .entries
            .into_iter()
            .find(|entry| owned(&entry.message))
            .map(|entry| entry.selector)
            .ok_or_else(|| ApiError::new("stash.not_found", "stash.not_found"))
    }

    /// The checkout spelling of [`Self::entry_selector`], kept as a name because the
    /// ownership rule is the one place `checkout::is_smart_stash_message` is consulted.
    fn stash_selector(&self, marker: &str) -> Result<String, ApiError> {
        self.entry_selector(|message| checkout::is_smart_stash_message(message, marker))
    }

    /// The Update Project spelling, for the leg that has to find the entry again after
    /// the inbound update already ran.
    fn update_stash_selector(&self, marker: &str) -> Result<String, ApiError> {
        self.entry_selector(|message| update::is_update_stash_message(message, marker))
    }

    /// Park the local work under `message` so an inbound operation can touch the files
    /// it would otherwise refuse to overwrite.
    ///
    /// Smart Checkout parks with the same two answers — refusal-when-a-sequencer-holds-
    /// the-worktree and "no entry on a clean tree is a success" — but keeps its own
    /// inline ladder because its refusal copy names the branch that was not switched
    /// and it has no park-failure sentence of its own to lose. What this ladder adds for
    /// Update Project is the third answer, *what to report when the park itself fails*
    /// ([`update_park_error`]: cause key in `context`, nothing-moved promise in the
    /// key). Converging the two is a follow-up, not a claim this function makes.
    ///
    /// **Tracked work only.** `stash push -u` was measured and rejected
    /// (git 2.56.0.windows.2, `.tmp/updc`): `-u` does park untracked files, but a pop
    /// that fails part-way restores them anyway, and the retry then dies on its own
    /// leftovers — `u.txt already exists, no checkout`, rc 128, *entry kept*. An entry
    /// the tool created and can no longer take back is the one outcome this ladder
    /// exists to prevent, and it is unrecoverable from here (the user has to hand-pop
    /// or hand-delete). So the park moves only what the change tree lists, and an
    /// inbound version of an untracked file is left to git: the merge is refused before
    /// any ref moves (`would be overwritten by merge`), this command's restore leg pops
    /// the entry back over an untouched worktree, and what the user reads is the
    /// refusal `domain::errorscan` already classifies as `checkout.block.untracked`
    /// with [`Recovery::DiscardUntrackedAndRetry`] — the same sentence plain Pull
    /// gives, with nothing moved. Predictable-and-reversible beats comprehensive-and-
    /// stranded, and the dialog states it up front from [`UpdatePreviewDto::untracked`]
    /// rather than letting the user discover it in a failure.
    ///
    /// Returns `Some(selector)` only when an entry now exists. Callers that already
    /// committed to the update hold on to it: dropping the entry would be the loss this
    /// whole ladder exists to prevent.
    fn park_local_changes(&mut self, message: &str) -> Result<Option<String>, ApiError> {
        // DESIGN.md 2.10.2 / 2.10.4: an operation sequencer has its own claim on the
        // worktree, and the refusal already names which one. The shared stash mapper
        // carries no recovery because the plain stash command has nowhere to send the
        // user; Update Project does — 「操作进行中 → 继续·中止」 lives in the operation
        // status view, so the arm gets that jump attached here rather than in the
        // mapper (whose code/key table other callers pin).
        self.ensure_no_stash_blocking().map_err(|error| {
            error.with_recovery(RecoveryDto::from(Recovery::OpenOperationStatus))
        })?;
        let state = self.operation_state()?;
        if state.conflicts {
            // A conflicted worktree is not "local work to park": a push of it would
            // capture the conflict markers, and the sequencer still waits afterwards.
            // The fix is to resolve the conflicts, so this carries the jump to where
            // that happens (2.10.2) rather than a retry button.
            return Err(
                ApiError::new(crate::ports::E_STASH_IN_PROGRESS, "gitop.conflict_blocked")
                    .with_recovery(RecoveryDto::from(Recovery::OpenConflictResolution)),
            );
        }
        let summary = StatusSummary::from_changes(&self.merged_changes()?);
        // Tracked work only — the untracked half is excluded because `stash push` here
        // does not take it (see the method note), so counting it would report
        // `stashed: true` for a park that created no entry. `total` folds both halves.
        let changes = summary
            .total
            .saturating_sub(summary.untracked)
            .saturating_sub(summary.conflicted);
        if changes == 0 {
            // Nothing to park. The update still runs: a clean worktree is the easy case,
            // never a refusal, and the dialog's checkbox is a promise about the case
            // where there *is* work, not a precondition. `stash push` on a clean tree is
            // itself a no-op (measured, exit 0 and no entry — including when an untracked
            // file sits in the working tree, which a tracked-only push ignores), so this
            // early return is what keeps the result's `stashed` flag honest instead of
            // leaving it to be inferred from a list that did not change.
            return Ok(None);
        }
        match self.write.stash_push(message, false) {
            Ok(_) => {}
            Err(error) => {
                // Nothing moved, so nothing is at risk; the cause is an engine key and
                // belongs in `context` next to a sentence that says the update never
                // started. The raw text is already in the adapter's log line.
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "update project could not park the local work"
                );
                return Err(update_park_error(error.message_key));
            }
        }
        // The park reported success, so the entry exists. A selector that cannot be
        // found now means the list disagrees with the push — not a state to reason
        // about from here, but the entry has to be reported either way, because it
        // holds the user's work and `stash@{0}` is where a brand-new entry lives.
        let selector = self.update_stash_selector(message).ok();
        Ok(Some(selector.unwrap_or_else(|| "stash@{0}".to_string())))
    }

    /// Paths a switch to `name` would overwrite (DESIGN.md 2.10.4). git refuses
    /// such a checkout; the engine says which files first so the shell can offer a
    /// fix. The rule is the measured one: a path blocks when it is dirty in the
    /// worktree or index *and* its target version differs from HEAD - a locally
    /// modified file that is identical on the target is left alone by git and must
    /// not be offered as lost work.
    pub fn checkout_plan(&self, name: &str) -> Result<CheckoutPlan, ApiError> {
        Ok(CheckoutPlan::cap(self.checkout_plan_uncapped(name)?))
    }

    /// [`RepoSession::checkout_plan`] before the cut: the same measured rule, every
    /// blocked path.
    ///
    /// The 「改名」 exit works off this list because the capped window mixes the two
    /// [`BlockReason`]s: a hundred locally modified paths sort ahead of every
    /// untracked row and crowd them out of the dialog's window, yet the untracked
    /// files are still physically in the way. A refusal on the capped list would
    /// then offer to rename "0 files" about to rename five.
    /// [`crate::domain::checkout::CheckoutPlan::analyse_uncapped`] keeps the rule;
    /// this keeps the reading, so no second caller walks the tree for the same
    /// answer.
    fn checkout_plan_uncapped(&self, name: &str) -> Result<Vec<checkout::BlockedPath>, ApiError> {
        let head = self
            .head()?
            .ok_or_else(|| ApiError::new("checkout.no_head", "checkout.no_head"))?;
        let target = self
            .read_with_fallback(|read| read.rev_parse(name))?
            .ok_or_else(|| {
                ApiError::new("branch.not_found", "branch.not_found").with_context(name)
            })?;
        if target == head.id {
            return Ok(Vec::new());
        }
        let changed =
            self.read_with_fallback(|read| read.changed_files_between(head.id, target))?;
        // What the target's difference does to each name it touches, which is the question
        // rule 5 of the pre-check asks (`.tmp/checkoutprobe-1213/matrix27.log` DD1 vs DD4).
        // A rename is resolved per side, the same way the 「改名」 exit resolves it: the
        // destination is filled and the source is vacated, because the checkout has to
        // delete the source name and git refuses when something the user never staged
        // stands there (`.tmp/checkoutprobe-1213/matrix4.log` Z4 and `matrix10.log` K7,
        // both rc=1 on the source). A copy is deliberately not
        // included: `changed_files_between` runs `diff -M` without `--find-copies`, so
        // this read cannot produce one, and a copy would keep its source byte-identical
        // — blocking a dirty source the checkout never touches.
        let mut changed_paths: std::collections::BTreeMap<RepoPath, checkout::TargetName> =
            std::collections::BTreeMap::new();
        for file in &changed {
            let fills = match file.kind {
                ChangeKind::Added | ChangeKind::Modified | ChangeKind::TypeChanged => true,
                ChangeKind::Deleted => false,
                ChangeKind::Renamed => true,
                // Neither can come from a HEAD→target diff: the worktree is not one side of
                // it, and an unmerged row is refused by the conflict banner before a
                // checkout is ever offered. Answering "fills" keeps an impossible row on the
                // conservative side of rule 5 rather than inventing a third case.
                ChangeKind::Untracked | ChangeKind::Conflict => true,
            };
            // `or_insert` plus the precedence below: two rows naming one path (a rename whose
            // source another row also touches) must resolve the same way whatever order the
            // diff came back in, and "the target ends up storing something there" is the
            // answer that can only ever over-report a refusal, never grant a destructive
            // switch.
            changed_paths
                .entry(file.path.clone())
                .and_modify(|known| {
                    if *known == checkout::TargetName::Vacates && fills {
                        *known = checkout::TargetName::Fills;
                    }
                })
                .or_insert(if fills {
                    checkout::TargetName::Fills
                } else {
                    checkout::TargetName::Vacates
                });
            if let Some(old) = changed_file_rename(file) {
                changed_paths
                    .entry(old.clone())
                    .or_insert(checkout::TargetName::Vacates);
            }
        }
        let changes = self.merged_changes()?;
        Ok(CheckoutPlan::analyse_uncapped(
            &changes,
            &changed_paths,
            |path| stash::probe_worktree(&self.root, path),
        ))
    }

    /// The untracked blockers a checkout 「改名」 would move, without moving anything
    /// (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」, action row 改名 / 取消 / D123).
    ///
    /// A re-read rather than the plan the refusal already carries, for the same
    /// reason as [`RepoSession::stash_rename_blockers`]: the confirmation opens after
    /// the user pressed 「改名」, the tree may have changed in between, and the
    /// sentence must quote what is in the way *now*. An empty answer is the good
    /// news - nothing blocks any more, or nothing that a rename could ever move -
    /// and the dialog turns the confirmation into a plain retry.
    ///
    /// Only the [`BlockReason::Untracked`] half of the plan is examined. A locally
    /// modified tracked file is the user's work against the committed version, and
    /// renaming it away would resurface it as a deleted row in the changed list -
    /// which is exactly why 2.10.4 gives that half 「暂存存并切换」 instead. The blocker
    /// for each entry path is the on-disk occupier
    /// ([`stash::occupiers_of`]), not the entry path: the two differ whenever a
    /// directory stands in a file's place, and renaming the entry path then fails
    /// with "Not a directory" (measured: `.tmp/stashprobe-1212/out12c.log`).
    pub fn checkout_rename_blockers(
        &mut self,
        name: &str,
    ) -> Result<crate::api::CheckoutRenameBlockersDto, ApiError> {
        let untracked = self.untracked_blockers(name)?;
        if untracked.paths.is_empty() {
            return Ok(crate::api::CheckoutRenameBlockersDto::default());
        }
        Ok(self.rename_blockers_dto(&untracked))
    }

    /// Move the untracked blockers aside, then retry the refused switch (DESIGN.md
    /// 2.10.4 「改名」/ D123).
    ///
    /// One command rather than the shell renaming and switching separately, because
    /// the pair is not idempotent and only the engine knows which branch the refusal
    /// was for: a rename that lands followed by a switch aimed somewhere else is a
    /// worse state than either half alone. The retry verb is
    /// [`RepoSession::checkout_branch_smart`] - the switch the shell originally
    /// refused - so a blocker the rename could not clear (something new in the way,
    /// or the local-changes half the rename was never about) comes back as a fresh
    /// `Blocked` arm with a fresh list instead of a raw git refusal, exactly like
    /// [`RepoSession::stash_rename_and_apply`] retries through `apply_target`.
    ///
    /// The renames are reported with the names actually used, decided at this
    /// instant; [`RepoSession::checkout_rename_blockers`] deliberately never sends
    /// candidate destinations, because a name shown at dialog build time can be
    /// taken by confirmation time.
    pub fn checkout_rename_and_switch(
        &mut self,
        name: &str,
    ) -> Result<crate::api::CheckoutRenameSwitchDto, ApiError> {
        let untracked = self.untracked_blockers(name)?;
        if untracked.paths.is_empty() {
            // Nothing to move: run the switch the user originally asked for, so a
            // click on 「改名」 after someone else cleared the tree still ends where
            // they meant to be instead of reporting an empty rename.
            return Ok(crate::api::CheckoutRenameSwitchDto {
                renamed: Vec::new(),
                outcome: self.checkout_branch_smart(name)?,
            });
        }
        let moves = stash::rename_moves(&untracked.paths, |candidate| {
            stash::probe_worktree(&self.root, candidate).is_some()
        });
        let pairs: Vec<(RepoPath, RepoPath)> = moves
            .iter()
            .filter_map(|mv| mv.to.clone().map(|to| (mv.from.clone(), to)))
            .collect();
        if pairs.is_empty() {
            // Every blocker is out of names. Not a git refusal and not something a
            // retry fixes - the disk did not change under the plan, it was never
            // roomy enough - so it is its own code, shared with the stash exit
            // because the situation is identical. The checkout's own message key:
            // the stash sentence points at a stash entry that does not exist here.
            // The names are the whole point of the refusal, so they travel in
            // `context` (the generic error path prints it verbatim).
            return Err(ApiError::new(
                crate::ports::E_STASH_RENAME_NO_ROOM,
                "checkout.rename_no_room",
            )
            .with_context(
                untracked
                    .paths
                    .iter()
                    .map(|path| path.as_str().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
        if let Err(error) = self.write.rename_worktree_paths(&pairs) {
            // The write lane rolls its own partial moves back, so the tree still
            // matches what the user confirmed. Rename failures return no payload,
            // so the pairs this call attempted are logged here - the only record of
            // what the reversed half moved, should the reversal itself be what
            // failed (the adapter's own line names the resisting path).
            tracing::warn!(
                code = %error.code,
                key = %error.message_key,
                branch = %name,
                attempts = pairs.len(),
                "checkout rename refused; any partial moves were reversed by the write lane"
            );
            return Err(api_error(error));
        }
        let renamed = pairs
            .iter()
            .map(|(from, to)| crate::api::CheckoutRenamedDto {
                from: from.as_str().to_string(),
                to: to.as_str().to_string(),
            })
            .collect();
        Ok(crate::api::CheckoutRenameSwitchDto {
            renamed,
            outcome: self.checkout_branch_smart(name)?,
        })
    }

    /// The untracked blockers for `name`, deduplicated to one occupier per rename,
    /// in the capped-honest [`stash::UntrackedBlock`] shape.
    ///
    /// Single probe of the tree per path component: the entry paths come from one
    /// plan (one status + one diff), and the occupancy from that same instant, so
    /// the preview and the refusal can never name different files - the invariant
    /// [`RepoSession::blockers_of`] holds for the stash exit.
    fn untracked_blockers(&self, name: &str) -> Result<stash::UntrackedBlock, ApiError> {
        let blocked = self.checkout_plan_uncapped(name)?;
        let refs: Vec<&RepoPath> = blocked
            .iter()
            .filter(|row| row.reason == BlockReason::Untracked)
            .map(|row| &row.path)
            .collect();
        if refs.is_empty() {
            return Ok(stash::UntrackedBlock::default());
        }
        let occupiers = stash::occupiers_of(&refs, |path| stash::probe_worktree(&self.root, path));
        Ok(occupiers)
    }

    /// [`stash::UntrackedBlock`] turned into the wire shape, with the movable/stuck
    /// partition computed from the *same* slot probe the write lane replays - see
    /// [`RepoSession::blockers_of`] for why both halves must come from one tree read.
    fn rename_blockers_dto(
        &self,
        untracked: &stash::UntrackedBlock,
    ) -> crate::api::CheckoutRenameBlockersDto {
        let moves = stash::rename_moves(&untracked.paths, |candidate| {
            stash::probe_worktree(&self.root, candidate).is_some()
        });
        crate::api::CheckoutRenameBlockersDto {
            paths: untracked
                .paths
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
            path_count: untracked.total as u32,
            truncated: untracked.truncated,
            movable_paths: stash::movable_paths(&moves)
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
            stuck_paths: stash::stuck_paths(&moves)
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
        }
    }

    // ---- M4/M5 operations (DESIGN.md 2.9.2 / 2.10 / 2.11 / 2.14) ----

    pub fn operation_state(&self) -> Result<GitOpStateDto, ApiError> {
        let flags = self.read_with_fallback(|read| read.operation_flags())?;
        Ok(flags.into())
    }

    pub fn stash_list(&self) -> Result<StashListDto, ApiError> {
        let entries = self.read_with_fallback(|read| read.stash_list())?;
        Ok(StashListDto {
            entries: entries.iter().map(StashDto::from).collect(),
        })
    }

    pub fn remotes(&self) -> Result<RemoteListDto, ApiError> {
        let remotes = self.sync.remotes().map_err(api_error)?;
        Ok(RemoteListDto {
            remotes: remotes
                .into_iter()
                .map(|remote| {
                    // DESIGN.md 4.10: a credential never leaves the engine for a
                    // display surface. Git tolerates `https://user:token@host/…`
                    // and people configure it, so the list carries the masked
                    // form plus a flag — the dialog warns instead of echoing the
                    // PAT back at the screen (2.11.1).
                    let credentials_embedded =
                        crate::domain::urlmask::has_embedded_credentials(&remote.url);
                    RemoteEntryDto {
                        name: remote.name,
                        url: crate::domain::urlmask::mask_remote_url(&remote.url),
                        credentials_embedded,
                    }
                })
                .collect(),
        })
    }

    /// The commit identity, read through the fallback-capable read lane (see
    /// [`crate::ports::GitRead::identity_layers`]). Read-only and untrusted-safe:
    /// it parses two string keys and never executes config, which is the property
    /// 4.10 protects, so this path deliberately does *not* sit behind
    /// [`RepoSession::ensure_trusted`] — an untrusted repository still has to be
    /// able to say honestly whose commits these are.
    ///
    /// A failed read is reported as an error rather than silently degraded to
    /// "unset", because the surfaces that consume this answer (the wizard's
    /// prefill, `User ▸ me`) would otherwise claim an identity the user never
    /// configured is missing and offer to "fix" it.
    pub fn identity(&self) -> Result<IdentityDto, ApiError> {
        let layers = self.read_with_fallback(|read| read.identity_layers())?;
        Ok(IdentityDto {
            effective: IdentityHalfDto::from_effective(&layers.resolve_effective()),
            user: IdentityHalfDto::from_effective(&layers.resolve_user()),
        })
    }

    /// What `commit.template` would prefill into the commit box (DESIGN.md 2.2
    /// ✎ 提交模板), read through the fallback-capable read lane (see
    /// [`crate::ports::GitRead::scoped_path_value`]).
    ///
    /// Deliberately *not* gated wholesale behind [`RepoSession::ensure_trusted`] —
    /// same reasoning as [`RepoSession::identity`]: the setting is a string, nothing
    /// here executes config, and an untrusted repository still has to be able to
    /// prefill the template the *user* configured at global scope. The gate applies
    /// per answer instead, and only to the layers the repository itself chose
    /// ([`crate::domain::config::is_repository_controlled`]), so 2.13.2 protects the
    /// user from the repository without refusing their own machine-level choice.
    ///
    /// A failed *read* is an error rather than `NotConfigured`, matching
    /// [`RepoSession::identity`]: "this repository sets no template" is a positive
    /// claim, and rendering a spawn failure as an absent setting is the lie D32
    /// forbids. The commit panel keeps the affordance visible and disabled with the
    /// reason in that case (2.13.1: no dead control; D52③: disabled with a cause).
    ///
    /// No filesystem access happens before the trust decision, and no byte is
    /// truncated: an over-budget template is answered `broken`/`too_large` with the
    /// size it found, because a silently shortened prefill becomes content in an
    /// immutable commit object.
    pub fn commit_template(&self) -> Result<CommitTemplateDto, ApiError> {
        Ok(CommitTemplateDto::from(self.commit_template_state()?))
    }

    /// The read/resolve/gate/decode chain behind [`RepoSession::commit_template`],
    /// kept in the domain vocabulary so the tests can assert on the answer without
    /// a wire type in the way.
    fn commit_template_state(&self) -> Result<CommitTemplate, ApiError> {
        let Some(setting) = self
            .read_with_fallback(|read| read.scoped_path_value(crate::ports::KEY_COMMIT_TEMPLATE))?
        else {
            return Ok(CommitTemplate::NotConfigured);
        };

        // An empty value names no file, so there is nothing to prefill and nothing
        // to name in a refusal. git answers `fatal: could not read ''` and aborts the
        // commit (`.tmp/ct-p8.log` Q23g); that is a failure of git's editor path, not
        // a fact this prefill needs to repeat, and the user who cleared the value to
        // disable an inherited template wants the button gone. A whitespace-only
        // value is *not* folded in here: it is a file name, and a refusal that can
        // quote it back is the better answer.
        if setting.value.is_empty() {
            return Ok(CommitTemplate::NotConfigured);
        }

        let resolved = resolve_relative_path(&setting.value, self.root());
        let origin = CommitTemplateOrigin {
            // git's slash spelling, as every other path this engine reports
            // (compare [`RepoSession::current_worktree_path`]), so the panel can
            // quote a path the user can paste into a shell.
            path: resolved.display().to_string().replace('\\', "/"),
            scope: setting.scope,
        };

        if is_repository_controlled(origin.scope) && self.ensure_trusted().is_err() {
            return Ok(CommitTemplate::NotTrusted(origin));
        }

        // `read_template_bytes` follows symlinks on purpose — git opens this path with
        // a plain `open()`, so a link is part of the configuration the user (or, in a
        // trusted repository, the repository) chose, and refusing one would make this
        // panel disagree with the commit the user then makes elsewhere. The untrusted
        // case never gets here.
        Ok(match read_template_bytes(&resolved) {
            Ok(bytes) => decode_template(&bytes, origin),
            Err(problem) => CommitTemplate::Broken { origin, problem },
        })
    }

    /// Submodule panel rows (DESIGN.md 2.9.2 "Submodule"), read through the
    /// fallback-capable read lane (the gix lane defers to system git — see
    /// [`crate::ports::GitRead::submodule_listing`]). Read-only and deliberately
    /// *not* trust-gated, matching [`RepoSession::worktrees`] and
    /// [`RepoSession::identity`]: every spawn is a listing command that runs no
    /// hook, the `.gitmodules` bytes reach only the pure parser, and no manifest
    /// URL is handed to anything that executes or connects (the sync/write lanes
    /// that would are not reachable from here) — 4.10 protects against exactly
    /// what this read never does. The panel is also where a user assesses an
    /// unfamiliar repository; gating the evidence is the wrong default.
    ///
    /// A failed read surfaces as an error rather than an empty list: an empty
    /// submodule list is a positive claim about the repository, and rendering a
    /// spawn failure as "this repo has no submodules" is the lie D32 forbids.
    pub fn submodules(&self) -> Result<SubmoduleListDto, ApiError> {
        let rows = self.read_with_fallback(|read| read.submodule_listing())?;
        Ok(SubmoduleListDto {
            submodules: rows
                .entries
                .iter()
                .map(SubmoduleRowDto::from_view)
                .collect(),
            deviation_truncated: rows.deviation_truncated,
        })
    }

    /// Installs the submodule write lane, once, at open time.
    pub fn attach_submodule(&mut self, lane: Box<dyn crate::ports::GitSubmodule>) {
        self.submodule = Some(lane);
    }

    /// Hands the 「运行 Git 提交钩子」 policy to the write lane, once, at open time.
    ///
    /// The session keeps a second handle to the *same* cells — `HookPolicy::clone` shares
    /// both the setting cell and the request cell — because the session is where a
    /// per-request answer is known and the lane is where it is consumed. Neither side
    /// re-resolves anything: this is one policy with two holders, which is exactly what a
    /// cell is for.
    ///
    /// It exists as a session method because the router reaches lanes through the session
    /// (same shape as [`RepoSession::attach_submodule`]), not because the session is where
    /// the answer is computed. An unattached session leaves the lane on the app's baseline
    /// and scopes nothing, which is the honest reading of "nobody told this lane otherwise".
    pub fn attach_hook_policy(&mut self, policy: crate::domain::hooks::HookPolicy) {
        self.hooks = Some(policy.clone());
        self.write.attach_hook_policy(policy.clone());
        // Both lanes, not just the writer. The network lane spawns the merge that the 更新
        // button runs, and before this line existed it answered the same switch with a
        // different mechanism — `--no-verify`, which leaves `post-merge` firing and silences
        // nothing at all on a fast-forward or a squash. With one cell in both lanes there is
        // one answer to give: see the measurement in
        // [`crate::ports::GitSync::attach_hook_policy`].
        self.sync.attach_hook_policy(policy);
    }

    /// Hands the 「Git 文件监听」 policy to the read lanes, once, at open time.
    ///
    /// Read lanes only, and both of them: the mechanism is a configuration value handed to a
    /// spawned `git status`, so only the lane that spawns system git can act on it (the gix
    /// primary overrides nothing — [crate::ports::GitRead::attach_watch_policy] states why), and
    /// the fallback CLI lane is the one that actually spawns when the primary degrades. Attaching
    /// to the primary too rather than sniffing its type keeps the rule "every read lane is told"
    /// true regardless of which lane the factory returned. All four status-shaped spawns
    /// (`status`, `status_scoped`, `--ignored`, `--ignore-submodules=none`) live on this port, so
    /// there is no second trait to reach.
    ///
    /// Same `Option` discipline as [`RepoSession::attach_hook_policy`]: the session keeps its own
    /// handle because [`RepoSession::stop_watch_lane`] must distinguish "this repository was part
    /// of the feature" from "nobody ever asked", and an unattached session leaves the lanes on
    /// their inject-nothing baseline rather than inventing a policy.
    pub fn attach_watch_policy(&mut self, policy: crate::domain::watchlane::WatchPolicy) {
        self.watch = Some(policy.clone());
        self.read.attach_watch_policy(policy.clone());
        if let Some(fallback) = self.fallback.as_mut() {
            fallback.attach_watch_policy(policy);
        }
    }

    /// Best-effort stop of the file-system watcher this repository's lane started, called when the
    /// tab closes.
    ///
    /// Delegates to every read lane's [`crate::ports::GitRead::stop_watch_lane`], each of which
    /// is a no-op unless *that* lane both started a daemon and still owns the ownership claim
    /// ([`crate::domain::watchlane::CapabilityCell::take_ownership`]) — so a watcher the user's IDE
    /// started, or one a sibling tab shares, is never stopped from here, and a daemon already
    /// stopped by an earlier close cannot be stopped twice. The gix primary returns immediately.
    ///
    /// Not run from `Drop` because it spawns: the failure of a best-effort cleanup is worth a log
    /// line, and a `Drop` cannot surface one. The return is deliberately `()` — an ignored daemon
    /// on a closed tab costs one idle process until git's own idle timeout, and there is no
    /// different action the caller could take, so threading a `Result` would only invite a `?`
    /// that turns a leaked process into a failed close.
    ///
    /// [`crate::domain::watchlane::CapabilityCell::take_ownership`]: crate::domain::watchlane::CapabilityCell::take_ownership
    pub fn stop_watch_lane(&self) {
        if self.watch.is_none() {
            return;
        }
        self.read.stop_watch_lane();
        if let Some(fallback) = self.fallback.as_ref() {
            fallback.stop_watch_lane();
        }
    }

    /// Installs the shared diff cache, once, at open time.
    ///
    /// Deliberately a setter rather than an eleventh constructor argument on
    /// [`RepoSession::open_with_cache`], following the precedent of
    /// [`RepoSession::attach_credentials`] and [`RepoSession::attach_hook_policy`]:
    /// the router is the only thing that has a cache to hand over, and the
    /// argument list is already long enough that every new one is paid for by
    /// every test that opens a session. It must still run *before* the registry
    /// insert for the reason the hook-policy attach documents — once the session is
    /// visible, another thread may serve a diff from it, and an unattached session
    /// answers correctly but invisibly to the budget.
    pub fn attach_diff_cache(&mut self, cache: std::sync::Arc<crate::app::side::DiffCache>) {
        self.diff_cache = Some(cache);
    }

    /// Whether this repository should be offered a commit-graph write now (DESIGN.md 4.5
    /// 「缺失时后台生成」), and which evidence justifies it.
    ///
    /// Deliberately answers from the recorded walks alone, without touching the filesystem. The
    /// alternative, asking [`crate::domain::commitgraph::WalkEvidence::wants_write`] with a fresh
    /// [`crate::ports::GitSync::graph_artefact`], costs a `rev-parse --git-common-dir` spawn per
    /// repository per minute *forever* including for the repositories that will never want this
    /// feature - background work bought for an answer the write re-derives a moment later anyway.
    /// `reason()` is `None` exactly when no walk has repaid the file, so the common case costs one
    /// integer comparison on a thread that is not the user's.
    ///
    /// The filesystem question is still fully answered before anything is written, by the lane,
    /// which re-stats both artefact locations and returns
    /// [`crate::ports::CommitGraphWrite::AlreadyPresent`] rather than overwriting a chain. Safety
    /// never depended on this method; only the spurious spawn did.
    pub fn commit_graph_intent(&self) -> Option<crate::domain::commitgraph::WriteReason> {
        if self.graph_refusals.get() >= MAX_GRAPH_WRITE_ATTEMPTS {
            return None;
        }
        self.graph_walks.get().reason()
    }

    /// Spawns the commit-graph write the tick decided to do (DESIGN.md 4.5).
    ///
    /// Delegates the judgement of *whether* to write to the lane, which re-checks it from the files
    /// rather than from this session's memory: the graph is a shared object-store artefact that
    /// `git gc`, a hook, or another worktree may have produced in the meantime, and writing over a
    /// chain is the one action in this feature that damages something the app does not own. This
    /// method owns the two things the lane cannot see.
    ///
    /// **The retry bound.** A refusal counts against [`MAX_GRAPH_WRITE_ATTEMPTS`]; an outcome that
    /// proves the repository healthy resets the count, so two failures followed by a recovery do not
    /// disqualify the repository for the rest of the process's life.
    ///
    /// **Spending the evidence.** Any usable outcome - a fresh write, or the lane finding the file
    /// already there - clears the accumulator. Without that the trigger can never stop firing: the
    /// walks that justified the file are history, [`WalkEvidence`](crate::domain::commitgraph::WalkEvidence)
    /// only ever grows, and a repository with a perfectly healthy graph would be offered one spawn
    /// per minute until its tab closed. Clearing is also what keeps the trigger honest the other
    /// way: if the file later disappears - a `gc` that pruned it, a user who deleted it - the *next*
    /// slow walk starts the evidence again, which is exactly when it should.
    pub fn write_commit_graph(&mut self) -> Result<crate::ports::CommitGraphWrite, ApiError> {
        match self.sync.write_commit_graph().map_err(api_error)? {
            outcome @ (crate::ports::CommitGraphWrite::Written { .. }
            | crate::ports::CommitGraphWrite::AlreadyPresent) => {
                self.graph_refusals.set(0);
                self.graph_walks
                    .set(crate::domain::commitgraph::WalkEvidence::empty());
                Ok(outcome)
            }
            refusal => {
                self.note_graph_refusal();
                Ok(refusal)
            }
        }
    }

    /// Counts one commit-graph write attempt that produced nothing usable.
    ///
    /// Shared by the lane's own refusals and by the tick's `Err` path, where the attempt died before
    /// the lane could answer at all - an unmounted volume, a directory this process may not read.
    /// Those are usually structural, and a structural failure retried every minute for the life of
    /// the tab is the same background spawn the retry bound exists to stop.
    pub(crate) fn note_graph_refusal(&mut self) {
        self.graph_refusals
            .set(self.graph_refusals.get().saturating_add(1));
    }

    /// Whether background maintenance is allowed to spawn git in this repository at all.
    ///
    /// The same gate that stops a gated *write* has to stop this one, for a reason that has nothing
    /// to do with writing: `commit-graph write` reads the repository's own config, so running it in a
    /// repository whose config is executable is the poisoning vector DESIGN.md 2.10.4 refuses, and
    /// "the app did it in the background" makes it worse, not more acceptable.
    ///
    /// Answered here as a *filter* rather than by letting [`Self::ensure_trusted`] refuse inside the
    /// job. Two reasons. A refusal from the job would be counted against
    /// [`MAX_GRAPH_WRITE_ATTEMPTS`], so an unaccepted-but-ordinary tab would spend its whole retry
    /// budget before the user ever saw the 「信任此仓库」 button - and then get no graph even after
    /// they accept. And the tick reads this while it already holds the session lock, so the answer
    /// costs nothing for the repositories it rejects; [`Self::audit`] memoises the one read it needs,
    /// so a repository is audited once per open rather than once per minute.
    pub fn graph_maintenance_trusted(&self) -> bool {
        self.trusted_override || !self.audit().is_restricted()
    }

    /// Records one graph-relevant walk, for tests.
    ///
    /// Test-only because the two real recording sites can only be reached by a walk of the size that
    /// makes the point (hundreds of thousands of commits), while the arithmetic the trigger reads is
    /// pure. Without this, the retry bound and the evidence-spending could not be tested at all:
    /// `commit_graph_intent` answers `None` for a session with no evidence, so an assertion written
    /// without it would pass whether or not the bound existed. The recording sites themselves are
    /// covered by the walk tests, which assert the *timing* is taken around the walk rather than
    /// around the ranking.
    #[cfg(test)]
    pub(crate) fn record_graph_walk_for_test(&mut self, walked: std::time::Duration) {
        let mut evidence = self.graph_walks.get();
        evidence.record(walked);
        self.graph_walks.set(evidence);
    }

    /// Declares this operation's per-request hooks answer for the write lane's whole
    /// spawn sequence and returns the guard that ends it.
    ///
    /// Entry points that have a `CommitOptionsDto::run_hooks` answer — revert today, and
    /// anything else the panel eventually answers for — call this instead of threading a
    /// bool into the port. The scope covers *every* spawn the operation makes, including
    /// the ones inside a sequencer cleanup the entry point never sees; an argument could
    /// not do that, because the spawn that needs the answer is three helper calls deep.
    ///
    /// `Option` because an unattached session has nothing to declare. Callers write
    /// `let _hooks = self.scope_hook_intent(…);` and let the guard expire with them, which
    /// is also why no `unwrap` is wanted here: a session without the policy must behave as
    /// it did before this method existed, not fail.
    pub fn scope_hook_intent(
        &self,
        intent: crate::domain::hooks::HookIntent,
    ) -> Option<crate::domain::hooks::HookScope> {
        self.hooks
            .as_ref()
            .map(|policy| policy.scope_request(intent))
    }

    /// Resolves one request's hooks answer through the repository's policy, for the fields
    /// that have to *carry* the resolved bool ([`CommitExtras::run_hooks`]).
    ///
    /// The question and the answer live in one place on purpose: before this, the commit
    /// lane asked `options.run_hooks.unwrap_or(true)` while every other lane asked the
    /// policy, so a request that arrived with the field empty got `true` here and the
    /// setting everywhere else — two resolvers for one switch is exactly the drift
    /// [`crate::domain::hooks::HookPolicy`] exists to remove. The `unwrap_or` branch survives
    /// only for an *unattached* session, where the documented baseline is the honest answer,
    /// and it survives as a call to [`crate::domain::hooks::HookPolicy::resolve`] rather
    /// than as a local `match` so the network lane and this one cannot drift apart by each
    /// owning half the rule.
    ///
    /// Reads the decision rather than the scope: an entry point that forgot to open a scope
    /// still gets the same number it would get inside one, so the correctness of this field
    /// cannot depend on statement order.
    fn hook_run(&self, request: Option<bool>) -> bool {
        crate::domain::hooks::HookPolicy::resolve(self.hooks.as_ref(), request)
    }

    /// The submodule write lane, or the honest "this tab cannot change submodules".
    ///
    /// A dedicated code rather than a reuse of `worktree.unavailable` even though
    /// both lanes forward to the same git binary: the two fail independently in the
    /// field (a `git` old enough to lack `submodule sync`, a factory wired for one
    /// panel and not the other), and a panel that says "worktrees are unavailable"
    /// next to a submodule button the user just pressed costs the user a support
    /// round-trip to learn nothing. The panel keeps its read-only actions in this
    /// state, which is another reason the message must be about submodules.
    fn submodule_lane(&self) -> Result<&dyn crate::ports::GitSubmodule, ApiError> {
        self.submodule.as_deref().ok_or_else(|| {
            ApiError::new(
                crate::ports::E_SUBMODULE_UNAVAILABLE,
                "submodule.unavailable",
            )
        })
    }

    /// Refuses a call with no selected path, before git is asked.
    ///
    /// The domain builder accepts an empty selection on purpose — an omitted
    /// pathspec *is* git's syntax for "every submodule", and the builder's job is
    /// to translate faithfully. This layer's job is the product policy: a request
    /// that reaches that default clones, checks out and hooks every child in the
    /// repository from what the user believes is one click. "Update all" is a real
    /// affordance and stays available as the explicit full list the listing
    /// produced, which is also what lets the confirmation dialog name every
    /// repository it is about to touch.
    fn ensure_submodule_selection(paths: &[String]) -> Result<(), ApiError> {
        if paths.iter().all(|path| path.trim().is_empty()) {
            return Err(ApiError::new(
                crate::ports::E_SUBMODULE_SELECTION_EMPTY,
                "submodule.selection_empty",
            ));
        }
        Ok(())
    }

    /// Init or Update for the selected children (DESIGN.md 2.9.2 "Submodule").
    ///
    /// One method for both labels because one command serves both: the domain
    /// builder always passes `--init`, since a bare update on an uninitialized
    /// child is a *silent* no-op (probe35 U_bare_update: rc 0, nothing on disk) and
    /// `--init` is a measured no-op on an initialized one. The user's wording, not
    /// this signature, decides which word the notification uses.
    ///
    /// Trust-gated, unlike [`RepoSession::worktrees`] or [`RepoSession::submodule_sync`]:
    /// this is the one submodule call that clones from a URL the repository chose,
    /// checks it out, and may fire the child's `post-checkout` hook in the process
    /// (probe36 H_child_hook measured the hook firing; H_hook_override measured the
    /// per-call override suppressing it). 2.13.2 requires an informed repository
    /// before any of that.
    ///
    /// `force` passes through untouched and is never defaulted here: it discards
    /// the child's uncommitted work, including *untracked* content that exists in
    /// no git object (probe37 U2). `run_hooks` resolves through `hook_run`: the router
    /// normally fills the field from the global
    /// setting, and a caller that bypasses the router now gets that same setting rather
    /// than git's "hooks run" default — which is the point of the switch, and was not true
    /// when this lane read `unwrap_or(true)`.
    ///
    /// The reply is the refreshed listing, never a patched copy of the old one: a
    /// single unreachable child blocks every child in the same call while leaving
    /// the parent usable (probe36 R_partial_clone: one stale URL among two children
    /// leaves both unpopulated), and no caller can predict that combination.
    pub fn submodule_update(
        &self,
        request: SubmoduleUpdateRequestDto,
    ) -> Result<SubmoduleMutationDto, ApiError> {
        Self::ensure_submodule_selection(&request.paths)?;
        self.ensure_trusted()?;
        let borrowed: Vec<&str> = request.paths.iter().map(String::as_str).collect();
        let update = crate::domain::submodule::SubmoduleUpdate {
            paths: &borrowed,
            force: request.force,
            run_hooks: self.hook_run(request.run_hooks),
            local_transport: request.local_transport,
        };
        self.submodule_lane()?
            .submodule_update(&update)
            .map_err(|error| api_error(error).with_context(request.paths.join(", ")))?;
        let affected = request.paths;
        Ok(SubmoduleMutationDto {
            submodules: self.submodules()?,
            affected,
        })
    }

    /// Copies the manifest URL into this clone's config for the selected children
    /// (DESIGN.md 2.9.2 "Sync").
    ///
    /// Not trust-gated, and that is a measured decision rather than an oversight:
    /// `submodule sync` neither moves a checkout nor runs a hook — a `post-checkout`
    /// marker installed in the child stays unwritten across a sync while the
    /// control case (`update`) writes it (`.tmp/probe39.log` H1_sync marker=0 vs
    /// H1_control_update marker=1), and `git-submodule(1)` documents no hook step
    /// for it. What it does write is config: the parent's `submodule.<name>.url`
    /// *and* the child's `remote.origin.url` (probe39 C_after, probe40 P1b), which
    /// is why the user's next fetch inside the child starts working. Writing the
    /// URL the checked-out manifest already contains is not an escalation of what
    /// reading that manifest already allowed.
    ///
    /// This is a separate verb because `update` cannot do its job: after a manifest
    /// URL edit, update alone leaves the child on the old remote and the failure
    /// surfaces much later as `fatal: '<old url>' does not appear to be a git
    /// repository` at rc 128, pointing at a path that no longer exists with nothing
    /// in the message connecting it to the manifest two directories up (probe40
    /// P1a). Sync is what makes that state repairable, and the row's
    /// [`crate::api::advanced::SubmoduleRowDto::url_sync`] is what tells the user it
    /// is needed.
    ///
    /// Git's own output is ignored on purpose: it prints one line per *registered*
    /// child whether or not anything changed (probe40 P2 — an unchanged URL still
    /// prints `Synchronizing submodule url for 'one'`), so line counts say nothing
    /// about whether a URL moved. The refreshed listing says everything.
    pub fn submodule_sync(
        &self,
        request: SubmoduleSyncRequestDto,
    ) -> Result<SubmoduleMutationDto, ApiError> {
        Self::ensure_submodule_selection(&request.paths)?;
        let affected = request.paths;
        let borrowed: Vec<&str> = affected.iter().map(String::as_str).collect();
        self.submodule_lane()?
            .submodule_sync(&borrowed)
            .map_err(|error| api_error(error).with_context(borrowed.join(", ")))?;
        Ok(SubmoduleMutationDto {
            submodules: self.submodules()?,
            affected,
        })
    }

    // ---- Credentials (DESIGN.md 2.10.4 login dialog / 2.11 credential policy) ----

    /// The repository's credential handle, or the honest "this cannot store anything"
    /// error. Every production open attaches one; the error path exists for lanes built
    /// without a router (tests, and any future entry point that forgets to), where
    /// claiming a save succeeded would be a lie the user acts on.
    fn credential_handle(&self) -> Result<&std::sync::Arc<CredentialHandle>, ApiError> {
        self.credentials.as_ref().ok_or_else(|| {
            ApiError::new(
                crate::ports::E_CREDENTIAL_UNAVAILABLE,
                "credential.unavailable",
            )
            .with_context(self.id.as_str())
        })
    }

    /// Resolves a remote name to the host git's credential protocol would be asked
    /// about. Goes through [`GitSync::remote_url`] rather than the display list because
    /// that list hands back a *masked* URL — masking before parsing would turn a
    /// password-bearing URL into a host that does not exist — and because `remote_url`
    /// applies `insteadOf`, so the key matches the host the sync lane will actually
    /// authenticate against.
    fn credential_target(&self, remote: &str) -> Result<HttpsCredentialTarget, ApiError> {
        let url = self
            .sync
            .remote_url(remote)
            .map_err(|error| api_error(error).with_remote(remote.to_string()))?;
        HttpsCredentialTarget::from_url(&url).ok_or_else(|| {
            ApiError::new(
                crate::ports::E_CREDENTIAL_PROTOCOL,
                "credential.protocol_unsupported",
            )
            .with_context(remote.to_string())
        })
    }

    /// Per-remote credential situation. Read-only, so it is deliberately not gated on
    /// trust: nothing here executes repository-supplied config, and the login dialog has
    /// to be able to show which host it is about to save to even in a repository the user
    /// has not trusted yet. Note that the helper-chain *read* behind `credential_present`
    /// does execute a helper, which is why that probe is skipped for a remote whose URL
    /// cannot be resolved rather than attempted blindly.
    pub fn credential_targets(&self) -> Result<CredentialTargetsDto, ApiError> {
        let handle = self.credential_handle()?;
        let inventory = self.sync.credential_helper_inventory().map_err(api_error)?;
        let scope = inventory.save_scope();
        let session_keys = handle.remembered_targets();
        let mut remotes = Vec::new();
        for remote in self.sync.remotes().map_err(api_error)? {
            let credentials_embedded =
                crate::domain::urlmask::has_embedded_credentials(&remote.url);
            let entry = match HttpsCredentialTarget::from_url(&remote.url) {
                None => RemoteCredentialDto {
                    name: remote.name,
                    url: crate::domain::urlmask::mask_remote_url(&remote.url),
                    target: None,
                    stored: None,
                    session: false,
                    credentials_embedded,
                },
                Some(target) => {
                    // Three states on purpose: an unreadable helper config is reported as
                    // unknown (`None`), never as "nothing stored" — the difference decides
                    // whether the panel offers to save or says it is already there.
                    let stored = self
                        .sync
                        .credential_present(&credentials::credential_query(&target), scope)
                        .ok();
                    let key = target.key();
                    RemoteCredentialDto {
                        session: session_keys.iter().any(|held| held == &key),
                        target: Some(key),
                        name: remote.name,
                        url: crate::domain::urlmask::mask_remote_url(&remote.url),
                        stored,
                        credentials_embedded,
                    }
                }
            };
            remotes.push(entry);
        }
        Ok(CredentialTargetsDto {
            remotes,
            session_mode: handle.policy_is_session(),
            session_targets: session_keys,
            helper_available: !inventory.is_empty(),
        })
    }

    /// Hands a credential to git's credential protocol.
    ///
    /// `keep` decides the store: `true` runs `approve` through the user's own helper
    /// chain (keyring mode, 4.10's first rung) and then verifies with an existence probe,
    /// because `approve` exits 0 even when no helper persisted anything; `false` keeps it
    /// in this process only, which is what the `Session` policy promises and the safer
    /// default for a machine the user does not control.
    ///
    /// The session copy is stored in *both* branches: after a successful `approve` the
    /// helper answers anyway, so an in-memory copy changes nothing user-visible, and it
    /// means a save still works for the rest of this session if the helper later fails.
    pub fn credential_save(
        &self,
        remote: &str,
        credential: CredentialInputDto,
        keep: bool,
    ) -> Result<CredentialActionDto, ApiError> {
        let handle = self.credential_handle()?;
        let credential = credential.into_session().ok_or_else(|| {
            ApiError::new(
                crate::ports::E_CREDENTIAL_INCOMPLETE,
                "credential.incomplete",
            )
            .with_remote(remote.to_string())
        })?;
        let target = self.credential_target(remote)?;
        let key = target.key();
        let outcome = if keep {
            let scope = self
                .sync
                .credential_helper_inventory()
                .map_err(api_error)?
                .save_scope();
            // The record is built before `remember` takes the credential by value, and
            // the secret is read exactly once for the child's stdin.
            let payload = credentials::credential_input(
                CredentialOperation::Approve,
                &target,
                &credential.username,
                credential.secret.expose(),
            )
            .ok_or_else(|| {
                ApiError::new(
                    crate::ports::E_CREDENTIAL_INCOMPLETE,
                    "credential.incomplete",
                )
                .with_remote(remote.to_string())
            })?;
            self.sync
                .run_credential_protocol(CredentialOperation::Approve.git_verb(), &payload, scope)
                .map_err(|error| api_error(error).with_remote(remote.to_string()))?;
            match self
                .sync
                .credential_present(&credentials::credential_query(&target), scope)
            {
                Ok(present) => CredentialOutcome::from_probe(present),
                // "Could not check" is not "not stored": the next push may well work, and
                // telling the user their save failed would send them to re-enter a
                // credential that is already in the keyring.
                Err(_) => CredentialOutcome::Applied,
            }
        } else {
            CredentialOutcome::Applied
        };
        handle.remember(&target, credential);
        Ok(CredentialActionDto {
            message_key: outcome.save_message_key().to_string(),
            target: key,
            stored: outcome == CredentialOutcome::Stored,
        })
    }

    /// Asks the helper chain to drop the entry for one remote's host, then reports
    /// whether anything still answers for it. Also drops the session copy — the button
    /// means "stop using this credential", and leaving one in memory would keep the next
    /// push authenticating after the user believes they removed it.
    pub fn credential_forget(&self, remote: &str) -> Result<CredentialActionDto, ApiError> {
        let handle = self.credential_handle()?;
        let target = self.credential_target(remote)?;
        let key = target.key();
        let scope = self
            .sync
            .credential_helper_inventory()
            .map_err(api_error)?
            .save_scope();
        let username = handle.session_username(&target).unwrap_or_default();
        let payload = credentials::credential_input(
            CredentialOperation::Reject,
            &target,
            // The session copy is the only username we know. A helper keyed on a
            // different username is not matched by this record and will still answer the
            // probe, which is precisely the case `erase_incomplete` exists to report.
            &username,
            "",
        )
        .ok_or_else(|| {
            ApiError::new(
                crate::ports::E_CREDENTIAL_INCOMPLETE,
                "credential.incomplete",
            )
            .with_remote(remote.to_string())
        })?;
        self.sync
            .run_credential_protocol(CredentialOperation::Reject.git_verb(), &payload, scope)
            .map_err(|error| api_error(error).with_remote(remote.to_string()))?;
        handle.release(&target);
        let outcome = match self
            .sync
            .credential_present(&credentials::credential_query(&target), scope)
        {
            Ok(present) => CredentialOutcome::from_probe(present),
            Err(_) => CredentialOutcome::Applied,
        };
        Ok(CredentialActionDto {
            message_key: outcome.erase_message_key().to_string(),
            target: key,
            stored: outcome == CredentialOutcome::Stored,
        })
    }

    // ---- Worktrees (DESIGN.md 2.9.2 "Worktree" / 2.9.8) ----

    /// Installs the worktree lane, once, at open time.
    pub fn attach_worktree(&mut self, lane: Box<dyn crate::ports::GitWorktree>) {
        self.worktree = Some(lane);
    }

    /// The worktree lane, or the honest "this tab cannot manage worktrees".
    ///
    /// A missing lane is never reported as an empty list. An empty list is a positive
    /// claim — "this repository has one working copy" — and acting on it (hiding the
    /// panel, disabling Prune) would be a lie about the user's disk.
    fn worktree_lane(&self) -> Result<&dyn crate::ports::GitWorktree, ApiError> {
        self.worktree.as_deref().ok_or_else(|| {
            ApiError::new(crate::ports::E_WORKTREE_UNAVAILABLE, "worktree.unavailable")
        })
    }

    /// The project root as git spells it, used only for the `current` badge.
    ///
    /// Forward slashes because git prints its paths that way on Windows (measured), and
    /// the comparison ignores case, so this side only has to stop using backslashes.
    fn current_worktree_path(&self) -> String {
        self.root.display().to_string().replace('\\', "/")
    }

    fn worktree_list(&self) -> Result<WorktreeListDto, ApiError> {
        let current_root = self.current_worktree_path();
        let entries = self.worktree_lane()?.list().map_err(api_error)?;
        let prunable = entries.iter().filter(|entry| entry.is_prunable()).count();
        let linked = entries.iter().filter(|entry| !entry.main).count();
        Ok(WorktreeListDto {
            worktrees: entries
                .iter()
                .map(|entry| WorktreeDto::from_entry(entry, &current_root))
                .collect(),
            // `u32` because the count crosses the wire; `usize` would tie the DTO to the
            // host word size for no benefit. A repository cannot hold more worktrees than
            // the filesystem can hold directories, which is well inside `u32`.
            prunable: prunable as u32,
            linked: linked as u32,
        })
    }

    /// Linked working copies of this repository (2.9.2). Read-only and deliberately
    /// *not* trust-gated, for the same two reasons the credential listing is not: the
    /// listing prints paths and ref names that the user already knows, and the panel is
    /// the place where a user decides whether to trust this repository at all — gating
    /// it would hide the evidence.
    pub fn worktrees(&self) -> Result<WorktreeListDto, ApiError> {
        self.worktree_list()
    }

    /// The 2.9.2 panel's dirty column: one status scan per working copy, capped, and
    /// answered for the current row from the snapshot instead of from a scan.
    ///
    /// **Trust-gated, unlike [`Self::worktrees`]**, and the reason is a measurement
    /// rather than a analogy: `git status` is not passive. With a `filter.flt.clean`
    /// driver in the repository's own config and one `*.txt filter=flt` pattern, a status
    /// run on a stat-dirty tree *spawned that driver* — `.tmp/m50-wtdirty/probe6.log`
    /// A2: one invocation and `.git/index` rewritten; A4 (an untracked file present):
    /// four. `--no-optional-locks` suppressed the rewrite but left the filter running
    /// (A5: three invocations), so the flag is not a substitute for the gate. A badge
    /// that runs repository-authored code in restricted mode would be the worst kind of
    /// feature: passive-looking, automatic, and on every repository the user opens. The
    /// panel therefore shows the listing first and fills badges only once the repository
    /// is trusted — which is the same order the rest of restricted mode works in.
    ///
    /// The scan is capped by [`crate::domain::worktree::WORKTREE_DIRTY_SCAN_CAP`] and
    /// the response says how many rows it dropped (`unscanned`), because a missing badge
    /// that reads as "clean" is a lie next to a delete button.
    ///
    /// **Every listed row gets an answer**, including the rows that are deliberately never
    /// scanned, and the answer list is the *only* thing the response carries besides the
    /// over-budget count. Two consequences, both wanted. The panel cannot re-derive the
    /// engine's safety rule ("a row with no working copy must not acquire a clean badge")
    /// from its own row flags, because it never has to — and that rule stays in one language
    /// the wire gate can check. And no aggregate in the reply can drift from the rows it
    /// summarises, because the only aggregate left is `unscanned`, which the row states
    /// cannot express on their own: `not_scanned` also means "the tab has no snapshot yet",
    /// and a footer that blamed the budget for that would be lying about a different thing.
    pub fn worktree_dirties(&self) -> Result<WorktreeDirtiesDto, ApiError> {
        self.ensure_trusted()?;
        let lane = self.worktree_lane()?;
        let entries = lane.list().map_err(api_error)?;
        let plan = crate::domain::worktree::plan_dirty_scan(
            &entries,
            &self.current_worktree_path(),
            crate::domain::worktree::WORKTREE_DIRTY_SCAN_CAP,
        );
        // The current tab's badge comes from the snapshot; `None` means nobody has looked
        // yet, which is "no badge", not "clean". Resolved once — the plan puts that decision
        // on exactly one row, but the answer is one fact about the session either way.
        let snapshot_state = self.current_worktree_dirty();
        let mut dirties = Vec::with_capacity(entries.len());
        // Index-aligned by construction (see `plan_dirty_scan`), so no lookup and no
        // path-matching happens here: the policy is decided once, in the pure planner.
        for (entry, decision) in entries.iter().zip(plan.decisions.iter()) {
            let state = match decision {
                crate::domain::worktree::DirtyRowDecision::NoWorkingCopy => {
                    crate::api::advanced::no_working_copy_state(entry.bare)
                }
                crate::domain::worktree::DirtyRowDecision::FromSnapshot => {
                    snapshot_state.unwrap_or(WorktreeDirtyStateDto::NotScanned)
                }
                crate::domain::worktree::DirtyRowDecision::OverBudget => {
                    WorktreeDirtyStateDto::NotScanned
                }
                crate::domain::worktree::DirtyRowDecision::Scan => {
                    // Two failure kinds, told apart on purpose. `E_NOT_IMPLEMENTED` means
                    // the adapter cannot scan *at all* — a lane characteristic, not a
                    // property of this directory — so it is reported once, as a failed
                    // command, rather than as N identical "unknown" badges that invite the
                    // user to retry a row. Anything else is per-row (a spawn that could not
                    // start, a directory that vanished mid-scan) and must not blank the
                    // other rows' answers.
                    match lane.dirtiness(std::path::Path::new(&entry.path)) {
                        Ok(dirt) => WorktreeDirtyStateDto::from(dirt),
                        Err(error) if error.code == crate::ports::E_NOT_IMPLEMENTED => {
                            return Err(api_error(error))
                        }
                        Err(error) => {
                            tracing::warn!(%error, path = entry.path, "worktree dirty scan failed");
                            WorktreeDirtyStateDto::Unknown
                        }
                    }
                }
            };
            dirties.push(WorktreeDirtyDto {
                path: entry.path.clone(),
                state,
            });
        }
        Ok(WorktreeDirtiesDto {
            dirties,
            unscanned: plan.over_budget() as u32,
        })
    }

    /// The current worktree's badge, read from the changes the tab already shows.
    ///
    /// Deliberately the cache rather than a fresh scan. A snapshot has already been
    /// paid for — either by the open, or by the watcher tick that keeps it current — and
    /// a second, independent answer about the same directory would let the badge and the
    /// Changes list beside it disagree, which is the one inconsistency a user notices
    /// immediately.
    ///
    /// An absent cache is the 「no badge yet」 answer, and it covers every way of not
    /// having looked: a session whose first paint was the skeleton (no scan ran), one
    /// whose first paint came from the disk cache, and one parked by
    /// [`RepoSession::suspend`], which released the scan under it. 4.7 turns the status
    /// engine off at the moment of parking, so a badge drawn afterwards would be a stale
    /// assertion about a directory that may have changed. The shared generation counter
    /// cannot answer this question at all — after a close and reopen it already sits
    /// above zero — which is why the cache, not the counter, is the authority here.
    fn current_worktree_dirty(&self) -> Option<WorktreeDirtyStateDto> {
        let cached = self.changes_cache.as_ref()?;
        Some(if cached.changes.is_empty() {
            WorktreeDirtyStateDto::Clean
        } else {
            WorktreeDirtyStateDto::Dirty
        })
    }

    /// Creates a linked working copy (2.9.2 "Add").
    ///
    /// **Trust-gated, and the reason is measured rather than assumed**: `git worktree
    /// add` runs the `post-checkout` hook. Verified on git 2.56 in this workspace by
    /// putting a `post-checkout` that appends to a log file into `.git/hooks` and
    /// running `worktree add --detach -- <path> HEAD` — the hook ran (rc 0, log line
    /// written). A worktree add is therefore able to execute repository-authored code,
    /// which is precisely what restricted mode exists to stop. An earlier draft of this
    /// comment claimed the opposite; the measurement is the authority.
    ///
    /// Returns the refreshed list (see [`WorktreeMutationDto`]) so the panel never shows
    /// a state it invented.
    pub fn worktree_add(
        &self,
        request: WorktreeAddRequestDto,
    ) -> Result<WorktreeMutationDto, ApiError> {
        self.ensure_trusted()?;
        let shape = request.target.to_shape()?;
        // Resolved through the policy rather than `unwrap_or(true)`: this lane builds its own
        // argv inside `domain::worktree`, so the answer has to be a bool by the time it gets
        // there, and reading it from the same resolver every other lane uses is what keeps a
        // `worktree add` from honouring a different default than the commit next to it.
        let add = crate::domain::worktree::WorktreeAdd {
            path: request.path.as_str(),
            shape,
            run_hooks: self.hook_run(request.run_hooks),
        };
        self.worktree_lane()?
            .add(&add)
            .map_err(|error| api_error(error).with_context(request.path.clone()))?;
        let worktrees = self.worktree_list()?;
        let affected = worktrees
            .worktrees
            .iter()
            .filter(|entry| crate::domain::worktree::same_worktree_path(&entry.path, &request.path))
            .map(|entry| entry.path.clone())
            .collect();
        Ok(WorktreeMutationDto {
            worktrees,
            affected,
        })
    }

    /// Removes one linked working copy (2.9.2 "Remove").
    ///
    /// Not trust-gated, unlike [`RepoSession::worktree_add`]: removal runs no hook (git
    /// has no remove/prune hook), and it is the recovery path for a worktree the user
    /// wants gone *because* the repository turned out to be untrusted. Refusing it in
    /// restricted mode would strand the directory.
    ///
    /// `force` is passed straight through and is never defaulted to true anywhere in the
    /// engine: a forced removal throws away uncommitted work, so the UI must show what
    /// "force" costs before offering it. A *locked* worktree still refuses a single
    /// `--force` (measured, git 2.56) and surfaces as `E_WORKTREE_LOCKED`; unlocking is a
    /// separate confirmed action, not a second checkbox on the delete dialog.
    ///
    /// The engine refuses to remove the main working copy before git is asked. git's own
    /// answer (`'<p>' is a main working tree`) is accurate but is not a state the panel
    /// should ever be able to reach: the row has no Remove control, and this check is
    /// what makes that true even for a stale client or a hand-crafted command.
    pub fn worktree_remove(
        &self,
        path: &str,
        force: bool,
    ) -> Result<WorktreeMutationDto, ApiError> {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return Err(ApiError::new(
                crate::ports::E_WORKTREE_PATH_INVALID,
                "worktree.path_empty",
            ));
        }
        let before = self.worktree_lane()?.list().map_err(api_error)?;
        let target = before
            .iter()
            .find(|entry| crate::domain::worktree::same_worktree_path(&entry.path, trimmed));
        let Some(target) = target else {
            // Refusing here rather than forwarding to git is what lets the panel say
            // "this path is not a registered worktree" instead of forwarding git's
            // `is not a working tree` for a path the user typed by hand — and it
            // guarantees the path in the confirmation dialog is one the listing produced.
            return Err(
                ApiError::new(crate::ports::E_WORKTREE_MISSING, "worktree.not_a_worktree")
                    .with_context(trimmed.to_string()),
            );
        };
        if target.main {
            return Err(
                ApiError::new(crate::ports::E_WORKTREE_IS_MAIN, "worktree.is_main")
                    .with_context(target.path.clone()),
            );
        }
        // git resolves a relative path against *this* repository's root, so a relative
        // value the user typed is legal; forwarding the original string keeps that
        // behaviour instead of inventing a join the engine cannot verify.
        self.worktree_lane()?
            .remove(trimmed, force)
            .map_err(|error| api_error(error).with_context(trimmed.to_string()))?;
        // Read the registry back rather than assume success. Measured on git 2.56: when
        // the directory cannot be deleted (a file inside it is held open — the everyday
        // cause is the user's own shell or editor sitting in that worktree), git has
        // already forgotten the registration and *then* fails with `error: failed to
        // delete '<p>': Permission denied`, leaving an empty directory behind. A single
        // re-list is the only way to know which half happened, so the panel reports what
        // it sees instead of a guessed success.
        let after = self.worktree_lane()?.list().map_err(api_error)?;
        let still_registered = after
            .iter()
            .any(|entry| crate::domain::worktree::same_worktree_path(&entry.path, &target.path));
        let affected = if still_registered {
            Vec::new()
        } else {
            vec![target.path.clone()]
        };
        Ok(WorktreeMutationDto {
            worktrees: self.worktree_list()?,
            affected,
        })
    }

    /// Drops registrations git already considers stale (2.9.2 "Prune").
    ///
    /// Never needs `force`, and the adapter never passes one: prune only forgets records
    /// whose working copy is gone, so there is no work to destroy. A *locked* stale entry
    /// is skipped by git itself, which is why the returned list can be shorter than the
    /// rows marked prunable in the panel.
    pub fn worktree_prune(&self, dry_run: bool) -> Result<WorktreeMutationDto, ApiError> {
        let affected = self.worktree_lane()?.prune(dry_run).map_err(api_error)?;
        Ok(WorktreeMutationDto {
            worktrees: self.worktree_list()?,
            affected,
        })
    }

    fn remote_config(remote: &RemoteDto) -> Result<RemoteConfig, ApiError> {
        let config = RemoteConfig::new(remote.name.as_str(), remote.url.as_str());
        config.validate().map_err(|error| {
            ApiError::new(error.message_key(), error.message_key()).with_context(&remote.name)
        })?;
        Ok(config)
    }

    pub fn add_remote(&mut self, remote: &RemoteDto) -> Result<OkDto, ApiError> {
        let config = Self::remote_config(remote)?;
        self.sync.add_remote(&config).map_err(api_error)?;
        Ok(OkDto::new())
    }

    pub fn remove_remote(&mut self, name: &str) -> Result<OkDto, ApiError> {
        self.sync.remove_remote(name).map_err(api_error)?;
        Ok(OkDto::new())
    }

    pub fn set_remote_url(&mut self, name: &str, url: &str) -> Result<OkDto, ApiError> {
        let config = RemoteConfig::new(name, url);
        config.validate().map_err(|error| {
            ApiError::new(error.message_key(), error.message_key()).with_context(name)
        })?;
        self.sync.set_remote_url(name, url).map_err(api_error)?;
        Ok(OkDto::new())
    }

    pub fn rename_remote(&mut self, old: &str, new: &str) -> Result<OkDto, ApiError> {
        validate_ref_name(new).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(new)
        })?;
        self.sync.rename_remote(old, new).map_err(api_error)?;
        Ok(OkDto::new())
    }

    /// Fetches one remote, or every remote when `remote` is `None`. One spawn per remote,
    /// so there is no fraction to report and the task center leaves the bar indeterminate
    /// rather than inventing one; use [`Self::fetch_all`] when the user should see progress.
    pub fn fetch(&mut self, remote: Option<&str>) -> Result<FetchResultDto, ApiError> {
        let outcome = self.sync.fetch(remote).map_err(api_error)?;
        Ok(FetchResultDto::new(
            self.snapshot()?,
            outcome,
            remote.is_none(),
        ))
    }

    /// Completes a shallow clone (DESIGN.md 2.10.4 「浅克隆缺对象 → Fetch
    /// --unshallow」), reported through the same DTO as a fetch because the user-
    /// visible question is identical: which remotes actually answered.
    ///
    /// `all_remotes` is `false` by construction, not by omission — an unshallow
    /// contacts exactly one remote (see [`crate::ports::GitSync::unshallow`]), and
    /// passing `true` would let a single-server download render under the "every
    /// remote" summary wording.
    pub fn unshallow(&mut self, remote: Option<&str>) -> Result<FetchResultDto, ApiError> {
        let outcome = self.sync.unshallow(remote).map_err(api_error)?;
        Ok(FetchResultDto::new(self.snapshot()?, outcome, false))
    }

    /// "Fetch all remotes", with the per-remote breakdown and a completion fraction
    /// reported before each remote is contacted.
    ///
    /// The fraction is the *started* count, not the finished one: reporting "4 of 4" while
    /// the last remote is still answering claims work that has not happened, and a bar
    /// that jumps to 100% and then sits there for a minute is worse than one that stops at
    /// 75%.
    pub fn fetch_all(
        &mut self,
        progress: Option<&dyn Fn(f32)>,
    ) -> Result<FetchResultDto, ApiError> {
        // The port counts remotes; the job bar wants a fraction. The conversion lives here,
        // at the boundary, so the adapter stays free of UI-shaped numbers and the job stays
        // free of what a "remote" is.
        let bridge = progress.map(|report| {
            move |index: usize, total: usize, _name: &str| {
                // The adapter calls back once per remote of a non-empty list, so `total` is
                // never 0 here; the guard keeps a future caller from dividing by zero
                // instead of trusting that.
                if total == 0 {
                    report(0.0);
                } else {
                    report(index as f32 / total as f32);
                }
            }
        });
        let outcome = self
            .sync
            .fetch_all(
                bridge
                    .as_ref()
                    .map(|report| report as crate::ports::RemoteProgressFn<'_>),
            )
            .map_err(api_error)?;
        Ok(FetchResultDto::new(self.snapshot()?, outcome, true))
    }

    /// Refuse an update while another operation is paused (DESIGN.md 2.10.4 「预检失败 →
    /// 不发命令」, 2.10.4 「操作进行中」).
    ///
    /// Every strategy is refused, including the two git would sometimes let through. The
    /// measurements (git 2.56.0.windows.2, `.tmp/pullprobe-1212/probe8.log`, `probe9.log`,
    /// `probe7.log`) are why the guard cannot be narrowed to the strategy that looks
    /// dangerous:
    ///
    /// * A merge pull with an explicit remote + branch **ran to completion on top of a
    ///   paused interactive rebase** (probe9 Y1: rc 0, "Merge made by the 'ort'
    ///   strategy", merge commit written) while `.git/rebase-merge/` was still on disk —
    ///   the app kept reporting 「正在变基」 while the commits the sequencer was about to
    ///   replay had moved underneath it. The Update Project dialog always sends the
    ///   explicit form, so this is the shape the product actually produces.
    /// * `git reset --hard <remote>/<branch>` (the Reset strategy) succeeded against a
    ///   paused merge holding an already-resolved, staged conflict and cleared
    ///   `MERGE_HEAD`/`MERGE_MSG`/`AUTO_MERGE` — the user's resolution gone with rc 0
    ///   (probe7 R1). Against a paused rebase it moved HEAD and left the sequencer
    ///   directory stranded with its own `REBASE_HEAD` (probe7 R2, probe9 Y5).
    ///
    /// For the states git *does* refuse, this guard is what makes the answer uniform: it
    /// fires before any command is sent (DESIGN.md 2.10.4 「预检失败 → 不发命令」) and
    /// refuses with the copy that names the paused operation, instead of git's sentence
    /// which blames the user's own work for a pause they did not cause — measured on a
    /// `revert --no-commit` pause: a merge pull answered "Your local changes to the
    /// following files would be overwritten by merge" after already fetching, and
    /// `--ff-only` answered "Diverging branches can't be fast-forwarded" (probe8 X4,
    /// probe9 Y3). Neither names the revert; both read as a topology or hygiene problem
    /// the user would then go and "fix" by discarding the half-finished revert.
    ///
    /// Reuses the classifier's key and code rather than minting pull-specific ones — the
    /// same reasoning as [`crate::domain::history::RewriteRefusal::message_key`]: a second
    /// sentence for one state drifts the moment one of the two names an operation the
    /// other forgets, and [`crate::ports::E_OPERATION_IN_PROGRESS`] is the code the
    /// failure dialog already pairs with 「继续·中止」, which is the only correct action
    /// here (2.10.4 「可执行动作」). Which operation is paused is not quoted: the generic
    /// error path renders no interpolation, and the operation status view the recovery
    /// opens already names it.
    fn ensure_pull_not_blocked(&self) -> Result<(), ApiError> {
        let state = self.operation_state()?;
        if !state.blocked {
            return Ok(());
        }
        Err(ApiError::new(
            crate::ports::E_OPERATION_IN_PROGRESS,
            "error.operation_in_progress",
        )
        .with_recovery(RecoveryDto::from(Recovery::OpenOperationStatus)))
    }

    /// Capture the readings an inbound run will be measured against (DESIGN.md 2.10.1
    /// 「已自动合并 N 个文件」「自动合并 3，冲突 2」).
    ///
    /// Both fields have to be taken *before* the command is sent, because afterwards the
    /// two facts the report has to separate are unseparable. The result index also holds
    /// work the user had staged before the run started — measured, probe10 Z6 in
    /// `.tmp/pullprobe-1212/probe10.log` listed `my-staged.txt` beside the two inbound
    /// files — and the commit pair only exists if HEAD is known to have been somewhere
    /// else first. Nothing after the fact distinguishes "the merge staged this" from
    /// "you staged this and the merge happened to leave it alone".
    ///
    /// Called before the command and — in Update Project — before the park, so the set
    /// describes what the *user* had staged rather than what the stash left behind.
    /// Over-inclusive in that direction is harmless: a path subtracted later is one the
    /// user already had, and git refuses to merge through a staged path an inbound commit
    /// also touches (probe10 Z10: rc 1, "Your local changes to the following files would
    /// be overwritten by merge"), so the exclusion can never swallow a file the run
    /// actually merged.
    fn probe_merge(&self, strategy: PullStrategy) -> Result<MergeProbe, ApiError> {
        Ok(MergeProbe {
            strategy,
            head_before: self.head()?.map(|info| info.id),
            staged_before: self
                .write
                .staged_changes()
                .map_err(api_error)?
                .into_iter()
                .map(|change| change.path)
                .collect(),
        })
    }

    /// What the run that follows a [`probe_merge`](Self::probe_merge) merged.
    ///
    /// `None` means the engine could not answer, which is a different sentence from
    /// `Some(0)`: the second lets the summary say nothing arrived, the first must print no
    /// number at all. The rule that decides it is the one [`crate::api::ChangeDto::additions`]
    /// states for line counts — a missing number renders nothing, never a confident zero —
    /// applied to a leg that is load-bearing rather than decorative: the commit→commit read
    /// is the *only* thing that speaks on a clean merge (probe10 Z1, Z2 and Z7 all left the
    /// result index empty), so reporting that leg's failure as 0 would print 「自动合并 0」
    /// for the most common update there is.
    ///
    /// It therefore never returns `Err`. Every read it makes happens *after* the update has
    /// already landed, and a summary line that cannot be counted is not worth a red
    /// "update failed" toast for an update that happened — the same split that makes a
    /// failed restore a flag on a success payload
    /// ([`UpdateResultDto::stash_error`]) instead of an error. The cause goes to the log.
    ///
    /// Callers must invoke this **before** restoring parked work: `stash pop` restages the
    /// user's own files, and the index leg cannot tell those from merged ones.
    fn tally_merge(&self, probe: &MergeProbe) -> Option<MergeTally> {
        if !probe.strategy.merges_files() {
            // Nothing was merged, so there is nothing to read: the Reset strategy's commit
            // diff lists the local commit it just discarded, and reading it to "confirm"
            // the zero is how a discarded file becomes an inbound one.
            return Some(MergeTally::NOTHING);
        }
        let head_after = match self.head() {
            Ok(info) => info.map(|info| info.id),
            Err(error) => {
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "could not read HEAD after a pull; withholding the merge count"
                );
                return None;
            }
        };
        let pair = match (probe.head_before, head_after) {
            (Some(before), Some(after)) if before != after => Some((before, after)),
            // Unborn on either side, or HEAD unmoved: no commit pair exists, so the index
            // leg carries the whole answer (Z3, Z6, Z9).
            _ => None,
        };
        let commit_diff = match pair {
            None => Vec::new(),
            Some((before, after)) => {
                match self.read_with_fallback(|read| read.changed_files_between(before, after)) {
                    Ok(files) => files.into_iter().map(|file| file.path).collect(),
                    Err(error) => {
                        tracing::warn!(
                            code = %error.code,
                            key = %error.message_key,
                            "could not read the commit diff of a pull; withholding the merge count"
                        );
                        return None;
                    }
                }
            }
        };
        let changes = match self.merged_changes() {
            Ok(changes) => changes,
            Err(error) => {
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "could not read the result index after a pull; withholding the merge count"
                );
                return None;
            }
        };
        let staged_after: Vec<RepoPath> = changes
            .iter()
            .filter(|change| change.stage == Stage::Staged)
            .map(|change| change.path.clone())
            .collect();
        // Every path git leaves unmerged *now*, not only the ones this run conflicted. A
        // path that is conflicted at read time cannot honestly be called auto-merged
        // whatever put it there, and the two readings differ only when a pre-existing
        // conflict sits on a path HEAD moved — where the stricter one is the only reading
        // that cannot print 「自动合并」 for a file the user still has to resolve.
        let conflicts: BTreeSet<RepoPath> = changes
            .iter()
            .filter(|change| change.kind == ChangeKind::Conflict)
            .map(|change| change.path.clone())
            .collect();
        Some(merge_tally(MergeInputs {
            staged_before: &probe.staged_before,
            staged_after: &staged_after,
            commit_diff: &commit_diff,
            head_before: probe.head_before,
            head_after,
            conflicts: &conflicts,
            strategy: probe.strategy,
        }))
    }

    /// Whether the repository is sitting on an unfinished merge right now.
    ///
    /// Read through the same flags the conflict banner is built from (the idiom
    /// [`Self::drop_commit_paths`] documents: after a write that can park an operation and
    /// still return `Ok`, the only honest source for "is it still live" is the same read
    /// the banner will use). Called after an inbound run, where it answers a question the
    /// rest of the result cannot: MERGE_HEAD is what distinguishes the merge the user asked
    /// to review before committing from the one that committed.
    ///
    /// A read failure is reported as `false`, the rule [`Self::tally_merge`] gives for a
    /// count it cannot produce — the update landed, and the sentence this payload carried
    /// before the flag existed stays the fallback. The claim is not weakened by that: an
    /// inbound run only reaches this read past [`Self::ensure_pull_not_blocked`], so a
    /// `true` here is this run's merge and never one the repository already had.
    fn merge_left_pending(&self) -> bool {
        self.read_with_fallback(|read| read.operation_flags())
            .map(|flags| flags.merge_head)
            .unwrap_or(false)
    }

    pub fn pull(
        &mut self,
        options: PullOptionsDto,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<PullResultDto, ApiError> {
        let options: crate::domain::sync::PullOptions = options.into();
        options
            .validate()
            .map_err(|error| ApiError::new("pull.invalid_options", error.message_key()))?;
        self.ensure_pull_not_blocked()?;
        let probe = self.probe_merge(options.strategy)?;
        let tip_ref = self.sync.pull(options, remote, branch).map_err(api_error)?;
        // Before the snapshot, and for no reason other than that the snapshot may fail:
        // the count describes the run, and a repository whose panel could not be rendered
        // still had a run worth reporting.
        let tally = self.tally_merge(&probe);
        let incoming = self.incoming_range(probe.head_before, tip_ref.as_deref());
        let merge_pending = self.merge_left_pending();
        let snapshot = self.snapshot()?;
        Ok(PullResultDto {
            conflicts: snapshot.status.conflicted,
            auto_merge: tally.as_ref().map(AutoMergeDto::from),
            incoming,
            merge_pending,
            snapshot,
        })
    }

    /// The commit range an inbound run brought in, or `None` when nothing can be claimed
    /// about it — which renders no strip rather than a zero (the rule
    /// [`crate::domain::sync::IncomingRange::new`] enumerates, and the reason it is a range:
    /// 「查看」 opens the same two revisions in the compare dialog, so the number in the
    /// strip and the list behind it cannot disagree).
    ///
    /// `tip_ref` is whatever [`crate::ports::GitSync::pull`] named; resolving it here rather
    /// than in the lane keeps the sync lane free of read-lane calls (it is a *sync* port,
    /// and the gix read lane answers `rev_parse` while the CLI lane answers
    /// `divergence_of`, so both halves need the session's per-method fallback). A ref that
    /// no longer resolves is the same absence: between the run and this read the user can
    /// force-push or gc, and "no summary" beats a range anchored on a moved ref.
    ///
    /// Every read failure collapses to `None` for the reason [`Self::tally_merge`] gives:
    /// the update already landed, and a summary line that cannot be counted is not worth a
    /// failure toast for a command that succeeded.
    fn incoming_range(&self, base: Option<Oid>, tip_ref: Option<&str>) -> Option<IncomingRangeDto> {
        let tip = match tip_ref {
            Some(spec) => match self.read_with_fallback(|read| read.rev_parse(spec)) {
                Ok(Some(oid)) => Some(oid),
                // `Ok(None)` is git's "no such ref"; an `Err` is an unreadable repository.
                // Neither supports a claim about what arrived.
                Ok(None) => None,
                Err(error) => {
                    tracing::warn!(
                        code = %error.code,
                        key = %error.message_key,
                        "could not resolve the integrated ref; withholding the incoming summary"
                    );
                    None
                }
            },
            None => None,
        };
        let range = crate::domain::sync::IncomingRange::new(base, tip)?;
        let count = match self.read_with_fallback(|read| read.divergence_of(range.base, range.tip))
        {
            Ok(divergence) => divergence.behind,
            Err(error) => {
                // The endpoints are known and distinct, so the strip *could* render a
                // number-less sentence. It does not: :387's line is a count sentence
                // (「incoming 摘要」), and a heading that says commits arrived without saying
                // how many is the confident-zero mistake wearing a different costume.
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "could not count the incoming range; withholding the summary"
                );
                return None;
            }
        };
        // Distinct endpoints do not imply commits arrived. `tip` an ancestor of `base`
        // — which is what `git pull --ff-only` on an already-ahead branch cannot do but a
        // `--reset` to an older remote tip, or a `pull` of a rewound branch, does
        // exactly — has an inbound count of 0, and the summary's whole subject is "what
        // came in". Rendering it would print the confident zero D34 forbids *and*
        // describe a run that discarded commits as one that received them, which is the
        // worse of the two: the user would look for commits that were in fact dropped.
        // The zero is also why the strip needs no empty-state copy of its own.
        if count == 0 {
            return None;
        }
        Some(IncomingRangeDto::new(
            &range,
            count,
            tip_ref.map(str::to_string),
        ))
    }

    /// What the Update Project dialog opens with (DESIGN.md 2.9.7, 2.9.7).
    ///
    /// Read-only in the git sense: the prune half runs as a dry run, so the dialog can
    /// show its counts and refusal reasons before the user consents to anything. It is
    /// not cheap though — the dry run contacts the remote — and it deliberately does
    /// not ride a job row, because the task center would fill with one entry per dialog
    /// opening. The heavy, stoppable half is the update itself.
    ///
    /// `protected` is injected rather than read here for the layering rule the other
    /// guards follow: the protected list is settings, and the session does not own
    /// settings. The router answers with the snapshot it took at click time
    /// ([`super::router::Router::protected_scope`]), which is also what keeps a settings
    /// save during the dialog from changing what the update then deletes.
    pub fn update_preview(
        &mut self,
        protected: &ProtectedScope,
    ) -> Result<UpdatePreviewResultDto, ApiError> {
        let is_protected = |branch: &str| protected.is_protected(branch);
        // Prune (dry run) *before* the listing, never after. Measured
        // (`.tmp/updateprobe-1210b/logs/q1d.log`, `q3b.log`): while the stale
        // remote-tracking ref still exists, `%(upstream:track)` prints an empty
        // bracket, not `[gone]` — the prune is what creates the gone state. So the
        // listing alone can only see the branches an *earlier* fetch had already
        // pruned, and [`update::select_cleanup_candidates`] closes the gap by
        // predicting from this report.
        let (would_prune, prune_error) = match self.sync.remote_prune(None, true) {
            Ok(refs) => (refs, None),
            Err(error) => {
                // Offline, refused credential, unreachable host. An empty stdout is
                // byte-identical to "nothing is stale" (measured, `q2c.log`: 0 bytes,
                // exit 0), so the refusal has to travel with the empty list or the
                // dialog tells a user who cannot reach the network that their
                // repository has nothing to clean — and then the update deletes
                // branches they were never shown.
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "update preview could not ask git which remote refs are stale"
                );
                (Vec::new(), Some(update::PRUNE_UNAVAILABLE.to_string()))
            }
        };
        let rows = self.sync.list_branch_tracking().map_err(api_error)?;
        let current = self.head()?.and_then(|head| head.branch);
        let candidates = update::select_cleanup_candidates(
            &rows,
            &would_prune,
            current.as_deref(),
            is_protected,
        );
        let changes = self.merged_changes()?;
        let summary = StatusSummary::from_changes(&changes);
        // Only tracked work is ever parked, so that is the number the checkbox is
        // labelled with; the untracked half gets its own line in the dialog instead of
        // being folded into a total the stash will not honour.
        let parked = summary
            .total
            .saturating_sub(summary.untracked)
            .saturating_sub(summary.conflicted);
        let preview = update::UpdatePreviewDto {
            will_stash: parked > 0,
            local_changes: parked as u32,
            untracked: summary.untracked as u32,
            candidates,
            would_prune,
            prune_error,
            candidate_total: 0,
            truncated: false,
        }
        .with_candidate_cap();
        Ok(UpdatePreviewResultDto {
            snapshot: self.snapshot()?,
            preview,
        })
    }

    /// Update Project proper: park, pull, restore, then the branch cleanup
    /// (DESIGN.md 2.9.7 「merge / rebase / 是否 stash 本地变更 / 是否清理已删除分支」).
    ///
    /// The four steps are one command because their *order* is the safety property and
    /// the shell must not be able to re-sequence them: parking after the pull would
    /// park the merged result, and cleaning before the restore would churn through
    /// deletes while the user's uncommitted work still sits in the stash. Restoring
    /// before cleaning is the deliberate choice for that reason — the moment the network
    /// half ends, the work goes back where the user can see it, and only then does the
    /// housekeeping run (which is the part Stop is allowed to cut short).
    ///
    /// Failures split by what is at risk, not by which call failed:
    /// a failed pull with the work restored reports the pull's own classified error (the
    /// repository is exactly as it was, so git's sentence and git's recovery are the
    /// right ones); a failed pull whose restore also failed reports where the work is,
    /// because that is the fact the user has to act on; and a landed update whose
    /// restore failed is *not* an error at all — see [`UpdateResultDto::stash_error`].
    pub fn update_project(
        &mut self,
        options: UpdateOptionsDto,
        remote: Option<&str>,
        branch: Option<&str>,
        protected: &ProtectedScope,
    ) -> Result<UpdateResultDto, ApiError> {
        let pull: crate::domain::sync::PullOptions = options.pull.into();
        // Validated here rather than left to the lane so a contradictory option set
        // (ff_only with no_ff) fails before anything is parked — the park is the only
        // irreversible-ish step in the sequence and it must never be paid for a typo.
        pull.validate()
            .map_err(|error| ApiError::new("pull.invalid_options", error.message_key()))?;
        // Before the park, not after: stashing does not defuse a paused operation, it
        // silently does nothing. Measured on a paused interactive rebase, `git stash push
        // -u` answered "No local changes to save" and created no entry (probe9 Y6 in
        // `.tmp/pullprobe-1212/probe9.log`), so a park-first ordering would report
        // 「已暂存」 for a stash that does not exist and then run the pull anyway.
        self.ensure_pull_not_blocked()?;
        self.ensure_update_resets_nothing(&pull, protected)?;
        // Read before the park: the park rewrites the index, and the pre-run staged set is
        // only meaningful as *the user's* staged set.
        let probe = self.probe_merge(pull.strategy)?;
        let is_protected = |name: &str| protected.is_protected(name);
        let parked = if options.stash_changes {
            let origin = self.stash_branch_label()?;
            self.park_local_changes(&update::update_stash_message(&origin))?
        } else {
            None
        };
        let tip_ref = match self.sync.pull(pull, remote, branch).map_err(api_error) {
            Ok(tip_ref) => tip_ref,
            Err(error) => {
                let selector = parked.clone();
                if let Err(restore) = self.restore_parked(selector.as_deref()) {
                    // Two failures at once. Both are logged: the pull failure explains why
                    // the update did not happen, and the restore failure is the one the user
                    // can still act on — the update will fail the same way again while the
                    // parked work sits in the stash.
                    tracing::warn!(
                        pull_code = %error.code,
                        pull_key = %error.message_key,
                        restore_code = %restore.code,
                        restore_key = %restore.message_key,
                        "update project failed and left the parked work in the stash"
                    );
                    let selector = selector.unwrap_or_default();
                    return Err(self.with_restore_recovery(update_restore_error(
                        UpdateFailure::Pull,
                        error.message_key.as_str(),
                        &selector,
                    )));
                }
                return Err(error);
            }
        };
        // Read while the index still holds only what the merge left in it. The restore
        // below restages the user's own files, and the index leg cannot tell those from
        // merged ones — the count would grow by however much work was parked.
        let tally = self.tally_merge(&probe);
        // Resolved here rather than after the cleanup for the same reason the tally is read
        // early: the two reads describe the run, and the work that follows is allowed to
        // change the repository (cleanup prunes and deletes) and to be cut short by Stop.
        let incoming = self.incoming_range(probe.head_before, tip_ref.as_deref());
        // Read before the restore, for the reason the two lines above give: the flag is about
        // the *inbound* half, and `stash pop` can itself conflict (the restore leg reports
        // that through `restore_conflicts`) — sampling afterwards would fold the two into one
        // claim and let a restore conflict be reported as a merge this run never started.
        let merge_pending = self.merge_left_pending();
        let restore = self.restore_parked(parked.as_deref());
        let (restore_conflicts, restore_error) = match restore {
            Ok(paths) => (paths, None),
            Err(error) => {
                // The update landed: refs moved, the cleanup report below is real, and
                // the work is safe in a named entry. Reporting that as a command failure
                // would deny all three (and skip the undo record for refs that moved), so
                // it is a flag plus the same error the failure leg would have carried.
                (Vec::new(), Some(self.with_restore_recovery(error)))
            }
        };
        let cleanup = match options.clean {
            UpdateCleanModeDto::Off => None,
            UpdateCleanModeDto::AllGone { except } => {
                let report = self.update_cleanup(&except, &is_protected)?;
                // "Nothing to do" and "the tool could not look" are different sentences;
                // only the first is worth a section in the summary.
                (!report.is_noop()).then_some(report)
            }
        };
        let snapshot = self.snapshot()?;
        Ok(UpdateResultDto {
            conflicts: snapshot.status.conflicted,
            auto_merge: tally.as_ref().map(AutoMergeDto::from),
            incoming,
            merge_pending,
            stashed: parked.is_some(),
            stash_failed: restore_error.is_some(),
            stash_error: restore_error,
            // Conflicts the *inbound* merge left behind are already counted in
            // `conflicts`; only the paths this restore turned conflicted belong here.
            restore_conflicts,
            cleanup,
            snapshot,
        })
    }

    /// The protected-branch guard of an Update Project, run before anything is parked.
    ///
    /// Only the Reset strategy is refused, and only for the branch the reset moves.
    /// Both halves of that scope are deliberate:
    ///
    /// * **Merge and Rebase are left alone** (2.10.4 受保护分支, D40). A merge pull
    ///   appends, and an append cannot displace history the branch already had. A
    ///   rebase pull does rewrite commits, but the commits it rewrites are the local
    ///   ones that were never integrated — and the step that could actually destroy
    ///   shared history is the force-push afterwards, which *is* guarded
    ///   ([`super::router::Router::push`] → [`super::router::Router::ensure_branch_writable`]).
    ///   Refusing the pull would mean a repository that protects `main` — the shipped
    ///   default list — cannot `git pull --rebase` on it at all, which is a larger loss
    ///   than the risk it prevents.
    /// * **Reset is `git reset --hard <remote>/<branch>`** (adapters/cli.rs
    ///   `pull_reset`), so it moves the checked-out branch backwards by whatever the
    ///   remote does not have, and no force-push is needed to make the loss permanent.
    ///   That is the definition of what protection exists to stop. The `branch` the user
    ///   named in the dialog is the *source* of the reset, never its destination — the
    ///   destination is always HEAD's branch, which is why HEAD is what gets looked up.
    ///
    /// Detached HEAD answers "free": no branch ref moves, so there is no protected
    /// history to lose, and the lane's own
    /// [`crate::ports::E_INVALID_ARGS`]/`pull.no_current_branch` refusal still fires when
    /// the user did not name a branch to reset onto.
    ///
    /// The refusal carries the generic protection code (`branch.protected`, so any
    /// surface that special-cases protection still recognises it) with the update's own
    /// message key, because the fix is different: not "pick another branch" but "pick
    /// another strategy". No recovery arm is attached for the same reason —
    /// `PullThenRetry` would re-run the retry through the repository's update strategy
    /// and then re-run *this* command with the user's chosen Reset, i.e. loop (2.10.4
    /// 「可执行动作」: an arm that cannot succeed is worse than none).
    fn ensure_update_resets_nothing(
        &self,
        pull: &PullOptions,
        scope: &ProtectedScope,
    ) -> Result<(), ApiError> {
        if !matches!(pull.strategy, PullStrategy::Reset) {
            return Ok(());
        }
        let Some(branch) = self.head()?.and_then(|head| head.branch) else {
            return Ok(());
        };
        match scope.refusal(&branch) {
            Some(refusal) => Err(ApiError::new(
                "branch.protected",
                "sync.update.protected_refused",
            )
            .with_context(refusal.render())),
            None => Ok(()),
        }
    }

    /// Bring parked work back and report the paths the apply turned conflicted.
    ///
    /// `pop` (drop the entry on success) rather than `apply`: an entry this command
    /// created and successfully reapplied is not something the user should find in the
    /// stash list tomorrow. When the apply fails git keeps the entry (measured, see
    /// [`crate::domain::checkout`]'s restore notes), which is why a failure here is
    /// always reportable as "your work is in <selector>".
    fn restore_parked(&mut self, selector: Option<&str>) -> Result<Vec<String>, ApiError> {
        let Some(selector) = selector else {
            return Ok(Vec::new());
        };
        // Never attempt the pop across an unmerged index. Measured (git 2.56.0.windows.2,
        // `.tmp/updc`): with `MERGE_HEAD` present and one unmerged path, `git stash pop`
        // answers `error: could not write index` plus `<path>: needs merge`, exit 128, and
        // applies nothing — so the attempt cannot change the outcome, and its text sends
        // the user looking for a disk problem when the blocker is the merge they have to
        // finish. Refusing here turns that into the sentence 「resolve the conflict, your
        // work is still parked」 plus the jump to the conflict view
        // ([`Self::with_restore_recovery`]). A live sequencer *without* conflicts is not
        // refused: git accepts the pop there, and an unverified guess about it would only
        // strand work the tool promised to bring back.
        if self.operation_state()?.conflicts {
            return Err(update_restore_error(
                UpdateFailure::Restore,
                "gitop.conflict_blocked",
                selector,
            ));
        }
        let before = conflict_paths(&self.merged_changes()?);
        self.write.stash_apply(selector, true).map_err(|error| {
            let error = api_error(error);
            if error.code == crate::ports::E_STASH_RESTORE_PARTIAL {
                // Same reason as `restore_conflict_error`: every `UpdateFailure::Restore`
                // sentence promises the parked work is still in the stash, and after a
                // partial restore the tracked half is in the worktree instead. The
                // update has landed by this point, so the honest sentence about the
                // half-restored entry is the one the user needs. The caller still wraps
                // it in `with_restore_recovery`, which answers `NoSafeAction` here —
                // correct, because the two-step fix is something the user performs in
                // their own folder, not an action the engine can offer.
                tracing::warn!(
                    cause = %error.message_key,
                    selector,
                    "update left the parked work half-restored"
                );
                return error;
            }
            update_restore_error(UpdateFailure::Restore, &error.message_key, selector)
        })?;
        Ok(conflict_paths(&self.merged_changes()?)
            .into_iter()
            .filter(|path| !before.contains(path))
            .collect())
    }

    /// Picks the recovery for "the parked work is still in the stash".
    ///
    /// Tested against the repository rather than assumed: when the worktree really is
    /// conflicted the fix lives in the conflict view, and that jump is the useful
    /// button. When a sequencer is paused without conflicts the fix is the same jump
    /// one step earlier — the operation status view, where 「继续·中止」 lives
    /// (2.10.4 「操作进行中」). When neither is true the failure was something else
    /// entirely (an untracked collision, a vanished entry) and no button is honest, so
    /// the dialog gets the explicit 「没有安全的自动动作」 arm rather than a retry that
    /// repeats the same refusal (2.10.4 「可执行动作」).
    fn with_restore_recovery(&self, error: ApiError) -> ApiError {
        let recovery = match self.operation_state() {
            Ok(state) if state.conflicts => Recovery::OpenConflictResolution,
            Ok(state) if state.blocked => Recovery::OpenOperationStatus,
            _ => Recovery::NoSafeAction,
        };
        error.with_recovery(RecoveryDto::from(recovery))
    }

    /// The cleanup half: prune for real, re-derive the candidates, delete what the
    /// plan allows, and report every branch either way (DESIGN.md 2.9.7 「清理已删除分支」).
    ///
    /// The candidate list is recomputed here instead of being taken from the preview:
    /// the preview and this run are separate dispatches, the settings and the checked-out
    /// branch can both have changed in between, and a delete must never act on advice
    /// that is one dialog old. [`update::plan_cleanup`] documents the refusal order.
    ///
    /// Never fails the command. By the time this runs the update has landed, so a prune
    /// that cannot reach the network becomes [`UpdateCleanupDto::prune_error`] — a red
    /// toast for a successful update is the worse of the two lies available.
    fn update_cleanup(
        &mut self,
        except: &[String],
        protected: &impl Fn(&str) -> bool,
    ) -> Result<UpdateCleanupDto, ApiError> {
        let pruned = match self.sync.remote_prune(None, false) {
            Ok(refs) => refs,
            Err(error) => {
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "update cleanup could not prune stale remote refs"
                );
                return Ok(UpdateCleanupDto {
                    deleted: Vec::new(),
                    skipped: Vec::new(),
                    pruned: Vec::new(),
                    newly_gone: Vec::new(),
                    prune_error: Some(update::PRUNE_UNAVAILABLE.to_string()),
                });
            }
        };
        let rows = self.sync.list_branch_tracking().map_err(api_error)?;
        let current = self.head()?.and_then(|head| head.branch);
        let candidates =
            update::select_cleanup_candidates(&rows, &pruned, current.as_deref(), protected);
        let newly_gone = update::split_newly_gone(&candidates, &pruned);
        let plan = update::plan_cleanup(&candidates, except);
        let mut deleted = Vec::new();
        let mut skipped = plan.skipped;
        let deletes = plan.deletes;
        let planned = deletes.len();
        for candidate in deletes {
            // Stop means stop *deleting*. It does not mean "leave the parked work in the
            // stash" — that is why the restore ran before this loop.
            if self.cancel_requested() {
                tracing::info!(
                    remaining = planned - deleted.len(),
                    "update cleanup stopped by the user"
                );
                break;
            }
            let upstream = (!candidate.upstream.is_empty()).then(|| candidate.upstream.clone());
            match self.write.delete_branch(&candidate.branch, false) {
                Ok(()) => deleted.push(candidate.branch),
                Err(error) => {
                    // `-d`, never `-D`: "not fully merged" is git's answer for a branch
                    // whose work was never integrated, and an option the user never
                    // chose cannot destroy it. The refusal keeps git's own message key so
                    // the two very different fixes (integrate it vs. it is checked out in
                    // another worktree) stay distinguishable.
                    skipped.push(UpdateCleanupEntryDto {
                        branch: candidate.branch,
                        upstream,
                        skip: Some(UpdateCleanupSkipDto::DeleteFailed {
                            reason: error.message_key.to_string(),
                        }),
                    });
                }
            }
        }
        Ok(UpdateCleanupDto {
            deleted,
            skipped,
            pruned,
            newly_gone,
            prune_error: None,
        })
    }

    /// Force-push target checks happen in the router (protected branches).
    pub fn push(&mut self, options: PushOptionsDto) -> Result<PushResultDto, ApiError> {
        validate_ref_name(&options.branch).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(&options.branch)
        })?;
        // The target is a branch name typed into the dialog: trim it, then apply
        // the same gate the local branch gets. An empty target is an error rather
        // than "use the default": `None` is the only spelling of "no target".
        let remote_branch = options.remote_branch.as_deref().map(str::trim);
        if let Some(target) = remote_branch {
            validate_ref_name(target).map_err(|error| {
                ApiError::new("refname.invalid", error.message_key()).with_context(target)
            })?;
        }
        let tags = options.tags.into();
        if options.up_to_here.is_some() && !matches!(tags, crate::ports::TagPushMode::None) {
            return Err(ApiError::new(
                "push.unsupported_combo",
                "push.unsupported_combo",
            ));
        }
        let pushed = match &options.up_to_here {
            Some(commit) => {
                let commit = Oid::from_hex(commit).map_err(|_| ApiError::invalid_oid(commit))?;
                self.sync.push_commit(
                    options.remote.as_deref(),
                    commit,
                    &options.branch,
                    options.force_with_lease,
                    remote_branch,
                )
            }
            None => self.sync.push_with(
                &options.branch,
                options.remote.as_deref(),
                options.set_upstream,
                options.force_with_lease,
                tags,
                remote_branch,
            ),
        };
        match pushed {
            Ok(report) => Ok(match report.outcome {
                PushOutcome::Pushed => PushResultDto {
                    push: PushStatusDto::Pushed,
                    push_hint: None,
                    push_error: None,
                },
                PushOutcome::NoUpstream { remote, branch } => PushResultDto {
                    push: PushStatusDto::SkippedNoUpstream,
                    push_hint: Some(PushHintDto { remote, branch }),
                    push_error: None,
                },
            }),
            Err(error) => Ok(PushResultDto {
                push: PushStatusDto::Failed,
                push_hint: None,
                push_error: Some(error.into()),
            }),
        }
    }

    fn head_oid(&self) -> Result<Oid, ApiError> {
        self.head()?
            .map(|info| info.id)
            .ok_or_else(|| ApiError::new("repo.unborn", "repo.unborn"))
    }

    fn target_oid(&self, value: Option<&str>) -> Result<Oid, ApiError> {
        match value {
            Some(value) => Oid::from_hex(value).map_err(|_| ApiError::invalid_oid(value)),
            None => self.head_oid(),
        }
    }

    pub fn create_branch(
        &mut self,
        name: &str,
        at: Option<&str>,
        checkout: bool,
    ) -> Result<Snapshot, ApiError> {
        validate_ref_name(name).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(name)
        })?;
        let target = self.target_oid(at)?;
        self.write
            .create_branch(name, target, checkout)
            .map_err(api_error)?;
        if checkout {
            self.refresh_checked_out_branch(name)?;
        }
        self.snapshot()
    }

    fn refresh_checked_out_branch(&mut self, _name: &str) -> Result<(), ApiError> {
        // The write lane has already moved HEAD; nothing else to persist here.
        Ok(())
    }

    pub fn rename_branch(&mut self, old: &str, new: &str) -> Result<Snapshot, ApiError> {
        validate_ref_name(new).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(new)
        })?;
        self.write.rename_branch(old, new).map_err(api_error)?;
        self.snapshot()
    }

    pub fn delete_branch(&mut self, name: &str, force: bool) -> Result<Snapshot, ApiError> {
        self.write.delete_branch(name, force).map_err(api_error)?;
        self.snapshot()
    }

    pub fn set_upstream(&mut self, branch: &str, upstream: &str) -> Result<Snapshot, ApiError> {
        validate_ref_name(upstream).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(upstream)
        })?;
        self.write
            .set_upstream(branch, upstream)
            .map_err(api_error)?;
        self.snapshot()
    }

    pub fn create_tag(
        &mut self,
        name: &str,
        at: Option<&str>,
        message: Option<&str>,
    ) -> Result<Snapshot, ApiError> {
        validate_ref_name(name).map_err(|error| {
            ApiError::new("refname.invalid", error.message_key()).with_context(name)
        })?;
        let target = self.target_oid(at)?;
        self.write
            .create_tag(name, target, message)
            .map_err(api_error)?;
        self.snapshot()
    }

    pub fn delete_tag(&mut self, name: &str) -> Result<Snapshot, ApiError> {
        self.write.delete_tag(name).map_err(api_error)?;
        self.snapshot()
    }

    /// Pushes one tag to the default remote (2.4.1 tag context menu).
    pub fn push_tag(&mut self, name: &str) -> Result<(), ApiError> {
        self.sync.push_tag(None, name).map_err(api_error)
    }

    /// Deletes the branch on the remote (2.4.1 remote branch context menu).
    /// The remote defaults the same way every other sync lane defaults it --
    /// `None` reaches the adapter, which falls back to
    /// `domain::remote::DEFAULT_REMOTE` -- so "the default remote" stays the
    /// normal case rather than a UI-invented name. Ref-name and protected-branch
    /// rules are enforced by the router before this runs (network-first errors
    /// belong at the boundary).
    pub fn delete_remote_branch(
        &mut self,
        name: &str,
        remote: Option<&str>,
    ) -> Result<Snapshot, ApiError> {
        self.sync
            .delete_remote_branch(remote, name)
            .map_err(api_error)?;
        self.snapshot()
    }

    /// `stash push` with the 2.14.1 进阶 surface: an optional path scope and
    /// `--keep-index`. The plain shape (no paths, no keep-index) keeps the
    /// libgit2 lane — it works and its `stash.nothing_to_stash` pre-check is
    /// established. A scoped request goes through
    /// [`crate::ports::GitWrite::stash_push_scoped`] (system-git lane: libgit2's
    /// `stash_save` has no pathspec) after the pure validation and the scope
    /// pre-check below.
    pub fn stash_push(
        &mut self,
        message: Option<&str>,
        include_untracked: bool,
        keep_index: bool,
        paths: &[String],
    ) -> Result<Snapshot, ApiError> {
        let paths = self.parse_paths(paths)?;
        let branch = self.stash_branch_label()?;
        let message = match message.map(str::trim) {
            Some(value) if !value.is_empty() => value.to_string(),
            _ => default_stash_message(&branch),
        };
        if paths.is_empty() && !keep_index {
            self.write
                .stash_push(&message, include_untracked)
                .map_err(api_error)?;
            return self.snapshot();
        }
        let request = StashPushRequest {
            message: Some(message),
            include_untracked,
            keep_index,
            paths,
        };
        // Refusal order: a broken combination first (request bug regardless of
        // repository state), then the paused-operation gate, then the scope.
        request.validate().map_err(stash_error)?;
        self.ensure_no_stash_blocking()?;
        // The scope has to be checked here as well as in the write lane.
        // Measured (git 2.56.0.windows.2), a scope covering only paths with no
        // local change exits 0 and writes no entry, so the exit code cannot
        // answer "did anything get stashed?" — the write lane compares the entry
        // count around the spawn, and this check catches the same case with the
        // repository's own change list, before any child process is spawned and
        // with the same message. `git status --pathspec-from-file` does not exist
        // (measured, exit 129), which is why this is `covers()` over
        // `merged_changes` rather than a scoped status call.
        let changes = self.merged_changes()?;
        if !changes.iter().any(|change| request.covers(change)) {
            return Err(stash_error(StashError::EmptyScope));
        }
        self.write.stash_push_scoped(&request).map_err(api_error)?;
        self.snapshot()
    }

    /// Occupied paths that block an entry's untracked half, computed *before* any
    /// command is spawned.
    ///
    /// Why the engine bothers when git already refuses: git applies the tracked
    /// half first and refuses the untracked half afterwards (`.tmp/stashprobe-1212`
    /// probes 4-6), so by the time its sentence appears the worktree is already
    /// half-restored and a pop cannot be retried. Refusing here means nothing was
    /// touched. The rule itself is measured path by path in
    /// [`crate::domain::stash::blocked_untracked_paths`] and deliberately not a
    /// parse of git's stderr.
    ///
    /// An entry without an untracked parent (probe6 N: the common case, and git
    /// exits 0 for it) answers the empty block, so the check costs nothing on the
    /// path that matters most. A read lane that cannot list the entry's untracked
    /// files answers the same empty block with a warning instead of failing the
    /// request — the posture [`RepoSession::checkout_branch_smart`] uses for the
    /// identical `E_NOT_IMPLEMENTED`, and the reason is the same: an engine without
    /// this read must behave like an application without this pre-check (git still
    /// refuses, the shell still shows it) rather than brick the stash surface. A
    /// read that *fails* for a real reason propagates: unlike "no lane can answer",
    /// it means the repository is unhealthy right now, and spawning a
    /// worktree-writing command on top of that is the wrong gamble.
    ///
    /// The parent lookup is a gate, not an argument: the read lane resolves
    /// `<entry>^3` from the entry's own oid, so asking it for a parent it would
    /// parent again (`<p3>^3`, which no entry has) answers "no untracked files" for
    /// *every* entry and silently disables this pre-check. The check is kept
    /// because it is what keeps the common case cheap — an entry without `-u`
    /// costs one parsed parent list instead of two spawns.
    fn untracked_blockade(&self, target: &StashTarget) -> Result<stash::UntrackedBlock, ApiError> {
        if stash::untracked_parent(&target.meta.parents).is_none() {
            return Ok(stash::UntrackedBlock::default());
        }
        let paths = match self.read_with_fallback(|read| read.stash_untracked_files(target.oid)) {
            Ok(paths) => paths,
            Err(error) if error.code == crate::ports::E_NOT_IMPLEMENTED => {
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "stash untracked pre-check unavailable, applying without it"
                );
                return Ok(stash::UntrackedBlock::default());
            }
            Err(error) => return Err(error),
        };
        if paths.is_empty() {
            return Ok(stash::UntrackedBlock::default());
        }
        let refs: Vec<&RepoPath> = paths.iter().collect();
        let blocked =
            stash::blocked_untracked_paths(&refs, |path| stash::probe_worktree(&self.root, path));
        Ok(stash::UntrackedBlock::cap(
            blocked.into_iter().cloned().collect(),
        ))
    }

    /// [`RepoSession::untracked_blockade`] turned into the refusal arm of the
    /// outcome, or `None` when the entry can be applied. Both apply surfaces
    /// (`stash_apply`, `stash_create_branch`) ask this before their first write so
    /// a refusal costs nothing on either path.
    fn blockade_outcome(
        &self,
        target: &StashTarget,
    ) -> Result<Option<StashApplyOutcomeDto>, ApiError> {
        let block = self.untracked_blockade(target)?;
        if !block.is_blocked() {
            return Ok(None);
        }
        let blockers = self.blockers_of(&block);
        Ok(Some(StashApplyOutcomeDto::Blocked {
            paths: block
                .paths
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
            path_count: block.total as u32,
            truncated: block.truncated,
            blockers,
            selector: target.selector.clone(),
        }))
    }

    /// The blockers half of a refusal: the entry paths of `block` mapped through the
    /// same predicate that produced it, so every row of `paths` contributes its
    /// blocker and shared blockers collapse into one.
    ///
    /// Computed from the block rather than from a fresh status read because the two
    /// lists must describe the same instant. Re-probing here could name a blocker
    /// that appeared after the refusal was built — a file the entry does not even
    /// contain — and the 「改名」 confirmation would then promise to move something
    /// unrelated to the refusal the user is reading.
    ///
    /// A path with no occupier is impossible for a path that
    /// [`stash::blocked_untracked_paths`] accepted (the same probe answers both), so
    /// the list is never shorter than the refusal for a reason the engine cannot
    /// name; if the cap bites, `truncated` says so in the same way `paths` does.
    ///
    /// The movable/stuck half is computed here rather than by a second command for
    /// the same reason the blocker list is: the names a confirmation quotes and the
    /// names it lists have to come from one probe of one tree, or a prompt can
    /// promise four renames while naming one file it cannot touch. The destination
    /// probe is the same unfollowed [`stash::probe_worktree`] the write lane uses
    /// (see [`RepoSession::stash_rename_and_apply`]), so this is a prediction of
    /// that command's own scan and not a looser approximation of it. It is still a
    /// *prediction*: the write re-decides the names at its own instant, which is why
    /// the refusal sentence never quotes a destination name.
    fn blockers_of(&self, block: &stash::UntrackedBlock) -> crate::api::StashBlockersDto {
        let refs: Vec<&RepoPath> = block.paths.iter().collect();
        let blockers = stash::occupiers_of(&refs, |path| stash::probe_worktree(&self.root, path));
        let moves = stash::rename_moves(&blockers.paths, |candidate| {
            stash::probe_worktree(&self.root, candidate).is_some()
        });
        crate::api::StashBlockersDto {
            paths: blockers
                .paths
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
            path_count: blockers.total as u32,
            truncated: blockers.truncated,
            movable_paths: stash::movable_paths(&moves)
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
            stuck_paths: stash::stuck_paths(&moves)
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
        }
    }

    /// The blockers a 「改名」 exit would move, without moving anything (2.10.4
    /// 「未跟踪文件将被覆盖」/ D123).
    ///
    /// A separate read rather than a field the refusal already carries because the
    /// dialog opens this *after* the user pressed 「改名」: the tree may have changed
    /// in between (the checkout dialog refreshes its plan for the same reason), and
    /// a confirmation must quote the count the engine would act on now. An empty
    /// answer is the good news — nothing is in the way any more, so the retry is all
    /// the user needs.
    pub fn stash_rename_blockers(
        &self,
        id: &str,
    ) -> Result<crate::api::StashBlockersDto, ApiError> {
        let target = self.stash_target(id)?;
        let block = self.untracked_blockade(&target)?;
        if !block.is_blocked() {
            return Ok(crate::api::StashBlockersDto::default());
        }
        Ok(self.blockers_of(&block))
    }

    /// Move the blockers aside, then retry the refused verb (2.10.4 「改名」/ D123).
    ///
    /// One command rather than the shell calling `rename_worktree_paths` and then
    /// `stash_apply`, because the pair is not idempotent and only the engine knows
    /// the entry's identity: a rename that lands and a retry aimed at a renumbered
    /// selector is a worse state than either half alone. The id/selector rule from
    /// [`RepoSession::stash_target`] applies to the retry exactly as to a plain
    /// apply, and the retry *is* [`RepoSession::stash_apply`] — so a blocker the
    /// rename could not clear (no free slot, or something new appeared) comes back
    /// as a fresh `Blocked` arm with a fresh list rather than as a git refusal, and
    /// the write still never ran.
    ///
    /// The renames are reported with the names actually used, decided at this
    /// instant. `stash_rename_blockers` deliberately does not send candidate
    /// destinations: a name chosen when the dialog was built could be taken by the
    /// time it is confirmed, and a plan that showed a name it then failed to use is
    /// the same lie a stale selector is, one level down.
    pub fn stash_rename_and_apply(
        &mut self,
        id: &str,
        pop: bool,
    ) -> Result<crate::api::StashRenameApplyDto, ApiError> {
        let target = self.stash_target(id)?;
        let block = self.untracked_blockade(&target)?;
        if !block.is_blocked() {
            // Nothing to move: run the verb the user originally asked for, so a
            // click on 「改名」 after someone else cleared the tree still ends where
            // they meant to be instead of reporting an empty rename.
            return Ok(crate::api::StashRenameApplyDto {
                renamed: Vec::new(),
                outcome: self.apply_target(&target, pop)?,
            });
        }
        let refs: Vec<&RepoPath> = block.paths.iter().collect();
        let blockers = stash::occupiers_of(&refs, |path| stash::probe_worktree(&self.root, path));
        // Slots are probed against the same unfollowed metadata the predicate uses,
        // so a dangling symlink counts as taken — renaming onto one would delete a
        // link the user never mentioned.
        let moves = stash::rename_moves(&blockers.paths, |candidate| {
            stash::probe_worktree(&self.root, candidate).is_some()
        });
        let pairs: Vec<(RepoPath, RepoPath)> = moves
            .iter()
            .filter_map(|mv| mv.to.clone().map(|to| (mv.from.clone(), to)))
            .collect();
        if pairs.is_empty() {
            // Every blocker is out of names. This is not a git refusal and not
            // something a retry can fix — the disk did not change under the plan, it
            // was never roomy enough — so it is its own code: the user has to clear a
            // name in their own folder first. The names are the whole point of the
            // refusal, so they travel in `context` (the generic error path prints it
            // verbatim, which is what a path list needs).
            return Err(ApiError::new(
                crate::ports::E_STASH_RENAME_NO_ROOM,
                "stash.rename_no_room",
            )
            .with_context(
                blockers
                    .paths
                    .iter()
                    .map(|path| path.as_str().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
        self.write
            .rename_worktree_paths(&pairs)
            .map_err(api_error)?;
        let renamed = pairs
            .iter()
            .map(|(from, to)| crate::api::StashRenamedDto {
                from: from.as_str().to_string(),
                to: to.as_str().to_string(),
            })
            .collect();
        Ok(crate::api::StashRenameApplyDto {
            renamed,
            outcome: self.apply_target(&target, pop)?,
        })
    }

    /// Apply or pop an entry, reported as an outcome (2.14.1 冲突路由). A
    /// conflicted apply is a qualified success: the write lane materialises
    /// git's markers and stages and keeps the entry (2.14.1 不自动丢弃), so the
    /// status is the only place the engine can learn the apply was not clean. It
    /// is sampled on both sides and only paths this call turned conflicted are
    /// reported (the conflict banner owns pre-existing ones, 2.10.2) — the same
    /// delta the write lane uses to tell a conflict (exit 1) from a refusal
    /// (non-zero with an older conflict already parked). `kept` therefore follows
    /// from the stages rather than from an exit code: git drops the entry only
    /// when it exited 0.
    ///
    /// `id` is the entry's oid, re-derived into a selector immediately before the
    /// spawn — see [`RepoSession::stash_target`] for why a selector is never
    /// trusted as an identity here. A pop that consumes the wrong entry is
    /// unrecoverable work loss, which makes this the highest-stakes argument in
    /// the stash surface.
    pub fn stash_apply(&mut self, id: &str, pop: bool) -> Result<StashApplyOutcomeDto, ApiError> {
        let target = self.stash_target(id)?;
        self.apply_target(&target, pop)
    }

    /// The body of [`RepoSession::stash_apply`] against an already-resolved entry.
    ///
    /// Split out so a caller that resolved the target for its own reasons — the
    /// 「改名」 exit, which needs the entry's paths before it decides what to move —
    /// retries through this same code instead of re-resolving. Re-resolving would be
    /// harmless for a plain retry but would silently aim the retry at whatever entry
    /// now holds the id; one body means one identity rule.
    fn apply_target(
        &mut self,
        target: &StashTarget,
        pop: bool,
    ) -> Result<StashApplyOutcomeDto, ApiError> {
        if let Some(blocked) = self.blockade_outcome(target)? {
            return Ok(blocked);
        }
        let before = conflict_paths(&self.merged_changes()?);
        self.write
            .stash_apply(&target.selector, pop)
            .map_err(api_error)?;
        let snapshot = self.snapshot()?;
        let conflicts = conflict_paths(&self.merged_changes()?)
            .into_iter()
            .filter(|path| !before.contains(path))
            .collect::<Vec<_>>();
        Ok(StashApplyOutcomeDto::Applied {
            snapshot,
            kept: !pop || !conflicts.is_empty(),
            conflicts,
        })
    }

    /// Remove one entry. Takes the oid for the same reason as
    /// [`RepoSession::stash_apply`]: a drop aimed at a stale position deletes a
    /// different entry's only copy of the work, and unlike a bad pop there is no
    /// conflict state to notice afterwards.
    pub fn stash_drop(&mut self, id: &str) -> Result<Snapshot, ApiError> {
        let target = self.stash_target(id)?;
        self.write.stash_drop(&target.selector).map_err(api_error)?;
        self.snapshot()
    }

    /// Diff of one path inside a stash entry (2.14.1 双击看 diff), the partner of
    /// [`RepoSession::stash_show`]: that lists the paths, this renders the one the
    /// user picked.
    ///
    /// The `untracked` flag is a parameter rather than something resolved here
    /// because the caller — the viewer that just rendered `stash_show` — already
    /// knows which half of the entry the row came from, and the two halves need
    /// genuinely different comparisons:
    ///
    /// - tracked: `parent 1 .. entry`, the same pair the commit viewer computes for
    ///   a stash oid (`commit_diff` takes the first parent as the base), so a
    ///   double-click from the stash list and one from the Log agree.
    /// - untracked: *no* base against parent 3. The path did not exist at the base
    ///   revision — that is what made it untracked — so pairing it with parent 1
    ///   would label the left pane with a revision that never contained the file
    ///   and show a brand-new file as if it had a history. `FileContentPair`
    ///   already models exactly that case (`base: BlobBytes::Absent` means "no
    ///   baseline",
    ///   which is how an added/untracked file is rendered in the worktree view),
    ///   so the honest answer reuses the existing state instead of inventing one.
    ///
    /// Deliberately not routed through `commit_diff` with a hand-written
    /// `stash@{N}^3` revision string: the revspec would then be the shell's
    /// business, and the measured failure mode of trusting a caller-supplied rev
    /// (see `stash::qualified_selector`) is that a bare `stash@{N}` can resolve
    /// against the HEAD reflog and silently diff the wrong commit. One entry point
    /// that resolves through [`RepoSession::stash_target`] keeps that guarantee for
    /// every stash surface.
    pub fn stash_diff(
        &self,
        id: &str,
        path: &str,
        untracked: bool,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        context: Option<u8>,
    ) -> Result<FileDiffDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        let target = self.stash_target(id)?;
        // The pair is always read, even on a hit: the key *is* the content's digest,
        // so there is no identity to look up before the bytes are in hand. That is
        // affordable here and on the other lanes only because the measured cost is
        // asymmetric (`.tmp/bench-diffsplit.log`: read 0–1 ms against compute 69–73 ms
        // for a 10 000-line file) — the cache exists to skip the compute.
        if untracked {
            let tip = stash::untracked_parent(&target.meta.parents)
                .ok_or_else(|| stash_error(StashError::NotFound).with_context(id))?;
            let pair = crate::ports::FileContentPair {
                base: BlobBytes::Absent,
                worktree: self.read_with_fallback(|read| read.read_blob_at(&path, tip))?,
            };
            return self.cached_diff(&pair, strategy, context, diff_service::compute_pair_dto);
        }
        let base = stash::base_parent(&target.meta.parents)
            .ok_or_else(|| stash_error(StashError::NotFound).with_context(id))?;
        let pair = crate::ports::FileContentPair {
            base: self.read_with_fallback(|read| read.read_blob_at(&path, base))?,
            worktree: self.read_with_fallback(|read| read.read_blob_at(&path, target.oid))?,
        };
        self.cached_diff(&pair, strategy, context, diff_service::compute_pair_dto)
    }

    /// Whole-entry patch (2.14.3 create), the export partner of the viewer.
    ///
    /// This cannot be `commit_patch(entry_oid)`: that walks the commit's own
    /// changed files against parent 1, which is the tracked half only — the
    /// untracked files are not in the stash commit's tree at all (they live in
    /// parent 3), so the exported `.patch` would silently lose them. A user who
    /// then applied that patch elsewhere would get a project that does not
    /// compile and no indication that a file was missing, which is exactly the
    /// class of "quietly incomplete" bug this shell refuses to ship (2.14.3
    /// 冲突: 不部分写入). So the untracked half is appended here as new-file
    /// patches against `/dev/null`, matching how git's own `stash show`
    /// omission is worked around by `git stash push`'s own untracked tree.
    ///
    /// Every piece is sorted by path across both halves, so two exports of the
    /// same entry are byte-identical regardless of engine listing order (the
    /// `applyPatch` lane and 2.14.3 预览 depend on an export being
    /// reproducible).
    pub fn stash_patch(
        &self,
        id: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        let target = self.stash_target(id)?;
        let oid = target.oid;
        let base = stash::base_parent(&target.meta.parents)
            .ok_or_else(|| stash_error(StashError::NotFound).with_context(id))?;
        let mut pieces: Vec<(String, String)> = Vec::new();
        let changed = self.read_with_fallback(|read| read.changed_files_between(base, oid))?;
        // Both sides are commit-tree reads, batched once each: a stash entry
        // with executable members must export the mode it really has, because
        // `git apply` of the export takes the file mode from these headers.
        // The old-side batch also carries every rename SOURCE: a rename row is
        // keyed by its destination, but its old half lives at the source path
        // in the base tree, and asking the batch about that path costs a slot
        // in the one query `entry_modes` already runs, never an extra spawn.
        let new_refs: Vec<&RepoPath> = changed.iter().map(|file| &file.path).collect();
        let mut old_refs: Vec<&RepoPath> = Vec::with_capacity(changed.len());
        for file in &changed {
            old_refs.push(&file.path);
            if let Some(source) = changed_file_rename(file) {
                old_refs.push(source);
            }
        }
        let old_modes = self.patch_modes(&old_refs, ModeSource::Commit(base));
        let new_modes = self.patch_modes(&new_refs, ModeSource::Commit(oid));
        for file in changed {
            let source = changed_file_rename(&file);
            let new = take_blob(
                self.read_with_fallback(|read| read.read_blob_at(&file.path, oid))?,
                &file.path,
            )?;
            let patch = match source {
                // A rename's old half must be read at the SOURCE: reading it at
                // the destination (the pre-fix behaviour) answers Absent, and
                // the resulting add-only section is something `git apply`
                // accepts while leaving the source on disk — accepted and
                // silently wrong (measured on 2.56.0.windows.2 in
                // `.tmp/r46-rnprobe/apply`).
                Some(src) => match (self.rename_old(src, base), new.as_deref()) {
                    (Some(old_bytes), Some(new_bytes)) => crate::domain::patch::rename_patch(
                        src.as_str(),
                        file.path.as_str(),
                        &old_bytes,
                        new_bytes,
                        Self::mode_of(&old_modes, src),
                        Self::mode_of(&new_modes, &file.path),
                        strategy,
                    ),
                    // Rename provenance missing (no blob at the source, an
                    // unreadable source, a destination without bytes): fall
                    // back to the destination-only section the pre-fix lane
                    // produced. Never fail an export because one row's
                    // provenance is broken — a complete-but-conservative
                    // section beats a dead button.
                    _ => {
                        let old = take_blob(
                            self.read_with_fallback(|read| read.read_blob_at(&file.path, base))?,
                            &file.path,
                        )?;
                        crate::domain::patch::file_patch(
                            file.path.as_str(),
                            old.as_deref().unwrap_or(&[]),
                            new.as_deref().unwrap_or(&[]),
                            Self::mode_of(&old_modes, &file.path),
                            Self::mode_of(&new_modes, &file.path),
                            old.is_some(),
                            new.is_some(),
                            strategy,
                        )
                    }
                },
                None => {
                    let old = take_blob(
                        self.read_with_fallback(|read| read.read_blob_at(&file.path, base))?,
                        &file.path,
                    )?;
                    crate::domain::patch::file_patch(
                        file.path.as_str(),
                        old.as_deref().unwrap_or(&[]),
                        new.as_deref().unwrap_or(&[]),
                        Self::mode_of(&old_modes, &file.path),
                        Self::mode_of(&new_modes, &file.path),
                        old.is_some(),
                        new.is_some(),
                        strategy,
                    )
                }
            };
            pieces.push((file.path.as_str().to_string(), patch));
        }
        if let Some(tip) = stash::untracked_parent(&target.meta.parents) {
            let untracked = self.read_with_fallback(|read| read.stash_untracked_files(oid))?;
            let untracked_refs: Vec<&RepoPath> = untracked.iter().collect();
            let tip_modes = self.patch_modes(&untracked_refs, ModeSource::Commit(tip));
            for path in untracked {
                let new = take_blob(
                    self.read_with_fallback(|read| read.read_blob_at(&path, tip))?,
                    &path,
                )?;
                // `old_exists: false` is what makes git apply treat the file as
                // new; a path that lists without holding a blob is skipped
                // rather than emitted as an empty addition.
                let Some(bytes) = new else { continue };
                pieces.push((
                    path.as_str().to_string(),
                    crate::domain::patch::file_patch(
                        path.as_str(),
                        &[],
                        &bytes,
                        // Unknown by definition: the old side is `/dev/null` —
                        // no file, hence no mode to report (and the header
                        // never renders an old-side mode for an addition).
                        IndexMode::Unknown,
                        Self::mode_of(&tip_modes, &path),
                        false,
                        true,
                        strategy,
                    ),
                ));
            }
        }
        pieces.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(crate::api::advanced::PatchDto {
            text: crate::domain::patch::combine(pieces.into_iter().map(|piece| piece.1)),
        })
    }

    /// File list of one entry for the double-click viewer (2.14.1 双击看 diff).
    /// The tracked half is `base..entry` — the same comparison the existing
    /// commit viewer performs for a stash oid, because a stash commit's first
    /// parent *is* the base (measured structure). The untracked half is the
    /// entry's third-parent tree, listed on its own; `base..p3` is never taken
    /// because it fabricates deletions for tracked files p3 does not carry.
    ///
    /// The response carries no entry id: the caller addressed the entry by its
    /// oid to get here, so echoing it back would only add a second copy that the
    /// shell could disagree with.
    pub fn stash_show(&self, id: &str) -> Result<StashShowDto, ApiError> {
        let target = self.stash_target(id)?;
        let oid = target.oid;
        let base = stash::base_parent(&target.meta.parents)
            .ok_or_else(|| stash_error(StashError::NotFound).with_context(id))?;
        let mut files: Vec<StashFileDto> = self
            .read_with_fallback(|read| read.changed_files_between(base, oid))?
            .into_iter()
            .map(|file| StashFileDto {
                path: file.path.as_str().to_string(),
                kind: ChangeKindDto::from(file.kind),
                untracked: false,
            })
            .collect();
        // Untracked listings degrade to empty when no read lane can enumerate
        // them (the gix lane defers to system git via the session fallback, so
        // in production the listing is always the cli one).
        let untracked = self
            .read_with_fallback(|read| read.stash_untracked_files(oid))
            .unwrap_or_default();
        files.extend(untracked.into_iter().map(|path| StashFileDto {
            path: path.as_str().to_string(),
            kind: ChangeKindDto::Added,
            untracked: true,
        }));
        files.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(StashShowDto { files })
    }

    /// Create Branch from Stash (2.14.1 操作): the branch starts at the entry's
    /// base commit and the entry is popped onto it, so the user ends on a real
    /// branch holding the stashed work — or, when the switch is refused,
    /// nowhere at all: the created ref is removed again and the entry stays.
    /// The pop after a successful switch keeps the entry on conflict (same
    /// contract as a plain conflicted pop).
    ///
    /// The entry is addressed by oid like every other stash surface, and the
    /// selector handed to the write lane is the one resolved from the live list
    /// here: creating and switching to a branch touches no stash reflog entry, so
    /// that selector is still the same entry when the pop runs. It also stays the
    /// right name to show the user if the pop is refused, which is why the
    /// `checkout.stash_kept` context carries the selector rather than the oid —
    /// the panel lists entries by selector.
    pub fn stash_create_branch(
        &mut self,
        id: &str,
        name: &str,
    ) -> Result<StashApplyOutcomeDto, ApiError> {
        let target = self.stash_target(id)?;
        // Before the ref is created, not merely before the pop: a refusal that
        // arrived after `create_branch`/`checkout_branch` would leave the user on a
        // new branch whose work is still parked, which reads as a half-done
        // operation the dialog never offered.
        if let Some(blocked) = self.blockade_outcome(&target)? {
            return Ok(blocked);
        }
        let selector = target.selector;
        let base = stash::base_parent(&target.meta.parents)
            .ok_or_else(|| stash_error(StashError::NotFound).with_context(id))?;
        // The ref is created unattached first (`checkout: false`), so nothing
        // moves until the switch itself; git then performs its own full
        // overwrite-safety check inside `checkout_branch`, which refuses
        // (leaving HEAD untouched) when local work would be lost. Pre-refusing
        // from the session's own snapshot would duplicate
        // [`RepoSession::checkout_plan`]'s rules with a snapshot that may be
        // stale by spawn time, so the engine lets git be the single authority
        // and cleans up when it refuses.
        self.write
            .create_branch(name, base, false)
            .map_err(api_error)?;
        if let Err(error) = self.write.checkout_branch(name) {
            // Best-effort cleanup: when the branch is gone by now the delete
            // failing changes nothing (the branch was never switched to).
            if let Err(cleanup) = self.write.delete_branch(name, false) {
                tracing::warn!(
                    code = %cleanup.code,
                    key = %cleanup.message_key,
                    branch = %name,
                    "stash create-branch cleanup could not remove the created ref"
                );
            }
            return Err(api_error(error));
        }
        self.refresh_checked_out_branch(name)?;
        // Pop semantics, identical to a plain conflicted pop (the drop is
        // withheld by the write lane when markers were written).
        let before = conflict_paths(&self.merged_changes()?);
        if let Err(error) = self.write.stash_apply(&selector, true) {
            let error = api_error(error);
            // The branch exists and the work is safe inside the entry; say
            // where the entry is instead of reporting an anonymous failure —
            // same shape as the Smart Checkout restore path.
            tracing::warn!(
                code = %error.code,
                key = %error.message_key,
                selector,
                "stash create-branch could not apply the entry onto the new branch"
            );
            if error.code == crate::ports::E_STASH_RESTORE_PARTIAL {
                // `checkout.stash_kept` would claim the work is wholly inside the
                // entry; the tracked half is already in the worktree on this branch
                // (`.tmp/r82b-mixed.log` H1), and the branch name — the one thing this
                // lane added — is in the log line above and in the branch list the
                // shell is about to refresh.
                return Err(error);
            }
            return Err(ApiError::new(
                crate::ports::E_CHECKOUT_RESTORE_CONFLICT,
                "checkout.stash_kept",
            )
            .with_context(selector));
        }
        let snapshot = self.snapshot()?;
        let conflicts = conflict_paths(&self.merged_changes()?)
            .into_iter()
            .filter(|path| !before.contains(path))
            .collect::<Vec<_>>();
        Ok(StashApplyOutcomeDto::Applied {
            snapshot,
            kept: !conflicts.is_empty(),
            conflicts,
        })
    }

    /// One stash entry addressed by its **oid**, resolved against the current
    /// list. This is the single entry point for every stash surface the shell can
    /// keep open (viewer tabs, exports, Apply/Pop/Drop/Create-Branch).
    ///
    /// Why not the selector the UI shows: `stash@{N}` is a reflog *position*, so
    /// every push, pop or drop renumbers the entries underneath it. The shell
    /// deliberately keeps stash diffs open across refreshes and restarts
    /// (2.13.1 恢复 Diff 标签), and a drop is one click away in the same panel —
    /// with selectors, a tab opened on "the login refactor" can end up rendering
    /// "the experiment I dropped yesterday", and a Pop aimed at one entry can
    /// consume another. Neither is recoverable by the user, and neither is
    /// visible in the UI. An oid names one entry forever, so identity survives
    /// both the refresh and the restart.
    ///
    /// Membership in the current list is required rather than a bare
    /// `rev_parse(oid)`: otherwise any commit in the repository would answer a
    /// stash read (a plain commit would be labelled and rendered as an entry),
    /// and an entry the user already dropped would keep rendering until git
    /// garbage-collects it. `stash.not_found` is the honest answer in both cases
    /// — for a reader it means "render nothing", and for a writer it means the
    /// operation is refused before anything is spawned, which is what protects
    /// the *wrong-entry* data-loss case. The extra reflog read costs one
    /// file parse per request; the write lane then still speaks git's own
    /// selector syntax, freshly derived from the same list.
    fn stash_target(&self, id: &str) -> Result<StashTarget, ApiError> {
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        let entries = self.read_with_fallback(|read| read.stash_list())?;
        let entry = stash::entry_for_oid(&entries, oid)
            .ok_or_else(|| stash_error(StashError::NotFound).with_context(id))?;
        let meta = self
            .read_with_fallback(|read| read.commit_meta(oid))?
            .ok_or_else(|| stash_error(StashError::NotFound).with_context(id))?;
        Ok(StashTarget {
            selector: entry.selector.clone(),
            oid,
            meta,
        })
    }

    /// Refuse stash writes while a sequencer pause is active (2.10.3): the
    /// dialog copy lists every operation that can hold the repository; the
    /// specific one travels in `ApiError.context`.
    fn ensure_no_stash_blocking(&self) -> Result<(), ApiError> {
        let state = self.operation_state()?;
        if !state.blocked {
            return Ok(());
        }
        let label: &'static str = if state.rebase {
            "gitop.rebasing"
        } else if state.merge {
            "gitop.merging"
        } else if state.cherry_pick {
            "gitop.cherry_picking"
        } else if state.revert {
            "gitop.reverting"
        } else {
            "gitop.conflict_blocked"
        };
        Err(stash_error(StashError::InProgress(label)))
    }

    /// Switch the branch to `id` in `mode`, refusing an **unacknowledged hard
    /// reset while the worktree holds tracked work**.
    ///
    /// The gate is hard-only, and the measurements that decide it are A1–A9 in
    /// `.tmp/r93-resetguard/probe.log` (git 2.56.0.windows.2, isolated config):
    /// - **hard destroys, silently** — A2 an unrelated unstaged edit reverted,
    ///   A3 a staged new file gone with no ref left naming its blob, A9 a merge in
    ///   progress abandoned (`MERGE_HEAD` gone, resolutions erased, `a.txt` back to
    ///   the target's text), each at **rc 0** with git printing only
    ///   `HEAD is now at …`. rc 0 leaves the write lane nothing to report, so
    ///   refusing beforehand is the only place the engine can still be honest
    ///   (D148: 「UI 挡住了」 is not an argument for a write lane's honesty — the UI
    ///   confirm in `ui/src/lib/resetOps.ts` is a second guard, not the guard).
    /// - **the other three modes lose no content** — A4 an untracked file survives
    ///   a hard reset (which is why it stays exempt, R3), soft leaves the worktree
    ///   alone, A8 mixed carries the edit through into the worktree, and `--keep`
    ///   is refused **by git itself** before anything is written when a local
    ///   change collides with the checkout (R7 `.tmp/r84-resetfacts.log`,
    ///   re-measured with a clean setup in `.tmp/r93-keepprobe/probe.log` K1:
    ///   `error: Entry 'a.txt' not uptodate. Cannot merge.` at rc 128 with every
    ///   row still on disk afterwards). Gating these would buy a dialog for a loss
    ///   that does not exist — or one git has already refused — and a dialog that
    ///   cries wolf devalues the one that does.
    ///
    /// 更正（第 90 轮）：A5–A7 in `.tmp/r93-resetguard/probe.log` recorded `--keep`
    ///   returning rc 0 while preserving a local edit. Those three cases were
    ///   mis-set-up: the `git commit -qam c2` that preceded them had nothing to
    ///   commit after the preceding `reset --hard base`, so HEAD was already the
    ///   target and keep answered a same-commit no-op. The exemption of keep does
    ///   not depend on that reading — git's own refusal (R7/K1) is the stronger
    ///   reason — but the probe log stays as written and this note is the record
    ///   that its keep rows are not evidence.
    ///
    /// Unlike [`Self::rebase_step_allows_unrelated_work`], this predicate counts
    /// **conflict rows** rather than exempting them. That exemption exists to keep
    /// Skip the one-click ordinary answer at a conflict stop; a hard reset taken
    /// during a merge is never that — it is the abandonment of the merge, and the
    /// resolutions it erases are the work being thrown away. The UI mirror
    /// (`resetOps.ts::hardResetRiskPaths`) already counts them for the same reason,
    /// so the two still read one rule.
    ///
    /// `ack` is required with no serde default for the reason recorded on
    /// [`RepoCommand::ResetTo`]: the confirmation is the only thing that turns a
    /// silent delete into an informed one, and a defaulted field lets a caller
    /// forget the confirmation was ever there.
    pub fn reset_to(
        &mut self,
        id: &str,
        mode: ResetModeDto,
        ack: bool,
    ) -> Result<Snapshot, ApiError> {
        let target = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        self.hard_reset_allows_dirty_work(mode, ack)?;
        self.write
            .reset_to(target, mode.into())
            .map_err(api_error)?;
        self.snapshot()
    }

    /// Refuse a hard reset that would erase tracked work unless the caller
    /// acknowledges the loss. Returns the count it refused on, as `context`, so the
    /// sentence can state how much is at risk without the engine naming paths it
    /// has not verified (the confirmation reads the snapshot and names them).
    fn hard_reset_allows_dirty_work(&self, mode: ResetModeDto, ack: bool) -> Result<(), ApiError> {
        if ack || !matches!(mode, ResetModeDto::Hard) {
            return Ok(());
        }
        let at_risk = self
            .merged_changes()?
            .iter()
            .filter(|change| change.kind != ChangeKind::Untracked)
            .count();
        if at_risk == 0 {
            return Ok(());
        }
        Err(
            ApiError::new("reset.hard_drops_work", "reset.hard_drops_work")
                .with_context(at_risk.to_string()),
        )
    }

    /// IDEA Undo Commit: soft-reset the current branch to the first parent.
    pub fn undo_commit(&mut self) -> Result<Snapshot, ApiError> {
        let head = self
            .head()?
            .ok_or_else(|| ApiError::new("undo.no_commit", "undo.no_commit"))?;
        let meta = self
            .read_with_fallback(|read| read.commit_meta(head.id))?
            .ok_or_else(|| ApiError::new("undo.no_commit", "undo.no_commit"))?;
        let parent = meta
            .parents
            .first()
            .copied()
            .ok_or_else(|| ApiError::new("undo.root_commit", "undo.root_commit"))?;
        self.write
            .reset_to(parent, crate::ports::ResetMode::Soft)
            .map_err(api_error)?;
        self.snapshot()
    }

    /// Prove the application order for a multi-commit history operation (D54).
    ///
    /// Returns the selection de-duplicated and oriented for `order`, which is the
    /// sequence the caller must apply. The walk is skipped entirely for a selection
    /// that holds one distinct commit: a single commit has no order to get wrong, so
    /// the common revert pays one spawn rather than two.
    ///
    /// Refusals are returned *before* anything is written. Both cases in
    /// [`Unordered`] describe a batch whose order is unknown rather than inconvenient,
    /// and applying an unknown order is the damage this pass exists to prevent: a
    /// revert of an ancestor chain in the wrong direction either conflicts halfway or
    /// — in the file-by-file lane, where the patch check is against a tree that is
    /// itself already wrong — reports a failure that blames the work tree.
    ///
    /// The refusal for "the engine cannot rank at all" is deliberately not invented
    /// here: when the primary read lane answers `E_NOT_IMPLEMENTED` the retry rides the
    /// normal read fallback (DESIGN.md 4.12.1), and a session with no fallback reports
    /// that code unchanged rather than dressing a build limitation up as a problem with
    /// the user's selection.
    fn history_dispatch(&self, parsed: &[Oid], order: Order) -> Result<Vec<Oid>, ApiError> {
        // De-duplicate first, and count *distinct* commits rather than selection
        // entries: two clicks on one row (or a script repeating an id) is not a chain,
        // and applying one commit twice in a batch is never what a selection means.
        let mut seen = std::collections::HashSet::with_capacity(parsed.len());
        let distinct: Vec<Oid> = parsed
            .iter()
            .copied()
            .filter(|oid| seen.insert(*oid))
            .collect();
        if distinct.len() < 2 {
            return Ok(distinct);
        }
        let started = std::time::Instant::now();
        let walk = self
            .read_with_fallback(|read| read.history_order_rank(&distinct, ORDER_WALK_ROW_BUDGET))?;
        // Recorded before `dispatch` decides anything, and whatever the duration says: the walk
        // happened and the user paid for it even when the ranking then refuses the selection. See
        // [`RepoSession::graph_walks`] for why the session records rather than decides.
        let mut evidence = self.graph_walks.get();
        evidence.record(started.elapsed());
        self.graph_walks.set(evidence);
        history_order::dispatch(walk, &distinct, order).map_err(|unordered| match unordered {
            Unordered::Truncated { budget } => ApiError::new(
                crate::ports::E_HISTORY_ORDER_TOO_FAR,
                "history_order.too_far",
            )
            .with_context(budget.to_string()),
            Unordered::Unreachable { count } => ApiError::new(
                crate::ports::E_HISTORY_ORDER_STALE_SELECTION,
                "history_order.stale_selection",
            )
            .with_context(count.to_string()),
        })
    }

    fn apply_history_op(
        &mut self,
        ids: &[String],
        order: Order,
        op: impl Fn(&mut dyn GitWrite, Oid) -> Result<(), GitError>,
    ) -> Result<Snapshot, ApiError> {
        let mut parsed = Vec::with_capacity(ids.len());
        for id in ids {
            parsed.push(Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?);
        }
        for id in self.history_dispatch(&parsed, order)? {
            op(self.write.as_mut(), id).map_err(api_error)?;
            let blocked = self
                .read_with_fallback(|read| read.operation_flags())
                .map(|flags| flags.unmerged_paths)
                .unwrap_or(false);
            if blocked {
                break;
            }
        }
        self.snapshot()
    }

    /// Revert one or more commits, whole or file-by-file (2.11.4 `:535`/`:536`).
    ///
    /// `paths` selects the lane, and the two lanes are not variations of each other:
    ///
    /// - `None` (or empty) is the whole-commit revert and stays on `git revert` —
    ///   sequencer, conflict state, `REVERT_HEAD`, `--continue`/`--abort`. Byte-identical
    ///   to the behaviour before the subset existed, which is why an all-files `paths`
    ///   list is *not* treated as a spelling of "everything" (`ui/src/api/types.ts`
    ///   documents that the UI sends neither): one intent must have one primitive, or the
    ///   two diverge the first time a conflict state or a rename edge case is fixed on one
    ///   side.
    /// - `Some(non-empty)` reverses the patch for those paths — plus the partner of every
    ///   rename they touch — into the index, then commits through [`Self::commit`]. There
    ///   is no sequencer state afterwards (nothing to continue or abort), so a refusal has
    ///   to arrive before the index is touched; that is what the adapter's
    ///   `git apply --check` gate is for.
    ///
    /// `no_commit` belongs to the sequencer lane only. A path subset *is* the "staged but
    /// not committed" state — the commit lane owns identity, hooks, signing and scope
    /// validation, so the adapter deliberately stops at the index — and a second
    /// "don't commit" on top of that would leave staged content with nothing in the UI
    /// pointing at it. The combination is refused rather than given a third meaning.
    ///
    /// `mainline` (git's `-m`) belongs to the sequencer lane for the same structural
    /// reason, and refusing it with `paths` is not conservatism: the subset lane diffs
    /// against the **first** parent by construction — [`crate::domain::revert`] hard-codes
    /// `--first-parent` — so accepting `-m 2` there would answer "parent 2" in the dialog
    /// and then apply parent 1. One of the two must lose, and the one that can be re-asked
    /// is the file selection.
    ///
    /// `options` are the commit options for the generated commits, resolved by
    /// [`crate::app::router::RepoRouter::revert`] through
    /// `effective_commit_options`, so 「运行 Git 提交钩子」 and 「Git: 签名」 apply to a
    /// revert commit exactly as they apply to a hand-written one. `sign_off` is the one
    /// option that changes the *message* (see
    /// [`crate::domain::revert::part_of_note_is_last`]); git's own revert adds no sign-off
    /// (probe19 M1), so it reaches this lane only when a caller opts in.
    pub fn revert(
        &mut self,
        ids: &[String],
        no_commit: bool,
        paths: Option<&[String]>,
        mainline: Option<usize>,
        options: crate::api::CommitOptionsDto,
    ) -> Result<Snapshot, ApiError> {
        // Declared before the lane split, so both routes carry the request's answer: the
        // sequencer lane's `revert` spawn and the reverse-patch route's `commit`, which
        // otherwise resolved `run_hooks` from `options` alone. Revert is the one history
        // operation whose panel really does ask 「本次不运行提交钩子」, because it ends in a
        // commit.
        //
        // The scope covers the spawns of *this* call, and that is the honest boundary: if
        // the revert stops on a conflict, the 继续 button is a separate request with no
        // hooks field of its own, so it follows the setting like every other lane. The
        // per-request answer is not sequencer state, and stashing it as such would let a
        // click made after a settings save inherit an answer from a dialog the user already
        // closed.
        //
        // `Follow` when the field is absent, which happens only for a caller that bypasses
        // `Router::effective_commit_options` — and then "follow the setting" is the honest
        // answer, not git's own default. In normal traffic the router has already filled the
        // field, so this line pins one answer for the whole operation instead of re-reading
        // a cell that a settings save could change between two of its spawns.
        let _hooks = self.scope_hook_intent(crate::domain::hooks::HookIntent::from_option(
            options.run_hooks,
        ));
        let Some(paths) = paths.filter(|paths| !paths.is_empty()) else {
            return self.apply_history_op(ids, Order::DescendantsFirst, |write, id| {
                write.revert_commit(id, no_commit, mainline)
            });
        };
        // Checked after the lane split, not before: with an empty `paths` the request *is*
        // the sequencer lane and `mainline` is exactly what it asks for. Only once a
        // non-empty path list has taken the reverse-patch route does the pair become
        // contradictory.
        if mainline.is_some() {
            return Err(ApiError::new(
                crate::ports::E_MERGE_PICK_REFUSED,
                "revert.mainline_with_paths",
            ));
        }
        if no_commit {
            return Err(ApiError::new(
                crate::ports::E_INVALID_ARGS,
                "revert.no_commit_with_paths",
            ));
        }
        let paths = self.parse_paths(paths)?;
        let mut parsed = Vec::with_capacity(ids.len());
        for id in ids {
            parsed.push(Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?);
        }
        // One revert commit per selected commit, newest first (D54): the reverse patch of
        // an ancestor only matches the tree *after* its descendant has been undone, so a
        // selection ordered by ancestry must be applied descendants-first or the second
        // commit in the chain fails with a message blaming the work tree. Each commit
        // quotes one commit (`This reverts commit <hex>`), so a single commit for several
        // ids would name only one of them. A commit that refuses mid-list leaves the
        // earlier commits in place — the same no-rollback contract as
        // `apply_history_op`, which stops rather than unwinding.
        for id in self.history_dispatch(&parsed, Order::DescendantsFirst)? {
            let staged = self.write.revert_paths(id, &paths).map_err(api_error)?;
            let message = revert::commit_message(
                &staged.subject,
                &id,
                revert::part_of_note_is_last(options.sign_off).then_some(staged.paths.as_slice()),
            );
            // The expanded set, not the selection: a rename partner left out of the commit
            // scope would leave the rename half-reverted.
            //
            // `commit` selects by path, and a path with *both* a staged and an unstaged
            // change would drag the unstaged half in. That cannot happen here:
            // `git apply --index` refuses when the work tree and the index disagree on a
            // patched path (measured `error: <path>: does not match index`, rc=1, nothing
            // written), so after a successful apply the reverted paths agree by
            // construction.
            let staged_paths: Vec<String> = staged
                .paths
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            self.commit(&message, &staged_paths, false, None, options.clone())?;
        }
        self.snapshot()
    }

    /// Cherry-pick one or more commits (2.11.4 `:534`).
    ///
    /// The dispatch direction is the opposite of [`Self::revert`]: a pick
    /// *forward*-applies each patch, so an ancestor chain has to be applied oldest
    /// first. Measured on git 2.56.0.windows.2 (probe31): `cherry-pick c1 c2` took both
    /// cleanly, `cherry-pick c2 c1` stopped on the second with
    /// `CONFLICT (content): Merge conflict in a.txt` — the same chain, only the order
    /// changed. See [`crate::domain::history_order`] for why one walk answers both.
    pub fn cherry_pick(
        &mut self,
        ids: &[String],
        no_commit: bool,
        mainline: Option<usize>,
    ) -> Result<Snapshot, ApiError> {
        self.apply_history_op(ids, Order::AncestorsFirst, |write, id| {
            write.cherry_pick(id, no_commit, mainline)
        })
    }

    pub fn drop_commit(&mut self, id: &str) -> Result<Snapshot, ApiError> {
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        self.write.drop_commit(oid).map_err(api_error)?;
        self.snapshot()
    }

    /// Remove one commit's changes to *these* paths only (DESIGN.md 2.11.4
    /// 「Drop Selected Changes」).
    ///
    /// Returns the engine's answer rather than a bare [`Snapshot`] because a rewrite is
    /// invisible in the status list: the UI has to be able to say which of the three routes
    /// ran and how many commits got new ids. The refreshed snapshot is still emitted by the
    /// router, so the two channels stay consistent.
    ///
    /// An empty selection is refused here rather than forwarded: "no paths" has no meaning
    /// for this operation (unlike a path-scoped *revert*, where the UI could plausibly mean
    /// "nothing yet"), and the engine's own refusal is the same `E_PATHSPEC_NO_MATCH` answer
    /// it gives for a path the commit never touched — a shape the user's action did not cause.
    pub fn drop_commit_paths(
        &mut self,
        id: &str,
        paths: &[String],
    ) -> Result<DropChangesDto, ApiError> {
        if paths.is_empty() {
            return Err(ApiError::new(
                crate::ports::E_INVALID_ARGS,
                "drop.no_paths_selected",
            ));
        }
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        let paths = self.parse_paths(paths)?;
        let changes = self
            .write
            .drop_commit_paths(oid, &paths)
            .map_err(api_error)?;
        // Read *after* the write: a replay that stopped on a conflict leaves the sequence
        // parked and is returned as `Ok`, so the only honest source for "is it still live"
        // is the same flags the conflict banner is about to be built from. A probe failure
        // must not be coerced to `false` ("not parked") — the caller renders that as a
        // completed rewrite — so it propagates like every other read in this function.
        let flags = self.read_with_fallback(|read| read.operation_flags())?;
        Ok(DropChangesDto::new(
            changes,
            flags.rebase_merge || flags.rebase_apply,
        ))
    }

    pub fn reword(&mut self, id: &str, message: &str) -> Result<Snapshot, ApiError> {
        if message.trim().is_empty() {
            return Err(ApiError::new(
                "commit.empty_message",
                "commit.empty_message",
            ));
        }
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        self.write.reword(oid, message).map_err(api_error)?;
        self.snapshot()
    }

    pub fn merge(
        &mut self,
        target: &str,
        no_ff: bool,
        message: Option<&str>,
    ) -> Result<MergeOutcomeDto, ApiError> {
        let oid = Oid::from_hex(target).map_err(|_| ApiError::invalid_oid(target))?;
        let outcome = self.write.merge(oid, no_ff, message).map_err(api_error)?;
        Ok(outcome.into())
    }

    pub fn rebase_state(&self) -> Result<RebaseStateDto, ApiError> {
        let flags = self.read_with_fallback(|read| read.operation_flags())?;
        Ok(RebaseStateDto {
            in_progress: flags.rebase_merge || flags.rebase_apply,
            conflicts: flags.unmerged_paths,
        })
    }

    pub fn start_rebase(
        &mut self,
        upstream: &str,
        new_base: Option<&str>,
        todo: Option<RebaseTodoDto>,
    ) -> Result<Snapshot, ApiError> {
        let upstream = Oid::from_hex(upstream).map_err(|_| ApiError::invalid_oid(upstream))?;
        let new_base = match new_base {
            Some(value) => Some(Oid::from_hex(value).map_err(|_| ApiError::invalid_oid(value))?),
            None => None,
        };
        let todo_text = match todo {
            Some(todo) => {
                let mut entries = Vec::with_capacity(todo.entries.len());
                for entry in &todo.entries {
                    let id =
                        Oid::from_hex(&entry.id).map_err(|_| ApiError::invalid_oid(&entry.id))?;
                    entries.push(RebaseEntry {
                        action: rebase_action(entry.action),
                        id,
                        summary: entry.summary.clone(),
                    });
                }
                let todo = RebaseTodo::new(entries);
                todo.validate()
                    .map_err(|error| ApiError::new("rebase.invalid_todo", error.message_key()))?;
                Some(todo.render())
            }
            None => None,
        };
        self.write
            .rebase_onto(upstream, new_base, todo_text.as_deref())
            .map_err(api_error)?;
        self.snapshot()
    }

    pub fn rebase_continue(&mut self) -> Result<Snapshot, ApiError> {
        self.write.rebase_continue().map_err(api_error)?;
        self.snapshot()
    }

    pub fn rebase_skip(&mut self, ack: bool) -> Result<Snapshot, ApiError> {
        self.rebase_step_allows_unrelated_work("rebase.skip_drops_unrelated_work", ack)?;
        self.write.rebase_skip().map_err(api_error)?;
        self.snapshot()
    }

    pub fn rebase_abort(&mut self, ack: bool) -> Result<Snapshot, ApiError> {
        self.rebase_step_allows_unrelated_work("rebase.abort_drops_unrelated_work", ack)?;
        self.write.rebase_abort().map_err(api_error)?;
        self.snapshot()
    }

    /// Refuse a sequencer step that ends the rebase while the worktree holds changes
    /// belonging to neither the rebase nor the commit being dropped, unless the caller
    /// acknowledges the loss.
    ///
    /// Skip used to be ungated on the reasoning that it is the ordinary answer at a
    /// conflict stop and a dialog on every click trains a user to press OK without
    /// reading (the sentence still stands, and is why the acknowledgement is opt-in
    /// rather than a modal). What was not known then is what skip costs *besides* the
    /// commit: measured on git 2.56.0.windows.2 in `.tmp/r85-skipfacts.log`, with a
    /// rebase paused on a conflict, an edit to a tracked file that the dropped commit
    /// never touched is reverted at **rc 0** while git prints
    /// `Successfully rebased and updated refs/heads/main.` (S3: `other.txt` back to
    /// `other`, empty status). rc 0 means the write lane has nothing to report, so the
    /// engine's only remaining duty is not to pretend. The same shape held for a staged
    /// edit (round 84, `.tmp/r84-guardfacts.log` B1/B2), for a staged deletion (S5), and
    /// for **abort** (S6: `other.txt` staged during the pause, then `other` again), which
    /// is why one predicate covers both verbs.
    ///
    /// Three measured facts fix the predicate, and together they are why it is neither
    /// "anything is dirty" nor a diff against the dropped commit:
    /// - **conflict rows are exempt** (S1: at a conflict pause the unmerged paths are
    ///   `UU a.txt` in this same read). Counting them would refuse the ordinary answer at
    ///   every stop — the failure mode the UI docblock rejects — and they are the paths
    ///   the sequencer is rewriting anyway.
    /// - **untracked rows are exempt** (S4: `scratch.txt` survives with its bytes): naming
    ///   them would overstate the loss. Same exemption the hard-reset confirmation uses,
    ///   so both guards speak one vocabulary.
    /// - **a staged resolution is deliberately NOT exempt**: staging one writes an
    ///   ordinary row, which this predicate counts, and that is correct rather than
    ///   imprecise — skip drops the resolutions for the *other* conflicted files too,
    ///   which is the loss the UI guard had already documented on the strength of round
    ///   84. The same reasoning covers an unrelated edit that happens to still be
    ///   unstaged (S3).
    ///
    /// Deliberately **not** refined by the dropped commit's paths, even though they are
    /// readable (S1 answers `REBASE_HEAD~1..REBASE_HEAD` at rc 0): S2 and S3 show both
    /// kinds of dirty path die, so the exemption would remove true warnings and add up to
    /// three spawns per click, silently degrading to no exemption at the `edit` and
    /// `--apply` pauses where the markers name no commit. A guard that reads more and
    /// refuses the same things is only more expensive.
    ///
    /// `ack` is the codebase's shape for a destructive step the user has actually seen:
    /// the command field is required and defaults to `false`, because a `bool` with a
    /// serde default lets a caller forget that it exists
    /// (`api::advanced::SubmoduleUpdateRequestDto::force`). The check lives here, after
    /// the read, because the refusal exists to be seen: the UI lane that shows the
    /// confirmation sends `true`, while a keyboard shortcut, a command-palette entry or
    /// the JSON command surface gets a refusal naming the count instead of success at
    /// rc 0 (D148: 「UI 挡住了」 is not an argument for a write lane's honesty).
    fn rebase_step_allows_unrelated_work(
        &self,
        message_key: &'static str,
        ack: bool,
    ) -> Result<(), ApiError> {
        if ack {
            return Ok(());
        }
        let foreign = self
            .merged_changes()?
            .iter()
            .filter(|change| {
                !matches!(
                    change.kind,
                    crate::domain::change::ChangeKind::Conflict
                        | crate::domain::change::ChangeKind::Untracked
                )
            })
            .count();
        if foreign == 0 {
            return Ok(());
        }
        Err(ApiError::new(message_key, message_key).with_context(foreign.to_string()))
    }

    pub fn mark_resolved(&mut self, paths: &[String]) -> Result<Snapshot, ApiError> {
        let paths = self.parse_paths(paths)?;
        let changes = self.merged_changes()?;
        self.mark_resolved_allowed(&changes, &paths)?;
        self.write.mark_resolved(&paths).map_err(api_error)?;
        self.snapshot()
    }

    /// Refuse "mark resolved" for any path whose row is a delete/modify conflict.
    ///
    /// The UI already disables the entry for exactly these rows
    /// (`ui/src/lib/conflictOps.ts::markResolvedAmbiguousStates`, gated by
    /// `ui/src/lib/__tests__/markResolvedGate.test.ts`), and this method is not
    /// written for the menu — it is written because the menu is not the only
    /// dispatch source, and the engine must not need one to be honest. The lane is
    /// `git add -A`, and on these two states it *succeeds* while taking a decision
    /// nobody asked for: the stages clear, the version still sitting on disk gets
    /// re-staged, and the merge commits in the **keep** direction with rc 0
    /// (`.tmp/resolveremove-1212/out2.log` `p2_addA_del_mod` / `p2_addA_mod_del`;
    /// the same measurement `RemoveAction::RemovesWithWorktreeDelete` is written
    /// against). Every other conflict state is exempt on purpose — for AA/UU the
    /// worktree content *is* the user's answer, and for AU/UA there is no surviving
    /// version to keep by accident.
    ///
    /// The predicate is [`crate::domain::change::ConflictState::removal_policy`]
    /// rather than a second state table: the states where `add -A` silently keeps a
    /// side are exactly the states where the honest answer is a removal, and if a
    /// future reclassification moves an arm, both directions move together instead
    /// of one guard drifting ahead of the other.
    ///
    /// It reads the same [`Change`] rows the panel was drawn from, the posture
    /// [`Self::removal_allowed`] takes for the opposite verb, for the same reason:
    /// the question is "is the row you clicked still the row you would be acting
    /// on", and only the rows answer it. `conflict: None` passes — an absent state
    /// is "not unmerged"/unverified, and inventing a refusal for it would disable
    /// mark-resolved on plain rows.
    ///
    /// `save_resolution` deliberately does **not** go through here. That lane has
    /// the user's merged text in hand: writing it and staging it is the content
    /// decision this method exists to make sure nobody takes silently, so
    /// refusing it would block the one verb that answers these rows honestly.
    fn mark_resolved_allowed(
        &self,
        changes: &[Change],
        paths: &[RepoPath],
    ) -> Result<(), ApiError> {
        for path in paths {
            let state = changes
                .iter()
                .filter(|change| change.path == *path)
                .find_map(|change| change.conflict);
            let Some(state) = state else { continue };
            if state.removal_policy()
                == crate::domain::change::RemoveAction::RemovesWithWorktreeDelete
            {
                return Err(ApiError::new(
                    "conflict.mark_resolved_side_kept",
                    "conflict.mark_resolved_side_kept",
                )
                .with_context(format!("{} ({})", path.as_str(), state.code())));
            }
        }
        Ok(())
    }

    /// Resolve conflicts by **removing** the path: the user's answer to a
    /// delete-side conflict is "this file should be gone".
    ///
    /// This is not `mark_resolved` with a flag, and the reason is a measurement
    /// rather than a style preference. On the two states this lane accepts,
    /// `mark_resolved`'s `git add -A` clears the stages and then **stages the
    /// surviving version**: `.tmp/rmlane-1212/out4.log`, real merges on both arms,
    /// the surviving copy present on disk as git's own "Version … left in tree"
    /// message promises — `git add -A -- ':(literal)t.txt'` returns rc 0 with
    /// `ls-files -u` empty and the index row `100644 <surviving blob> 0 t.txt`,
    /// file still on disk. The user asked for a deletion, the stages look
    /// resolved, and the next commit records the file. `git rm` is the one form
    /// measured to satisfy both halves (stages cleared *and* the worktree file
    /// removed, `MERGE_HEAD` left alone so the continue still happens —
    /// `.tmp/rmlane-1212/out7.log`), and it is a separate verb so the obligation
    /// cannot be passed over. See
    /// [`RemoveAction::RemovesWithWorktreeDelete`](crate::domain::change::RemoveAction::RemovesWithWorktreeDelete).
    ///
    /// The eligibility rule is the domain's, unchanged:
    /// [`ConflictState::removal_policy`] answers for one state and this method
    /// asks it, so no layer restates which codes may be removed. The check is
    /// made twice on purpose — here from the change rows the panel just drew, and
    /// again in the write adapter against the index it is about to modify. They
    /// read different moments, and the second one is the one that bounds the
    /// damage: a row that drifted since the render (resolved in another terminal,
    /// re-conflicted by a stash pop) must not be deleted on the strength of a
    /// stale menu. The write adapter also refuses a path its own index does not
    /// list as unmerged in a removable state.
    pub fn resolve_by_removal(&mut self, paths: &[String]) -> Result<Snapshot, ApiError> {
        let paths = self.parse_paths(paths)?;
        let changes = self.merged_changes()?;
        self.removal_allowed(&changes, &paths)?;
        self.write.resolve_by_removal(&paths).map_err(api_error)?;
        self.snapshot()
    }

    /// Refuse removal for any path whose row does not carry a conflict state the
    /// domain resolves by removal.
    ///
    /// Reads the same [`Change`] rows the panel was rendered from, which is the
    /// posture [`Self::untracked_only`] takes for the other destructive per-path
    /// verb for the same reason: the question is "is the thing you clicked still
    /// the thing you would be acting on", and only the rows answer it.
    ///
    /// `conflict: None` refuses. That is a real state rather than a placeholder —
    /// a producer that reports conflicts as a bare path set returns it (documented
    /// on the field) — and an absent state has no policy to consult, so deleting
    /// the file would be acting on an unknown.
    fn removal_allowed(&self, changes: &[Change], paths: &[RepoPath]) -> Result<(), ApiError> {
        if paths.is_empty() {
            return Err(ApiError::new(
                "conflict.removal_nothing_selected",
                "conflict.removal_nothing_selected",
            ));
        }
        for path in paths {
            // Not "the first row for this path": the state lives on the conflict
            // row, and a path can carry other rows at the same time (a rename/delete
            // conflict keeps its sidecars). `find_map` takes the state wherever the
            // engine wrote it, so the decision cannot depend on row order.
            let state = changes
                .iter()
                .filter(|change| change.path == *path)
                .find_map(|change| change.conflict);
            let Some(state) = state else {
                return Err(ApiError::new(
                    "conflict.removal_not_unmerged",
                    "conflict.removal_not_unmerged",
                )
                .with_context(path.as_str()));
            };
            if state.removal_policy()
                != crate::domain::change::RemoveAction::RemovesWithWorktreeDelete
            {
                return Err(
                    ApiError::new("conflict.removal_blocked", "conflict.removal_blocked")
                        .with_context(format!("{} ({})", path.as_str(), state.code())),
                );
            }
        }
        Ok(())
    }

    /// Continue the current merge / cherry-pick / revert after resolving.
    pub fn continue_operation(&mut self, message: Option<&str>) -> Result<Snapshot, ApiError> {
        self.write.continue_operation(message).map_err(api_error)?;
        self.snapshot()
    }

    pub fn abort_operation(&mut self) -> Result<Snapshot, ApiError> {
        self.write.abort_operation().map_err(api_error)?;
        self.snapshot()
    }

    pub fn conflict_content(&self, path: &str) -> Result<ConflictContentDto, ApiError> {
        let repo_path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let stages = self.read_with_fallback(|read| read.conflict_stages(&repo_path))?;
        // A refused worktree side (`TooLarge` past the read gate) is the one
        // answer this lane must not fold into "no merged pane": the pane is
        // where the user would look for the giant file's content, so the
        // refusal rides `blob.too_large` with the size. Other read failures
        // keep the lane's existing tolerance — the three index stages still
        // drive the editor without a worktree half.
        let worktree =
            match self.read_with_fallback(|read| read.diff_content(&repo_path, None, None)) {
                Ok(pair) => pair
                    .worktree
                    .take_bytes_or_refuse(repo_path.as_str())
                    .map_err(api_error)?,
                Err(_) => None,
            };
        let binary = [&stages.base, &stages.ours, &stages.theirs, &worktree]
            .into_iter()
            .flatten()
            .any(|bytes| {
                bytes
                    .iter()
                    .take(crate::domain::diff::BINARY_SNIFF_BYTES)
                    .any(|byte| *byte == 0)
            });
        Ok(ConflictContentDto {
            path: path.to_string(),
            base: stages.base.as_deref().map(text_lossy),
            ours: stages.ours.as_deref().map(text_lossy),
            theirs: stages.theirs.as_deref().map(text_lossy),
            merged: worktree.as_deref().map(text_lossy),
            binary,
        })
    }

    /// Parsed conflict blocks for the three-way editor (2.9.2), enriched with
    /// the engine's judgement (2.10.3): per-block classification, the one-click
    /// action, the line offsets the rows highlight, file-level style evidence,
    /// and the engine-derived counts the 「2/5」 counter is built on. The
    /// worktree file may contain markers; marker-free resolutions yield zero
    /// blocks.
    ///
    /// This is the *baseline* read: it fixes the counter's denominator for the
    /// editing session. Every later answer comes from
    /// [`Self::edit_conflicts`]/[`Self::auto_apply_conflicts`] over the text the
    /// dialog is showing, so the counter's numerator is `conflict_count -
    /// open_count` and neither number is ever derived from local marker
    /// scanning. A resolved block has no markers, so it is not a block and the
    /// engine keeps no tally of it — there is nothing to tally that the text
    /// does not already say.
    pub fn conflict_detail(
        &self,
        path: &str,
    ) -> Result<crate::api::advanced::ConflictDetailDto, ApiError> {
        let content = self.conflict_content(path)?;
        let mut parse_error = None;
        let (blocks, style, conflict_count) = match (content.binary, content.merged.as_deref()) {
            (false, Some(text)) => match crate::domain::conflict::ConflictFile::parse(text) {
                Ok(file) => {
                    let blocks = file
                        .blocks_with_regions()
                        .map(|(block, region)| {
                            crate::api::advanced::ConflictBlockDto::from_block(
                                block,
                                region,
                                block.simple_resolution(),
                            )
                        })
                        .collect();
                    let count = file.conflict_count() as u32;
                    (blocks, Some(file.style().into()), count)
                }
                Err(error) => {
                    // Damaged markers used to parse into "zero blocks" and read
                    // as fully resolved. Report the engine's key instead.
                    parse_error = Some(error.message_key().to_string());
                    (Vec::new(), None, 0)
                }
            },
            _ => (Vec::new(), None, 0),
        };
        Ok(crate::api::advanced::ConflictDetailDto {
            path: content.path,
            blocks,
            merged: content.merged,
            binary: content.binary,
            style,
            conflict_count,
            parse_error,
        })
    }

    /// Applies the caller's per-block choices to the text it is showing
    /// (DESIGN 2.9.2 per-block Accept Left/Right/Both, 2.10.2 Apply Changes).
    ///
    /// `text` is authoritative rather than the worktree file because the dialog
    /// holds state the repository has not been given yet — typed lines in the
    /// result column, block choices not yet saved. Re-reading the file here
    /// would silently discard them, which is the difference between an editor and
    /// a form. Nothing is written and no snapshot is emitted, so this is
    /// read-only: the write the user actually means is
    /// [`Self::save_resolution`].
    pub fn edit_conflicts(
        &self,
        path: &str,
        text: &str,
        edits: &[crate::api::advanced::ConflictEditDto],
    ) -> Result<crate::api::advanced::ConflictEditOutcomeDto, ApiError> {
        use crate::api::advanced::ConflictEditOutcomeDto;
        // The path is never rewritten by this call, but an illegal one must not
        // travel through the engine and come back echoed by the save that
        // follows it.
        RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let engine_edits: Vec<crate::domain::conflict::ConflictEdit> =
            edits.iter().copied().map(Into::into).collect();
        let outcome =
            crate::domain::conflict::ConflictFile::edit(text, &engine_edits).map_err(|error| {
                ApiError::new(error.message_key(), error.message_key())
                    .with_context(path.to_string())
            })?;
        Ok(ConflictEditOutcomeDto::from_outcome(outcome))
    }

    /// The scoped "Apply All Non-Conflicting Changes" pass (DESIGN 2.10.3).
    /// Pure computation on the text the dialog is showing — same authority rule
    /// as [`Self::edit_conflicts`] — parse, plan under `scope`, derive the
    /// edits, splice. An empty decision list is a valid answer, not an error: on
    /// a git-default `merge`-style file every block is
    /// `IndeterminateWithoutBase`, and the empty plan is the engine refusing to
    /// guess (the baseline detail's `style` is what lets the UI say so).
    ///
    /// Revert needs no data from this response: the dialog restores the text it
    /// held before the click, and a block the user already resolved is not in
    /// the parse the edits index into, so a batch pass cannot overwrite a human
    /// decision — see [`ConflictFile::apply_auto`](crate::domain::conflict::ConflictFile::apply_auto).
    pub fn auto_apply_conflicts(
        &self,
        path: &str,
        text: &str,
        scope: crate::api::advanced::ConflictScopeDto,
    ) -> Result<crate::api::advanced::ConflictAutoApplyDto, ApiError> {
        use crate::api::advanced::{ConflictAutoApplyDto, ConflictAutoDecisionDto};
        RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let file = crate::domain::conflict::ConflictFile::parse(text).map_err(|error| {
            ApiError::new(error.message_key(), error.message_key()).with_context(path.to_string())
        })?;
        let plan = file.auto_plan(scope.into());
        let applied = file.apply_auto(&plan);
        let outcome = crate::domain::conflict::ConflictFile::edit(text, &applied.edits)
            // Unreachable in practice: a plan is decided from a text that just
            // parsed, and an edit either splices or leaves bytes alone. Kept as
            // a real error because "the engine contradicted itself" deserves to
            // surface rather than be papered over with an unwrap.
            .map_err(|error| {
                ApiError::new(error.message_key(), error.message_key())
                    .with_context(path.to_string())
            })?;
        let applied_count = applied.decisions.len() as u32;
        Ok(ConflictAutoApplyDto {
            outcome: crate::api::advanced::ConflictEditOutcomeDto::from_outcome(outcome),
            decisions: applied
                .decisions
                .into_iter()
                .map(ConflictAutoDecisionDto::from)
                .collect(),
            applied_count,
        })
    }

    /// The 「Resolve All Simple Conflicts」 batch *scan* (DESIGN.md 2.11.4 登记项 ⑥;
    /// product position: 列出候选 + 逐个可预览 + 明确不自动应用). Read-only like
    /// [`Self::edit_conflicts`] and [`Self::auto_apply_conflicts`] — and unlike
    /// those two it does touch the repository, so the contract needs stating:
    ///
    /// * The conflicted set comes from [`Self::merged_changes`], the same
    ///   status merge the change list renders; nothing is inferred.
    /// * Each covered file is read through [`Self::read_with_fallback`] on
    ///   `worktree_file_body` — the editor's own read lane — so a file the
    ///   editor would refuse (binary, encoding, oversized, missing) cannot
    ///   produce candidates here either. A refusal becomes a row
    ///   (`ConflictScanFileDto::Unreadable`) carrying the refusal's existing
    ///   `message_key`: an unreadable file must never silently disappear, or
    ///   the empty list would say 「没有」 where the truth is 「读不到」.
    /// * Nothing is written and no snapshot is emitted, so no trust gate
    ///   applies (the router calls this with `with_session`, as it does for
    ///   the previews and `lfs_status`). Acceptance stays per candidate on
    ///   the existing `SaveResolution` write lane; the sealed `not_applied`
    ///   marker on the answer is what lets the UI promise 「未应用」 in the
    ///   same breath as the candidate count.
    /// * Coverage and the [`conflictscan::SCAN_FILES_MAX`] cut are
    ///   [`conflictscan::plan_scan_coverage`]'s tested decision; a caller
    ///   selection is validated up front — an invalid path refuses the whole
    ///   call (the router's `invalid_path` posture) rather than being dropped,
    ///   because silently ignoring part of a selection is the same lie as
    ///   dropping an unreadable file.
    pub fn conflict_scan_batch(
        &mut self,
        scope_paths: Option<&[String]>,
    ) -> Result<conflictscan::ConflictScanDto, ApiError> {
        use crate::domain::conflict_scan::{scan_simple_conflicts, ConflictScanInput};
        use conflictscan::{
            ConflictScanDto, ConflictScanFileDto, ConflictScanRefusalDto, ConflictScanTotalsDto,
        };
        let selection: Option<BTreeSet<String>> = match scope_paths {
            Some(paths) => {
                let mut set = BTreeSet::new();
                for path in paths {
                    let validated =
                        RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
                    set.insert(validated.as_str().to_string());
                }
                Some(set)
            }
            None => None,
        };
        let conflicted: BTreeSet<String> = conflict_paths(&self.merged_changes()?);
        let conflicted_total = conflicted.len() as u32;
        let (covered, files_truncated) =
            conflictscan::plan_scan_coverage(&conflicted, selection.as_ref());

        // Phase 1: read every covered file through the editor lane, sorting
        // refusals into rows immediately. Phase 2 scans the texts that made
        // it. The split exists because `ConflictScanInput` borrows its text:
        // the owned bodies live in this function, the scan must see them all
        // at once, and a refusal must never abort its siblings.
        let mut rows: Vec<ConflictScanFileDto> = Vec::new();
        let mut bodies: Vec<(String, String)> = Vec::new();
        for path in &covered {
            let repo_path = RepoPath::from_git_output(path.clone());
            let answer = match self.read_with_fallback(|lane| lane.worktree_file_body(&repo_path)) {
                Ok(answer) => answer,
                Err(error) => {
                    // The read lane itself failed. The row carries the
                    // engine's own code+key so the panel can show details.
                    rows.push(ConflictScanFileDto::Unreadable {
                        path: path.clone(),
                        reason: ConflictScanRefusalDto::ReadFailed {
                            code: error.code,
                            message_key: error.message_key,
                        },
                    });
                    continue;
                }
            };
            let bytes = match answer {
                crate::ports::WorktreeFileBody::Present(bytes) => bytes,
                crate::ports::WorktreeFileBody::Absent => {
                    rows.push(ConflictScanFileDto::Unreadable {
                        path: path.clone(),
                        reason: ConflictScanRefusalDto::Missing,
                    });
                    continue;
                }
                crate::ports::WorktreeFileBody::NotFile => {
                    rows.push(ConflictScanFileDto::Unreadable {
                        path: path.clone(),
                        reason: ConflictScanRefusalDto::NotFile,
                    });
                    continue;
                }
                crate::ports::WorktreeFileBody::TooLarge { size } => {
                    rows.push(ConflictScanFileDto::Unreadable {
                        path: path.clone(),
                        reason: ConflictScanRefusalDto::TooLarge { size },
                    });
                    continue;
                }
            };
            // The refusal arms and their `edit.refuse.*` keys are one table
            // here (keys live on `EditableBody::message_key`; the arms are
            // 1:1 with them, `TooLarge` adding its measured size).
            let refusal = match crate::domain::editable::EditableText::classify(&bytes) {
                crate::domain::editable::EditableBody::Editable(text) => {
                    bodies.push((path.clone(), text.body));
                    None
                }
                crate::domain::editable::EditableBody::NotText => {
                    Some(ConflictScanRefusalDto::NotText)
                }
                crate::domain::editable::EditableBody::NotUtf8 => {
                    Some(ConflictScanRefusalDto::NotUtf8)
                }
                crate::domain::editable::EditableBody::TooLarge { size } => {
                    Some(ConflictScanRefusalDto::TooLarge { size: size as u64 })
                }
                crate::domain::editable::EditableBody::LoneCr => {
                    Some(ConflictScanRefusalDto::LoneCr)
                }
            };
            if let Some(reason) = refusal {
                rows.push(ConflictScanFileDto::Unreadable {
                    path: path.clone(),
                    reason,
                });
            }
        }

        // Phase 2: one domain call over the whole covered subset — the
        // domain's own sort, so rows and totals describe the same set.
        let inputs: Vec<ConflictScanInput<'_>> = bodies
            .iter()
            .map(|(path, text)| ConflictScanInput {
                path: RepoPath::from_git_output(path.clone()),
                text: text.as_str(),
            })
            .collect();
        let report = scan_simple_conflicts(&inputs);
        // `rows` holds exactly the read-lane refusals so far; the domain's
        // totals only ever counted the texts it received, so the refusal rows
        // are added into `files_unreadable` here — the header the panel
        // renders must match the rows it renders, or a binary conflict would
        // show as a row the count line denies (the same arithmetic the
        // 「读不到≠没有」 rule exists for, now on the totals side).
        let refused_before_scan = rows.len() as u32;
        for file in report.files {
            rows.push(file.into());
        }
        let mut totals = ConflictScanTotalsDto::from(report.totals);
        totals.files_unreadable += refused_before_scan;
        // One merged order (by path) so the panel is a plain list render of
        // refusal rows and scanned rows alike. The corrected `totals` must be
        // the one handed to the DTO below: passing `report.totals` here instead
        // would re-derive the wire totals from the domain's partial view and
        // silently undo the refusal accounting above.
        rows.sort_by(|a, b| a.path().cmp(b.path()));
        Ok(ConflictScanDto {
            not_applied: report.not_applied.into(),
            files: rows,
            totals,
            conflicted_files_total: conflicted_total,
            files_truncated,
        })
    }

    /// Writes the user's merged content back to the worktree and marks the path
    /// resolved (`git add`), per 2.9.2.
    ///
    /// Refuses a path the engine does not currently see as unmerged, and does so
    /// **before** touching the filesystem — see [`Self::resolution_target_allowed`].
    pub fn save_resolution(&mut self, path: &str, content: &str) -> Result<Snapshot, ApiError> {
        let relative = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let changes = self.merged_changes()?;
        self.resolution_target_allowed(&changes, &relative)?;
        let absolute = self.root.join(relative.as_str());
        if let Some(parent) = absolute.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                ApiError::new("conflict.write_failed", "conflict.write_failed")
                    .with_context(error.to_string())
            })?;
        }
        std::fs::write(&absolute, content.as_bytes()).map_err(|error| {
            ApiError::new("conflict.write_failed", "conflict.write_failed")
                .with_context(error.to_string())
        })?;
        self.write.mark_resolved(&[relative]).map_err(api_error)?;
        self.snapshot()
    }

    /// Refuse a resolution write for any path that has no unmerged row.
    ///
    /// The lane is `git add`, which succeeds on **any** path in the repository, so
    /// without this the verb is not "answer this conflict" but "overwrite this file
    /// and stage it" — a destructive write wearing a conflict label. Three real
    /// shapes make that reachable rather than theoretical: a stale editor whose row
    /// was resolved in another terminal or by a stash pop (the row is gone, the
    /// `add` still lands, and the user has just staged a file they never meant to
    /// touch); a typo'd or hand-built `saveResolution` command on the JSON lane
    /// (`router.rs:5465`, which is why a UI-side check is not an answer — the same
    /// reason as [`Self::mark_resolved_allowed`]); and a path that never was a
    /// conflict at all, whose previous text this call simply deletes.
    ///
    /// The check runs before `create_dir_all`, so a refusal leaves no trace: the old
    /// order created parent directories on the way to refusing nothing, which meant a
    /// mistyped path could litter the repository with empty folders.
    ///
    /// **A conflict row whose state is `None` passes.** [`Change::conflict`] documents
    /// `None` as what a lane reporting conflicts as a bare path set has to return, so
    /// the row still asserts "unmerged" while being unable to name which of the seven
    /// states it is; refusing would strand a legitimate resolution on the reader's
    /// inability to qualify it. The predicate is therefore the *row*, not the state —
    /// the opposite choice from [`Self::removal_allowed`], which deletes a file and so
    /// demands the state that justifies deleting it.
    ///
    /// No internal lane calls this method (the only caller is the router's trusted
    /// write lane, `router.rs:4714`), which is what makes a guard here safe to add
    /// where the same guard in the *adapter* would have blocked
    /// [`Self::mark_resolved`]'s honest sibling — see D148 ②.
    fn resolution_target_allowed(
        &self,
        changes: &[Change],
        path: &RepoPath,
    ) -> Result<(), ApiError> {
        let unmerged = changes.iter().any(|change| {
            change.path == *path && change.kind == crate::domain::change::ChangeKind::Conflict
        });
        if unmerged {
            return Ok(());
        }
        Err(ApiError::new(
            "conflict.save_resolution_not_unmerged",
            "conflict.save_resolution_not_unmerged",
        )
        .with_context(path.as_str()))
    }

    pub fn apply_patch(&mut self, request: &PatchRequestDto) -> Result<Snapshot, ApiError> {
        if request.patch.trim().is_empty() {
            return Err(ApiError::new("patch.empty", "patch.empty"));
        }
        self.write
            .apply_patch(&request.patch, request.cached, request.three_way)
            .map_err(api_error)?;
        self.snapshot()
    }

    /// Read-only preview of the same request (DESIGN.md 2.14.3 「预览」). Same
    /// empty-input refusal as [`Self::apply_patch`] so the dialog's Apply and
    /// Preview buttons can never disagree about what counts as a patch, and the
    /// verdict comes from `write` without a read-lane fallback — a preview
    /// computed by a different engine than the one about to apply would be a
    /// prediction, not an answer.
    pub fn preview_patch(
        &mut self,
        request: &PatchRequestDto,
    ) -> Result<PatchPreviewDto, ApiError> {
        if request.patch.trim().is_empty() {
            return Err(ApiError::new("patch.empty", "patch.empty"));
        }
        let preview = self
            .write
            .preview_patch(&request.patch, request.cached, request.three_way)
            .map_err(api_error)?;
        Ok(PatchPreviewDto::new(preview, request.three_way))
    }

    pub fn blame(&self, path: &str, rev: Option<&str>) -> Result<BlameDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let rev = match rev {
            Some(value) => Some(Oid::from_hex(value).map_err(|_| ApiError::invalid_oid(value))?),
            None => None,
        };
        let lines = self.read_with_fallback(|read| read.blame(&path, rev))?;
        Ok(BlameDto {
            lines: lines.into_iter().map(Into::into).collect(),
        })
    }

    pub fn file_history(
        &self,
        path: &str,
        rev: Option<&str>,
        limit: u32,
    ) -> Result<CommitListDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        // A revision is a single commit tip, resolved through the same read lane
        // that serves blame and compare entries. An unknown spec is an error,
        // never an empty history. `None` keeps the original HEAD-scoped request
        // exactly as it was.
        let rev = match rev {
            Some(value) => Some(
                self.read_with_fallback(|read| read.rev_parse(value))?
                    .ok_or_else(|| {
                        ApiError::new(crate::ports::E_UNKNOWN_REVISION, "revision.unknown")
                            .with_context(value)
                    })?,
            ),
            None => None,
        };
        let limit = limit.clamp(1, crate::app::MAX_LOG_PAGE) as usize;
        // Over-fetch by one and show `limit`: neither adapter can answer "was that
        // everything?" (see [`CommitListDto::has_more`]), and the extra row is one
        // commit of walk, not one page. Same shape as [`Self::push_preview`].
        let page = bounded::Page::from_overfetch(
            self.read_with_fallback(|read| {
                read.file_history(&path, rev, bounded::overfetch(limit))
            })?,
            limit,
        );
        let commits = page.items;
        let has_more = page.has_more;
        let head = self.head()?;
        let current = head.as_ref().and_then(|info| info.branch.as_deref());
        let badges = self.ref_badges(current);
        Ok(CommitListDto {
            commits: commits
                .iter()
                .map(|meta| {
                    let refs = badges.get(&meta.id).cloned().unwrap_or_default();
                    CommitDto::from_meta(meta, &refs, current)
                })
                .collect(),
            has_more,
        })
    }

    /// Commits that a Push of `branch` would upload (2.11.3 preview).
    pub fn push_preview(
        &self,
        branch: &str,
        limit: u32,
    ) -> Result<crate::api::advanced::PushPreviewDto, ApiError> {
        let limit = limit.clamp(1, crate::app::MAX_LOG_PAGE) as usize;
        let refs = self.read.refs().map_err(api_error)?;
        let tip = refs
            .iter()
            .find(|reference| reference.name == format!("refs/heads/{branch}"))
            .map(|reference| reference.target)
            .ok_or_else(|| {
                ApiError::new("branch.not_found", "branch.not_found").with_context(branch)
            })?;
        let upstream = self.read.upstream_of_branch(branch).map_err(api_error)?;
        let upstream_tip = upstream.as_ref().and_then(|upstream| {
            refs.iter()
                .find(|reference| reference.name == upstream.remote_ref)
                .map(|reference| reference.target)
        });
        let metas = match upstream_tip {
            Some(upstream_tip) => {
                // Timed because this argv is priced in the same unit as the ordering walk, which is
                // a measured fact rather than an assumption: probe 13 (`.tmp/cg-probe13.log`, git
                // 2.56.0.windows.2) ran this exact command at 498 806 commits over a range *five
                // hundred commits deep* and measured 1 222 ms ungraphed against 26 ms graphed. The
                // range's own size is irrelevant because `upstream..tip` still has to walk the
                // history to find the merge base, so the cost is O(仓库) — the same slope the
                // constant in `domain/commitgraph.rs` was derived from (2.40 µs/commit measured here
                // against the 2.47 µs of `rev-list --count HEAD`).
                //
                // This is also the strongest user-facing case in the feature: the preview runs
                // before the user has decided anything, so a 1.2 s stall lands on the path where
                // they are least willing to wait, and it repeats on every keystroke that reopens it.
                let started = std::time::Instant::now();
                let metas = self.read_with_fallback(|read| {
                    read.ahead_commits(tip, upstream_tip, bounded::overfetch(limit))
                })?;
                let mut evidence = self.graph_walks.get();
                evidence.record(started.elapsed());
                self.graph_walks.set(evidence);
                metas
            }
            None => {
                // No upstream: everything on the first-parent chain would be
                // pushed; the DAG walker's first-parent page is the bounded view.
                self.read
                    .log(Some(tip), bounded::overfetch(limit))
                    .map_err(api_error)?
            }
        };
        let page = bounded::Page::from_overfetch(metas, limit);
        let metas = page.items;
        let has_more = page.has_more;
        let head = self.head()?;
        let current = head.as_ref().and_then(|info| info.branch.as_deref());
        let badges = self.ref_badges(current);
        Ok(crate::api::advanced::PushPreviewDto {
            commits: metas
                .iter()
                .map(|meta| {
                    let refs = badges.get(&meta.id).cloned().unwrap_or_default();
                    CommitDto::from_meta(meta, &refs, current)
                })
                .collect(),
            has_more,
        })
    }

    pub fn reflog(&self, limit: u32) -> Result<ReflogDto, ApiError> {
        let limit = limit.clamp(1, crate::app::MAX_LOG_PAGE) as usize;
        // Over-fetched for the reason spelled out on [`ReflogDto::has_more`]: the two
        // adapters disagree about what a short page means, so the only answer that
        // holds on both is the one backed by a row that was fetched on purpose.
        let page = bounded::Page::from_overfetch(
            self.read_with_fallback(|read| read.reflog(bounded::overfetch(limit)))?,
            limit,
        );
        Ok(ReflogDto {
            entries: page.items.into_iter().map(Into::into).collect(),
            has_more: page.has_more,
        })
    }

    /// Stages only the selected hunks of one file (2.9.1 hunk tier). The index
    /// content is built by applying the selected hunks to HEAD's blob, then a
    /// patch HEAD -> index is applied with `git apply --cached` semantics.
    ///
    /// `context`/`strategy` are the viewer's partition inputs — see
    /// [`require_honest_hunk_partition`] for why the strategy is verified but
    /// never adopted, and [`RepoCommand::StageHunks`] for why the context is
    /// load-bearing rather than cosmetic.
    pub fn stage_hunks(
        &mut self,
        path: &str,
        hunks: &[u32],
        context: Option<u8>,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<Snapshot, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        if hunks.is_empty() {
            return Err(ApiError::new(
                "stage.nothing_selected",
                "stage.nothing_selected",
            ));
        }
        let pair = self
            .read
            .diff_content(&path, None, None)
            .map_err(api_error)?;
        // The staging lane needs both sides' bytes to rebuild the desired
        // index content — a refused side is neither "no old content" nor an
        // empty file, it is the read gate's answer, and writing the index from
        // a defaulted empty side would stage a truncation the user never
        // asked for. Honest error, size in the context.
        let old_bytes = pair
            .base
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let new_bytes = pair
            .worktree
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let old_exists = old_bytes.is_some();
        let new_exists = new_bytes.is_some();
        let old_bytes = old_bytes.unwrap_or_default();
        let new_bytes = new_bytes.unwrap_or_default();
        require_projectable_content(false, path.as_str(), [&old_bytes, &new_bytes])?;
        let context = context_lines(context);
        require_honest_hunk_partition(&old_bytes, &new_bytes, strategy, context, path.as_str())?;
        let strategy = WhitespaceStrategy::DoNotIgnore;
        let selected: BTreeSet<usize> = hunks.iter().map(|index| *index as usize).collect();
        // One projection for both grains: `unstage_hunks` already calls
        // `hunk_grain::project_hunks`, and `stage_hunks` carried its own copy of
        // the same walk — which is exactly how the two directions ended up with
        // different tail-newline answers to the same question. A stale index here
        // is the same stale selection the unstage lane refuses (ground truth (f)),
        // and the stage direction's `keep` is never empty (gated above as
        // `stage.nothing_selected`), so `Unchanged` cannot be produced.
        let desired_bytes =
            crate::domain::hunk_grain::project_hunks(&old_bytes, &new_bytes, &selected, context)
                .map_err(|failure| match failure {
                    crate::domain::hunk_grain::HunkProjection::Unchanged => {
                        ApiError::new("stage.nothing_selected", "stage.nothing_selected")
                    }
                    crate::domain::hunk_grain::HunkProjection::Stale { requested, present } => {
                        Self::stale_hunk_error(
                            "stage",
                            "HEAD vs worktree",
                            path.as_str(),
                            requested,
                            present,
                        )
                    }
                })?;
        // Old side is the HEAD tree entry; new side is what `git add` would
        // record for the worktree file (ModeSource::Worktree), which is exactly
        // the mode the staged result must carry — `git apply --cached` takes it
        // from these headers. An unborn HEAD cannot produce a readable `base`
        // blob, so `old_exists` is false here and the old mode is unrenderable
        // anyway; `mode_of` then honestly answers Unknown.
        let head_id = self.head()?.map(|info| info.id);
        let path_ref = [&path];
        let old_modes = match head_id {
            Some(head) => self.patch_modes(&path_ref, ModeSource::Commit(head)),
            None => BTreeMap::new(),
        };
        let new_modes = self.patch_modes(&path_ref, ModeSource::Worktree);
        let patch = crate::domain::patch::file_patch(
            path.as_str(),
            &old_bytes,
            &desired_bytes,
            Self::mode_of(&old_modes, &path),
            Self::mode_of(&new_modes, &path),
            old_exists,
            // Same rule as `stage_lines`, and for the same reason: an emptied result is
            // a staged *deletion* only when the file is gone from the worktree too.
            !desired_bytes.is_empty() || new_exists,
            strategy,
        );
        if patch.is_empty() {
            return self.snapshot();
        }
        self.write
            .apply_patch(&patch, true, false)
            .map_err(api_error)?;
        self.snapshot()
    }
    /// Stages individual diff lines (2.9.1 row tier). Left = HEAD line, right =
    /// worktree line. The projection is the shared `domain::stage_lines` walk
    /// (TASK §3.1) adopted on the New side; `unstage_lines` runs the same
    /// function on the Old side of the HEAD-vs-index diff.
    ///
    /// Contract change (TASK §1.4): a line number that no longer lands on a
    /// changed line of the recomputed diff is a *stale selection* and fails
    /// with `stage.stale_selection` instead of being silently ignored. The old
    /// silent-ignore could write index content the user never selected when the
    /// index drifted between render and click; the e2e baseline
    /// (`m4_operations::line_staging_projects_only_selected_lines`) selects only
    /// genuinely changed rows and is unaffected.
    pub fn stage_lines(
        &mut self,
        path: &str,
        lines: &[crate::api::advanced::StageLineDto],
    ) -> Result<Snapshot, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        if lines.is_empty() {
            return Err(ApiError::new(
                "stage.nothing_selected",
                "stage.nothing_selected",
            ));
        }
        let pair = self
            .read
            .diff_content(&path, None, None)
            .map_err(api_error)?;
        // The staging lane needs both sides' bytes to rebuild the desired
        // index content — a refused side is neither "no old content" nor an
        // empty file, it is the read gate's answer, and writing the index from
        // a defaulted empty side would stage a truncation the user never
        // asked for. Honest error, size in the context.
        let old_bytes = pair
            .base
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let new_bytes = pair
            .worktree
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let old_exists = old_bytes.is_some();
        let new_exists = new_bytes.is_some();
        let old_bytes = old_bytes.unwrap_or_default();
        let new_bytes = new_bytes.unwrap_or_default();
        require_projectable_content(false, path.as_str(), [&old_bytes, &new_bytes])?;
        let strategy = WhitespaceStrategy::DoNotIgnore;
        let diff = crate::domain::diff::FileDiff::compute(
            &old_bytes,
            &new_bytes,
            strategy,
            crate::domain::diff::DEFAULT_CONTEXT,
        );
        let (left, right) = split_selection(lines);
        let desired_bytes = crate::domain::stage_lines::project_index(
            &old_bytes,
            &new_bytes,
            &diff,
            &left,
            &right,
            crate::domain::stage_lines::AdoptSide::New,
        )
        .map_err(|error| projection_error("stage", error, path.as_str()))?;
        // Same mode sources as `stage_hunks`, for the same reasons: old side is
        // the HEAD tree entry, new side is what `git add` would record here.
        let head_id = self.head()?.map(|info| info.id);
        let path_ref = [&path];
        let old_modes = match head_id {
            Some(head) => self.patch_modes(&path_ref, ModeSource::Commit(head)),
            None => BTreeMap::new(),
        };
        let new_modes = self.patch_modes(&path_ref, ModeSource::Worktree);
        let patch = crate::domain::patch::file_patch(
            path.as_str(),
            &old_bytes,
            &desired_bytes,
            Self::mode_of(&old_modes, &path),
            Self::mode_of(&new_modes, &path),
            old_exists,
            // Whether the *index* ends up holding an entry, not whether the worktree
            // does: the two disagree exactly when the selection empties a file that
            // still exists on disk (an intentionally emptied file stages as `""`, not
            // as a deletion), and they agree everywhere else. Passing `true` here — or
            // `new_exists` alone — makes `file_patch` emit `+++ b/<path>` for an empty
            // result, which stages an empty *file* where the user selected the last
            // remaining deletion of a removed file. `unstage_lines` already derives its
            // flag this way (`!desired_bytes.is_empty()`), so both directions now
            // answer the same question from the same kind of fact.
            !desired_bytes.is_empty() || new_exists,
            strategy,
        );
        if patch.is_empty() {
            return self.snapshot();
        }
        self.write
            .apply_patch(&patch, true, false)
            .map_err(api_error)?;
        self.snapshot()
    }

    /// Un-stages individual diff lines (TASK-line-unstage §1.2). The definition
    /// is the mirror image of `stage_lines`: take `diff(H, I)`, drop the
    /// selected Added lines from the index, restore the selected Removed lines
    /// into it, keep unselected changed lines as the index has them, copy the
    /// rest from HEAD — the same `project_index` walk with `AdoptSide::Old`.
    /// The worktree `W` is never touched: every write goes through
    /// `apply_patch(cached = true)`, which only mutates the index.
    ///
    /// Shapes the row-wise definition cannot express are honest-rejected with
    /// their own stable code (TASK §1.3) rather than degrading to a whole-file
    /// reset. The gate order and its git-behaviour claims are measured in
    /// `.tmp/lu-probe/probe.log` (git 2.56.0.windows.2):
    /// - §Q4/§Q6: stage-0 reads of gitlinks and unmerged paths fail, and both
    ///   read lanes map that to `None`, so "staged row exists but both sides of
    ///   the pair are `None`" identifies the gitlink/unmerged residue without a
    ///   new error code from the adapters.
    /// - §Q1b: a new file has no HEAD side to project back onto, and removing
    ///   its index entry via the reverse patch *succeeds* (rc 0) — which would
    ///   silently unstage the whole file. It must be rejected at the definition
    ///   level (`unstage.new_file`), not by an apply failure.
    /// - §Q2: `git apply --cached` matches the patch preimage against the
    ///   *index* content, so the patch here is regenerated as `I -> I'` (a
    ///   stale worktree-derived patch is rejected with rc 1); `file_patch`
    ///   re-derives hunks from the full byte pair, so context is always
    ///   sufficient even for a half-hunk selection (§Q5a).
    /// - §Q1a: when `I'` lands exactly on HEAD the entry is restored to the
    ///   HEAD version (not deleted), which is what makes a full selection
    ///   self-consistent with the existing whole-file unstage.
    pub fn unstage_lines(
        &mut self,
        path: &str,
        lines: &[crate::api::advanced::StageLineDto],
    ) -> Result<Snapshot, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        if lines.is_empty() {
            return Err(ApiError::new(
                "unstage.nothing_selected",
                "unstage.nothing_selected",
            ));
        }
        let changes = self.merged_changes()?;
        // Conflicts belong to the conflict editor (2.10.2); the same
        // blocked-while-conflicted posture as commit/rollback.
        if changes
            .iter()
            .any(|change| change.path == path && change.kind == ChangeKind::Conflict)
        {
            return Err(
                ApiError::new("unstage.conflicts_blocked", "unstage.conflicts_blocked")
                    .with_context(path.as_str()),
            );
        }
        let Some(row) = changes
            .iter()
            .find(|change| change.path == path && change.stage == Stage::Staged)
        else {
            return Err(
                ApiError::new("unstage.nothing_staged", "unstage.nothing_staged")
                    .with_context(path.as_str()),
            );
        };
        // A rename's line numbers address two different paths; the row-wise
        // definition (one path, HEAD side vs index side) cannot express it.
        if row.kind == ChangeKind::Renamed {
            return Err(
                ApiError::new("unstage.rename", "unstage.rename").with_context(path.as_str())
            );
        }
        let pair = self.read_with_fallback(|read| {
            read.diff_scope(&path, crate::ports::DiffScope::HeadToIndex)
        })?;
        // A refused side (`TooLarge`) is neither the gitlink residue nor the
        // new-file shape this gate classifies below — the content exists, the
        // reader refused to load it — and projecting lines over content this
        // lane cannot see would write the index blind. Same honest error the
        // blob consumers (`take_blob`) and staging lanes already give.
        let index = pair
            .worktree
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let head = pair
            .base
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let index_exists = index.is_some();
        let index_bytes = index.unwrap_or_default();
        let Some(head_bytes) = head else {
            // Both sides unreadable while a staged row exists: stage-0 (and
            // HEAD-blob) reads fail exactly for gitlinks and unmerged residue
            // (probe §Q4/§Q6), and conflicts were gated above — so this is the
            // gitlink lane. Only the index side missing is a staged *deletion*,
            // which the definition does express (every HEAD line is a Removed
            // line to restore), so it is not rejected here.
            if index_bytes.is_empty() && !index_exists {
                return Err(
                    ApiError::new("unstage.gitlink", "unstage.gitlink").with_context(path.as_str())
                );
            }
            return Err(
                ApiError::new("unstage.new_file", "unstage.new_file").with_context(path.as_str())
            );
        };
        // Binary and oversized content has no trustworthy line boundaries
        // (`FileDiff` sniffs both sides; an oversized file is not even read in
        // full), so partial line projection over it could not be honest.
        require_projectable_content(true, path.as_str(), [&head_bytes, &index_bytes])?;
        let strategy = WhitespaceStrategy::DoNotIgnore;
        let diff = crate::domain::diff::FileDiff::compute(
            &head_bytes,
            &index_bytes,
            strategy,
            crate::domain::diff::DEFAULT_CONTEXT,
        );
        let (left, right) = split_selection(lines);
        let desired_bytes = crate::domain::stage_lines::project_index(
            &head_bytes,
            &index_bytes,
            &diff,
            &left,
            &right,
            crate::domain::stage_lines::AdoptSide::Old,
        )
        .map_err(|error| projection_error("unstage", error, path.as_str()))?;
        // Nothing actually leaves the index: answer with a fresh snapshot
        // instead of a no-op patch (which `git apply` would reject anyway).
        if desired_bytes == index_bytes {
            return self.snapshot();
        }
        // Preimage = the index blob, not HEAD: `--cached` matches against the
        // index content (probe §Q2), and `file_patch` regenerates fully
        // contextual hunks from the byte pair, so the hunk context question of
        // §Q5a does not apply to regenerated patches.
        // Both patch sides *are* the index, so one index read serves both: the
        // modes are equal by construction (no `old mode`/`new mode` lines —
        // correct, an unstage changes no mode), and a staged deletion's
        // `deleted file mode` gets the honest entry mode instead of a guess.
        let path_ref = [&path];
        let index_modes = self.patch_modes(&path_ref, ModeSource::Index);
        let patch = crate::domain::patch::file_patch(
            path.as_str(),
            &index_bytes,
            &desired_bytes,
            Self::mode_of(&index_modes, &path),
            Self::mode_of(&index_modes, &path),
            true,
            !desired_bytes.is_empty(),
            strategy,
        );
        if patch.is_empty() {
            return self.snapshot();
        }
        self.write
            .apply_patch(&patch, true, false)
            .map_err(api_error)?;
        self.snapshot()
    }

    /// Unstages only the selected hunks of one file (2.9.1 hunk tier, reverse
    /// direction; TASK-hunk-grain §3.2). The index keeps every staged hunk the
    /// user did *not* select: the desired content is rebuilt by forward
    /// projection from the HEAD blob and the current index bytes
    /// (`domain::hunk_grain::project_hunks`, base = HEAD, target = index,
    /// keep = complement of the selection), then `diff(current index, desired)`
    /// is applied with `git apply --cached` semantics. The worktree is never
    /// touched.
    ///
    /// Not a reverse-apply: `git apply -R` of the original stage-time patch
    /// fails the moment the pre-image drifted (TASK ground truth (b), measured
    /// on 2.56.0.windows.2). The projection recomputes the diff from both
    /// sides' current bytes, so a stale pre-image cannot occur — but the hunk
    /// *indices* the UI holds can, and they are refused
    /// ([`RepoSession::stale_hunk_error`]), never silently dropped (ground truth (f)).
    ///
    /// `context`/`strategy` are the viewer's partition inputs, the same pair
    /// [`RepoSession::stage_hunks`] takes. They matter here for a sharper reason
    /// than staleness: the unstage projection keeps the *complement* of the
    /// selection, so a viewer partition that merged two strict hunks makes
    /// "unstage the file's only hunk" remove one of two — a partial unstage the
    /// user never asked for, with an in-range index that cannot be reported as
    /// stale. [`require_honest_hunk_partition`] refuses that case instead.
    pub fn unstage_hunks(
        &mut self,
        path: &str,
        hunks: &[u32],
        context: Option<u8>,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<Snapshot, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        if hunks.is_empty() {
            // Reuses the staging lane's code on purpose (TASK §3.2): the UI
            // sentence is "you asked me to move nothing".
            return Err(ApiError::new(
                "stage.nothing_selected",
                "stage.nothing_selected",
            ));
        }
        let changes = self.merged_changes()?;
        // Unmerged paths (index stages 1/2/3) are the case git's own
        // `apply --cached` silently writes through — measured: an apply over
        // `unmerged paths` reported rc=0 and left the unmerged entries in the
        // index (TASK ground truth (c)). Git relies on us to refuse. The line
        // lane answers `unstage.conflicts_blocked` here; the hunk lane carries
        // the code the brief proposes as shared across the direction pair
        // (TASK §2 (c)/§3.2), because the honest sentence is about the path,
        // not about the direction.
        if changes
            .iter()
            .any(|change| change.path == path && change.kind == ChangeKind::Conflict)
        {
            return Err(ApiError::new("stage.unmerged_path", "stage.unmerged_path")
                .with_context(path.as_str()));
        }
        let Some(row) = changes
            .iter()
            .find(|change| change.path == path && change.stage == Stage::Staged)
        else {
            return Err(
                ApiError::new("unstage.nothing_staged", "unstage.nothing_staged")
                    .with_context(path.as_str()),
            );
        };
        // A rename's hunk numbers address two different paths; the row-wise
        // definition (one path, HEAD side vs index side) cannot express it.
        // Same posture as `unstage_lines`.
        if row.kind == ChangeKind::Renamed {
            return Err(
                ApiError::new("unstage.rename", "unstage.rename").with_context(path.as_str())
            );
        }
        let pair = self.read_with_fallback(|read| {
            read.diff_scope(&path, crate::ports::DiffScope::HeadToIndex)
        })?;
        // Refused sides (`TooLarge`) are content this lane cannot see;
        // projecting over invisible bytes would write the index blind. Same
        // honest error as `unstage_lines`/`stage_hunks`.
        let index = pair
            .worktree
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let head = pair
            .base
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let index_exists = index.is_some();
        let index_bytes = index.unwrap_or_default();
        // Partition input resolved before either HEAD-side branch, so the
        // unborn-HEAD hunk count and the projection below answer from one value.
        // The refusal itself waits until each branch has answered its own more
        // specific gates (gitlink/new-file shape, binary), so a file that cannot
        // be partially unstaged at all reports that rather than a display setting.
        let context = context_lines(context);
        let Some(head_bytes) = head else {
            // No readable HEAD side while a staged row exists — the shapes
            // `unstage_lines` already classifies from the same probe (§Q4/§Q6):
            // both sides unreadable is the gitlink lane (unmerged residue reads
            // alike but was gated above), only the index side missing is the
            // staged-new-file shape.
            if index_bytes.is_empty() && !index_exists {
                return Err(
                    ApiError::new("unstage.gitlink", "unstage.gitlink").with_context(path.as_str())
                );
            }
            // The honest choice for unborn HEAD / staged new file that §3.2
            // asks for (both share the `old_exists == false` posture
            // `stage_hunks` documents at its HEAD handling): there is no
            // projection base, so a *partial* unstage cannot honestly rebuild
            // what the index should hold — refuse with `unstage.new_file`, the
            // same code the line lane gives this shape, which the UI renders
            // as "unstage the whole file instead". That whole-file exit *is*
            // reachable from here and is what a selection covering every hunk
            // asks for: `stage(path, false)` is git's own whole-file unstage.
            // The hunk count comes from the same recomputation rule the
            // projection uses — the diff of an empty HEAD side against the
            // index bytes. The partition gate runs first because both answers
            // below are computed *from* that count: a stale report saying
            // "hunk 3 of 2" to a user whose view shows three hunks would be a
            // lie about their own screen, and `unstage.new_file`'s "unstage the
            // whole file instead" would be an instruction built on a count they
            // cannot see. The gitlink shape above is a fact about the path, not
            // about any view, so it keeps priority.
            require_honest_hunk_partition(&[], &index_bytes, strategy, context, path.as_str())?;
            let present = crate::domain::diff::FileDiff::compute(
                &[],
                &index_bytes,
                WhitespaceStrategy::DoNotIgnore,
                context,
            )
            .hunks
            .len();
            let selected: BTreeSet<usize> = hunks.iter().map(|index| *index as usize).collect();
            if present > 0 {
                if let Some(&requested) = selected.iter().find(|index| **index >= present) {
                    return Err(Self::stale_hunk_error(
                        "unstage",
                        "unborn HEAD vs index",
                        path.as_str(),
                        requested,
                        present,
                    ));
                }
                if selected.len() == present {
                    return self.stage(&[path.as_str().to_string()], false);
                }
            }
            return Err(
                ApiError::new("unstage.new_file", "unstage.new_file").with_context(path.as_str())
            );
        };
        // Binary and oversized content has no trustworthy hunk boundaries
        // (`FileDiff` sniffs both sides; an oversized file is not even read in
        // full), so partial projection over it could not be honest. Same gate
        // as `unstage_lines`.
        require_projectable_content(true, path.as_str(), [&head_bytes, &index_bytes])?;
        // The binary gate above is a fact about the content, not about a view, so
        // it keeps priority; this one is a fact about the view, and it runs before
        // the count so that neither `stage.stale_selection` nor the complement can
        // be computed from a partition the user is not looking at.
        require_honest_hunk_partition(&head_bytes, &index_bytes, strategy, context, path.as_str())?;
        let strategy = WhitespaceStrategy::DoNotIgnore;
        // The contract side of the staged diff: hunk numbers are positions in
        // *this* recomputation (ground truth (f)). `project_hunks` recomputes
        // the diff again internally for the bytes — a whole-file diff is cheap
        // (ground truth (e) measured the preview pass as affordable) and
        // threading one diff through would move an API-level fact (staleness of
        // a caller's selection) into the domain walk, where it does not belong.
        let present =
            crate::domain::diff::FileDiff::compute(&head_bytes, &index_bytes, strategy, context)
                .hunks
                .len();
        let selected: BTreeSet<usize> = hunks.iter().map(|index| *index as usize).collect();
        if let Some(&requested) = selected.iter().find(|index| **index >= present) {
            return Err(Self::stale_hunk_error(
                "unstage",
                "HEAD vs index",
                path.as_str(),
                requested,
                present,
            ));
        }
        // The unstage projection keeps exactly what the user did *not* select.
        let keep: BTreeSet<usize> = (0..present)
            .filter(|index| !selected.contains(index))
            .collect();
        if keep.is_empty() {
            // Every staged hunk selected — the request is the whole-file
            // unstage. It goes through `stage(path, false)` (= git's own
            // whole-file unstage, `reset_paths`) rather than rendering the
            // projection, for two measured reasons: rendering
            // `file_patch(index, HEAD)` mis-encodes the case where HEAD's blob
            // is empty while the entry exists (the emptied desired side would
            // render as `deleted file mode`, which is wrong for an unstage —
            // the deletion rule in `stage_hunks` guards the other direction's
            // empty side, not this one), and `apply --cached` against an empty
            // new blob risks git's "new blob in result appears to be a patch"
            // refusal. Where the two routes agree (Modified, Added, staged
            // deletion, empty-in-HEAD file) `reset_paths` is byte-identical to
            // what the projection asks for, and it is the route the rest of
            // this file already trusts. The domain function still reports an
            // empty keep as `HunkProjection::Unchanged` — a declared outcome,
            // never a silent no-op; this call site is where "all selected"
            // gains its git-native meaning.
            return self.stage(&[path.as_str().to_string()], false);
        }
        let desired_bytes = match crate::domain::hunk_grain::project_hunks(
            &head_bytes,
            &index_bytes,
            &keep,
            context,
        ) {
            Ok(bytes) => bytes,
            // Both refusal arms are already gated at this call site (empty
            // keep above, out-of-range above); these matches document the
            // domain contract instead of papering over it, answering exactly
            // as the explicit gates do.
            Err(crate::domain::hunk_grain::HunkProjection::Unchanged) => head_bytes.clone(),
            Err(crate::domain::hunk_grain::HunkProjection::Stale { requested, present }) => {
                return Err(Self::stale_hunk_error(
                    "unstage",
                    "HEAD vs index",
                    path.as_str(),
                    requested,
                    present,
                ));
            }
        };
        // Nothing actually leaves the index: answer with a fresh snapshot
        // instead of a no-op patch (which `git apply` would reject anyway).
        if desired_bytes == index_bytes {
            return self.snapshot();
        }
        // The patch's pre-image is the CURRENT INDEX content, not HEAD:
        // `--cached` matches against the index (probe §Q2, as documented by
        // `unstage_lines`), and `git apply` is not idempotent — a HEAD-pre-image
        // patch replayed against index content fails the moment the two
        // differ, which is exactly the situation this function exists to fix.
        // Both patch sides *are* the index, so one index read serves both: the
        // modes are equal by construction (no `old mode`/`new mode` lines —
        // correct, an unstage changes no mode).
        let path_ref = [&path];
        let index_modes = self.patch_modes(&path_ref, ModeSource::Index);
        let patch = crate::domain::patch::file_patch(
            path.as_str(),
            &index_bytes,
            &desired_bytes,
            Self::mode_of(&index_modes, &path),
            Self::mode_of(&index_modes, &path),
            true,
            // Same deletion rule as `stage_hunks`/`unstage_lines`, for the same
            // reason: an emptied result is a staged *deletion* only when the
            // file is gone from the other side too. Here the all-selected
            // request already left through `reset_paths` above, so a wrongly
            // rendered deletion cannot reach this line.
            !desired_bytes.is_empty(),
            strategy,
        );
        if patch.is_empty() {
            return self.snapshot();
        }
        self.write
            .apply_patch(&patch, true, false)
            .map_err(api_error)?;
        self.snapshot()
    }

    /// 「还原此 Hunk」: restore selected hunks of one file's *worktree* content to
    /// HEAD and nothing else (DESIGN.md D101).
    ///
    /// # The baseline is HEAD, by ruling rather than by default
    ///
    /// The other two hunk lanes take HEAD↔index; this one takes HEAD↔worktree, and
    /// the reason is definitional: a revert answers "put back what the *commit*
    /// says", so the index — a draft of a commit that has not been made — cannot be
    /// the reference (D101 ①; D95 ④ already ruled the same for the whole-file
    /// 「还原」 row). That choice has one consequence worth stating: the *stale*
    /// verdict is recomputed against `diff(HEAD, worktree)`, so when the indices no
    /// longer line up, the side that moved may well be HEAD (a commit, a pull, or a
    /// rebase while the panel sat open). This is why the refusal key is
    /// `revert.stale_hunk` and not the staging lanes' `stage.stale_selection`, whose
    /// sentence blames the staging area this lane never reads.
    ///
    /// # What the session answers for
    ///
    /// [`crate::domain::hunk_revert::assess`] is pure and takes its facts; four of
    /// them do not exist in bytes and come from here:
    ///
    /// - **unmerged / renamed** ride the change rows (the same rows the panel drew),
    ///   so a click on a row the engine would refuse is refused from the very
    ///   evidence the user acted on;
    /// - **gitlink** comes from HEAD's tree, not from the pair. `BlobBytes::Absent`
    ///   on the HEAD side is genuinely ambiguous — gitlink, or unborn HEAD, or a
    ///   stage-0-less entry — and both readings refuse (the domain answers
    ///   `revert.new_file` / `revert.gitlink`) but not with the same sentence.
    ///   `tree_entries` is the only per-commit per-path oracle on the read port, and
    ///   it already distinguishes `TreeEntry::Submodule`; using it keeps the
    ///   distinction honest without inventing a byte heuristic for an entry whose
    ///   "content" is an OID. An unborn HEAD has no tree, hence `false`: the row
    ///   cannot be a gitlink when nothing is committed.
    /// - **the worktree token** is minted here from the bytes this very read
    ///   returned ([`crate::adapters::git2::blob_token`], the same stateless hasher
    ///   the ignore-file and inline-editor gates use). It is a content hash, so it
    ///   stays truthful no matter which lane served the read — the gix primary and
    ///   the git2 fallback both hand back the bytes, and only the session hashes
    ///   them. `viewed_token` is the panel's copy from the read that drew the hunk
    ///   list; comparing the two answers "is the file still what the user clicked
    ///   in", which the range check cannot: an out-of-date index may still be
    ///   perfectly in range while addressing different text.
    ///
    /// # What is *not* checked here
    ///
    /// Binary/oversized and lossy-encoding gates live in the domain, which classifies
    /// both sides itself — so this lane has no `require_projectable_content` call
    /// unlike the staging lanes, and must not gain one (a second gate would answer
    /// `stage.binary` on a row labelled Revert). Nor is the whole-file fast path
    /// routed to another command: selecting every hunk is `full_revert`, which still
    /// writes only the worktree (D95 ④).
    ///
    /// The write goes through
    /// [`crate::ports::GitWrite::save_worktree_file_body`] — the same gated worktree
    /// write the inline editor and 「取得此版本」 use — with the token just minted, so
    /// the write lane re-checks at rename time against the race the panel's token
    /// cannot see. Its refusals (`edit.save.*`) bubble untouched: they already carry
    /// the honest sentence for each.
    pub fn revert_hunks(
        &mut self,
        path: &str,
        hunks: &[u32],
        context: Option<u8>,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
        viewed_token: Option<&str>,
        confirm: bool,
    ) -> Result<hunk_revert_api::RevertOutcomeDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let selected: BTreeSet<usize> = hunks.iter().map(|index| *index as usize).collect();
        let context = context_lines(context);
        let display: Option<WhitespaceStrategy> = strategy.map(Into::into);
        let changes = self.merged_changes()?;
        // The row must still exist. Every fact below is read *live*, so a path whose
        // row was committed or discarded while the panel sat open would otherwise
        // answer "reverted N hunks" about a file with no changes left — the same
        // claim-vs-content guard `diff` applies to the two structural baselines,
        // restated for the lane that writes. `diff.not_changed` is the read side's
        // own sentence for this state, and it is true here too: the row the user
        // clicked is gone.
        if !changes.iter().any(|change| change.path == path) {
            return Err(
                ApiError::new("diff.not_changed", "diff.not_changed").with_context(path.as_str())
            );
        }
        let unmerged = changes
            .iter()
            .any(|change| change.path == path && change.kind == ChangeKind::Conflict);
        let renamed = changes
            .iter()
            .any(|change| change.path == path && change.kind == ChangeKind::Renamed);
        let gitlink = match self.read.head().map_err(api_error)? {
            Some(head) => self
                .read_with_fallback(|read| read.tree_entries(head.id, std::slice::from_ref(&path)))?
                .entries
                .into_iter()
                .any(|(_, kind)| kind == TreeEntry::Submodule),
            None => false,
        };
        // Two reads of one baseline, not one read of two pairs: the worktree pair
        // answers "what does the commit say vs what is on disk" — the hunks the panel
        // drew — and the index pair answers "where does the staged draft already
        // disagree", which is the only thing the confirmation question is about. Both
        // refuse a side the read gate would not load (`blob.too_large`) rather than
        // handing over an absence for content that exists (D65).
        let worktree_pair = self.read_with_fallback(|read| {
            read.diff_scope(&path, crate::ports::DiffScope::HeadToWorktree)
        })?;
        let head = worktree_pair
            .base
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let worktree = worktree_pair
            .worktree
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        let index = self
            .read_with_fallback(|read| {
                read.diff_scope(&path, crate::ports::DiffScope::HeadToIndex)
            })?
            .worktree
            .take_bytes_or_refuse(path.as_str())
            .map_err(api_error)?;
        // `None` when there is no file to hash; the domain then refuses
        // `revert.worktree_missing` from the missing side itself rather than from a
        // missing token, which keeps the sentence about the disk, not about the gate.
        let worktree_token = worktree
            .as_deref()
            .map(|bytes| crate::adapters::git2::blob_token(bytes).map_err(api_error))
            .transpose()?;
        let input = crate::domain::hunk_revert::HunkRevertInput {
            head: head.as_deref(),
            index: index.as_deref(),
            worktree: worktree.as_deref(),
            viewed_token,
            worktree_token: worktree_token.as_deref(),
            unmerged,
            renamed,
            gitlink,
            selected: &selected,
            display,
            context,
        };
        let decision = crate::domain::hunk_revert::assess(&input, confirm);
        // The only arm that writes is the one the session acts on; every other arm is
        // already a complete answer and crosses IPC as built (restore's shape, for the
        // same reason: the confirmation is of the question, not of a frozen write).
        let plan = match &decision {
            crate::domain::hunk_revert::HunkRevertDecision::Write(plan) => plan,
            other => {
                return Ok(
                    hunk_revert_api::RevertOutcomeDto::from_decision(other, path.as_str())
                        .expect("`from_decision` answers None only for `Write`, handled above"),
                )
            }
        };
        self.write
            .save_worktree_file_body(&path, &plan.bytes, worktree_token.as_deref())
            .map_err(api_error)?;
        // Refresh the cached snapshot before the answer travels, so the panes that
        // react to it read the file the write just produced (restore step 10).
        self.snapshot()?;
        Ok(hunk_revert_api::RevertOutcomeDto::done(plan))
    }

    /// The hunk tier's stale-selection refusal (TASK §3.2): the same code the
    /// line tier's `projection_error` answers with, the same refuse-never-
    /// silently-ignore contract (ground truth (f)), so the UI carries one
    /// sentence for both grains. The numbers ride in `context` (they are
    /// diagnostic detail, not message material).
    ///
    /// `direction` is the lane's own word for the tracing field and `pair` names
    /// the comparison that lane recomputed — "HEAD vs worktree" for staging,
    /// "HEAD vs index" for unstaging. Both lanes share one code by design, but the
    /// two counts describe different files, so a support log has to say which pair
    /// it counted.
    fn stale_hunk_error(
        direction: &str,
        pair: &str,
        path: &str,
        requested: usize,
        present: usize,
    ) -> ApiError {
        tracing::debug!(
            direction,
            requested,
            present,
            "stale hunk selection rejected"
        );
        ApiError::new("stage.stale_selection", "stage.stale_selection").with_context(format!(
            "{}: selected hunk {}, {} has {} hunk(s)",
            path, requested, pair, present
        ))
    }

    pub fn worktree_patch(
        &self,
        paths: &[String],
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        let changes = self.merged_changes()?;
        let wanted: BTreeSet<RepoPath> = if paths.is_empty() {
            changes.iter().map(|change| change.path.clone()).collect()
        } else {
            self.parse_paths(paths)?.into_iter().collect()
        };
        // HEAD tree vs worktree — the pair `diff_content(None, None)` compares
        // for content, read on the same two sources for modes.
        let head_id = self.head()?.map(|info| info.id);
        // Rename sources join the HEAD-side mode batch: a rename row is keyed
        // by its destination, but its old half — and the `old mode` its header
        // may render — lives at the SOURCE path in the HEAD tree. Each extra
        // path is one more slot in the single query `entry_modes` already runs,
        // never an extra spawn; the Worktree batch stays destination-only
        // because the source is by definition gone from the worktree (answering
        // `Unknown` for it is the documented degradation, and the new-side mode
        // is only ever asked about the destination).
        let mut old_mode_refs: Vec<&RepoPath> = wanted.iter().collect();
        for change in &changes {
            if wanted.contains(&change.path) {
                if let Some(source) = change_rename(change) {
                    old_mode_refs.push(source);
                }
            }
        }
        let old_modes = match head_id {
            Some(head) => self.patch_modes(&old_mode_refs, ModeSource::Commit(head)),
            None => BTreeMap::new(),
        };
        let new_modes = self.patch_modes(
            &wanted.iter().collect::<Vec<&RepoPath>>(),
            ModeSource::Worktree,
        );
        let mut pieces = Vec::new();
        for path in wanted {
            // One row per path is all this lane needs, but a rename may ride a
            // different row than the first the path has (a staged rename plus
            // an unstaged edit), so the rename probe is a `find_map`, not a
            // check of one arbitrary row.
            if !changes.iter().any(|change| change.path == path) {
                continue;
            }
            let source = changes.iter().find_map(|change| {
                (change.path == path)
                    .then(|| change_rename(change))
                    .flatten()
            });
            let pair = self
                .read
                .diff_content(&path, None, None)
                .map_err(api_error)?;
            // An export that quietly skipped a refused side would ship a
            // patch missing a file (the 2.14.3 "不部分写入" class); the
            // whole export fails honestly with the size in the context,
            // matching `stash_patch`'s `take_blob` posture.
            let new = pair
                .worktree
                .take_bytes_or_refuse(path.as_str())
                .map_err(api_error)?;
            if let (Some(head), Some(source)) = (head_id, source) {
                // A rename must export as a rename section whose old half is
                // read at the SOURCE in HEAD: the destination pair's base is
                // Absent there, and the add-only section the pre-fix lane
                // built from it is something `git apply` accepts while leaving
                // the source on disk (measured on 2.56.0.windows.2 in
                // `.tmp/r46-rnprobe/apply`). The new half stays the pair's
                // worktree bytes, so the exported hunks and the diff on screen
                // keep reading from one lane.
                if let (Some(old_bytes), Some(new_bytes)) =
                    (self.rename_old(source, head), new.as_deref())
                {
                    pieces.push(crate::domain::patch::rename_patch(
                        source.as_str(),
                        path.as_str(),
                        &old_bytes,
                        new_bytes,
                        Self::mode_of(&old_modes, source),
                        Self::mode_of(&new_modes, &path),
                        strategy,
                    ));
                    continue;
                }
                // Rename provenance missing (no blob at the source in HEAD):
                // fall through to the destination-only section the pre-fix
                // lane produced. Never fail an export because one row's
                // provenance is broken.
            }
            let old = pair
                .base
                .take_bytes_or_refuse(path.as_str())
                .map_err(api_error)?;
            let old_exists = old.is_some();
            let new_exists = new.is_some();
            let old = old.unwrap_or_default();
            let new = new.unwrap_or_default();
            pieces.push(crate::domain::patch::file_patch(
                path.as_str(),
                &old,
                &new,
                Self::mode_of(&old_modes, &path),
                Self::mode_of(&new_modes, &path),
                old_exists,
                new_exists,
                strategy,
            ));
        }
        Ok(crate::api::advanced::PatchDto {
            text: crate::domain::patch::combine(pieces),
        })
    }

    /// The three byte versions a 3-way view would render, or the shape that makes
    /// it unrenderable.
    ///
    /// Shared by the read and the write lane deliberately: a shape the read refuses
    /// must be refused by the write too, or a file that changed between opening the
    /// dialog and clicking Stage would be staged from a partition the user was never
    /// shown — and a binary file framed into "lines" by `split_lines` is exactly the
    /// plausible-looking wrong answer this view must never produce. Deciding it twice
    /// is how the two lanes drift apart.
    fn three_way_versions(&mut self, path: &RepoPath) -> Result<ThreeWaySides, ApiError> {
        use crate::api::advanced::ThreeWayUnavailableDto as Unavailable;
        if self.head()?.is_none() {
            return Ok(ThreeWaySides::Unavailable(Unavailable::NoHead));
        }
        // Conflicts belong to the merge tool (2.9.2), whose three panes are the same
        // shape with the *opposite* column order (DESIGN.md 2.10.5 vs 2.11.2); the same
        // blocked-while-conflicted posture `unstage_lines` and commit already hold.
        if self
            .merged_changes()?
            .iter()
            .any(|change| change.path == *path && change.kind == ChangeKind::Conflict)
        {
            return Ok(ThreeWaySides::Unavailable(Unavailable::Unmerged));
        }
        // Two `diff_scope` reads, not a new port method: `HeadToIndex` answers
        // (base, staged) and `IndexToWorktree` answers (staged, local), and the two
        // arms' `worktree`/`base` fields are the *same* index blob on both lanes
        // (`adapters/gix.rs:270`, `adapters/cli.rs:1466`). A third side accessor would
        // be a second place to decide what "the index content of this path" means —
        // the drift class this codebase keeps having to repair.
        let staged_vs_head = self.read_with_fallback(|read| {
            read.diff_scope(path, crate::ports::DiffScope::HeadToIndex)
        })?;
        let local_vs_staged = self.read_with_fallback(|read| {
            read.diff_scope(path, crate::ports::DiffScope::IndexToWorktree)
        })?;
        // Read before the byte pairs are unwrapped: `unwrap_or_default` consumes the
        // answer, and "did this side read anything at all" is a question the bytes
        // cannot answer — an empty file and an unreadable entry both yield empty vecs.
        // `TooLarge` counts as *having* an entry (the file exists; the reader
        // refused it), so the gitlink shape below — "nothing on any side" — stays
        // exact, and the refusal gets its own arm.
        let refused = staged_vs_head.base.too_large_size().is_some()
            || staged_vs_head.worktree.too_large_size().is_some()
            || local_vs_staged.worktree.too_large_size().is_some();
        let index_has_entry = !matches!(staged_vs_head.worktree, BlobBytes::Absent);
        let base_has_entry = !matches!(staged_vs_head.base, BlobBytes::Absent);
        let local_has_entry = !matches!(local_vs_staged.worktree, BlobBytes::Absent);
        // A side the read gate refused (past the layer's ceiling) is present
        // content this view can neither render nor align, and the write lane
        // shares this decision by calling the same function — exactly the
        // existing `Oversized` arm's rationale (the two-pane viewer refuses the
        // same bytes), reached before content classification because the bytes
        // were never read.
        if refused {
            return Ok(ThreeWaySides::Unavailable(Unavailable::Oversized));
        }
        let base_bytes = staged_vs_head.base.into_bytes().unwrap_or_default();
        let staged_bytes = staged_vs_head.worktree.into_bytes().unwrap_or_default();
        let local_bytes = local_vs_staged.worktree.into_bytes().unwrap_or_default();
        // Stage-0 reads fail for gitlinks and unmerged residue and both lanes map
        // that to `None` (probe `.tmp/lu-probe/probe.log` §Q4/§Q6), so "the index side
        // reads nothing, the HEAD side reads nothing, and the worktree reads nothing
        // either" is the gitlink lane — the same reading `unstage_lines` documents. A
        // staged *deletion* is not that shape: only the index side is missing there,
        // and it aligns normally against an empty staged version.
        if !index_has_entry && !base_has_entry && !local_has_entry {
            return Ok(ThreeWaySides::Unavailable(Unavailable::Gitlink));
        }
        for side in [&base_bytes, &staged_bytes, &local_bytes] {
            match crate::domain::diff::ContentStatus::classify(side) {
                crate::domain::diff::ContentStatus::Binary => {
                    return Ok(ThreeWaySides::Unavailable(Unavailable::Binary))
                }
                // Oversized is its own arm rather than a reuse of
                // `too_large_to_align` because this view has no coarse fallback to
                // degrade to: the two-pane viewer refuses the same bytes
                // (DESIGN.md 5.4), so pointing at it would point at a decline.
                crate::domain::diff::ContentStatus::Oversized => {
                    return Ok(ThreeWaySides::Unavailable(Unavailable::Oversized))
                }
                _ => {}
            }
        }
        Ok(ThreeWaySides::Versions {
            staged_exists: index_has_entry,
            base_bytes,
            staged_bytes,
            local_bytes,
        })
    }

    /// Read side of the 3-way staging view (DESIGN.md 2.11.2 「Compare HEAD, Staged
    /// and Local Versions」, M5): the region partition the editable middle column
    /// drives, over base = HEAD · staged = index · local = worktree.
    ///
    /// Shapes the partition cannot render answer `unavailable` with a reason rather
    /// than an error: the UI opens the same three panes and changes only its banner.
    /// Unmerged paths are the sharpest of those, because they belong to a *different*
    /// three-pane tool with a *different* column order (2.9.2 / DESIGN.md 2.10.5 puts
    /// local left · base middle · remote right; 2.11.2 puts the editable middle between
    /// staged and local) — routing them here would put two tools' opposite readings
    /// of "left column" behind one dialog.
    pub fn three_way_read(
        &mut self,
        path: &str,
    ) -> Result<crate::api::advanced::ThreeWayReadDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let versions = self.three_way_versions(&path)?;
        Ok(match versions {
            ThreeWaySides::Unavailable(unavailable) => crate::api::advanced::ThreeWayReadDto {
                path: path.as_str().to_string(),
                alignment: None,
                unavailable: Some(unavailable),
                too_large_to_align: false,
            },
            ThreeWaySides::Versions {
                base_bytes,
                staged_bytes,
                local_bytes,
                ..
            } => self.three_way_alignment(&path, &base_bytes, &staged_bytes, &local_bytes),
        })
    }

    /// Write side of the 3-way staging view: assemble the user's per-region
    /// decisions into the bytes the index should hold, then stage exactly those
    /// bytes through the same patch lane the line-level staging already uses.
    ///
    /// The worktree is never touched — every byte goes through
    /// `apply_patch(cached = true)` — which is what keeps this view honest about
    /// its own name: it stages, it does not "fix" the file the user is editing.
    ///
    /// The alignment is **recomputed here** from freshly-read bytes rather than
    /// trusted from the read command. That is what lets `take_local` be a side
    /// reference instead of captured content (see [`crate::api::advanced::ThreeWayChoiceDto`]):
    /// the write honours "stage what the worktree holds now", and the one thing
    /// that genuinely invalidates a decision vector — a partition whose region
    /// count changed — is detected by the region count itself.
    pub fn three_way_stage(
        &mut self,
        path: &str,
        choices: &[crate::api::advanced::ThreeWayChoiceDto],
    ) -> Result<crate::api::advanced::ThreeWayStageResultDto, ApiError> {
        let path = RepoPath::new(path).map_err(|_| ApiError::invalid_path(path))?;
        let (staged_exists, base_bytes, staged_bytes, local_bytes) =
            match self.three_way_versions(&path)? {
                ThreeWaySides::Versions {
                    staged_exists,
                    base_bytes,
                    staged_bytes,
                    local_bytes,
                } => (staged_exists, base_bytes, staged_bytes, local_bytes),
                ThreeWaySides::Unavailable(unavailable) => {
                    return Err(ApiError::new(
                        three_way_unavailable_key(unavailable),
                        three_way_unavailable_key(unavailable),
                    )
                    .with_context(path.as_str()))
                }
            };
        let alignment = match crate::domain::threeway::ThreeWayAlignment::compute(
            &base_bytes,
            &staged_bytes,
            &local_bytes,
        ) {
            crate::domain::threeway::ThreeWay::Aligned(alignment) => alignment,
            // Nothing may be staged from an alignment that was never computed: a
            // plausible-looking wrong partition would write the user's decisions
            // onto the wrong spans, which is the one failure this view cannot
            // show them. `three_way_read` reports the same breach as a fallback
            // signal; here it is a refusal.
            crate::domain::threeway::ThreeWay::TooLargeToAlign => {
                return Err(ApiError::new(
                    "staging.threeway.too_large",
                    "staging.threeway.too_large",
                )
                .with_context(path.as_str()))
            }
        };
        if choices.len() > alignment.regions.len() {
            return Err(
                ApiError::new("staging.threeway.stale", "staging.threeway.stale")
                    .with_context(path.as_str()),
            );
        }
        // Count the regions whose contribution actually changes the index.
        // `assemble` alone cannot answer that honestly: a `take_local` over an
        // index that already holds the local text is a decision that changed
        // nothing, and reporting it would inflate the number the toast reads back.
        // Each region's contribution is exactly what `assemble` splices for it, so
        // this needs no second assembly pass.
        use crate::api::advanced::ThreeWayChoiceDto as Choice;
        use crate::domain::threeway::{RegionChoice, Version};
        // Edited bodies are framed in a pass of their own, because `decisions`
        // borrows them: a `push` into the `Vec` that owns them while a `&str` from
        // that `Vec` is live would let a reallocation move the bytes under the
        // borrow. Framing everything first and then never touching the storage
        // again is what makes the borrows sound — and keeps the terminator policy
        // in one place regardless of which branch a region takes.
        let bodies: Vec<Option<String>> = choices
            .iter()
            .zip(alignment.regions.iter())
            .map(|(choice, region)| match choice {
                Choice::Edit { text } => Some(crate::domain::threeway::edited_region_text(
                    text,
                    alignment.edit_style(region),
                    alignment.region_keeps_final_terminator(region),
                )),
                _ => None,
            })
            .collect();
        let mut applied = 0u32;
        let mut decisions: Vec<RegionChoice<'_>> = Vec::with_capacity(choices.len());
        for (index, choice) in choices.iter().enumerate() {
            let region = &alignment.regions[index];
            let changed = match choice {
                Choice::KeepStaged => {
                    decisions.push(RegionChoice::KeepStaged);
                    false
                }
                Choice::TakeLocal => {
                    let changed = alignment.side_body(region, Version::Local)
                        != alignment.side_body(region, Version::Staged);
                    decisions.push(RegionChoice::TakeLocal);
                    changed
                }
                Choice::Edit { .. } => {
                    let body = bodies[index]
                        .as_deref()
                        .expect("every `Edit` choice was framed above");
                    let changed = body.as_bytes() != alignment.side_body(region, Version::Staged);
                    decisions.push(RegionChoice::Edit(body));
                    changed
                }
            };
            if changed {
                applied += 1;
            }
        }
        let desired = alignment.assemble(&decisions);
        if desired == staged_bytes {
            let snapshot = self.snapshot()?;
            return Ok(crate::api::advanced::ThreeWayStageResultDto {
                snapshot,
                regions_applied: 0,
                changed: false,
            });
        }
        // Modes come from the same two sources as `stage_lines`, for the same
        // reason: the old side is the HEAD tree entry, the new side is what
        // `git add` would record, and `git apply --cached` must agree with the
        // latter or the index gains a mode the user never asked for.
        let head_id = self.head()?.map(|info| info.id);
        let path_ref = [&path];
        let old_modes = match head_id {
            Some(head) => self.patch_modes(&path_ref, ModeSource::Commit(head)),
            None => BTreeMap::new(),
        };
        let new_modes = self.patch_modes(&path_ref, ModeSource::Worktree);
        let patch = crate::domain::patch::file_patch(
            path.as_str(),
            &staged_bytes,
            &desired,
            Self::mode_of(&old_modes, &path),
            Self::mode_of(&new_modes, &path),
            // The patch's two sides are the *index* and the assembled index, not
            // HEAD and the worktree — so `exists` is the index question. A path
            // with no index entry is an unstaged new file, where the middle column
            // starts empty and staging is a creation.
            staged_exists,
            !desired.is_empty(),
            WhitespaceStrategy::DoNotIgnore,
        );
        if patch.is_empty() {
            let snapshot = self.snapshot()?;
            return Ok(crate::api::advanced::ThreeWayStageResultDto {
                snapshot,
                regions_applied: 0,
                changed: false,
            });
        }
        self.write
            .apply_patch(&patch, true, false)
            .map_err(api_error)?;
        let snapshot = self.snapshot()?;
        Ok(crate::api::advanced::ThreeWayStageResultDto {
            snapshot,
            regions_applied: applied,
            changed: true,
        })
    }

    /// Build the wire alignment from three byte versions. Split out from
    /// [`Self::three_way_read`] so the DTO projection — the part with the
    /// terminator framing and the `actionable` count — is testable without an
    /// adapter, and so the read lane's gates stay readable.
    fn three_way_alignment(
        &self,
        path: &RepoPath,
        base: &[u8],
        staged: &[u8],
        local: &[u8],
    ) -> crate::api::advanced::ThreeWayReadDto {
        use crate::api::advanced::{
            ThreeWayAlignmentDto, ThreeWayEndingsDto, ThreeWayInitialMiddleDto, ThreeWayReadDto,
            ThreeWayRegionDto, ThreeWayRegionKindDto, ThreeWayVersionDto,
        };
        let version = |side: crate::domain::threeway::Version| match side {
            crate::domain::threeway::Version::Base => ThreeWayVersionDto::Base,
            crate::domain::threeway::Version::Staged => ThreeWayVersionDto::Staged,
            crate::domain::threeway::Version::Local => ThreeWayVersionDto::Local,
        };
        let (alignment, too_large) =
            match crate::domain::threeway::ThreeWayAlignment::compute(base, staged, local) {
                crate::domain::threeway::ThreeWay::TooLargeToAlign => (None, true),
                crate::domain::threeway::ThreeWay::Aligned(alignment) => {
                    let rows: Vec<ThreeWayRegionDto> = alignment
                        .regions
                        .iter()
                        .map(|region| {
                            let content = alignment.content(region);
                            ThreeWayRegionDto {
                                index: region.index as u32,
                                kind: match region.kind {
                                    crate::domain::threeway::RegionKind::Stable => {
                                        ThreeWayRegionKindDto::Stable
                                    }
                                    crate::domain::threeway::RegionKind::ChangedStaged => {
                                        ThreeWayRegionKindDto::ChangedStaged
                                    }
                                    crate::domain::threeway::RegionKind::ChangedLocal => {
                                        ThreeWayRegionKindDto::ChangedLocal
                                    }
                                    crate::domain::threeway::RegionKind::BothSame => {
                                        ThreeWayRegionKindDto::BothSame
                                    }
                                    crate::domain::threeway::RegionKind::BothChanged => {
                                        ThreeWayRegionKindDto::BothChanged
                                    }
                                },
                                base: content.base.to_vec(),
                                staged: content.staged.to_vec(),
                                local: content.local.to_vec(),
                                initial_middle: match alignment.initial_middle(region) {
                                    crate::domain::threeway::InitialMiddle::KeepStaged => {
                                        ThreeWayInitialMiddleDto::KeepStaged
                                    }
                                    crate::domain::threeway::InitialMiddle::TakeLocal => {
                                        ThreeWayInitialMiddleDto::TakeLocal
                                    }
                                    crate::domain::threeway::InitialMiddle::Provide(
                                        side,
                                        lines,
                                    ) => ThreeWayInitialMiddleDto::Provide {
                                        version: version(side),
                                        lines,
                                    },
                                },
                            }
                        })
                        .collect();
                    let endings = ThreeWayEndingsDto {
                        base: alignment.final_newline(crate::domain::threeway::Version::Base),
                        staged: alignment.final_newline(crate::domain::threeway::Version::Staged),
                        local: alignment.final_newline(crate::domain::threeway::Version::Local),
                    };
                    let actionable = rows
                        .iter()
                        .filter(|row| row.kind != ThreeWayRegionKindDto::Stable)
                        .count() as u32;
                    (
                        Some(ThreeWayAlignmentDto {
                            regions: rows,
                            endings,
                            actionable,
                        }),
                        false,
                    )
                }
            };
        ThreeWayReadDto {
            path: path.as_str().to_string(),
            alignment,
            unavailable: None,
            too_large_to_align: too_large,
        }
    }

    /// Patch of the index against HEAD (2.9.1 staged scope), the staged twin of
    /// [`Self::worktree_patch`].
    ///
    /// Two things differ from the worktree reading, and both are the point of
    /// having a separate command:
    /// - the content pair is `DiffScope::HeadToIndex`, so the hunks are exactly
    ///   the ones the staged Diff tab renders (`staged_diff` reads the same pair;
    ///   one source of truth for "what is staged");
    /// - only paths whose merged row is `Stage::Staged` contribute. A worktree-only
    ///   path has nothing in the index to export, and including it would put
    ///   unstaged content into a patch the user is exporting *as the commit*.
    ///
    /// Deleted paths need no special arm: the pair is (HEAD bytes, `None`), which
    /// `file_patch` renders as a deletion with `new_exists = false`, and a staged
    /// addition is the mirror case (`base = None`).
    pub fn staged_patch(
        &self,
        paths: &[String],
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        let changes = self.merged_changes()?;
        let staged: Vec<&Change> = changes
            .iter()
            .filter(|change| change.stage == Stage::Staged)
            .collect();
        let wanted: BTreeSet<RepoPath> = if paths.is_empty() {
            staged.iter().map(|change| change.path.clone()).collect()
        } else {
            self.parse_paths(paths)?.into_iter().collect()
        };
        // The `DiffScope::HeadToIndex` pair the view renders, read on the same
        // sources for modes: old = HEAD tree entry, new = stage-0 index entry.
        let head_id = self.head()?.map(|info| info.id);
        // Rename sources join the HEAD-side mode batch: a staged rename row is
        // keyed by its destination, but its old half — and the `old mode` its
        // header may render — lives at the SOURCE path in the HEAD tree. Each
        // extra path is one more slot in the single query `entry_modes` already
        // runs, never an extra spawn; the Index batch stays destination-only
        // because the source is by definition absent from the index.
        let mut old_mode_refs: Vec<&RepoPath> = wanted.iter().collect();
        for change in &staged {
            if wanted.contains(&change.path) {
                if let Some(source) = change_rename(change) {
                    old_mode_refs.push(source);
                }
            }
        }
        let old_modes = match head_id {
            Some(head) => self.patch_modes(&old_mode_refs, ModeSource::Commit(head)),
            None => BTreeMap::new(),
        };
        let new_modes = self.patch_modes(
            &wanted.iter().collect::<Vec<&RepoPath>>(),
            ModeSource::Index,
        );
        let mut pieces = Vec::new();
        for path in wanted {
            let Some(change) = staged.iter().find(|change| change.path == path) else {
                continue;
            };
            // Same fallback the staged *view* uses, so the patch and the diff on
            // screen cannot come from different lanes.
            let pair = self.read_with_fallback(|read| {
                read.diff_scope(&path, crate::ports::DiffScope::HeadToIndex)
            })?;
            // A refused side fails the whole export rather than vanishing from
            // it (see `worktree_patch` for the reasoning).
            let new = pair
                .worktree
                .take_bytes_or_refuse(path.as_str())
                .map_err(api_error)?;
            if let (Some(head), Some(source)) = (head_id, change_rename(change)) {
                // A staged rename must export as a rename section whose old
                // half is read at the SOURCE in HEAD: the destination pair's
                // base is Absent there, and the add-only section the pre-fix
                // lane built from it is something `git apply` accepts while
                // leaving the source on disk (measured on 2.56.0.windows.2 in
                // `.tmp/r46-rnprobe/apply`). The new half stays the pair's
                // index bytes, so the exported hunks and the staged Diff tab
                // keep reading from one lane.
                if let (Some(old_bytes), Some(new_bytes)) =
                    (self.rename_old(source, head), new.as_deref())
                {
                    pieces.push(crate::domain::patch::rename_patch(
                        source.as_str(),
                        path.as_str(),
                        &old_bytes,
                        new_bytes,
                        Self::mode_of(&old_modes, source),
                        Self::mode_of(&new_modes, &path),
                        strategy,
                    ));
                    continue;
                }
                // Rename provenance missing (no blob at the source in HEAD):
                // fall through to the destination-only section the pre-fix
                // lane produced. Never fail an export because one row's
                // provenance is broken.
            }
            let old = pair
                .base
                .take_bytes_or_refuse(path.as_str())
                .map_err(api_error)?;
            let old_exists = old.is_some();
            let new_exists = new.is_some();
            let old = old.unwrap_or_default();
            let new = new.unwrap_or_default();
            pieces.push(crate::domain::patch::file_patch(
                path.as_str(),
                &old,
                &new,
                Self::mode_of(&old_modes, &path),
                Self::mode_of(&new_modes, &path),
                old_exists,
                new_exists,
                strategy,
            ));
        }
        Ok(crate::api::advanced::PatchDto {
            text: crate::domain::patch::combine(pieces),
        })
    }

    /// Patch of a commit against its first parent (2.14.3 create).
    pub fn commit_patch(
        &self,
        id: &str,
        strategy: Option<crate::api::WhitespaceStrategyDto>,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        let strategy = strategy
            .map(Into::into)
            .unwrap_or(WhitespaceStrategy::DoNotIgnore);
        self.commit_patch_inner(id, strategy)
    }

    fn commit_patch_inner(
        &self,
        id: &str,
        strategy: WhitespaceStrategy,
    ) -> Result<crate::api::advanced::PatchDto, ApiError> {
        let oid = Oid::from_hex(id).map_err(|_| ApiError::invalid_oid(id))?;
        let meta = self
            .read_with_fallback(|read| read.commit_meta(oid))?
            .ok_or_else(|| {
                ApiError::new("log.commit_not_found", "log.commit_not_found").with_context(id)
            })?;
        let parent = meta.parents.first().copied();
        let detail = self.read_with_fallback(|read| read.commit_detail(oid))?;
        // Old side is the parent tree (a root commit has no parent and the
        // header renders that as `new file mode`, so the old mode is
        // unrenderable and `None` → Unknown stays honest); new side is this
        // commit's own tree.
        let files = detail.changed_files;
        // Rename sources join the parent-side mode batch: a rename row is
        // keyed by its destination, but its old half — and the `old mode` its
        // header may render — lives at the SOURCE path in the parent tree.
        // Each extra path is one more slot in the single query `entry_modes`
        // already runs, never an extra spawn.
        let mut file_refs: Vec<&RepoPath> = Vec::with_capacity(files.len());
        let mut old_mode_refs: Vec<&RepoPath> = Vec::with_capacity(files.len());
        for file in &files {
            file_refs.push(&file.path);
            old_mode_refs.push(&file.path);
            if let Some(source) = changed_file_rename(file) {
                old_mode_refs.push(source);
            }
        }
        let old_modes = match parent {
            Some(parent) => self.patch_modes(&old_mode_refs, ModeSource::Commit(parent)),
            None => BTreeMap::new(),
        };
        let new_modes = self.patch_modes(&file_refs, ModeSource::Commit(oid));
        let mut pieces = Vec::new();
        for file in files {
            let source = changed_file_rename(&file);
            let new = take_blob(
                self.read_with_fallback(|read| read.read_blob_at(&file.path, oid))?,
                &file.path,
            )?;
            // `commit_detail` pairs renames in both read lanes (the CLI lane
            // passes `-M`, the gix lane pins `Rewrites::default()`), so a rename
            // arrives as ONE `Renamed` row carrying its source — and this arm is
            // the live path. Without it the same rename reached the export as an
            // add row plus a delete row, which applies but loses the rename
            // meaning; see `rename_patch` for why the add-only shape is worse
            // than merely unfaithful.
            let patch = match (source, parent) {
                (Some(src), Some(parent)) => {
                    match (self.rename_old(src, parent), new.as_deref()) {
                        (Some(old_bytes), Some(new_bytes)) => crate::domain::patch::rename_patch(
                            src.as_str(),
                            file.path.as_str(),
                            &old_bytes,
                            new_bytes,
                            Self::mode_of(&old_modes, src),
                            Self::mode_of(&new_modes, &file.path),
                            strategy,
                        ),
                        // Rename provenance missing (no blob at the source in
                        // the parent, an unreadable source): fall back to the
                        // destination-only section the pre-fix lane produced.
                        // Never fail an export because one row's provenance is
                        // broken — a complete-but-conservative section beats a
                        // dead button.
                        _ => {
                            let old = take_blob(
                                self.read_with_fallback(|read| {
                                    read.read_blob_at(&file.path, parent)
                                })?,
                                &file.path,
                            )?;
                            crate::domain::patch::file_patch(
                                file.path.as_str(),
                                old.as_deref().unwrap_or(&[]),
                                new.as_deref().unwrap_or(&[]),
                                Self::mode_of(&old_modes, &file.path),
                                Self::mode_of(&new_modes, &file.path),
                                old.is_some(),
                                new.is_some(),
                                strategy,
                            )
                        }
                    }
                }
                _ => {
                    let old = match parent {
                        Some(parent) => take_blob(
                            self.read_with_fallback(|read| read.read_blob_at(&file.path, parent))?,
                            &file.path,
                        )?,
                        None => None,
                    };
                    crate::domain::patch::file_patch(
                        file.path.as_str(),
                        old.as_deref().unwrap_or(&[]),
                        new.as_deref().unwrap_or(&[]),
                        Self::mode_of(&old_modes, &file.path),
                        Self::mode_of(&new_modes, &file.path),
                        old.is_some(),
                        new.is_some(),
                        strategy,
                    )
                }
            };
            pieces.push(patch);
        }
        Ok(crate::api::advanced::PatchDto {
            text: crate::domain::patch::combine(pieces),
        })
    }

    pub fn set_identity(
        &mut self,
        name: &str,
        email: &str,
        scope: crate::api::advanced::IdentityScopeDto,
    ) -> Result<OkDto, ApiError> {
        let name = name.trim();
        let email = email.trim();
        if name.is_empty() {
            return Err(ApiError::new(
                "identity.name_required",
                "identity.name_required",
            ));
        }
        if email.is_empty() || !email.contains('@') {
            return Err(ApiError::new(
                "identity.email_invalid",
                "identity.email_invalid",
            ));
        }
        self.write
            .set_identity(name, email, scope.into())
            .map_err(api_error)?;
        Ok(OkDto::new())
    }

    /// Local branch/head snapshot used by the undo log (2.9.4).
    pub fn ref_snapshot(&self) -> Result<crate::app::oplog::RefSnapshot, ApiError> {
        let head = self.head()?;
        let mut branches = BTreeMap::new();
        for reference in self.read.refs().map_err(api_error)? {
            if reference.category == crate::ports::RefCategory::LocalBranch {
                let name = reference
                    .name
                    .strip_prefix("refs/heads/")
                    .unwrap_or(&reference.name)
                    .to_string();
                branches.insert(name, reference.target.to_hex());
            }
        }
        Ok(crate::app::oplog::RefSnapshot {
            head: head.as_ref().map(|info| info.id.to_hex()),
            head_ref: head.as_ref().and_then(|info| info.branch.clone()),
            branches,
        })
    }

    /// Best-effort restore used by undo; missing branches are recreated.
    pub fn restore_refs(
        &mut self,
        snapshot: &crate::app::oplog::RefSnapshot,
    ) -> Result<Snapshot, ApiError> {
        for (name, target) in &snapshot.branches {
            let target = Oid::from_hex(target).map_err(|_| ApiError::invalid_oid(target))?;
            let current = self
                .read
                .refs()
                .map_err(api_error)?
                .into_iter()
                .find(|reference| reference.name == format!("refs/heads/{name}"))
                .map(|reference| reference.target);
            if current != Some(target) {
                match current {
                    Some(_) => self
                        .write
                        .set_branch_target(name, target)
                        .map_err(api_error)?,
                    None => self
                        .write
                        .create_branch(name, target, false)
                        .map_err(api_error)?,
                }
            }
        }
        match (&snapshot.head_ref, &snapshot.head) {
            (Some(branch), _) => {
                self.write.checkout_branch(branch).map_err(api_error)?;
            }
            (None, Some(head)) => {
                let target = Oid::from_hex(head).map_err(|_| ApiError::invalid_oid(head))?;
                self.write.checkout(target).map_err(api_error)?;
            }
            (None, None) => {}
        }
        self.snapshot()
    }
}

fn text_lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

fn rebase_action(action: RebaseActionDto) -> RebaseAction {
    match action {
        RebaseActionDto::Pick => RebaseAction::Pick,
        RebaseActionDto::Reword => RebaseAction::Reword,
        RebaseActionDto::Edit => RebaseAction::Edit,
        RebaseActionDto::Squash => RebaseAction::Squash,
        RebaseActionDto::Fixup => RebaseAction::Fixup,
        RebaseActionDto::Drop => RebaseAction::Drop,
    }
}

impl RepoSession {
    /// Exposed for branch-tree assembly and tests.
    pub fn read_engine(&self) -> &dyn GitRead {
        self.read.as_ref()
    }

    /// Primary read lane with the system-git fallback for capabilities the
    /// primary engine does not implement (per-method, never mid-operation).
    fn read_with_fallback<T>(
        &self,
        call: impl Fn(&dyn GitRead) -> Result<T, GitError>,
    ) -> Result<T, ApiError> {
        match call(self.read.as_ref()) {
            Err(error) if error.code == crate::ports::E_NOT_IMPLEMENTED => match &self.fallback {
                Some(fallback) => call(fallback.as_ref()).map_err(api_error),
                None => Err(api_error(error)),
            },
            other => other.map_err(api_error),
        }
    }

    /// Real entry modes for one patch generation call, in one batched read
    /// (`GitRead::entry_modes` is batched precisely so a patch over *n* files
    /// costs one query per side, not 2*n). A path the source does not know
    /// (untracked at a commit, absent from the index) answers
    /// [`IndexMode::Unknown`] — the same value the pre-fix code passed
    /// unconditionally, so an unknown mode degrades to the old header bytes
    /// rather than to a guess.
    ///
    /// The failure posture is deliberate: a mode read that no lane can answer
    /// (a read engine without `entry_modes` and no fallback configured) must
    /// not fail the whole patch export, because the modes only *refine*
    /// headers — every content hunk is already computed from blob reads that
    /// succeeded. The empty map then makes every site answer `Unknown`,
    /// i.e. the pre-fix behavior, with the error logged rather than shown.
    fn patch_modes(&self, paths: &[&RepoPath], source: ModeSource) -> BTreeMap<String, IndexMode> {
        if paths.is_empty() {
            return BTreeMap::new();
        }
        let query = |read: &dyn GitRead| read.entry_modes(paths, source);
        let answer = match query(self.read.as_ref()) {
            Err(error) if error.code == crate::ports::E_NOT_IMPLEMENTED => match &self.fallback {
                Some(fallback) => query(fallback.as_ref()),
                None => Err(error),
            },
            other => other,
        };
        match answer {
            Ok(modes) => modes,
            Err(error) => {
                // Not surfaced as an ApiError on purpose (see the doc above):
                // log it so a broken lane is diagnosable, keep the patch.
                tracing::warn!(%error, "entry_modes read failed; patch modes fall back to Unknown");
                BTreeMap::new()
            }
        }
    }

    /// One mode answer out of a [`Self::patch_modes`] batch; paths the source
    /// does not know fall back to the documented `Unknown` rendering.
    fn mode_of(modes: &BTreeMap<String, IndexMode>, path: &RepoPath) -> IndexMode {
        modes
            .get(path.as_str())
            .copied()
            .unwrap_or(IndexMode::Unknown)
    }

    /// Old half of a rename, read at the SOURCE path in a commit tree, folded
    /// through [`take_blob`]'s contract.
    ///
    /// Deliberately infallible-at-the-lane: an error here (unreadable blob, a
    /// read engine answering without a fallback) is reported as `None`, which
    /// pushes the caller into the conservative destination-only fallback. A
    /// rename whose provenance cannot be read must degrade the section, not
    /// kill the export — the same posture as [`Self::patch_modes`].
    fn rename_old(&self, source: &RepoPath, commit: Oid) -> Option<Vec<u8>> {
        match self.read_with_fallback(|read| read.read_blob_at(source, commit)) {
            Ok(blob) => match take_blob(blob, source) {
                Ok(bytes) => bytes,
                Err(error) => {
                    tracing::warn!(
                        code = %error.code,
                        key = %error.message_key,
                        "rename source blob oversized; export falls back"
                    );
                    None
                }
            },
            Err(error) => {
                tracing::warn!(
                    code = %error.code,
                    key = %error.message_key,
                    "rename source blob unreadable; export falls back"
                );
                None
            }
        }
    }

    /// Whether the trust repair is currently *possible*.
    ///
    /// A separate query because two callers need this answer *before* attempting a
    /// write, and for opposite reasons: [`RepoSession::ensure_trusted`] must not offer
    /// 「信任此仓库」 when the button cannot do anything, while the repair lane must
    /// explain the refusal it just hit. Deciding both from one place keeps them from
    /// disagreeing — a banner offering a repair that then answers
    /// [`crate::ports::E_REPAIR_UNAVAILABLE`] is exactly the "control without effect"
    /// DESIGN.md 2.13.1 forbids.
    ///
    /// Probes the read behind the *trust* write rather than a generic "can this lane
    /// do repairs" question, because that is the write the button performs: probing
    /// `core.longpaths` instead would answer "no" inside a dubious-ownership
    /// repository — a repository-scoped read fails there (measured rc 128) — and
    /// suppress the one button that would actually work.
    ///
    /// Today the only blockage a production session can have is a sync lane that does
    /// not implement the write: [`crate::app::Router`] builds every session through a
    /// mandatory sync factory, so "no sync lane" is a property of the *lane*
    /// (a git2-only build, a test harness) rather than of the repository.
    fn repair_available(&self) -> bool {
        self.sync
            .repair_values(crate::domain::repair::SAFE_DIRECTORY)
            .is_ok()
    }

    /// The trust audit, re-run whenever the state it describes has just changed.
    ///
    /// Memoised because every gated write consults it, and the audit reads the local
    /// config and lists `.git/hooks`. Memoised *invalidatably* rather than with a
    /// `OnceLock` because two of the fixes this app performs change the answer:
    /// writing `safe.directory` clears 「dubious ownership」 and fixing
    /// `core.hooksPath` or a `.git/config` edit clears an executable key. A latch
    /// taken at open time would keep the banner up and keep refusing writes for a
    /// repository the user just repaired, and the ownership flag in particular is
    /// unobservable afterwards — the CLI adapter reports it with an empty
    /// `executable_keys`, so no amount of in-process granting could reconstruct it.
    fn audit(&self) -> crate::domain::trust::TrustReport {
        let mut cached = self
            .trust
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(report) = cached.as_ref() {
            return report.clone();
        }
        let report = match self.read_with_fallback(|read| read.trust_report()) {
            Ok(report) => report,
            // An audit that could not be read is *our* failure, not the repository's.
            // The earlier shape here put a sentinel string in `executable_keys` so the
            // fail-closed branch would still be non-empty — which made every gated write
            // answer 仓库受限 naming a config key called `audit-unavailable`, and showed a
            // 「信任此仓库」 banner on a repository that may be perfectly ordinary. The flag
            // says the same thing without inventing a key; the refusal stays fail-closed
            // (see `ensure_trusted`) but names the build instead of accusing the repository.
            Err(_) => crate::domain::trust::TrustReport {
                audit_unavailable: true,
                ..crate::domain::trust::TrustReport::default()
            },
        };
        *cached = Some(report.clone());
        report
    }

    /// Drops the cached audit so the next consult re-reads disk. Called after any
    /// operation that can change what the audit measures — a config repair, an
    /// accepted trust. Kept private: a caller outside this session has no way to know
    /// which of its writes mattered, and an over-eager invalidation on every snapshot
    /// refresh would throw away the memoisation this exists for.
    fn invalidate_audit(&self) {
        let mut cached = self
            .trust
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cached = None;
    }

    pub fn trust_report(&self) -> crate::api::advanced::TrustReportDto {
        let report = self.audit();
        let restricted = report.is_restricted();
        crate::api::advanced::TrustReportDto {
            executable_keys: report.executable_keys.clone(),
            hooks_present: report.hooks_present,
            unsafe_ownership: report.unsafe_ownership,
            restricted,
            trusted: self.trusted_override || !restricted,
            audit_unavailable: report.audit_unavailable,
        }
    }

    /// Sets the in-process grant for this repository (2.13.2). Two-directional on
    /// purpose: the banner's 「信任并启用」 raises it, and a settings save that no
    /// longer carries the decision lowers it. Trust is a security authority, so an
    /// append-only setter would make the settings page's checkbox decorative for
    /// every already-open tab -- the repository would keep running its own hooks
    /// while the UI showed the box unticked.
    pub fn set_trusted(&mut self, granted: bool) {
        self.trusted_override = granted;
    }

    /// Performs the one config write a recovery action entitles the app to make
    /// (DESIGN.md 2.10.4 「可一键修复」, 2.13.2 「信任此仓库（写入 safe.directory）」).
    ///
    /// The gate is asymmetric on purpose, and the asymmetry is measured rather than
    /// assumed. Inside a repository whose ownership git refuses, `git rev-parse` dies
    /// with 「detected dubious ownership」 while `git config --global --add
    /// safe.directory …` exits 0 — probed 2026-12 with git 2.56.0.windows.2 in a
    /// directory owned by `BUILTIN/Guests`. So a global-scope repair must *not* run
    /// behind [`RepoSession::ensure_trusted`]: it is the cure for the refusal, and
    /// gating it behind the refusal deadlocks the user on a banner whose button cannot
    /// fire. A repository-scope write keeps the gate: `.git/config` is
    /// repository-supplied state, and in the same probe a repo-scope write inside the
    /// dubious-ownership directory does fail — the honest answer there is the banner
    /// first, which is what the returned error tells the user to do.
    ///
    /// The value is never taken from the request: the [`RepairRequest`] shape only says
    /// *which* repair was asked for, and [`crate::domain::repair`] supplies the text
    /// (see [`crate::domain::repair::ConfigRepair::value_for`]). Anything off that
    /// allowlist is refused before an adapter is involved.
    pub fn apply_repair(
        &mut self,
        action: &crate::api::RecoveryActionDto,
    ) -> Result<crate::api::advanced::ConfigRepairResultDto, ApiError> {
        use crate::api::RecoveryActionDto as A;
        let request = match action {
            A::SetConfigAndRetry { setting, value } => {
                crate::domain::repair::RepairRequest::Setting { setting, value }
            }
            A::TrustRepository => crate::domain::repair::RepairRequest::Trust,
            // Every other recovery is either navigation, or destructive, or has no
            // automatic fix. Refusing here is what makes a newly added recovery arm
            // safely un-clickable until a repair is written for it.
            _ => crate::domain::repair::RepairRequest::Other,
        };
        let repair = match request {
            crate::domain::repair::RepairRequest::Setting { setting, value } => {
                crate::domain::repair::repair_for_request(request).ok_or_else(|| {
                    ApiError::new(crate::ports::E_CONFIG_UNSAFE, "config.repair_refused")
                        // The rejected pair, so a refusal the user can act on names the
                        // setting they were offered. The value is either a boolean or a
                        // path the diagnosis already printed, so nothing new is echoed.
                        .with_context(format!("{setting}={value}"))
                })?
            }
            // `Trust` maps to the one allowlisted global write; `Other` has no repair and
            // is refused with the same code, because the only difference between the two
            // is who produced the request (our own diagnosis versus a renderer).
            crate::domain::repair::RepairRequest::Trust => crate::domain::repair::SAFE_DIRECTORY,
            crate::domain::repair::RepairRequest::Other => {
                return Err(ApiError::new(
                    crate::ports::E_CONFIG_UNSAFE,
                    "config.repair_refused",
                ))
            }
        };
        let wanted = repair.value_for(&self.root).render();
        if wanted.is_empty() {
            // Only `safe.directory` can produce this: the value is a repository root
            // that normalises to a drive root, which git would then apply to every
            // repository on the volume (see `safe_directory_entry`).
            return Err(ApiError::new(
                crate::ports::E_CONFIG_UNSAFE,
                "config.repair_refused",
            ));
        }
        if repair.scope == crate::domain::repair::ConfigScope::Repository {
            self.ensure_trusted()?;
        }
        let outcome = self.sync.apply_config_repair(repair).map_err(|error| {
            // A lane without the write answers "not implemented" (the CLI adapter
            // implements it; a git2-only or fake lane does not). Translated here
            // because the port cannot know that the *application* treats this
            // method as a repair lane rather than as one method among many.
            if error.code == crate::ports::E_NOT_IMPLEMENTED {
                ApiError::new(crate::ports::E_REPAIR_UNAVAILABLE, "repair.unavailable")
            } else {
                api_error(error)
            }
        })?;
        // Read the value back instead of echoing what the adapter claims to have
        // written. The confirmation line is a security statement for `safe.directory`
        // ("this path is now in your global config"), so it has to be the string git
        // actually holds — and the adapter already re-reads for its own
        // [`crate::ports::ConfigRepairOutcome::Applied`] decision, so this costs one
        // cheap spawn on a path the user clicked once.
        let confirmed = self
            .sync
            .repair_values(repair)
            .map(|values| {
                values
                    .last()
                    .cloned()
                    .unwrap_or_else(|| outcome.value().to_string())
            })
            .unwrap_or_else(|_| outcome.value().to_string());
        // The audit is exactly what this write may have changed: `safe.directory`
        // clears the ownership flag, and any config write can change which keys are
        // readable. Forgetting this leaves a repaired repository showing the banner.
        self.invalidate_audit();
        Ok(crate::api::advanced::ConfigRepairResultDto {
            setting: repair.setting.to_string(),
            value: confirmed,
            scope: crate::api::advanced::ConfigScopeDto::from(repair.scope),
            message_key: repair.message_key.to_string(),
            already_effective: matches!(
                outcome,
                crate::ports::ConfigRepairOutcome::AlreadyEffective { .. }
            ),
        })
    }

    /// Runs the integrity scan behind 「对象损坏 → 检查仓库是否损坏」 (DESIGN.md 2.10.4).
    ///
    /// Read-only, and with no cancellation gate of its own: the scan runs inside a
    /// cancellable job (see [`crate::app::Router::fsck`]) whose handle owns the Stop
    /// flag, the runner writes the Cancelled status, and the adapter polls the flag
    /// between its two spawns. A second check here would read the same flag through a
    /// port getter invented for it, and the session already has no way to know whether
    /// its caller is a job at all.
    pub fn fsck(&self) -> Result<crate::api::advanced::FsckResultDto, ApiError> {
        let output = self.sync.fsck().map_err(|error| {
            if error.code == crate::ports::E_NOT_IMPLEMENTED {
                ApiError::new(crate::ports::E_REPAIR_UNAVAILABLE, "repair.unavailable")
            } else {
                api_error(error)
            }
        })?;
        let verdict = crate::domain::repair::classify_fsck(crate::domain::repair::FsckScan {
            code: output.code,
            stdout: &output.stdout,
            stderr: &output.stderr,
            partial_clone: output.partial_clone,
        });
        Ok(crate::api::advanced::FsckResultDto {
            code: output.code,
            message_key: verdict.message_key().to_string(),
            damaged: verdict.is_damaged(),
            missing_reachable: verdict.missing_reachable(),
            report: verdict.report().to_string(),
            partial_clone: output.partial_clone,
        })
    }

    /// What the ssh remote offers today, for the host-key dialog (DESIGN.md 2.11).
    ///
    /// `None` resolves to [`crate::domain::remote::DEFAULT_REMOTE`] — the one
    /// place that definition lives — so no renderer or session caller mints
    /// `"origin"`. No `ensure_trusted` here: the trust gate is the router's
    /// [`crate::app::router::Router::with_armed_session`], the same gate the
    /// adjacent fetch runs behind (§2.3), and a probe that reads nothing from
    /// the repository has no stronger claim to bypass it than fetch has.
    ///
    /// A lane without ssh tooling (the libgit2/gix sync lanes default both host-key
    /// methods to `not_implemented`) passes through as the generic
    /// `error.not_implemented` sentence rather than a minted hostkey code: there is
    /// no engine message key for a hostkey-specific "unavailable" to translate
    /// into, and inventing a code whose sentence does not exist would ship a
    /// raw key to the dialog.
    pub fn probe_host_key(
        &self,
        remote: Option<&str>,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, ApiError> {
        let remote = remote.unwrap_or(crate::domain::remote::DEFAULT_REMOTE);
        self.sync.probe_host_key(remote).map_err(api_error)
    }

    /// The Accept button of that dialog: one fingerprint-confirmed line into
    /// known_hosts (DESIGN.md 2.11).
    ///
    /// No snapshot and no undo: known_hosts is not repository state, and
    /// "undo" for a host key is `ssh-keygen -R`, a manual step the design
    /// deliberately leaves to the user (2.11). The line is re-validated
    /// adapter-side before any write — the payload crossed IPC.
    pub fn record_host_key(&self, line: &str) -> Result<(), ApiError> {
        self.sync.record_host_key(line).map_err(api_error)
    }

    /// Git console (2.9.8). Arguments are passed as an array; the optional
    /// leading `git` token is accepted for copy/paste friendliness.
    pub fn console(
        &self,
        args: &[String],
    ) -> Result<crate::api::advanced::ConsoleResultDto, ApiError> {
        self.ensure_trusted()?;
        let args: Vec<String> = args
            .iter()
            .map(|arg| arg.trim().to_string())
            .filter(|arg| !arg.is_empty())
            .collect();
        let args = if args.first().is_some_and(|arg| arg == "git") {
            args[1..].to_vec()
        } else {
            args
        };
        if args.is_empty() {
            return Err(ApiError::new("console.empty", "console.empty"));
        }
        if args.iter().any(|arg| arg.contains('\0')) {
            return Err(ApiError::new("console.invalid", "console.invalid"));
        }
        let output = self.sync.console(&args).map_err(api_error)?;
        let clip = |text: String| -> String {
            if text.len() <= crate::app::MAX_CONSOLE_OUTPUT_BYTES {
                text
            } else {
                let mut clipped = String::from_utf8_lossy(
                    &text.as_bytes()[..crate::app::MAX_CONSOLE_OUTPUT_BYTES],
                )
                .into_owned();
                clipped.push_str(
                    "
… output truncated …",
                );
                clipped
            }
        };
        Ok(crate::api::advanced::ConsoleResultDto {
            code: output.code,
            command: format!("git {}", args.join(" ")),
            stdout: clip(output.stdout),
            stderr: clip(output.stderr),
            duration_ms: output.duration_ms,
        })
    }

    /// Restricted mode (2.13.2): write operations refuse to run executable
    /// config/hooks until the user explicitly trusts the repository.
    ///
    /// Two refusals with one gate, because the gate has two distinct reasons to stop and
    /// the user's next step differs. A repository *found* to carry executable config is
    /// refused as `repo.restricted` naming the key, with 「信任此仓库」 as the way through.
    /// An audit that could not be read is refused as `repo.audit_unavailable`, which
    /// claims nothing about the repository: the honest diagnosis is that this session
    /// cannot check, and 「信任此仓库」 stays available as the explicit override rather than
    /// being offered as the cure for a fault the repository did not cause. Fail-closed in
    /// both arms — an unreadable audit is never read as "nothing executable" — but
    /// fail-closed *honestly*, which is the difference between "I could not ask" and
    /// "you are dangerous".
    pub fn ensure_trusted(&self) -> Result<(), ApiError> {
        let report = self.audit();
        if self.trusted_override || !report.is_restricted() {
            return Ok(());
        }
        if report.audit_unavailable {
            let mut error = ApiError::new(
                crate::ports::E_REPO_AUDIT_UNAVAILABLE,
                "repo.audit_unavailable",
            );
            if !report.executable_keys.is_empty() {
                // Unreachable today (the marker never re-enters the key list), kept so a
                // future partial audit cannot quietly rename itself into a repository
                // finding: if some lane ever reports both, the refusal still says the
                // check was incomplete and quotes what it did see.
                error = error.with_context(report.executable_keys.join(", "));
            }
            return Err(error.with_recovery(crate::api::RecoveryDto::from(
                crate::domain::errorscan::Recovery::TrustRepository,
            )));
        }
        let mut error = ApiError::new("repo.restricted", "repo.restricted").with_context(
            report
                .executable_keys
                .first()
                .cloned()
                .unwrap_or_else(|| RESTRICTED_FALLBACK_KEY.to_string()),
        );
        // The banner's action and this refusal must describe the same situation
        // (2.13.2 「信任此仓库」). When the one thing git refuses is ownership — and the
        // lane can actually write `safe.directory` — the button the dialog shows is the
        // one that works, so the refusal says so instead of dropping the recovery and
        // leaving the user with 「显示详情」 and no fix.
        if report.unsafe_ownership && self.repair_available() {
            error = error.with_recovery(crate::api::RecoveryDto::from(
                crate::domain::errorscan::Recovery::TrustRepository,
            ));
        }
        Err(error)
    }

    // ---- Git LFS (DESIGN.md 2.10.4 / D88) ----

    /// Installs the LFS transfer lane, once, at open time.
    ///
    /// The credentials handle is forwarded to the new lane the same way
    /// [`RepoSession::attach_worktree`] and the submodule lane hand over nothing
    /// they do not have: the router installs credentials *before* lanes
    /// (`router.rs`, the open-time degradation block), so the handle a later
    /// `git lfs push` needs for an authenticated remote already exists here by
    /// the time this runs. Forwarding it is not optional — a lane that can
    /// resolve an LFS pointer but cannot authenticate to the remote answers
    /// 「认证失败」 to a user who just typed their password into this very tab.
    pub fn attach_lfs(&mut self, lane: Box<dyn crate::ports::GitLfs>) {
        let mut lane = lane;
        if let Some(handle) = self.credentials.clone() {
            lane.attach_credentials(handle);
        }
        self.lfs = Some(lane);
    }

    /// The LFS lane, or the honest "this tab cannot talk to git-lfs".
    ///
    /// Same rule as every other optional lane: a missing lane is never an empty
    /// list or a silent no-op. "No LFS files" is a claim about the repository;
    /// "I could not ask" is a claim about us, and only the second one is true
    /// when git-lfs is not installed or the adapter lane failed to build.
    fn lfs_lane(&self) -> Result<&dyn crate::ports::GitLfs, ApiError> {
        self.lfs
            .as_deref()
            .ok_or_else(|| ApiError::new(crate::ports::E_LFS_UNAVAILABLE, "lfs.unavailable"))
    }

    /// Mutable half of [`Self::lfs_lane`], for the two methods that write
    /// ([`crate::ports::GitLfs::run`] and
    /// [`crate::ports::GitLfs::install_local`]).
    fn lfs_lane_mut(&mut self) -> Result<&mut dyn crate::ports::GitLfs, ApiError> {
        if self.lfs.is_none() {
            return Err(ApiError::new(
                crate::ports::E_LFS_UNAVAILABLE,
                "lfs.unavailable",
            ));
        }
        Ok(self
            .lfs
            .as_deref_mut()
            .expect("lane presence checked above"))
    }

    /// One instant of LFS truth: the gate, the row set, and the cache view that
    /// made the row set mean something.
    ///
    /// Private, and every public LFS reading is built from it, so that the panel
    /// and the plan can never disagree about which world they describe. The
    /// alternative — one accessor per lane call — is how a UI ends up offering a
    /// transfer computed from a gate that has since changed.
    ///
    /// # Failures
    ///
    /// An `Err` here always means "the repository itself could not be read".
    /// A *missing* git-lfs is a reading, not a failure
    /// ([`crate::ports::GitLfs::probe`]), and a blocked gate short-circuits the
    /// rest of the reads: with transfers off, per-path cache locations answer a
    /// question nobody is allowed to act on, and skipping them keeps the panel
    /// honest without paying a cache walk plus one head read per path.
    fn lfs_snapshot(&self) -> Result<LfsSnapshot, ApiError> {
        self.lfs_snapshot_for(None)
    }

    /// [`Self::lfs_snapshot`] with a selection folded into the row set.
    ///
    /// `scope` only widens *which paths get classified* — the gate and the cache
    /// read are the same either way. A plan for a selection must be decided from
    /// gauges that include the selection, so the scope arrives here rather than
    /// being intersected against a tracked-only row set downstream (which is how
    /// a selected file silently disappears from a transfer).
    fn lfs_snapshot_for(&self, scope: Option<&lfs_fetch::Scope>) -> Result<LfsSnapshot, ApiError> {
        let lane = self.lfs_lane()?;
        let readings = lane.probe().map_err(api_error)?;
        let gate = lfs_probe::gate_of(
            readings.version_output.as_deref(),
            readings.env_output.as_deref(),
        );
        if gate.blocked().is_some() {
            return Ok(LfsSnapshot {
                gate,
                gauges: Vec::new(),
                rows: Vec::new(),
            });
        }
        let tracked = lane.tracked().map_err(api_error)?;
        // A cache listing that failed *or* stopped at the cap yields `None`, which
        // the domain reads as `ObjectLocation::Unknown`. The asymmetry is
        // deliberate and is the domain's own rule
        // (`crate::ports::GitLfs::cache_object_paths`): an unreadable cache must
        // not talk the panel into re-downloading bytes that are on disk, and a
        // truncated listing would make "not cached" a lie for everything past
        // the cut. The policy ceiling lives in the domain
        // (`lfs_fetch::LFS_CACHE_SCAN_MAX_ENTRIES`), not here, because the same
        // number is what makes a `None` cache honest downstream.
        let (paths, truncated) =
            match lane.cache_object_paths(lfs_fetch::LFS_CACHE_SCAN_MAX_ENTRIES) {
                Ok(pair) => pair,
                Err(_) => (Vec::new(), true),
            };
        let cache = if truncated {
            None
        } else {
            Some(lfs_fetch::LocalCache::from_object_paths(paths))
        };
        let (gauges, rows) = self.lfs_gauges(&tracked, cache.as_ref(), scope)?;
        Ok(LfsSnapshot { gate, gauges, rows })
    }

    /// Gauge one row set, optionally widened by a selection scope.
    ///
    /// Returns two empty vectors when there is nothing to gauge (an LFS
    /// repository with no tracked paths, or an empty selection) — callers must not
    /// turn that into a zero-row error, because "this repository tracks nothing"
    /// is a real answer the panel renders as an empty state.
    ///
    /// The row set a *selection* is gauged against is `tracked ∪ selection`, in
    /// path order. Union, not intersection, for two reasons that both end in
    /// words the user acts on:
    ///
    /// * A path outside `git lfs ls-files` is still a path the user pointed at,
    ///   so it gets a real classification (`NotLfsTracked`, or a pointer read
    ///   straight from its head bytes) instead of vanishing from the checklist.
    /// * Dropping it silently is the failure mode this whole lane is written to
    ///   avoid: a plan decided without it would quote fewer bytes than the user
    ///   selected.
    ///
    /// # What this row set sees, and what it still cannot
    ///
    /// Two independent sources are joined per path, and the doc for each is where
    /// its limits live:
    ///
    /// * `git lfs ls-files` is the **index**, so a file that was just `git add`-ed
    ///   is already in it with its staged oid (measured 2026-12-10,
    ///   `.tmp/m41-staged/p3.log`); the earlier note here claiming it listed HEAD
    ///   and therefore mis-classified staged files was wrong.
    /// * `git check-attr -z filter --stdin` (DESIGN.md 2.11.4 ①, note (a)) is the
    ///   **rules**, and it answers untracked, staged and tracked paths alike —
    ///   which is what makes the honest three-way join in
    ///   [`lfs_fetch::tracked_by_lfs`] possible instead of a bytes-only guess.
    ///
    /// What the reading genuinely misses is therefore narrower than it looked: an
    /// **untracked** file has no blob and no oid anywhere, so its *kind* still
    /// comes from its head bytes (`WorktreeKind::NotLfsTracked`, or a pointer read
    /// straight from the file) while its *attribution* comes from the rules. When
    /// the two disagree the join refuses rather than picks a side, and the panel
    /// says so; that is the measured `git lfs ls-files` silent-omission asymmetry
    /// (probe repo D, `.tmp/laneA-attr-1213` `logs/s130`+`logs/s133`), not a gap
    /// this layer papers over.
    ///
    /// The attribution pass costs one spawn per page, priced by measurement rather
    /// than assumption (`.tmp/m41-attrprobe/p2.log`: 1 path 56 ms, 5 000 paths
    /// 55 ms, against 1 878 ms for 100 separate spawns), and treats every path
    /// literally — brackets, asterisks, quotes and backslashes all come back as
    /// data (`p2.log`). It is deliberately ordered *after* the head reads, and a
    /// failed spawn degrades the attribution column alone rather than the snapshot;
    /// both decisions are documented at the call site below.
    ///
    /// A lane that answers fewer heads than it was asked is reported as
    /// unavailable with [`crate::ports::E_LFS_UNAVAILABLE`] and
    /// `"lfs.paths_unreadable"`, not folded into the row set: the port promises one
    /// answer per path, and classifying the unanswered tail from "no answer" would
    /// call the user's selected file not-an-LFS-file — the one sentence they act on.
    /// Absence has to be an answer the reader obtained.
    fn lfs_gauges(
        &self,
        tracked: &[crate::ports::LfsTrackedEntry],
        cache: Option<&lfs_fetch::LocalCache>,
        scope: Option<&lfs_fetch::Scope>,
    ) -> Result<(Vec<lfs_fetch::PathGauge>, Vec<lfs_api::LfsPathStatusDto>), ApiError> {
        let tracked_oid = |path: &RepoPath| {
            tracked
                .iter()
                .find(|entry| &entry.path == path)
                .map(|entry| entry.oid.as_str())
        };
        // The paths to classify, deduplicated and in path order.
        let mut paths: Vec<RepoPath> = tracked.iter().map(|entry| entry.path.clone()).collect();
        if let Some(lfs_fetch::Scope::Paths(selected)) = scope {
            for path in selected {
                if !paths.iter().any(|known| known == path) {
                    paths.push(path.clone());
                }
            }
        }
        paths.sort();
        paths.dedup();
        if paths.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let lane = self.lfs_lane()?;
        let heads = lane.worktree_heads(&paths).map_err(api_error)?;
        if heads.len() != paths.len() {
            return Err(
                ApiError::new(crate::ports::E_LFS_UNAVAILABLE, "lfs.paths_unreadable")
                    .with_context(paths.len().to_string()),
            );
        }
        // The attribution pass is deliberately *after* the heads: a head read that
        // answered too few paths already refused the whole call, and paying for a
        // `check-attr` spawn whose answer is about to be thrown away is a cost the
        // user did not agree to.
        //
        // A failed spawn is not a failed snapshot. The port answers per path and
        // poisons exactly the chunk that failed ([`crate::ports::GitLfs::filter_attribution`]),
        // so the honest degradation is "every path came back unanswered" → every row
        // [`lfs_fetch::FilterAttribution::Unknown`] → the panel says it could not ask
        // rather than saying "no rule covers your file" (the split the port doc
        // exists to protect). Failing the read instead would take the kind/object
        // columns — which *were* answered — down with the attribution column that
        // was not.
        let attribution = match lane.filter_attribution(&paths) {
            Ok(answers) => answers,
            Err(error) => {
                tracing::warn!(code = %error.code, "LFS filter attribution unavailable; rows report unknown attribution");
                Default::default()
            }
        };
        let mut gauges = Vec::with_capacity(paths.len());
        let mut rows = Vec::with_capacity(paths.len());
        for (path, head) in paths.into_iter().zip(heads.iter()) {
            // Looked up once and read twice: `tracked` cannot change mid-loop, so a
            // second scan per row would buy nothing.
            let oid = tracked_oid(&path);
            // Absent from the map is `Unknown`, never `Unspecified` — see the port.
            let filter = attribution
                .get(path.as_str())
                .map(|value| lfs_fetch::classify_filter_value(value))
                .unwrap_or(lfs_fetch::FilterAttribution::Unknown);
            let gauge =
                lfs_fetch::gauge_path(path, head.as_deref(), oid.is_some(), oid, cache, filter);
            rows.push(lfs_api::LfsPathStatusDto::from(&gauge));
            gauges.push(gauge);
        }
        Ok((gauges, rows))
    }

    /// The LFS panel read: gate plus one page of rows
    /// ([`lfs_fetch::LFS_STATUS_PAGE_MAX_PATHS`]).
    ///
    /// The page cap narrows the *checklist only*. A plan is decided from the
    /// whole row set, so a repository past one page still transfers every object
    /// it should — see [`lfs_api::LfsStatusDto`].
    pub fn lfs_status(&self) -> Result<lfs_api::LfsStatusDto, ApiError> {
        let snapshot = self.lfs_snapshot()?;
        let truncated = lfs_fetch::status_page_truncated(snapshot.rows.len());
        Ok(lfs_api::LfsStatusDto {
            gate: snapshot.gate.into(),
            paths: snapshot
                .rows
                .into_iter()
                .take(lfs_fetch::LFS_STATUS_PAGE_MAX_PATHS)
                .collect(),
            truncated,
        })
    }

    /// Preview an explicit `git lfs install --local`.
    ///
    /// `Ok(None)` means "there is nothing to do", which is how the panel hides
    /// the action rather than offering a no-op write. The alternative — always
    /// returning a preview — would put a 「初始化」 button in front of a user whose
    /// repository is already initialised, and the only thing they can learn by
    /// pressing it is that the button lies.
    pub fn lfs_install_preview(&self) -> Result<Option<lfs_api::LfsInstallPreviewDto>, ApiError> {
        let lane = self.lfs_lane()?;
        let readings = lane.probe().map_err(api_error)?;
        let preview = lfs_probe::install_preview_of(
            readings.version_output.as_deref(),
            &readings.local_filter_entries,
            &readings.hooks,
            readings.hooks_dir.clone(),
            readings.hooks_path_override,
        );
        if preview.is_noop() {
            return Ok(None);
        }
        Ok(Some(lfs_api::LfsInstallPreviewDto::from(preview)))
    }

    /// Decide a fetch (objects only, no checkout).
    pub fn lfs_plan_fetch(
        &self,
        scope: &lfs_api::LfsScopeDto,
    ) -> Result<lfs_api::LfsPlanDecisionDto, ApiError> {
        let scope = scope.to_domain()?;
        let snapshot = self.lfs_snapshot_for(Some(&scope))?;
        self.lfs_coverage(&snapshot, &scope, LfsGap::Download { verb: "fetch" })?;
        let decision =
            lfs_fetch::decide_fetch_all_or_paths(&snapshot.gate, &snapshot.gauges, &scope);
        Ok(lfs_api::LfsPlanDecisionDto::from(decision))
    }

    /// Decide a pull (fetch plus checkout of the real content).
    pub fn lfs_plan_pull(
        &self,
        scope: &lfs_api::LfsScopeDto,
    ) -> Result<lfs_api::LfsPlanDecisionDto, ApiError> {
        let scope = scope.to_domain()?;
        let snapshot = self.lfs_snapshot_for(Some(&scope))?;
        self.lfs_coverage(&snapshot, &scope, LfsGap::Download { verb: "pull" })?;
        let decision = lfs_fetch::decide_pull(&snapshot.gate, &snapshot.gauges, &scope);
        Ok(lfs_api::LfsPlanDecisionDto::from(decision))
    }

    /// Decide a push, optionally pinned to a named remote.
    ///
    /// # Remote selection
    ///
    /// A named remote is used as given (and validated by
    /// [`crate::ports::GitLfs::validate_remote`] before the plan is built). An
    /// unnamed push resolves the way the Push button resolves, because a panel
    /// that offers 「推送 LFS 对象」 next to 「推送」 must not mean two different
    /// remotes:
    ///
    /// 1. HEAD's branch's configured upstream remote — what `git push` with no
    ///    arguments would use, so the objects land where the commits land.
    /// 2. Otherwise [`crate::domain::remote::DEFAULT_REMOTE`], but only when git
    ///    actually lists it. The listing check is what makes step 2 more than a
    ///    guess: without it, a repository whose remote is called `upstream` gets
    ///    git-lfs's path-resolution refusal instead of our own honest sentence.
    /// 3. Otherwise refuse with [`crate::ports::E_LFS_NO_REMOTE`]. Deliberately
    ///    not [`crate::ports::E_NO_PUSH_DESTINATION`]: that copy says the branch
    ///    has nowhere to push, which is false here — the commits may have a
    ///    perfectly good home and only the object store has no destination.
    /// 4. Detached HEAD has no upstream to consult, so it starts at step 2.
    pub fn lfs_plan_push(
        &self,
        scope: &lfs_api::LfsScopeDto,
        remote: Option<&str>,
    ) -> Result<lfs_api::LfsPlanDecisionDto, ApiError> {
        let scope = scope.to_domain()?;
        let remote = self.lfs_push_remote(remote)?;
        let snapshot = self.lfs_snapshot_for(Some(&scope))?;
        self.lfs_coverage(&snapshot, &scope, LfsGap::Push)?;
        let decision = lfs_fetch::decide_push(&snapshot.gate, &snapshot.gauges, &scope, remote);
        Ok(lfs_api::LfsPlanDecisionDto::from(decision))
    }

    /// Resolve the remote an LFS push would address — the four steps documented
    /// on [`Self::lfs_plan_push`], shared by the plan and the run so the two can
    /// never name different remotes.
    fn lfs_push_remote(&self, requested: Option<&str>) -> Result<String, ApiError> {
        if let Some(name) = requested {
            self.lfs_lane()?.validate_remote(name).map_err(api_error)?;
            return Ok(name.to_string());
        }
        let branch = match self.read.head().map_err(api_error)? {
            // Detached HEAD: nothing to look an upstream up by.
            Some(head) if !head.detached => head.branch.clone(),
            _ => None,
        };
        if let Some(branch) = branch {
            if let Some(upstream) = self
                .read
                .upstream_of_branch(&branch)
                .map_err(api_error)?
                .map(|upstream| upstream.remote)
            {
                self.lfs_lane()?
                    .validate_remote(&upstream)
                    .map_err(api_error)?;
                return Ok(upstream);
            }
        }
        let default = crate::domain::remote::DEFAULT_REMOTE;
        let listed = self
            .sync
            .remotes()
            .map_err(api_error)?
            .into_iter()
            .any(|remote| remote.name == default);
        if listed {
            return Ok(default.to_string());
        }
        Err(ApiError::new(
            crate::ports::E_LFS_NO_REMOTE,
            "lfs.push.no_remote",
        ))
    }

    /// Refuse a decision whose selection the reader cannot answer for.
    ///
    /// A gap between a selection and the rows the reader could answer for is never
    /// averaged over or quietly ignored — but the honest sentence is not the same for
    /// the two directions, because the harm is not the same:
    ///
    /// * [`LfsGap::Download`]: [`crate::ports::E_LFS_UNAVAILABLE`] with
    ///   `"lfs.paths_unreadable"` plus the verb and the missing count as context.
    ///   git-lfs addresses an `--include` list by name, so a path it does not
    ///   recognise matches nothing and the run exits 0 (measured,
    ///   `.tmp/m33-lfsprobe/logs`) — a "successful" transfer that skipped a file.
    ///   Nothing moves, and the user loses a retry.
    /// * [`LfsGap::Push`]: [`crate::ports::E_LFS_STALE_PLAN`] with
    ///   `"lfs.plan.stale"`. [`crate::domain::lfs_fetch::decide_push`] counts a path
    ///   it does not recognise as
    ///   [`crate::domain::lfs_fetch::WorktreeKind::NotLfsTracked`] and carries on
    ///   (its matrix documents that reading), so one unreadable row *narrows* the
    ///   push: the objects that do move publish a reference on a remote other people
    ///   pull from, and the missing ones are then silently absent from it. That is
    ///   not undoable at the panel, so the refusal names the plan rather than the
    ///   reader — 「刷新状态后重新确认」 is actionable, a lost object on a shared remote
    ///   is not.
    ///
    /// The `verb` on the download side is log context only, so an operator reading a
    /// support log can tell a refused fetch from a refused pull without guessing it
    /// from the code.
    ///
    /// Two silences, both deliberate:
    ///
    /// * `Scope::All` is not checked: the row set *is* the scope, so a completeness
    ///   question about it has no meaning beyond the page cap, which narrows the
    ///   panel listing and not the plan ([`lfs_fetch::LFS_STATUS_PAGE_MAX_PATHS`]).
    /// * A blocked gate is not checked either: nothing would transfer whichever rows
    ///   are present, and `decide_*` names the cause in the shape the panel can act
    ///   on. Refusing a missing path while Git LFS itself is unusable would send the
    ///   user to fix the smaller thing.
    fn lfs_coverage(
        &self,
        snapshot: &LfsSnapshot,
        scope: &lfs_fetch::Scope,
        gap: LfsGap,
    ) -> Result<(), ApiError> {
        if snapshot.gate.blocked().is_some() {
            return Ok(());
        }
        let selected = match scope {
            lfs_fetch::Scope::All => return Ok(()),
            lfs_fetch::Scope::Paths(paths) => paths,
        };
        if selected.is_empty() {
            return Ok(());
        }
        let missing = selected
            .iter()
            .filter(|path| !snapshot.gauges.iter().any(|gauge| &gauge.path == *path))
            .count();
        if missing == 0 {
            return Ok(());
        }
        Err(match gap {
            LfsGap::Download { verb } => {
                ApiError::new(crate::ports::E_LFS_UNAVAILABLE, "lfs.paths_unreadable")
                    .with_context(format!("{verb}:{missing}"))
            }
            LfsGap::Push => ApiError::new(crate::ports::E_LFS_STALE_PLAN, "lfs.plan.stale")
                .with_context(missing.to_string()),
        })
    }

    /// Refuse a push of object ids that HEAD no longer tracks.
    ///
    /// Reconstructing *paths* from the oids and re-deciding is deliberately not how
    /// this works: a cache listing that changes between the preview and the run flips
    /// [`crate::domain::lfs_fetch::WorktreeKind::Materialised`], and refusing a push
    /// because the local cache got fuller is a false alarm, not a safety win. Object
    /// identity is what a path-scoped push is about, so object identity is what gets
    /// re-checked — which is also the stronger question, because it catches a path
    /// that still exists but now points at different bytes.
    ///
    /// Comparison is case-insensitive because an oid travels back from the renderer,
    /// where it may have been through a copy/paste; [`lfs_fetch::LocalCache::has`]
    /// applies the same rule on the cache side. The plan itself is canonicalised on
    /// the way in ([`Self::lfs_plan_from_dto`]), so what reaches argv is lower case
    /// either way — this check is about identity, not spelling.
    fn lfs_oids_still_tracked(&self, oids: &[String]) -> Result<(), ApiError> {
        if oids.is_empty() {
            return Ok(());
        }
        let tracked = self.lfs_lane()?.tracked().map_err(api_error)?;
        for oid in oids {
            if !tracked
                .iter()
                .any(|entry| entry.oid.eq_ignore_ascii_case(oid))
            {
                return Err(
                    ApiError::new(crate::ports::E_LFS_STALE_PLAN, "lfs.plan.stale")
                        .with_context(oid.clone()),
                );
            }
        }
        Ok(())
    }

    /// The decision a plan must still match for a run to be allowed.
    ///
    /// # Why re-deciding is the right guard, and where it stops
    ///
    /// [`lfs_api::LfsPlanDto`] is what the renderer holds, and the renderer may be
    /// showing a panel from before the last checkout. A download is cheap to re-decide
    /// exactly: the plan is a function of (gate, gauges, scope), all three re-read
    /// here, so a repository that moved under the dialog is caught by
    /// [`crate::ports::E_LFS_STALE_PLAN`] rather than by luck.
    ///
    /// A path-scoped *push* is decided from the same three inputs, but
    /// [`lfs_fetch::decide_push`] reduces its `Scope::Paths` to an oid list and the
    /// reduction is lossy (measured: three tracked files in `.tmp/m33-lfsprobe/repo`
    /// share one oid), so no reconstructed scope provably reproduces that set.
    /// [`Self::lfs_oids_still_tracked`] does the equivalent job from object identity
    /// instead, which is why this returns `Ok(None)` for that arm rather than a
    /// decision: the caller still needs the planned object set, and the plan's own
    /// oids are the only non-lossy spelling of it.
    ///
    /// A gate that blocks is reported as itself rather than as a stale plan: the
    /// panel's install-and-refresh affordances are attached to the cause, and a
    /// sentence about a changed list would send the user to refresh a list that is
    /// fine. (The plan path has the opposite policy — a blocked gate there is a
    /// *rendered* refusal, because nothing was ever allowed and the panel must say
    /// why; that is `decide_*`'s job, not this method's.)
    fn lfs_fresh_plan(
        &self,
        wanted: &lfs_fetch::LfsPlan,
    ) -> Result<Option<lfs_fetch::PlanDecision>, ApiError> {
        if let lfs_fetch::LfsPlan::PushObjectIds { oids, .. } = wanted {
            self.lfs_oids_still_tracked(oids)?;
            return Ok(None);
        }
        let scope = match wanted {
            lfs_fetch::LfsPlan::FetchPaths(paths) | lfs_fetch::LfsPlan::PullPaths(paths) => {
                lfs_fetch::Scope::Paths(paths.clone())
            }
            // Reaching `Scope::All` from here cannot widen a path-scoped intent: the
            // arm that was path-scoped returned above, and an all-objects push is
            // decided from the whole row set by definition.
            _ => lfs_fetch::Scope::All,
        };
        let gap = match wanted {
            lfs_fetch::LfsPlan::FetchPaths(_) => Some(LfsGap::Download { verb: "fetch" }),
            lfs_fetch::LfsPlan::PullPaths(_) => Some(LfsGap::Download { verb: "pull" }),
            lfs_fetch::LfsPlan::PushAll { .. } => Some(LfsGap::Push),
            _ => None,
        };
        let snapshot = self.lfs_snapshot_for(Some(&scope))?;
        if let Some(cause) = snapshot.gate.blocked() {
            return Err(ApiError::new(
                crate::ports::E_LFS_UNAVAILABLE,
                cause.message_key(),
            ));
        }
        if let Some(gap) = gap {
            self.lfs_coverage(&snapshot, &scope, gap)?;
        }
        let decision = match wanted {
            lfs_fetch::LfsPlan::FetchAll | lfs_fetch::LfsPlan::FetchPaths(_) => {
                lfs_fetch::decide_fetch_all_or_paths(&snapshot.gate, &snapshot.gauges, &scope)
            }
            lfs_fetch::LfsPlan::PullAll | lfs_fetch::LfsPlan::PullPaths(_) => {
                lfs_fetch::decide_pull(&snapshot.gate, &snapshot.gauges, &scope)
            }
            lfs_fetch::LfsPlan::PushAll { remote } => {
                lfs_fetch::decide_push(&snapshot.gate, &snapshot.gauges, &scope, remote.clone())
            }
            lfs_fetch::LfsPlan::PushObjectIds { .. } => return Ok(None),
        };
        if decision.plan.as_ref() != Some(wanted) {
            return Err(ApiError::new(
                crate::ports::E_LFS_STALE_PLAN,
                "lfs.plan.stale",
            ));
        }
        Ok(Some(decision))
    }

    /// Run a plan the user already saw, then prove what arrived.
    ///
    /// Three things are re-established before anything spawns, cheapest failure first:
    /// the remote name (never hand git-lfs an unvalidated positional — it resolves a
    /// missing one as a *filesystem path*, measured), that every selected path is
    /// still a path the reader can answer for, and that the plan still describes this
    /// repository ([`Self::lfs_fresh_plan`]). The order matters for the log: a
    /// refusal that costs one `git config` lookup should fail before one that costs a
    /// `ls-files` spawn plus a head read per path.
    ///
    /// # Delivery
    ///
    /// git-lfs exits 0 without moving bytes (measured,
    /// `.tmp/laneC/lfs-probe/logs/s119`), so the outcome alone is not evidence. After
    /// the child exits, the object cache is walked again and
    /// [`lfs_fetch::delivery_report`] compares it against the objects this run
    /// intended to move. An upload can only ever come back
    /// [`lfs_api::LfsDeliveryDto::Unverifiable`] or
    /// [`lfs_api::LfsDeliveryDto::Incomplete`], never `AllPresent`, because its
    /// destination is the remote and this lane never contacts it.
    ///
    /// `dry_run` skips the re-read by construction: a preview moves nothing, so a
    /// delivery verdict about it would be a verdict about nothing. That is what
    /// [`lfs_api::LfsRunReportDto::dry_run`] exists to stop the panel rendering a
    /// preview as a failure.
    ///
    /// # Post-run cache invalidation
    ///
    /// A successful *pull* rewrote working-tree files, so the change rows the session
    /// caches are now wrong and [`Self::snapshot`] recomputes them. A fetch-only
    /// success touched only the object cache, which no change row describes, so it
    /// must not pay for a status walk.
    pub fn run_lfs_plan(
        &mut self,
        plan: &lfs_api::LfsPlanDto,
        dry_run: bool,
    ) -> Result<lfs_api::LfsRunReportDto, ApiError> {
        let wanted = self.lfs_plan_from_dto(plan)?;
        if let lfs_fetch::LfsPlan::PushAll { remote }
        | lfs_fetch::LfsPlan::PushObjectIds { remote, .. } = &wanted
        {
            // Validated again here, for the case where the plan arrived from an older
            // answer: `validate_remote` is the only thing standing between a typo and
            // git-lfs resolving the name as a path
            // ([`crate::ports::GitLfs::validate_remote`]).
            self.lfs_lane()?
                .validate_remote(remote)
                .map_err(api_error)?;
        }
        let is_push = matches!(
            wanted,
            lfs_fetch::LfsPlan::PushAll { .. } | lfs_fetch::LfsPlan::PushObjectIds { .. }
        );
        let fresh = self.lfs_fresh_plan(&wanted)?;
        // The objects this run intends to move, taken from the decision rather than
        // from `entries`: `lfs_fetch::cap_display` shortens those for the dialog, and
        // feeding a capped list to delivery accounting would under-count a large
        // selection and report the shortfall as success.
        let planned: Vec<String> = match (&fresh, &wanted) {
            (Some(decision), _) => decision.planned.clone(),
            (None, lfs_fetch::LfsPlan::PushObjectIds { oids, .. }) => oids.clone(),
            (None, _) => Vec::new(),
        };
        let outcome = self
            .lfs_lane_mut()?
            .run(&wanted, dry_run)
            .map_err(api_error)?;
        let outcome_dto = lfs_api::LfsRunOutcomeDto::from(outcome.clone());
        let delivery = if dry_run {
            lfs_fetch::DeliveryReport {
                verdict: lfs_fetch::DeliveryVerdict::Unverifiable,
                checked: planned.len(),
                present: 0,
                missing: 0,
            }
        } else {
            let direction = if is_push {
                lfs_fetch::TransferDirection::Upload
            } else {
                lfs_fetch::TransferDirection::Download
            };
            lfs_fetch::delivery_report(direction, &planned, self.lfs_reread_cache()?.as_ref())
        };
        let needs_snapshot = !dry_run
            && matches!(
                wanted,
                lfs_fetch::LfsPlan::PullAll | lfs_fetch::LfsPlan::PullPaths(_)
            )
            && matches!(
                outcome,
                lfs_fetch::LfsRunOutcome::Complete | lfs_fetch::LfsRunOutcome::Partial { .. }
            );
        let snapshot = if needs_snapshot {
            Some(self.snapshot()?)
        } else {
            None
        };
        Ok(lfs_api::LfsRunReportDto {
            outcome: outcome_dto,
            delivery: lfs_api::LfsDeliveryDto::from(delivery.verdict),
            // `usize` counts widened at the DTO boundary, the rule the DTO documents
            // and `api` applies for every other count: each is bounded by the number
            // of objects a repository can hold, so the widening is exact.
            checked: delivery.checked as u64,
            present: delivery.present as u64,
            missing: delivery.missing as u64,
            dry_run,
            snapshot,
        })
    }

    /// Re-read only the object cache — the delivery evidence needs the cache, not the
    /// gate, the tracked set or a head read per path.
    ///
    /// The cap is the same domain constant the snapshot uses, because the meaning of a
    /// `None` cache is defined by that cap: a caller that scanned with a different
    /// ceiling would make [`lfs_fetch::LocalCache::has`] answer "not cached" about
    /// objects it never looked at.
    fn lfs_reread_cache(&self) -> Result<Option<lfs_fetch::LocalCache>, ApiError> {
        let lane = self.lfs_lane()?;
        match lane.cache_object_paths(lfs_fetch::LFS_CACHE_SCAN_MAX_ENTRIES) {
            Ok((paths, false)) => Ok(Some(lfs_fetch::LocalCache::from_object_paths(paths))),
            // Failure and truncation both fold into `None`, which `delivery_report`
            // turns into `Unverifiable`: an unreadable or partial cache proves
            // nothing, and "nothing is missing" read off a half-read directory is the
            // same lie as reading it off exit code 0.
            _ => Ok(None),
        }
    }

    /// Reject a plan the session cannot have produced, and map the ones it can.
    ///
    /// The DTO has no `to_domain` on purpose (see [`lfs_api::LfsPlanDto`]): a
    /// wire object that silently became a domain plan is a plan nobody decided.
    /// Every arm here therefore either rebuilds a plan the domain just offered
    /// or refuses.
    fn lfs_plan_from_dto(&self, dto: &lfs_api::LfsPlanDto) -> Result<lfs_fetch::LfsPlan, ApiError> {
        let paths = |values: &[String]| -> Result<Vec<RepoPath>, ApiError> {
            values
                .iter()
                .map(|value| {
                    RepoPath::new(value).map_err(|_| ApiError::invalid_path(value.clone()))
                })
                .collect()
        };
        Ok(match dto {
            lfs_api::LfsPlanDto::FetchAll => lfs_fetch::LfsPlan::FetchAll,
            lfs_api::LfsPlanDto::FetchPaths { paths: p } => {
                lfs_fetch::LfsPlan::FetchPaths(paths(p)?)
            }
            lfs_api::LfsPlanDto::PullAll => lfs_fetch::LfsPlan::PullAll,
            lfs_api::LfsPlanDto::PullPaths { paths: p } => lfs_fetch::LfsPlan::PullPaths(paths(p)?),
            lfs_api::LfsPlanDto::PushAll { remote } => lfs_fetch::LfsPlan::PushAll {
                remote: remote.clone(),
            },
            lfs_api::LfsPlanDto::PushObjectIds { remote, oids } => {
                // Oids travel back from the UI, where they may have been through a
                // copy/paste or a support ticket. Case is normalised *before* the
                // check, and then checked by the domain's own rule
                // ([`lfs_fetch::is_hex_oid`], lower-case hex64), for three reasons
                // that point the same way:
                //
                // * Rejection would be a UX error: an upper-case oid is the same
                //   object, so 「无效的 OID」 is a refusal to understand rather than a
                //   protection. Normalising at the boundary is what a boundary is for.
                // * git-lfs's own storage layout is lower-case (measured,
                //   `.git/lfs/objects/<2>/<2>/<64>`, recorded on
                //   [`lfs_fetch::LocalCache::has`]), so the lower-case spelling is the
                //   one argv, the object cache and the oid index all agree on.
                // * Everything downstream of this method may then assume canonical
                //   oids — including the delivery re-read, which would otherwise have
                //   to answer "not cached" for bytes that are on disk.
                //
                // Anything that is not an oid at all is refused here rather than
                // reaching argv, where git-lfs would answer with a path.
                let mut clean = Vec::with_capacity(oids.len());
                for oid in oids {
                    let normalised = oid.to_ascii_lowercase();
                    if !lfs_fetch::is_hex_oid(&normalised) {
                        return Err(ApiError::invalid_oid(oid.clone()));
                    }
                    clean.push(normalised);
                }
                lfs_fetch::LfsPlan::PushObjectIds {
                    remote: remote.clone(),
                    oids: clean,
                }
            }
        })
    }

    /// `git lfs install --local`, trust-gated by the caller
    /// (`router::with_armed_session`, whose body already enforces trust), then
    /// return the preview that no longer applies so the panel can confirm the
    /// state it claimed to change.
    ///
    /// Returning a fresh preview rather than a bool is the difference between
    /// 「已启用」 and 「已启用：4 个 filter 键、3 个钩子写入 `.git/hooks`」 — the second
    /// one is checkable by the user, which is what DESIGN 2.7 demands of a
    /// confirmation.
    pub fn install_lfs_local(
        &mut self,
        force: bool,
    ) -> Result<Option<lfs_api::LfsInstallPreviewDto>, ApiError> {
        self.lfs_lane_mut()?
            .install_local(force)
            .map_err(api_error)?;
        self.lfs_install_preview()
    }
}

/// Which refusal a coverage gap earns — see [`RepoSession::lfs_coverage`].
///
/// Carried as a parameter rather than inferred from the plan because the caller knows
/// the user's intent and the snapshot does not: by the time a plan is a
/// [`lfs_fetch::LfsPlan`], a fetch and a pull are both "these paths, download", and
/// the log line has to say which one the user pressed.
enum LfsGap {
    /// A download of `paths`, with the verb for the support log.
    Download { verb: &'static str },
    /// An upload, where a gap narrows what gets published.
    Push,
}

/// One instant of LFS truth, produced by [`RepoSession::lfs_snapshot`].
///
/// Kept as a struct rather than three return values because the three reads are only
/// meaningful *together*: the gate says whether to trust the rows, the rows are the
/// only lawful input to a plan, and both have to come from the same instant —
/// splitting them across calls is how a panel ends up offering a transfer that the
/// gate it displayed forbids. The object cache is deliberately *not* a field: it is an
/// input to gauging the rows (see [`RepoSession::lfs_snapshot_for`]) rather than an
/// answer anyone renders, and the one place that needs it again later has
/// [`RepoSession::lfs_reread_cache`], because a stale cache listing is worse than a
/// fresh one for a delivery verdict.
struct LfsSnapshot {
    /// Whether transfers may run at all, and why not.
    gate: lfs_fetch::Gate,
    /// Gauges for every path the snapshot classified, in path order — the only
    /// lawful input to `decide_fetch` / `decide_push`.
    gauges: Vec<lfs_fetch::PathGauge>,
    /// The panel rows, already in path order and already DTO-shaped (one page
    /// is taken from the front by [`RepoSession::lfs_status`]).
    rows: Vec<lfs_api::LfsPathStatusDto>,
}

/// What a restricted refusal quotes when the audit names no key — i.e. the
/// restriction came from `.git/hooks` rather than from executable config.
const RESTRICTED_FALLBACK_KEY: &str = "hooks";

fn commit_error(error: CommitRequestError) -> ApiError {
    ApiError::new(error.message_key(), error.message_key())
}

fn rollback_error(error: RollbackError) -> ApiError {
    ApiError::new(error.message_key(), error.message_key())
}

/// One stash entry as resolved by [`RepoSession::stash_target`]: the durable
/// identity the shell holds, the metadata needed to read the entry, and the
/// freshly-derived selector that git's own stash write syntax still requires.
/// The selector is a *derived* value owned by this struct so no caller can carry
/// an old one into a write lane — every writer destructures a target it just
/// resolved.
struct StashTarget {
    selector: String,
    oid: Oid,
    meta: CommitMeta,
}

/// The 2.14.1 stash refusals (scope, keep-index, paused sequencer, selector).
/// Stable engine codes distinct from the adapter's `stash.*` GitError codes (the
/// 4.12.4 dispatch contract lets shells branch on the code); the message keys
/// are the catalogued `stash.*` sentences, and `InProgress` carries the paused
/// operation's `gitop.*` label as context — never interpolated (the generic
/// error path does not interpolate and the sentence lists every candidate).
fn stash_error(error: StashError) -> ApiError {
    match error {
        StashError::InvalidSelector => {
            ApiError::new(crate::ports::E_STASH_INVALID_SELECTOR, error.message_key())
        }
        StashError::NotFound => ApiError::new(crate::ports::E_STASH_NOT_FOUND, error.message_key()),
        StashError::KeepIndexConflict => ApiError::new(
            crate::ports::E_STASH_KEEP_INDEX_CONFLICT,
            error.message_key(),
        ),
        StashError::EmptyScope => {
            ApiError::new(crate::ports::E_STASH_EMPTY_SCOPE, error.message_key())
        }
        StashError::InProgress(label) => {
            ApiError::new(crate::ports::E_STASH_IN_PROGRESS, error.message_key())
                .with_context(label)
        }
    }
}

/// The pop after a Smart Checkout failed. git keeps the entry when it cannot apply
/// it (measured: content conflict exits 1 with "The stash entry is kept", an
/// untracked collision exits 128 with "already exists, no checkout"), so the work
/// stays recoverable and the message has to name the selector rather than imply
/// the changes are gone.
fn restore_conflict_error(selector: &str, error: &ApiError) -> ApiError {
    // The engine key of the underlying failure is diagnostic, not user-facing copy,
    // so it goes to the log (2.10.4: users get a stable code plus localised text).
    tracing::warn!(
        cause = %error.message_key,
        selector,
        "smart checkout could not restore the stash"
    );
    if error.code == crate::ports::E_STASH_RESTORE_PARTIAL {
        // Not rewritten into `checkout.stash_kept`. That sentence tells the user the
        // work is safe *inside the entry*, and after a partial restore it is only half
        // true — the tracked half is already in the worktree
        // (`.tmp/r82b-mixed.log` H1/J1). The partial sentence names both halves and
        // carries the obstacle in `context`, and it is the remedy whichever lane asked
        // for the restore, so the selector stays in the log line above rather than in a
        // second, weaker claim.
        return error.clone();
    }
    ApiError::new(
        crate::ports::E_CHECKOUT_RESTORE_CONFLICT,
        "checkout.stash_kept",
    )
    .with_context(selector)
}

/// Paths currently in conflict. The write lane materialises a conflicted stash
/// apply instead of failing (measured: libgit2 writes the markers and leaves
/// unmerged index entries and returns Ok), so the status is the only place the
/// engine can learn that the restore was not clean.
fn conflict_paths(changes: &[Change]) -> BTreeSet<String> {
    changes
        .iter()
        .filter(|change| change.kind == ChangeKind::Conflict)
        .map(|change| change.path.as_str().to_string())
        .collect()
}

/// The park itself refused, so the update never started.
///
/// A distinct key from the plain `stash.*` push failure because the user's question
/// differs: after a plain stash failure the question is "why did my stash not work",
/// while here the user pressed Update Project and has to be told the update did not
/// happen *and* that their work is still in the worktree. That is the one failure of
/// this flow that can honestly promise nothing moved, which is why it is worth a
/// sentence of its own rather than a reuse.
///
/// `cause` is the engine's own message key and goes to `context` — the translated
/// sentence must not imply a reason (permission, lock, filter) that git did not give,
/// and the raw text is already in the adapter's log line.
fn update_park_error(cause: &str) -> ApiError {
    ApiError::new(crate::ports::E_UPDATE_PARK_FAILED, update::PARK_FAILED).with_context(cause)
}

/// The parked work is still in the stash, split by which leg left it there.
///
/// [`UpdateFailure`] carries the sentence; `selector` names the entry in `context` so
/// the stash panel and the "show details" line agree on where to look. The cause key
/// goes to the log rather than the sentence for the same reason as
/// [`update_park_error`], and it is logged here rather than at the call sites because
/// both of them would otherwise repeat the same `tracing::warn!` shape.
fn update_restore_error(failure: UpdateFailure, cause: &str, selector: &str) -> ApiError {
    tracing::warn!(
        cause,
        selector,
        leg = ?failure,
        "update project left the parked work in the stash"
    );
    ApiError::new(
        crate::ports::E_UPDATE_RESTORE_CONFLICT,
        failure.message_key(),
    )
    .with_context(selector)
}

/// The discard half of a Force Checkout failed part-way through. Some listed
/// paths may already be gone, so this must not read as the plain rollback error
/// (which would suggest nothing happened) nor as a checkout failure; the shell
/// re-reads the plan and shows whatever still blocks the switch.
fn discard_failed_error(cause: &str) -> ApiError {
    tracing::warn!(cause, "force checkout could not discard the blocking work");
    ApiError::new(
        crate::ports::E_CHECKOUT_DISCARD_FAILED,
        "checkout.discard_failed",
    )
}

/// The unstage half of 「取消暂存并切换」 failed. Nothing was switched and nothing was
/// thrown away — `reset_paths` either rewrote the index entries or did not — so this is
/// neither [`discard_failed_error`] (work was not destroyed) nor `reset.failed` (the copy
/// of which describes a commit-level undo the user never asked for). The refusal stays on
/// screen with the staged removals still staged.
fn unstage_failed_error(cause: &str) -> ApiError {
    tracing::warn!(
        cause,
        "unstage-and-switch could not clear the staged removals"
    );
    ApiError::new(
        crate::ports::E_CHECKOUT_UNSTAGE_FAILED,
        "checkout.unstage_failed",
    )
}

fn api_error(error: GitError) -> ApiError {
    error.into()
}

/// Fold one [`BlobBytes`] into the `Option<Vec<u8>>` envelope every blob
/// consumer in this file already speaks. `Absent` stays the `None` it always
/// was; `TooLarge` — the state the old `Option` shape could not say — must not
/// fold into that same `None`, because a refusal rendered as "this commit holds
/// no such path" is the D60 ④ bug class this type exists to prevent: an empty
/// diff pane, or an export patch silently missing a file (2.14.3 冲突:
/// 不部分写入). Every consumer here is user-visible (diff viewer, patch
/// export), so the refusal is surfaced under its own code with the measured
/// size in the context — never as an empty success.
fn take_blob(answer: BlobBytes, path: &RepoPath) -> Result<Option<Vec<u8>>, ApiError> {
    match answer {
        BlobBytes::Bytes(bytes) => Ok(Some(bytes)),
        BlobBytes::Absent => Ok(None),
        BlobBytes::TooLarge { size } => Err(ApiError::new(E_BLOB_TOO_LARGE, "blob.too_large")
            .with_context(format!("{}: {size} bytes", path.as_str()))),
    }
}

/// The rename source of a commit-style changed-file row, gated on the KIND,
/// never on `old_path` alone.
///
/// The gate matters because a git copy (`C`) also carries a source path in the
/// listing — and for a copy the destination's add-only section is CORRECT (the
/// source must survive untouched; deleting it is precisely the bug this fix
/// avoids introducing). Only [`ChangeKind::Renamed`] means "the source moves
/// away"; the port doc on `ChangedFile::old_path` records the same rule, and
/// the CLI parser folds copy rows into `Added` before they get here, so the
/// kind gate and the data agree.
fn changed_file_rename(file: &crate::ports::ChangedFile) -> Option<&RepoPath> {
    match file.kind {
        ChangeKind::Renamed => file.old_path.as_ref(),
        _ => None,
    }
}

/// The rename source of a working-state [`Change`] row; delegates to
/// [`Change::rename_pair`], which already encodes the same kind gate.
fn change_rename(change: &Change) -> Option<&RepoPath> {
    change.rename_pair().map(|(old, _)| old)
}

/// The content token a diff answer can vouch for, from the same bytes the hunks
/// are computed from (DESIGN.md D101).
///
/// `None` — reported as an absent field, never as a fabricated token — when the
/// worktree side is not bytes the caller could act on: `Absent` (no file to revert
/// into) or `TooLarge` (the read gate refused it, so the panel shows the Oversized
/// card rather than hunks). Both degrade the revert lane's staleness check to the
/// range check alone, which is the documented posture of
/// [`crate::domain::hunk_revert::HunkRevertInput::viewed_token`] — a weakening the
/// engine states, not a pass it hides.
///
/// The hasher is the git2 lane's [`crate::adapters::git2::blob_token`] even when the
/// bytes came from gix, because it is a stateless hash over the bytes in hand: the
/// lane that read them is irrelevant, and hashing in one place is what keeps a token
/// minted by a gix read comparable against one minted at git2 write time.
fn side_token(pair: &crate::ports::FileContentPair) -> Result<Option<String>, ApiError> {
    match pair.worktree.as_bytes() {
        Some(bytes) => Ok(Some(
            crate::adapters::git2::blob_token(bytes).map_err(api_error)?,
        )),
        None => Ok(None),
    }
}

/// Split the two-sided UI selection (`${side}:${line}` keys, sent verbatim)
/// into the left/right line sets the shared projection consumes. The engine is
/// the validator of these numbers — the projection turns any number that misses
/// a changed line into `ProjectionError::Stale` (TASK §1.4), so the UI keeps no
/// second copy of the "is this selection still valid" logic.
fn split_selection(lines: &[crate::api::advanced::StageLineDto]) -> (BTreeSet<u32>, BTreeSet<u32>) {
    use crate::api::advanced::StageLineSideDto;
    let left = lines
        .iter()
        .filter(|line| line.side == StageLineSideDto::Left)
        .map(|line| line.line)
        .collect();
    let right = lines
        .iter()
        .filter(|line| line.side == StageLineSideDto::Right)
        .map(|line| line.line)
        .collect();
    (left, right)
}

/// Map a projection failure onto the stable wire contract. `Empty` cannot reach
/// here (both callers gate on `lines.is_empty()` first with their own
/// `*.nothing_selected` code) but maps to the same family rather than panicking,
/// so a future caller cannot smuggle a no-op write past the gate. The stale
/// message separates the two steps the user must take (refresh, then reselect)
/// per TASK §1.4.
fn projection_error(
    direction: &str,
    error: crate::domain::stage_lines::ProjectionError,
    path: &str,
) -> ApiError {
    use crate::domain::stage_lines::ProjectionError;
    match error {
        ProjectionError::Empty => {
            ApiError::new("stage.nothing_selected", "stage.nothing_selected").with_context(path)
        }
        ProjectionError::Stale {
            requested,
            resolved,
        } => {
            tracing::debug!(
                direction,
                requested,
                resolved,
                "stale line selection rejected"
            );
            ApiError::new("stage.stale_selection", "stage.stale_selection").with_context(path)
        }
    }
}

/// The outcome of [`RepoSession::three_way_versions`]: either the three byte
/// versions, or why this path has none to show.
///
/// A sum rather than `Result<_, ApiError>` because the two lanes answer the *same*
/// refusal differently by design — the read lane opens its three panes with a banner,
/// the write lane refuses — and an `ApiError` would force the read lane to reverse the
/// code back into a `ThreeWayUnavailableDto` arm to decide its banner. Carrying the
/// reason as data keeps the classification in one place and each lane's presentation
/// in the other.
enum ThreeWaySides {
    Versions {
        /// Whether the path has an index entry at all — the patch's `exists` side,
        /// which distinguishes an empty staged file from an unstaged new file and
        /// cannot be recovered from `staged_bytes` once the `Option` is unwrapped.
        staged_exists: bool,
        base_bytes: Vec<u8>,
        staged_bytes: Vec<u8>,
        local_bytes: Vec<u8>,
    },
    Unavailable(crate::api::advanced::ThreeWayUnavailableDto),
}

/// The message key for a shape the 3-way view cannot render.
///
/// The read lane reports the same fact as an `unavailable` banner and the write lane
/// as an error, and both name this one key: "this file is binary" is the same
/// sentence whichever way it arrives, and a second vocabulary would be two copies to
/// keep in agreement (and two chances for the dialog to contradict its own banner).
fn three_way_unavailable_key(
    unavailable: crate::api::advanced::ThreeWayUnavailableDto,
) -> &'static str {
    use crate::api::advanced::ThreeWayUnavailableDto as Unavailable;
    match unavailable {
        Unavailable::NoHead => "staging.threeway.no_head",
        Unavailable::Unmerged => "staging.threeway.unmerged",
        Unavailable::Gitlink => "staging.threeway.gitlink",
        Unavailable::Binary => "staging.threeway.binary",
        Unavailable::Oversized => "staging.threeway.oversized",
    }
}

/// Refuse a partial write over content whose line boundaries cannot be trusted.
///
/// Every projection lane — `stage_hunks`, `stage_lines`, `unstage_hunks`,
/// `unstage_lines` — rebuilds a blob by walking `diff(a, b)` line by line, so the
/// write is faithful only if both sides are text the differ actually read. Binary
/// content has no lines in the diff's sense (`ContentStatus::classify` sniffs the
/// same 8000-byte window git does), and an oversized file is not even rendered by
/// the viewer, so the "hunk 3" the user clicked may not exist on their screen.
/// Either way the projection would still *succeed* and produce plausible bytes —
/// nothing downstream can tell a faithful projection from one built over content
/// the user was never shown, which is why this refuses before the projection
/// rather than checking the result.
///
/// One function for all four lanes because the fact is the same in all four, and
/// a per-lane copy is exactly how the two *stage* lanes ended up with no gate at
/// all while both unstage lanes had one: an unguarded `stage_hunks` over a staged
/// binary blob writes an index built from a diff of NUL bytes, and the diff tab
/// hides the rows that would have warned about it (2.9.1 non-text tab). The keys
/// stay per-direction because the honest sentence must name the action that does
/// work — "stage the whole file" and "unstage the whole file" are not
/// interchangeable advice, unlike `stage.stale_selection` above, whose sentence
/// names the viewer and so serves both ways.
///
/// Binary and oversized share one key per direction rather than one per shape,
/// because the advice is identical ("do the whole file instead") and two sentences
/// for one action are two sentences that can drift — the posture `unstage.binary`
/// already states ("binary or too large") and the reason `staging.threeway` keeps
/// one vocabulary across its read banner and its write error. `Oversized` is the
/// rarer of the two to reach here: a side over the *read* limit refuses itself in
/// [`BlobBytes::take_bytes_or_refuse`] with `blob.too_large`, so what this
/// classification catches is a file over the viewer's budget but under the
/// reader's — ordinary text whose hunk numbers the screen never drew.
///
/// Runs before [`require_honest_hunk_partition`] at every call site: this is a
/// fact about the content, that one a fact about the view, and the content answer
/// does not depend on what the viewer is set to (DESIGN.md D97 gate ordering).
///
/// The key comes from a `*_key` function because `ui/scripts/check-i18n.mjs`
/// derives the engine contract from Rust *mint sites*: inlined into an `if`/`else`
/// expression the two literals match none of its patterns, the audit silently
/// loses `unstage.binary` too, and the locale entries become copy nothing can
/// prove is reachable.
fn unprojectable_content_key(unstage: bool) -> &'static str {
    if unstage {
        "unstage.binary"
    } else {
        "stage.binary"
    }
}

fn require_projectable_content(
    unstage: bool,
    path: &str,
    sides: [&[u8]; 2],
) -> Result<(), ApiError> {
    for side in sides {
        let refused = matches!(
            crate::domain::diff::ContentStatus::classify(side),
            crate::domain::diff::ContentStatus::Binary
                | crate::domain::diff::ContentStatus::Oversized
        );
        if refused {
            let key = unprojectable_content_key(unstage);
            return Err(ApiError::new(key, key).with_context(path));
        }
    }
    Ok(())
}

/// Refuse a hunk-grain write when the viewer's whitespace *display* setting
/// makes the hunk positions the user clicked mean something other than the
/// content the strict write will adopt.
///
/// Hunk indices are positions, so a write is faithful exactly when the diff it
/// recomputes — `DoNotIgnore`, because a whitespace-tolerant diff would move
/// content the user never selected (ground truth (d)), so lenient strategies are
/// never adopted on an index write — is the diff the viewer rendered. `strategy`
/// is what the viewer rendered with; `context` must be the viewer's own clamped
/// value because it is the other partition input (the client sends the same
/// `settings.diff.contextLines` to both the read and the write, and the clamp is
/// identical, so the two agree by construction).
///
/// The comparison is over whole hunks, line statuses included, not over hunk
/// headers. Three distinct dishonesties hide behind a matching header count:
/// leniency can erase a hunk entirely, merge or split two, or — the subtle one —
/// keep one hunk whose header is unchanged while demoting a whitespace-only
/// changed line from Removed+Added to Context. The projection copies a Context
/// line from the old side and an Added line from the new side, so that third case
/// is precisely a change the user was shown as unchanged text and would have
/// staged anyway. Only a line-by-line comparison refuses it.
///
/// `None` (a client that sends no viewer state) is honest: it is the same posture
/// as the read side's `unwrap_or(DoNotIgnore)`, so "nothing sent" and "sent
/// do_not_ignore" render identically and there is nothing to disagree with. Because
/// both early returns precede any diff work, a viewer on the default setting pays
/// nothing; only a lenient view costs the two extra computes, and a whole-file diff
/// is affordable here (hunk_grain ground truth (e) measured the same pass).
///
/// Refusing rather than adopting the lenient partition is the conservative choice,
/// and it is the only one consistent with ground truth (d): "the display setting
/// changes what a hunk stage writes" is a second write semantic the design does not
/// have, and silently widening the user's selection to the strict span is the
/// content-they-never-asked-for failure this gate exists to prevent.
///
/// One key serves both directions, as `stage.stale_selection` already does: the
/// honest sentence names the viewer's setting, not the write, and the action that
/// fixes it is the same click either way.
fn require_honest_hunk_partition(
    old: &[u8],
    new: &[u8],
    strategy: Option<crate::api::WhitespaceStrategyDto>,
    context: usize,
    path: &str,
) -> Result<(), ApiError> {
    let Some(display) = strategy else {
        return Ok(());
    };
    let display: WhitespaceStrategy = display.into();
    if display == WhitespaceStrategy::DoNotIgnore {
        return Ok(());
    }
    if crate::domain::diff::FileDiff::compute(old, new, display, context)
        == crate::domain::diff::FileDiff::compute(
            old,
            new,
            WhitespaceStrategy::DoNotIgnore,
            context,
        )
    {
        return Ok(());
    }
    Err(ApiError::new(
        "stage.whitespace_display_mismatch",
        "stage.whitespace_display_mismatch",
    )
    .with_context(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Base fixture for the partition gate: twenty plain lines, so a change can
    /// be placed far enough from another to land in its own hunk at the default
    /// context.
    fn base_lines() -> Vec<String> {
        (1..=20).map(|index| format!("line{index}")).collect()
    }

    fn bytes_with(edits: &[(usize, &str)]) -> Vec<u8> {
        let mut lines = base_lines();
        for (index, text) in edits {
            lines[*index] = text.to_string();
        }
        (lines.join("\n") + "\n").into_bytes()
    }

    fn hunk_bounds(
        old: &[u8],
        new: &[u8],
        strategy: WhitespaceStrategy,
    ) -> Vec<(u32, u32, u32, u32)> {
        crate::domain::diff::FileDiff::compute(old, new, strategy, context_lines(None))
            .hunks
            .iter()
            .map(|h| (h.left_start, h.left_count, h.right_start, h.right_count))
            .collect()
    }

    #[test]
    fn hunk_partition_gate_accepts_absent_or_strict_viewer_state() {
        // A file whose lenient view *would* erase a hunk, shown to a client that
        // declares no display setting at all. Refusing here would mean the gate
        // invents a lenient view the caller never claimed — the read side's
        // `unwrap_or(DoNotIgnore)` posture must hold on the write side too.
        let old = bytes_with(&[]);
        let new = bytes_with(&[(7, "line8 ")]);
        assert_eq!(
            hunk_bounds(&old, &new, WhitespaceStrategy::DoNotIgnore).len(),
            1
        );
        assert_eq!(
            hunk_bounds(&old, &new, WhitespaceStrategy::TrimWhitespaces).len(),
            0
        );
        assert!(
            require_honest_hunk_partition(&old, &new, None, context_lines(None), "a.txt").is_ok()
        );
        // The same content claimed to be rendered strictly is writable: the gate
        // keys off the declared setting, never off what the content *could* look like.
        assert!(require_honest_hunk_partition(
            &old,
            &new,
            Some(crate::api::WhitespaceStrategyDto::DoNotIgnore),
            context_lines(None),
            "a.txt"
        )
        .is_ok());
    }

    #[test]
    fn hunk_partition_gate_refuses_a_view_that_erases_a_hunk() {
        // The shape the gate exists for: the strict write sees one hunk, the
        // lenient screen shows none. Hunk index 0 is in range for the write yet
        // names content the user cannot see, so `stale` cannot report it — only a
        // refusal can. Key and context are asserted as the contract the UI renders.
        let old = bytes_with(&[]);
        let new = bytes_with(&[(7, "line8 ")]);
        let failure = require_honest_hunk_partition(
            &old,
            &new,
            Some(crate::api::WhitespaceStrategyDto::TrimWhitespaces),
            context_lines(None),
            "a.txt",
        )
        .expect_err("a view with no hunk cannot authorize a one-hunk write");
        assert_eq!(failure.code, "stage.whitespace_display_mismatch");
        assert_eq!(failure.message_key, "stage.whitespace_display_mismatch");
        assert_eq!(failure.context.as_deref(), Some("a.txt"));
    }

    #[test]
    fn hunk_partition_gate_refuses_a_view_that_drops_one_of_two_hunks() {
        // The sharper half of the same bug: the counts differ, so a click on the
        // screen's second hunk would address the write's second hunk — which does
        // not exist — while a click on its first would be fine. Positions cannot be
        // reconciled across partitions of different length.
        let old = bytes_with(&[]);
        let new = bytes_with(&[(4, "LINE5"), (14, "line15 ")]);
        assert_eq!(
            hunk_bounds(&old, &new, WhitespaceStrategy::IgnoreWhitespaces).len(),
            1
        );
        assert_eq!(
            hunk_bounds(&old, &new, WhitespaceStrategy::DoNotIgnore).len(),
            2
        );
        assert!(require_honest_hunk_partition(
            &old,
            &new,
            Some(crate::api::WhitespaceStrategyDto::IgnoreWhitespaces),
            context_lines(None),
            "a.txt",
        )
        .is_err());
    }

    #[test]
    fn hunk_partition_gate_refuses_a_lenient_span_even_with_one_hunk() {
        // Equal hunk *counts* are not equal positions. A real change next to a
        // whitespace-only one stays one hunk under both views, but the lenient view
        // demotes the trailing-space line to context and so narrows the span: the
        // screen's hunk 0 is a smaller region than the hunk the strict write adopts,
        // and staging it would record a change the user was shown as unchanged text.
        // Refusing is the conservative half of ground truth (d) — the alternative is
        // inventing a second, display-driven write semantic (see the gate's doc).
        let old = bytes_with(&[]);
        let new = bytes_with(&[(4, "LINE5"), (5, "line6 ")]);
        let lenient = hunk_bounds(&old, &new, WhitespaceStrategy::TrimWhitespaces);
        let strict = hunk_bounds(&old, &new, WhitespaceStrategy::DoNotIgnore);
        assert_eq!(lenient.len(), 1);
        assert_eq!(strict.len(), 1);
        assert_ne!(
            lenient, strict,
            "the fixture must differ in span, not count"
        );
        assert!(require_honest_hunk_partition(
            &old,
            &new,
            Some(crate::api::WhitespaceStrategyDto::TrimWhitespaces),
            context_lines(None),
            "a.txt",
        )
        .is_err());
    }

    #[test]
    fn hunk_partition_gate_allows_leniency_that_changes_nothing() {
        // The cost side of the trade, kept honest: a lenient display over content it
        // cannot reinterpret must not cost the user hunk staging. Two identical real
        // changes under every strategy, so every view agrees on the partition.
        let old = bytes_with(&[]);
        let new = bytes_with(&[(4, "LINE5"), (14, "LINE15")]);
        for strategy in crate::domain::diff::WhitespaceStrategy::all() {
            assert!(
                require_honest_hunk_partition(
                    &old,
                    &new,
                    Some(strategy.into()),
                    context_lines(None),
                    "a.txt",
                )
                .is_ok(),
                "content-free leniency refused under {strategy:?}"
            );
        }
    }

    #[test]
    fn hunk_partition_gate_accepts_identical_sides_under_any_strategy() {
        // Every strategy agrees on "no hunks", so a lenient viewer over an
        // unchanged file is never a mismatch. Without this, a lenient setting would
        // turn every no-op write into an error dialog.
        let both = bytes_with(&[]);
        for strategy in crate::domain::diff::WhitespaceStrategy::all() {
            assert!(
                require_honest_hunk_partition(
                    &both,
                    &both,
                    Some(strategy.into()),
                    context_lines(None),
                    "a.txt",
                )
                .is_ok(),
                "identical sides refused under {strategy:?}"
            );
        }
    }

    #[test]
    fn stash_error_mapper_uses_stable_codes_and_catalogued_keys() {
        // Codes are the dispatch contract (4.12.4); keys are the catalogued
        // sentences in engineMessages (`stash.*`) — both sides asserted.
        let cases = [
            (StashError::InvalidSelector, "E_STASH_INVALID_SELECTOR"),
            (StashError::NotFound, "E_STASH_NOT_FOUND"),
            (StashError::KeepIndexConflict, "E_STASH_KEEP_INDEX_CONFLICT"),
            (StashError::EmptyScope, "E_STASH_EMPTY_SCOPE"),
            (
                StashError::InProgress("gitop.rebasing"),
                "E_STASH_IN_PROGRESS",
            ),
        ];
        for (error, code) in cases {
            let key = error.message_key().to_string();
            let api = stash_error(error);
            assert_eq!(api.code, code);
            assert_eq!(api.message_key, key);
            assert!(key.starts_with("stash."));
        }
        // The paused-operation detail travels as context, never interpolated.
        let api = stash_error(StashError::InProgress("gitop.rebasing"));
        assert_eq!(api.context.as_deref(), Some("gitop.rebasing"));
        // Non-context variants keep the field absent (skip_serializing_if).
        assert!(stash_error(StashError::EmptyScope).context.is_none());
    }

    fn write_file(root: &std::path::Path, rel: &str, content: &str) {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(path, content).expect("write fixture file");
    }

    fn git_in(dir: &std::path::Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn write_bytes(root: &std::path::Path, rel: &str, content: &[u8]) {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(path, content).expect("write fixture bytes");
    }

    /// `git init` plus the two settings every fixture needs: an identity (so a
    /// commit succeeds on a machine with no global config, and never reads one)
    /// and `core.autocrlf false`, because the image fixtures are compared **byte
    /// for byte** — a line-ending filter would rewrite them and the byte
    /// equality that proves the transport would then prove nothing.
    fn init_repo(dir: &std::path::Path) {
        git_in(dir, &["init", "-q", "-b", "main"]);
        git_in(dir, &["config", "user.name", "Ada Lovelace"]);
        git_in(dir, &["config", "user.email", "ada@example.com"]);
        git_in(dir, &["config", "core.autocrlf", "false"]);
    }

    /// Open a session the way the router does: one read lane, with the
    /// system-git fallback attached only when the primary lane is gix.
    ///
    /// Extracted from `assert_counts_on_snapshot` so the image-byte tests run the
    /// same two-lane matrix without a third copy of the long
    /// constructor — the constructor is where a new port would have to be wired
    /// in, and three copies of it is three places to forget.
    fn open_session(dir: &std::path::Path, with_gix_primary: bool) -> RepoSession {
        open_session_trusted(dir, with_gix_primary, true)
    }

    /// [`open_session`] with the trust flag exposed, because one of that flag's jobs is to be
    /// *testable as a filter*.
    ///
    /// Kept as the single place the long constructor appears rather than as a second copy: the
    /// constructor is where a new port gets wired in, and a test-local duplicate is the shape whose
    /// doc warns that duplicates are where wiring gets forgotten. `initially_trusted` is `true` for
    /// every existing caller because they exercise git behaviour, not the gate; only the gate's own
    /// tests need `false`.
    fn open_session_trusted(
        dir: &std::path::Path,
        with_gix_primary: bool,
        initially_trusted: bool,
    ) -> RepoSession {
        let read: Box<dyn crate::ports::GitRead> = if with_gix_primary {
            Box::new(crate::adapters::gix::GixRepo::open(dir).expect("open gix lane"))
        } else {
            Box::new(crate::adapters::cli::CliGit::new(dir))
        };
        let fallback: Option<Box<dyn crate::ports::GitRead>> = with_gix_primary.then(|| {
            Box::new(crate::adapters::cli::CliGit::new(dir)) as Box<dyn crate::ports::GitRead>
        });
        RepoSession::open_with_cache(
            crate::domain::ids::RepoId::new(dir.to_string_lossy().replace('\\', "/")),
            dir.to_path_buf(),
            read,
            fallback,
            Box::new(crate::adapters::git2::Git2Repo::open(dir).expect("open write lane")),
            Box::new(crate::adapters::cli::CliSync::new(dir)),
            Box::new(crate::adapters::modules::FsModuleDetector::new()),
            None,
            initially_trusted,
            std::sync::Arc::new(std::sync::Mutex::new(0)),
        )
        .expect("open session")
        .0
    }

    /// `attach_counts` runs in the scan methods before the rows are published, so the
    /// end-to-end assertion is on the snapshot DTO: both sides of an `MM` file carry
    /// their own numbers, an untracked row carries none, and the summary
    /// totals (computed before attach) are untouched either way.
    fn assert_counts_on_snapshot(dir: &std::path::Path, with_gix_primary: bool) {
        let mut session = open_session(dir, with_gix_primary);

        write_file(dir, "a.txt", "a\nb\nc\nd\ne\n");
        write_file(dir, "u.txt", "new\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        // a.txt becomes MM: 1+/1- staged, then 1+/0- on top of that.
        write_file(dir, "a.txt", "a\nB\nc\nd\ne\n");
        git_in(dir, &["add", "a.txt"]);
        write_file(dir, "a.txt", "a\nB\nc\nd\ne\ng\n");
        // u.txt was committed by the `add -A` above, so editing it is a tracked
        // modification (`1 .M`, `.tmp/probe86.log` §A) — a worktree-only row.
        write_file(dir, "u.txt", "new\nchanged after the base commit\n");
        // n.txt is never staged, so it is the only genuinely untracked row
        // (`? n.txt`, probe86 §A of the second shape).
        write_file(dir, "n.txt", "brand new\n");

        let snapshot = session.snapshot().expect("snapshot");
        let row = |path: &str, stage: crate::api::StageDto| {
            snapshot
                .changes
                .iter()
                .find(|c| c.path == path && c.stage == stage)
                .unwrap_or_else(|| panic!("missing row {stage:?}:{path} in {:?}", snapshot.changes))
        };
        let staged = row("a.txt", crate::api::StageDto::Staged);
        // The exact numbers are the point: the staged row must show the
        // index-vs-HEAD delta, not the worktree delta folded on top of it
        // (the probe72 §Q4 rejection of a single `--numstat HEAD` call).
        assert_eq!((staged.additions, staged.deletions), (Some(1), Some(1)));
        let unstaged = row("a.txt", crate::api::StageDto::Unstaged);
        assert_eq!((unstaged.additions, unstaged.deletions), (Some(1), Some(0)));
        // A worktree-only tracked edit gets its number from the unstaged side
        // alone (no staged row exists for it).
        let modified = row("u.txt", crate::api::StageDto::Unstaged);
        assert_eq!(modified.kind, crate::api::ChangeKindDto::Modified);
        assert_eq!((modified.additions, modified.deletions), (Some(1), Some(0)));
        assert!(snapshot
            .changes
            .iter()
            .all(|c| !(c.path == "u.txt" && c.stage == crate::api::StageDto::Staged)));
        // Untracked files appear in no numstat variant (probe72 §Q3): no row,
        // so the DTO keeps both fields None rather than inventing 0/0.
        let untracked = row("n.txt", crate::api::StageDto::Unstaged);
        assert_eq!(untracked.kind, crate::api::ChangeKindDto::Untracked);
        assert_eq!((untracked.additions, untracked.deletions), (None, None));
    }

    #[test]
    fn snapshot_attaches_counts_to_both_stage_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_counts_on_snapshot(dir.path(), false);
    }

    #[test]
    fn gix_primary_lane_defers_counts_to_the_cli_fallback() {
        // The gix lane leaves `change_counts` at `E_NOT_IMPLEMENTED` (native
        // stats = re-diffing every blob; see the port doc), so the rows it
        // produces must still get honest numbers via the system-git fallback —
        // both lanes read the same index and worktree.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_counts_on_snapshot(dir.path(), true);
    }

    /// `git` stdout for the probes that need an object id (the stash and revspec
    /// cases below pin revisions the way the UI does — by oid).
    fn git_out(dir: &std::path::Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// The image byte transport, end to end through the read lane the router
    /// would actually use.
    ///
    /// Run once per lane because both halves of the contract are lane
    /// implementations: `read_blob_at` (gix prices from the object header, the
    /// CLI lane from `cat-file --batch-check -Z`) and `rev_parse` (gix
    /// `rev_parse_single`, CLI `rev-parse --verify --quiet <rev>^{commit}`) —
    /// and the revspecs the UI sends for the commit and stash scopes go through
    /// the second one. An empty `rev` on the base side is HEAD, which is what the
    /// worktree diff's left pane shows.
    ///
    /// Every positive assertion compares **bytes**, not lengths: two fixtures that
    /// differ only in IHDR's height field would have identical lengths, so a
    /// transport that read one side twice would still pass a length check.
    fn assert_image_bytes_on_session(dir: &std::path::Path, with_gix_primary: bool) {
        use crate::api::ImageSideDto;
        use crate::domain::imagediff::{fixtures::png, MAX_IMAGE_PIXELS_PER_SIDE};

        const LOGO: &str = "docs/logo.png";
        let lane = if with_gix_primary { "gix+cli" } else { "cli" };

        write_bytes(dir, LOGO, &png(1200, 630));
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        let mut session = open_session(dir, with_gix_primary);

        let first = png(1200, 630);
        let second = png(1200, 631);
        write_bytes(dir, LOGO, &second);

        // The two sides of the worktree tab are two different reads: HEAD's blob
        // and the file on disk. Same path, same moment, different content — the
        // viewer's whole premise.
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Base, None)
                .expect("base side"),
            first,
            "{lane}: base side must be HEAD's blob"
        );
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Worktree, None)
                .expect("worktree side"),
            second,
            "{lane}: worktree side must be the bytes on disk"
        );

        // Second commit, so a pinned revision can be asked for the content the
        // *previous* revision held — the exact pair `imageByteScope` builds for
        // the commit tab (`<id>^` / `<id>`).
        git_in(dir, &["add", LOGO]);
        git_in(dir, &["commit", "-q", "-m", "second"]);
        let head = git_out(dir, &["rev-parse", "HEAD"]);
        let parent = git_out(dir, &["rev-parse", "HEAD^"]);
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Base, Some(&format!("{head}^")))
                .expect("parent revision"),
            first,
            "{lane}: `<head>^` is the commit tab's left pane"
        );
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Worktree, Some(&head))
                .expect("head revision"),
            second,
            "{lane}: a pinned revision must win over the side's own default"
        );
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Base, Some(&parent))
                .expect("parent by oid"),
            first,
            "{lane}: a bare oid resolves the same as the caret form"
        );

        // Stash tab: the UI sends the entry's oid and `<oid>^` (never a
        // `stash@{N}` selector, which `stash_target` cannot parse by
        // construction). The entry's own commit holds the stashed content; its
        // parent is HEAD at stash time.
        let third = png(1200, 632);
        write_bytes(dir, LOGO, &third);
        session
            .stash_push(Some("wip"), false, false, &[])
            .expect("stash a worktree edit");
        let entries = session.stash_list().expect("stash list").entries;
        assert_eq!(entries.len(), 1, "{lane}: one entry expected");
        let oid = &entries[0].oid;
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Base, Some(&format!("{oid}^")))
                .expect("stash parent revision"),
            second,
            "{lane}: `<stash-oid>^` is the stash tab's left pane"
        );
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Worktree, Some(oid.as_str()))
                .expect("stash revision"),
            third,
            "{lane}: the stash commit itself holds the stashed bytes"
        );
        // Stashing reset the worktree, so the disk read follows HEAD again.
        assert_eq!(
            session
                .image_bytes(LOGO, ImageSideDto::Worktree, None)
                .expect("worktree after stash"),
            second,
            "{lane}: after a stash the disk holds the reset content"
        );

        // ---- refusals -------------------------------------------------------
        // Each of these is reachable *only* through this method, which is where
        // availability and policy meet: the code is what the UI dispatches on and
        // the context is what its card prints.

        // A revision that no longer exists (rebase/reset between click and fetch).
        let unknown = session
            .image_bytes(LOGO, ImageSideDto::Base, Some("no-such-rev-anywhere"))
            .expect_err("{lane}: an unresolvable revspec must refuse");
        assert_eq!(unknown.code, "compare.unknown_revision");
        assert_eq!(unknown.context.as_deref(), Some("no-such-rev-anywhere"));

        // A side that does not hold the path. Absence is a refusal, not empty
        // bytes: zero bytes would draw an empty image frame for a file that was
        // never there.
        let no_blob = session
            .image_bytes(
                "docs/never-committed.png",
                ImageSideDto::Base,
                Some(head.as_str()),
            )
            .expect_err("{lane}: a path absent from that commit must refuse");
        assert_eq!(no_blob.code, "image.missing_side");
        assert_eq!(no_blob.context.as_deref(), Some("docs/never-committed.png"));
        std::fs::remove_file(dir.join("docs").join("logo.png")).expect("delete worktree file");
        let no_file = session
            .image_bytes(LOGO, ImageSideDto::Worktree, None)
            .expect_err("{lane}: a deleted worktree file must refuse");
        assert_eq!(no_file.code, "image.missing_side");
        assert_eq!(no_file.context.as_deref(), Some(LOGO));

        // The gate runs on the bytes actually handed over, not on the status that
        // promised them: `Image` only meant "previewable when I looked". A file
        // that grew past the pixel cap since the diff read — or that was never an
        // image at all — has to land on the card that explains it.
        write_bytes(dir, "docs/huge.png", &png(8_388_609, 1));
        let pixels = session
            .image_bytes("docs/huge.png", ImageSideDto::Worktree, None)
            .expect_err("{lane}: an over-cap header must refuse on delivery");
        assert_eq!(pixels.code, "image.too_many_pixels");
        assert_eq!(
            pixels.context.as_deref(),
            Some(format!(
                "docs/huge.png: {} / {MAX_IMAGE_PIXELS_PER_SIDE} px",
                8_388_609u64
            ))
            .as_deref()
        );
        write_bytes(dir, "docs/notes.txt", b"just prose, no header");
        let not_image = session
            .image_bytes("docs/notes.txt", ImageSideDto::Worktree, None)
            .expect_err("{lane}: a text side must refuse on delivery");
        assert_eq!(not_image.code, "image.unsupported_format");
        // Nothing was measured, so nothing is reported: the card renders no value
        // line rather than an empty one.
        assert_eq!(not_image.context, None);
        // A header that lies about its own geometry.
        write_bytes(dir, "docs/broken.png", &png(0, 0));
        let malformed = session
            .image_bytes("docs/broken.png", ImageSideDto::Worktree, None)
            .expect_err("{lane}: zero dimensions must refuse");
        assert_eq!(malformed.code, "image.malformed_header");
    }

    #[test]
    fn image_bytes_reads_both_sides_and_refuses_on_the_cli_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_image_bytes_on_session(dir.path(), false);
    }

    #[test]
    fn image_bytes_reads_both_sides_and_refuses_on_the_gix_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_image_bytes_on_session(dir.path(), true);
    }

    #[test]
    fn image_byte_transport_refuses_paths_and_an_unborn_head() {
        // Path validation happens before any read, so it needs no repository
        // state — and must not depend on one: `RepoPath` rejects `..` outright,
        // which is what keeps a crafted tab from reading outside the work tree.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        let session = open_session(dir.path(), false);
        let escaped = session
            .image_bytes("../outside.png", crate::api::ImageSideDto::Worktree, None)
            .expect_err("a traversal path must refuse");
        assert_eq!(escaped.code, "router.invalid_path");
        assert_eq!(escaped.context.as_deref(), Some("../outside.png"));

        // Base with no commits: the honest answer is "this repository has no
        // HEAD", not "the file is missing" — the user's fix is different, and a
        // first launch on a fresh `git init` hits exactly this.
        let unborn = session
            .image_bytes("docs/logo.png", crate::api::ImageSideDto::Base, None)
            .expect_err("an unborn HEAD must refuse");
        assert_eq!(unborn.code, "repo.unborn");
    }

    #[test]
    fn image_byte_transport_charges_the_byte_cap_to_the_delivered_bytes() {
        // The byte gate is the cap that an over-pixel fixture cannot reach, and
        // this is the one arm proving the gate is applied to a *work-tree* read
        // too (the pair-status half of the cap is asserted in `app::diff`'s
        // tests). 1 MiB of padding over a 4×4 header: pixels well inside the
        // cap, so only the byte gate can answer. One lane is enough — the gate
        // runs above the port, after the bytes exist.
        use crate::domain::imagediff::{fixtures::png, MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE};
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        let mut big = png(4, 4);
        big.resize(MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1, 0x20);
        write_bytes(dir.path(), "big.png", &big);
        let session = open_session(dir.path(), true);
        let error = session
            .image_bytes("big.png", crate::api::ImageSideDto::Worktree, None)
            .expect_err("one byte past the message cap must refuse");
        assert_eq!(error.code, "image.too_many_bytes");
        assert_eq!(
            error.context.as_deref(),
            Some(format!(
                "big.png: {} / {MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE} bytes",
                MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1
            ))
            .as_deref()
        );
    }

    // ---- Diff baseline (gap ⑦, DESIGN.md 2.3) --------------------------------
    //
    // One fixture drives the aimable read through *both* read lanes: gix's
    // `rev_parse_single` answers `HEAD:f.txt` with a blob oid and `HEAD^{tree}`
    // with a tree oid (measured: plain `rev-parse` rc 0 for both), while the
    // CLI lane's `<spec>^{commit}` form refuses them at rc 1 (measured, git
    // 2.56.0.windows.2). The commit-kind check in `resolve_baseline` exists to
    // make those two lanes answer the same spec with the same code; a
    // one-lane test could not pin it.

    /// Two commits, three distinct contents: `f.txt` holds `one` at the first
    /// commit (tagged `v1`), `two` at HEAD, `three` in the worktree — a read
    /// aimed at the wrong baseline cannot pass by accident. `clean.txt` is
    /// committed and never touched again, so it has no change-list row: the
    /// exact shape the Revspec guard deliberately exempts.
    fn diff_baseline_fixture(dir: &std::path::Path) {
        write_file(dir, "f.txt", "one\n");
        write_file(dir, "clean.txt", "stay\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "first"]);
        git_in(dir, &["tag", "v1"]);
        write_file(dir, "f.txt", "two\n");
        git_in(dir, &["add", "f.txt"]);
        git_in(dir, &["commit", "-q", "-m", "second"]);
        write_file(dir, "f.txt", "three\n");
    }

    /// (added, removed) line texts from a rendered diff. Every assertion feeds
    /// on fixture content only, never on engine-produced text.
    fn changed_texts(diff: &crate::api::FileDiffDto) -> (Vec<String>, Vec<String>) {
        let mut added = Vec::new();
        let mut removed = Vec::new();
        for hunk in &diff.hunks {
            for line in &hunk.lines {
                match line.status {
                    crate::api::LineStatusDto::Added => added.push(line.text.clone()),
                    crate::api::LineStatusDto::Removed => removed.push(line.text.clone()),
                    crate::api::LineStatusDto::Context => {}
                }
            }
        }
        (added, removed)
    }

    fn assert_diff_baseline_on_session(dir: &std::path::Path, with_gix_primary: bool) {
        use crate::api::DiffBaselineDto;
        let lane = if with_gix_primary { "gix+cli" } else { "cli" };
        diff_baseline_fixture(dir);
        let session = open_session(dir, with_gix_primary);
        let v1 = git_out(dir, &["rev-parse", "v1"]);
        let head = git_out(dir, &["rev-parse", "HEAD"]);

        // Revspec: the pair is the chosen revision vs the worktree file.
        let revspec = DiffBaselineDto::Revspec { spec: "v1".into() };
        let aimed = session
            .diff("f.txt", &revspec, None, None)
            .unwrap_or_else(|error| panic!("revspec v1 on {lane}: {error:?}"));
        let base = aimed
            .base
            .clone()
            .unwrap_or_else(|| panic!("{lane}: the aimable read fills base"));
        assert_eq!(
            base.baseline, revspec,
            "{lane}: the spec echoes back verbatim"
        );
        assert_eq!(
            base.resolved_oid.as_deref(),
            Some(v1.as_str()),
            "{lane}: resolvedOid is the commit v1 names"
        );
        let (added, removed) = changed_texts(&aimed);
        assert_eq!(
            added,
            vec!["three".to_string()],
            "{lane}: right column is the worktree file"
        );
        assert_eq!(
            removed,
            vec!["one".to_string()],
            "{lane}: left column is v1 — `two` is HEAD's content and must not appear"
        );

        // The same path at the default baseline is a different pair: the two
        // reads cannot silently share one computation.
        let head_aimed = session
            .diff("f.txt", &DiffBaselineDto::Head, None, None)
            .unwrap_or_else(|error| panic!("head baseline on {lane}: {error:?}"));
        let base = head_aimed
            .base
            .as_ref()
            .unwrap_or_else(|| panic!("{lane}: the aimable read fills base"));
        assert_eq!(base.baseline, DiffBaselineDto::Head);
        assert_eq!(
            base.resolved_oid.as_deref(),
            Some(head.as_str()),
            "{lane}: a born HEAD names its own commit"
        );
        let (added, removed) = changed_texts(&head_aimed);
        assert_eq!(removed, vec!["two".to_string()]);
        assert_eq!(added, vec!["three".to_string()]);

        // Revspec on a CLEAN path succeeds — the deliberate guard exemption:
        // "what did this unchanged file look like at v1" is the picker's main
        // use case and a clean file has no row to have drifted from.
        let changes = session.merged_changes().expect("merged changes");
        assert!(
            changes.iter().all(|c| c.path.as_str() != "clean.txt"),
            "{lane}: fixture must stay clean for the exemption to mean anything"
        );
        let clean = session
            .diff("clean.txt", &revspec, None, None)
            .unwrap_or_else(|error| panic!("revspec on a clean path on {lane}: {error:?}"));
        assert_eq!(clean.status, crate::api::DiffStatusDto::Text);
        assert_eq!(
            clean.change_count, 0,
            "{lane}: v1 and the worktree hold the same text"
        );
        assert_eq!(
            clean.base.as_ref().and_then(|b| b.resolved_oid.as_deref()),
            Some(v1.as_str())
        );

        // Refusals: one code, the spec as-is in context. `HEAD:f.txt` and
        // `HEAD^{tree}` pin the commit-kind check (the gix lane resolves them
        // to a blob/tree oid — measured rc 0 — and only the second check stops
        // them). `-o` pins that an option-shaped spec is never handed to git as
        // a flag (`rev-parse --verify --quiet '-o^{commit}'` answers rc 1,
        // measured; a parsed flag would answer differently).
        for spec in ["nope", "v9-not-a-tag", "HEAD:f.txt", "HEAD^{tree}", "-o"] {
            let refused = session
                .diff(
                    "f.txt",
                    &DiffBaselineDto::Revspec { spec: spec.into() },
                    None,
                    None,
                )
                .expect_err("{lane}: an unresolvable or non-commit spec must refuse");
            assert_eq!(
                refused.code, "compare.unknown_revision",
                "{lane}: spec {spec}"
            );
            assert_eq!(
                refused.context.as_deref(),
                Some(spec),
                "{lane}: spec {spec}"
            );
        }

        // The structural guard survives gap ⑦: HEAD and Index still refuse a
        // path with no change row, spec verbatim in context.
        for structural in [DiffBaselineDto::Head, DiffBaselineDto::Index] {
            let refused = session
                .diff("clean.txt", &structural, None, None)
                .expect_err("{lane}: a structural baseline must keep the change-list guard");
            assert_eq!(refused.code, "diff.not_changed");
            assert_eq!(refused.context.as_deref(), Some("clean.txt"));
        }
    }

    #[test]
    fn diff_baseline_reads_and_refusals_on_the_cli_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_diff_baseline_on_session(dir.path(), false);
    }

    #[test]
    fn diff_baseline_reads_and_refusals_on_the_gix_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_diff_baseline_on_session(dir.path(), true);
    }

    /// Staged-then-further-edited (`MM`) file: the Index baseline must show
    /// only the worktree-vs-index delta. The HEAD-vs-worktree delta is bigger
    /// (`beta`→`BETA` on top), so an implementation that ignored the baseline
    /// cannot produce these exact line sets.
    fn assert_index_baseline_on_session(dir: &std::path::Path, with_gix_primary: bool) {
        use crate::api::DiffBaselineDto;
        let lane = if with_gix_primary { "gix+cli" } else { "cli" };
        write_file(dir, "a.txt", "alpha\nbeta\ngamma\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        write_file(dir, "a.txt", "alpha\nBETA\ngamma\n");
        git_in(dir, &["add", "a.txt"]);
        write_file(dir, "a.txt", "alpha\nBETA\ngamma\ndelta\n");
        let session = open_session(dir, with_gix_primary);

        let pair = session
            .diff("a.txt", &DiffBaselineDto::Index, None, None)
            .unwrap_or_else(|error| panic!("index baseline on {lane}: {error:?}"));
        let base = pair
            .base
            .clone()
            .unwrap_or_else(|| panic!("{lane}: the aimable read fills base"));
        assert_eq!(base.baseline, DiffBaselineDto::Index);
        assert_eq!(
            base.resolved_oid, None,
            "{lane}: the index holds no commit id"
        );
        assert!(
            serde_json::to_value(&base)
                .expect("serialize")
                .get("resolvedOid")
                .is_none(),
            "{lane}: absent on the wire, not null"
        );
        let (added, removed) = changed_texts(&pair);
        assert_eq!(
            added,
            vec!["delta".to_string()],
            "{lane}: only the unstaged edit is index-vs-worktree"
        );
        assert!(
            removed.is_empty(),
            "{lane}: the staged `beta`→`BETA` swap belongs to the HEAD pair, not this one"
        );

        // Proof the two baselines are genuinely different pairs, same fixture.
        let head_pair = session
            .diff("a.txt", &DiffBaselineDto::Head, None, None)
            .unwrap_or_else(|error| panic!("head baseline on {lane}: {error:?}"));
        let (added, removed) = changed_texts(&head_pair);
        assert_eq!(removed, vec!["beta".to_string()]);
        assert_eq!(added, vec!["BETA".to_string(), "delta".to_string()]);

        // The pre-gap-⑦ reads stay honest about their fixed baseline: only the
        // aimable read fills `base`, the others must leave it absent.
        assert!(
            session
                .staged_diff("a.txt", None, None)
                .expect("staged read")
                .base
                .is_none(),
            "{lane}: staged_diff has a fixed baseline and must not claim one"
        );
    }

    #[test]
    fn diff_baseline_index_pair_on_the_cli_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_index_baseline_on_session(dir.path(), false);
    }

    #[test]
    fn diff_baseline_index_pair_on_the_gix_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_index_baseline_on_session(dir.path(), true);
    }

    /// The cache must be invisible to the answer: the same request served twice from
    /// one compute, with provenance attached *outside* the cached value.
    ///
    /// Three claims that a "just cache the DTO" implementation gets wrong, each
    /// asserted here rather than trusted:
    /// - a hit returns bytes equal to the miss (nothing about the render is
    ///   order-dependent or mutated by the store),
    /// - `base` survives (the header would otherwise go blank on every second
    ///   open of the same file, which is exactly the 「以指针展示」-without-saying-so
    ///   failure class),
    /// - `worktree_token` describes the *live* worktree, not the worktree at the time
    ///   the entry was stored — provenance is attached after `read` returns, so a
    ///   file edited between two reads cannot get a stale revert token.
    #[test]
    fn attached_diff_cache_serves_the_second_read_and_keeps_provenance() {
        use crate::api::DiffBaselineDto;
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        let mut session = open_session(dir.path(), false);
        let cache = std::sync::Arc::new(crate::app::side::DiffCache::new());
        let owner = session.id().as_str().to_string();
        session.attach_diff_cache(std::sync::Arc::clone(&cache));

        let first = session
            .diff("a.txt", &DiffBaselineDto::Head, None, None)
            .expect("first read");
        assert_eq!(cache.status().entries, 1, "the miss stored one entry");
        assert_eq!(cache.status().misses, 1);
        let second = session
            .diff("a.txt", &DiffBaselineDto::Head, None, None)
            .expect("second read");
        assert_eq!(first, second, "a hit answers the same DTO");
        assert_eq!(cache.status().hits, 1, "and the second read is one");
        assert!(second.base.is_some(), "the header still names a baseline");
        assert!(
            second.worktree_token.is_some(),
            "the revert token rides on a served answer too"
        );

        // Editing the file changes the key, not merely the answer: the new read must
        // be a miss, and the old entry must still be there (it belongs to the content
        // it describes, which a later stash or commit revision can legitimately ask
        // for again).
        write_file(dir.path(), "a.txt", "one\nTWO\nthree\nfour\n");
        let third = session
            .diff("a.txt", &DiffBaselineDto::Head, None, None)
            .expect("third read");
        assert_ne!(second.hunks, third.hunks, "the edit is in the answer");
        assert_eq!(cache.status().misses, 2, "and cost a compute");
        assert_eq!(cache.status().entries, 2);

        // Parking the tab returns this repository's room, and nothing else's.
        session.suspend().expect("suspend");
        assert_eq!(cache.release(&owner), 0, "suspend already released them");
        assert_eq!(cache.status().entries, 0);
    }

    #[test]
    fn diff_baseline_head_on_an_unborn_head_reports_no_oid() {
        // First launch on a fresh `git init`: HEAD names an unborn branch, so
        // there is no baseline commit to report — an answered `None`, not the
        // `repo.unborn` refusal the image transport gives, because the pair
        // read itself is valid ("no left side").
        use crate::api::DiffBaselineDto;
        for with_gix_primary in [false, true] {
            let lane = if with_gix_primary { "gix+cli" } else { "cli" };
            let dir = tempfile::tempdir().expect("tempdir");
            init_repo(dir.path());
            write_file(dir.path(), "new.txt", "first words\n");
            git_in(dir.path(), &["add", "new.txt"]);
            let session = open_session(dir.path(), with_gix_primary);
            let diff = session
                .diff("new.txt", &DiffBaselineDto::Head, None, None)
                .unwrap_or_else(|error| panic!("unborn HEAD baseline on {lane}: {error:?}"));
            let base = diff
                .base
                .as_ref()
                .unwrap_or_else(|| panic!("{lane}: the aimable read fills base"));
            assert_eq!(base.baseline, DiffBaselineDto::Head);
            assert_eq!(
                base.resolved_oid, None,
                "{lane}: unborn HEAD is a state, not a failure"
            );
            assert_eq!(diff.status, crate::api::DiffStatusDto::Text);
            assert_eq!(
                changed_texts(&diff).0,
                vec!["first words".to_string()],
                "{lane}: no left side means every line is an addition"
            );
        }
    }

    #[test]
    fn diff_baseline_wire_shape_and_missing_base_defaults_to_head() {
        use crate::api::DiffBaselineDto;
        // Tagged enum wire form, exactly as the UI mirrors it in bindings.
        assert_eq!(
            serde_json::to_value(DiffBaselineDto::Revspec { spec: "v1".into() })
                .expect("serialize"),
            serde_json::json!({ "type": "revspec", "spec": "v1" })
        );
        assert_eq!(
            serde_json::to_value(DiffBaselineDto::Head).expect("serialize"),
            serde_json::json!({ "type": "head" })
        );
        assert_eq!(
            serde_json::to_value(DiffBaselineDto::Index).expect("serialize"),
            serde_json::json!({ "type": "index" })
        );
        assert_eq!(
            DiffBaselineDto::default(),
            DiffBaselineDto::Head,
            "a caller without a picker keeps the pre-gap-⑦ behaviour"
        );

        // The answer half is camelCase; an absent oid leaves the key off.
        let answer = serde_json::to_value(DiffBaseDto {
            baseline: DiffBaselineDto::Revspec { spec: "v1".into() },
            resolved_oid: Some("0".repeat(40)),
        })
        .expect("serialize");
        assert_eq!(
            answer,
            serde_json::json!({
                "baseline": { "type": "revspec", "spec": "v1" },
                "resolvedOid": "0".repeat(40),
            })
        );
        assert!(serde_json::to_value(DiffBaseDto {
            baseline: DiffBaselineDto::Index,
            resolved_oid: None,
        })
        .expect("serialize")
        .get("resolvedOid")
        .is_none());

        // Backward wire compatibility: an old caller's payload carries no
        // `base` key at all and must still parse — into HEAD, the baseline the
        // read used before the picker existed.
        let command = serde_json::from_value::<crate::api::RepoCommand>(serde_json::json!({
            "type": "diff",
            "repoId": "r-1",
            "path": "f.txt",
        }))
        .expect("an old caller's diff payload must parse");
        match command {
            crate::api::RepoCommand::Diff {
                repo_id,
                path,
                base,
                strategy,
                context,
            } => {
                assert_eq!(repo_id, "r-1");
                assert_eq!(path, "f.txt");
                assert_eq!(base, DiffBaselineDto::Head);
                assert_eq!(strategy, None);
                assert_eq!(context, None);
            }
            other => panic!("expected a diff command, got {other:?}"),
        }
    }

    // ---- Compare with Local (DESIGN.md 2.14.2) --------------------------------
    //
    // The fixture shapes below are the ones where the two reads disagree, because
    // that disagreement is the whole design decision: the diff read computes the
    // content difference and the status read owns "untracked" and "conflict".
    // Where they agree there is nothing to pin down, so each case also asserts the
    // raw diff-lane answer — without it the test would still pass if the precedence
    // rule were deleted, since a future git could answer `?` on its own.

    /// A checkout holding one of every interesting state next to one commit:
    /// an unstaged deletion, an edit, a rename, a brand-new file, and a file
    /// unstaged with `git rm --cached` (whose bytes are still on disk).
    fn assert_compare_local_merge_on_session(dir: &std::path::Path, with_gix_primary: bool) {
        use crate::ports::GitRead;
        let lane = if with_gix_primary { "gix+cli" } else { "cli" };
        write_file(dir, "keep.txt", "one\n");
        write_file(dir, "old-name.txt", "x\ny\nz\n");
        write_file(dir, "plain.txt", "plain\n");
        write_file(dir, "gone.txt", "del\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base commit subject"]);
        git_in(dir, &["mv", "old-name.txt", "renamed.txt"]);
        write_file(dir, "keep.txt", "one\nedited\n");
        std::fs::remove_file(dir.join("gone.txt")).expect("delete worktree file");
        write_file(dir, "new.txt", "brand\n");
        // Unstaging a tracked file while its bytes stay on disk: status answers
        // both `D  plain.txt` and `?? plain.txt`, the diff answers `D`.
        git_in(dir, &["rm", "-q", "--cached", "plain.txt"]);

        let cli = crate::adapters::cli::CliGit::new(dir);
        let commit = cli
            .rev_parse("HEAD")
            .expect("resolve HEAD")
            .expect("HEAD exists after a commit");
        let raw: Vec<(String, crate::domain::change::ChangeKind)> = cli
            .changed_files_vs_worktree(commit)
            .expect("diff read")
            .into_iter()
            .map(|file| (file.path.as_str().to_string(), file.kind))
            .collect();
        assert_eq!(
            raw,
            vec![
                (
                    "gone.txt".to_string(),
                    crate::domain::change::ChangeKind::Deleted
                ),
                (
                    "keep.txt".to_string(),
                    crate::domain::change::ChangeKind::Modified
                ),
                (
                    "plain.txt".to_string(),
                    crate::domain::change::ChangeKind::Deleted
                ),
                (
                    "renamed.txt".to_string(),
                    crate::domain::change::ChangeKind::Renamed
                ),
            ],
            "{lane}: the diff lane is the ground truth being overridden (measured git 2.56)"
        );

        let session = open_session(dir, with_gix_primary);
        // The menu offers this row on the commit itself, so the spec is that
        // commit's own id — one commit is the whole history here, which is also
        // why no `HEAD^` exists to ask for.
        let dto = session
            .compare_local(&commit.to_hex())
            .unwrap_or_else(|error| panic!("compare_local on {lane}: {error:?}"));

        assert_eq!(
            dto.commit,
            commit.to_hex(),
            "{lane}: the resolved side, not the typed spec"
        );
        assert_eq!(
            dto.commit_subject, "base commit subject",
            "{lane}: header names the commit"
        );
        assert_eq!(
            dto.branch.as_deref(),
            Some("main"),
            "{lane}: attached HEAD names its branch"
        );
        assert!(!dto.detached, "{lane}");
        assert!(!dto.unborn_head, "{lane}");

        let rows: Vec<(&str, crate::api::ChangeKindDto)> = dto
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.kind))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("gone.txt", crate::api::ChangeKindDto::Deleted),
                ("keep.txt", crate::api::ChangeKindDto::Modified),
                // Overridden: the bytes are on disk, so 「已删除」 would contradict the
                // file the user can see and open a diff with two identical sides.
                ("new.txt", crate::api::ChangeKindDto::Untracked),
                ("plain.txt", crate::api::ChangeKindDto::Untracked),
                ("renamed.txt", crate::api::ChangeKindDto::Renamed),
            ],
            "{lane}: sorted by path, rename destination kept, untracked winning over the diff lane"
        );
    }

    #[test]
    fn compare_local_merges_status_over_the_diff_lane_on_the_cli_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_compare_local_merge_on_session(dir.path(), false);
    }

    #[test]
    fn compare_local_merges_status_over_the_diff_lane_on_the_gix_lane() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        assert_compare_local_merge_on_session(dir.path(), true);
    }

    #[test]
    fn compare_local_names_the_local_side_for_attached_and_detached_head() {
        // The dialog header is 「<commit> ↔ 本地分支 main」 or 「↔ 分离的 HEAD」, so the
        // two booleans plus `branch` are the whole label decision — and they must
        // not be inferred from each other by the UI.
        for with_gix_primary in [false, true] {
            let lane = if with_gix_primary { "gix+cli" } else { "cli" };
            let dir = tempfile::tempdir().expect("tempdir");
            init_repo(dir.path());
            write_file(dir.path(), "a.txt", "one\n");
            git_in(dir.path(), &["add", "-A"]);
            git_in(dir.path(), &["commit", "-q", "-m", "first"]);
            write_file(dir.path(), "a.txt", "one\ntwo\n");
            let session = open_session(dir.path(), with_gix_primary);

            let attached = session
                .compare_local("HEAD")
                .unwrap_or_else(|error| panic!("attached head on {lane}: {error:?}"));
            assert_eq!(attached.branch.as_deref(), Some("main"), "{lane}");
            assert!(!attached.detached, "{lane}");
            assert!(!attached.unborn_head, "{lane}");
            assert_eq!(
                attached.files.len(),
                1,
                "{lane}: the unstaged edit is the only difference"
            );

            let head = attached.commit.clone();
            git_in(dir.path(), &["checkout", "-q", "--detach", &head]);
            let detached = session
                .compare_local("HEAD")
                .unwrap_or_else(|error| panic!("detached head on {lane}: {error:?}"));
            assert!(
                detached.detached,
                "{lane}: `symbolic-ref` fails, `rev-parse` resolves"
            );
            assert_eq!(detached.branch, None, "{lane}: no branch to name");
            assert!(
                !detached.unborn_head,
                "{lane}: detached and unborn are different states"
            );
        }
    }

    #[test]
    fn compare_local_reports_an_unborn_head_as_a_state_not_a_failure() {
        // `git checkout --orphan` is the reachable unborn state with commits in the
        // repository (2.10.6 孤立分支). HEAD names `fresh` but resolves to nothing,
        // so `head()` is `None` — and the comparison against an existing commit is
        // still meaningful, which is the reason `unborn_head` is a flag on the DTO
        // rather than a refusal.
        for with_gix_primary in [false, true] {
            let lane = if with_gix_primary { "gix+cli" } else { "cli" };
            let dir = tempfile::tempdir().expect("tempdir");
            init_repo(dir.path());
            write_file(dir.path(), "f.txt", "one\n");
            write_file(dir.path(), "g.txt", "two\n");
            git_in(dir.path(), &["add", "-A"]);
            git_in(dir.path(), &["commit", "-q", "-m", "base commit subject"]);
            let sha = {
                use crate::ports::GitRead;
                crate::adapters::cli::CliGit::new(dir.path())
                    .rev_parse("HEAD")
                    .expect("resolve")
                    .expect("main has a commit")
                    .to_hex()
            };
            git_in(dir.path(), &["checkout", "-q", "--orphan", "fresh"]);
            git_in(dir.path(), &["rm", "-q", "--cached", "-r", "."]);
            std::fs::remove_file(dir.path().join("f.txt")).expect("delete one file");

            let session = open_session(dir.path(), with_gix_primary);
            let dto = session.compare_local(&sha).unwrap_or_else(|error| {
                panic!("compare_local with an unborn HEAD on {lane}: {error:?}")
            });
            assert!(
                dto.unborn_head,
                "{lane}: HEAD names a branch with no commits"
            );
            assert!(
                !dto.detached,
                "{lane}: an unborn HEAD is not a detached one"
            );
            assert_eq!(dto.branch, None, "{lane}: nothing to show in the header");
            assert_eq!(
                dto.files
                    .iter()
                    .map(|file| (file.path.as_str(), file.kind))
                    .collect::<Vec<_>>(),
                vec![
                    ("f.txt", crate::api::ChangeKindDto::Deleted),
                    ("g.txt", crate::api::ChangeKindDto::Untracked),
                ],
                "{lane}: an empty index deletes every path, then status corrects the one still on disk"
            );
        }
    }

    #[test]
    fn compare_local_marks_an_unresolved_merge_as_conflict() {
        // `--name-status` has no letter for an unmerged path: measured on git 2.56 a
        // mid-merge `UU a.txt` answers a plain `M`. The change list badges it `!`,
        // so without the override the two surfaces would disagree about the one fact
        // that changes what the user does next.
        use crate::domain::change::ChangeKind;
        use crate::ports::GitRead;
        for with_gix_primary in [false, true] {
            let lane = if with_gix_primary { "gix+cli" } else { "cli" };
            let dir = tempfile::tempdir().expect("tempdir");
            init_repo(dir.path());
            write_file(dir.path(), "a.txt", "base\n");
            git_in(dir.path(), &["add", "-A"]);
            git_in(dir.path(), &["commit", "-q", "-m", "base"]);
            git_in(dir.path(), &["checkout", "-q", "-b", "other"]);
            write_file(dir.path(), "a.txt", "other\n");
            git_in(dir.path(), &["add", "-A"]);
            git_in(dir.path(), &["commit", "-q", "-m", "other side"]);
            git_in(dir.path(), &["checkout", "-q", "main"]);
            write_file(dir.path(), "a.txt", "main\n");
            git_in(dir.path(), &["add", "-A"]);
            git_in(dir.path(), &["commit", "-q", "-m", "main side"]);
            let merge = std::process::Command::new("git")
                .current_dir(dir.path())
                .args(["merge", "other"])
                .output()
                .expect("spawn merge");
            assert!(!merge.status.success(), "{lane}: the merge must conflict");

            let cli = crate::adapters::cli::CliGit::new(dir.path());
            let base = cli
                .rev_parse("HEAD~1")
                .expect("resolve")
                .expect("main has a parent");
            let raw = cli.changed_files_vs_worktree(base).expect("diff read");
            assert_eq!(
                raw.iter()
                    .map(|file| (file.path.as_str(), file.kind))
                    .collect::<Vec<_>>(),
                vec![("a.txt", ChangeKind::Modified)],
                "{lane}: this is the answer being overridden"
            );

            let session = open_session(dir.path(), with_gix_primary);
            let dto = session
                .compare_local("HEAD~1")
                .unwrap_or_else(|error| panic!("compare_local mid-merge on {lane}: {error:?}"));
            assert_eq!(
                dto.files
                    .iter()
                    .map(|file| (file.path.as_str(), file.kind))
                    .collect::<Vec<_>>(),
                vec![("a.txt", crate::api::ChangeKindDto::Conflict)],
                "{lane}: the unresolved-merge fact wins over a bare modification"
            );
        }
    }

    #[test]
    fn compare_local_refuses_an_unresolvable_revision() {
        // Resolve-before-diff is what produces this code: diffing first would surface
        // git's raw 128 `bad object` instead (measured), and the revspec arrives from
        // a right-click, which a rebase or a GC can invalidate between render and
        // dispatch.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "one\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "only"]);
        let session = open_session(dir.path(), false);
        let error = session
            .compare_local("no-such-rev-anywhere")
            .expect_err("an unresolvable revspec must refuse");
        assert_eq!(error.code, "compare.unknown_revision");
        assert_eq!(error.context.as_deref(), Some("no-such-rev-anywhere"));
    }

    #[test]
    fn compare_local_command_and_dto_wire_shape() {
        use crate::api::CompareLocalDto;

        let command = serde_json::from_value::<crate::api::RepoCommand>(serde_json::json!({
            "type": "compareLocal",
            "repoId": "r-1",
            "rev": "3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a",
        }))
        .expect("the compareLocal command must parse from the UI's camelCase payload");
        match command {
            crate::api::RepoCommand::CompareLocal { repo_id, rev } => {
                assert_eq!(repo_id, "r-1");
                assert_eq!(rev, "3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a");
            }
            other => panic!("expected a compareLocal command, got {other:?}"),
        }

        let value = serde_json::to_value(CompareLocalDto {
            commit: "3f2a".to_string(),
            commit_subject: "base commit subject".to_string(),
            detached: false,
            branch: Some("main".to_string()),
            unborn_head: false,
            files: vec![crate::api::ComparedFileDto {
                path: "a.txt".to_string(),
                kind: crate::api::ChangeKindDto::Modified,
            }],
        })
        .expect("serialize");
        assert_eq!(value["commitSubject"], "base commit subject");
        assert_eq!(value["unbornHead"], false);
        assert_eq!(value["files"][0]["kind"], "modified");

        // `branch` is absent rather than `null` when there is no branch to name, so
        // the UI's `branch?: string | null` contract is the one actually on the wire.
        let detached = serde_json::to_value(CompareLocalDto {
            commit: "3f2a".to_string(),
            commit_subject: String::new(),
            detached: true,
            branch: None,
            unborn_head: false,
            files: Vec::new(),
        })
        .expect("serialize");
        assert!(
            detached.get("branch").is_none(),
            "detached HEAD omits the key: {detached}"
        );
        assert!(detached["files"].is_array());
    }

    /// `git merge other` with the same branch geometry the conflict fixtures
    /// use: the caller writes the two sides beforehand, and the merge MUST
    /// fail — a merge that auto-resolves would silently turn the scan tests
    /// below into tests of an empty report.
    fn merge_must_conflict(dir: &std::path::Path) {
        let merge = std::process::Command::new("git")
            .current_dir(dir)
            .args(["merge", "other"])
            .output()
            .expect("spawn merge");
        assert!(!merge.status.success(), "the merge must conflict");
    }

    #[test]
    fn conflict_scan_batch_answers_a_clean_repo_with_an_empty_honest_report() {
        // 无冲突仓库: the scan is a query, not a probe that may fail. The
        // sealed marker rides even on the empty answer — "nothing listed" and
        // "nothing applied" are both true sentences the DTO must be able to
        // say together. Both read lanes, because the conflicted set comes from
        // the status merge and a lane that hides a `UU` row would change this
        // answer (the compare_local conflict-override tests own that fact).
        for with_gix_primary in [false, true] {
            let lane = if with_gix_primary { "gix+cli" } else { "cli" };
            let dir = tempfile::tempdir().expect("tempdir");
            init_repo(dir.path());
            write_file(dir.path(), "a.txt", "one\n");
            git_in(dir.path(), &["add", "-A"]);
            git_in(dir.path(), &["commit", "-q", "-m", "only"]);
            let mut session = open_session(dir.path(), with_gix_primary);
            let dto = session
                .conflict_scan_batch(None)
                .unwrap_or_else(|error| panic!("clean-repo scan on {lane}: {error:?}"));
            assert_eq!(
                dto.not_applied,
                super::conflictscan::ConflictNotAppliedDto::Sealed,
                "{lane}: the seal rides even on an empty answer"
            );
            assert!(dto.files.is_empty(), "{lane}: clean repo lists nothing");
            assert_eq!(dto.totals.files_scanned, 0);
            assert_eq!(dto.conflicted_files_total, 0);
            assert!(!dto.files_truncated);
        }
    }

    #[test]
    fn conflict_scan_batch_lists_candidates_without_applying_anything() {
        // The SimpleBothSides geometry the batch entry exists for, produced by
        // real git (measured in .tmp/w-conflictprobe: `merge.conflictstyle
        // zdiff3`, both sides ADD a line under shared context → an empty
        // ancestor section whose every line trivially survives). The scan must
        // list it with the preview the click would write, and must leave the
        // repository exactly as it found it: the seal is a fact, not a field.
        for with_gix_primary in [false, true] {
            let lane = if with_gix_primary { "gix+cli" } else { "cli" };
            let dir = tempfile::tempdir().expect("tempdir");
            init_repo(dir.path());
            git_in(dir.path(), &["config", "merge.conflictstyle", "zdiff3"]);
            write_file(dir.path(), "a.txt", "head\nshared\ntail\n");
            git_in(dir.path(), &["add", "-A"]);
            git_in(dir.path(), &["commit", "-q", "-m", "base"]);
            git_in(dir.path(), &["checkout", "-q", "-b", "other"]);
            write_file(dir.path(), "a.txt", "head\nshared\ntheirs-extra\ntail\n");
            git_in(dir.path(), &["commit", "-qam", "theirs"]);
            git_in(dir.path(), &["checkout", "-q", "main"]);
            write_file(dir.path(), "a.txt", "head\nshared\nours-extra\ntail\n");
            git_in(dir.path(), &["commit", "-qam", "ours"]);
            merge_must_conflict(dir.path());

            let mut session = open_session(dir.path(), with_gix_primary);
            let dto = session
                .conflict_scan_batch(None)
                .unwrap_or_else(|error| panic!("zdiff3 scan on {lane}: {error:?}"));
            let value = serde_json::to_value(&dto).expect("serialize");
            assert_eq!(value["notApplied"], "sealed");
            assert_eq!(value["conflictedFilesTotal"], 1);
            assert_eq!(value["files"][0]["type"], "scanned");
            assert_eq!(
                value["files"][0]["style"], "with_base",
                "{lane}: zdiff3 proves a base section"
            );
            let candidates = value["files"][0]["candidates"]
                .as_array()
                .expect("candidates");
            assert_eq!(
                candidates.len(),
                1,
                "{lane}: the zdiff3 block is one candidate"
            );
            assert_eq!(candidates[0]["class"]["type"], "simple_both_sides");
            assert_eq!(candidates[0]["resolution"], "both");
            // The preview IS the click: Both keeps every line of both sides,
            // in block order, and says so with its own before → after numbers.
            assert_eq!(
                candidates[0]["preview"]["resolved"],
                serde_json::json!(["ours-extra", "theirs-extra"])
            );
            assert_eq!(
                candidates[0]["preview"]["beforeLines"], 6,
                "marker lines counted, like the editor"
            );
            assert_eq!(candidates[0]["preview"]["afterLines"], 2);
            assert_eq!(candidates[0]["preview"]["previewTruncated"], false);
            assert_eq!(value["totals"]["candidateBlocks"], 1);
            assert_eq!(value["totals"]["filesWithCandidates"], 1);

            // 明确不自动应用, proven as behaviour: the file still carries its
            // markers and the status still calls it a conflict.
            use crate::domain::change::ChangeKind;
            let still: Vec<String> = session
                .merged_changes()
                .expect("status after scan")
                .iter()
                .filter(|change| change.kind == ChangeKind::Conflict)
                .map(|change| change.path.as_str().to_string())
                .collect();
            assert_eq!(
                still,
                vec!["a.txt".to_string()],
                "{lane}: scanning applied nothing"
            );
            let text = std::fs::read_to_string(dir.path().join("a.txt")).expect("read back");
            assert!(
                text.contains("<<<<<<<"),
                "the worktree bytes still carry the markers"
            );
        }
    }

    #[test]
    fn conflict_scan_batch_reports_unreadable_files_instead_of_omitting_them() {
        // One text conflict (default merge style → 2-way block → every block
        // `IndeterminateWithoutBase`: 0 candidates but a skipped row with a
        // reason — the 全歧义 case) and one binary conflict the read lane
        // hands back as OURS bytes with a NUL in them (measured in
        // .tmp/w-conflictprobe). Both must appear: dropping the binary is the
        // 「空列表把读不到说成没有」 failure this lane exists to prevent.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "one\ntwo\nthree\n");
        write_bytes(dir.path(), "b.bin", b"text base\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        git_in(dir.path(), &["checkout", "-q", "-b", "other"]);
        write_file(dir.path(), "a.txt", "other\ntwo\nthree\n");
        write_bytes(dir.path(), "b.bin", b"OTHER\x00\xff\n");
        git_in(dir.path(), &["commit", "-qam", "other side"]);
        git_in(dir.path(), &["checkout", "-q", "main"]);
        write_file(dir.path(), "a.txt", "main\ntwo\nthree\n");
        write_bytes(dir.path(), "b.bin", b"MAIN\x00\xfe\n");
        git_in(dir.path(), &["commit", "-qam", "main side"]);
        merge_must_conflict(dir.path());

        let mut session = open_session(dir.path(), false);
        let dto = session.conflict_scan_batch(None).expect("mid-merge scan");
        let value = serde_json::to_value(&dto).expect("serialize");
        assert_eq!(value["conflictedFilesTotal"], 2);
        assert_eq!(value["filesTruncated"], false);
        assert_eq!(
            value["totals"]["filesUnreadable"], 1,
            "the binary is counted, not dropped"
        );
        assert_eq!(value["totals"]["filesScanned"], 1);
        assert_eq!(
            value["totals"]["candidateBlocks"], 0,
            "a two-way block decides nothing"
        );
        assert_eq!(value["totals"]["skippedBlocks"], 1, "and says why in a row");
        // One merged list, path order, refusal rows and scanned rows alike.
        assert_eq!(value["files"][0]["path"], "a.txt");
        assert_eq!(
            value["files"][0]["skipped"][0]["reason"]["type"],
            "without_base"
        );
        assert_eq!(value["files"][0]["skipped"][0]["audience"], "human");
        assert_eq!(value["files"][1]["type"], "unreadable");
        assert_eq!(value["files"][1]["path"], "b.bin");
        assert_eq!(value["files"][1]["reason"]["type"], "not_text");
    }

    /// A delete/modify merge, the geometry whose two states (`UD` here, `DU` on the
    /// mirrored arm) the mark lane is refused for. Built with real git rather than a
    /// hand-made index because the point of the test is that a user-clickable state
    /// reaches the guard: edit on one side, delete on the other, then merge.
    fn delete_modify_conflict(dir: &std::path::Path) {
        init_repo(dir);
        write_file(dir, "keep.txt", "one\ntwo\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        git_in(dir, &["checkout", "-q", "-b", "other"]);
        git_in(dir, &["rm", "-q", "keep.txt"]);
        git_in(dir, &["commit", "-q", "-m", "deleted it"]);
        git_in(dir, &["checkout", "-q", "main"]);
        write_file(dir, "keep.txt", "one\ntwo\nthree\n");
        git_in(dir, &["commit", "-qam", "edited it"]);
        merge_must_conflict(dir);
    }

    /// The engine half of the DU/UD mark-resolved gate. The panel already disables
    /// the entry; this refuses the dispatch, so a second source cannot take the
    /// keep-side decision the `add -A` lane would otherwise make silently.
    #[test]
    fn mark_resolved_refuses_a_delete_modify_row_and_names_the_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        delete_modify_conflict(dir.path());
        let mut session = open_session(dir.path(), false);
        // The row really is the state the guard is about, read from the same rows
        // the guard reads — otherwise this test would pass on an empty selection.
        let rows = session.merged_changes().expect("merged changes");
        let state = rows
            .iter()
            .find(|change| change.path.as_str() == "keep.txt")
            .and_then(|change| change.conflict)
            .expect("keep.txt is unmerged");
        assert_eq!(state, crate::domain::change::ConflictState::DeletedByThem);

        let error = session
            .mark_resolved(&["keep.txt".to_string()])
            .expect_err("the mark lane must refuse");
        assert_eq!(error.code, "conflict.mark_resolved_side_kept");
        assert_eq!(error.message_key, "conflict.mark_resolved_side_kept");
        // The context names the path *and* git's own two-letter code, the shape
        // `removal_allowed` already uses, so the log line identifies the row.
        assert_eq!(error.context.as_deref(), Some("keep.txt (UD)"));
        // The refusal fired before any spawn, so the merge is exactly as the user
        // left it: the stages are still there. That is the whole "nothing was
        // touched" claim — `mark_resolved` would have cleared them, so their
        // presence proves the guard stopped the lane rather than the lane having
        // quietly succeeded. (`diff --cached` is deliberately not asserted: an
        // unmerged path always shows there, so it says nothing about this call.)
        assert!(!git_out(dir.path(), &["ls-files", "-u"]).is_empty());
    }

    /// The exemption is load-bearing as much as the refusal: for AA/UU the worktree
    /// text *is* the user's answer, and blocking that would strand the common
    /// conflict on a guard written for two rare states.
    #[test]
    fn mark_resolved_still_resolves_a_both_modified_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "one\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        git_in(dir.path(), &["checkout", "-q", "-b", "other"]);
        write_file(dir.path(), "a.txt", "other\n");
        git_in(dir.path(), &["commit", "-qam", "other side"]);
        git_in(dir.path(), &["checkout", "-q", "main"]);
        write_file(dir.path(), "a.txt", "main\n");
        git_in(dir.path(), &["commit", "-qam", "main side"]);
        merge_must_conflict(dir.path());

        let mut session = open_session(dir.path(), false);
        // The user's answer lives in the worktree text: the editor lane writes it
        // there and mark-resolved only stages it, so a resolved row is a row whose
        // stages are gone *and* whose markers stayed gone. Writing "main\n" is what
        // the panel's 采用当前更改 does before dispatching; asserting the marker text
        // afterwards would claim `mark_resolved` rewrites files, which it does not.
        write_file(dir.path(), "a.txt", "main\n");
        session
            .mark_resolved(&["a.txt".to_string()])
            .expect("a content conflict is markable");
        assert_eq!(git_out(dir.path(), &["ls-files", "-u"]), "");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).expect("read"),
            "main\n"
        );
        // Staged as resolved, not merely left in the worktree: the stage-0 entry holds
        // the user's text. (`diff --cached` would say nothing here — the chosen text
        // is HEAD's, so a correctly staged index is legitimately indistinguishable
        // from HEAD on that path.)
        assert_eq!(git_out(dir.path(), &["show", ":a.txt"]), "main");
    }

    /// The resolution editor's write lane refuses a path that has no unmerged row,
    /// **and leaves no trace doing it**. The second half is the point of the test:
    /// the old order ran `create_dir_all` before anything could refuse, so a stale
    /// editor or a hand-built command could litter the repository with empty
    /// directories on the way to overwriting a file the user never meant to touch.
    #[test]
    fn save_resolution_refuses_a_path_that_is_not_in_conflict_and_writes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "tracked.txt", "keep me\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);

        let mut session = open_session(dir.path(), false);
        // A path that never was a conflict, in a directory that does not exist yet.
        let error = session
            .save_resolution("new/dir/victim.txt", "invented\n")
            .expect_err("no unmerged row means no write");
        assert_eq!(error.code, "conflict.save_resolution_not_unmerged");
        assert_eq!(error.message_key, "conflict.save_resolution_not_unmerged");
        assert_eq!(error.context.as_deref(), Some("new/dir/victim.txt"));
        assert!(
            !dir.path().join("new").exists(),
            "the refusal must precede create_dir_all"
        );
        // And the lane that *is* tracked cannot be quietly rewritten either: the
        // worktree bytes and the index are what the commit left them.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("tracked.txt")).expect("read"),
            "keep me\n"
        );
        assert_eq!(git_out(dir.path(), &["status", "--porcelain"]), "");
    }

    /// The happy path is the load-bearing half: this is the only verb that answers a
    /// content conflict, so a guard that refuses too widely would strand the most
    /// common conflict state in the app. Also the only end-to-end cover this write
    /// lane ever had.
    #[test]
    fn save_resolution_writes_and_stages_a_conflicted_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "one\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        git_in(dir.path(), &["checkout", "-q", "-b", "other"]);
        write_file(dir.path(), "a.txt", "other\n");
        git_in(dir.path(), &["commit", "-qam", "other side"]);
        git_in(dir.path(), &["checkout", "-q", "main"]);
        write_file(dir.path(), "a.txt", "main\n");
        git_in(dir.path(), &["commit", "-qam", "main side"]);
        merge_must_conflict(dir.path());

        let mut session = open_session(dir.path(), false);
        session
            .save_resolution("a.txt", "merged by hand\n")
            .expect("a conflicted row accepts the user's text");
        // Written, not merely staged: the worktree holds the user's merged text and
        // git's own conflict markers are gone (the editor refuses to save while any
        // remain, so this is the state the guard is guarding).
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).expect("read"),
            "merged by hand\n"
        );
        assert_eq!(git_out(dir.path(), &["ls-files", "-u"]), "");
        assert_eq!(
            git_out(dir.path(), &["show", ":a.txt"]),
            "merged by hand",
            "the stage-0 entry is the user's text, which is what the next commit records"
        );
    }

    /// A rebase parked on a conflict, in the shape `.tmp/r85-skipfacts.log`
    /// measured: `main` rebased onto `feat` with both sides rewriting the same line
    /// of every file in `files`, plus two tracked files (`other.txt`, `third.txt`)
    /// that neither side touches — the guard's whole question is what happens to
    /// those two. Built with real git rather than hand-made markers because the
    /// guard reads the same status rows the panel does, so only a real pause proves
    /// which rows it sees.
    fn rebase_pause(dir: &std::path::Path, files: &[&str]) {
        init_repo(dir);
        for file in files {
            write_file(dir, file, "base\n");
        }
        write_file(dir, "other.txt", "other\n");
        write_file(dir, "third.txt", "third\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        git_in(dir, &["checkout", "-q", "-b", "feat"]);
        for file in files {
            write_file(dir, file, "feature\n");
        }
        git_in(dir, &["commit", "-qam", "feat"]);
        git_in(dir, &["checkout", "-q", "main"]);
        for file in files {
            write_file(dir, file, "side-main\n");
        }
        git_in(dir, &["commit", "-qam", "main side"]);
        let rebase = std::process::Command::new("git")
            .current_dir(dir)
            .args(["rebase", "feat"])
            .env("GIT_EDITOR", "true")
            .output()
            .expect("spawn rebase");
        assert!(
            !rebase.status.success(),
            "the rebase must pause on a conflict, got: {}",
            String::from_utf8_lossy(&rebase.stdout)
        );
    }

    /// The engine half of the skip guard, both halves of the claim. The refusal is
    /// the cheap half; the expensive half is that it fired *before* the spawn, which
    /// is asserted by letting git's own status answer for the worktree: skip costs
    /// an unrelated edit its bytes at rc 0 (S3), so a status that still lists them
    /// is only explicable by the rebase never having been touched.
    #[test]
    fn rebase_skip_refuses_unrelated_work_and_touches_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        rebase_pause(dir.path(), &["a.txt"]);
        write_file(dir.path(), "other.txt", "WORK-IN-PROGRESS\n");
        git_in(dir.path(), &["rm", "-q", "third.txt"]);

        let mut session = open_session(dir.path(), false);
        // The rows the guard is about, read from the guard's own source: the
        // two measured loss classes (S3 unstaged edit, S5 staged deletion) both
        // present, and the conflict row still there beside them.
        let rows = session.merged_changes().expect("merged changes");
        let foreign = rows
            .iter()
            .filter(|change| !matches!(change.kind, ChangeKind::Conflict | ChangeKind::Untracked))
            .count();
        assert_eq!(
            foreign, 2,
            "an unstaged edit and a staged deletion must both be visible rows"
        );
        assert!(
            session.rebase_state().expect("state").in_progress,
            "the fixture is a pause, not a finished rebase"
        );
        let before = git_out(dir.path(), &["status", "--porcelain"]);

        let error = session
            .rebase_skip(false)
            .expect_err("unrelated work means no unacknowledged skip");
        assert_eq!(error.code, "rebase.skip_drops_unrelated_work");
        assert_eq!(error.message_key, "rebase.skip_drops_unrelated_work");
        // The count travels as context, never interpolated, so the sentence can say
        // how much is at risk without the engine naming paths it has not verified.
        assert_eq!(error.context.as_deref(), Some("2"));

        assert_eq!(
            git_out(dir.path(), &["status", "--porcelain"]),
            before,
            "the refusal must precede the spawn"
        );
        assert!(session.rebase_state().expect("state").in_progress);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("other.txt")).expect("read"),
            "WORK-IN-PROGRESS\n"
        );
    }

    /// `ack: true` releases the guard, and the destruction the acknowledgement buys
    /// is real: `other.txt` is back to the committed text and `third.txt`'s staged
    /// deletion is undone (S3/S5, both at rc 0). Asserted rather than waved through
    /// because it is what separates an acknowledgement from a mute button — a guard
    /// whose ack also suppressed the loss would be a bug, and this is the only test
    /// that would notice.
    #[test]
    fn rebase_skip_ack_releases_the_guard_and_the_loss_it_accepts_is_real() {
        let dir = tempfile::tempdir().expect("tempdir");
        rebase_pause(dir.path(), &["a.txt"]);
        write_file(dir.path(), "other.txt", "WORK-IN-PROGRESS\n");
        git_in(dir.path(), &["rm", "-q", "third.txt"]);

        let mut session = open_session(dir.path(), false);
        session
            .rebase_skip(true)
            .expect("an acknowledged skip is the user's call");
        assert!(
            !session.rebase_state().expect("state").in_progress,
            "the rebase ended"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("other.txt")).expect("read"),
            "other\n",
            "S3: the dropped commit never touched this path and git reverted it anyway"
        );
        assert!(dir.path().join("third.txt").exists(), "S5");
        assert_eq!(git_out(dir.path(), &["status", "--porcelain"]), "");
    }

    /// The exemptions are the load-bearing half: a guard that counted the conflicted
    /// path would refuse the ordinary answer at every conflict stop, which is the
    /// failure mode this verb's UI docblock already rejects. Both exemptions are
    /// proven by consequence, not by absence of an error — the conflict row is
    /// consumed by the sequencer and the untracked file survives with its bytes
    /// (S4), so the same run shows the guard fired *and* cost nothing.
    #[test]
    fn rebase_skip_proceeds_when_only_conflict_and_untracked_rows_are_dirty() {
        let dir = tempfile::tempdir().expect("tempdir");
        rebase_pause(dir.path(), &["a.txt"]);
        write_file(dir.path(), "scratch.txt", "BRAND-NEW\n");

        let mut session = open_session(dir.path(), false);
        let rows = session.merged_changes().expect("merged changes");
        let kinds: Vec<(&str, ChangeKind)> = rows
            .iter()
            .map(|change| (change.path.as_str(), change.kind))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("a.txt", ChangeKind::Conflict),
                ("scratch.txt", ChangeKind::Untracked),
            ],
            "exactly the two exempt row classes, so a pass here is the exemption working"
        );

        session
            .rebase_skip(false)
            .expect("nothing belongs to neither the rebase nor the dropped commit");
        assert!(!session.rebase_state().expect("state").in_progress);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("scratch.txt")).expect("read"),
            "BRAND-NEW\n"
        );
    }

    /// One predicate, two verbs — and the case a future maintainer is most likely to
    /// try to "fix": a resolution staged during the pause is an ordinary row, so it
    /// is counted. That is the true warning, because skip drops the resolutions for
    /// the *other* conflicted files too (the UI guard documented this on round 84's
    /// evidence; S6 now shows abort does the same). The two verbs' refusals are
    /// asserted back to back on one state so a later refactor cannot quietly give one
    /// of them a narrower predicate while looking like a rename.
    #[test]
    fn rebase_abort_shares_the_skip_predicate_and_only_the_message_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        rebase_pause(dir.path(), &["a.txt", "b.txt"]);
        // b.txt resolved by hand and staged — the pause's own work; a.txt left
        // unmerged; other.txt edited for reasons of its own.
        write_file(dir.path(), "b.txt", "merged by hand\n");
        git_in(dir.path(), &["add", "b.txt"]);
        write_file(dir.path(), "other.txt", "WORK-IN-PROGRESS\n");

        let mut session = open_session(dir.path(), false);
        let rows = session.merged_changes().expect("merged changes");
        assert_eq!(
            rows.iter()
                .filter(|change| change.kind == ChangeKind::Conflict)
                .count(),
            1,
            "the staged resolution really left a.txt as the only unmerged row"
        );
        let before = git_out(dir.path(), &["status", "--porcelain"]);

        let abort = session
            .rebase_abort(false)
            .expect_err("a staged resolution and an unrelated edit are both at risk");
        assert_eq!(abort.code, "rebase.abort_drops_unrelated_work");
        assert_eq!(abort.context.as_deref(), Some("2"));
        let skip = session
            .rebase_skip(false)
            .expect_err("the same state refuses the same way");
        assert_eq!(skip.code, "rebase.skip_drops_unrelated_work");
        assert_eq!(
            skip.context, abort.context,
            "one predicate: the two verbs must not disagree about the count"
        );

        assert_eq!(
            git_out(dir.path(), &["status", "--porcelain"]),
            before,
            "both refusals precede the spawn"
        );
    }

    /// Seed: two commits, then one row per hard-reset loss class measured in
    /// `.tmp/r93-resetguard/probe.log` — an unstaged edit (A2), a staged new file
    /// (A3), and an untracked file that must stay exempt (A4). Returns the oid to
    /// reset back to (the first commit).
    fn dirty_for_reset(dir: &std::path::Path) -> String {
        init_repo(dir);
        write_file(dir, "a.txt", "base\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "first"]);
        write_file(dir, "a.txt", "second\n");
        git_in(dir, &["commit", "-qam", "second"]);
        write_file(dir, "a.txt", "MY EDIT\n");
        write_file(dir, "new.txt", "STAGED NEW\n");
        git_in(dir, &["add", "new.txt"]);
        write_file(dir, "scratch.txt", "UNTRACKED\n");
        git_out(dir, &["rev-parse", "HEAD^"])
    }

    /// Refusal half of the hard-reset guard, with the expensive half asserted the
    /// same way the skip guard does it: the worktree is read back from git after
    /// the refusal, because a refusal that fired *after* the reset would have
    /// already destroyed exactly what it refuses about (A2/A3 cost bytes at rc 0).
    #[test]
    fn hard_reset_refuses_dirty_tracked_work_and_touches_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dirty_for_reset(dir.path());

        let mut session = open_session(dir.path(), false);
        let before = git_out(dir.path(), &["status", "--porcelain"]);
        let head_before = git_out(dir.path(), &["rev-parse", "HEAD"]);
        let error = session
            .reset_to(&target, ResetModeDto::Hard, false)
            .expect_err("two tracked rows at risk means no unacknowledged hard reset");
        assert_eq!(error.code, "reset.hard_drops_work");
        assert_eq!(error.message_key, "reset.hard_drops_work");
        // A2's edit + A3's staged new file; A4's untracked row is exempt (R3), and
        // the count travels as context, never interpolated.
        assert_eq!(error.context.as_deref(), Some("2"));

        assert_eq!(
            git_out(dir.path(), &["status", "--porcelain"]),
            before,
            "the refusal must precede the reset"
        );
        assert_eq!(
            git_out(dir.path(), &["rev-parse", "HEAD"]),
            head_before,
            "a refused reset moves no ref"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).expect("read"),
            "MY EDIT\n"
        );
    }

    /// `ack: true` releases the guard, and the loss it buys is real — asserted
    /// rather than waved through for the skip-guard reason: an acknowledgement that
    /// also suppressed the loss would be a bug this is the only test to notice.
    #[test]
    fn hard_reset_ack_releases_the_guard_and_the_loss_it_accepts_is_real() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dirty_for_reset(dir.path());

        let mut session = open_session(dir.path(), false);
        session
            .reset_to(&target, ResetModeDto::Hard, true)
            .expect("an acknowledged hard reset is the user's call");
        assert_eq!(git_out(dir.path(), &["rev-parse", "HEAD"]), target);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).expect("read"),
            "base\n",
            "A2: the unstaged edit is gone"
        );
        assert!(
            !dir.path().join("new.txt").exists(),
            "A3/R2: the staged new file is gone with no ref naming its blob"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("scratch.txt")).expect("read"),
            "UNTRACKED\n",
            "A4/R3: untracked survives, which is why the guard never counts it"
        );
    }

    /// The one predicate difference from the skip guard, pinned: conflict rows are
    /// counted here. Skip exempts them to keep the ordinary answer at a stop
    /// one-click; a hard reset taken mid-merge is never that answer — A9 measured
    /// it abandoning the merge (`MERGE_HEAD` cleared, resolution erased) at rc 0.
    #[test]
    fn hard_reset_counts_the_conflict_rows_that_skip_exempts() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "base\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        git_in(dir.path(), &["checkout", "-q", "-b", "side"]);
        write_file(dir.path(), "a.txt", "side\n");
        git_in(dir.path(), &["commit", "-qam", "side change"]);
        git_in(dir.path(), &["checkout", "-q", "main"]);
        write_file(dir.path(), "a.txt", "main\n");
        git_in(dir.path(), &["commit", "-qam", "main change"]);
        // The merge is *expected* to fail on the conflict, so `git_in` cannot run it.
        let merge = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(["merge", "side"])
            .output()
            .expect("spawn merge");
        assert!(!merge.status.success(), "fixture must pause on a conflict");
        assert!(dir.path().join(".git").join("MERGE_HEAD").exists());

        let head = git_out(dir.path(), &["rev-parse", "HEAD"]);
        let mut session = open_session(dir.path(), false);
        let rows = session.merged_changes().expect("merged changes");
        assert_eq!(
            rows.iter()
                .filter(|change| change.kind == ChangeKind::Conflict)
                .count(),
            1,
            "the fixture is exactly one conflict row — skip's predicate would let this through"
        );

        let error = session
            .reset_to(&head, ResetModeDto::Hard, false)
            .expect_err("abandoning a merge is a loss the engine may not take unasked");
        assert_eq!(error.code, "reset.hard_drops_work");
        assert_eq!(error.context.as_deref(), Some("1"));
        assert!(
            dir.path().join(".git").join("MERGE_HEAD").exists(),
            "the refusal precedes the reset: the merge is still in progress"
        );

        session
            .reset_to(&head, ResetModeDto::Hard, true)
            .expect("acknowledged: A9 is the user's call");
        assert!(
            !dir.path().join(".git").join("MERGE_HEAD").exists(),
            "A9: the acknowledged reset really abandoned the merge"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).expect("read"),
            "main\n"
        );
    }

    /// The exemption half: soft and mixed lose no content (A8 — mixed carries the
    /// edit through), and keep is refused by **git itself** before any write when a
    /// local change collides with the checkout (R7, re-measured with a clean setup
    /// as K1 in `.tmp/r93-keepprobe/probe.log` after A5–A7 turned out to be
    /// same-commit no-ops; see the 更正 on [`RepoSession::reset_to`]). An
    /// unacknowledged call in any of the three must therefore never meet
    /// `reset.hard_drops_work`, and a clean tree pays nothing in hard either (A1).
    /// A dialog that cries wolf in these modes devalues the mode that means it.
    #[test]
    fn soft_mixed_and_keep_never_pay_the_hard_guard() {
        for mode in [ResetModeDto::Soft, ResetModeDto::Mixed] {
            let dir = tempfile::tempdir().expect("tempdir");
            let target = dirty_for_reset(dir.path());
            let mut session = open_session(dir.path(), false);
            let snapshot = session
                .reset_to(&target, mode, false)
                .unwrap_or_else(|error| panic!("{mode:?} at rc 0 loses nothing: {error:?}"));
            assert_eq!(snapshot.head.as_deref(), Some(target.as_str()));
            // The tracked work survived: a.txt is not back at the target's text,
            // and the staged new file still exists (soft keeps it staged, mixed
            // leaves it on disk untracked — the work is where the user can still
            // reach it either way).
            assert_eq!(
                std::fs::read_to_string(dir.path().join("a.txt")).expect("read"),
                "MY EDIT\n",
                "{mode:?} must not touch the worktree"
            );
            assert!(
                dir.path().join("new.txt").exists(),
                "{mode:?} keeps the file"
            );
            if mode == ResetModeDto::Mixed {
                // The unstaged worktree-vs-index diff names the edit (A8). Read
                // through the worktree diff rather than a porcelain row: the
                // session helper trims whole output, and a two-character column
                // prefix is the first thing a trim eats.
                assert!(
                    git_out(dir.path(), &["diff", "--name-only"])
                        .lines()
                        .any(|line| line == "a.txt"),
                    "A8: mixed leaves the edit as an unstaged change"
                );
            }
        }

        // Keep: the refusal that arrives is git's (reset.failed carrying
        // `not uptodate`), never this guard's — and unlike the hard lane's rc-0
        // destruction, git's refusal is the honest kind that touches nothing:
        // HEAD stays and both edits are still on disk.
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dirty_for_reset(dir.path());
        let head_before = git_out(dir.path(), &["rev-parse", "HEAD"]);
        let mut session = open_session(dir.path(), false);
        let error = session
            .reset_to(&target, ResetModeDto::Keep, false)
            .expect_err("K1: git refuses keep over a colliding local edit");
        assert_ne!(
            error.message_key, "reset.hard_drops_work",
            "keep is exempt from the hard guard; git answers it: {error:?}"
        );
        assert_eq!(error.message_key, "reset.failed");
        assert_eq!(git_out(dir.path(), &["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).expect("read"),
            "MY EDIT\n",
            "git's keep refusal touches no worktree file"
        );
        assert!(dir.path().join("new.txt").exists());

        // A1: hard over a clean tree needs no acknowledgement — refusing it would
        // gate the ordinary *clean* case, the shape 2.13.1 reserves dialogs for.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "one\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "first"]);
        write_file(dir.path(), "a.txt", "two\n");
        git_in(dir.path(), &["commit", "-qam", "second"]);
        let target = git_out(dir.path(), &["rev-parse", "HEAD^"]);
        let mut session = open_session(dir.path(), false);
        session
            .reset_to(&target, ResetModeDto::Hard, false)
            .expect("A1: a clean hard reset is the ordinary answer");
    }

    #[test]
    fn conflict_scan_batch_selection_covers_exactly_what_was_asked() {
        // Two conflicted text files (same-line edits, default merge style).
        // The scope rule under test (api::conflictscan::plan_scan_coverage):
        // a selection intersects and is never capped; a selection naming only
        // clean files covers nothing and does NOT fall back to the whole repo;
        // an invalid path refuses the whole call like every other router lane.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "a\n");
        write_file(dir.path(), "c.txt", "c\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        git_in(dir.path(), &["checkout", "-q", "-b", "other"]);
        write_file(dir.path(), "a.txt", "ao\n");
        write_file(dir.path(), "c.txt", "co\n");
        git_in(dir.path(), &["commit", "-qam", "other side"]);
        git_in(dir.path(), &["checkout", "-q", "main"]);
        write_file(dir.path(), "a.txt", "am\n");
        write_file(dir.path(), "c.txt", "cm\n");
        git_in(dir.path(), &["commit", "-qam", "main side"]);
        write_file(dir.path(), "clean.txt", "x\n");
        merge_must_conflict(dir.path());

        let mut session = open_session(dir.path(), false);
        let all = session.conflict_scan_batch(None).expect("whole-repo scan");
        assert_eq!(all.files.len(), 2);
        assert_eq!(all.conflicted_files_total, 2);

        let one = session
            .conflict_scan_batch(Some(&["c.txt".to_string()]))
            .expect("selected scan");
        assert_eq!(one.files.len(), 1);
        assert_eq!(one.files[0].path(), "c.txt");
        assert_eq!(
            one.conflicted_files_total, 2,
            "the repo-wide truth stays visible"
        );
        assert!(
            !one.files_truncated,
            "a selection the user made is never cut"
        );

        let none = session
            .conflict_scan_batch(Some(&["clean.txt".to_string()]))
            .expect("selection of a non-conflicted path is not an error");
        assert!(none.files.is_empty(), "naming a clean file covers nothing");
        assert_eq!(none.totals.files_scanned, 0);
        assert_eq!(
            none.conflicted_files_total, 2,
            "elsewhere the repo is still conflicted"
        );
        assert!(!none.files_truncated, "an empty scope is not a truncation");

        let error = session
            .conflict_scan_batch(Some(&["../escape".to_string()]))
            .expect_err("an escaping selection must refuse the call");
        assert_eq!(error.code, "router.invalid_path");
    }

    /// Cross-page dedup is per walk, not per session (D96). The `log_walks` map
    /// exists because the Log pages several walks at once — the branch
    /// multi-select fires one request per selected tip in the same round trip,
    /// and every tip's first page arrives with an empty frontier. One shared
    /// ledger slot would let tip B's first page call
    /// [`logwalk::LogWalkLedger::reset`] on the ledger holding tip A's rows, so
    /// A's next page would re-serve commits the user already saw.
    ///
    /// The fixture is a deliberate diamond, and the page size is not arbitrary:
    /// a repeat across pages needs a shared ancestor pushed twice by commits
    /// popped on the *same* page, with the page boundary landing exactly on the
    /// ancestor's first pop. That leaves a second copy of it in the frontier,
    /// which the next page pops with a fresh page-local `seen` set and serves
    /// again. Hence the four-commit diamond, the strictly increasing committer
    /// times (so the walker is forced to pop merge → both parents → base, in
    /// that order rather than whatever id tie-break would pick), and
    /// `limit == 4`, which stops the page at `base` and hands the duplicate copy
    /// to page 2. Any of the three relaxed and page 2 is legitimately empty and
    /// the test proves nothing.
    #[test]
    fn two_tip_paging_keeps_each_walks_ledger_separate() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        // Distinct committer times, one minute apart. The walker orders the
        // frontier by time, so pinning them is what makes the pop order (and
        // therefore where the page boundary falls) deterministic. `git commit
        // --date` only moves the author date, so both env vars are set.
        let commit_at = |rel: &str, content: &str, epoch: u32, msg: &str| {
            write_file(dir.path(), rel, content);
            git_in(dir.path(), &["add", "-A"]);
            let when = format!("@{epoch} +0000");
            let output = std::process::Command::new("git")
                .current_dir(dir.path())
                .env("GIT_AUTHOR_DATE", &when)
                .env("GIT_COMMITTER_DATE", &when)
                .args(["commit", "-q", "-m", msg])
                .output()
                .expect("spawn git");
            assert!(
                output.status.success(),
                "commit {msg}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        commit_at("base.txt", "base\n", 1_000_000_000, "base");
        git_in(dir.path(), &["branch", "side"]);
        git_in(dir.path(), &["checkout", "-q", "side"]);
        commit_at("side.txt", "side\n", 1_000_000_060, "side side");
        git_in(dir.path(), &["checkout", "-q", "main"]);
        commit_at("main.txt", "main\n", 1_000_000_120, "main side");
        // A real merge commit (the branches have diverged, so nothing to
        // fast-forward). The merge's own committer time comes from the clock,
        // which is strictly later than the pinned 2001 dates above.
        git_in(
            dir.path(),
            &["merge", "--no-ff", "-q", "-m", "merge", "side"],
        );

        let mut session = open_session(dir.path(), false);
        let filter = LogFilterDto::default();
        let head = git_out(dir.path(), &["rev-parse", "HEAD"]);

        // Walk A = HEAD, one page short of consuming the diamond.
        let a1 = session
            .log(&[], std::slice::from_ref(&head), 4, &filter)
            .expect("walk A page 1");
        let a_ids: Vec<&str> = a1.commits.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(a_ids.len(), 4, "fixture drift: {a_ids:?}");
        assert!(a1.has_more, "the page must end on the shared ancestor");
        assert!(
            !a1.frontier.is_empty(),
            "page 2 needs a frontier, or it restarts instead of continuing"
        );

        // Walk B = an *orphan* root tip: a second history that shares no commit
        // with A. That is deliberate. B's first page has an empty frontier, so
        // under a shared ledger slot it would reset A's ledger and re-record only
        // B's own rows. A's page-2 duplicate is the shared ancestor `base` —
        // which a `side`-tip B also contains, and which would therefore stay
        // suppressed even under the buggy wiring. An orphan B records nothing A
        // needs, so only a correctly keyed map leaves A's `base` suppressed.
        git_in(dir.path(), &["checkout", "-q", "--orphan", "orphan"]);
        git_in(dir.path(), &["rm", "-r", "-q", "--cached", "."]);
        write_file(dir.path(), "orphan.txt", "orphan\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "orphan root"]);
        let orphan = git_out(dir.path(), &["rev-parse", "orphan"]);
        git_in(dir.path(), &["checkout", "-q", "main"]);
        let b1 = session
            .log(&[], std::slice::from_ref(&orphan), 100, &filter)
            .expect("walk B page 1");
        assert_eq!(b1.commits.len(), 1, "orphan walk is its single root");
        assert!(
            !b1.commits.iter().any(|c| a_ids.contains(&c.id.as_str())),
            "orphan must share no commit with A: {:?}",
            b1.commits.iter().map(|c| &c.id).collect::<Vec<_>>()
        );

        // A's continuation page: the survivor copy of the ancestor is still in
        // the frontier, so a reset ledger serves it a second time.
        let a2 = session
            .log(&a1.frontier, std::slice::from_ref(&head), 4, &filter)
            .expect("walk A page 2");
        for commit in &a2.commits {
            assert!(
                !a_ids.contains(&commit.id.as_str()),
                "A page 2 re-served {} — B's first page reset A's ledger: {a_ids:?}",
                commit.id
            );
        }

        // Both walks keep their own ledger: A's is still populated after its
        // page 2, and B's survived A running in between.
        assert_eq!(
            session.log_walks.len(),
            2,
            "both walks must hold a ledger after both first pages"
        );

        // Identity is filter-sensitive too: the same tip under a different
        // filter is a different walk, so it must not inherit A's history.
        let narrow = LogFilterDto {
            text: Some("side".to_string()),
            ..LogFilterDto::default()
        };
        let _ = session
            .log(&[], std::slice::from_ref(&head), 100, &narrow)
            .expect("filtered walk");
        assert_eq!(
            session.log_walks.len(),
            3,
            "a filtered walk is a third ledger, not a reuse of A's"
        );
    }

    #[test]
    fn content_gate_refuses_either_side_over_the_viewer_budget_or_with_nuls() {
        // The gate must fire on *either* side: a staged binary blob is the
        // reachable case (the Changes list offers the action even though the diff
        // tab hides the rows), and a text file whose HEAD side is a leftover
        // binary is equally unprojectable.
        let text: &[u8] = b"a\nb\nc\n";
        let binary: &[u8] = b"a\n\x00b\nc\n";
        let big = vec![b'x'; crate::domain::diff::LARGE_FILE_BYTES + 1];
        for unstage in [false, true] {
            assert!(
                require_projectable_content(unstage, "a.txt", [text, text]).is_ok(),
                "ordinary text must never be refused"
            );
            let head_binary = require_projectable_content(unstage, "a.txt", [binary, text])
                .expect_err("a binary HEAD side is not projectable");
            let work_binary = require_projectable_content(unstage, "a.txt", [text, binary])
                .expect_err("a binary worktree side is not projectable");
            assert_eq!(
                head_binary.code, work_binary.code,
                "the side must not change the answer"
            );
            assert_eq!(head_binary.context.as_deref(), Some("a.txt"));
            let oversized = require_projectable_content(unstage, "a.txt", [text, big.as_slice()])
                .expect_err("a file the viewer will not render has no hunk numbers on screen");
            assert_eq!(
                oversized.code, head_binary.code,
                "binary and oversized give the same advice, so they share one key"
            );
        }
    }

    #[test]
    fn content_gate_keys_follow_the_direction_because_the_advice_does() {
        // `stage.stale_selection` serves both directions because its sentence names
        // the viewer. This one names the fix, and "stage the whole file" is wrong
        // copy on an unstage — so a future "simplification" to one shared key must
        // fail here rather than print the opposite of what the user was doing.
        let binary = b"a\n\x00b\n";
        let stage = require_projectable_content(false, "b.bin", [binary, binary])
            .expect_err("stage side refuses");
        let unstage = require_projectable_content(true, "b.bin", [binary, binary])
            .expect_err("unstage side refuses");
        assert_eq!(stage.code, "stage.binary");
        assert_eq!(unstage.code, "unstage.binary");
        assert_ne!(stage.code, unstage.code);
    }

    /// The reachable shape for the stage-side gate: a binary blob the user staged
    /// outside the app (the CLI, an IDE, a checkout hook) shows a staged row, and
    /// the Changes list's hunk affordances are what they click. Before this gate
    /// that path ran `project_hunks` over a diff of NUL bytes and wrote whatever
    /// came out into the index.
    fn binary_staged_repo(dir: &std::path::Path) {
        init_repo(dir);
        write_bytes(dir, "b.bin", b"\x00\x01\x02\n\x00\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        // Same blob, one extra byte: still binary on both sides, and a real diff.
        write_bytes(dir, "b.bin", b"\x00\x01\x02\n\x00\n\x03\n");
        git_in(dir, &["add", "b.bin"]);
        // A third edit left unstaged, so the file is `MM` and the whole-file stage
        // the refusal points at is genuinely available to the same session.
        write_bytes(dir, "b.bin", b"\x00\x01\x02\n\x00\n\x03\x04\n");
    }

    #[test]
    fn stage_hunks_over_binary_refuses_instead_of_writing_the_index() {
        let dir = tempfile::tempdir().expect("tempdir");
        binary_staged_repo(dir.path());
        let mut session = open_session(dir.path(), false);
        let before = git_out(dir.path(), &["diff", "--cached", "--raw", "--", "b.bin"]);
        let failure = session
            .stage_hunks("b.bin", &[0], None, None)
            .expect_err("a binary blob has no hunks to stage");
        assert_eq!(failure.code, "stage.binary");
        assert_eq!(failure.message_key, failure.code, "the key is the copy key");
        assert_eq!(failure.context.as_deref(), Some("b.bin"));
        assert_eq!(
            git_out(dir.path(), &["diff", "--cached", "--raw", "--", "b.bin"]),
            before,
            "the refusal happens before the patch is built: the staged state must not move"
        );
        // And the same path's whole-file stage still works — the refusal is about
        // the hunk tier, not about the file being un-stageable (which is what the
        // sentence the user reads promises).
        session
            .stage(&["b.bin".to_string()], false)
            .expect("whole-file stage of a binary path stays available");
    }

    #[test]
    fn stage_lines_over_binary_refuses_with_the_same_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        binary_staged_repo(dir.path());
        let mut session = open_session(dir.path(), false);
        let failure = session
            .stage_lines(
                "b.bin",
                &[crate::api::advanced::StageLineDto {
                    side: crate::api::advanced::StageLineSideDto::Right,
                    line: 1,
                }],
            )
            .expect_err("the row tier walks the same untrustworthy boundaries");
        assert_eq!(failure.code, "stage.binary");
    }

    #[test]
    fn unstage_hunks_over_binary_still_refuses_with_the_unstage_key() {
        // The two unstage lanes carried this gate with an inline `matches!` and no
        // test, so replacing that inline copy with the shared helper would have
        // been an unverified change to a destructive lane: the point here is that
        // the refactor kept answering `unstage.binary` — the direction-specific key
        // and the same "nothing moved" guarantee.
        let dir = tempfile::tempdir().expect("tempdir");
        binary_staged_repo(dir.path());
        let mut session = open_session(dir.path(), false);
        let before = git_out(dir.path(), &["diff", "--cached", "--raw", "--", "b.bin"]);
        let failure = session
            .unstage_hunks("b.bin", &[0], None, None)
            .expect_err("a binary blob has no hunks to unstage");
        assert_eq!(failure.code, "unstage.binary");
        assert_eq!(failure.context.as_deref(), Some("b.bin"));
        assert_eq!(
            git_out(dir.path(), &["diff", "--cached", "--raw", "--", "b.bin"]),
            before,
            "the staged binary entry must survive the refusal untouched"
        );
    }

    #[test]
    fn content_gate_leaves_the_empty_and_absent_sides_alone() {
        // A new file has an empty base side and a staged deletion an empty target;
        // both are ordinary projections that other gates own. Refusing empty bytes
        // here would break every new-file stage long before the
        // `unstage.new_file`/gitlink classification could answer.
        let empty: &[u8] = &[];
        assert!(require_projectable_content(false, "n.txt", [empty, b"new\n"]).is_ok());
        assert!(require_projectable_content(true, "d.txt", [b"old\n", empty]).is_ok());
        // The exact budget is text, not oversized: `classify` uses `>`, matching the
        // inclusive read limit, so retuning one cap cannot flip a boundary file.
        let at_limit = vec![b'a'; crate::domain::diff::LARGE_FILE_BYTES];
        assert!(require_projectable_content(false, "l.txt", [&at_limit, &at_limit]).is_ok());
    }

    /// A repository whose stash entry has an untracked half, returning the entry's
    /// oid. `stash_push` with `include_untracked` is what creates the third parent
    /// the pre-check reads, so every 「改名」 test starts from here rather than from a
    /// hand-built commit — the fixture has to be the shape the real verb produces.
    ///
    /// `untracked` names the files the entry carries, so a test can put one behind a
    /// directory and reproduce the ancestor shape the occupancy predicate measures.
    fn repo_with_untracked_entry(
        dir: &std::path::Path,
        untracked: &[&str],
    ) -> (RepoSession, String) {
        init_repo(dir);
        write_file(dir, "a.txt", "tracked\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        write_file(dir, "a.txt", "tracked and edited\n");
        for rel in untracked {
            write_file(dir, rel, "stashed untracked\n");
        }
        let mut session = open_session(dir, false);
        session
            .stash_push(Some("wip"), true, false, &[])
            .expect("stash tracked edit plus untracked files");
        let entries = session.stash_list().expect("stash list").entries;
        assert_eq!(entries.len(), 1, "one entry expected");
        let oid = entries[0].oid.clone();
        // The worktree is clean now, which is what lets the next `write_file` be the
        // blocker rather than a local change the apply would also refuse on.
        (session, oid)
    }

    #[test]
    fn a_rename_names_the_file_that_blocks_and_moves_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut session, oid) = repo_with_untracked_entry(dir.path(), &["z.txt"]);
        // The blocker is a file the user made after the stash, with different bytes:
        // restoring the entry over it is exactly the data loss the pre-check exists
        // for (`.tmp/stashprobe-1212` probes 4-6).
        write_file(dir.path(), "z.txt", "mine, do not overwrite\n");

        let (paths, blockers) = match session.stash_apply(&oid, false).expect("apply") {
            StashApplyOutcomeDto::Blocked {
                paths, blockers, ..
            } => (paths, blockers),
            other => panic!("expected a refusal, got {other:?}"),
        };
        assert_eq!(paths, vec!["z.txt".to_string()]);
        assert_eq!(blockers.paths, vec!["z.txt".to_string()]);
        // Refusing meant nothing moved: the blocker still holds the user's bytes.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z.txt")).expect("read"),
            "mine, do not overwrite\n"
        );

        // The dialog's pre-flight read agrees with the refusal and moves nothing.
        let preview = session.stash_rename_blockers(&oid).expect("preview");
        assert_eq!(preview.paths, vec!["z.txt".to_string()]);
        // The refusal and the pre-flight read agree on the partition too, which is
        // what lets the confirmation quote names rather than a total.
        assert_eq!(preview.movable_paths, vec!["z.txt".to_string()]);
        assert!(preview.stuck_paths.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z.txt")).expect("read"),
            "mine, do not overwrite\n"
        );

        let result = session
            .stash_rename_and_apply(&oid, true)
            .expect("rename and pop");
        assert_eq!(
            result.renamed,
            vec![crate::api::StashRenamedDto {
                from: "z.txt".to_string(),
                to: "z.txt.ai-git-conflict".to_string(),
            }],
            "the user has to be told the new name: the moved-aside file is visible \
             untracked work, not a hidden temp file"
        );
        assert!(
            matches!(
                result.outcome,
                StashApplyOutcomeDto::Applied { kept: false, .. }
            ),
            "a pop that ran must report the entry as dropped, got {:?}",
            result.outcome
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z.txt")).expect("read"),
            "stashed untracked\n",
            "the entry's content is restored under its own name"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z.txt.ai-git-conflict")).expect("read"),
            "mine, do not overwrite\n",
            "the user's file is intact, which is the whole promise of 「改名」"
        );
        assert!(
            session.stash_list().expect("list").entries.is_empty(),
            "popped"
        );
    }

    #[test]
    fn a_rename_moves_the_blocker_and_never_the_entry_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut session, oid) = repo_with_untracked_entry(dir.path(), &["sub/deep.txt"]);
        // The decisive probe shape (`.tmp/stashprobe-1212/out12c.log`): a regular
        // file sits at `sub`, so the entry's `sub/deep.txt` cannot be written and
        // `mv sub/deep.txt …` is impossible ("Not a directory"). Renaming the entry
        // path therefore cannot be the design; renaming `sub` is what makes the
        // restore succeed with the blocker's bytes intact.
        std::fs::write(dir.path().join("sub"), "not a directory\n").expect("write blocker");

        let (paths, blockers) = match session.stash_apply(&oid, false).expect("apply") {
            StashApplyOutcomeDto::Blocked {
                paths, blockers, ..
            } => (paths, blockers),
            other => panic!("expected a refusal, got {other:?}"),
        };
        // The two lists answer different questions, and this fixture is the case that
        // proves they are not the same list: the entry path is `sub/deep.txt`, the
        // file that has to move is `sub`.
        assert_eq!(paths, vec!["sub/deep.txt".to_string()]);
        assert_eq!(blockers.paths, vec!["sub".to_string()]);

        let result = session
            .stash_rename_and_apply(&oid, false)
            .expect("rename and apply");
        assert_eq!(
            result
                .renamed
                .iter()
                .map(|r| (r.from.as_str(), r.to.as_str()))
                .collect::<Vec<_>>(),
            vec![("sub", "sub.ai-git-conflict")]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("sub/deep.txt")).expect("read"),
            "stashed untracked\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("sub.ai-git-conflict")).expect("read"),
            "not a directory\n"
        );
        // Apply, not pop: the entry stays, which is the other half of the contract.
        assert!(
            matches!(
                result.outcome,
                StashApplyOutcomeDto::Applied { kept: true, .. }
            ),
            "got {:?}",
            result.outcome
        );
    }

    /// A folder in which every name 「改名」 would pick is already occupied: the
    /// bare suffixed sibling plus the numbered ones up to the legibility bound.
    /// Reaching this shape needs
    /// [`crate::domain::checkout::MAX_LEGIBLE_ROWS`] files, so the loop and the
    /// refusal are pinned to the same constant on purpose — retune the bound and
    /// the fixture follows instead of silently testing a reachable case.
    fn poison_rename_slots(dir: &std::path::Path, name: &str) {
        write_file(dir, &format!("{name}{}", stash::RENAME_SUFFIX), "taken 1\n");
        for index in 2..=(crate::domain::checkout::MAX_LEGIBLE_ROWS as u32) {
            write_file(
                dir,
                &format!("{name}{}.{index}", stash::RENAME_SUFFIX),
                "taken\n",
            );
        }
    }

    #[test]
    fn a_refusal_partitions_blockers_into_movable_and_stuck() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut session, oid) = repo_with_untracked_entry(dir.path(), &["free.txt", "jammed.txt"]);
        write_file(dir.path(), "free.txt", "mine\n");
        write_file(dir.path(), "jammed.txt", "mine\n");
        poison_rename_slots(dir.path(), "jammed.txt");

        let blockers = match session.stash_apply(&oid, false).expect("apply") {
            StashApplyOutcomeDto::Blocked { blockers, .. } => blockers,
            other => panic!("expected a refusal, got {other:?}"),
        };
        // One blocker has a free sibling name, the other does not. The confirmation
        // may only promise the first — that is the whole of D123 ⑪.
        assert_eq!(
            blockers.paths,
            vec!["free.txt".to_string(), "jammed.txt".to_string()]
        );
        assert_eq!(blockers.movable_paths, vec!["free.txt".to_string()]);
        assert_eq!(blockers.stuck_paths, vec!["jammed.txt".to_string()]);
        // The lists partition `paths`: the UI adds their lengths to decide between a
        // confirmation and the no-room report, so a double-count or a dropped row
        // would make that sentence lie.
        let mut union: Vec<String> = blockers
            .movable_paths
            .iter()
            .chain(blockers.stuck_paths.iter())
            .cloned()
            .collect();
        union.sort();
        assert_eq!(union, blockers.paths);
        assert_eq!(
            union.len(),
            blockers.paths.len(),
            "the two lists are disjoint"
        );

        // The rename that follows moves exactly the movable half and reports the
        // stuck half as still blocking, rather than pretending the verb is done.
        let result = session.stash_rename_and_apply(&oid, false).expect("rename");
        assert_eq!(
            result
                .renamed
                .iter()
                .map(|r| (r.from.as_str(), r.to.as_str()))
                .collect::<Vec<_>>(),
            vec![("free.txt", "free.txt.ai-git-conflict")],
            "the promise and the write are the same list"
        );
        match result.outcome {
            StashApplyOutcomeDto::Blocked {
                paths,
                blockers: next,
                ..
            } => {
                assert_eq!(paths, vec!["jammed.txt".to_string()]);
                assert!(next.movable_paths.is_empty());
                assert_eq!(next.stuck_paths, vec!["jammed.txt".to_string()]);
            }
            other => panic!("the stuck blocker must still refuse, got {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("jammed.txt")).expect("read"),
            "mine\n",
            "the file the rename could not place is untouched"
        );
    }

    #[test]
    fn a_rename_with_no_free_name_refuses_without_touching_the_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut session, oid) = repo_with_untracked_entry(dir.path(), &["jammed.txt"]);
        write_file(dir.path(), "jammed.txt", "mine\n");
        poison_rename_slots(dir.path(), "jammed.txt");
        let listing = || {
            let mut names: Vec<String> = std::fs::read_dir(dir.path())
                .expect("read_dir")
                .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        let before = listing();

        let err = session
            .stash_rename_and_apply(&oid, false)
            .expect_err("no slot is free");
        // A distinct code, because the advice differs: `E_STASH_RENAME_CONFLICT`
        // means "look again, the disk moved", and there is nothing to look at here.
        assert_eq!(err.code, crate::ports::E_STASH_RENAME_NO_ROOM);
        assert_eq!(err.message_key, "stash.rename_no_room");
        assert_eq!(listing(), before, "an refused rename moves nothing at all");
        assert!(
            matches!(
                session.stash_apply(&oid, false).expect("apply"),
                StashApplyOutcomeDto::Blocked { .. }
            ),
            "the entry is still un-restorable, which is what the copy tells them"
        );
    }

    #[test]
    fn a_rename_after_the_tree_cleared_reports_no_moves_and_still_applies() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut session, oid) = repo_with_untracked_entry(dir.path(), &["z.txt"]);
        write_file(dir.path(), "z.txt", "mine\n");
        assert!(
            matches!(
                session.stash_apply(&oid, false).expect("apply"),
                StashApplyOutcomeDto::Blocked { .. }
            ),
            "the setup must actually be blocked"
        );
        // The user deleted their own file in Explorer between the dialog and the
        // click. An empty rename is not an error — the verb they pressed is the
        // thing that has to succeed.
        std::fs::remove_file(dir.path().join("z.txt")).expect("clear blocker");
        let result = session.stash_rename_and_apply(&oid, true).expect("retry");
        assert!(
            result.renamed.is_empty(),
            "nothing to move: got {:?}",
            result.renamed
        );
        assert!(
            matches!(result.outcome, StashApplyOutcomeDto::Applied { .. }),
            "got {:?}",
            result.outcome
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z.txt")).expect("read"),
            "stashed untracked\n"
        );
    }

    /// A repository on `main` whose sibling `feature` tracks `feature.txt` and
    /// `both.txt` with different bytes than main's committed versions, so a switch
    /// to it *touches* exactly those two paths. With `feature.txt` recreated on
    /// disk as untracked and `both.txt` edited, the refusal has one row of each
    /// [`BlockReason`] — the smallest plan that exercises the checkout 「改名」 split.
    ///
    /// Built with plain git rather than through a session verb because the shape is
    /// a branch topology, not an entry: like [`repo_with_untracked_entry`] the
    /// fixture has to be the shape the real commands produce, here two real branch
    /// tips whose trees differ.
    fn repo_with_checkout_blockade(dir: &std::path::Path) {
        init_repo(dir);
        write_file(dir, "both.txt", "main version\n");
        write_file(dir, "keep.txt", "same everywhere\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        git_in(dir, &["checkout", "-q", "-b", "feature"]);
        write_file(dir, "both.txt", "feature version\n");
        write_file(dir, "feature.txt", "feature owns this file\n");
        git_in(dir, &["add", "-A"]);
        git_in(
            dir,
            &[
                "commit",
                "-q",
                "-m",
                "feature rewrites both.txt and adds feature.txt",
            ],
        );
        git_in(dir, &["checkout", "-q", "main"]);
        // Untracked occupier of a path the target tracks → BlockReason::Untracked.
        write_file(dir, "feature.txt", "mine, do not overwrite\n");
        // Local edit of a path the target rewrites → BlockReason::LocalChanges.
        write_file(dir, "both.txt", "my edit\n");
    }

    /// The tracked half plus the untracked half, in the order the plan sorts them.
    /// Every checkout 「改名」 test asserts against this exact refusal first: an
    /// assertion about the rename on a tree that was never blocked proves nothing.
    fn assert_checkout_blocked_both(session: &mut RepoSession) {
        match session
            .checkout_branch_smart("feature")
            .expect("smart checkout")
        {
            CheckoutOutcomeDto::Blocked { plan } => {
                assert_eq!(
                    plan.blocked
                        .iter()
                        .map(|row| (row.path.as_str(), row.reason))
                        .collect::<Vec<_>>(),
                    vec![
                        ("both.txt", crate::api::BlockReasonDto::LocalChanges),
                        ("feature.txt", crate::api::BlockReasonDto::Untracked),
                    ],
                );
            }
            other => panic!("expected a refusal naming both halves, got {other:?}"),
        }
    }

    #[test]
    fn checkout_rename_preview_names_only_the_untracked_half() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_checkout_blockade(dir.path());
        let mut session = open_session(dir.path(), false);
        assert_checkout_blocked_both(&mut session);

        let preview = session
            .checkout_rename_blockers("feature")
            .expect("preview");
        // The refusal names two paths; 「改名」 may promise one. Renaming `both.txt`
        // away would resurface the user's tracked work as a deleted row, which is
        // why 2.10.4 gives that half 「暂存并切换」 instead (D123).
        assert_eq!(preview.paths, vec!["feature.txt".to_string()]);
        assert_eq!(preview.path_count, 1);
        assert!(!preview.truncated);
        assert_eq!(preview.movable_paths, vec!["feature.txt".to_string()]);
        assert!(preview.stuck_paths.is_empty());
        // Read-only: the same command twice answers the same, and nothing moved.
        let again = session
            .checkout_rename_blockers("feature")
            .expect("preview again");
        assert_eq!(again, preview);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("feature.txt")).expect("read"),
            "mine, do not overwrite\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("both.txt")).expect("read"),
            "my edit\n"
        );
    }

    #[test]
    fn checkout_rename_partitions_blockers_from_one_tree_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Its own fixture rather than a bolt-on to `repo_with_checkout_blockade`:
        // the squatting file has to be in `feature`'s tip before the worktree is
        // dirtied, or the branch switch that builds the fixture meets the very
        // refusal the test is about.
        init_repo(dir.path());
        write_file(dir.path(), "keep.txt", "same everywhere\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        git_in(dir.path(), &["checkout", "-q", "-b", "feature"]);
        write_file(dir.path(), "feature.txt", "feature owns this\n");
        write_file(dir.path(), "extra.txt", "feature owns this too\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(
            dir.path(),
            &["commit", "-q", "-m", "feature adds two files"],
        );
        git_in(dir.path(), &["checkout", "-q", "main"]);
        write_file(dir.path(), "feature.txt", "mine\n");
        write_file(dir.path(), "extra.txt", "mine\n");
        // One blocker whose every candidate name is already taken: the partition is
        // only meaningful when it is non-trivial, which is how the stash-side
        // equivalent earns D123 ⑪.
        poison_rename_slots(dir.path(), "extra.txt");
        let mut session = open_session(dir.path(), false);

        let preview = session
            .checkout_rename_blockers("feature")
            .expect("preview");
        assert_eq!(
            preview.paths,
            vec!["extra.txt".to_string(), "feature.txt".to_string()]
        );
        assert_eq!(preview.movable_paths, vec!["feature.txt".to_string()]);
        assert_eq!(preview.stuck_paths, vec!["extra.txt".to_string()]);
        // The partition invariant the DTO doc promises: disjoint, and their union is
        // `paths` in order. The dialog adds the two lengths to decide between a
        // confirmation and the no-room report, so overlap or a dropped row lies.
        let mut union: Vec<&String> = preview
            .movable_paths
            .iter()
            .chain(preview.stuck_paths.iter())
            .collect();
        assert_eq!(union.len(), preview.paths.len());
        union.sort();
        assert_eq!(union, preview.paths.iter().collect::<Vec<_>>());
    }

    #[test]
    fn checkout_rename_moves_the_occupier_then_switches() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_checkout_blockade(dir.path());
        let mut session = open_session(dir.path(), false);
        assert_checkout_blocked_both(&mut session);

        let result = session
            .checkout_rename_and_switch("feature")
            .expect("rename and switch");
        assert_eq!(
            result
                .renamed
                .iter()
                .map(|r| (r.from.as_str(), r.to.as_str()))
                .collect::<Vec<_>>(),
            vec![("feature.txt", "feature.txt.ai-git-conflict")],
            "the user has to be told the new name: the moved-aside file is visible \
             untracked work, not a hidden temp file"
        );
        // The tracked half is still in the way, so the switch must refuse again —
        // and arrive as the same value arm, with a fresh list, not as a raw error.
        match &result.outcome {
            CheckoutOutcomeDto::Blocked { plan } => {
                assert_eq!(
                    plan.blocked
                        .iter()
                        .map(|row| (row.path.as_str(), row.reason))
                        .collect::<Vec<_>>(),
                    vec![("both.txt", crate::api::BlockReasonDto::LocalChanges)],
                    "the moved file left the plan; the row 改名 was never about stays"
                );
            }
            other => panic!("the local edit must still refuse the switch, got {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("feature.txt.ai-git-conflict")).expect("read"),
            "mine, do not overwrite\n",
            "the user's file is intact, which is the whole promise of 「改名」"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("both.txt")).expect("read"),
            "my edit\n",
            "a refused second switch moves nothing further"
        );
        assert_eq!(
            git_out(dir.path(), &["branch", "--show-current"]).trim(),
            "main"
        );
    }

    #[test]
    fn checkout_rename_completes_the_switch_once_the_local_edit_clears() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_checkout_blockade(dir.path());
        let mut session = open_session(dir.path(), false);
        assert_checkout_blocked_both(&mut session);
        // The user reverts their own tracked edit in the editor between the refusal
        // and the 「改名」 click — only the untracked half is left in the way.
        write_file(dir.path(), "both.txt", "main version\n");

        let result = session
            .checkout_rename_and_switch("feature")
            .expect("rename and switch");
        assert_eq!(result.renamed.len(), 1);
        match &result.outcome {
            CheckoutOutcomeDto::Switched { snapshot, .. } => {
                assert_eq!(snapshot.head_branch.as_deref(), Some("feature"));
            }
            other => panic!("a cleared plan must switch, got {other:?}"),
        }
        assert_eq!(
            git_out(dir.path(), &["branch", "--show-current"]).trim(),
            "feature"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("feature.txt")).expect("read"),
            "feature owns this file\n",
            "the target's version lands under its own name"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("feature.txt.ai-git-conflict")).expect("read"),
            "mine, do not overwrite\n"
        );
    }

    #[test]
    fn checkout_rename_after_the_tree_cleared_switches_without_renaming() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_checkout_blockade(dir.path());
        let mut session = open_session(dir.path(), false);
        assert_checkout_blocked_both(&mut session);
        // Both blockers clear themselves (Explorer delete + editor revert) between
        // the dialog and the click. An empty rename is not an error — the verb the
        // user pressed is the switch, and it has to succeed.
        std::fs::remove_file(dir.path().join("feature.txt")).expect("clear blocker");
        write_file(dir.path(), "both.txt", "main version\n");

        let result = session
            .checkout_rename_and_switch("feature")
            .expect("retry");
        assert!(
            result.renamed.is_empty(),
            "nothing to move: got {:?}",
            result.renamed
        );
        assert!(
            matches!(result.outcome, CheckoutOutcomeDto::Switched { .. }),
            "got {:?}",
            result.outcome
        );
    }

    #[test]
    fn checkout_rename_with_no_free_name_refuses_with_the_checkout_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_checkout_blockade(dir.path());
        poison_rename_slots(dir.path(), "feature.txt");
        let listing = || {
            let mut names: Vec<String> = std::fs::read_dir(dir.path())
                .expect("read_dir")
                .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        let before = listing();
        let mut session = open_session(dir.path(), false);

        // The preview says so before the confirmation: stuck, nothing movable. The
        // button is not greyed — the no-room sentence names the files to free.
        let preview = session
            .checkout_rename_blockers("feature")
            .expect("preview");
        assert!(preview.movable_paths.is_empty());
        assert_eq!(preview.stuck_paths, vec!["feature.txt".to_string()]);

        let err = session
            .checkout_rename_and_switch("feature")
            .expect_err("no slot is free");
        // Code shared with the stash exit (identical situation), key not: the stash
        // sentence promises a still-listed stash entry that this flow never created.
        assert_eq!(err.code, crate::ports::E_STASH_RENAME_NO_ROOM);
        assert_eq!(err.message_key, "checkout.rename_no_room");
        assert_eq!(err.context.as_deref(), Some("feature.txt"));
        assert_eq!(listing(), before, "a refused rename moves nothing at all");
        assert_eq!(
            git_out(dir.path(), &["branch", "--show-current"]).trim(),
            "main"
        );
    }

    /// The ancestor shape on the checkout lane (mirrors the stash-side
    /// `a_rename_moves_the_blocker_and_never_the_entry_path`): `feature` tracks
    /// `sub/deep.txt`, and a *file* named `sub` squats where the directory has to
    /// be. The refusal names `sub/deep.txt`; the file that has to move is `sub`,
    /// because renaming a path that does not exist fails "Not a directory"
    /// (`.tmp/stashprobe-1212/out12c.log`).
    #[test]
    fn checkout_rename_moves_the_ancestor_squatting_on_the_entry_path() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        init_repo(dir);
        write_file(dir, "a.txt", "base\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        git_in(dir, &["checkout", "-q", "-b", "feature"]);
        write_file(dir, "sub/deep.txt", "feature owns this file\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "feature adds sub/deep.txt"]);
        git_in(dir, &["checkout", "-q", "main"]);
        std::fs::write(dir.join("sub"), "not a directory\n").expect("write blocker");

        let mut session = open_session(dir, false);
        let preview = session
            .checkout_rename_blockers("feature")
            .expect("preview");
        // Two lists answering different questions — this fixture is the proof they
        // are not the same list.
        assert_eq!(preview.paths, vec!["sub".to_string()]);
        let result = session
            .checkout_rename_and_switch("feature")
            .expect("rename and switch");
        assert_eq!(
            result
                .renamed
                .iter()
                .map(|r| (r.from.as_str(), r.to.as_str()))
                .collect::<Vec<_>>(),
            vec![("sub", "sub.ai-git-conflict")]
        );
        assert!(
            matches!(result.outcome, CheckoutOutcomeDto::Switched { .. }),
            "got {:?}",
            result.outcome
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("sub/deep.txt")).expect("read"),
            "feature owns this file\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("sub.ai-git-conflict")).expect("read"),
            "not a directory\n"
        );
    }

    #[test]
    fn checkout_rename_against_a_clean_target_is_a_plain_switch() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_checkout_blockade(dir.path());
        // `sibling` is main's own tip: no path is changed on the target, so nothing
        // blocks — the empty preview is the good news, not a missing answer.
        git_in(dir.path(), &["branch", "sibling"]);
        let mut session = open_session(dir.path(), false);
        let preview = session
            .checkout_rename_blockers("sibling")
            .expect("preview");
        assert_eq!(preview, crate::api::CheckoutRenameBlockersDto::default());

        let result = session
            .checkout_rename_and_switch("sibling")
            .expect("switch");
        assert!(result.renamed.is_empty());
        match &result.outcome {
            CheckoutOutcomeDto::Switched { snapshot, .. } => {
                assert_eq!(snapshot.head_branch.as_deref(), Some("sibling"));
            }
            other => panic!("got {other:?}"),
        }
        // The dirty work came along untouched: the switch was never about it.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("both.txt")).expect("read"),
            "my edit\n"
        );
    }

    /// A repository whose refusal is too big for the dialog's window: `MAX_BLOCKED_PATHS`
    /// locally modified tracked files named `a###.txt`, plus the two paths the over-cap
    /// tests hang off the end of the alphabet.
    ///
    /// The naming *is* the fixture. [`checkout::CheckoutPlan::cap`] sorts the **mixed**
    /// reasons by path and cuts at the cap, so every `a###` row fits and every `z-` row
    /// falls outside — in the way on disk, invisible in the list. A lane that decides from
    /// the window therefore behaves correctly on every small repository and wrongly on this
    /// one, which is the class of bug the three tests below pin.
    fn repo_with_over_cap_blockade(dir: &std::path::Path) {
        init_repo(dir);
        for index in 0..checkout::MAX_BLOCKED_PATHS {
            write_file(dir, &format!("a{index:03}.txt"), "main version\n");
        }
        write_file(dir, "z-staged.txt", "main version\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        git_in(dir, &["checkout", "-q", "-b", "feature"]);
        for index in 0..checkout::MAX_BLOCKED_PATHS {
            write_file(dir, &format!("a{index:03}.txt"), "feature version\n");
        }
        write_file(dir, "z-staged.txt", "feature version\n");
        write_file(dir, "z-untracked.txt", "feature owns this name\n");
        git_in(dir, &["add", "-A"]);
        git_in(
            dir,
            &[
                "commit",
                "-q",
                "-m",
                "feature rewrites the hundred and adds one",
            ],
        );
        git_in(dir, &["checkout", "-q", "main"]);
        for index in 0..checkout::MAX_BLOCKED_PATHS {
            write_file(dir, &format!("a{index:03}.txt"), "local edit\n");
        }
        // Untracked on main, tracked on the target → the `Untracked` row, sorted last.
        write_file(dir, "z-untracked.txt", "mine, do not overwrite\n");
    }

    /// The refusal this fixture must produce before any lane is worth running: truncated,
    /// with the window holding nothing but the `a###` half. An assertion about a lane on a
    /// tree that was never truncated proves nothing about truncation.
    fn assert_over_cap_refusal(session: &mut RepoSession) -> crate::api::CheckoutBlockedDto {
        match session
            .checkout_branch_smart("feature")
            .expect("smart checkout")
        {
            CheckoutOutcomeDto::Blocked { plan } => {
                assert!(plan.truncated, "the fixture must overflow the window");
                assert!(
                    plan.blocked
                        .iter()
                        .all(|row| row.reason == crate::api::BlockReasonDto::LocalChanges),
                    "the `z-` rows must really be outside the window — that is the trap"
                );
                plan
            }
            other => panic!("expected a truncated refusal, got {other:?}"),
        }
    }

    #[test]
    fn stash_lane_refuses_an_untracked_row_the_window_hides() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_over_cap_blockade(dir.path());
        let mut session = open_session(dir.path(), false);
        let plan = assert_over_cap_refusal(&mut session);
        // The refusal still says the untracked row exists even though it is not in the list.
        assert_eq!(plan.by_reason.untracked, 1);
        assert_eq!(plan.blocked_count, (checkout::MAX_BLOCKED_PATHS + 1) as u32);

        match session
            .checkout_branch_stashing("feature")
            .expect("stash attempt")
        {
            CheckoutOutcomeDto::Blocked { plan } => {
                assert_eq!(plan.by_reason.untracked, 1, "the reason survives the retry");
            }
            other => panic!(
                "parking an untracked collision is measured to marker-merge it and drop the \
                 entry (matrix32.log FF1/FF2), got {other:?}"
            ),
        }
        // Refusing is only useful if it keeps every byte: no entry, no switch, work intact.
        assert!(session.stash_list().expect("stash list").entries.is_empty());
        assert_eq!(
            session.snapshot().expect("snapshot").head_branch.as_deref(),
            Some("main")
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z-untracked.txt")).expect("read"),
            "mine, do not overwrite\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a000.txt")).expect("read"),
            "local edit\n"
        );
    }

    #[test]
    fn unstage_lane_clears_a_removal_the_window_hides() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_over_cap_blockade(dir.path());
        // 「停止跟踪」 on a name the target also rewrites → the `StagedRemoval` row, which is
        // the rarest of the three reasons and therefore the first one a busy worktree pushes
        // out of the window.
        git_in(dir.path(), &["rm", "--cached", "-q", "z-staged.txt"]);
        let mut session = open_session(dir.path(), false);
        let plan = assert_over_cap_refusal(&mut session);
        assert_eq!(plan.by_reason.staged_removal, 1);

        match session
            .checkout_branch_unstaging("feature")
            .expect("unstage attempt")
        {
            // The removal is unstaged; the hundred edits and the untracked file still refuse,
            // so a refusal is the honest answer. What matters is *which* refusal.
            CheckoutOutcomeDto::Blocked { plan } => {
                assert_eq!(
                    plan.by_reason.staged_removal, 0,
                    "the lane must clear the removal even though the dialog never listed it"
                );
            }
            other => panic!("the hundred local edits still block, got {other:?}"),
        }
        // The index says it too — the plan is a reading, and the write is the fact.
        assert_eq!(
            git_out(dir.path(), &["diff", "--cached", "--name-only"]),
            "",
            "`git rm --cached` must have been undone"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z-staged.txt")).expect("read"),
            "main version\n",
            "unstaging restores the index entry and never rewrites the file (matrix26.log CC1)"
        );
    }

    #[test]
    fn discard_lane_clears_the_rows_the_window_hides() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_over_cap_blockade(dir.path());
        let mut session = open_session(dir.path(), false);
        let plan = assert_over_cap_refusal(&mut session);
        assert_eq!(plan.by_reason.untracked, 1);

        // Discard is the verb whose promise is "give up the blocking work so the switch can
        // happen". Clearing only the first `MAX_BLOCKED_PATHS` rows breaks that promise
        // twice over: some work is destroyed and the switch still fails.
        match session
            .checkout_branch_discarding("feature")
            .expect("discard attempt")
        {
            CheckoutOutcomeDto::Switched { snapshot, .. } => {
                assert_eq!(snapshot.head_branch.as_deref(), Some("feature"));
            }
            other => panic!("discarding every blocker must let the switch through, got {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a000.txt")).expect("read"),
            "feature version\n",
            "the tracked half was restored"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("z-untracked.txt")).expect("read"),
            "feature owns this name\n",
            "the untracked row outside the window was cleared too"
        );
    }

    /// One commit plus one unstaged edit, so the repository answers **exactly one** change
    /// row (`1 .M`, priced 1+/1-) — the smallest change set that can distinguish a replay of
    /// a scan from a fresh scan, which is the whole subject of the tests below.
    fn repo_with_one_edit(dir: &std::path::Path) {
        init_repo(dir);
        write_file(dir, "a.txt", "one\ntwo\nthree\n");
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        write_file(dir, "a.txt", "one\nTWO\nthree\n");
    }

    /// The pull half of DESIGN.md 4.10 「事件只带 oid / 路径，UI 按需拉取」 replays the scan the
    /// notice counted. Three properties, one test each, because a pull implemented as
    /// [`RepoSession::snapshot`] would satisfy none of them and still look correct on screen:
    ///
    /// - it answers under **the generation the scan published** (a pull that minted a number
    ///   would outrank the notice the shell is still applying and make it discard that
    ///   notice's badge update as stale), and mints nothing on the way;
    /// - it returns **the rows of that scan**, not a fresher reading of the disk — the shell
    ///   has already painted the counters the notice carried, and rows that disagree with
    ///   them are the「同一问题两个答案」failure;
    /// - a parked tab, whose cache [`RepoSession::suspend`] released, gets a **real scan** —
    ///   the one re-read 4.7's 「切回先渲染快照再后台刷新」 promises, and the opposite of
    ///   answering the pull with the empty list the release left behind.
    #[test]
    fn fetch_snapshot_replays_the_generation_the_scan_published() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        // The fixture hands the session a generation cell starting at zero and no disk
        // cache, so the first scan is 1 by construction rather than by observation —
        // every generation compared below is stated relative to `scan.generation`.
        let mut session = open_session(dir.path(), false);
        let scan = session.snapshot().expect("first scan");
        assert_eq!(scan.generation, 1, "cold session, zero-seeded cell");
        assert_eq!(scan.status.total, 1, "fixture is exactly one row");
        assert_eq!(
            (
                scan.changes[0].additions,
                scan.changes[0].deletions,
                scan.changes.len()
            ),
            (Some(1), Some(1), 1),
            "the cached rows are the priced ones: attach_counts ran before publication"
        );

        let pulls = 3;
        for _ in 0..pulls {
            let pull = session.fetch_snapshot().expect("pull");
            assert_eq!(pull.generation, scan.generation);
            // Whole-DTO equality, not just the paths: the pulled rows must carry the same
            // prices and the same status totals the notice counted.
            assert_eq!(pull.changes, scan.changes);
            assert_eq!(pull.status, scan.status);
        }

        // Pulls are free of the counter, so the next scan is the number immediately after
        // the one it follows. Reads the pulls did not pay for would show up here as a gap.
        let after = session.snapshot().expect("second scan");
        assert_eq!(after.generation, scan.generation + 1);
    }

    #[test]
    fn fetch_snapshot_answers_the_rows_the_notice_counted_not_a_fresher_scan() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        let mut session = open_session(dir.path(), false);
        let scan = session.snapshot().expect("first scan");

        // A second edit lands between the notice and the pull answering it — precisely the
        // race the two halves of 4.10 have to survive, since the notice is emitted from the
        // scan and the pull arrives a round trip later.
        write_file(dir.path(), "b.txt", "brand new\n");

        let pull = session.fetch_snapshot().expect("pull");
        assert_eq!(pull.generation, scan.generation);
        assert_eq!(
            pull.status.total, scan.status.total,
            "a rescanning pull would answer 2 rows against the 1 the notice counted"
        );
        assert_eq!(pull.changes, scan.changes);

        // And the fresher state is not lost — it is the next scan's answer, which is what
        // the shell learns from the notice the edit itself produces.
        let after = session.snapshot().expect("second scan");
        assert_eq!(after.status.total, 2);
        assert!(after.generation > pull.generation);
    }

    #[test]
    fn fetch_snapshot_on_a_session_that_never_scanned_does_the_scan() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        // The state the open lane leaves behind after painting a skeleton: no change cache,
        // because nothing has been scanned. A pull must not read that as 「干净」.
        let mut session = open_session(dir.path(), false);
        let pull = session.fetch_snapshot().expect("cold pull");
        assert_eq!(pull.generation, 1, "the cold pull is the first scan");
        assert_eq!(pull.status.total, 1);
        // The scan it performed is now the cache, so a second pull is a replay.
        let again = session.fetch_snapshot().expect("warm pull");
        assert_eq!(again.generation, pull.generation);
        assert_eq!(again.changes, pull.changes);
    }

    #[test]
    fn a_parked_tab_pulls_the_real_scan_it_needs_on_reactivation() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        let mut session = open_session(dir.path(), false);
        let scan = session.snapshot().expect("first scan");

        session.suspend().expect("suspend");
        assert_eq!(session.state(), RepoSessionState::Suspended);
        write_file(dir.path(), "b.txt", "added while parked\n");

        // The gate is the released cache, not the lifecycle state: 4.7 「内存缓存释放」 took
        // the rows away, so the only honest answer is a scan — and it has to be *this* tab's
        // scan, since the rows it last painted describe a worktree that no longer exists.
        let wake = session.fetch_snapshot().expect("wake pull");
        assert_eq!(wake.generation, scan.generation + 1);
        assert_eq!(
            wake.status.total, 2,
            "the edit made while parked is in the answer"
        );

        // Resume, and the tab is warm again: the next pull — the one a second activation or
        // a stray notice would trigger — costs the replay, not a second scan.
        session.resume().expect("resume");
        let again = session.fetch_snapshot().expect("pull after resume");
        assert_eq!(again.generation, wake.generation);
        assert_eq!(again.changes, wake.changes);
    }

    // ---- commit-graph maintenance (DESIGN.md 4.5 「缺失时后台生成」) ----
    //
    // The arithmetic that decides *whether* to write is `domain::commitgraph`'s and is tested there
    // against the measured probe rows. What these tests own is the session's half of the split, the
    // part no pure test can cover: that the trigger is stateful in exactly two ways (bounded on
    // failure, spent on success), and that trust filters before anything is attempted.

    /// A session that has never run a graph-relevant walk must not be offered a write.
    ///
    /// This is the assertion that makes the other tests in this group meaningful: with no evidence
    /// the intent is `None`, so an assertion that "the bound stopped it" written without first
    /// establishing "the evidence started it" would pass whether or not the bound existed.
    #[test]
    fn a_repository_that_never_walked_is_never_offered_a_graph() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        let session = open_session(dir.path(), false);
        assert_eq!(
            session.commit_graph_intent(),
            None,
            "no walk has repaid the file, so the tick must not spawn for this repository"
        );
    }

    /// One walk past the published latency budget justifies the file, and the intent says which arm.
    #[test]
    fn a_walk_past_the_latency_budget_is_what_opens_the_door() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        let mut session = open_session(dir.path(), false);
        session.record_graph_walk_for_test(std::time::Duration::from_millis(400));
        assert_eq!(
            session.commit_graph_intent(),
            Some(crate::domain::commitgraph::WriteReason::BudgetExceeded),
            "400 ms is past COMMIT_GRAPH_TRIGGER_LATENCY, so the user is already outside 3's budget"
        );
    }

    /// Two refusals and the process stops asking for this repository.
    ///
    /// The bound is the whole reason a structural refusal — `core.commitGraph=false`, a read-only
    /// `.git` — does not become one spawn per minute per tab for the life of the session.
    #[test]
    fn the_retry_bound_stops_asking_after_two_refusals() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        let mut session = open_session(dir.path(), false);
        session.record_graph_walk_for_test(std::time::Duration::from_millis(400));

        session.note_graph_refusal();
        assert_eq!(
            session.commit_graph_intent(),
            Some(crate::domain::commitgraph::WriteReason::BudgetExceeded),
            "one failure may be transient (a `.lock` held by another `git gc` answers differently later)"
        );
        session.note_graph_refusal();
        assert_eq!(
            session.commit_graph_intent(),
            None,
            "the second failure confirms it is structural; a third attempt draws no new distinction"
        );
    }

    /// A successful write spends the evidence, so the next tick does not offer the file again.
    ///
    /// `WalkEvidence` only ever grows, so without spending, a repository with a perfectly healthy
    /// graph would be handed one spawn per minute until its tab closed. The write also has to be real
    /// here: the artefact is what the *next* open's audit of "is there a graph" would find.
    #[test]
    fn a_written_graph_spends_the_evidence_and_lands_on_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "one\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        let artefact = dir
            .path()
            .join(".git")
            .join("objects")
            .join("info")
            .join("commit-graph");
        assert!(
            !artefact.exists(),
            "the fixture must start without a graph or this test proves nothing"
        );

        let mut session = open_session(dir.path(), false);
        session.record_graph_walk_for_test(std::time::Duration::from_millis(400));
        let outcome = session.write_commit_graph().expect("lane answers");
        assert!(
            matches!(
                outcome,
                crate::ports::CommitGraphWrite::Written {
                    covered_commits: Some(1)
                }
            ),
            "one reachable commit, priced from the size law: {outcome:?}"
        );
        assert!(
            artefact.exists(),
            "the file the user is being given a graph for"
        );
        assert_eq!(
            session.commit_graph_intent(),
            None,
            "the walks that justified the file are history — the tick must not offer it again"
        );

        // And the lane's own state gate holds through the session: asked again with fresh evidence,
        // it reports the file rather than rewriting it.
        session.record_graph_walk_for_test(std::time::Duration::from_millis(400));
        assert_eq!(
            session.write_commit_graph().expect("second lane answer"),
            crate::ports::CommitGraphWrite::AlreadyPresent,
            "a graph that exists is never rewritten — staleness costs a full write and buys nothing"
        );
    }

    /// A repository whose owner switched commit-graph off is a refusal that counts, and the session
    /// reports it as an answer rather than an error.
    #[test]
    fn a_repository_configured_off_refuses_without_erroring() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        git_in(dir.path(), &["config", "core.commitGraph", "false"]);
        write_file(dir.path(), "a.txt", "one\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);

        let mut session = open_session(dir.path(), false);
        session.record_graph_walk_for_test(std::time::Duration::from_millis(400));
        assert_eq!(
            session.write_commit_graph().expect("a refusal is an answer"),
            crate::ports::CommitGraphWrite::Refused,
            "git exits 0 and writes nothing here; only the re-stat can tell that apart from success"
        );
        assert!(
            !dir.path()
                .join(".git")
                .join("objects")
                .join("info")
                .join("commit-graph")
                .exists(),
            "a refusal must not leave an artefact behind"
        );
        // Counted, because the tick would otherwise re-offer this spawn every minute forever.
        session.record_graph_walk_for_test(std::time::Duration::from_millis(400));
        session.note_graph_refusal();
        assert_eq!(session.commit_graph_intent(), None);
    }

    /// Trust gates the *background* spawn, and it is a filter that leaves the budget intact.
    ///
    /// Three rows because the decision has three cases and a single assertion would collapse them:
    /// an ordinary unaccepted repository is allowed (the audit answers, no banner involved), a
    /// repository with a real hook is not, and accepting it changes the answer without any write
    /// being attempted in between.
    #[test]
    fn maintenance_respects_the_gate_without_spending_the_budget() {
        let dir = tempfile::tempdir().expect("tempdir");
        repo_with_one_edit(dir.path());
        let clean = open_session_trusted(dir.path(), false, false);
        assert!(
            clean.graph_maintenance_trusted(),
            "an ordinary repository needs no acceptance for a maintenance spawn"
        );
        drop(clean);

        git_in(dir.path(), &["config", "core.pager", "less"]);
        let gated = open_session_trusted(dir.path(), false, false);
        assert!(
            !gated.graph_maintenance_trusted(),
            "`commit-graph write` reads repository config, so 2.10.4's gate applies to it too"
        );
        assert_eq!(
            gated.commit_graph_intent(),
            None,
            "being filtered must not consume a retry — the user has not been asked yet"
        );

        let mut accepted = gated;
        accepted.set_trusted(true);
        assert!(accepted.graph_maintenance_trusted());
    }

    /// DESIGN.md 5.5: an explicit revision scopes the file-history walk without
    /// changing the no-rev (HEAD) request, and an unknown revision is an error —
    /// never the same empty answer as "this file has no history here".
    #[test]
    fn file_history_rev_scopes_the_walk_and_unknown_rev_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        write_file(dir.path(), "a.txt", "base\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "base"]);
        let base = git_out(dir.path(), &["rev-parse", "HEAD"]);
        git_in(dir.path(), &["checkout", "-q", "-b", "feature"]);
        write_file(dir.path(), "a.txt", "feature\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "feature edit"]);
        let feature = git_out(dir.path(), &["rev-parse", "HEAD"]);
        git_in(dir.path(), &["checkout", "-q", "main"]);
        write_file(dir.path(), "a.txt", "main\n");
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "main edit"]);
        let main = git_out(dir.path(), &["rev-parse", "HEAD"]);

        for with_gix_primary in [false, true] {
            let session = open_session(dir.path(), with_gix_primary);
            let ids = |list: &CommitListDto| -> Vec<String> {
                list.commits
                    .iter()
                    .map(|commit| commit.id.clone())
                    .collect()
            };
            assert_eq!(
                ids(&session
                    .file_history("a.txt", None, 10)
                    .expect("head history")),
                vec![main.clone(), base.clone()],
                "no rev keeps the HEAD-scoped history (lane gix primary: {with_gix_primary})"
            );
            let scoped = session
                .file_history("a.txt", Some("refs/heads/feature"), 10)
                .expect("branch history");
            assert_eq!(ids(&scoped), vec![feature.clone(), base.clone()]);
            let by_oid = session
                .file_history("a.txt", Some(&feature), 10)
                .expect("oid history");
            assert_eq!(ids(&by_oid), vec![feature.clone(), base.clone()]);
            assert!(!by_oid.has_more);

            let error = session
                .file_history("a.txt", Some("refs/heads/no-such-branch"), 10)
                .expect_err("an unknown rev must not read as an empty history");
            assert_eq!(error.code, crate::ports::E_UNKNOWN_REVISION);
            assert_eq!(error.message_key, "revision.unknown");
        }
    }
}
