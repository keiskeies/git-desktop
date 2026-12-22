//! Interactive-rebase undo lane (DESIGN.md 2.9.4), end-to-end through the router.
//!
//! Companion to the `Rb*` rig in `app_router.rs`; kept self-contained on purpose
//! so this integration target compiles independently. The fake engine mirrors the
//! measurements in `.tmp/rebaseundo/probe.log` (git 2.56.0.windows.2):
//! * a rebase that completes in one call moves the checked-out branch and HEAD;
//! * a conflict stop detaches HEAD at the first upstream commit, leaves the
//!   branch ref alone, and raises the sequencer flags (still `Ok(())`);
//! * an abort restores the pre-start refs exactly.
//!
//! What is pinned here is the router's honesty contract around those shapes:
//! record only what a restart could actually restore, refuse to undo into a live
//! sequencer, and drop the parked snapshot when the session dies.

use git_core::api::advanced::{UndoEligibilityDto, UndoRecordDto};
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, SyncFactory, WriteFactory};
use git_core::domain::change::Change;
use git_core::domain::commit::{CommitRequest, Signature};
use git_core::domain::ids::{Oid, RepoPath};
use git_core::domain::ignore::{IgnoreTarget, RulePattern};
use git_core::domain::logwalk::CommitMeta;
use git_core::domain::rollback::RollbackRequest;
use git_core::domain::state::GitOpFlags;
use git_core::ports::{
    GitError, GitRead, GitSync, GitWrite, HeadInfo, ModuleRootDetector, PushOutcome, PushReport,
    RefCategory, RefInfo,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn oid(n: u8) -> Oid {
    Oid::from_bytes([n; 20])
}

fn meta(id: Oid, time: i64, parents: Vec<Oid>, summary: &str) -> CommitMeta {
    CommitMeta {
        id,
        parents,
        time,
        summary: summary.into(),
        body: String::new(),
        author_name: "Tester".into(),
        author_email: "tester@example.com".into(),
        author_time: time,
        committer_name: "Tester".into(),
        committer_email: "tester@example.com".into(),
        committer_time: time,
    }
}

/// The tip every completing fake rebase lands on; the upstream it lands onto is `oid(3)`.
const TIP: u8 = 9;
const UPSTREAM: u8 = 3;

/// The ref state captured when a fake rebase starts, so the abort lanes can restore
/// it verbatim (probe case 2c: the branch ref comes back exactly). Named fields rather
/// than a bare tuple because a 4-tuple hides which of HEAD, branch, detachedness and
/// the main-ref target goes back where — the whole point of the snapshot.
/// `rebase_undo.rs` and `app_router.rs` are separate test binaries, so each declares
/// its own identical copy.
#[derive(Clone)]
struct PreStartRefs {
    /// The HEAD commit when the rebase started.
    head: Option<Oid>,
    /// The checked-out branch when the rebase started (`None` when HEAD was detached).
    branch: Option<String>,
    /// Whether HEAD was detached when the rebase started.
    detached: bool,
    /// Where `refs/heads/main` pointed (`None` when the ref was absent).
    main_target: Option<Oid>,
}

#[derive(Clone)]
struct State {
    head: Option<Oid>,
    branch: Option<String>,
    detached: bool,
    refs: Vec<RefInfo>,
    commits: BTreeMap<Oid, CommitMeta>,
    /// The single signal `operation_running` — and through it the whole rebase
    /// guard — reads (`GitRead::operation_flags` -> `GitOpStateDto::blocked`).
    flags: GitOpFlags,
    /// True makes the sequencer stop on a conflict instead of completing.
    paused: bool,
    calls: Vec<&'static str>,
    /// Pre-start ref state, restored verbatim by the abort lanes.
    pre: Option<PreStartRefs>,
}

impl Default for State {
    fn default() -> Self {
        let mut state = Self {
            head: Some(oid(2)),
            branch: Some("main".into()),
            detached: false,
            refs: vec![RefInfo {
                name: "refs/heads/main".into(),
                target: oid(2),
                category: RefCategory::LocalBranch,
            }],
            commits: BTreeMap::new(),
            flags: GitOpFlags::default(),
            paused: false,
            calls: Vec::new(),
            pre: None,
        };
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "base"));
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![oid(1)], "main tip"));
        state
            .commits
            .insert(oid(3), meta(oid(3), 150, vec![oid(1)], "upstream"));
        state
    }
}

impl State {
    fn finish(&mut self) {
        self.flags = GitOpFlags::default();
        let tip = oid(TIP);
        self.commits
            .insert(tip, meta(tip, 900, vec![oid(2)], "rebased tip"));
        if let Some(reference) = self
            .refs
            .iter_mut()
            .find(|reference| reference.name == "refs/heads/main")
        {
            reference.target = tip;
        }
        self.head = Some(tip);
        self.branch = Some("main".into());
        self.detached = false;
    }

    fn restore(&mut self) {
        self.flags = GitOpFlags::default();
        if let Some(PreStartRefs {
            head,
            branch,
            detached,
            main_target,
        }) = self.pre.clone()
        {
            self.head = head;
            self.branch = branch;
            self.detached = detached;
            if let Some(target) = main_target {
                if let Some(reference) = self
                    .refs
                    .iter_mut()
                    .find(|reference| reference.name == "refs/heads/main")
                {
                    reference.target = target;
                }
            }
        }
    }
}

struct FakeRead {
    state: Arc<Mutex<State>>,
}

impl GitRead for FakeRead {
    fn head(&self) -> Result<Option<HeadInfo>, GitError> {
        let state = self.state.lock().unwrap();
        Ok(state.head.map(|id| HeadInfo {
            id,
            branch: state.branch.clone(),
            detached: state.detached,
        }))
    }

    fn refs(&self) -> Result<Vec<RefInfo>, GitError> {
        Ok(self.state.lock().unwrap().refs.clone())
    }

    fn status(&self) -> Result<Vec<Change>, GitError> {
        Ok(Vec::new())
    }

    fn log(&self, start: Option<Oid>, limit: usize) -> Result<Vec<CommitMeta>, GitError> {
        let state = self.state.lock().unwrap();
        let mut out = Vec::new();
        let mut cursor = start.or(state.head);
        while let Some(id) = cursor {
            let Some(commit) = state.commits.get(&id) else {
                break;
            };
            out.push(commit.clone());
            if out.len() >= limit {
                break;
            }
            cursor = commit.parents.first().copied();
        }
        Ok(out)
    }

    /// Deliberately an `Ok` answer: the trait default (`not_implemented`) makes
    /// `operation_running` fall back to `false` and silently disable the guard.
    fn operation_flags(&self) -> Result<GitOpFlags, GitError> {
        Ok(self.state.lock().unwrap().flags)
    }

    /// Unrestricted: the audit fallback for an unimplemented lane reads
    /// *restricted* and would refuse every write lane with `repo.restricted`.
    fn trust_report(&self) -> Result<git_core::domain::trust::TrustReport, GitError> {
        Ok(git_core::domain::trust::TrustReport::default())
    }
}

struct FakeWrite {
    state: Arc<Mutex<State>>,
}

impl GitWrite for FakeWrite {
    fn staged_changes(&self) -> Result<Vec<Change>, GitError> {
        Ok(Vec::new())
    }

    fn identity(&self) -> Result<Signature, GitError> {
        Ok(Signature::new(
            "Tester",
            "tester@example.com",
            1_700_000_000,
            0,
        ))
    }

    fn head_message(&self) -> Result<Option<String>, GitError> {
        let state = self.state.lock().unwrap();
        Ok(state
            .head
            .and_then(|id| state.commits.get(&id))
            .map(|commit| commit.full_message()))
    }

    fn commit_paths(
        &mut self,
        _request: &CommitRequest,
        _author: &Signature,
        _committer: &Signature,
    ) -> Result<Oid, GitError> {
        Ok(self.state.lock().unwrap().head.unwrap_or(oid(2)))
    }

    fn stage_worktree(&mut self, _paths: &[RepoPath]) -> Result<(), GitError> {
        Ok(())
    }

    fn reset_paths(&mut self, _paths: &[RepoPath]) -> Result<(), GitError> {
        Ok(())
    }

    fn checkout(&mut self, target: Oid) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.head = Some(target);
        state.branch = None;
        state.detached = true;
        Ok(())
    }

    fn checkout_branch(&mut self, name: &str) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        let target = state
            .refs
            .iter()
            .find(|reference| reference.name == format!("refs/heads/{name}"))
            .map(|reference| reference.target);
        state.branch = Some(name.to_string());
        state.detached = false;
        if let Some(target) = target {
            state.head = Some(target);
        }
        Ok(())
    }

    fn rollback_paths(&mut self, _request: &RollbackRequest) -> Result<(), GitError> {
        Ok(())
    }

    fn add_to_ignore(
        &mut self,
        _patterns: &[RulePattern],
        _target: IgnoreTarget,
    ) -> Result<(), GitError> {
        Ok(())
    }

    fn save_ignore_body(
        &mut self,
        _address: &git_core::domain::ignore::IgnoreAddress,
        _body: &[u8],
        _expected_token: Option<&str>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("FakeWrite::save_ignore_body"))
    }

    fn delete_untracked(&mut self, _paths: &[RepoPath]) -> Result<(), GitError> {
        Ok(())
    }

    fn rename_worktree_paths(&mut self, _moves: &[(RepoPath, RepoPath)]) -> Result<(), GitError> {
        Err(GitError::not_implemented(
            "FakeWrite::rename_worktree_paths",
        ))
    }

    fn set_branch_target(&mut self, name: &str, target: Oid) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        if let Some(reference) = state
            .refs
            .iter_mut()
            .find(|reference| reference.name == format!("refs/heads/{name}"))
        {
            reference.target = target;
        }
        if state.branch.as_deref() == Some(name) {
            state.head = Some(target);
        }
        Ok(())
    }

    fn rebase_onto(
        &mut self,
        upstream: Oid,
        _new_base: Option<Oid>,
        _todo: Option<&str>,
    ) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("onto");
        let main_target = state
            .refs
            .iter()
            .find(|reference| reference.name == "refs/heads/main")
            .map(|reference| reference.target);
        state.pre = Some(PreStartRefs {
            head: state.head,
            branch: state.branch.clone(),
            detached: state.detached,
            main_target,
        });
        if state.paused {
            // Probe case 2: detached HEAD at the first upstream commit, branch
            // ref untouched, sequencer up. A conflict stop is still `Ok(())`.
            state.flags.rebase_merge = true;
            state.flags.unmerged_paths = true;
            state.head = Some(upstream);
            state.branch = None;
            state.detached = true;
        } else {
            state.finish();
        }
        Ok(())
    }

    fn rebase_continue(&mut self) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("continue");
        if state.flags.rebase_merge {
            state.finish();
        }
        Ok(())
    }

    fn rebase_skip(&mut self) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("skip");
        if state.flags.rebase_merge {
            state.finish();
        }
        Ok(())
    }

    fn rebase_abort(&mut self) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("abort");
        state.restore();
        Ok(())
    }
}

struct FakeSync;

impl GitSync for FakeSync {
    fn push(
        &mut self,
        _branch: &str,
        _remote: Option<&str>,
        _set_upstream: bool,
    ) -> Result<PushReport, GitError> {
        Ok(PushReport {
            outcome: PushOutcome::Pushed,
            upstream: None,
        })
    }
}

struct FakeDetector;

impl ModuleRootDetector for FakeDetector {
    fn detect(&self, _root: &Path) -> Result<Vec<RepoPath>, GitError> {
        Ok(Vec::new())
    }
}

struct Harness {
    router: Arc<RepoRouter>,
    state: Arc<Mutex<State>>,
    dir: tempfile::TempDir,
}

/// `state_dir` is deliberately the parent of the repository directory, not the
/// repository itself — two routers over one `state_dir` share one `oplog.jsonl`,
/// which is how the restart test simulates an application relaunch.
fn harness() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(Mutex::new(State::default()));
    let router = Arc::new(router(&state, &dir.path().join("state")));
    Harness { router, state, dir }
}

fn router(state: &Arc<Mutex<State>>, state_dir: &Path) -> RepoRouter {
    let read_state = state.clone();
    let write_state = state.clone();
    let read: ReadFactory = Arc::new(move |_| {
        Ok(Box::new(FakeRead {
            state: read_state.clone(),
        }))
    });
    let write: WriteFactory = Arc::new(move |_| {
        Ok(Box::new(FakeWrite {
            state: write_state.clone(),
        }))
    });
    let sync: SyncFactory = Arc::new(move |_| Ok(Box::new(FakeSync)));
    let detector: DetectorFactory = Arc::new(|| Box::new(FakeDetector));
    RepoRouter::new(read, write, sync, detector).with_oplog_dir(state_dir.to_path_buf())
}

fn repo_id(h: &Harness) -> String {
    h.router
        .open(h.dir.path().to_str().unwrap())
        .unwrap()
        .repo_id
}

fn rebase_records(h: &Harness, id: &str) -> Vec<UndoRecordDto> {
    h.router
        .undo_history(id, 50)
        .unwrap()
        .records
        .into_iter()
        .filter(|record| record.kind == "rebase")
        .collect()
}

/// Park the engine mid-rebase and open the repo: every pause test starts here.
fn pause(h: &Harness) -> String {
    h.state.lock().unwrap().paused = true;
    let id = repo_id(h);
    h.router
        .start_rebase(&id, &oid(UPSTREAM).to_hex(), None, None)
        .unwrap();
    id
}

#[test]
fn full_round_trip_pause_continue_undo_restores_the_branch() {
    let h = harness();
    let id = pause(&h);
    assert!(
        rebase_records(&h, &id).is_empty(),
        "a pause records nothing"
    );

    h.router.rebase_continue(&id).unwrap();
    let records = rebase_records(&h, &id);
    assert_eq!(records.len(), 1);
    let want = git_core::app::oplog::summary_oid(&oid(UPSTREAM).to_hex());
    assert_eq!(records[0].summary.as_deref(), Some(want.as_str()));
    assert_eq!(
        records[0].summary.as_deref().unwrap().chars().count(),
        git_core::app::oplog::UNDO_SUMMARY_HASH_LEN
    );

    // Undo now: the branch and HEAD are back at the recorded `before`, and the
    // consumed record leaves the history empty.
    let snapshot = h.router.undo_last(&id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(oid(2).to_hex().as_str()));
    assert_eq!(snapshot.head_branch.as_deref(), Some("main"));
    assert!(!snapshot.detached);
    assert!(h.router.undo_history(&id, 50).unwrap().records.is_empty());
    let error = h.router.undo_last(&id).unwrap_err();
    assert_eq!(error.code, "undo.nothing");
}

#[test]
fn abort_leaves_the_ledger_empty_end_to_end() {
    // The honesty principle: git restored everything, so there is nothing a
    // restart could restore either — no record, and the button has nothing to
    // offer once the ledger is otherwise empty.
    let h = harness();
    let id = pause(&h);
    h.router.rebase_abort(&id, false).unwrap();
    assert!(rebase_records(&h, &id).is_empty());
    let state = h.router.undo_state(&id).unwrap();
    assert_eq!(state.eligibility, UndoEligibilityDto::NoChange);
    let snapshot = h.router.snapshot(&id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(oid(2).to_hex().as_str()));
    assert_eq!(snapshot.head_branch.as_deref(), Some("main"));
}

/// The stronger half of the abort contract: `settle_rebase_undo` *removes* the
/// parked entry, it does not leave it around matching the restored state.
/// Observable by moving the refs afterwards without re-parking (an external
/// rebase completing outside the router) and letting the next settle run: a
/// leaked `before` would pair with the new `after`, `before != after`, and
/// record an undo of a rebase the user cancelled.
#[test]
fn abort_clears_the_park_so_a_later_settle_cannot_spend_it() {
    let h = harness();
    let id = pause(&h);
    h.router.rebase_abort(&id, false).unwrap();
    assert!(rebase_records(&h, &id).is_empty());

    // An external actor (another terminal, a GUI elsewhere) rebases while the
    // router is not driving: the branch moves without any `start_rebase` call,
    // so nothing new is parked.
    h.state.lock().unwrap().finish();
    // Any settle after this point reads the current refs. With the abort's
    // removal missing, the stale park would spend itself right here.
    h.router.rebase_continue(&id).unwrap();
    assert!(
        rebase_records(&h, &id).is_empty(),
        "the cancelled rebase's snapshot must die with the abort"
    );
    let state = h.router.undo_state(&id).unwrap();
    assert!(state.record.is_none());
    assert_eq!(state.eligibility, UndoEligibilityDto::NoChange);
}

#[test]
fn a_live_sequencer_demotes_the_rebase_record_and_blocks_undo() {
    // The guard's whole reason to exist: `restore_refs` mid-sequencer would
    // rewrite a branch under the running operation. Refs alone cannot see this
    // (the record still matches), so `eligibility_of` asks `operation_running`.
    let h = harness();
    let id = {
        // A completed rebase first, on a non-paused engine.
        h.state.lock().unwrap().paused = false;
        let id = repo_id(&h);
        h.router
            .start_rebase(&id, &oid(UPSTREAM).to_hex(), None, None)
            .unwrap();
        id
    };
    assert_eq!(
        h.router.undo_state(&id).unwrap().eligibility,
        UndoEligibilityDto::Allowed
    );

    h.state.lock().unwrap().flags.rebase_merge = true;
    let state = h.router.undo_state(&id).unwrap();
    assert_eq!(state.record.unwrap().kind, "rebase");
    assert_eq!(state.eligibility, UndoEligibilityDto::NotUndoable);
    let error = h.router.undo_last(&id).unwrap_err();
    assert_eq!(error.code, "undo.unavailable");
    assert_eq!(
        rebase_records(&h, &id).len(),
        1,
        "refusal is not consumption"
    );

    h.state.lock().unwrap().flags = GitOpFlags::default();
    assert_eq!(
        h.router.undo_state(&id).unwrap().eligibility,
        UndoEligibilityDto::Allowed,
        "the demotion is live-state only, never written to the ledger"
    );
}

#[test]
fn close_drops_the_parked_snapshot_across_a_reopen() {
    // Observable proof without touching production visibility: after close +
    // reopen the engine finishes the sequencer and refs move — a leaked park
    // would record a dead session's `before` right then; a dropped one cannot.
    let h = harness();
    let id = pause(&h);
    h.router.close(&id).unwrap();
    h.router.open(h.dir.path().to_str().unwrap()).unwrap();
    h.router.rebase_continue(&id).unwrap();
    assert!(
        rebase_records(&h, &id).is_empty(),
        "close must drop the parked snapshot"
    );
    // And the no-op settle on the reopened session spends nothing that exists.
    h.router.rebase_abort(&id, false).unwrap();
    assert!(rebase_records(&h, &id).is_empty());
}

#[test]
fn a_restart_reloads_the_ledger_and_still_guards_the_pause() {
    // `oplog.jsonl` survives; the park does not. Router B over the same state
    // dir sees the completed record, honours the pause guard on its fresh
    // session, and undoing consumes the reloaded record.
    let h = harness();
    let id = {
        h.state.lock().unwrap().paused = false;
        let id = repo_id(&h);
        h.router
            .start_rebase(&id, &oid(UPSTREAM).to_hex(), None, None)
            .unwrap();
        id
    };
    let state_dir = h.dir.path().join("state");
    let router2 = Arc::new(router(&h.state.clone(), &state_dir));
    let reopened = router2.open(h.dir.path().to_str().unwrap()).unwrap();
    assert_eq!(reopened.repo_id, id, "same path, same repo id, same ledger");

    // Pause on the new router: the reloaded rebase record is demoted.
    router2
        .undo_history(&id, 50)
        .unwrap()
        .records
        .iter()
        .find(|record| record.kind == "rebase")
        .expect("the completed rebase survived the restart");
    h.state.lock().unwrap().flags.unmerged_paths = true;
    assert_eq!(
        router2.undo_state(&id).unwrap().eligibility,
        UndoEligibilityDto::NotUndoable
    );
    // The guard counts ANY blocked operation (merge/cherry-pick/unmerged), not
    // only a rebase — conservative on purpose: `restore_refs` corrupts all of them.
    h.state.lock().unwrap().flags = GitOpFlags::default();
    let snapshot = router2.undo_last(&id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(oid(2).to_hex().as_str()));
    assert!(router2.undo_history(&id, 50).unwrap().records.is_empty());
}

#[test]
fn every_blocked_operation_shape_gates_the_rebase_undo() {
    // `operation_running` is `GitOpStateDto::blocked`, so the pin list is that
    // From-formula's blocked column, cross-checked against `detect()` per flag
    // shape: only Idle lets a rebase undo through.
    use git_core::api::advanced::GitOpStateDto;
    use git_core::domain::state::GitOpState;
    let mut cases: Vec<(&str, GitOpFlags, GitOpState)> = vec![
        ("idle", GitOpFlags::default(), GitOpState::Idle),
        (
            "merge",
            GitOpFlags {
                merge_head: true,
                ..Default::default()
            },
            GitOpState::Merging,
        ),
        (
            "rebase-merge",
            GitOpFlags {
                rebase_merge: true,
                ..Default::default()
            },
            GitOpState::Rebasing,
        ),
        (
            "rebase-apply",
            GitOpFlags {
                rebase_apply: true,
                ..Default::default()
            },
            GitOpState::Rebasing,
        ),
        (
            "cherry-pick",
            GitOpFlags {
                cherry_pick_head: true,
                ..Default::default()
            },
            GitOpState::CherryPicking,
        ),
        (
            "revert",
            GitOpFlags {
                revert_head: true,
                ..Default::default()
            },
            GitOpState::Reverting,
        ),
        (
            "bare-unmerged",
            GitOpFlags {
                unmerged_paths: true,
                ..Default::default()
            },
            GitOpState::ConflictBlocked,
        ),
        (
            "rebase-with-conflicts",
            GitOpFlags {
                rebase_merge: true,
                unmerged_paths: true,
                ..Default::default()
            },
            GitOpState::ConflictBlocked,
        ),
    ];
    // Idle blocks nothing; everything else does — this exactly is the
    // `.unwrap_or(false)`-free contract the router depends on.
    for (name, flags, expected) in cases.drain(..) {
        let dto = GitOpStateDto::from(flags);
        assert_eq!(flags.detect(), expected, "{name}");
        assert_eq!(dto.blocked, flags.detect() != GitOpState::Idle, "{name}");
    }

    // And the router end agrees: each blocking flag shape demotes a rebase
    // record, none of them consumes it.
    let h = harness();
    h.state.lock().unwrap().paused = false;
    let id = repo_id(&h);
    h.router
        .start_rebase(&id, &oid(UPSTREAM).to_hex(), None, None)
        .unwrap();
    for flag in [
        "merge_head",
        "rebase_merge",
        "rebase_apply",
        "cherry_pick_head",
        "revert_head",
        "unmerged_paths",
    ] {
        let mut state = h.state.lock().unwrap();
        let mut armed = GitOpFlags::default();
        match flag {
            "merge_head" => armed.merge_head = true,
            "rebase_merge" => armed.rebase_merge = true,
            "rebase_apply" => armed.rebase_apply = true,
            "cherry_pick_head" => armed.cherry_pick_head = true,
            "revert_head" => armed.revert_head = true,
            _ => armed.unmerged_paths = true,
        }
        state.flags = armed;
        drop(state);
        assert_eq!(
            h.router.undo_state(&id).unwrap().eligibility,
            UndoEligibilityDto::NotUndoable,
            "{flag} must block a rebase undo"
        );
        assert_eq!(
            h.router.undo_last(&id).unwrap_err().code,
            "undo.unavailable"
        );
        h.state.lock().unwrap().flags = GitOpFlags::default();
    }
    assert_eq!(rebase_records(&h, &id).len(), 1, "the guard never consumes");
}

/// `settle_rebase_undo` doc「Called after every rebase step」: skip is the other
/// verb that can end the sequencer, so it must spend the parked snapshot the
/// same way continue does — once, with the *pre-rebase* `before`, and a further
/// bare skip must not conjure a second record from an already-removed entry.
#[test]
fn skip_completion_spends_the_parked_snapshot_once() {
    let h = harness();
    let id = pause(&h);
    assert!(rebase_records(&h, &id).is_empty());

    h.router.rebase_skip(&id, false).unwrap();
    let records = rebase_records(&h, &id);
    assert_eq!(records.len(), 1, "skip finishing the rebase records it");
    // The parked `before`, not the paused state: HEAD back on the branch tip,
    // `head_ref` present again (the stop had detached it).
    assert_eq!(
        records[0].before.head.as_deref(),
        Some(oid(2).to_hex().as_str())
    );
    assert_eq!(records[0].before.head_ref.as_deref(), Some("main"));
    assert_eq!(
        records[0].before.branches.get("main"),
        Some(&oid(2).to_hex())
    );
    assert_eq!(
        records[0].after.head.as_deref(),
        Some(oid(TIP).to_hex().as_str())
    );
    assert_eq!(h.state.lock().unwrap().calls, vec!["onto", "skip"]);

    // `settle_rebase_undo` runs after this call too. With a `get` instead of
    // `remove`, or with the park re-inserted somewhere, refs would be unchanged
    // (the fake no-ops without a live sequencer) and a `before == after`
    // NoChange record — or a duplicate — would land in the ledger.
    h.router.rebase_skip(&id, false).unwrap();
    assert_eq!(
        rebase_records(&h, &id).len(),
        1,
        "the park was spent, not leaked"
    );
    assert_eq!(h.state.lock().unwrap().calls, vec!["onto", "skip", "skip"]);
}

/// `start_rebase`: `before` is captured *before* the sequencer call and `after`
/// is read back after it — this pins the payload itself (the round-trip test
/// only pins that undo replays it), including `summary_oid(new_base.unwrap_or
/// (upstream))` taking the upstream when no new base is given.
#[test]
fn completing_rebase_records_the_snapshots_taken_around_the_call() {
    let h = harness();
    h.state.lock().unwrap().paused = false;
    let id = repo_id(&h);
    let upstream = oid(UPSTREAM).to_hex();
    h.router.start_rebase(&id, &upstream, None, None).unwrap();

    let records = rebase_records(&h, &id);
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.repo_id, id);
    assert_eq!(
        record.summary.as_deref(),
        Some(git_core::app::oplog::summary_oid(&upstream).as_str())
    );
    assert_eq!(
        record.before.head.as_deref(),
        Some(oid(2).to_hex().as_str())
    );
    assert_eq!(record.before.head_ref.as_deref(), Some("main"));
    assert_eq!(record.before.branches.get("main"), Some(&oid(2).to_hex()));
    assert_eq!(
        record.after.head.as_deref(),
        Some(oid(TIP).to_hex().as_str())
    );
    assert_eq!(record.after.head_ref.as_deref(), Some("main"));
    assert_eq!(record.after.branches.get("main"), Some(&oid(TIP).to_hex()));
    assert_eq!(
        h.router.undo_state(&id).unwrap().eligibility,
        UndoEligibilityDto::Allowed
    );
}

/// Two live repositories share one router (and here, as in production, one
/// oplog file). `pending_rebase` is keyed by `RepoId`, so A's parked snapshot
/// must not be spent by B's completion, and `latest_for` must not show A a
/// record B wrote. The fake lanes are routed by canonical path — the same key
/// the factory closures receive from `open`.
#[test]
fn two_repositories_do_not_share_their_parked_snapshots() {
    fn canon(path: &Path) -> std::path::PathBuf {
        std::fs::canonicalize(path).unwrap()
    }
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let state_dir = tempfile::tempdir().unwrap();
    let key_b = canon(dir_b.path());
    let state_a = Arc::new(Mutex::new(State::default()));
    let state_b = Arc::new(Mutex::new(State::default()));
    let read_a = state_a.clone();
    let read_b = state_b.clone();
    let write_a = state_a.clone();
    let write_b = state_b.clone();
    let write_key_b = key_b.clone();
    let read: ReadFactory = Arc::new(move |path| {
        let state = if canon(path) == key_b {
            read_b.clone()
        } else {
            read_a.clone()
        };
        Ok(Box::new(FakeRead { state }))
    });
    let write: WriteFactory = Arc::new(move |path| {
        let state = if canon(path) == write_key_b {
            write_b.clone()
        } else {
            write_a.clone()
        };
        Ok(Box::new(FakeWrite { state }))
    });
    let sync: SyncFactory = Arc::new(move |_| Ok(Box::new(FakeSync)));
    let detector: DetectorFactory = Arc::new(|| Box::new(FakeDetector));
    let router = Arc::new(
        RepoRouter::new(read, write, sync, detector).with_oplog_dir(state_dir.path().to_path_buf()),
    );

    // A parks mid-rebase; B completes in one call with an explicit new base.
    state_a.lock().unwrap().paused = true;
    let id_a = router.open(dir_a.path().to_str().unwrap()).unwrap().repo_id;
    router
        .start_rebase(&id_a, &oid(UPSTREAM).to_hex(), None, None)
        .unwrap();
    let id_b = router.open(dir_b.path().to_str().unwrap()).unwrap().repo_id;
    assert_ne!(id_a, id_b);
    let new_base = oid(1).to_hex();
    router
        .start_rebase(&id_b, &oid(UPSTREAM).to_hex(), Some(&new_base), None)
        .unwrap();

    let hist_b = router.undo_history(&id_b, 50).unwrap().records;
    assert_eq!(hist_b.len(), 1);
    assert_eq!(hist_b[0].repo_id, id_b);
    // `new_base.unwrap_or(upstream)`: B's summary follows the new base.
    assert_eq!(
        hist_b[0].summary.as_deref(),
        Some(git_core::app::oplog::summary_oid(&new_base).as_str())
    );
    // A's history must stay clean even though both records live in one file.
    assert!(router.undo_history(&id_a, 50).unwrap().records.is_empty());
    let state_a_dto = router.undo_state(&id_a).unwrap();
    assert!(
        state_a_dto.record.is_none(),
        "A must not inherit B's record"
    );

    // A's own completion spends A's own park: A gets exactly its own record.
    router.rebase_continue(&id_a).unwrap();
    let hist_a = router.undo_history(&id_a, 50).unwrap().records;
    assert_eq!(hist_a.len(), 1);
    assert_eq!(hist_a[0].repo_id, id_a);
    assert_eq!(
        hist_a[0].before.head.as_deref(),
        Some(oid(2).to_hex().as_str())
    );
    assert_eq!(router.undo_history(&id_b, 50).unwrap().records.len(), 1);
    // A's finished sequencer gates nothing retroactively: both are undoable.
    assert_eq!(
        router.undo_state(&id_a).unwrap().eligibility,
        UndoEligibilityDto::Allowed
    );
    assert_eq!(
        router.undo_state(&id_b).unwrap().eligibility,
        UndoEligibilityDto::Allowed
    );
}
