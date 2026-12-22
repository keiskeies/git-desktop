//! End-to-end application-layer tests with fake git engines. This exercises the
//! same Router paths the Tauri commands use, without touching a real repository.

use git_core::api::advanced::{
    JobDto, JobStatusDto, PatchPreviewDto, PatchRequestDto, PatchVerdictDto,
};
use git_core::api::{
    DiffBaselineDto, IgnoreTargetDto, LogFilterDto, LogFrontierDto, RefBadgeDto, RefKindDto,
    RepoCommand, ShellEvent, TabLifecycleDto, TabStateDto, WatchModeDto, WatchNoticeDto,
    WatchStatusEvent,
};
use git_core::app::router::RepoRouter;
use git_core::app::watcher::{
    Callback, WatchMode, WatchNotice, WatchSignal, WatchStart, WatchStarter, DEBOUNCE_MS,
    POLL_INTERVAL,
};
use git_core::app::{DetectorFactory, ReadFactory, SyncFactory, WriteFactory};
use git_core::domain::change::{Change, ChangeKind, Stage};
use git_core::domain::commit::{CommitRequest, Signature};
use git_core::domain::divergence::Divergence;
use git_core::domain::ids::{Oid, RepoPath};
use git_core::domain::ignore::{IgnoreTarget, RulePattern};
use git_core::domain::ignored::{IgnoreRule, IgnoredFile, IgnoredListing, MAX_IGNORED_FILES};
use git_core::domain::logwalk::CommitMeta;
use git_core::domain::patch::{
    PatchChangeKind, PatchFilePreview, PatchFileStatus, PatchPreview, PatchVerdict,
};
use git_core::domain::protected::ProtectedBranches;
use git_core::domain::rollback::RollbackRequest;
use git_core::domain::sync::FetchOutcome;
use git_core::ports::{
    BlobBytes, ChangedFile, CommitDetail, DiffScope, FileContentPair, GitError, GitRead, GitSync,
    GitWrite, HeadInfo, IgnoredFilesResult, ModuleRootDetector, PushOutcome, PushReport,
    RefCategory, RefInfo, Upstream,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn oid(n: u8) -> Oid {
    Oid::from_bytes([n; 20])
}

fn change(path: &str, kind: ChangeKind, stage: Stage) -> Change {
    Change::new(RepoPath::new(path).unwrap(), kind, stage)
}

#[derive(Clone)]
struct FakeState {
    /// Handshake that holds one fake-engine call open mid-flight (DESIGN 4.6
    /// busy-pull tests): the lane announces entry on `entered`, then blocks until
    /// the test signals `release`, so the job's pin and session mutex are
    /// provably held while the read lane is probed — no sleep-based races.
    fetch_gate: Option<Arc<FetchGate>>,
    head: Option<Oid>,
    branch: Option<String>,
    detached: bool,
    unstaged: Vec<Change>,
    staged: Vec<Change>,
    commits: BTreeMap<Oid, CommitMeta>,
    refs: Vec<RefInfo>,
    upstream: Option<Upstream>,
    divergence: Divergence,
    blobs: BTreeMap<(Oid, String), Vec<u8>>,
    identity: Option<Signature>,
    push: Result<PushOutcome, GitError>,
    next_commit: u8,
    ignore_calls: Vec<(Vec<String>, IgnoreTarget)>,
    deleted: Vec<String>,
    /// `GitWrite::rename_worktree_paths` answer, on the same arm-before-use
    /// discipline as `preview` and `fetch`: `None` keeps the refusal a
    /// `not_implemented` failure rather than a green rename no test scheduled.
    rename: Option<Result<(), GitError>>,
    /// Every `GitWrite::rename_worktree_paths` call, flattened to
    /// `(from, to)` in call order. The 「改名」 exit is the only writer that
    /// reaches this lane, and the router's contract is about what it *does with*
    /// the answer — a rename that landed but whose retry was refused must still
    /// repaint — so the log is what lets a test tell "moved then refused" from
    /// "refused before moving".
    renamed: Vec<(String, String)>,
    /// Every `GitSync::delete_remote_branch` call, in order, as
    /// `(remote-as-passed, branch)`. `None` remote proves the router forwarded
    /// "use the default remote" instead of inventing a name at this layer.
    remote_deletes: Vec<(Option<String>, String)>,
    last_patch: Option<(String, bool, bool)>,
    /// `GitWrite::preview_patch` answer. `None` leaves the trait default
    /// (`not_implemented`) exactly as the gix lane ships it, so a test that
    /// forgets to arm the lane reads an honest failure instead of a success it
    /// never scheduled. Every call is recorded in [`Self::preview_calls`]
    /// whether or not an answer was armed.
    preview: Option<PatchPreview>,
    preview_calls: Vec<(String, bool, bool)>,
    /// The trust audit `FakeRead::trust_report` answers with. Default (all
    /// clear) keeps every existing test unrestricted; arming an executable key
    /// flips the router's D22 gate without a real repository.
    trust_report: git_core::domain::trust::TrustReport,
    /// `None` leaves `GitRead::ignored_files` at its trait default, i.e. exactly
    /// what the gix lane does today (E_NOT_IMPLEMENTED -> session fallback).
    ignored: Option<Vec<IgnoredFile>>,
    /// Pull lane answer. The trait default is `not_implemented` and this mirrors it
    /// rather than defaulting to success: a test that schedules a fetch without
    /// arming the lane then reads a *failed* job instead of a green one it never
    /// asked for. See [`FakeState::fetch_calls`] for what a scheduled tick proves.
    fetch: Result<FetchOutcome, GitError>,
    /// `GitSync::remotes` answer, same arm-before-use discipline as `fetch`: the
    /// trait default is `not_implemented` and the default here mirrors it, so a
    /// test that dispatches `Remotes` without arming the lane reads an honest
    /// failure instead of a listing it never scheduled. The re-clone prefill
    /// (DESIGN.md 2.10.4 「重新克隆」) reads the remote list through exactly this
    /// lane, and the UI resolves `origin` by *name* from what comes back.
    remotes: Result<Vec<git_core::domain::remote::RemoteConfig>, GitError>,
    /// Every fetch that reached the engine, in order. The scheduler's whole
    /// suspension promise (DESIGN.md 2.13.2 + 5.6 「status 停」) is a statement about
    /// which repositories get contacted, so the counter has to exist independent of
    /// the answer those fetches gave.
    fetch_calls: Vec<String>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            fetch_gate: None,
            head: None,
            branch: Some("main".into()),
            detached: false,
            unstaged: Vec::new(),
            staged: Vec::new(),
            commits: BTreeMap::new(),
            refs: Vec::new(),
            upstream: None,
            divergence: Divergence::default(),
            blobs: BTreeMap::new(),
            identity: Some(Signature::new(
                "Tester",
                "tester@example.com",
                1_700_000_000,
                0,
            )),
            push: Ok(PushOutcome::Pushed),
            next_commit: 10,
            ignore_calls: Vec::new(),
            deleted: Vec::new(),
            rename: None,
            renamed: Vec::new(),
            remote_deletes: Vec::new(),
            last_patch: None,
            preview: None,
            preview_calls: Vec::new(),
            trust_report: git_core::domain::trust::TrustReport::default(),
            ignored: None,
            fetch: Err(GitError::not_implemented("GitSync::fetch")),
            remotes: Err(GitError::not_implemented("GitSync::remotes")),
            fetch_calls: Vec::new(),
        }
    }
}

/// One end of the mid-call handshake each side can reach through the `Arc` the
/// `FakeState` clone carries: the lane holds the sender of `entered` and the
/// receiver of `release`, the test body keeps the mirror pair.
struct FetchGate {
    entered: Mutex<std::sync::mpsc::Sender<()>>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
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

/// Chip display order as the Log window receives it (name + ref class).
fn badge_names(badges: &[RefBadgeDto]) -> Vec<(&str, RefKindDto)> {
    badges
        .iter()
        .map(|badge| (badge.name.as_str(), badge.kind))
        .collect()
}

struct FakeRead {
    state: Arc<Mutex<FakeState>>,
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
        Ok(self.state.lock().unwrap().unstaged.clone())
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

    fn ignored_files(&self) -> IgnoredFilesResult {
        match self.state.lock().unwrap().ignored.clone() {
            // Real adapters cap too, so the fake routes through the same
            // transformation rather than inventing its own ordering.
            Some(entries) => Ok(IgnoredListing::cap(entries)),
            None => Err(GitError::not_implemented("GitRead::ignored_files")),
        }
    }

    fn diff_content(
        &self,
        _path: &RepoPath,
        _from: Option<Oid>,
        _to: Option<Oid>,
    ) -> Result<FileContentPair, GitError> {
        Ok(FileContentPair {
            base: BlobBytes::Bytes(b"a\nb\n".to_vec()),
            worktree: BlobBytes::Bytes(b"a\nB\n".to_vec()),
        })
    }

    /// Scope pairs composed from `diff_content`, the same way the CLI adapter
    /// builds them (`adapters/cli.rs` `diff_scope`), so the fake cannot disagree
    /// with itself about what "HEAD vs worktree" means. The two index-bearing
    /// scopes stay at the trait default because the fake has no index fixture to
    /// answer them from — a test that dispatches one reads an honest
    /// `E_NOT_IMPLEMENTED` instead of a pair it never armed (the same
    /// arm-before-use discipline as [`FakeState::fetch`]).
    fn diff_scope(&self, path: &RepoPath, scope: DiffScope) -> Result<FileContentPair, GitError> {
        match scope {
            DiffScope::HeadToWorktree => self.diff_content(path, None, None),
            DiffScope::HeadToIndex | DiffScope::IndexToWorktree => {
                Err(GitError::not_implemented("FakeRead::diff_scope"))
            }
        }
    }

    fn read_blob_at(&self, path: &RepoPath, commit: Oid) -> Result<BlobBytes, GitError> {
        // The fake mirrors a real lane: a stored blob answers `Bytes`, nothing
        // stored answers `Absent` (the old `None`), and the fake never reaches
        // the size cap its fixtures cannot hold.
        Ok(self
            .state
            .lock()
            .unwrap()
            .blobs
            .get(&(commit, path.to_string()))
            .cloned()
            .map(BlobBytes::Bytes)
            .unwrap_or(BlobBytes::Absent))
    }

    fn upstream_of_branch(&self, _branch: &str) -> Result<Option<Upstream>, GitError> {
        Ok(self.state.lock().unwrap().upstream.clone())
    }

    fn divergence_of(&self, _ours: Oid, _theirs: Oid) -> Result<Divergence, GitError> {
        Ok(self.state.lock().unwrap().divergence)
    }

    fn commit_detail(&self, id: Oid) -> Result<CommitDetail, GitError> {
        let state = self.state.lock().unwrap();
        let commit = state
            .commits
            .get(&id)
            .ok_or_else(|| GitError::not_found(id.to_hex()))?;
        Ok(CommitDetail {
            id,
            parents: commit.parents.clone(),
            tree: None,
            author_name: commit.author_name.clone(),
            author_email: commit.author_email.clone(),
            author_time: commit.author_time,
            committer_name: commit.committer_name.clone(),
            committer_email: commit.committer_email.clone(),
            committer_time: commit.committer_time,
            message: commit.full_message(),
            changed_files: vec![ChangedFile {
                path: RepoPath::new("file.txt").unwrap(),
                kind: ChangeKind::Modified,
                old_path: None,
            }],
        })
    }

    fn commit_meta(&self, id: Oid) -> Result<Option<CommitMeta>, GitError> {
        Ok(self.state.lock().unwrap().commits.get(&id).cloned())
    }

    fn trust_report(&self) -> Result<git_core::domain::trust::TrustReport, GitError> {
        Ok(self.state.lock().unwrap().trust_report.clone())
    }
}

struct FakeWrite {
    state: Arc<Mutex<FakeState>>,
}

impl GitWrite for FakeWrite {
    fn staged_changes(&self) -> Result<Vec<Change>, GitError> {
        Ok(self.state.lock().unwrap().staged.clone())
    }

    fn identity(&self) -> Result<Signature, GitError> {
        self.state
            .lock()
            .unwrap()
            .identity
            .clone()
            .ok_or_else(|| GitError::new("E_AUTHOR_IDENTITY", "identity.missing"))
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
        request: &CommitRequest,
        _author: &Signature,
        _committer: &Signature,
    ) -> Result<Oid, GitError> {
        let mut state = self.state.lock().unwrap();
        let id = oid(state.next_commit);
        state.next_commit = state.next_commit.wrapping_add(1);
        let parents: Vec<Oid> = if request.amend {
            state
                .head
                .and_then(|head| state.commits.get(&head))
                .map(|commit| commit.parents.clone())
                .unwrap_or_default()
        } else {
            state.head.into_iter().collect()
        };
        let summary = request.message.lines().next().unwrap_or("").to_string();
        let mut commit = meta(
            id,
            1_700_000_100 + id.as_bytes()[0] as i64,
            parents,
            &summary,
        );
        commit.body = request
            .message
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n");
        state.commits.insert(id, commit);
        state.head = Some(id);
        let selected: std::collections::HashSet<RepoPath> = request.paths.iter().cloned().collect();
        state
            .unstaged
            .retain(|change| !selected.contains(&change.path));
        state
            .staged
            .retain(|change| !selected.contains(&change.path));
        Ok(id)
    }

    fn stage_worktree(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        for path in paths {
            if let Some(position) = state
                .unstaged
                .iter()
                .position(|change| change.path == *path)
            {
                let mut change = state.unstaged.remove(position);
                change.stage = Stage::Staged;
                state.staged.push(change);
            }
        }
        Ok(())
    }

    fn reset_paths(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        for path in paths {
            if let Some(position) = state.staged.iter().position(|change| change.path == *path) {
                let mut change = state.staged.remove(position);
                change.stage = Stage::Unstaged;
                state.unstaged.push(change);
            }
        }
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

    fn rollback_paths(&mut self, request: &RollbackRequest) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        let tracked: std::collections::HashSet<&RepoPath> = request.tracked.iter().collect();
        let added: std::collections::HashSet<&RepoPath> = request.added.iter().collect();
        state
            .unstaged
            .retain(|change| !tracked.contains(&change.path) && !added.contains(&change.path));
        state
            .staged
            .retain(|change| !tracked.contains(&change.path) && !added.contains(&change.path));
        Ok(())
    }

    fn add_to_ignore(
        &mut self,
        patterns: &[RulePattern],
        target: IgnoreTarget,
    ) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.ignore_calls.push((
            patterns
                .iter()
                .map(|pattern| pattern.as_str().to_string())
                .collect(),
            target,
        ));
        let ignored: std::collections::HashSet<String> = patterns
            .iter()
            .map(|pattern| pattern.as_str().to_string())
            .collect();
        state
            .unstaged
            .retain(|change| !ignored.contains(change.path.as_str()));
        Ok(())
    }

    /// The fake write lane has no filesystem behind it (gap ④): a whole-body
    /// save would be indistinguishable from a no-op here, so it reports
    /// "not implemented" like a write lane without the capability, and the
    /// read half stays on the trait default for the same reason.
    fn save_ignore_body(
        &mut self,
        _address: &git_core::domain::ignore::IgnoreAddress,
        _body: &[u8],
        _expected_token: Option<&str>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("FakeWrite::save_ignore_body"))
    }

    fn delete_untracked(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        for path in paths {
            state.deleted.push(path.to_string());
        }
        let removed: std::collections::HashSet<&RepoPath> = paths.iter().collect();
        state
            .unstaged
            .retain(|change| !removed.contains(&change.path));
        Ok(())
    }

    fn rename_worktree_paths(&mut self, moves: &[(RepoPath, RepoPath)]) -> Result<(), GitError> {
        let answer = {
            let mut state = self.state.lock().unwrap();
            for (from, to) in moves {
                state.renamed.push((from.to_string(), to.to_string()));
            }
            state.rename.clone()
        };
        // Recorded before the answer is read, so a test that arms a refusal can
        // still assert the engine built the right plan — the call log says what
        // was asked, the armed error says what the OS said back.
        answer.unwrap_or_else(|| {
            Err(GitError::not_implemented(
                "FakeWrite::rename_worktree_paths",
            ))
        })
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

    fn apply_patch(&mut self, patch: &str, cached: bool, three_way: bool) -> Result<(), GitError> {
        self.state.lock().unwrap().last_patch = Some((patch.to_string(), cached, three_way));
        Ok(())
    }

    /// Records the request before answering, so a test can prove the router
    /// forwarded the exact patch bytes and flags even when no answer was armed
    /// (the recorded call and the `not_implemented` failure then coexist,
    /// mirroring how [`Self::fetch`] behaves — see `FakeState::preview`).
    fn preview_patch(
        &mut self,
        patch: &str,
        cached: bool,
        three_way: bool,
    ) -> Result<PatchPreview, GitError> {
        let mut state = self.state.lock().unwrap();
        state
            .preview_calls
            .push((patch.to_string(), cached, three_way));
        state
            .preview
            .clone()
            .ok_or_else(|| GitError::not_implemented("GitWrite::preview_patch"))
    }
}

struct FakeSync {
    state: Arc<Mutex<FakeState>>,
    /// The root this lane was built for. `RepoId` and lane are two separate objects in
    /// the router, so a fetch counter that records only "a fetch happened" cannot catch
    /// a tick that reached the wrong repository's lane.
    root: std::path::PathBuf,
}

impl GitSync for FakeSync {
    fn push(
        &mut self,
        branch: &str,
        _remote: Option<&str>,
        _set_upstream: bool,
    ) -> Result<PushReport, GitError> {
        let state = self.state.lock().unwrap();
        match &state.push {
            Ok(outcome) => Ok(PushReport {
                outcome: match outcome {
                    PushOutcome::Pushed => PushOutcome::Pushed,
                    PushOutcome::NoUpstream { .. } => PushOutcome::NoUpstream {
                        remote: Some("origin".into()),
                        branch: branch.to_string(),
                    },
                },
                upstream: None,
            }),
            Err(error) => Err(error.clone()),
        }
    }

    /// Records the call before answering, so a scheduler test can tell "skipped"
    /// from "attempted and failed" even when the armed answer is an error. The
    /// recorded key is the router's own repository id (`display_path` of the root the
    /// lane was built for), which also proves a fetch reached the lane built for
    /// *that* repository rather than whichever one the factory last served.
    fn fetch(&mut self, _remote: Option<&str>) -> Result<FetchOutcome, GitError> {
        let (answer, gate) = {
            let mut state = self.state.lock().unwrap();
            state
                .fetch_calls
                .push(git_core::app::display_path(&self.root));
            (state.fetch.clone(), state.fetch_gate.clone())
        };
        if let Some(gate) = gate {
            // Announce first, then wait: when the test sees `entered`, the job's pin
            // and the session mutex are both provably held (the pin wraps this call,
            // `with_armed_session` locked the session before it). The state lock is
            // deliberately released before blocking — holding it here would make the
            // read lanes deadlock instead of merely wait, blinding the test to which
            // lane actually blocked.
            gate.entered.lock().unwrap().send(()).unwrap();
            gate.release.lock().unwrap().recv().unwrap();
        }
        answer
    }

    /// The re-clone prefill reads the remote list through this lane (the UI's
    /// `startReclone` dispatches `Remotes` and resolves `origin` by name). The
    /// armed answer comes from `FakeState::remotes`; unarmed, the trait default
    /// would be a lie about capability only if some other test started trusting
    /// success here — none does, and the default keeps that honest.
    fn remotes(&self) -> Result<Vec<git_core::domain::remote::RemoteConfig>, GitError> {
        self.state.lock().unwrap().remotes.clone()
    }

    /// Mirrors the real adapter's contract: report the outcome from the push
    /// lane (a delete is an empty-src push) and record the call so tests can
    /// assert what the router forwarded.
    fn delete_remote_branch(
        &mut self,
        remote: Option<&str>,
        branch: &str,
    ) -> Result<PushReport, GitError> {
        let mut state = self.state.lock().unwrap();
        state
            .remote_deletes
            .push((remote.map(str::to_string), branch.to_string()));
        match &state.push {
            Ok(_) => Ok(PushReport {
                outcome: PushOutcome::Pushed,
                upstream: None,
            }),
            Err(error) => Err(error.clone()),
        }
    }
}

struct FakeDetector;

impl ModuleRootDetector for FakeDetector {
    fn detect(&self, _root: &Path) -> Result<Vec<RepoPath>, GitError> {
        Ok(vec![RepoPath::new("module-a").unwrap()])
    }
}

struct Harness {
    router: Arc<RepoRouter>,
    state: Arc<Mutex<FakeState>>,
    events: Arc<Mutex<Vec<ShellEvent>>>,
    _dir: tempfile::TempDir,
}

/// The one place a harness router is assembled: three fakes over one shared
/// state, an event log, and a temp directory standing in for the repository.
/// Every variant below differs only in which optional lane it additionally
/// enables, so a new lane cannot accidentally skip event-sink wiring.
fn harness_build(configure: impl FnOnce(RepoRouter, &tempfile::TempDir) -> RepoRouter) -> Harness {
    let state = Arc::new(Mutex::new(FakeState::default()));
    let read_state = state.clone();
    let write_state = state.clone();
    let sync_state = state.clone();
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
    let sync: SyncFactory = Arc::new(move |path| {
        Ok(Box::new(FakeSync {
            state: sync_state.clone(),
            root: path.to_path_buf(),
        }))
    });
    let detector: DetectorFactory = Arc::new(|| Box::new(FakeDetector));

    let dir = tempfile::tempdir().unwrap();
    let router = Arc::new(configure(
        RepoRouter::new(read, write, sync, detector),
        &dir,
    ));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    router.subscribe(Arc::new(move |event| sink.lock().unwrap().push(event)));
    Harness {
        router,
        state,
        events,
        _dir: dir,
    }
}

fn harness() -> Harness {
    harness_build(|router, _| router)
}

fn harness_with_cache() -> Harness {
    harness_build(|router, dir| router.with_cache_dir(dir.path().join("cache")))
}

fn harness_with_undo() -> Harness {
    harness_build(|router, dir| router.with_oplog_dir(dir.path().join("state")))
}

/// Router with a second read lane: the fallback answers capabilities the primary
/// lane reports as unimplemented (DESIGN.md 4.12.1 / O5).
fn harness_with_read_fallback(fallback: Arc<Mutex<FakeState>>) -> Harness {
    let fallback_state = fallback.clone();
    harness_build(move |router, _| {
        let read_fallback: git_core::app::ReadFallbackFactory = Arc::new(move |_| {
            Ok(Box::new(FakeRead {
                state: fallback_state.clone(),
            }))
        });
        router.with_read_fallback(read_fallback)
    })
}

/// Watching enabled through the production starter: what `main.rs` builds.
fn harness_with_watching() -> Harness {
    harness_build(|router, _| router.with_watching())
}

fn open(h: &Harness) -> String {
    h.router
        .open(h._dir.path().to_str().unwrap())
        .unwrap()
        .repo_id
}

#[test]
fn open_returns_snapshot_and_reuses_session() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(1));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "root"));
    }
    let repo_id = open(&h);
    let second = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(second.repo_id, repo_id);
    assert_eq!(second.snapshot.head_branch.as_deref(), Some("main"));
    // The reuse path re-paints rather than answering "already open" with nothing: the
    // caller may be a second window, or the same window after the working tree moved
    // while the tab sat in the background (DESIGN.md 4.12.3 事件与查询双通道).
    let snapshots = snapshot_events(&h);
    assert_eq!(
        snapshots.iter().filter(|s| s.repo_id == repo_id).count(),
        2,
        "one snapshot per open, including the one that reused the session"
    );
    assert!(
        !tab_events(&h)
            .iter()
            .any(|tab| tab.state == TabLifecycleDto::Suspended),
        "re-opening the tab you are already on must not park it: {:?}",
        tab_events(&h)
    );
}

#[test]
fn cached_open_paints_then_refreshes_in_background() {
    let h = harness_with_cache();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(1));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "root"));
        state
            .unstaged
            .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
    }
    let repo_id = open(&h);
    assert_eq!(h.router.snapshot(&repo_id).unwrap().changes.len(), 1);
    h.router.close(&repo_id).unwrap();

    // A file changes while the repository tab is closed; the cached snapshot is
    // stale and must be replaced by the background pass.
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("b.txt", ChangeKind::Untracked, Stage::Unstaged));

    let reopened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        reopened.snapshot.changes.len(),
        1,
        "first paint uses the cache"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut fresh = false;
    while std::time::Instant::now() < deadline {
        let events = h.events.lock().unwrap();
        fresh = events.iter().any(|event| match event {
            ShellEvent::Snapshot(notice) => {
                notice.repo_id == reopened.repo_id && notice.status.total == 2
            }
            _ => false,
        });
        drop(events);
        if fresh {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(fresh, "background refresh must emit the fresh snapshot");
}

#[test]
fn generations_continue_past_a_closed_session_after_reopen() {
    // The UI compares each snapshot's generation against the highest it already
    // painted for that repository and drops anything lower. DESIGN 4.12.3 lets
    // DESIGN 4.7's LRU eviction close a tab while one of its snapshots is still on
    // the way to the sink, so a counter that is rebuilt with the session can be
    // outranked by that late event: the UI's watermark jumps to a number the new
    // session can never reach, every later event is discarded as stale, and the tab
    // freezes on dead data with no error shown anywhere. The counter is therefore
    // owned by the router per repository and is never rewound — not by `close` and
    // not by a disk-cache seed.
    //
    // The cache is why the test moves HEAD. When HEAD is unchanged the reopen reads
    // the cached snapshot, whose generation seeds the counter again, and the
    // sequence looks ordered for the wrong reason; a repository whose HEAD moved
    // while its tab was closed is the cache miss that showed the reset.
    let h = harness_with_cache();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(1));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "root"));
        state
            .unstaged
            .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
    }
    let repo_id = open(&h);
    let before_close = h.router.snapshot(&repo_id).unwrap().generation;
    h.router.close(&repo_id).unwrap();

    // HEAD moves while the tab is closed: the cached snapshot no longer matches, so
    // the reopened session is built cold.
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(2));
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![oid(1)], "second"));
    }
    let reopened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        reopened.snapshot.head.as_deref(),
        Some(oid(2).to_hex().as_str()),
        "the reopen must answer the moved HEAD, i.e. take the cache-miss path"
    );
    assert!(
        reopened.snapshot.generation > before_close,
        "a reopened session must publish above every generation the closed one \
         published, or the UI discards it as stale: {before_close} then {}",
        reopened.snapshot.generation
    );
    // And it keeps climbing: the follow-up refresh is the event that would sit
    // under a late pre-close snapshot if the authority restarted anywhere.
    let refreshed = h.router.refresh(&repo_id).unwrap();
    assert!(
        refreshed.generation > reopened.snapshot.generation,
        "generations must keep increasing within the reopened session, saw {} then {}",
        reopened.snapshot.generation,
        refreshed.generation
    );
    // Each snapshot the sink received for this repository is one the UI would
    // actually paint. A reset would show up here as a number below the highest
    // already emitted, which is precisely the drop that freezes a tab.
    let highest = snapshot_events(&h)
        .iter()
        .filter(|snapshot| snapshot.repo_id == repo_id)
        .map(|snapshot| snapshot.generation)
        .max();
    assert_eq!(
        highest,
        Some(refreshed.generation),
        "the newest scan must carry the highest generation the sink has seen"
    );
}

#[test]
fn stage_and_unstage_move_rows_between_lanes() {
    let h = harness();
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
    let repo_id = open(&h);
    let snapshot = h.router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    assert_eq!(snapshot.changes.len(), 1);
    assert_eq!(snapshot.changes[0].stage, git_core::api::StageDto::Staged);
    let snapshot = h.router.stage(&repo_id, &["a.txt".into()], false).unwrap();
    assert_eq!(snapshot.changes[0].stage, git_core::api::StageDto::Unstaged);
    let error = h
        .router
        .stage(&repo_id, &["missing.txt".into()], true)
        .unwrap_err();
    assert_eq!(error.code, "session.path_not_changed");
}

#[test]
fn commit_requires_message_and_selection() {
    let h = harness();
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
    let repo_id = open(&h);
    let error = h
        .router
        .commit(
            &repo_id,
            "  ",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap_err();
    assert_eq!(error.code, "commit.empty_message");
    let error = h
        .router
        .commit(
            &repo_id,
            "msg",
            &[],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap_err();
    assert_eq!(error.code, "commit.nothing_selected");
    let result = h
        .router
        .commit(
            &repo_id,
            "feat: work",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(result.id, oid(10).to_hex());
    let snapshot = h.router.snapshot(&repo_id).unwrap();
    assert!(snapshot.changes.is_empty());
    assert_eq!(snapshot.head.as_deref(), Some(oid(10).to_hex().as_str()));
}

#[test]
fn commit_blocks_on_conflicts() {
    let h = harness();
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("c.txt", ChangeKind::Conflict, Stage::Unstaged));
    let repo_id = open(&h);
    let error = h
        .router
        .commit(
            &repo_id,
            "msg",
            &["c.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap_err();
    assert_eq!(error.code, "commit.conflicts_blocked");
}

#[test]
fn amend_uses_previous_message_and_moves_head() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(1));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "old subject"));
        state
            .unstaged
            .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
    }
    let repo_id = open(&h);
    let result = h
        .router
        .commit(
            &repo_id,
            "",
            &["a.txt".into()],
            true,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    let state = h.state.lock().unwrap();
    let commit = state
        .commits
        .get(&Oid::from_hex(&result.id).unwrap())
        .unwrap();
    assert_eq!(commit.summary, "old subject");
    assert!(commit.parents.is_empty());
}

#[test]
fn rollback_splits_tracked_and_added() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state
            .unstaged
            .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
        state
            .unstaged
            .push(change("b.txt", ChangeKind::Added, Stage::Unstaged));
        state
            .unstaged
            .push(change("c.txt", ChangeKind::Untracked, Stage::Unstaged));
    }
    let repo_id = open(&h);
    let result = h
        .router
        .rollback(&repo_id, &["a.txt".into(), "b.txt".into()], true)
        .unwrap();
    assert_eq!(result.tracked_count, 1);
    assert_eq!(result.added_count, 1);
    let snapshot = h.router.snapshot(&repo_id).unwrap();
    assert_eq!(snapshot.changes.len(), 1);
    assert_eq!(snapshot.changes[0].path, "c.txt");
}

#[test]
fn ignore_accepts_only_untracked() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state
            .unstaged
            .push(change("u.txt", ChangeKind::Untracked, Stage::Unstaged));
        state
            .unstaged
            .push(change("m.txt", ChangeKind::Modified, Stage::Unstaged));
    }
    let repo_id = open(&h);
    let error = h
        .router
        .ignore(&repo_id, &["m.txt".into()], IgnoreTargetDto::Gitignore)
        .unwrap_err();
    assert_eq!(error.code, "ignore.not_untracked");
    let result = h
        .router
        .ignore(&repo_id, &["u.txt".into()], IgnoreTargetDto::Gitignore)
        .unwrap();
    assert_eq!(result.written, 1);
    assert_eq!(result.target, ".gitignore");
    assert_eq!(h.state.lock().unwrap().ignore_calls.len(), 1);
}

#[test]
fn log_walks_dag_and_attaches_badges() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(3));
        state
            .commits
            .insert(oid(3), meta(oid(3), 300, vec![oid(2)], "third"));
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![oid(1)], "second"));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "first"));
        state.refs = vec![
            RefInfo {
                name: "refs/heads/main".into(),
                target: oid(3),
                category: RefCategory::LocalBranch,
            },
            // Deliberately listed out of display order: the engine owns the order
            // the Log window renders chips in.
            RefInfo {
                name: "refs/remotes/origin/main".into(),
                target: oid(3),
                category: RefCategory::RemoteBranch,
            },
            RefInfo {
                name: "refs/tags/v3".into(),
                target: oid(3),
                category: RefCategory::Tag,
            },
            RefInfo {
                name: "refs/tags/v1".into(),
                target: oid(1),
                category: RefCategory::Tag,
            },
        ];
    }
    let repo_id = open(&h);
    let page = h
        .router
        .log(&repo_id, &[], &[], 2, &LogFilterDto::default())
        .unwrap();
    assert_eq!(page.commits.len(), 2);
    assert_eq!(page.commits[0].summary, "third");
    // Badges carry their ref class; `main` is the checked-out branch in the fake.
    assert_eq!(
        badge_names(&page.commits[0].refs),
        vec![
            ("main", RefKindDto::CurrentBranch),
            ("v3", RefKindDto::Tag),
            ("origin/main", RefKindDto::RemoteBranch),
        ]
    );
    assert!(page.has_more);
    let next = h
        .router
        .log(&repo_id, &page.frontier, &[], 2, &LogFilterDto::default())
        .unwrap();
    assert_eq!(next.commits.len(), 1);
    assert_eq!(
        badge_names(&next.commits[0].refs),
        vec![("v1", RefKindDto::Tag)]
    );
}

#[test]
fn log_detail_lists_every_ref_pointing_at_the_commit() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(3));
        state
            .commits
            .insert(oid(3), meta(oid(3), 300, vec![oid(2)], "third"));
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![oid(1)], "second"));
        state.refs = vec![
            RefInfo {
                name: "refs/heads/main".into(),
                target: oid(3),
                category: RefCategory::LocalBranch,
            },
            RefInfo {
                name: "refs/remotes/origin/main".into(),
                target: oid(3),
                category: RefCategory::RemoteBranch,
            },
            RefInfo {
                name: "refs/tags/v3".into(),
                target: oid(3),
                category: RefCategory::Tag,
            },
        ];
    }
    let repo_id = open(&h);
    // `oid(2)` is not the tip of any ref: the details pane must say so with an
    // empty list rather than inheriting the chips of the row above it.
    let middle = h.router.log_detail(&repo_id, &oid(2).to_hex()).unwrap();
    assert!(middle.refs.is_empty());

    // The row caps chips at three and hides the rest behind `+N`; the detail
    // payload is the uncapped list, so all three classes stay visible here.
    let tip = h.router.log_detail(&repo_id, &oid(3).to_hex()).unwrap();
    assert_eq!(
        badge_names(&tip.refs),
        vec![
            ("main", RefKindDto::CurrentBranch),
            ("v3", RefKindDto::Tag),
            ("origin/main", RefKindDto::RemoteBranch),
        ]
    );
}

#[test]
fn log_filter_and_frontier_dto_roundtrip() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(2));
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![oid(1)], "feat: login"));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "fix: crash"));
    }
    let repo_id = open(&h);
    let filter = LogFilterDto {
        user: None,
        text: Some("login".into()),
        hash: None,
        regex: false,
        match_case: false,
        ..LogFilterDto::default()
    };
    let page = h.router.log(&repo_id, &[], &[], 10, &filter).unwrap();
    assert_eq!(page.commits.len(), 1);
    assert_eq!(page.commits[0].summary, "feat: login");
    let frontier: Vec<LogFrontierDto> = page.frontier;
    assert!(frontier.iter().all(|entry| entry.id.len() == 40));

    // Regex and Match Case travel through the DTO into the domain matcher.
    let regex_filter = LogFilterDto {
        user: None,
        text: Some("^feat:".into()),
        hash: None,
        regex: true,
        match_case: true,
        ..LogFilterDto::default()
    };
    let page = h.router.log(&repo_id, &[], &[], 10, &regex_filter).unwrap();
    assert_eq!(page.commits.len(), 1);
    assert_eq!(page.commits[0].summary, "feat: login");
    let case_filter = LogFilterDto {
        user: None,
        text: Some("Feat".into()),
        hash: None,
        regex: false,
        match_case: true,
        ..LogFilterDto::default()
    };
    let page = h.router.log(&repo_id, &[], &[], 10, &case_filter).unwrap();
    assert!(page.commits.is_empty());
    let broken_filter = LogFilterDto {
        user: None,
        text: Some("(unclosed".into()),
        hash: None,
        regex: true,
        match_case: false,
        ..LogFilterDto::default()
    };
    let error = h
        .router
        .log(&repo_id, &[], &[], 10, &broken_filter)
        .unwrap_err();
    assert_eq!(error.code, "log.invalid_regex");
}

#[test]
fn branch_tree_marks_head_and_enriches_upstream() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(3));
        state.refs = vec![
            RefInfo {
                name: "refs/heads/main".into(),
                target: oid(3),
                category: RefCategory::LocalBranch,
            },
            RefInfo {
                name: "refs/heads/feature".into(),
                target: oid(2),
                category: RefCategory::LocalBranch,
            },
            RefInfo {
                name: "refs/remotes/origin/main".into(),
                target: oid(4),
                category: RefCategory::RemoteBranch,
            },
            RefInfo {
                name: "refs/tags/v1".into(),
                target: oid(1),
                category: RefCategory::Tag,
            },
        ];
        state.upstream = Some(Upstream {
            remote: "origin".into(),
            branch: "main".into(),
            remote_ref: "refs/remotes/origin/main".into(),
        });
        state.divergence = Divergence {
            ahead: 1,
            behind: 2,
        };
    }
    let repo_id = open(&h);
    let tree = h.router.branch_tree(&repo_id).unwrap();
    assert_eq!(tree.head.as_deref(), Some("main"));
    assert_eq!(tree.local.len(), 2);
    assert!(tree.local[0].is_head);
    assert_eq!(tree.local[0].upstream.as_ref().unwrap().remote, "origin");
    assert_eq!(tree.local[0].divergence.as_ref().unwrap().ahead, 1);
    assert_eq!(tree.remotes.len(), 1);
    assert_eq!(tree.remotes[0].branches[0].name, "main");
    assert_eq!(tree.tags[0].name, "v1");
}

#[test]
fn diff_and_commit_diff_render_hunks() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(3));
        state
            .unstaged
            .push(change("file.txt", ChangeKind::Modified, Stage::Unstaged));
        state
            .commits
            .insert(oid(3), meta(oid(3), 300, vec![oid(2)], "change"));
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![], "base"));
        state
            .blobs
            .insert((oid(2), "file.txt".into()), b"a\nb\n".to_vec());
        state
            .blobs
            .insert((oid(3), "file.txt".into()), b"a\nB\n".to_vec());
    }
    let repo_id = open(&h);
    let working = h
        .router
        .diff(&repo_id, "file.txt", &DiffBaselineDto::Head, None, None)
        .unwrap();
    assert_eq!(working.change_count, 1);
    let committed = h
        .router
        .commit_diff(&repo_id, &oid(3).to_hex(), "file.txt", None, None)
        .unwrap();
    assert_eq!(committed.change_count, 1);
    let error = h
        .router
        .diff(&repo_id, "missing.txt", &DiffBaselineDto::Head, None, None)
        .unwrap_err();
    assert_eq!(error.code, "diff.not_changed");
}

#[test]
fn commit_and_push_reports_all_phases() {
    let h = harness();
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
    let repo_id = open(&h);
    let pushed = h
        .router
        .commit_and_push(
            &repo_id,
            "msg",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(pushed.push, git_core::api::PushStatusDto::Pushed);

    // Reset worktree and try the no-upstream phase.
    {
        let mut state = h.state.lock().unwrap();
        state
            .unstaged
            .push(change("b.txt", ChangeKind::Modified, Stage::Unstaged));
        state.push = Ok(PushOutcome::NoUpstream {
            remote: Some("origin".into()),
            branch: "main".into(),
        });
    }
    let skipped = h
        .router
        .commit_and_push(
            &repo_id,
            "msg2",
            &["b.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(
        skipped.push,
        git_core::api::PushStatusDto::SkippedNoUpstream
    );
    assert_eq!(skipped.push_hint.unwrap().remote.as_deref(), Some("origin"));
}

#[test]
fn reveal_joins_repo_root_and_rejects_escape() {
    let h = harness();
    let repo_id = open(&h);
    let absolute = h.router.reveal(&repo_id, "src/main.rs").unwrap();
    assert!(Path::new(&absolute).ends_with(Path::new("src").join("main.rs")));
    let error = h.router.reveal(&repo_id, "../escape").unwrap_err();
    assert_eq!(error.code, "router.invalid_path");
}

#[test]
fn dispatch_covers_commands_and_rejects_bad_oids() {
    let h = harness();
    let value = h
        .router
        .dispatch(RepoCommand::Open {
            path: h._dir.path().to_str().unwrap().into(),
        })
        .unwrap();
    let repo_id = value["repoId"].as_str().unwrap().to_string();
    let error = h
        .router
        .dispatch(RepoCommand::LogDetail {
            repo_id: repo_id.clone(),
            id: "zz".into(),
        })
        .unwrap_err();
    assert_eq!(error.code, "router.invalid_oid");
    let unknown = h
        .router
        .dispatch(RepoCommand::BranchTree {
            repo_id: "nope".into(),
        })
        .unwrap_err();
    assert_eq!(unknown.code, "repo.not_found");
    let close = h.router.dispatch(RepoCommand::Close { repo_id }).unwrap();
    assert!(close.is_null());
}

/// Remote deletion is refused before any session/sync work happens (2.11.3):
/// the protected list guards the server-side branch exactly like the force-push
/// path guards the local one, and nothing may reach the network first.
#[test]
fn delete_remote_branch_rejects_protected_names() {
    let h = harness();
    h.router
        .set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    let repo_id = open(&h);
    let error = h
        .router
        .dispatch(RepoCommand::DeleteRemoteBranch {
            repo_id: repo_id.clone(),
            name: "main".into(),
            remote: None,
        })
        .unwrap_err();
    assert_eq!(error.code, "branch.protected");
    assert!(
        h.state.lock().unwrap().remote_deletes.is_empty(),
        "the push lane must stay untouched for a refused deletion"
    );
}

/// The settings page writes one document covering every repository, so a save has to
/// retarget the tabs that are already open (2.13.1 作用域 "保存后立即生效"). This is the
/// whole promise in one test: the repository override wins over the global list, an
/// empty override *subtracts* (un-protecting `main` for one repository while everyone
/// else keeps it), and 恢复全局 — the key simply vanishing from the next save — stops
/// enforcement again instead of leaving the old list in force.
#[test]
fn protected_branch_repository_override_beats_global_list() {
    let h = harness();
    let repo_id = open(&h);
    // The settings document keys its overrides by the repository identity the UI was
    // handed (`snapshot.repoRoot`, i.e. the `RepoId`), not by whatever string the caller
    // typed into the open dialog -- `settingsScope.ts` and `main.rs` both work that way,
    // so a test that keyed by the raw path would be asserting a key nothing ever writes.
    let repo = repo_id.clone();
    let delete = |name: &str| {
        h.router
            .dispatch(RepoCommand::DeleteRemoteBranch {
                repo_id: repo_id.clone(),
                name: name.into(),
                remote: None,
            })
            .map(|_| ())
    };

    // Baseline: the global list alone.
    h.router
        .set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    assert_eq!(
        delete("main").unwrap_err().code,
        "branch.protected",
        "the global list still protects a repository with no override"
    );

    // A repository override *replaces* the inherited list, so it can also add.
    h.router.set_protected_branch_overrides([(
        repo.to_string(),
        ProtectedBranches::new(["release/*".to_string()]),
    )]);
    assert_eq!(
        delete("release/2.0").unwrap_err().code,
        "branch.protected",
        "the repository's own list is enforced"
    );
    assert!(
        delete("main").is_ok(),
        "an override is a replacement, not an addition: `main` is free in this repository"
    );

    // The refusal names the layer and the rule, because the user's next step is
    // "which settings list do I open, and which line in it" (2.10.4).
    h.router
        .set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    let error = delete("release/2.0").unwrap_err();
    assert_eq!(error.code, "branch.protected");
    let context = error.context.unwrap_or_default();
    assert!(
        context.contains("repository") && context.contains("release/*"),
        "the refusal must point at the repository override and the pattern that fired: {context}"
    );
    assert!(
        !context.contains("main"),
        "the global list did not answer, so it must not appear in the detail: {context}"
    );

    // 恢复全局: the next save's document no longer carries the key, so the entry is
    // gone and the inherited list answers again.
    h.router.set_protected_branch_overrides([]);
    assert_eq!(
        delete("main").unwrap_err().code,
        "branch.protected",
        "dropping the override restores the inherited protection"
    );
    assert!(
        delete("release/2.0").is_ok(),
        "and the override's own rules stop applying: {:?}",
        h.state.lock().unwrap().remote_deletes.clone()
    );
}

/// An override may protect *nothing*: the user who cleared the list for one repository
/// chose that, and treating the empty list as "no override" would silently re-protect
/// `main` from the global default. `settings.rs` keeps the two documents apart; this
/// proves the router honors the difference.
#[test]
fn empty_repository_override_unprotects() {
    let h = harness();
    let repo_id = open(&h);
    h.router
        .set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    h.router
        .set_protected_branch_overrides([(repo_id.clone(), ProtectedBranches::new([]))]);

    h.router
        .dispatch(RepoCommand::DeleteRemoteBranch {
            repo_id: repo_id.clone(),
            name: "main".into(),
            remote: None,
        })
        .unwrap();
    assert_eq!(
        h.state.lock().unwrap().remote_deletes.as_slice(),
        [(None, "main".to_string())]
    );

    // A second repository that carries no key is untouched by the first one's choice.
    let other = tempfile::tempdir().unwrap();
    let other_id = h
        .router
        .open(other.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    assert_eq!(
        h.router
            .dispatch(RepoCommand::DeleteRemoteBranch {
                repo_id: other_id,
                name: "main".into(),
                remote: None,
            })
            .unwrap_err()
            .code,
        "branch.protected"
    );
}

/// Ref-name validation happens in the router, not in git: a malformed name is
/// an input error (`refname.invalid`), never a network round-trip or a raw
/// git stderr. This also blocks option-injection shapes such as `--help`.
#[test]
fn delete_remote_branch_rejects_invalid_ref_names() {
    let h = harness();
    let repo_id = open(&h);
    for name in ["", "bad..name", "-C"] {
        let error = h
            .router
            .dispatch(RepoCommand::DeleteRemoteBranch {
                repo_id: repo_id.clone(),
                name: name.into(),
                remote: None,
            })
            .unwrap_err();
        assert_eq!(error.code, "refname.invalid", "accepted {name:?}");
    }
    assert!(h.state.lock().unwrap().remote_deletes.is_empty());
}

/// A valid request reaches the sync lane with the remote forwarded verbatim and
/// answers with the refreshed snapshot (the command's result type is Snapshot,
/// matching the other mutations).
#[test]
fn delete_remote_branch_forwards_remote_and_emits_snapshot() {
    let h = harness();
    let repo_id = open(&h);
    let value = h
        .router
        .dispatch(RepoCommand::DeleteRemoteBranch {
            repo_id: repo_id.clone(),
            name: "feature/login".into(),
            remote: Some("upstream".into()),
        })
        .unwrap();
    assert_eq!(value["repoId"].as_str().unwrap(), repo_id);
    assert_eq!(
        h.state.lock().unwrap().remote_deletes,
        vec![(Some("upstream".to_string()), "feature/login".to_string())]
    );
}

/// A [`WatchStarter`] the test controls. It reports a fixed starting mode and keeps
/// the callback the router handed it, which is the only way to observe the
/// asynchronous half of the notice contract: with the production starter that
/// moment belongs to the OS, so "the overflow banner comes back down" would be
/// assertable only by winning a race against a real filesystem (DESIGN.md 4.4 /
/// 4.12.8).
///
/// [`Self::started`] hands back no handle — [`git_core::app::watcher::WatcherHandle`]
/// cannot be built outside its module, and inventing a constructor for the test would
/// put production lifetime in a test fixture. That is enough for every notice-contract
/// test, and Dropping a real handle is covered through [`harness_with_watching`].
///
/// [`Self::attached`] additionally keeps the handle the *real* watcher returns while
/// still reporting the scripted mode. That is what makes the router's
/// watcher-lifetime claims testable: `is_watched` keys on the stored handle, so only
/// with a handle in play can "parking released it" and "wake re-attached it" be told
/// apart from "the repository was never watched at all".
struct ScriptedStarter {
    notice: WatchNotice,
    attach: bool,
    /// One entry per repository the router asked to watch, in open order: the
    /// root it was given (a wrong root silently watches the wrong tree) and the
    /// callback for driving signals by hand.
    calls: Mutex<Vec<(std::path::PathBuf, Callback)>>,
}

impl ScriptedStarter {
    fn started(notice: WatchNotice) -> Arc<Self> {
        Self::with_attach(notice, false)
    }

    /// Scripted mode, real handle: see [`Self::attached`].
    fn attached(notice: WatchNotice) -> Arc<Self> {
        Self::with_attach(notice, true)
    }

    fn with_attach(notice: WatchNotice, attach: bool) -> Arc<Self> {
        Arc::new(Self {
            notice,
            attach,
            calls: Mutex::new(Vec::new()),
        })
    }

    /// Boxes the script into the router seam.
    fn as_starter(self: &Arc<Self>) -> WatchStarter {
        let this = Arc::clone(self);
        Arc::new(move |root, on_signal| {
            this.calls
                .lock()
                .unwrap()
                .push((root.to_path_buf(), on_signal.clone()));
            if !this.attach {
                return WatchStart {
                    handle: None,
                    notice: this.notice.clone(),
                };
            }
            // Only the handle is taken from the real start; the mode stays scripted, so
            // the notice assertions keep describing the scenario rather than this box.
            let real = git_core::app::watcher::start(root, move |signal| on_signal(signal));
            WatchStart {
                handle: real.handle,
                notice: this.notice.clone(),
            }
        })
    }

    fn starts(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    /// The root the router handed the `n`th watch, to pin that the second
    /// repository is not quietly watched through the first repository's tree.
    fn root(&self, n: usize) -> std::path::PathBuf {
        self.calls.lock().unwrap()[n].0.clone()
    }

    fn signal(&self, n: usize, signal: WatchSignal) {
        let callback = self.calls.lock().unwrap()[n].1.clone();
        callback(signal);
    }
}

fn harness_watched_by(starter: &Arc<ScriptedStarter>) -> Harness {
    let watch_starter = starter.as_starter();
    harness_build(move |router, _| router.with_watch_starter(watch_starter))
}

/// The same, with a session cap other than the default. The cap is a router knob
/// ([`RepoRouter::with_ledger_capacity`]) that production sets from settings and the
/// ledger enforces, so a test that wants a small workspace asks for it here rather than
/// opening [`git_core::app::suspension::MAX_OPEN_REPOS`] repositories.
fn harness_watched_by_cap(starter: &Arc<ScriptedStarter>, capacity: usize) -> Harness {
    let watch_starter = starter.as_starter();
    harness_build(move |router, _| {
        router
            .with_ledger_capacity(capacity)
            .with_watch_starter(watch_starter)
    })
}

/// A router with an explicit session cap and watching off.
fn harness_with_cap(capacity: usize) -> Harness {
    harness_build(move |router, _| router.with_ledger_capacity(capacity))
}

/// Everything the status strip has been told, oldest first.
fn watch_events(h: &Harness) -> Vec<WatchStatusEvent> {
    h.events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            ShellEvent::WatchChanged(notice) => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

/// The pushed `snapshot` events. Since DESIGN.md 4.10 split the payload out of the
/// push (round 63) these carry a `git_core::api::SnapshotNotice`, so a test that
/// cares about *which rows* arrived has to follow the notice with the pull
/// (`RepoRouter::fetch_snapshot`) — which is exactly the sequence the shell runs, and
/// why the assertions here read `status.total` instead of a row list.
fn snapshot_events(h: &Harness) -> Vec<git_core::api::SnapshotNotice> {
    h.events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Snapshot(notice) => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

/// The root the router hands a watcher. It is the canonicalized path, not the
/// string the caller typed (DESIGN.md 4.4): the session id, the watcher and the
/// scoped-recompute prefix have to agree on one spelling of the tree, and on
/// Windows `canonicalize` also adds the `\\?\` prefix. Comparing against it keeps
/// this honest on every platform instead of trusting one OS's path shape.
fn canonical(path: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap()
}

fn polling_notice() -> WatchNotice {
    // Free-form engine text on purpose: a degraded start normally carries what the
    // OS reported, and the router has to pass it through untouched.
    WatchNotice::chosen(WatchMode::Polling, Some("inotify quota exhausted".into()))
}

/// Watching off is the state every non-production build and every test harness is
/// in, so "no watcher" must look like an answer and not like a failure.
#[test]
fn watch_status_reports_disabled_when_nothing_is_started() {
    let h = harness();
    let opened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        opened.watch,
        WatchNoticeDto {
            mode: WatchModeDto::Disabled,
            detail: None,
        }
    );
    let value = h
        .router
        .dispatch(RepoCommand::WatchStatus {
            repo_id: opened.repo_id.clone(),
        })
        .unwrap();
    assert_eq!(value["mode"], "disabled");
    assert!(value["detail"].is_null());
    // Nothing to announce, so the strip must not have been sent anything either:
    // an empty notice would render an indicator for a healthy build.
    assert!(watch_events(&h).is_empty());

    let unknown = h
        .router
        .dispatch(RepoCommand::WatchStatus {
            repo_id: "nope".into(),
        })
        .unwrap_err();
    assert_eq!(unknown.code, "repo.not_found");
    // An empty id is not "a repository with no watcher"; it is no repository.
    assert_eq!(
        h.router.watch_status("").unwrap_err().code,
        "repo.not_found"
    );
}

/// The degraded open is the notice the whole status strip exists for: it has to
/// reach the window that is still waiting on the open answer *and* a window that
/// attaches later by asking (DESIGN.md 4.11 「降级轮询并提示」).
#[test]
fn degraded_watch_start_is_answered_and_announced_once() {
    let starter = ScriptedStarter::started(polling_notice());
    let h = harness_watched_by(&starter);
    let path = h._dir.path().to_str().unwrap();
    let opened = h.router.open(path).unwrap();

    assert_eq!(
        opened.watch,
        WatchNoticeDto {
            mode: WatchModeDto::Polling,
            detail: Some("inotify quota exhausted".into()),
        }
    );
    assert_eq!(
        h.router.watch_status(&opened.repo_id).unwrap(),
        opened.watch
    );
    let events = watch_events(&h);
    assert_eq!(events.len(), 1, "a degraded start is news once");
    assert_eq!(events[0].repo_id, opened.repo_id);
    assert_eq!(events[0].notice, opened.watch);
    assert_eq!(starter.root(0), canonical(h._dir.path()));

    // Re-opening a live tab must not respawn the watcher: `open` returns the
    // existing session's answer, so a second notice would flicker the strip and
    // — with the production starter — leak a second OS watch per activation.
    let again = h.router.open(path).unwrap();
    assert_eq!(again.watch, opened.watch);
    assert_eq!(starter.starts(), 1);
    assert_eq!(watch_events(&h).len(), 1);
}

/// A healthy watcher is not news, but it is still a queryable fact: a second
/// window attaching to the tab has to be able to tell "native" from "nothing is
/// watching" without waiting for a transition that may never come.
#[test]
fn native_watch_start_stays_quiet_and_queryable() {
    let starter = ScriptedStarter::started(WatchNotice::chosen(WatchMode::Native, None));
    let h = harness_watched_by(&starter);
    let opened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(opened.watch.mode, WatchModeDto::Native);
    assert!(opened.watch.detail.is_none());
    assert!(
        watch_events(&h).is_empty(),
        "a working watcher must not put anything on the strip"
    );
    assert_eq!(
        h.router.watch_status(&opened.repo_id).unwrap(),
        opened.watch
    );
}

/// Recovery is the notice no "is this worth showing?" filter would pass, so it has
/// to travel unconditionally — otherwise the banner an overflow raised can never
/// come down (DESIGN.md 5.7).
#[test]
fn watch_mode_transition_updates_the_query_and_the_strip() {
    let starter = ScriptedStarter::started(polling_notice());
    let h = harness_watched_by(&starter);
    let opened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(watch_events(&h).len(), 1);

    // The OS limit clears and the watcher reports the mode it serves in now.
    starter.signal(
        0,
        WatchSignal::Mode(WatchNotice::chosen(WatchMode::Native, None)),
    );
    let events = watch_events(&h);
    assert_eq!(events.len(), 2, "recovery is news to the strip");
    assert_eq!(
        events[1].notice,
        WatchNoticeDto {
            mode: WatchModeDto::Native,
            detail: None,
        }
    );
    assert_eq!(
        events[1].notice,
        h.router.watch_status(&opened.repo_id).unwrap(),
        "the query and the last event must never disagree"
    );

    // An overflow is degraded *and* detail-free: the mode alone has to carry it.
    starter.signal(
        0,
        WatchSignal::Mode(WatchNotice::chosen(WatchMode::Overflow, None)),
    );
    let events = watch_events(&h);
    assert_eq!(events.len(), 3);
    assert_eq!(events[2].notice.mode, WatchModeDto::Overflow);
    assert!(WatchMode::Overflow.is_degraded());
    assert_eq!(
        h.router.watch_status(&opened.repo_id).unwrap().mode,
        WatchModeDto::Overflow
    );
}

/// The callback is the only thing a watcher can do besides report its mode: it has
/// to turn a coalesced burst into a scoped recompute and a lost burst boundary
/// into a full one, or the change list silently keeps showing deleted files
/// (DESIGN.md 4.4 / 5.7's 全量 branch).
#[test]
fn watcher_signals_drive_scoped_then_full_refreshes() {
    let starter = ScriptedStarter::started(WatchNotice::chosen(WatchMode::Native, None));
    let h = harness_watched_by(&starter);
    {
        let mut state = h.state.lock().unwrap();
        state
            .unstaged
            .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
        state
            .unstaged
            .push(change("b.txt", ChangeKind::Modified, Stage::Unstaged));
    }
    let opened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(snapshot_events(&h).len(), 1, "the open answer");

    // A new file appears outside the burst's scope; the scoped recompute keeps the
    // cached row for the path it did not rescan. The burst carries absolute paths,
    // which the session resolves against the repository root — the same spelling
    // the watcher produces, so a scope that fails to resolve here would silently
    // degrade into a full recompute and this test would prove nothing.
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("c.txt", ChangeKind::Untracked, Stage::Unstaged));
    starter.signal(
        0,
        WatchSignal::Changed {
            paths: vec![canonical(h._dir.path()).join("a.txt")],
            full: false,
        },
    );
    let after_burst = snapshot_events(&h).pop().expect("burst refreshes");
    assert_eq!(after_burst.repo_id, opened.repo_id);
    // The rows themselves are the pull's job (DESIGN.md 4.10), so this is where the
    // shell would ask — and the point of the assertion is that the answer is the
    // *cached* set: a.txt rescanned, b.txt carried over untouched.
    let rows = h.router.fetch_snapshot(&opened.repo_id).unwrap();
    let paths: Vec<&str> = rows
        .changes
        .iter()
        .map(|change| change.path.as_str())
        .collect();
    assert_eq!(paths, vec!["a.txt", "b.txt"]);
    assert_eq!(
        rows.generation, after_burst.generation,
        "the pull replays the generation the notice published, never a new one"
    );
    assert_eq!(
        rows.status.total as usize, after_burst.status.total as usize,
        "the count the notice advertised is the number of rows the pull returns"
    );

    // The lost marker means "whatever happened in the gap is unknown", so the only
    // correct answer is to recompute everything — c.txt has to appear.
    starter.signal(
        0,
        WatchSignal::Changed {
            paths: Vec::new(),
            full: true,
        },
    );
    let after_overflow = snapshot_events(&h).pop().expect("full refresh");
    assert_eq!(after_overflow.status.total, 3);
    assert_eq!(
        h.router
            .fetch_snapshot(&opened.repo_id)
            .unwrap()
            .changes
            .len(),
        3
    );
    assert_eq!(snapshot_events(&h).len(), 3);
}

/// Notices are per repository: the second tab must not inherit the first tab's
/// degraded state, and closing a tab must retire its notice instead of letting it
/// be replayed onto a repository opened later under the same id.
#[test]
fn watch_notices_are_per_repository_and_dropped_on_close() {
    let starter = ScriptedStarter::started(polling_notice());
    let h = harness_watched_by(&starter);
    let first = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    let second_dir = tempfile::tempdir().unwrap();
    let second = h.router.open(second_dir.path().to_str().unwrap()).unwrap();
    assert_ne!(first.repo_id, second.repo_id);
    assert_eq!(starter.starts(), 2);
    assert_eq!(starter.root(1), canonical(second_dir.path()));

    // One degraded start per repository, each naming its own tab. Opening the second tab
    // also parks the first, which is its own notice — so the check is per repository
    // rather than a count over the whole stream: the property being pinned is that no
    // repository inherits another's mode, not how many messages the bus carried.
    let events = watch_events(&h);
    let notices_for = |repo_id: &str| -> Vec<WatchNoticeDto> {
        events
            .iter()
            .filter(|event| event.repo_id == repo_id)
            .map(|event| event.notice.clone())
            .collect()
    };
    let polling = WatchNoticeDto::from(&polling_notice());
    let parked = WatchNoticeDto {
        mode: WatchModeDto::Parked,
        detail: None,
    };
    assert_eq!(
        notices_for(&first.repo_id),
        vec![polling.clone(), parked],
        "the tab that was pushed into the background reports why it stopped updating"
    );
    assert_eq!(
        notices_for(&second.repo_id),
        vec![polling],
        "and the new tab's notice is its own watch, not the first tab's"
    );

    h.router.close(&first.repo_id).unwrap();
    assert_eq!(
        h.router.watch_status(&first.repo_id).unwrap_err().code,
        "repo.not_found"
    );
    assert_eq!(
        h.router.watch_status(&second.repo_id).unwrap().mode,
        WatchModeDto::Polling,
        "closing one tab cannot degrade or heal another"
    );
    assert_eq!(
        watch_events(&h).len(),
        events.len(),
        "close is not an announcement"
    );

    // Re-opening starts a fresh watch decision rather than reusing the retired one — and
    // because opening is a claim, it also retires the other tab's watcher. Both halves are
    // news, so the check is per repository again: what matters is that the reopened tab's
    // third notice is a fresh `polling` rather than the notice recorded before its close.
    let reopened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(reopened.repo_id, first.repo_id);
    assert_eq!(starter.starts(), 3);
    let after = watch_events(&h);
    let reopened_notices: Vec<WatchModeDto> = after
        .iter()
        .filter(|event| event.repo_id == first.repo_id)
        .map(|event| event.notice.mode)
        .collect();
    assert_eq!(
        reopened_notices,
        vec![
            WatchModeDto::Polling,
            WatchModeDto::Parked,
            WatchModeDto::Polling
        ],
        "the retired notice is not replayed onto a repository opened again under the same id"
    );
    assert_eq!(
        after
            .iter()
            .filter(|event| event.repo_id == second.repo_id)
            .count(),
        2,
        "and the tab the reopen pushed into the background says so"
    );
}

/// The builder production actually uses. Unlike the scripted starter this is the
/// real `notify` backend on a real directory, so it is the only place that proves
/// a native watch can be acquired and, more importantly, released: a router that
/// leaked handles would eventually refuse to watch anything at all.
#[test]
fn production_watcher_starts_serves_and_stops() {
    let h = harness_with_watching();
    std::fs::write(h._dir.path().join("a.txt"), b"first").unwrap();
    let opened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    // Whatever this OS offers, the answer must be a mode the strip can render: an
    // unusable path is a degraded notice, never a silent `native`.
    let notice = h.router.watch_status(&opened.repo_id).unwrap();
    assert_eq!(notice.mode, opened.watch.mode);
    assert_eq!(
        notice.mode == WatchModeDto::Native,
        opened.watch.detail.is_none(),
        "only a degraded notice carries an explanation"
    );
    if notice.mode != WatchModeDto::Native {
        let detail = notice.detail.clone().expect("degraded explains itself");
        assert!(!detail.is_empty());
        assert_eq!(watch_events(&h).len(), 1, "degraded start is announced");
    } else {
        assert!(watch_events(&h).is_empty());
    }

    // A real edit reaches the shell through the real backend. The fake engine does
    // not scan the filesystem, so the engine's answer is added *before* the write:
    // if the watcher's burst landed first, the refresh it triggered would not see
    // the new row and nothing else would ever announce it. What is under test is
    // that the write makes the router ask for a snapshot, not what the engine says.
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("b.txt", ChangeKind::Untracked, Stage::Unstaged));
    std::fs::write(h._dir.path().join("b.txt"), b"second").unwrap();
    // Bound by the watcher's own timings rather than an arbitrary sleep: the worst
    // path is a polling backend that has just polled (one `POLL_INTERVAL` to notice)
    // followed by the coalescer's trailing window, and four intervals plus two
    // debounce windows leaves room for thread scheduling on a loaded CI machine.
    let deadline = std::time::Instant::now()
        + POLL_INTERVAL * 4
        + std::time::Duration::from_millis(DEBOUNCE_MS * 2);
    let mut served = false;
    while std::time::Instant::now() < deadline {
        // Two halves, both needed. The second notice is the proof the write reached the
        // router — the open answer is the only other one this repository has ever been
        // given, and it counted the zero rows the fake held then, so `total == 1` names
        // the single row this test pushed rather than a guessed number. The pull is the
        // proof the shell can then read the row the notice counted (DESIGN.md 4.10):
        // checking the notice alone would leave the payload lane untested, and checking
        // the pull alone would pass on a fresh scan with no watcher involved at all.
        served = snapshot_events(&h).iter().skip(1).any(|notice| {
            notice.status.total == 1
                && h.router
                    .fetch_snapshot(&opened.repo_id)
                    .map(|rows| rows.changes.iter().any(|change| change.path == "b.txt"))
                    .unwrap_or(false)
        });
        if served {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        served,
        "watch mode {:?} must deliver a change event",
        notice.mode
    );

    // Closing releases the handle with the session, and the notice goes with it.
    h.router.close(&opened.repo_id).unwrap();
    assert_eq!(
        h.router.watch_status(&opened.repo_id).unwrap_err().code,
        "repo.not_found"
    );
}

#[test]
fn incremental_refresh_only_rescans_dirty_paths() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state
            .unstaged
            .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
        state
            .unstaged
            .push(change("b.txt", ChangeKind::Modified, Stage::Unstaged));
    }
    let repo_id = open(&h);
    h.router.snapshot(&repo_id).unwrap();
    // A new file appears but its path is not part of this dirty set; the
    // untouched b.txt row must survive from the cached snapshot.
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("c.txt", ChangeKind::Untracked, Stage::Unstaged));
    let dirty = vec![h._dir.path().join("a.txt")];
    let snapshot = h.router.refresh_paths(&repo_id, &dirty).unwrap();
    let paths: Vec<&str> = snapshot
        .changes
        .iter()
        .map(|change| change.path.as_str())
        .collect();
    assert_eq!(paths, vec!["a.txt", "b.txt"]);
    let all = h.router.refresh(&repo_id).unwrap();
    assert_eq!(all.changes.len(), 3);
}

#[test]
fn undo_restores_checkout_branch_and_refuses_stale_refs() {
    let h = harness_with_undo();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(2));
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![oid(1)], "main tip"));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "base"));
        state.refs = vec![
            RefInfo {
                name: "refs/heads/main".into(),
                target: oid(2),
                category: RefCategory::LocalBranch,
            },
            RefInfo {
                name: "refs/heads/feature".into(),
                target: oid(1),
                category: RefCategory::LocalBranch,
            },
        ];
    }
    let repo_id = open(&h);
    h.router.checkout_branch(&repo_id, "feature").unwrap();
    let state = h.router.undo_state(&repo_id).unwrap();
    let record = state.record.expect("checkout recorded");
    assert_eq!(record.kind, "checkout");
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::Allowed
    );

    let snapshot = h.router.undo_last(&repo_id).unwrap();
    assert_eq!(snapshot.head_branch.as_deref(), Some("main"));
    assert_eq!(snapshot.head.as_deref(), Some(oid(2).to_hex().as_str()));
    let history = h.router.undo_history(&repo_id, 10).unwrap();
    assert!(history.records.is_empty(), "undone record is consumed");

    // A later rewrite of the branch makes the remaining record stale.
    h.router.checkout_branch(&repo_id, "feature").unwrap();
    h.state
        .lock()
        .unwrap()
        .refs
        .iter_mut()
        .find(|reference| reference.name == "refs/heads/main")
        .unwrap()
        .target = oid(3);
    let state = h.router.undo_state(&repo_id).unwrap();
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::StaleRefs
    );
    let error = h.router.undo_last(&repo_id).unwrap_err();
    assert_eq!(error.code, "undo.stale");
}

/// Undoing a **detached** checkout (a tag's "checkout as detached HEAD" and the
/// commit log's checkout-revision both land here via `checkout_revision` →
/// `write.checkout`). The branch lane shipped that menu and flagged this behaviour
/// as unverified, so it is now asserted rather than reasoned about.
///
/// The load-bearing case is *re-attaching* HEAD. A detached state has
/// `head_ref = None` and HEAD stops being a symbolic ref, so an undo that only knew
/// "old tip oid" would leave HEAD detached at the old commit — a snapshot that looks
/// right (`head` matches) while the user's branch is silently gone, and the next
/// commit would be born on no branch at all. `restore_refs` therefore branches on
/// `head_ref` and calls `checkout_branch` for an attached "before"
/// (`app/session.rs`); this test is what keeps that branch load-bearing. The reverse
/// direction is asserted too, because the menu's other shape is detaching from an
/// already-detached HEAD, where `head_ref` is `None` on both sides.
#[test]
fn undo_reattaches_head_after_a_detached_checkout() {
    let h = harness_with_undo();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(2));
        state.branch = Some("main".to_string());
        state
            .commits
            .insert(oid(2), meta(oid(2), 200, vec![oid(1)], "main tip"));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "base"));
        state
            .commits
            .insert(oid(9), meta(oid(9), 150, vec![oid(1)], "tagged"));
        state.refs = vec![
            RefInfo {
                name: "refs/heads/main".into(),
                target: oid(2),
                category: RefCategory::LocalBranch,
            },
            RefInfo {
                name: "refs/heads/feature".into(),
                target: oid(1),
                category: RefCategory::LocalBranch,
            },
        ];
    }
    let repo_id = open(&h);

    h.router
        .checkout_revision(&repo_id, &oid(9).to_hex())
        .unwrap();
    let detached = h.router.refresh(&repo_id).unwrap();
    assert!(detached.detached, "the checkout detached HEAD");
    assert_eq!(detached.head_branch, None);

    let state = h.router.undo_state(&repo_id).unwrap();
    let record = state
        .record
        .expect("a detached checkout is still a ref move");
    assert_eq!(record.kind, "checkout");
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::Allowed
    );

    let snapshot = h.router.undo_last(&repo_id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(oid(2).to_hex().as_str()));
    assert_eq!(snapshot.head_branch.as_deref(), Some("main"));
    assert!(!snapshot.detached, "undo re-attaches, not just re-points");

    // Detached → detached: nothing to re-attach, so the undo has to land on the old
    // commit and stay detached instead of inventing a branch for it.
    h.router
        .checkout_revision(&repo_id, &oid(1).to_hex())
        .unwrap();
    h.router
        .checkout_revision(&repo_id, &oid(9).to_hex())
        .unwrap();
    let snapshot = h.router.undo_last(&repo_id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(oid(1).to_hex().as_str()));
    assert!(snapshot.detached);
    assert_eq!(snapshot.head_branch, None);
}

#[test]
fn stage_hunks_builds_cached_patch_for_selected_hunk() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.head = Some(oid(1));
        state
            .commits
            .insert(oid(1), meta(oid(1), 100, vec![], "base"));
        state
            .unstaged
            .push(change("file.txt", ChangeKind::Modified, Stage::Unstaged));
    }
    let repo_id = open(&h);
    // No viewer: the partition gate is inert and the context falls to the design
    // default, which is what the fake fixture's single hunk was written against.
    h.router
        .stage_hunks(&repo_id, "file.txt", &[0], None, None)
        .unwrap();
    let state = h.state.lock().unwrap();
    let (patch, cached, three_way) = state.last_patch.clone().expect("apply_patch called");
    assert!(cached);
    assert!(!three_way);
    assert!(patch.contains("+B"));
    assert!(patch.contains("--- a/file.txt"));
}

/// The preview request the router forwards verbatim plus the answer it hands
/// back — one file, one verdict, enough shape to prove nothing is rewritten on
/// the way through the JSON boundary.
fn preview_fixture() -> PatchPreview {
    PatchPreview {
        verdict: PatchVerdict::Clean,
        files: vec![PatchFilePreview {
            path: "dir/new.txt".into(),
            old_path: Some("dir/old.txt".into()),
            kind: PatchChangeKind::Renamed,
            status: PatchFileStatus::Applies,
            additions: None,
            deletions: Some(0),
        }],
        cached: true,
        summary: vec![" rename dir/{old.txt => new.txt} (100%)".into()],
    }
}

#[test]
fn preview_patch_forwards_request_and_answers_through_the_wire_command() {
    let h = harness();
    h.state.lock().unwrap().preview = Some(preview_fixture());
    let repo_id = open(&h);
    let request = PatchRequestDto {
        patch: "diff --git a/dir/old.txt b/dir/new.txt\n".into(),
        cached: true,
        three_way: false,
    };
    // Dispatch through the JSON wire form, not the typed command: `previewPatch`
    // as a wire name and `repoId`/`threeWay` in camelCase are what the UI
    // actually sends, and only this direction catches a field the frontend
    // would have to hand-mirror wrongly.
    let wire = serde_json::json!({
        "type": "previewPatch",
        "repoId": repo_id,
        "request": { "patch": request.patch, "cached": true, "threeWay": false },
    });
    let value = h
        .router
        .dispatch(serde_json::from_value::<RepoCommand>(wire).expect("wire form deserializes"))
        .expect("preview dispatch");
    let dto: PatchPreviewDto = serde_json::from_value(value).expect("preview answer");
    assert_eq!(dto.verdict, PatchVerdictDto::Clean);
    assert!(dto.cached, "the request's cached flag is echoed back");
    assert!(!dto.three_way);
    assert_eq!(dto.files.len(), 1);
    assert_eq!(dto.files[0].old_path.as_deref(), Some("dir/old.txt"));
    // The engine saw exactly the bytes and flags the wire carried.
    {
        let state = h.state.lock().unwrap();
        assert_eq!(
            state.preview_calls,
            vec![(request.patch.clone(), true, false)]
        );
    }

    // The trust gate (D22): a repo whose audit reports an executable key must
    // refuse the preview until `accept_trust` — a "read-only" verdict computed
    // by running the repo's own clean/smudge filters is not read-only. The
    // report is armed before the session opens so the session's one-shot audit
    // caches the restricted answer.
    h.state.lock().unwrap().trust_report = git_core::domain::trust::TrustReport {
        executable_keys: vec!["core.fsmonitor".into()],
        ..Default::default()
    };
    let restricted = open_extra(&h, "restricted");
    let error = h
        .router
        .preview_patch(&restricted, &request)
        .expect_err("untrusted preview is refused");
    assert_eq!(error.message_key, "repo.restricted");
    h.router.accept_trust(&restricted).unwrap();
    let answered = h.router.preview_patch(&restricted, &request).unwrap();
    assert_eq!(answered.verdict, PatchVerdictDto::Clean);

    // The session-level empty-input refusal runs before any engine call, so the
    // dialog's Apply and Preview buttons agree about what counts as a patch
    // without spawning anything.
    let calls_before = h.state.lock().unwrap().preview_calls.len();
    let error = h
        .router
        .preview_patch(
            &repo_id,
            &PatchRequestDto {
                patch: "  \n".into(),
                cached: false,
                three_way: false,
            },
        )
        .expect_err("empty patch is refused");
    assert_eq!(error.message_key, "patch.empty");
    assert_eq!(
        h.state.lock().unwrap().preview_calls.len(),
        calls_before,
        "the empty refusal must not reach the engine"
    );
}

#[test]
fn commit_and_push_surfaces_push_failure_without_losing_commit() {
    let h = harness();
    h.state
        .lock()
        .unwrap()
        .unstaged
        .push(change("a.txt", ChangeKind::Modified, Stage::Unstaged));
    h.state.lock().unwrap().push =
        Err(GitError::new("E_PUSH_REJECTED", "push.rejected").with_context("non-fast-forward"));
    let repo_id = open(&h);
    let result = h
        .router
        .commit_and_push(
            &repo_id,
            "msg",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(result.push, git_core::api::PushStatusDto::Failed);
    assert_eq!(result.push_error.unwrap().message_key, "push.rejected");
    let snapshot = h.router.snapshot(&repo_id).unwrap();
    assert!(
        snapshot.changes.is_empty(),
        "commit must survive push failure"
    );
}

fn ignored_row(path: &str, directory: bool, rule: Option<IgnoreRule>) -> IgnoredFile {
    let file = IgnoredFile::new(RepoPath::new(path).unwrap(), directory);
    match rule {
        Some(rule) => file.with_rule(rule),
        None => file,
    }
}

#[test]
fn ignored_listing_is_served_by_the_read_fallback_lane() {
    // The gix lane leaves `ignored_files` unimplemented on purpose; per D21 the
    // session retries exactly this method on the system-git lane, and the router
    // must not require trust for a read-only explanation (2.11.1).
    let cli = Arc::new(Mutex::new(FakeState::default()));
    cli.lock().unwrap().ignored = Some(vec![
        ignored_row(
            "build/",
            true,
            Some(IgnoreRule::new(".gitignore", 1, "build/")),
        ),
        ignored_row(
            "app.log",
            false,
            Some(IgnoreRule::new(".gitignore", 2, "*.log")),
        ),
        // Collapsed directory with no rule of its own: kept, unknown provenance.
        ignored_row("logs/", true, None),
    ]);
    let h = harness_with_read_fallback(cli);
    let repo_id = open(&h);
    let list = h.router.list_ignored(&repo_id).unwrap();
    assert!(!list.truncated);
    let paths: Vec<&str> = list.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["app.log", "build", "logs"],
        "engine owns the order"
    );
    assert!(
        list.entries[0].rule.pattern.as_deref() == Some("*.log"),
        "{:?}",
        list.entries[0]
    );
    assert!(
        list.entries[1].directory,
        "collapsed directory stays a directory"
    );
    assert!(list.entries[2].rule.pattern.is_none());
    // The same command through the dispatcher the palette and UI use.
    let value = h
        .router
        .dispatch(RepoCommand::ListIgnored {
            repo_id: repo_id.clone(),
        })
        .unwrap();
    assert_eq!(value["entries"][0]["path"], "app.log");
    assert_eq!(value["entries"][0]["rule"]["pattern"], "*.log");
    assert_eq!(value["truncated"], false);
}

#[test]
fn ignored_listing_truncates_to_a_sorted_prefix() {
    let cli = Arc::new(Mutex::new(FakeState::default()));
    let count = MAX_IGNORED_FILES + 3;
    // Fed in reverse order on purpose: the survivor set has to be the first 500
    // paths alphabetically, not whichever rows the engine printed first.
    cli.lock().unwrap().ignored = Some(
        (0..count)
            .rev()
            .map(|index| ignored_row(&format!("node_modules/pkg{index:04}/index.js"), false, None))
            .collect(),
    );
    let h = harness_with_read_fallback(cli);
    let repo_id = open(&h);
    let list = h.router.list_ignored(&repo_id).unwrap();
    assert_eq!(list.entries.len(), MAX_IGNORED_FILES);
    assert!(
        list.truncated,
        "the UI shows a footnote only if the flag is set"
    );
    assert_eq!(
        list.entries.first().unwrap().path,
        "node_modules/pkg0000/index.js"
    );
    assert_eq!(
        list.entries.last().unwrap().path,
        format!("node_modules/pkg{:04}/index.js", MAX_IGNORED_FILES - 1)
    );
}

#[test]
fn ignored_listing_without_a_fallback_says_not_implemented() {
    // An empty list here would read as "nothing is ignored" -- the exact lie the
    // feature exists to prevent, so the error must survive to the caller.
    let h = harness();
    let repo_id = open(&h);
    let error = h.router.list_ignored(&repo_id).unwrap_err();
    assert_eq!(error.code, "E_NOT_IMPLEMENTED");
    assert_eq!(error.message_key, "error.not_implemented");
}

// ---------------------------------------------------------------------------------------
// Tab lifecycle: the single-Active model (DESIGN.md 4.7 / 5.6)
// ---------------------------------------------------------------------------------------

/// Everything the engine announced about tab lifecycle, oldest first.
fn tab_events(h: &Harness) -> Vec<TabStateDto> {
    h.events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TabChanged(state) => Some(state.clone()),
            _ => None,
        })
        .collect()
}

/// Opens a second repository that really is a second one: the router keys a session by
/// canonicalized path, so two tabs need two directories. The tree contents are
/// irrelevant — every lane here is faked — only the path has to exist for
/// `canonicalize` and for the watcher root.
fn open_extra(h: &Harness, name: &str) -> String {
    let dir = h._dir.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    h.router.open(dir.to_str().unwrap()).unwrap().repo_id
}

/// One click on a second tab has to move *two* tabs, and both halves are news.
///
/// A shell that only heard "this tab is now active" would keep drawing a live watcher on
/// the repository the user left behind — its watcher is gone, so its change list would
/// silently stop updating while the badge still claimed everything was fine (DESIGN.md
/// 4.7 「切走标签 → Suspended」, 5.6's Suspended row). The parked predecessor is
/// therefore pushed first: a shell that applied the two in the other order would end up
/// with the tab it just clicked marked parked.
#[test]
fn activating_a_second_tab_parks_the_first_and_announces_both() {
    let h = harness();
    let first = open(&h);
    let second = open_extra(&h, "second");

    // Opening is itself a claim (see `claim_active`), so by the time both are open the
    // second one already holds the slot and the first is parked.
    let tabs = h.router.tabs_state().unwrap();
    assert_eq!(tabs.active.as_deref(), Some(second.as_str()));
    let by_id = lifecycle_by_id(&tabs);
    assert_eq!(by_id.len(), 2, "both tabs are reported");
    assert_eq!(by_id[first.as_str()], TabLifecycleDto::Suspended);
    assert_eq!(by_id[second.as_str()], TabLifecycleDto::Active);

    // Click back to the first: it wakes, and the second is parked.
    h.events.lock().unwrap().clear();
    let answer = h.router.activate_tab(&first).unwrap();
    assert_eq!(
        answer,
        TabStateDto {
            repo_id: first.clone(),
            state: TabLifecycleDto::Active,
        },
        "the command returns the state the click actually produced, not the one requested"
    );

    let announced = tab_events(&h);
    assert_eq!(announced.len(), 2, "both halves of the swap are news");
    assert_eq!(
        announced[0],
        TabStateDto {
            repo_id: second.clone(),
            state: TabLifecycleDto::Suspended,
        },
        "the tab being left is announced first"
    );
    assert_eq!(announced[1], answer);

    let tabs = h.router.tabs_state().unwrap();
    assert_eq!(tabs.active.as_deref(), Some(first.as_str()));
    let by_id = lifecycle_by_id(&tabs);
    assert_eq!(by_id[first.as_str()], TabLifecycleDto::Active);
    assert_eq!(by_id[second.as_str()], TabLifecycleDto::Suspended);
}

/// The engine's tab list keyed by repository id.
///
/// Keyed rather than zipped positionally because the session map is a `HashMap`: the
/// order the engine reports tabs in is an implementation detail, and an assertion that
/// relies on it would fail at random rather than on a real regression.
fn lifecycle_by_id(tabs: &git_core::api::TabsStateDto) -> BTreeMap<&str, TabLifecycleDto> {
    tabs.tabs
        .iter()
        .map(|tab| (tab.repo_id.as_str(), tab.state))
        .collect()
}

/// Activating the tab that is already Active announces one thing and one thing only.
///
/// This is reachable in production, not just in tests: a session restore opens several
/// repositories and then activates the one it is showing, and a shell that resyncs after
/// a rejected click re-activates the current tab. The engine answers every claim with the
/// claimed tab's own state (`claim_active` always pushes it) because that is the event a
/// lagging window needs to converge; what it must *not* do is also announce the
/// neighbours. A park/claim pair per activation would repaint every other badge — and
/// flicker a parked tab's watcher indicator — on a click that changed nothing.
#[test]
fn re_activating_the_current_tab_announces_only_itself() {
    let h = harness();
    let first = open(&h);
    let second = open_extra(&h, "second");
    h.router.activate_tab(&first).unwrap();
    h.events.lock().unwrap().clear();

    let answer = h.router.activate_tab(&first).unwrap();
    assert_eq!(answer.state, TabLifecycleDto::Active);
    assert_eq!(
        tab_events(&h),
        vec![TabStateDto {
            repo_id: first.clone(),
            state: TabLifecycleDto::Active,
        }],
        "the repeat claim confirms the slot instead of churning the other tab"
    );
    assert_eq!(
        lifecycle_by_id(&h.router.tabs_state().unwrap())[second.as_str()],
        TabLifecycleDto::Suspended,
        "and the background tab really is untouched"
    );
    // Re-opening the same path is the other no-op path: the session is reused, nobody is
    // parked, and the claim is simply confirmed on the stream. The engine deliberately
    // answers *every* claim with the claimed tab's state instead of trying to notice that
    // nothing moved — a subscriber that missed an event converges by replay, and a
    // "only if it changed" test here would duplicate the state machine to save one
    // idempotent reducer write.
    h.events.lock().unwrap().clear();
    let again = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(again.repo_id, first);
    assert_eq!(
        tab_events(&h),
        vec![TabStateDto {
            repo_id: first.clone(),
            state: TabLifecycleDto::Active,
        }],
        "the repeat open confirms the same claim and says nothing about the other tab"
    );
    assert_eq!(
        lifecycle_by_id(&h.router.tabs_state().unwrap())[second.as_str()],
        TabLifecycleDto::Suspended,
        "which is a confirmation, not a repainted state machine"
    );
}

/// An unknown or empty id is not "a tab that failed to activate"; it is no tab.
#[test]
fn activate_and_tabs_status_reject_unknown_ids() {
    let h = harness();
    let opened = open(&h);
    // The empty id is rejected before the session map is consulted (`repo_id`), and an
    // id the engine has never heard of is rejected by the membership check — both have
    // to answer `repo.not_found` so the shell's one repair path (resync) fires for both.
    for bogus in ["", "C:/not/open"] {
        let error = h.router.activate_tab(bogus).unwrap_err();
        assert_eq!(error.code, "repo.not_found", "for {bogus:?}");
    }
    // Activating has to leave the working tab alone when it fails.
    assert_eq!(
        h.router.tabs_state().unwrap().active.as_deref(),
        Some(opened.as_str())
    );
}

/// The engine's whole answer, for a shell that attached after the events were emitted
/// (DESIGN.md 4.12.3 事件与查询双通道).
#[test]
fn tabs_status_lists_every_session_and_names_the_active_one() {
    let h = harness();
    let empty = h.router.tabs_state().unwrap();
    assert!(empty.tabs.is_empty());
    assert_eq!(empty.active, None, "no tab, so no Active slot");

    let first = open(&h);
    let second = open_extra(&h, "second");
    let third = open_extra(&h, "third");
    h.router.activate_tab(&first).unwrap();

    let tabs = h.router.tabs_state().unwrap();
    assert_eq!(tabs.active.as_deref(), Some(first.as_str()));
    let by_id = lifecycle_by_id(&tabs);
    assert_eq!(by_id.len(), 3, "every open session is listed");
    assert_eq!(by_id[first.as_str()], TabLifecycleDto::Active);
    // The two the user is not looking at are parked *and listed*: `closed` is absent
    // from this list by contract, so a background tab must never look evicted here.
    assert_eq!(by_id[second.as_str()], TabLifecycleDto::Suspended);
    assert_eq!(by_id[third.as_str()], TabLifecycleDto::Suspended);
    assert!(
        !by_id
            .values()
            .any(|state| *state == TabLifecycleDto::Closed),
        "a closed tab is absent from the list rather than listed as closed"
    );
}

/// A parked repository reports `parked`, not the mode its dead watcher last had.
///
/// The status strip reads this answer (`watchStatus`) whenever a tab becomes visible, and
/// DESIGN.md 4.4 asks it to say how changes are *currently* detected. Replaying the last
/// `native` notice would tell the user that a repository whose watcher was released on
/// 挂起 is being watched — the one lie this notice exists to prevent.
#[test]
fn parking_replaces_the_watch_notice_with_parked() {
    let starter = ScriptedStarter::attached(WatchNotice::chosen(WatchMode::Native, None));
    let h = harness_watched_by(&starter);
    let first = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        first.watch,
        WatchNoticeDto {
            mode: WatchModeDto::Native,
            detail: None,
        }
    );
    // A healthy start is deliberately not pushed, so the strip shows nothing.
    assert!(watch_events(&h).is_empty());

    let second = open_extra(&h, "second");
    // Parked, not `disabled`: the difference is that nothing is wrong and the mode comes
    // back on its own when the tab is clicked.
    assert_eq!(
        h.router.watch_status(&first.repo_id).unwrap(),
        WatchNoticeDto {
            mode: WatchModeDto::Parked,
            detail: None,
        }
    );
    assert_eq!(
        h.router.watch_status(&second).unwrap(),
        WatchNoticeDto {
            mode: WatchModeDto::Native,
            detail: None,
        },
        "the repository being looked at keeps its watcher"
    );

    let events = watch_events(&h);
    assert_eq!(events.len(), 1, "parking is news exactly once");
    assert_eq!(events[0].repo_id, first.repo_id);
    assert_eq!(events[0].notice.mode, WatchModeDto::Parked);
    // And the notice survives as the answer for a second window that asks later —
    // `park_tab` records before it pushes.
    assert_eq!(
        h.router.watch_status(&first.repo_id).unwrap(),
        events[0].notice
    );
    assert_eq!(starter.starts(), 2, "one watcher per repository opened");
}

/// Clicking back restarts the watcher; the state flip alone would leave a woken tab
/// that never learns about edits (DESIGN.md 4.7 「切回标签 → Active」 + 4.4).
///
/// This uses [`ScriptedStarter::attached`] so the router really holds and releases OS
/// handles. Without a handle, `is_watched` is permanently false and a wake would restart
/// the watcher even if the park had never released anything — the assertion below would
/// pass for the wrong reason on every machine.
#[test]
fn waking_a_parked_tab_restarts_its_watcher() {
    let starter = ScriptedStarter::attached(WatchNotice::chosen(WatchMode::Native, None));
    let h = harness_watched_by(&starter);
    let first_path = h._dir.path().to_path_buf();
    let first = h.router.open(first_path.to_str().unwrap()).unwrap().repo_id;
    let second = open_extra(&h, "second");
    assert_eq!(starter.starts(), 2, "each open started its own watcher");

    // Back to the first: parked again (the second is now background) and woken again.
    h.events.lock().unwrap().clear();
    h.router.activate_tab(&first).unwrap();

    // Three starts: open first, open second, wake first. A fourth would mean the
    // `is_watched` guard let a still-watched repository be watched twice, which doubles
    // every refresh.
    assert_eq!(starter.starts(), 3, "exactly one watcher restart");
    // The restart has to be pointed at the woken repository's own tree, not at the root
    // the factory first served — otherwise the tab repaints on the other repo's edits.
    // `open_extra` builds its directory as `<tmp>/<name>`, so the roots are recomputed
    // here rather than trusted from the repo id (which is a display path, not a root).
    let reopened = canonical(&h._dir.path().join("second"));
    let woke = canonical(&first_path);
    assert_eq!(starter.root(2), woke);
    assert_ne!(starter.root(2), reopened);

    // And the notice goes back to what the watcher actually reports: a `parked` notice
    // left in place after the restart would keep the tab badge lit for a repository that
    // is being watched again.
    assert_eq!(
        h.router.watch_status(&first).unwrap(),
        WatchNoticeDto {
            mode: WatchModeDto::Native,
            detail: None,
        }
    );
    assert_eq!(
        h.router.watch_status(&second).unwrap().mode,
        WatchModeDto::Parked,
        "the swap really did move the live watcher rather than duplicating it"
    );
    let events = watch_events(&h);
    assert!(
        !events
            .iter()
            .any(|event| event.repo_id == first && event.notice.mode == WatchModeDto::Parked),
        "a recovery to a healthy watch must not leave a parked notice behind: {events:?}"
    );
}

/// A degraded watcher is reported again after a wake, or the banner would come down for
/// a repository that is still being polled.
#[test]
fn wake_reports_a_degraded_restart_instead_of_healthy() {
    let starter = ScriptedStarter::started(polling_notice());
    let h = harness_watched_by(&starter);
    let first = h
        .router
        .open(h._dir.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    let second = open_extra(&h, "second");

    h.events.lock().unwrap().clear();
    h.router.activate_tab(&first).unwrap();

    // The parked notice for the background tab is what the user sees there; the woken
    // tab's own answer is the engine's real mode, which is still polling.
    assert_eq!(
        h.router.watch_status(&second).unwrap().mode,
        WatchModeDto::Parked
    );
    let woken = h.router.watch_status(&first).unwrap();
    assert_eq!(woken.mode, WatchModeDto::Polling);
    assert_eq!(
        woken.detail.as_deref(),
        Some("inotify quota exhausted"),
        "the OS's own words survive the wake"
    );
}

/// Closing clears the Active cell, so the next activation parks nobody.
///
/// Without this, the slot would keep naming a repository that no longer exists: the next
/// click would "park" it (harmless), but the closed tab's badge could also be replayed by
/// a second window as still-being-looked-at, and `tab_state` for a vanished session would
/// start answering `repo.not_found` for the tab the user is actually on.
#[test]
fn closing_the_active_tab_leaves_no_active_slot() {
    let h = harness();
    let first = open(&h);
    let second = open_extra(&h, "second");
    h.router.activate_tab(&first).unwrap();
    h.events.lock().unwrap().clear();

    h.router.close(&first).unwrap();
    let announced = tab_events(&h);
    assert_eq!(
        announced,
        vec![TabStateDto {
            repo_id: first.clone(),
            state: TabLifecycleDto::Closed,
        }],
        "the close is pushed so a second window drops the same tab"
    );

    let tabs = h.router.tabs_state().unwrap();
    assert_eq!(
        tabs.active, None,
        "the Active cell must not outlive the tab it names"
    );
    let by_id = lifecycle_by_id(&tabs);
    assert_eq!(
        by_id.get(second.as_str()),
        Some(&TabLifecycleDto::Suspended),
        "the surviving tab stays open, just parked"
    );
    assert_eq!(
        by_id.len(),
        1,
        "the closed tab is absent, not listed as closed"
    );
    assert_eq!(
        h.router.close(&first).unwrap_err().code,
        "repo.not_found",
        "a second close is a real error, not a silent success"
    );

    // The next activation is therefore a plain wake: one event, for the tab clicked.
    h.events.lock().unwrap().clear();
    h.router.activate_tab(&second).unwrap();
    assert_eq!(
        tab_events(&h),
        vec![TabStateDto {
            repo_id: second.clone(),
            state: TabLifecycleDto::Active,
        }]
    );
}

/// The scheduler tick leaves parked repositories alone (DESIGN.md 2.13.2 + 5.6 「status
/// 停」) — and the reason it must not *pretend* to fetch them is the interval clock.
///
/// The interval measures time since the last real fetch. Stamping a skipped repository
/// would make a tab parked for an hour wait another full interval after the user clicks
/// back into it, i.e. the auto-fetch would be silently broken by tab switching.
#[test]
fn auto_fetch_tick_skips_parked_repositories() {
    let h = harness();
    h.router.set_auto_fetch(Some(1));
    {
        let mut state = h.state.lock().unwrap();
        state.fetch = Ok(FetchOutcome::Fetched);
    }
    let first = open(&h);
    let second = open_extra(&h, "second");
    // `open` records an attempt timestamp so a repository is not fetched the instant it
    // is opened; the tick below is far enough out that both are genuinely due.
    h.state.lock().unwrap().fetch_calls.clear();

    h.router.run_auto_fetch(now_ahead(61_000));
    assert_eq!(
        fetch_targets(&h),
        vec![second.clone()],
        "the second open parked the first, so a tick reaches the tab being looked at only"
    );

    // Click into the first: it wakes, so exactly it becomes fetchable.
    h.router.activate_tab(&first).unwrap();
    h.state.lock().unwrap().fetch_calls.clear();
    h.router.run_auto_fetch(now_ahead(122_000));
    assert_eq!(
        fetch_targets(&h),
        vec![first.clone()],
        "a parked tab is never fetched, however long it has been parked"
    );

    // The skipped tab's clock was not advanced by that tick, so it is already past its
    // interval the moment it comes back. Had the skipped tick stamped it, this fetch would
    // not happen for another minute — which is the bug this assertion exists to catch.
    h.router.activate_tab(&second).unwrap();
    h.state.lock().unwrap().fetch_calls.clear();
    h.router.run_auto_fetch(now_ahead(123_000));
    assert_eq!(
        fetch_targets(&h),
        vec![second.clone()],
        "the woken tab is due on the first tick after the wake"
    );

    // And the fetch that just happened really did start the interval: the next tick, one
    // second later with the same tab Active, leaves it alone.
    h.state.lock().unwrap().fetch_calls.clear();
    h.router.run_auto_fetch(now_ahead(124_000));
    assert!(
        fetch_targets(&h).is_empty(),
        "one tab is not fetched twice inside one interval: {:?}",
        fetch_targets(&h)
    );
}

/// A tick has no UI affordance, so a repository whose fetch failed must still be tried
/// again later — but not on *every* tick.
///
/// The attempt timestamp advances whether or not the network cooperated (router.rs
/// documents the reason: a broken remote cannot hammer it every tick). That is only a
/// deliberate decision if the failure itself is still reported, which is why the job lane's
/// ledger entry — not just the absence of a retry — is asserted here.
#[test]
fn auto_fetch_advances_the_clock_after_a_failure() {
    let h = harness();
    h.router.set_auto_fetch(Some(1));
    {
        let mut state = h.state.lock().unwrap();
        // Left unarmed on purpose would answer `not_implemented`; arm a real failure so
        // the assertion below is about the clock rather than about an unwired lane. The
        // key is the one the CLI adapter reports for a refused fetch, so a test that
        // changes it fails together with the copy that has to exist for it.
        state.fetch = Err(GitError::new("E_FETCH_FAILED", "fetch.failed"));
    }
    let repo_id = open(&h);
    h.state.lock().unwrap().fetch_calls.clear();

    h.router.run_auto_fetch(now_ahead(61_000));
    assert_eq!(
        fetch_targets(&h),
        vec![repo_id.clone()],
        "the failure does not stop the attempt"
    );
    h.state.lock().unwrap().fetch_calls.clear();
    h.router.run_auto_fetch(now_ahead(62_000));
    assert!(
        fetch_targets(&h).is_empty(),
        "and one failure does not turn every later tick into a retry storm"
    );
    h.router.run_auto_fetch(now_ahead(121_000));
    assert_eq!(
        fetch_targets(&h),
        vec![repo_id.clone()],
        "a later interval is tried again on its own schedule"
    );
    assert_eq!(
        h.router.tabs_state().unwrap().active.as_deref(),
        Some(repo_id.as_str()),
        "a failed background fetch must not disturb the tab"
    );
    let logged = fetch_jobs(&h);
    assert_eq!(
        logged.len(),
        2,
        "one ledger entry per attempted tick, so the user can find the failure: {logged:?}"
    );
    for job in &logged {
        assert_eq!(
            job.status,
            JobStatusDto::Failed,
            "a silent failure the user can never find is worse than a noisy one: {job:?}"
        );
        assert_eq!(
            job.message_key.as_deref(),
            Some("fetch.failed"),
            "the task center names the engine's failure, not a generic one"
        );
        assert_eq!(job.repo_id.as_deref(), Some(repo_id.as_str()));
        assert!(!job.cancellable, "a scheduler tick has no control to offer");
    }
}

/// The interval the user turns off has to stop the tick entirely, and one minute is the
/// floor rather than a way to hammer a remote (DESIGN.md 2.13.2 「可配置间隔」).
#[test]
fn auto_fetch_interval_can_be_disabled_and_is_clamped() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.fetch = Ok(FetchOutcome::Fetched);
    }
    let repo_id = open(&h);
    h.state.lock().unwrap().fetch_calls.clear();

    h.router.run_auto_fetch(now_ahead(999_000));
    assert!(
        fetch_targets(&h).is_empty(),
        "off by default: a fresh install never fetches by itself"
    );

    // Clamped below to one minute and above to a day, so a typo in the settings file
    // cannot produce a sub-second poll or a fetch that never happens.
    h.router.set_auto_fetch(Some(0));
    h.router.run_auto_fetch(now_ahead(30_000));
    assert!(
        fetch_targets(&h).is_empty(),
        "0 clamps to 1 minute, so 30 seconds is not yet due"
    );
    h.router.run_auto_fetch(now_ahead(61_000));
    assert_eq!(
        fetch_targets(&h),
        vec![repo_id.clone()],
        "one minute is due"
    );

    // The upper clamp is exactly a day, so the arithmetic is worth spelling out: the tick
    // above stamped the attempt at `now + 61_000`, and the largest clamp is 24 h, so the
    // first tick that can be due is `now + 61_000 + 86_400_000`. Asking for
    // `now + 86_401_000` is one minute short of that, which is what makes the assertion
    // below a clamp check rather than a tautology — shifting it a minute later makes it
    // fetch, and dropping the clamp makes it fetch immediately.
    h.state.lock().unwrap().fetch_calls.clear();
    h.router.set_auto_fetch(Some(u32::MAX));
    h.router.run_auto_fetch(now_ahead(86_401_000));
    assert!(
        fetch_targets(&h).is_empty(),
        "the clamp is a day, so even a wildly large value cannot fetch more than daily"
    );
    h.router.run_auto_fetch(now_ahead(86_461_000));
    assert_eq!(
        fetch_targets(&h),
        vec![repo_id.clone()],
        "and a day after the last attempt it does fetch, so the clamp is a bound and \
         not a dead setting"
    );

    h.state.lock().unwrap().fetch_calls.clear();
    h.router.set_auto_fetch(None);
    h.router.run_auto_fetch(now_ahead(999_000_000));
    assert!(
        fetch_targets(&h).is_empty(),
        "turning it off stops the tick"
    );
}

/// The cap is what DESIGN.md 4.7 「超出按 LRU 关闭最久未用的 Suspended 会话」 enforces,
/// and the point of the LRU close is that the user's action never fails.
///
/// The cap here is deliberately smaller than [`git_core::app::suspension::MAX_OPEN_REPOS`]:
/// what is being pinned is that the router reads its decision from the ledger, so a future
/// settings surface can change the number without a second code path.
#[test]
fn opening_beyond_the_cap_closes_the_least_recently_used_background_tab() {
    const CAP: usize = 2;
    let starter = ScriptedStarter::attached(WatchNotice::chosen(WatchMode::Native, None));
    let h = harness_watched_by_cap(&starter, CAP);
    let first = h
        .router
        .open(h._dir.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    let second = open_extra(&h, "second");
    let third = open_extra(&h, "third");

    let tabs = h.router.tabs_state().unwrap();
    assert_eq!(
        h.router.capacity(),
        CAP,
        "the harness cap is what the router enforces"
    );
    let by_id = lifecycle_by_id(&tabs);
    assert_eq!(
        by_id.len(),
        CAP,
        "the third open closed the LRU background tab rather than refusing the open"
    );
    assert_eq!(by_id.get(third.as_str()), Some(&TabLifecycleDto::Active));
    assert_eq!(
        by_id.get(second.as_str()),
        Some(&TabLifecycleDto::Suspended)
    );
    assert_eq!(
        by_id.get(first.as_str()),
        None,
        "the tab the user abandoned last is the one that goes"
    );

    // The eviction is announced, not just silent: a window that did not ask for the open
    // has to drop the same tab (4.12.4 — the event stream is the cross-window truth).
    let evicted = h
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TabChanged(state) if state.state == TabLifecycleDto::Closed => {
                Some(state.repo_id.clone())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(evicted, vec![first.clone()]);

    // And the closed repository stops being watched, so the cap is about the live
    // resources and not only about the session count.
    //
    // Three starts, not two: every open attached a watcher and the eviction released one
    // rather than preventing it. A fourth start would mean the eviction forgot to release.
    assert_eq!(starter.starts(), 3, "one watcher per repository opened");
    assert_eq!(
        h.router.watch_status(&first).unwrap_err().code,
        "repo.not_found",
        "an evicted repository answers like a closed tab, not like a healthy one"
    );
    assert_eq!(
        h.router.activate_tab(&first).unwrap_err().code,
        "repo.not_found"
    );
}

/// With no evictable victim the cap refuses the open instead of dropping work.
///
/// This is the escape hatch behind DESIGN.md 4.7's LRU rule, not the rule itself: every
/// surviving slot is either the foreground tab or has a job in flight, so there is nothing
/// the engine may close on the user's behalf. `open` never silently exceeds the cap,
/// because a workspace that quietly holds twenty live status engines would blow the
/// 150 MB idle ceiling that the cap exists to protect (DESIGN.md 3).
///
/// The harness uses a cap of one to reach that state in two opens. Note that the refusal
/// arrives from the router's own backstop: `Admission::Refused` currently falls through in
/// `open`, which is a documented follow-up rather than something this test should lock in.
#[test]
fn an_open_with_no_evictable_victim_reports_too_many() {
    let h = harness_with_cap(1);
    let first = open(&h);
    // With a cap of one and the only tab Active — the foreground tab is never a victim —
    // a second open has nobody to close.
    let dir = h._dir.path().join("second");
    std::fs::create_dir_all(&dir).unwrap();
    let error = h.router.open(dir.to_str().unwrap()).unwrap_err();
    assert_eq!(error.code, "repo.too_many");
    assert_eq!(
        error.message_key, "error.too_many_repositories",
        "the refusal needs copy, not a raw code"
    );
    assert_eq!(
        error.context.as_deref(),
        Some("1"),
        "and it names the cap so the UI can say what to close"
    );
    // The refusal left the working tab exactly as it was.
    assert_eq!(
        lifecycle_by_id(&h.router.tabs_state().unwrap())[first.as_str()],
        TabLifecycleDto::Active
    );
    assert_eq!(
        h.router.tabs_state().unwrap().tabs.len(),
        1,
        "a refused open must not leave a half-built session behind"
    );
}

/// Both tab commands have to be reachable over the one command registry the menus, the
/// command palette and a second window all use (DESIGN.md 2.9.3 / 4.12.4).
#[test]
fn tab_commands_are_dispatchable() {
    let h = harness();
    let first = open(&h);
    let second = open_extra(&h, "second");

    let value = h
        .router
        .dispatch(RepoCommand::ActivateTab {
            repo_id: second.clone(),
        })
        .unwrap();
    assert_eq!(value["repoId"], second);
    assert_eq!(value["state"], "active");

    let value = h.router.dispatch(RepoCommand::TabsStatus).unwrap();
    assert_eq!(value["active"], second);
    assert_eq!(value["tabs"].as_array().map(Vec::len), Some(2));
    let states: Vec<(&str, &str)> = value["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tab| {
            (
                tab["repoId"].as_str().unwrap(),
                tab["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(
        states.contains(&(first.as_str(), "suspended")),
        "{states:?}"
    );
    assert!(states.contains(&(second.as_str(), "active")), "{states:?}");

    let error = h
        .router
        .dispatch(RepoCommand::ActivateTab {
            repo_id: "nope".into(),
        })
        .unwrap_err();
    assert_eq!(error.code, "repo.not_found");
}

/// The harness's own clock, so a test never depends on wall-clock time. The router stamps
/// attempt timestamps with the system clock, so a tick has to be expressed as an offset
/// from *now* rather than as a fixed epoch: a hardcoded instant stops being "later" the
/// moment the test runs after it.
fn now_ahead(ms: i64) -> i64 {
    let millis: i64 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock ahead of the epoch")
        .as_millis()
        .try_into()
        .expect("millisecond clock fits i64");
    millis + ms
}

/// The repository ids the scheduler actually contacted, oldest call first.
fn fetch_targets(h: &Harness) -> Vec<String> {
    h.state.lock().unwrap().fetch_calls.clone()
}

/// What the task center holds for the scheduler's fetches, oldest first.
///
/// The ledger lists newest-first, so this reverses back to call order: an assertion that
/// reads a status list positionally should say which end it started from.
fn fetch_jobs(h: &Harness) -> Vec<JobDto> {
    h.router
        .jobs_list()
        .into_iter()
        .filter(|job| job.kind == "fetch")
        .rev()
        .collect()
}

// ---------------------------------------------------------------------------
// Interactive-rebase undo lane (DESIGN.md 2.9.4).
//
// A deliberately separate fake family (Rb*): the shared `FakeState` must stay free
// of a live `operation_flags` answer, because arming a blocked state there would flip
// every other test's trust gate and every `with_undo` lane at once. These fakes own a
// scenario state machine so ONE lock drives both `operation_flags` and the ref moves
// a rebase produces, mirroring the measurements under `.tmp/rebaseundo/probe.log`
// (git 2.56.0.windows.2): a conflict stop detaches HEAD at the first upstream commit
// while the branch ref stays put; abort restores everything; completion moves only the
// checked-out branch and HEAD.
// ---------------------------------------------------------------------------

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
struct RbState {
    head: Option<Oid>,
    branch: Option<String>,
    detached: bool,
    refs: Vec<RefInfo>,
    commits: BTreeMap<Oid, CommitMeta>,
    /// What `GitRead::operation_flags` answers — the pause signal for the whole
    /// undo lane (`operation_running` reads exactly this through `blocked`).
    flags: git_core::domain::state::GitOpFlags,
    /// True makes `rebase_onto` stop on a conflict (probe case 2) instead of
    /// completing in-place (probe case 1).
    paused: bool,
    /// Every sequencer call the engine saw, in order.
    calls: Vec<&'static str>,
    /// Ref state captured when the sequencer started, for the abort restore
    /// (probe case 2c: the branch ref comes back exactly).
    pre: Option<PreStartRefs>,
}

/// The new branch tip every completing fake rebase lands on.
const RB_TIP: u8 = 9;
/// The upstream commit a rebase is started onto (`oid(3)`).
const RB_UPSTREAM: u8 = 3;

impl Default for RbState {
    fn default() -> Self {
        let mut state = Self {
            head: Some(oid(2)),
            branch: Some("main".into()),
            detached: false,
            refs: vec![
                RefInfo {
                    name: "refs/heads/main".into(),
                    target: oid(2),
                    category: RefCategory::LocalBranch,
                },
                RefInfo {
                    name: "refs/heads/feature".into(),
                    target: oid(1),
                    category: RefCategory::LocalBranch,
                },
            ],
            commits: BTreeMap::new(),
            flags: git_core::domain::state::GitOpFlags::default(),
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

impl RbState {
    fn set_main_target(&mut self, target: Oid) {
        if let Some(reference) = self
            .refs
            .iter_mut()
            .find(|reference| reference.name == "refs/heads/main")
        {
            reference.target = target;
        }
    }

    /// The measured completion shape: only the checked-out branch and HEAD move.
    fn finish_rebase(&mut self) {
        self.flags = git_core::domain::state::GitOpFlags::default();
        let tip = oid(RB_TIP);
        self.commits
            .insert(tip, meta(tip, 900, vec![oid(2)], "rebased tip"));
        self.set_main_target(tip);
        self.head = Some(tip);
        self.branch = Some("main".into());
        self.detached = false;
    }

    /// The measured abort shape: refs return exactly to the pre-start snapshot,
    /// which is why `record_undo` must skip it (`before == after`).
    fn restore_rebase(&mut self) {
        self.flags = git_core::domain::state::GitOpFlags::default();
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
                self.set_main_target(target);
            }
        }
    }
}

struct RbRead {
    state: Arc<Mutex<RbState>>,
}

impl GitRead for RbRead {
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

    /// The one lane `operation_running` reads. Deliberately an `Ok` answer — the
    /// trait default (`not_implemented` -> `unwrap_or(false)`) would silently
    /// disable the rebase guard these tests pin.
    fn operation_flags(&self) -> Result<git_core::domain::state::GitOpFlags, GitError> {
        Ok(self.state.lock().unwrap().flags)
    }

    /// Unrestricted, like the shared fake: the audit fallback for an unimplemented
    /// lane reads *restricted* and would refuse every write lane.
    fn trust_report(&self) -> Result<git_core::domain::trust::TrustReport, GitError> {
        Ok(git_core::domain::trust::TrustReport::default())
    }
}

struct RbWrite {
    state: Arc<Mutex<RbState>>,
}

impl GitWrite for RbWrite {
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
        _patterns: &[git_core::domain::ignore::RulePattern],
        _target: git_core::domain::ignore::IgnoreTarget,
    ) -> Result<(), GitError> {
        Ok(())
    }

    fn save_ignore_body(
        &mut self,
        _address: &git_core::domain::ignore::IgnoreAddress,
        _body: &[u8],
        _expected_token: Option<&str>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("RbWrite::save_ignore_body"))
    }

    fn delete_untracked(&mut self, _paths: &[RepoPath]) -> Result<(), GitError> {
        Ok(())
    }

    fn rename_worktree_paths(&mut self, _moves: &[(RepoPath, RepoPath)]) -> Result<(), GitError> {
        Err(GitError::not_implemented("RbWrite::rename_worktree_paths"))
    }

    fn create_branch(&mut self, name: &str, at: Oid, checkout: bool) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.refs.push(RefInfo {
            name: format!("refs/heads/{name}"),
            target: at,
            category: RefCategory::LocalBranch,
        });
        if checkout {
            state.branch = Some(name.to_string());
            state.head = Some(at);
            state.detached = false;
        }
        Ok(())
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

    /// The git2 adapter's measured contract (`succeed_or_conflict`): a conflict
    /// stop is still `Ok(())` — the sequencer's existence, not the exit code, is
    /// what the router reads back through `operation_flags`.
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
            // Probe case 2: HEAD detaches at the FIRST UPSTREAM commit, the
            // branch ref does not move, the sequencer directory appears.
            state.flags.rebase_merge = true;
            state.flags.unmerged_paths = true;
            state.head = Some(upstream);
            state.branch = None;
            state.detached = true;
        } else {
            state.finish_rebase();
        }
        Ok(())
    }

    fn rebase_continue(&mut self) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("continue");
        if state.flags.rebase_merge {
            state.finish_rebase();
        }
        Ok(())
    }

    fn rebase_skip(&mut self) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("skip");
        if state.flags.rebase_merge {
            state.finish_rebase();
        }
        Ok(())
    }

    fn rebase_abort(&mut self) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("abort");
        state.restore_rebase();
        Ok(())
    }

    fn continue_operation(&mut self, _message: Option<&str>) -> Result<Oid, GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("continue-op");
        if state.flags.rebase_merge {
            state.finish_rebase();
        }
        Ok(state.head.unwrap_or(oid(RB_TIP)))
    }

    fn abort_operation(&mut self) -> Result<(), GitError> {
        let mut state = self.state.lock().unwrap();
        state.calls.push("abort-op");
        state.restore_rebase();
        Ok(())
    }
}

struct RbSync;

impl GitSync for RbSync {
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

struct RbDetector;

impl ModuleRootDetector for RbDetector {
    fn detect(&self, _root: &Path) -> Result<Vec<RepoPath>, GitError> {
        Ok(Vec::new())
    }
}

struct RbHarness {
    router: Arc<RepoRouter>,
    state: Arc<Mutex<RbState>>,
    _dir: tempfile::TempDir,
}

/// A router with the undo log enabled and the rebase engine wired. Separate
/// `Arc`s per lane clone the same scenario state, so flags and ref moves always
/// describe one repository at one instant.
fn rb_router(state: &Arc<Mutex<RbState>>, state_dir: &Path) -> RepoRouter {
    let read_state = state.clone();
    let write_state = state.clone();
    let read: ReadFactory = Arc::new(move |_| {
        Ok(Box::new(RbRead {
            state: read_state.clone(),
        }))
    });
    let write: WriteFactory = Arc::new(move |_| {
        Ok(Box::new(RbWrite {
            state: write_state.clone(),
        }))
    });
    let sync: SyncFactory = Arc::new(move |_| Ok(Box::new(RbSync)));
    let detector: DetectorFactory = Arc::new(|| Box::new(RbDetector));
    RepoRouter::new(read, write, sync, detector).with_oplog_dir(state_dir.to_path_buf())
}

fn rb_harness() -> RbHarness {
    let state = Arc::new(Mutex::new(RbState::default()));
    let dir = tempfile::tempdir().unwrap();
    let router = Arc::new(rb_router(&state, &dir.path().join("state")));
    RbHarness {
        router,
        state,
        _dir: dir,
    }
}

fn rb_open(h: &RbHarness) -> String {
    h.router
        .open(h._dir.path().to_str().unwrap())
        .unwrap()
        .repo_id
}

/// Rebase kinds only — the checkout precondition records ride along on purpose.
fn rb_rebase_records(h: &RbHarness, repo_id: &str) -> Vec<git_core::api::advanced::UndoRecordDto> {
    h.router
        .undo_history(repo_id, 50)
        .unwrap()
        .records
        .into_iter()
        .filter(|record| record.kind == "rebase")
        .collect()
}

#[test]
fn rebase_clean_completion_records_one_rebase_with_abridged_summary() {
    // Probe case 1: a rebase that runs to completion inside the start call moves
    // the branch ref, so start -> park -> settle records exactly one Rebase entry,
    // with the 8-char abbreviated upstream as its summary (no magic width).
    let h = rb_harness();
    let repo_id = rb_open(&h);
    assert!(h
        .router
        .undo_history(&repo_id, 50)
        .unwrap()
        .records
        .is_empty());

    let upstream_hex = oid(RB_UPSTREAM).to_hex();
    h.router
        .start_rebase(&repo_id, &upstream_hex, None, None)
        .unwrap();

    let records = rb_rebase_records(&h, &repo_id);
    assert_eq!(records.len(), 1, "one record for one completed rebase");
    let record = &records[0];
    let want = git_core::app::oplog::summary_oid(&upstream_hex);
    assert_eq!(record.summary.as_deref(), Some(want.as_str()));
    assert_eq!(
        record.summary.as_deref().unwrap().chars().count(),
        git_core::app::oplog::UNDO_SUMMARY_HASH_LEN,
        "summary width comes from the shared const, not a literal"
    );
    assert_eq!(
        record.before.head.as_deref(),
        Some(oid(2).to_hex().as_str())
    );
    assert_eq!(
        record.after.head.as_deref(),
        Some(oid(RB_TIP).to_hex().as_str())
    );
    let state = h.router.undo_state(&repo_id).unwrap();
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::Allowed
    );
}

#[test]
fn rebase_stopped_on_conflict_records_nothing_until_continue_completes() {
    // Probe case 2 + 2b: the stop moves no branch ref into an undoable shape and
    // the park never records; the record appears only when `rebase_continue`
    // finishes the sequencer — which is also the only proof the parked entry was
    // still there in between.
    let h = rb_harness();
    h.state.lock().unwrap().paused = true;
    let repo_id = rb_open(&h);
    h.router.checkout_branch(&repo_id, "feature").unwrap();

    h.router
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    let rebase_state = h.router.rebase_state(&repo_id).unwrap();
    assert!(
        rebase_state.in_progress && rebase_state.conflicts,
        "paused on a conflict"
    );
    assert!(
        rb_rebase_records(&h, &repo_id).is_empty(),
        "a pause records nothing"
    );
    // The parked `before` must not have touched the log either: the newest
    // record is still the checkout. Its eligibility reads StaleRefs — the pause
    // detached HEAD at the upstream commit, so the checkout's `after` refs are
    // genuinely gone; the point here is the KIND, proving no rebase entry
    // overwrote the ledger head while the sequencer was parked.
    let state = h.router.undo_state(&repo_id).unwrap();
    assert_eq!(state.record.as_ref().unwrap().kind, "checkout");
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::StaleRefs
    );

    // Completing spends the parked entry: one rebase record, and it is undoable.
    h.router.rebase_continue(&repo_id).unwrap();
    let records = rb_rebase_records(&h, &repo_id);
    assert_eq!(
        records.len(),
        1,
        "the parked snapshot lands when the sequencer ends"
    );
    let state = h.router.undo_state(&repo_id).unwrap();
    assert_eq!(state.record.unwrap().kind, "rebase");
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::Allowed
    );
    assert_eq!(h.state.lock().unwrap().calls, vec!["onto", "continue"]);
}

#[test]
fn rebase_skip_completion_records_exactly_one_rebase_entry() {
    // The skip lane is the other end of "continue/skip finish the rebase": the
    // parked entry is spent there too, once.
    let h = rb_harness();
    h.state.lock().unwrap().paused = true;
    let repo_id = rb_open(&h);
    h.router
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    h.router.rebase_skip(&repo_id, false).unwrap();
    let records = rb_rebase_records(&h, &repo_id);
    assert_eq!(records.len(), 1, "one completed rebase, one record");
    assert_eq!(
        h.router.undo_state(&repo_id).unwrap().eligibility,
        git_core::api::advanced::UndoEligibilityDto::Allowed
    );
    assert_eq!(h.state.lock().unwrap().calls, vec!["onto", "skip"]);
}

#[test]
fn rebase_abort_restores_refs_and_records_nothing() {
    // Probe case 2c: abort brings the branch back to exactly the pre-start state,
    // so the settle's before == after and the honesty principle writes no record.
    let h = rb_harness();
    h.state.lock().unwrap().paused = true;
    let repo_id = rb_open(&h);
    h.router
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    h.router.rebase_abort(&repo_id, false).unwrap();
    assert!(rb_rebase_records(&h, &repo_id).is_empty());
    let snapshot = h.router.snapshot(&repo_id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(oid(2).to_hex().as_str()));
    assert_eq!(snapshot.head_branch.as_deref(), Some("main"));
    assert!(!snapshot.detached);

    // The generic abort lane lands in the same place, and the parked entry the
    // first abort spent cannot re-record: the follow-up pause -> generic-abort
    // round leaves the log just as empty.
    h.router
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    h.router.abort_operation(&repo_id).unwrap();
    assert!(rb_rebase_records(&h, &repo_id).is_empty());
    assert_eq!(
        h.state.lock().unwrap().calls,
        vec!["onto", "abort", "onto", "abort-op"]
    );
}

#[test]
fn generic_continue_lane_finishes_paused_rebase_and_records_it() {
    // DESIGN 2.10.2 routes users to the banner buttons, but the Commit box's
    // Continue reaches this same sequencer; the settle must fire there too, and
    // the record carries the summary the start parked.
    let h = rb_harness();
    h.state.lock().unwrap().paused = true;
    let repo_id = rb_open(&h);
    let upstream_hex = oid(RB_UPSTREAM).to_hex();
    h.router
        .start_rebase(&repo_id, &upstream_hex, None, None)
        .unwrap();
    h.router.continue_operation(&repo_id, None).unwrap();
    let records = rb_rebase_records(&h, &repo_id);
    assert_eq!(records.len(), 1, "the generic lane settles the park too");
    let want = git_core::app::oplog::summary_oid(&upstream_hex);
    assert_eq!(records[0].summary.as_deref(), Some(want.as_str()));
    assert_eq!(h.state.lock().unwrap().calls, vec!["onto", "continue-op"]);
}

#[test]
fn paused_operation_demotes_rebase_record_to_not_undoable() {
    // The guard refs comparison cannot make: a rebase record whose refs still
    // match is refused while any operation is live (probe shows `blocked` is the
    // router's signal, and `restore_refs` mid-sequencer corrupts the operation).
    let h = rb_harness();
    let repo_id = rb_open(&h);
    h.router
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    assert_eq!(
        h.router.undo_state(&repo_id).unwrap().eligibility,
        git_core::api::advanced::UndoEligibilityDto::Allowed
    );

    // A live sequencer with refs that happen to match the record's `after`.
    h.state.lock().unwrap().flags.rebase_merge = true;
    let state = h.router.undo_state(&repo_id).unwrap();
    assert_eq!(state.record.unwrap().kind, "rebase");
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::NotUndoable
    );
    let error = h.router.undo_last(&repo_id).unwrap_err();
    assert_eq!(error.code, "undo.unavailable");
    assert_eq!(
        rb_rebase_records(&h, &repo_id).len(),
        1,
        "refusal keeps the record"
    );

    // Once the operation is gone the same record is undoable again.
    h.state.lock().unwrap().flags = git_core::domain::state::GitOpFlags::default();
    let snapshot = h.router.undo_last(&repo_id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(oid(2).to_hex().as_str()));
    assert_eq!(snapshot.head_branch.as_deref(), Some("main"));
    assert!(h
        .router
        .undo_history(&repo_id, 50)
        .unwrap()
        .records
        .is_empty());
}

#[test]
fn paused_operation_does_not_guard_non_rebase_records() {
    // The guard is deliberately Rebase-only: a checkout is one completed command,
    // and a stale unmerged index must not silently take away its undo.
    let h = rb_harness();
    let repo_id = rb_open(&h);
    h.router.checkout_branch(&repo_id, "feature").unwrap();
    h.state.lock().unwrap().flags.unmerged_paths = true;
    let state = h.router.undo_state(&repo_id).unwrap();
    assert_eq!(state.record.unwrap().kind, "checkout");
    assert_eq!(
        state.eligibility,
        git_core::api::advanced::UndoEligibilityDto::Allowed
    );
    let snapshot = h.router.undo_last(&repo_id).unwrap();
    assert_eq!(snapshot.head_branch.as_deref(), Some("main"));
}

#[test]
fn close_drops_parked_rebase_snapshot() {
    // The parked `before` belongs to a live session. Observability without
    // touching production visibility: reopen the same path, then let the engine
    // finish the sequencer. A leaked park would record a `before` from the dead
    // session the moment the refs move; the dropped one cannot fabricate any.
    let h = rb_harness();
    h.state.lock().unwrap().paused = true;
    let repo_id = rb_open(&h);
    h.router.checkout_branch(&repo_id, "feature").unwrap();
    h.router
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    assert!(rb_rebase_records(&h, &repo_id).is_empty());

    h.router.close(&repo_id).unwrap();
    let reopened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(reopened.repo_id, repo_id, "same path, same repo id");
    // Nothing was recorded while paused, before or across the close.
    let state = h.router.undo_state(&repo_id).unwrap();
    assert_eq!(state.record.unwrap().kind, "checkout");

    // The user finishes the rebase on the reopened tab: refs move, the settle
    // runs, and finds no parked entry -> still no rebase record.
    h.router.rebase_continue(&repo_id).unwrap();
    let kinds: Vec<String> = h
        .router
        .undo_history(&repo_id, 50)
        .unwrap()
        .records
        .into_iter()
        .map(|record| record.kind)
        .collect();
    assert!(
        !kinds.iter().any(|kind| kind == "rebase"),
        "close must drop the parked snapshot: {:?}",
        kinds
    );
}

/// The engine half of the re-clone prefill contract (DESIGN.md 2.10.4 「重新克隆」:
/// the copy is made *away from* the damaged directory, prefilled from `origin`).
///
/// `reclone_recovery.rs` pins the errorscan/DTO side; this pins the dispatch
/// surface the UI's `startReclone` actually consumes: the `Remotes` command
/// resolves through the session's sync lane, the entry named `origin` keeps its
/// name through the DTO (the UI resolves *by name* and refuses to fall back to
/// list order, so a bridge that renamed or reordered silently would clone a
/// different repository), and a configured credential arrives in the masked form
/// — the prefill hands a clone a credential-free URL by engine contract, not by
/// UI discretion. An empty listing is the honest shape behind 「未能确定远程地址」:
/// no remote is not an error, and the dialog must still open.
#[test]
fn remotes_dispatch_carries_named_origin_for_the_reclone_prefill() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.remotes = Ok(vec![
            git_core::domain::remote::RemoteConfig {
                name: "origin".into(),
                // The configured form on purpose: what comes back must be the
                // masked form (DESIGN.md 4.10), because this exact string is
                // what the clone dialog will be handed.
                url: "https://user:token@example.com/a/b.git".into(),
            },
            git_core::domain::remote::RemoteConfig {
                name: "backup".into(),
                url: "https://example.com/a/b-backup.git".into(),
            },
        ]);
    }
    let repo_id = open(&h);
    let value = h.router.dispatch(RepoCommand::Remotes { repo_id }).unwrap();
    assert_eq!(value["remotes"].as_array().unwrap().len(), 2);
    let origin = value["remotes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "origin")
        .expect("the entry named origin survives the DTO bridge");
    assert_eq!(origin["url"], "https://example.com/a/b.git");
    assert_eq!(origin["credentialsEmbedded"], true);
    // The non-origin row proves the UI cannot resolve by position: the row it
    // must *ignore* is present and first-eligible by name-search failure.
    let backup = value["remotes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "backup")
        .expect("both remotes are listed");
    assert_eq!(backup["credentialsEmbedded"], false);

    // The degrade path: a repository with no remotes answers with an empty list,
    // not an error — the re-clone dialog still opens, with the 「请手工填写」 line.
    h.state.lock().unwrap().remotes = Ok(Vec::new());
    let repo_id = open_extra(&h, "no-remotes");
    let value = h.router.dispatch(RepoCommand::Remotes { repo_id }).unwrap();
    assert!(value["remotes"].as_array().unwrap().is_empty());
}

#[test]
fn completed_rebase_record_survives_a_router_restart() {
    // The JSONL is the only undo state that outlives the process. A second
    // router over the same state dir and the same repository path must reload
    // the completed rebase and still offer it — and the parked-entry map, by
    // contrast, is process memory, so a pause interrupted by a restart records
    // nothing retroactively (the honest gap, pinned here from the other side).
    let h = rb_harness();
    let repo_id = rb_open(&h);
    let state_dir = h._dir.path().join("state");
    h.router
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    assert_eq!(rb_rebase_records(&h, &repo_id).len(), 1);

    // Fresh router, fresh session table, same ledger and same repo path, so the
    // canonicalized `repo_id` matches and the record is for "this" repository.
    let state2 = h.state.clone();
    let router2 = Arc::new(rb_router(&state2, &state_dir));
    let reopened = router2.open(h._dir.path().to_str().unwrap()).unwrap();
    assert_eq!(reopened.repo_id, repo_id);
    let records: Vec<String> = router2
        .undo_history(&repo_id, 50)
        .unwrap()
        .records
        .into_iter()
        .map(|record| record.kind)
        .collect();
    assert_eq!(records, vec!["rebase".to_string()]);
    // A restart mid-pause leaves nothing behind to settle: the park died with
    // router A, and router B's own pause records nothing either — the ledger
    // still holds exactly the one rebase line from before the restart.
    h.state.lock().unwrap().paused = true;
    router2
        .start_rebase(&repo_id, &oid(RB_UPSTREAM).to_hex(), None, None)
        .unwrap();
    let rebase_lines: Vec<String> = router2
        .undo_history(&repo_id, 50)
        .unwrap()
        .records
        .into_iter()
        .map(|record| record.kind)
        .filter(|kind| kind == "rebase")
        .collect();
    assert_eq!(rebase_lines.len(), 1, "restart never fabricates a record");
}

/// DESIGN 4.6 「写期间新读请求可取消重发，不阻塞 UI」: while a fetch/pull job holds
/// the session mutex (minutes in production), `fetch_snapshot` — one of only four
/// read-lane threads — must be answered from the published ledger instead of queueing
/// behind the job, because one busy repository would otherwise starve every other
/// tab's reads.
///
/// The handshake is channel-based end to end: the fake engine announces entry into
/// `sync.fetch` *while the job provably holds both the ledger pin and the session
/// mutex*, and only then does the probe run, so "busy" is an established state rather
/// than a sleep that a slow machine can lose.
#[test]
fn a_busy_pull_is_answered_from_the_published_snapshot_without_waiting() {
    let h = harness();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gate = Arc::new(FetchGate {
        entered: Mutex::new(entered_tx),
        release: Mutex::new(release_rx),
    });
    {
        let mut state = h.state.lock().unwrap();
        state.fetch = Ok(FetchOutcome::Fetched);
        state.fetch_gate = Some(gate);
    }
    let opened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    let repo_id = opened.repo_id.clone();
    let published_generation = opened.snapshot.generation;
    h.events.lock().unwrap().clear();

    let router = Arc::clone(&h.router);
    let id = repo_id.clone();
    let job = std::thread::spawn(move || router.fetch(&id, None));
    entered_rx
        .recv()
        .expect("the fake engine was reached, so the job is in flight");

    // Pinned now. The probe runs on its own thread with a bounded rendezvous so a
    // regression (waiting on the session mutex) reports a failure, not a hang.
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    {
        let router = Arc::clone(&h.router);
        let id = repo_id.clone();
        std::thread::spawn(move || {
            let _ = done_tx.send(router.fetch_snapshot(&id));
        });
    }
    let answer = done_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect(
            "a pinned repository is answered from the published snapshot instead of \
                 queueing behind the job (DESIGN 4.6 「不阻塞 UI」)",
        );
    let answer = answer.expect("the fast path answers with the last published snapshot");
    assert_eq!(
        answer, opened.snapshot,
        "the busy answer is exactly the snapshot the UI was last notified of"
    );
    assert!(
        h.events
            .lock()
            .unwrap()
            .iter()
            .all(|event| !matches!(event, ShellEvent::Snapshot(_))),
        "the fast path answers without emitting: a pull that consumed a notice and emitted \
         a new one would re-enter the pull from the UI's own handler"
    );

    release_tx
        .send(())
        .expect("the job is still waiting on the gate");
    let result = job
        .join()
        .expect("the job thread panicked")
        .expect("the scheduled fetch succeeds");
    assert!(
        result.snapshot.generation > published_generation,
        "the job's own scan still mints a fresh generation above the pinned answer"
    );
    assert_eq!(
        h.state.lock().unwrap().fetch_calls,
        vec![repo_id.clone()],
        "the busy read reached no engine: exactly the job contacted the remote"
    );
    let notices: Vec<u64> = h
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Snapshot(notice) if notice.repo_id == repo_id => Some(notice.generation),
            _ => None,
        })
        .collect();
    assert!(
        notices.contains(&result.snapshot.generation),
        "the job's completion still publishes to the UI after the fast path answered: {notices:?}"
    );
}

/// The fast path must not steal the lane it accelerates: with no job in flight the
/// pull is the ordinary one — the engine is reached, a fresh generation is minted
/// and published, and the next pull replays exactly that generation.
#[test]
fn an_idle_pull_still_mints_publishes_and_advances_the_ledger() {
    let h = harness();
    {
        let mut state = h.state.lock().unwrap();
        state.fetch = Ok(FetchOutcome::Fetched);
    }
    let opened = h.router.open(h._dir.path().to_str().unwrap()).unwrap();
    let repo_id = opened.repo_id.clone();
    let before = opened.snapshot.generation;

    let result = h.router.fetch(&repo_id, None).unwrap();
    assert!(
        result.snapshot.generation > before,
        "an unpinned pull still runs the scan and mints, it is not answered from the ledger"
    );
    assert_eq!(
        h.state.lock().unwrap().fetch_calls,
        vec![repo_id.clone()],
        "the engine was reached exactly once"
    );
    let answer = h.router.fetch_snapshot(&repo_id).unwrap();
    assert_eq!(
        answer.generation, result.snapshot.generation,
        "the pull after the job replays the published scan instead of minting a third one"
    );
    let notices: Vec<u64> = h
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Snapshot(notice) if notice.repo_id == repo_id => Some(notice.generation),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices.last(),
        Some(&result.snapshot.generation),
        "the newest notice is the job's own publication: {notices:?}"
    );
}

/// The ledger tracks the session registry exactly: one entry per open repository
/// that has published, and `close` reaps the closed one's entry with it — a stale
/// cell could otherwise answer a future pinned read of a reopened repository with a
/// snapshot from a session that no longer exists.
#[test]
fn closing_a_tab_prunes_the_published_snapshot_ledger_to_the_live_sessions() {
    let h = harness();
    let first = open(&h);
    let second = open_extra(&h, "second");
    let third = open_extra(&h, "third");
    assert_eq!(
        h.router.published_len(),
        3,
        "every open published its first snapshot, so every open holds an entry"
    );

    h.router.close(&second).unwrap();
    let tabs = h.router.tabs_state().unwrap();
    assert_eq!(
        h.router.published_len(),
        tabs.tabs.len(),
        "the ledger holds one entry per live session right after a close"
    );
    assert_eq!(h.router.published_len(), 2);

    h.router.close(&first).unwrap();
    h.router.close(&third).unwrap();
    assert_eq!(
        h.router.published_len(),
        0,
        "with every session gone no entry may outlive its repository"
    );
    let tabs = h.router.tabs_state().unwrap();
    assert_eq!(h.router.published_len(), tabs.tabs.len());
}
