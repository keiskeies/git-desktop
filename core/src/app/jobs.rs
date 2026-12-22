//! Task center / job manager (DESIGN.md 2.9.8 / 4.12.3). Every long operation
//! registers a cancellable job with progress; the UI consumes snapshots of the
//! job list and per-job progress events.

use crate::api::advanced::{JobDto, JobStatusDto};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const MAX_RETAINED_JOBS: usize = 100;

/// Cooperative cancellation token carried by requests and jobs (4.12.3).
#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// The raw flag, for the layers below `app` that cannot name this type.
    ///
    /// [`crate::ports::GitSync::set_cancellation`] takes an `Arc<AtomicBool>` because
    /// `ports` sits under `app`; this is the one place the two representations meet. A
    /// clone shares the flag, so `JobManager::cancel` — which flips the manager's own
    /// copy — is seen by every lane that was handed this token.
    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0)
    }

    /// Checked at operation boundaries (libgit2 calls cannot be interrupted).
    pub fn check(&self) -> Result<(), Cancelled> {
        if self.is_cancelled() {
            Err(Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("{}", Cancelled::MESSAGE_KEY)]
pub struct Cancelled;

impl Cancelled {
    /// The one place this key is spelled. The job runner writes it as a finished job's
    /// `message_key` and [`Cancelled`] renders it as its own display text, and those two
    /// must agree or the task center shows a different sentence from the toast.
    pub const MESSAGE_KEY: &'static str = "job.cancelled";

    pub fn message_key(&self) -> &'static str {
        Self::MESSAGE_KEY
    }
}

/// The one spelling of "the user stopped this" as a wire error.
///
/// Why a conversion instead of a code per feature: a cancelled operation reaches the
/// renderer twice — through the job list (the runner writes
/// [`JobStatusDto::Cancelled`] with [`Cancelled::MESSAGE_KEY`]) and through the
/// command's own `Err` — and both have to carry the same sentence or the task center
/// and the failure toast disagree about what just happened.
///
/// The code repeats the key rather than naming a subsystem for the same reason the
/// router's app-layer errors do ([`super::router`]'s `commit_error`, `repo.restricted`):
/// no git spawn produces this, so there is no `E_*` port code for an event this program
/// caused itself.
///
/// Used by the few operations that need it. Most do not: [`super::session::RepoSession`]
/// callers whose child dies on its own get a real git failure, and the runner's status
/// is the only thing the user sees (that is clone's behaviour). The check matters where
/// the adapter *cannot* report a kill as such — see [`crate::adapters::cli`]'s
/// `run_spawn_cancellable`, which returns an ordinary output for a killed child, so a
/// scan interrupted mid-flight would otherwise be classified as an unreadable answer.
impl From<Cancelled> for crate::api::ApiError {
    fn from(_: Cancelled) -> Self {
        Self::new(Cancelled::MESSAGE_KEY, Cancelled::MESSAGE_KEY)
    }
}

#[derive(Clone, Debug)]
pub struct JobRecord {
    pub dto: JobDto,
    pub token: Cancellation,
}

/// Handed to a running operation by the job runner: the two things an operation can do
/// about its own job are say how far it got and notice that Stop was pressed.
///
/// A handle rather than loose `(id, &JobManager, &Cancellation)` arguments because both
/// are easy to use wrong in opposite directions — reporting progress against the wrong id
/// paints a different job's bar, and checking a token that is not this job's means the
/// Stop button stops nothing. One type makes both a type error.
///
/// `progress` is intentionally not required: an operation whose port cannot report a
/// fraction (a single `git push`) leaves the bar indeterminate, which is the honest
/// rendering; the task center shows the running state without a percentage.
pub struct JobHandle {
    manager: JobManager,
    id: u64,
    token: Cancellation,
    publish: Arc<dyn Fn(&JobDto) + Send + Sync>,
}

impl std::fmt::Debug for JobHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobHandle")
            .field("id", &self.id)
            .field("cancelled", &self.token.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl JobHandle {
    pub(crate) fn new(
        manager: JobManager,
        id: u64,
        token: Cancellation,
        publish: Arc<dyn Fn(&JobDto) + Send + Sync>,
    ) -> Self {
        Self {
            manager,
            id,
            token,
            publish,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// The flag to install on the lane that is about to run (see
    /// [`crate::ports::GitSync::set_cancellation`]).
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.token.flag()
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    /// Checked at operation boundaries: between remotes, between roots, before the next
    /// page of a log walk. libgit2 calls cannot be interrupted, so the boundary is where
    /// the stop actually lands (DESIGN.md 4.12.3).
    pub fn check(&self) -> Result<(), Cancelled> {
        self.token.check()
    }

    /// `fraction` is 0..=1; the manager clamps it. Remotes-fetched-of-total, roots
    /// visited, hunks resolved — any monotone count the port exposes.
    ///
    /// The update is published immediately rather than on the next read: a "Fetch all"
    /// that stalls on the third of five remotes is exactly the case the progress line
    /// exists for, and a bar that only moves when the operation finishes says nothing
    /// about the stall.
    pub fn progress(&self, fraction: f32) {
        self.manager.progress(self.id, fraction);
        self.publish_now();
    }

    /// Re-reads the stored job and pushes it to the sink. Used by both `progress` and the
    /// runner's terminal write so the two paths cannot drift apart.
    fn publish_now(&self) {
        if let Some(dto) = self.manager.get(self.id) {
            (self.publish)(&dto);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct JobManager {
    next: Arc<AtomicU64>,
    jobs: Arc<Mutex<BTreeMap<u64, JobRecord>>>,
}

impl JobManager {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        repo_id: Option<String>,
        kind: impl Into<String>,
        title_key: impl Into<String>,
        cancellable: bool,
        now_ms: i64,
    ) -> JobRecord {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let record = JobRecord {
            dto: JobDto {
                id,
                repo_id,
                kind: kind.into(),
                title_key: title_key.into(),
                status: JobStatusDto::Running,
                progress: None,
                message_key: None,
                started_at_ms: now_ms,
                finished_at_ms: None,
                cancellable,
            },
            token: Cancellation::new(),
        };
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.insert(id, record.clone());
            prune(&mut jobs);
        }
        record
    }

    pub fn progress(&self, id: u64, fraction: f32) {
        if let Ok(mut jobs) = self.jobs.lock() {
            if let Some(job) = jobs.get_mut(&id) {
                job.dto.progress = Some(fraction.clamp(0.0, 1.0));
            }
        }
    }

    pub fn finish(&self, id: u64, status: JobStatusDto, message_key: Option<&str>, now_ms: i64) {
        if let Ok(mut jobs) = self.jobs.lock() {
            if let Some(job) = jobs.get_mut(&id) {
                job.dto.status = status;
                job.dto.message_key = message_key.map(str::to_string);
                job.dto.finished_at_ms = Some(now_ms);
                if matches!(
                    job.dto.status,
                    JobStatusDto::Succeeded | JobStatusDto::Failed | JobStatusDto::Cancelled
                ) {
                    job.dto.progress = Some(1.0);
                }
            }
        }
    }

    /// Returns false for unknown or already-finished jobs.
    pub fn cancel(&self, id: u64) -> bool {
        if let Ok(mut jobs) = self.jobs.lock() {
            if let Some(job) = jobs.get_mut(&id) {
                if job.dto.cancellable
                    && matches!(job.dto.status, JobStatusDto::Queued | JobStatusDto::Running)
                {
                    job.token.cancel();
                    job.dto.status = JobStatusDto::Cancelled;
                    return true;
                }
            }
        }
        false
    }

    pub fn token(&self, id: u64) -> Option<Cancellation> {
        self.jobs.lock().ok()?.get(&id).map(|job| job.token.clone())
    }

    /// Cancels every cancellable queued/running job of `repo_id` whose kind passes
    /// `interruptible`, returning the flipped jobs — already carrying the `Cancelled` status,
    /// so a caller that wants to say what it stopped does not need a second lookup.
    ///
    /// Same per-job predicate as [`Self::cancel`] — including the `cancellable` gate — so a
    /// batch flip can never claim control a job was never given (2.13.1 「no control without
    /// effect」: an auto-fetch tick has no Stop button and is left alone).
    ///
    /// Only the token and the stored status change here; each job's own worker still performs
    /// the terminal `JobProgress` emit when it notices the flag (see `run_job`), so a batch
    /// cancel cannot report a state the operation has not actually reached.
    fn cancel_repo_where(
        &self,
        repo_id: &str,
        interruptible: impl Fn(&str) -> bool,
    ) -> Vec<JobDto> {
        let mut flipped = Vec::new();
        if let Ok(mut jobs) = self.jobs.lock() {
            for record in jobs.values_mut() {
                let live = matches!(
                    record.dto.status,
                    JobStatusDto::Queued | JobStatusDto::Running
                );
                if record.dto.cancellable
                    && live
                    && record.dto.repo_id.as_deref() == Some(repo_id)
                    && interruptible(&record.dto.kind)
                {
                    record.token.cancel();
                    record.dto.status = JobStatusDto::Cancelled;
                    flipped.push(record.dto.clone());
                }
            }
        }
        flipped
    }

    /// DESIGN.md 4.10 「关闭标签时…批量取消」. Closing the tab means the user has
    /// disowned every operation on that repository, so anything the Stop button could
    /// lawfully stop is stopped — including the mutating kinds, whose partial result the
    /// user has just chosen not to wait for.
    pub fn cancel_repo(&self, repo_id: &str) -> Vec<JobDto> {
        self.cancel_repo_where(repo_id, |_| true)
    }

    /// DESIGN.md 4.2 「切换分支时能取消正在跑的 status」, narrowed to the kinds a branch
    /// switch may interrupt. A checkout is not an abandonment of the repository — the user has
    /// asked for a different view of the same project — so it may only stop work whose
    /// interruption is *idempotent*: killing it leaves nothing a later `git` invocation reports
    /// as inconsistent. See [`interruptible_on_checkout`] for the per-kind test.
    pub fn cancel_repo_reads(&self, repo_id: &str) -> Vec<JobDto> {
        self.cancel_repo_where(repo_id, interruptible_on_checkout)
    }

    pub fn get(&self, id: u64) -> Option<JobDto> {
        self.jobs.lock().ok()?.get(&id).map(|job| job.dto.clone())
    }

    /// Newest first, as the task center lists them.
    pub fn list(&self) -> Vec<JobDto> {
        match self.jobs.lock() {
            Ok(jobs) => jobs.values().rev().map(|job| job.dto.clone()).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn active_count(&self) -> usize {
        match self.jobs.lock() {
            Ok(jobs) => jobs
                .values()
                .filter(|job| {
                    matches!(job.dto.status, JobStatusDto::Queued | JobStatusDto::Running)
                })
                .count(),
            Err(_) => 0,
        }
    }
}

fn prune(jobs: &mut BTreeMap<u64, JobRecord>) {
    while jobs.len() > MAX_RETAINED_JOBS {
        let oldest = jobs.keys().next().copied();
        match oldest {
            Some(id) => {
                jobs.remove(&id);
            }
            None => break,
        }
    }
}

/// Whether a branch switch may interrupt a running job of this kind — the narrow half of
/// DESIGN.md 4.10 「切换分支…批量取消」, where "batch" cannot mean "everything cancellable".
///
/// The kinds are the `kind` arguments passed to `run_job` (`router.rs`): `fsck`, `fetch`,
/// `submodule-update`, `lfs-fetch`, `lfs-pull`, `lfs-push`, `pull`, `push`, `push-tag`,
/// `delete-remote-branch`, `update`; `clone` carries no `repo_id` and so is never reached.
/// Two tests decide each one: does it block the checkout at all (both executors are named in
/// `blocking.rs`: the mutation pool is *two* threads, so a second long write really does queue
/// the branch switch behind it), and is killing it idempotent — does the next `git` invocation
/// see a repository that is merely stale rather than inconsistent?
///
/// - `fetch` — yes, and it is the case the clause is about. `run_spawn_inner` kills the child
///   and reaps it, and git writes a fetched pack into a temporary object directory that is
///   migrated only on success, so an interrupted fetch leaves refs where they were. It is also
///   the kind most likely to be running when a branch is clicked, because auto-fetch puts one
///   on the mutation pool without the user asking.
/// - `fsck` — yes: a verification pass reads and reports, and `session.fsck` writes nothing.
/// - `push` / `push-tag` / `delete-remote-branch` — no. A push can move several refs, so a
///   kill can land between two of them and leave the remote half-updated; that is a remote
///   state the user did not ask for and cannot see from a branch click.
/// - `pull` / `update` — no. Both merge, and a kill between the fetch and the merge's
///   completion is the one thing that turns a branch click into a mid-merge worktree.
/// - `lfs-*` / `submodule-update` — no, on the same grounds and without a measurement to
///   overturn it: neither has been shown here to survive a kill cleanly, and an unproven kind
///   is left running rather than optimistically killed.
///
/// Unknown kinds fall through to `false` on purpose. A kind added later is not interrupted by
/// a branch switch until someone has answered the idempotence question for it, which keeps the
/// default equal to today's behaviour (nothing is cancelled) instead of inventing a new risk.
fn interruptible_on_checkout(kind: &str) -> bool {
    matches!(kind, "fetch" | "fsck")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_progress_finish_lifecycle() {
        let manager = JobManager::new();
        let job = manager.start(Some("repo".into()), "fetch", "job.fetch", true, 1_000);
        assert_eq!(job.dto.status, JobStatusDto::Running);
        manager.progress(job.dto.id, 0.4);
        assert_eq!(manager.get(job.dto.id).unwrap().progress, Some(0.4));
        manager.finish(job.dto.id, JobStatusDto::Succeeded, None, 2_000);
        let dto = manager.get(job.dto.id).unwrap();
        assert_eq!(dto.status, JobStatusDto::Succeeded);
        assert_eq!(dto.progress, Some(1.0));
        assert_eq!(dto.finished_at_ms, Some(2_000));
        assert_eq!(manager.active_count(), 0);
    }

    #[test]
    fn cancel_sets_token_and_is_idempotent() {
        let manager = JobManager::new();
        let job = manager.start(None, "clone", "job.clone", true, 0);
        let token = manager.token(job.dto.id).unwrap();
        assert!(manager.cancel(job.dto.id));
        assert!(token.is_cancelled());
        assert_eq!(token.check(), Err(Cancelled));
        assert!(!manager.cancel(job.dto.id));
    }

    #[test]
    fn non_cancellable_jobs_ignore_cancel() {
        let manager = JobManager::new();
        let job = manager.start(None, "commit", "job.commit", false, 0);
        assert!(!manager.cancel(job.dto.id));
        assert!(!manager.token(job.dto.id).unwrap().is_cancelled());
    }

    #[test]
    fn finished_jobs_cannot_be_cancelled() {
        let manager = JobManager::new();
        let job = manager.start(None, "push", "job.push", true, 0);
        manager.finish(job.dto.id, JobStatusDto::Failed, Some("push.failed"), 1);
        assert!(!manager.cancel(job.dto.id));
    }

    #[test]
    fn list_is_newest_first_and_pruned() {
        let manager = JobManager::new();
        for index in 0..(MAX_RETAINED_JOBS + 5) {
            manager.start(None, "op", "job.op", false, index as i64);
        }
        let list = manager.list();
        assert_eq!(list.len(), MAX_RETAINED_JOBS);
        assert_eq!(list[0].started_at_ms, (MAX_RETAINED_JOBS + 4) as i64);
        assert!(manager.get(1).is_none());
    }

    #[test]
    fn progress_is_clamped() {
        let manager = JobManager::new();
        let job = manager.start(None, "pull", "job.pull", true, 0);
        manager.progress(job.dto.id, 9.0);
        assert_eq!(manager.get(job.dto.id).unwrap().progress, Some(1.0));
        manager.progress(job.dto.id, -1.0);
        assert_eq!(manager.get(job.dto.id).unwrap().progress, Some(0.0));
    }

    #[test]
    fn a_flag_taken_before_cancel_sees_the_manager_flip_it() {
        // The Stop-bridge invariant: `set_cancellation` holds the raw
        // `Arc<AtomicBool>` a lane captured *before* its spawn started (ports
        // cannot name `Cancellation`), and `JobManager::cancel` flips the
        // manager's own token copy. The Arc inside `flag()` is the one place the
        // two representations meet, so the lane-held raw flag must read true
        // after the manager cancels — otherwise Stop never reaches an in-flight
        // spawn.
        let manager = JobManager::new();
        let job = manager.start(None, "fetch", "job.fetch", true, 0);
        // Handed to the lane at spawn time, i.e. taken before the cancel exists.
        let lane_flag = manager.token(job.dto.id).unwrap().flag();
        assert!(!lane_flag.load(Ordering::SeqCst));
        assert!(manager.cancel(job.dto.id));
        assert!(
            lane_flag.load(Ordering::SeqCst),
            "the raw flag the adapter holds must alias the manager's token"
        );
        // And the token route agrees, so no second source of truth appears.
        assert!(manager.token(job.dto.id).unwrap().is_cancelled());
    }

    /// Seeds one manager with the shapes a batch cancel has to tell apart.
    fn seeded() -> (JobManager, Vec<JobRecord>) {
        let manager = JobManager::new();
        let records = vec![
            manager.start(Some("a".into()), "fetch", "job.fetch", true, 0),
            manager.start(Some("a".into()), "push", "job.push", true, 1),
            manager.start(Some("a".into()), "fsck", "job.fsck", true, 2),
            // A scheduler tick: cancellable=false is the engine saying it has no Stop
            // affordance, which a batch must respect as strictly as the button does.
            manager.start(Some("a".into()), "fetch", "job.auto_fetch", false, 3),
            // Same kind, different repository — the batch must not cross tabs.
            manager.start(Some("b".into()), "fetch", "job.fetch", true, 4),
            // Repository-less (clone): nothing about closing tab A disowns it.
            manager.start(None, "clone", "job.clone", true, 5),
        ];
        (manager, records)
    }

    #[test]
    fn closing_a_repository_cancels_its_own_live_cancellable_jobs_only() {
        let (manager, records) = seeded();
        let flipped = manager.cancel_repo("a");
        let ids: Vec<u64> = flipped.iter().map(|job| job.id).collect();
        assert_eq!(
            ids,
            vec![records[0].dto.id, records[1].dto.id, records[2].dto.id],
            "a close disowns repo a's work, but not the tick, not repo b, not the clone"
        );
        // The answer describes what actually happened rather than echoing the request.
        assert!(flipped
            .iter()
            .all(|job| job.status == JobStatusDto::Cancelled));
        // And the stop reaches the in-flight spawn, not just the row.
        assert!(manager.token(records[1].dto.id).unwrap().is_cancelled());
        assert!(!manager.token(records[3].dto.id).unwrap().is_cancelled());
        assert!(!manager.token(records[4].dto.id).unwrap().is_cancelled());
        assert!(!manager.token(records[5].dto.id).unwrap().is_cancelled());
    }

    #[test]
    fn a_branch_switch_cancels_only_the_idempotent_kinds() {
        let (manager, records) = seeded();
        let flipped = manager.cancel_repo_reads("a");
        let kinds: Vec<&str> = flipped.iter().map(|job| job.kind.as_str()).collect();
        assert_eq!(
            kinds,
            vec!["fetch", "fsck"],
            "killing a push because a branch was clicked can leave the remote half-updated"
        );
        assert!(!manager.token(records[1].dto.id).unwrap().is_cancelled());
        // The tick is protected twice over: by the kind gate and by `cancellable`.
        assert!(!manager.token(records[3].dto.id).unwrap().is_cancelled());
    }

    #[test]
    fn an_unlisted_kind_is_never_interrupted_by_a_branch_switch() {
        // Forward-compatibility in the safe direction: a kind added later keeps running on a
        // checkout until someone answers the idempotence question for it. If this test fails
        // because the default flipped, somebody turned a branch click into a kill request for
        // an unexamined operation.
        let manager = JobManager::new();
        let future = manager.start(Some("a".into()), "some-new-write", "job.future", true, 0);
        assert!(manager.cancel_repo_reads("a").is_empty());
        assert!(!manager.token(future.dto.id).unwrap().is_cancelled());
        // The close half needs no such gate: disowning the repository is the authorisation.
        assert_eq!(manager.cancel_repo("a").len(), 1);
    }

    #[test]
    fn a_finished_job_is_not_revived_by_a_batch_cancel() {
        let (manager, records) = seeded();
        manager.finish(records[0].dto.id, JobStatusDto::Succeeded, None, 9);
        let flipped = manager.cancel_repo("a");
        assert!(!flipped.iter().any(|job| job.id == records[0].dto.id));
        // A job that already reported success must not be rewritten to Cancelled by a later
        // close — that would tell the user their fetch was stopped when it wasn't.
        assert_eq!(
            manager.get(records[0].dto.id).unwrap().status,
            JobStatusDto::Succeeded
        );
    }

    #[test]
    fn an_unknown_repository_flips_nothing() {
        let (manager, _) = seeded();
        assert!(manager.cancel_repo("never-opened").is_empty());
        assert!(manager.cancel_repo_reads("never-opened").is_empty());
    }
}
