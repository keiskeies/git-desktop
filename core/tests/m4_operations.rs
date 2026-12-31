//! M4/M5 integration against real engines and system git: branch/tag admin,
//! stash, reset/undo, merge/rebase, cherry-pick/revert/reword/drop, remotes and
//! sync options, blame/history/reflog, patch apply and hunk staging.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::advanced::{
    IdentityScopeDto, MergeOutcomeKindDto, PatchFileStatusDto, PatchRequestDto, PatchVerdictDto,
    PullOptionsDto, PullStrategyDto, PushOptionsDto,
};
use git_core::api::{
    BlockReasonDto, ChangeKindDto, CheckoutOutcomeDto, DiffBaselineDto, DiffStatusDto,
    LineStatusDto,
};
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, ReadFallbackFactory, SyncFactory, WriteFactory};
use git_core::domain::protected::ProtectedBranches;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let fixture = Self { _dir: dir, root };
        fixture.git(&["init", "--quiet", "--initial-branch=main"]);
        fixture.git(&["config", "user.name", "Integration"]);
        fixture.git(&["config", "user.email", "integration@example.com"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write("a.txt", "one\ntwo\nthree\n");
        fixture.git(&["add", "a.txt"]);
        fixture.git(&["commit", "--quiet", "-m", "seed"]);
        fixture
    }

    fn from_root(root: PathBuf, dir: tempfile::TempDir) -> Self {
        Self { _dir: dir, root }
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    }

    fn try_git(&self, args: &[&str]) -> bool {
        Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.join(relative)).unwrap()
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "-m", message]);
        self.head()
    }
}

fn router() -> Arc<RepoRouter> {
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    Arc::new(RepoRouter::new(read, write, sync, detector).with_read_fallback(fallback))
}

/// Same factories as [`router`], at an explicit tab cap — the door the
/// `behavior.maxOpenRepos` setting uses at startup.
fn router_with_capacity(capacity: usize) -> Arc<RepoRouter> {
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    Arc::new(
        RepoRouter::new(read, write, sync, detector)
            .with_read_fallback(fallback)
            .with_ledger_capacity(capacity),
    )
}

fn open(router: &Arc<RepoRouter>, fixture: &Fixture) -> String {
    router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id
}

fn branch_id(router: &Arc<RepoRouter>, repo_id: &str, name: &str) -> String {
    router
        .branch_tree(repo_id)
        .unwrap()
        .local
        .into_iter()
        .find(|branch| branch.name == name)
        .unwrap_or_else(|| panic!("branch {name} missing"))
        .id
}

/// Entry oid the way the shell obtains one: from the listing, never by writing a
/// `stash@{N}` literal (every stash command is oid-addressed, see
/// `RepoSession::stash_target`).
fn stash_id(router: &Arc<RepoRouter>, repo_id: &str, index: usize) -> String {
    let entries = router.stash_list(repo_id).unwrap().entries;
    entries
        .get(index)
        .unwrap_or_else(|| panic!("stash entry {index} missing of {}", entries.len()))
        .oid
        .clone()
}

#[test]
fn branch_tag_identity_and_upstream_admin() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);

    router
        .set_identity(
            &repo_id,
            "New Author",
            "new@example.com",
            IdentityScopeDto::Repository,
        )
        .unwrap();
    fixture.write("a.txt", "identity\n");
    let path = "a.txt".to_string();
    router
        .stage(&repo_id, std::slice::from_ref(&path), true)
        .unwrap();
    router
        .commit(
            &repo_id,
            "identity commit",
            &[path],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%an <%ae>"]).trim(),
        "New Author <new@example.com>"
    );

    router
        .create_branch(&repo_id, "feature", None, true)
        .unwrap();
    assert_eq!(fixture.git(&["branch", "--show-current"]).trim(), "feature");
    router
        .rename_branch(&repo_id, "feature", "feature2")
        .unwrap();
    assert_eq!(
        fixture.git(&["branch", "--show-current"]).trim(),
        "feature2"
    );

    let remote = tempfile::tempdir().unwrap();
    Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(remote.path())
        .status()
        .unwrap();
    fixture.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    fixture.git(&["push", "-q", "-u", "origin", "main"]);
    router
        .set_upstream(&repo_id, "feature2", "origin/main")
        .unwrap();
    assert_eq!(
        fixture
            .git(&["rev-parse", "--abbrev-ref", "feature2@{upstream}"])
            .trim(),
        "origin/main"
    );

    router.create_tag(&repo_id, "light", None, None).unwrap();
    router
        .create_tag(&repo_id, "annotated", None, Some("release annotation"))
        .unwrap();
    assert_eq!(
        fixture
            .git(&["cat-file", "-t", "refs/tags/annotated"])
            .trim(),
        "tag"
    );
    assert_eq!(
        fixture.git(&["cat-file", "-t", "refs/tags/light"]).trim(),
        "commit"
    );
    router.delete_tag(&repo_id, "light").unwrap();
    assert!(!fixture.try_git(&["rev-parse", "--verify", "refs/tags/light"]));

    // Push a tag: the bare remote gains refs/tags/<name> and no branch moves.
    router
        .create_tag(&repo_id, "v1.0", None, Some("release"))
        .unwrap();
    router.push_tag(&repo_id, "v1.0").unwrap();
    let remote_tag = Command::new("git")
        .args([
            "--git-dir",
            remote.path().to_str().unwrap(),
            "rev-parse",
            "--verify",
            "refs/tags/v1.0",
        ])
        .output()
        .unwrap();
    assert!(
        remote_tag.status.success(),
        "tag missing on remote: {}",
        String::from_utf8_lossy(&remote_tag.stderr)
    );
    let remote_branch = Command::new("git")
        .args([
            "--git-dir",
            remote.path().to_str().unwrap(),
            "rev-parse",
            "refs/heads/main",
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&remote_branch.stdout).trim(),
        fixture.git(&["rev-parse", "main"]).trim()
    );

    let error = router
        .delete_branch(&repo_id, "feature2", false)
        .unwrap_err();
    assert_eq!(error.message_key, "branch.checked_out");
    router.checkout_branch(&repo_id, "main").unwrap();
    router.delete_branch(&repo_id, "feature2", false).unwrap();
    assert!(!fixture.try_git(&["rev-parse", "--verify", "refs/heads/feature2"]));
}

#[test]
fn stash_push_apply_pop_and_drop() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    fixture.write("a.txt", "stashed change\n");
    fixture.write("untracked.txt", "new\n");
    router.refresh(&repo_id).unwrap();

    let snapshot = router
        .stash_push(&repo_id, Some("my work"), true, false, &[])
        .unwrap();
    assert_eq!(
        snapshot.status.total, 0,
        "stash clears tracked + included untracked"
    );
    assert!(!fixture.path().join("untracked.txt").exists());
    let list = router.stash_list(&repo_id).unwrap();
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries[0].selector, "stash@{0}");
    assert!(list.entries[0].message.contains("my work"));

    router
        .stash_apply(&repo_id, &stash_id(&router, &repo_id, 0), true)
        .unwrap();
    assert_eq!(fixture.read("a.txt"), "stashed change\n");
    assert!(fixture.path().join("untracked.txt").exists());
    assert!(router.stash_list(&repo_id).unwrap().entries.is_empty());

    router.stash_push(&repo_id, None, true, false, &[]).unwrap();
    assert_eq!(router.stash_list(&repo_id).unwrap().entries.len(), 1);
    router
        .stash_drop(&repo_id, &stash_id(&router, &repo_id, 0))
        .unwrap();
    assert!(router.stash_list(&repo_id).unwrap().entries.is_empty());
    assert_eq!(
        fixture.read("a.txt"),
        "one\ntwo\nthree\n",
        "drop keeps the worktree at HEAD"
    );
}

#[test]
fn stash_show_lists_both_halves_and_diff_renders_each_one() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    fixture.write("a.txt", "one\ntwo\nthree\nfour\n");
    fixture.write("new/untracked.txt", "brand new\n");
    router.refresh(&repo_id).unwrap();
    router
        .stash_push(&repo_id, Some("viewer"), true, false, &[])
        .unwrap();

    let id = stash_id(&router, &repo_id, 0);
    let show = router.stash_show(&repo_id, &id).unwrap();
    let paths: Vec<&str> = show.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["a.txt", "new/untracked.txt"], "sorted by path");
    assert!(!show.files[0].untracked, "a.txt is the tracked half");
    assert!(show.files[1].untracked, "untracked comes from parent 3");
    assert_eq!(show.files[1].kind, ChangeKindDto::Added);
    assert_eq!(
        id.len(),
        40,
        "the listing hands out a full oid so a restored tab can re-resolve it"
    );

    // Tracked half: `base .. entry`, so the left side is the committed content.
    let tracked = router
        .stash_diff(&repo_id, &id, "a.txt", false, None, None)
        .unwrap();
    assert_eq!(tracked.status, DiffStatusDto::Text);
    // Both sizes ride on the text arm, so the diff header can label either side.
    // The counts are the fixture's own bytes: base `"one\ntwo\nthree\n"` is
    // 4+4+6, the stashed `"one\ntwo\nthree\nfour\n"` adds `four\n` = 5.
    assert_eq!(tracked.base_size, Some(14));
    assert_eq!(tracked.worktree_size, Some(19));
    let tracked_lines: Vec<LineStatusDto> = tracked
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .map(|line| line.status)
        .collect();
    assert!(
        tracked_lines.contains(&LineStatusDto::Added),
        "the fourth line is the stashed work"
    );
    assert!(
        !tracked_lines.contains(&LineStatusDto::Removed),
        "nothing was taken away"
    );

    // Untracked half: no baseline, so the viewer must not be told a size for a
    // side that never existed (see `RepoSession::stash_diff`).
    let fresh = router
        .stash_diff(&repo_id, &id, "new/untracked.txt", true, None, None)
        .unwrap();
    assert_eq!(fresh.status, DiffStatusDto::Text);
    assert_eq!(
        fresh.base_size, None,
        "an untracked path has no base revision"
    );
    let fresh_lines: Vec<&str> = fresh
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .map(|line| line.text.as_str())
        .collect();
    // A diff line's `text` is the line *without* its terminator
    // (`split_lines` drops `\r` and the trailing newline, and the viewer draws
    // one row per line), so the addition reads as bare content.
    assert_eq!(fresh_lines, ["brand new"], "pure addition");

    // Whole-entry export carries both halves (2.14.3): a patch built from the
    // stash commit's own tree would drop `new/untracked.txt` silently.
    let patch = router.stash_patch(&repo_id, &id, None).unwrap();
    assert!(
        patch.text.contains("new/untracked.txt"),
        "untracked half must survive the export: {:?}",
        patch.text
    );
    assert!(patch.text.contains("a.txt"), "tracked half too");

    // A path outside the entry resolves to an absent pair rather than a panic.
    let absent = router
        .stash_diff(&repo_id, &id, "missing.txt", false, None, None)
        .unwrap();
    assert_eq!(absent.status, DiffStatusDto::Absent);
}

#[test]
fn stash_reads_refuse_ids_that_are_not_live_entries() {
    // Two distinct refusals, both needed: a string that is not an oid at all is a
    // client bug (`router.invalid_oid`), while a well-formed oid that is not in
    // the list is the hazard this addressing scheme exists to close — a HEAD or
    // arbitrary commit reflog entry must never answer a stash read.
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    fixture.write("a.txt", "one\ntwo\nthree\nfour\n");
    router.refresh(&repo_id).unwrap();
    router
        .stash_push(&repo_id, Some("viewer"), true, false, &[])
        .unwrap();

    let live = stash_id(&router, &repo_id, 0);
    assert_eq!(
        router
            .stash_show(&repo_id, "stash@{0}")
            .unwrap_err()
            .message_key,
        "error.invalid_oid",
        "a selector is no longer accepted anywhere"
    );
    assert_eq!(
        router
            .stash_show(&repo_id, &fixture.head())
            .unwrap_err()
            .message_key,
        "stash.not_found",
        "a real commit that is not a stash entry is not one"
    );
    // An entry the user dropped stops answering immediately, without waiting for
    // git to garbage-collect the object.
    router.stash_drop(&repo_id, &live).unwrap();
    assert_eq!(
        router.stash_show(&repo_id, &live).unwrap_err().message_key,
        "stash.not_found"
    );
}

#[test]
fn stash_diff_of_untracked_path_needs_an_untracked_entry() {
    // Without `--include-untracked` the entry has two parents, so there is no
    // third parent to read. Reporting "not found" beats showing an empty diff,
    // which would read as "the file was empty when it was stashed".
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    fixture.write("a.txt", "one\ntwo\nthree\nextra\n");
    fixture.write("fresh.txt", "fresh\n");
    router.refresh(&repo_id).unwrap();
    router
        .stash_push(&repo_id, None, false, false, &[])
        .unwrap();

    let id = stash_id(&router, &repo_id, 0);
    let error = router
        .stash_diff(&repo_id, &id, "fresh.txt", true, None, None)
        .unwrap_err();
    assert_eq!(error.message_key, "stash.not_found");
    // The tracked half of the same entry still renders.
    assert_eq!(
        router
            .stash_diff(&repo_id, &id, "a.txt", false, None, None)
            .unwrap()
            .status,
        DiffStatusDto::Text
    );
}

#[test]
fn reset_modes_undo_commit_and_protected_branch() {
    let fixture = Fixture::new();
    fixture.write("b.txt", "b1\n");
    fixture.commit_all("second");
    fixture.write("b.txt", "b2\n");
    fixture.commit_all("third");
    let router = router();
    let repo_id = open(&router, &fixture);

    let second = fixture.git(&["rev-parse", "HEAD^"]).trim().to_string();
    let snapshot = router
        .reset_to(
            &repo_id,
            &second,
            git_core::api::advanced::ResetModeDto::Soft,
            // Soft resets move no worktree file, so the hard guard never speaks here.
            false,
        )
        .unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(second.as_str()));
    assert!(
        snapshot.status.total > 0,
        "soft reset keeps third's changes staged"
    );
    assert_eq!(fixture.head(), second);

    let seed = fixture.git(&["rev-parse", "HEAD~1"]).trim().to_string();
    let snapshot = router
        .reset_to(
            &repo_id,
            &seed,
            git_core::api::advanced::ResetModeDto::Hard,
            // The soft reset above left third's changes staged — asserted below —
            // so this hard reset really does drop them, which is what the test is
            // here to prove. That is exactly what `ack` exists for.
            true,
        )
        .unwrap();
    assert_eq!(snapshot.status.total, 0);
    assert_eq!(fixture.head(), seed);
    // Undo commit (soft) puts the changes back.
    fixture.write("b.txt", "b3\n");
    fixture.commit_all("fourth");
    let snapshot = router.undo_commit(&repo_id).unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(seed.as_str()));
    assert!(snapshot.status.total > 0);

    router.set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    let error = router.undo_commit(&repo_id).unwrap_err();
    assert_eq!(error.message_key, "branch.protected");
}

#[test]
fn protected_reset_reword_and_rebase_refuse_before_touching_anything() {
    // Real engine, because the assertion that matters is physical: after every
    // refusal the ref AND the worktree are still where they were. A guard that
    // fires after `git reset --hard` has already run protects nothing.
    let fixture = Fixture::new();
    fixture.write("b.txt", "b1\n");
    let second = fixture.commit_all("second");
    fixture.write("b.txt", "b2\n");
    let third = fixture.commit_all("third");
    let state = tempfile::tempdir().unwrap();
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    // An oplog directory makes the "refusal leaves no undo record" claim checkable.
    let router = Arc::new(
        RepoRouter::new(read, write, sync, detector)
            .with_read_fallback(fallback)
            .with_oplog_dir(state.path().to_path_buf()),
    );
    let repo_id = open(&router, &fixture);
    router.set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    fixture.git(&["branch", "side"]);
    router.refresh(&repo_id).unwrap();

    for mode in [
        git_core::api::advanced::ResetModeDto::Soft,
        git_core::api::advanced::ResetModeDto::Mixed,
        git_core::api::advanced::ResetModeDto::Hard,
        git_core::api::advanced::ResetModeDto::Keep,
    ] {
        let error = router
            .reset_to(&repo_id, &second, mode, false)
            .expect_err("a protected branch refuses reset in every mode");
        assert_eq!(error.message_key, "branch.protected", "mode {mode:?}");
        assert_eq!(
            error.context.as_deref(),
            Some("global protected-branches: main matches main"),
            "mode {mode:?}"
        );
        assert_eq!(fixture.head(), third, "ref kept after {mode:?} refusal");
        assert_eq!(
            fixture.read("b.txt"),
            "b2\n",
            "worktree kept after {mode:?} refusal"
        );
    }

    let log = router
        .log(
            &repo_id,
            &[],
            &[],
            10,
            &git_core::api::LogFilterDto::default(),
        )
        .unwrap();
    let second_id = log
        .commits
        .iter()
        .find(|commit| commit.summary == "second")
        .unwrap()
        .id
        .clone();
    let error = router
        .reword(&repo_id, &second_id, "must not land")
        .unwrap_err();
    assert_eq!(error.message_key, "branch.protected");
    // The exact log (not a `contains`): a refused reword must not rewrite the
    // reworded commit nor replay anything on top of it.
    assert_eq!(
        fixture.git(&["log", "--format=%s"]),
        "third\nsecond\nseed\n"
    );
    assert_eq!(fixture.head(), third);

    let side = branch_id(&router, &repo_id, "side");
    let error = router
        .start_rebase(&repo_id, &side, None, None)
        .unwrap_err();
    assert_eq!(error.message_key, "branch.protected");
    assert_eq!(fixture.head(), third);
    // Refused before the sequencer started, so nothing was parked either.
    assert!(!router.operation_state(&repo_id).unwrap().rebase);

    assert!(
        router
            .undo_history(&repo_id, 50)
            .unwrap()
            .records
            .is_empty(),
        "a refused write must not leave an undo record"
    );
}

#[test]
fn protection_does_not_over_refuse_matching_only_or_unlisted_branches() {
    // The guard must refuse the branch the list names and nothing else: a rule
    // engine that blocked every lane would be indistinguishable from a working
    // one until the user could no longer reword anything.
    let fixture = Fixture::new();
    fixture.git(&["checkout", "--quiet", "-b", "topic"]);
    fixture.write("t.txt", "t1\n");
    fixture.commit_all("topic one");
    fixture.write("t.txt", "t2\n");
    fixture.commit_all("topic two");
    let router = router();
    let repo_id = open(&router, &fixture);
    router.set_protected_branches(ProtectedBranches::new(["release/*".to_string()]));

    let first = fixture.git(&["rev-parse", "HEAD^"]).trim().to_string();
    let snapshot = router
        .reset_to(
            &repo_id,
            &first,
            git_core::api::advanced::ResetModeDto::Hard,
            // Clean tree: the hard guard stays silent and this protection test
            // keeps testing protection, not the guard.
            false,
        )
        .unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(first.as_str()));

    // `first` is HEAD after the reset: the reword lands on the checked-out commit.
    router
        .reword(&repo_id, &first, "topic one reworded")
        .unwrap();
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]).trim(),
        "topic one reworded"
    );

    // An unlisted branch keeps all its history lanes: rebasing onto the ancestor
    // main ref must still run.
    router.refresh(&repo_id).unwrap();
    let main = branch_id(&router, &repo_id, "main");
    router.start_rebase(&repo_id, &main, None, None).unwrap();
    assert!(!router.operation_state(&repo_id).unwrap().rebase);
}

#[test]
fn protected_reset_reports_the_answering_layer_for_repository_overrides() {
    // The layer travels with the refusal because it names the settings list to fix.
    let fixture = Fixture::new();
    fixture.write("b.txt", "b1\n");
    fixture.commit_all("second");
    let router = router();
    let repo_id = open(&router, &fixture);
    let first = fixture.git(&["rev-parse", "HEAD^"]).trim().to_string();
    let tip = fixture.head();

    // An override replaces the global list: `main` is free again even though the
    // global list still names it.
    router.set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    router.set_protected_branch_overrides([(
        repo_id.clone(),
        ProtectedBranches::new(["release/*".to_string()]),
    )]);
    router
        .reset_to(
            &repo_id,
            &first,
            git_core::api::advanced::ResetModeDto::Hard,
            false,
        )
        .unwrap();
    assert_eq!(fixture.head(), first);
    router
        .reset_to(
            &repo_id,
            &tip,
            git_core::api::advanced::ResetModeDto::Hard,
            false,
        )
        .unwrap();
    assert_eq!(fixture.head(), tip);

    // The override protecting `main` answers, and says so in the context.
    router.set_protected_branch_overrides([(
        repo_id.clone(),
        ProtectedBranches::new(["main".to_string()]),
    )]);
    let error = router
        .reset_to(
            &repo_id,
            &first,
            git_core::api::advanced::ResetModeDto::Hard,
            // The override refusal must answer before the hard guard could have a
            // say; `false` also proves the refusal is not the guard misfiring.
            false,
        )
        .unwrap_err();
    assert_eq!(error.message_key, "branch.protected");
    assert_eq!(
        error.context.as_deref(),
        Some("repository protected-branches: main matches main")
    );
    assert_eq!(fixture.head(), tip);
}

#[test]
fn protected_branch_rule_does_not_stop_a_detached_head() {
    // Branch-scoped protection cannot name a detached HEAD: there is no branch
    // ref to lose, and refusing here would block checkout-detach workflows whose
    // commits belong to no protected list.
    let fixture = Fixture::new();
    fixture.write("b.txt", "b1\n");
    fixture.commit_all("second");
    let router = router();
    let repo_id = open(&router, &fixture);
    router.set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    fixture.git(&["checkout", "--quiet", "--detach"]);
    router.refresh(&repo_id).unwrap();
    let first = fixture.git(&["rev-parse", "HEAD^"]).trim().to_string();
    let snapshot = router
        .reset_to(
            &repo_id,
            &first,
            git_core::api::advanced::ResetModeDto::Hard,
            false,
        )
        .unwrap();
    assert_eq!(snapshot.head.as_deref(), Some(first.as_str()));
    assert_eq!(fixture.head(), first);
}

#[test]
fn amend_and_local_delete_obey_the_protected_list() {
    // Two enforcement holes with the same root cause — a lane that rewrites or removes
    // a protected branch without asking (2.10.4 已交付 ①/②). Asserted on the real
    // engine because the claim is physical: after each refusal the tip, the worktree
    // and the oplog are untouched.
    let fixture = Fixture::new();
    fixture.write("b.txt", "b1\n");
    let tip = fixture.commit_all("second");
    fixture.git(&["branch", "release/1.0"]);
    let state = tempfile::tempdir().unwrap();
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    let router = Arc::new(
        RepoRouter::new(read, write, sync, detector)
            .with_read_fallback(fallback)
            .with_oplog_dir(state.path().to_path_buf()),
    );
    let repo_id = open(&router, &fixture);
    router.set_protected_branches(ProtectedBranches::new([
        "main".to_string(),
        "release/*".to_string(),
    ]));
    router.refresh(&repo_id).unwrap();

    // Amend rewrites the tip the remote already has, and force push is itself refused
    // here — so an allowed amend produces a branch that can never be pushed again.
    fixture.write("b.txt", "b2\n");
    let staged = "b.txt".to_string();
    router
        .stage(&repo_id, std::slice::from_ref(&staged), true)
        .unwrap();
    let error = router
        .commit(
            &repo_id,
            "must not land",
            std::slice::from_ref(&staged),
            true,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .expect_err("amending a protected tip is a rewrite, not an append");
    assert_eq!(error.message_key, "branch.protected");
    assert_eq!(
        error.context.as_deref(),
        Some("global protected-branches: main matches main")
    );
    let error = router
        .commit_and_push(
            &repo_id,
            "must not land either",
            std::slice::from_ref(&staged),
            true,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .expect_err("the combined lane refuses too");
    assert_eq!(error.message_key, "branch.protected");
    // The staged content is still staged: a refusal that consumed the index would
    // leave the user's work in a state they did not ask for.
    assert_eq!(fixture.head(), tip, "ref kept after amend refusal");
    assert_eq!(fixture.read("b.txt"), "b2\n", "worktree kept");
    assert_eq!(
        fixture.git(&["log", "--format=%s"]),
        "second\nseed\n",
        "no commit and no amend rewrote anything"
    );
    assert!(
        fixture
            .git(&["status", "--porcelain", "--", "b.txt"])
            .starts_with('M'),
        "the refused amend must leave the staged change alone"
    );

    // Local delete now answers to the same list the remote delete obeys. `release/1.0`
    // is not checked out, so this is the realistic shape: the only reason the delete
    // fails is protection.
    let error = router
        .delete_branch(&repo_id, "release/1.0", false)
        .unwrap_err();
    assert_eq!(error.message_key, "branch.protected");
    assert_eq!(
        error.context.as_deref(),
        Some("global protected-branches: release/* matches release/1.0"),
        "a wildcard list has to name the rule that fired"
    );
    assert!(fixture.try_git(&["rev-parse", "--verify", "refs/heads/release/1.0"]));

    assert!(
        router
            .undo_history(&repo_id, 50)
            .unwrap()
            .records
            .is_empty(),
        "a refused write must not leave an undo record"
    );

    // The boundary stays where the other protected lanes put it: appending to a
    // protected branch is still an ordinary day's work, and an unlisted branch is
    // still deletable. Without these, "protection" would just mean "frozen".
    let appended = router
        .commit(
            &repo_id,
            "appended while protected",
            std::slice::from_ref(&staged),
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(fixture.head(), appended.id);
    router
        .create_branch(&repo_id, "topic", None, false)
        .unwrap();
    router.delete_branch(&repo_id, "topic", false).unwrap();
    assert!(!fixture.try_git(&["rev-parse", "--verify", "refs/heads/topic"]));
}

#[test]
fn merge_conflict_resolution_continue_and_abort() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "side"]);
    fixture.git(&["checkout", "--quiet", "side"]);
    fixture.write("a.txt", "side\n");
    fixture.commit_all("side edit");
    fixture.git(&["checkout", "--quiet", "main"]);
    fixture.write("a.txt", "main\n");
    fixture.commit_all("main edit");

    let router = router();
    let repo_id = open(&router, &fixture);
    let side = branch_id(&router, &repo_id, "side");
    let outcome = router.merge(&repo_id, &side, false, None).unwrap();
    assert_eq!(outcome.kind, MergeOutcomeKindDto::Conflicts);
    assert_eq!(outcome.conflicts, 1);
    let state = router.operation_state(&repo_id).unwrap();
    assert!(state.merge && state.conflicts && state.blocked);

    let content = router.conflict_content(&repo_id, "a.txt").unwrap();
    assert!(content.ours.unwrap().contains("main"));
    assert!(content.theirs.unwrap().contains("side"));
    let detail = router.conflict_detail(&repo_id, "a.txt").unwrap();
    assert_eq!(detail.blocks.len(), 1);

    router
        .save_resolution(&repo_id, "a.txt", "resolved\n")
        .unwrap();
    assert!(!router.operation_state(&repo_id).unwrap().conflicts);
    let snapshot = router
        .continue_operation(&repo_id, Some("Merge side"))
        .unwrap();
    assert!(!router.operation_state(&repo_id).unwrap().blocked);
    assert_eq!(snapshot.status.total, 0);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]).trim(),
        "Merge side"
    );
    assert_eq!(
        fixture
            .git(&["log", "-1", "--format=%P"])
            .split_whitespace()
            .count(),
        2
    );

    // A second merge that is aborted restores the pre-merge state.
    fixture.git(&["checkout", "--quiet", "-b", "side2", "main"]);
    fixture.write("a.txt", "side2\n");
    fixture.commit_all("side2 edit");
    fixture.git(&["checkout", "--quiet", "main"]);
    fixture.write("a.txt", "main2\n");
    fixture.commit_all("main2 edit");
    router.refresh(&repo_id).unwrap();
    let side2 = branch_id(&router, &repo_id, "side2");
    router.merge(&repo_id, &side2, false, None).unwrap();
    assert!(router.operation_state(&repo_id).unwrap().blocked);
    router.abort_operation(&repo_id).unwrap();
    assert!(!router.operation_state(&repo_id).unwrap().blocked);
    assert_eq!(fixture.read("a.txt"), "main2\n");
}

#[test]
fn remotes_fetch_pull_push_options_and_protection() {
    let fixture = Fixture::new();
    let remote_dir = tempfile::tempdir().unwrap();
    Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(remote_dir.path())
        .status()
        .unwrap();
    fixture.git(&[
        "remote",
        "add",
        "origin",
        remote_dir.path().to_str().unwrap(),
    ]);
    fixture.git(&["push", "-q", "-u", "origin", "main"]);
    // A bare repo created here still points HEAD at the default (often master);
    // make the initial branch explicit so clones check out main.
    Command::new("git")
        .args([
            "--git-dir",
            remote_dir.path().to_str().unwrap(),
            "symbolic-ref",
            "HEAD",
            "refs/heads/main",
        ])
        .status()
        .unwrap();

    let other_dir = tempfile::tempdir().unwrap();
    let other_root = other_dir.path().join("clone");
    Command::new("git")
        .args(["clone", "--quiet"])
        .arg(remote_dir.path())
        .arg(&other_root)
        .status()
        .unwrap();
    let other = Fixture::from_root(other_root, other_dir);
    other.git(&["config", "user.name", "Other"]);
    other.git(&["config", "user.email", "other@example.com"]);
    other.write("a.txt", "from other\n");
    other.commit_all("other edit");
    other.git(&["push", "-q", "origin", "main"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    router.fetch(&repo_id, None).unwrap();
    let tree = router.branch_tree(&repo_id).unwrap();
    let main = tree
        .local
        .iter()
        .find(|branch| branch.name == "main")
        .unwrap();
    assert_eq!(main.divergence.as_ref().unwrap().behind, 1);

    let pull = router
        .pull(
            &repo_id,
            PullOptionsDto {
                strategy: PullStrategyDto::Merge,
                ff_only: true,
                ..Default::default()
            },
            None,
            None,
        )
        .unwrap();
    assert_eq!(pull.conflicts, 0);
    assert_eq!(fixture.read("a.txt"), "from other\n");

    fixture.write("a.txt", "local\n");
    fixture.commit_all("local edit");
    router.create_tag(&repo_id, "v1", None, None).unwrap();
    let push = router
        .push(
            &repo_id,
            PushOptionsDto {
                remote: Some("origin".into()),
                branch: "main".into(),
                set_upstream: false,
                force_with_lease: true,
                tags: git_core::api::advanced::TagPushModeDto::All,
                up_to_here: None,
                remote_branch: None,
            },
        )
        .unwrap();
    assert_eq!(push.push, git_core::api::PushStatusDto::Pushed);
    assert_eq!(fixture.head(), remote_head(remote_dir.path()));

    // Push All up to Here: upload an explicit commit as a new remote branch.
    let up_to = fixture.head();
    let pushed_ref = router
        .push(
            &repo_id,
            PushOptionsDto {
                remote: Some("origin".into()),
                branch: "release".into(),
                set_upstream: false,
                force_with_lease: false,
                tags: git_core::api::advanced::TagPushModeDto::None,
                up_to_here: Some(up_to.clone()),
                remote_branch: None,
            },
        )
        .unwrap();
    assert_eq!(pushed_ref.push, git_core::api::PushStatusDto::Pushed);
    let output = Command::new("git")
        .args([
            "--git-dir",
            remote_dir.path().to_str().unwrap(),
            "rev-parse",
            "release",
        ])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), up_to);

    router.set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    let error = router
        .push(
            &repo_id,
            PushOptionsDto {
                remote: Some("origin".into()),
                branch: "main".into(),
                set_upstream: false,
                force_with_lease: true,
                tags: git_core::api::advanced::TagPushModeDto::None,
                up_to_here: None,
                remote_branch: None,
            },
        )
        .unwrap_err();
    assert_eq!(error.message_key, "branch.protected");

    // Remotes CRUD.
    router
        .add_remote(
            &repo_id,
            &git_core::api::advanced::RemoteDto {
                name: "backup".into(),
                url: "C:/mirror.git".into(),
            },
        )
        .unwrap();
    assert!(router
        .remotes(&repo_id)
        .unwrap()
        .remotes
        .iter()
        .any(|remote| remote.name == "backup"));
    router.rename_remote(&repo_id, "backup", "backup2").unwrap();
    router.remove_remote(&repo_id, "backup2").unwrap();
    assert!(!router
        .remotes(&repo_id)
        .unwrap()
        .remotes
        .iter()
        .any(|remote| remote.name == "backup2"));
}

fn remote_head(remote: &Path) -> String {
    let output = Command::new("git")
        .args(["--git-dir", remote.to_str().unwrap(), "rev-parse", "main"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn push_explicit_remote_branch_validates_tracks_and_protects_target() {
    fn remote_ref(remote: &Path, name: &str) -> String {
        let output = Command::new("git")
            .args([
                "--git-dir",
                remote.to_str().unwrap(),
                "rev-parse",
                "--verify",
                &format!("refs/heads/{name}"),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "remote ref {name} missing: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    let fixture = Fixture::new();
    let remote_dir = tempfile::tempdir().unwrap();
    Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(remote_dir.path())
        .status()
        .unwrap();
    fixture.git(&[
        "remote",
        "add",
        "origin",
        remote_dir.path().to_str().unwrap(),
    ]);
    fixture.git(&["push", "-q", "-u", "origin", "main"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    let main_before = fixture.head();
    let options =
        |branch: &str, target: Option<&str>, set_upstream: bool, lease: bool| PushOptionsDto {
            remote: Some("origin".into()),
            branch: branch.into(),
            set_upstream,
            force_with_lease: lease,
            tags: git_core::api::advanced::TagPushModeDto::None,
            up_to_here: None,
            remote_branch: target.map(str::to_string),
        };

    // A padded target is trimmed by the session; it lands on the remote target,
    // leaves the local main upstream untouched, and does not add tracking.
    let pushed = router
        .push(&repo_id, options("main", Some("  release  "), false, false))
        .unwrap();
    assert_eq!(pushed.push, git_core::api::PushStatusDto::Pushed);
    assert!(pushed.push_error.is_none());
    assert_eq!(remote_ref(remote_dir.path(), "release"), main_before);
    assert_eq!(
        fixture
            .git(&["config", "--get", "branch.main.merge"])
            .trim(),
        "refs/heads/main"
    );
    // git itself opportunistically updates the remote-tracking ref; what a
    // non-`-u` push must not do is write branch.main's tracking config.
    assert_eq!(
        fixture
            .git(&["config", "--get", "branch.main.remote"])
            .trim(),
        "origin"
    );

    // set_upstream writes the explicit target as the branch's merge ref, and the
    // push result reports the upstream that was actually recorded.
    fixture.git(&["checkout", "-q", "-b", "feature"]);
    let feature = fixture.head();
    let pushed = router
        .push(&repo_id, options("feature", Some("release2"), true, false))
        .unwrap();
    assert_eq!(pushed.push, git_core::api::PushStatusDto::Pushed);
    assert_eq!(remote_ref(remote_dir.path(), "release2"), feature);
    assert_eq!(
        fixture
            .git(&["config", "--get", "branch.feature.merge"])
            .trim(),
        "refs/heads/release2"
    );
    assert_eq!(
        fixture
            .git(&["config", "--get", "branch.feature.remote"])
            .trim(),
        "origin"
    );

    // Whitespace-only and structurally invalid targets are rejected before any
    // job or spawn; the per-cause refname key is preserved.
    let error = router
        .push(&repo_id, options("main", Some("   "), false, false))
        .unwrap_err();
    assert_eq!(error.code, "refname.invalid");
    assert_eq!(error.message_key, "refname.empty");
    assert_eq!(error.context.as_deref(), Some(""));
    let error = router
        .push(&repo_id, options("main", Some("bad..name"), false, false))
        .unwrap_err();
    assert_eq!(error.code, "refname.invalid");
    assert_eq!(error.message_key, "refname.double_dot");
    assert_eq!(error.context.as_deref(), Some("bad..name"));

    // Guarding only the local source would let a protected target be overwritten
    // through an unprotected branch. A force push checks both names.
    router.set_protected_branches(ProtectedBranches::new(["release".to_string()]));
    let error = router
        .push(&repo_id, options("main", Some("release"), false, true))
        .unwrap_err();
    assert_eq!(error.code, "branch.protected");
    assert_eq!(error.message_key, "branch.protected");
    // A non-force push to the protected target remains allowed.
    let pushed = router
        .push(&repo_id, options("main", Some("release"), false, false))
        .unwrap();
    assert_eq!(pushed.push, git_core::api::PushStatusDto::Pushed);
    // An unprotected local branch cannot force-push a protected target either.
    let error = router
        .push(&repo_id, options("feature", Some("release"), false, true))
        .unwrap_err();
    assert_eq!(error.code, "branch.protected");
    // Protecting the local branch alone is still enforced with an explicit target.
    router.set_protected_branches(ProtectedBranches::new(["main".to_string()]));
    let error = router
        .push(&repo_id, options("main", Some("fresh-target"), false, true))
        .unwrap_err();
    assert_eq!(error.code, "branch.protected");

    // Leased push to a target the remote does not have yet is allowed; the lease
    // is read from the remote itself and the new branch is created.
    router.set_protected_branches(ProtectedBranches::new(std::iter::empty::<String>()));
    let pushed = router
        .push(&repo_id, options("main", Some("fresh-target"), false, true))
        .unwrap();
    assert_eq!(pushed.push, git_core::api::PushStatusDto::Pushed);
    assert!(pushed.push_error.is_none());
    assert_eq!(remote_ref(remote_dir.path(), "fresh-target"), main_before);

    // The explicit target is not persisted by a non-`-u` push: main still
    // tracks main, and feature still tracks the target its `-u` push recorded.
    assert_eq!(
        fixture
            .git(&["config", "--get", "branch.main.merge"])
            .trim(),
        "refs/heads/main"
    );
    assert_eq!(
        fixture
            .git(&["config", "--get", "branch.feature.merge"])
            .trim(),
        "refs/heads/release2"
    );
}

#[test]
fn interactive_rebase_reword_revert_cherry_pick_and_drop() {
    let fixture = Fixture::new();
    fixture.write("b.txt", "b\n");
    fixture.commit_all("second");
    fixture.write("c.txt", "c\n");
    fixture.commit_all("third");
    let router = router();
    let repo_id = open(&router, &fixture);
    let log = router
        .log(
            &repo_id,
            &[],
            &[],
            10,
            &git_core::api::LogFilterDto::default(),
        )
        .unwrap();
    let second_id = log
        .commits
        .iter()
        .find(|commit| commit.summary == "second")
        .unwrap()
        .id
        .clone();

    router
        .reword(&repo_id, &second_id, "second reworded")
        .unwrap();
    assert!(fixture
        .git(&["log", "--format=%s"])
        .contains("second reworded"));

    // Reword rewrites descendants, so re-read the tip id before dropping it.
    let refreshed = router
        .log(
            &repo_id,
            &[],
            &[],
            10,
            &git_core::api::LogFilterDto::default(),
        )
        .unwrap();
    let third_id = refreshed
        .commits
        .iter()
        .find(|commit| commit.summary == "third")
        .unwrap()
        .id
        .clone();
    router.drop_commit(&repo_id, &third_id).unwrap();
    assert!(!fixture.git(&["log", "--format=%s"]).contains("third"));
    fixture.write("d.txt", "d\n");
    let fourth = fixture.commit_all("fourth");
    router
        .revert(
            &repo_id,
            &[fourth],
            false,
            None,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert!(!fixture.path().join("d.txt").exists());

    // Cherry-pick from a side branch.
    fixture.git(&["checkout", "--quiet", "-b", "pick"]);
    fixture.write("e.txt", "e\n");
    fixture.commit_all("pick edit");
    fixture.git(&["checkout", "--quiet", "main"]);
    router.refresh(&repo_id).unwrap();
    let pick = branch_id(&router, &repo_id, "pick");
    router.cherry_pick(&repo_id, &[pick], false, None).unwrap();
    assert_eq!(fixture.read("e.txt"), "e\n");
}

#[test]
fn blame_file_history_reflog_and_patch_apply() {
    let fixture = Fixture::new();
    fixture.write("history.txt", "line1\nline2\nline3\n");
    fixture.commit_all("add history");
    fixture.write("history.txt", "line1\nLINE2\nline3\n");
    fixture.commit_all("edit line2");
    fixture.write("history.txt", "line1\nLINE2\nline3\nline4\n");
    fixture.commit_all("append line4");
    let router = router();
    let repo_id = open(&router, &fixture);

    let blame = router.blame(&repo_id, "history.txt", None).unwrap();
    assert_eq!(blame.lines.len(), 4);
    assert_eq!(blame.lines[1].line, 2);
    assert_eq!(blame.lines[1].summary, "edit line2");
    assert!(blame.lines[3].summary.starts_with("append"));

    let history = router
        .file_history(&repo_id, "history.txt", None, 10)
        .unwrap();
    assert_eq!(history.commits.len(), 3);

    let reflog = router.reflog(&repo_id, 10).unwrap();
    assert!(!reflog.entries.is_empty());
    assert_eq!(reflog.entries[0].selector, "HEAD@{0}");

    fixture.write("history.txt", "patched\n");
    router.refresh(&repo_id).unwrap();
    let patch = router.worktree_patch(&repo_id, &[], None).unwrap();
    router
        .reset_to(
            &repo_id,
            &fixture.head(),
            git_core::api::advanced::ResetModeDto::Hard,
            // This is the discard-the-worktree-patch step of a patch round-trip:
            // dropping "patched\n" is the point, so the caller acknowledges it.
            true,
        )
        .unwrap();
    assert!(!fixture.read("history.txt").contains("patched"));
    router
        .apply_patch(
            &repo_id,
            &PatchRequestDto {
                patch: patch.text,
                cached: false,
                three_way: false,
            },
        )
        .unwrap();
    assert_eq!(fixture.read("history.txt"), "patched\n");
}

/// D143 (a bounded answer must self-report its boundary) for the file-history
/// lane. The assertions in `blame_file_history_reflog_and_patch_apply` ask at
/// `limit = 10` of a three-commit fixture, so `has_more` is trivially `false`
/// there and a regression that silently truncates this list has no failing test.
/// This one touches one path with five commits and asks for two — and the
/// load-bearing half is the exactly-one-page-deep ask: a history of exactly
/// `limit` commits is COMPLETE, while a producer satisfying `has_more` with
/// `items.len() == limit` (the bug the rule exists to kill) would report it as
/// truncated.
#[test]
fn bounded_file_history_reports_a_full_page_as_complete() {
    let fixture = Fixture::new();
    for index in 1..=5 {
        fixture.write("bounded.txt", &format!("edit {index}\n"));
        fixture.commit_all(&format!("bounded {index}"));
    }
    let router = router();
    let repo_id = open(&router, &fixture);

    let page = router
        .file_history(&repo_id, "bounded.txt", None, 2)
        .expect("bounded file history");
    assert_eq!(page.commits.len(), 2, "the probe row is never shown");
    assert!(
        page.has_more,
        "five touching commits with limit two must report a boundary"
    );

    // total == limit: a full page with nothing cut behind it.
    let exact = router
        .file_history(&repo_id, "bounded.txt", None, 5)
        .expect("one-page file history");
    assert_eq!(exact.commits.len(), 5);
    assert!(
        !exact.has_more,
        "a history exactly one page deep is complete, not truncated"
    );

    let deep = router
        .file_history(&repo_id, "bounded.txt", None, 10)
        .expect("deep file history");
    assert_eq!(deep.commits.len(), 5);
    assert!(
        !deep.has_more,
        "a deeper ask than the history needs nothing"
    );
    let ids = |page: &git_core::api::advanced::CommitListDto| -> Vec<String> {
        page.commits
            .iter()
            .map(|commit| commit.id.clone())
            .collect()
    };
    assert_eq!(
        ids(&exact),
        ids(&deep),
        "the boundary ask must not drop or reorder rows the deeper ask lists"
    );
}

/// The same rule for the reflog lane. The two read engines disagree about
/// whether a null-oid row belongs in the listing (`adapters/gix.rs` `reflog`
/// skips rows whose new oid is zero; the CLI lane does not), so the entry count
/// is never hardcoded: the total is derived from a deep read of the answering
/// lane itself, which keeps every count assertion true on both engines while the
/// `has_more` assertions stay engine-independent and still fail a producer that
/// reports `items.len() == limit`.
#[test]
fn bounded_reflog_reports_the_boundary_of_a_shallow_page() {
    let fixture = Fixture::new();
    fixture.write("r.txt", "one\n");
    fixture.commit_all("reflog one");
    fixture.write("r.txt", "two\n");
    fixture.commit_all("reflog two");
    fixture.git(&["checkout", "--quiet", "-b", "side"]);
    fixture.write("r.txt", "three\n");
    fixture.commit_all("side edit");
    fixture.git(&["checkout", "--quiet", "main"]);
    let router = router();
    let repo_id = open(&router, &fixture);

    let deep = router.reflog(&repo_id, 1_000).expect("deep reflog");
    let total = deep.entries.len();
    assert!(
        total > 2,
        "the fixture must outgrow the shallow page, got {total}"
    );
    assert!(
        !deep.has_more,
        "an ask deeper than the log itself lists everything"
    );

    let shallow = router.reflog(&repo_id, 2).expect("shallow reflog");
    assert_eq!(shallow.entries.len(), 2, "the probe row is never shown");
    assert!(
        shallow.has_more,
        "{total} entries with limit two must report a boundary"
    );

    // total == limit on the lane that answers: complete, not truncated.
    let exact = router
        .reflog(&repo_id, total as u32)
        .expect("one-page reflog");
    assert_eq!(exact.entries.len(), total);
    assert!(
        !exact.has_more,
        "a reflog exactly one page deep is complete, not truncated"
    );
}

/// The same rule for the push preview, on the lane that has an upstream. The
/// preview answers two different questions — `ahead_commits` for a tracked
/// branch, the first-parent chain for a local-only one — and those two listings
/// differ here only by the seed commit, so the seed's *absence* is what proves
/// the ahead-range lane actually ran; a preview that quietly fell back to the
/// no-upstream branch would make every `has_more` assertion below prove nothing
/// about `ahead_commits`.
#[test]
fn bounded_push_preview_reports_the_boundary_of_the_ahead_range() {
    let fixture = Fixture::new();
    let remote_dir = tempfile::tempdir().unwrap();
    Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(remote_dir.path())
        .status()
        .unwrap();
    fixture.git(&[
        "remote",
        "add",
        "origin",
        remote_dir.path().to_str().unwrap(),
    ]);
    fixture.git(&["push", "-q", "-u", "origin", "main"]);
    for index in 1..=4 {
        fixture.write("a.txt", &format!("ahead {index}\n"));
        fixture.commit_all(&format!("ahead {index}"));
    }
    let router = router();
    let repo_id = open(&router, &fixture);

    let deep = router
        .push_preview(&repo_id, "main", 100)
        .expect("deep push preview");
    let summaries: Vec<&str> = deep
        .commits
        .iter()
        .map(|commit| commit.summary.as_str())
        .collect();
    assert!(
        !summaries.contains(&"seed"),
        "the listing must be the upstream..tip range, not the first-parent chain: {summaries:?}"
    );
    assert_eq!(summaries.len(), 4, "{summaries:?}");
    assert!(
        !deep.has_more,
        "four ahead commits with limit one hundred must read as complete"
    );

    let shallow = router
        .push_preview(&repo_id, "main", 2)
        .expect("shallow push preview");
    assert_eq!(shallow.commits.len(), 2, "the probe row is never shown");
    assert!(
        shallow.has_more,
        "four ahead commits with limit two must report a boundary"
    );

    // total == limit: the whole ahead range on one page is complete.
    let exact = router
        .push_preview(&repo_id, "main", 4)
        .expect("one-page push preview");
    assert_eq!(exact.commits.len(), 4);
    assert!(
        !exact.has_more,
        "a push preview exactly one page deep is complete, not truncated"
    );
    let ids = |preview: &git_core::api::advanced::PushPreviewDto| -> Vec<String> {
        preview
            .commits
            .iter()
            .map(|commit| commit.id.clone())
            .collect()
    };
    assert_eq!(
        ids(&exact),
        ids(&deep),
        "the boundary ask must not drop or reorder rows the deeper ask lists"
    );
}

/// The preview lane end-to-end through the router and a real engine (2.14.3
/// 「预览」 / D42). The adapter unit tests pin git's answers; this pins the two
/// things only the wire can show: the request identity the UI gates Apply on
/// comes back on every verdict, and a patch that reaches outside the repository
/// is refused *with the offending path named* while the worktree stays untouched.
#[test]
fn patch_preview_echoes_the_request_and_refuses_paths_outside_the_repository() {
    let fixture = Fixture::new();
    fixture.write("clean.txt", "one\ntwo\nthree\n");
    // Neither direction of the patch below fits this file, which is what makes it
    // the stale-context case rather than the already-applied one.
    fixture.write("stale.txt", "one\nDOS\nthree\n");
    fixture.commit_all("base");
    let router = router();
    let repo_id = open(&router, &fixture);
    router.refresh(&repo_id).unwrap();

    let clean = router
        .preview_patch(
            &repo_id,
            &PatchRequestDto {
                patch: "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n".to_string(),
                cached: true,
                three_way: false,
            },
        )
        .unwrap();
    assert_eq!(clean.verdict, PatchVerdictDto::Clean);
    assert!(
        clean.cached,
        "a cached verdict must not look like a worktree one"
    );
    assert!(!clean.three_way);
    assert_eq!(clean.files.len(), 1);
    assert_eq!(clean.files[0].status, PatchFileStatusDto::Applies);
    assert_eq!(
        (clean.files[0].additions, clean.files[0].deletions),
        (Some(1), Some(1))
    );
    // The verdict is a promise about one exact request, so the flags are part of
    // its identity; `apply_patch` below runs the worktree variant instead.
    assert!(
        fixture.read("a.txt").contains("two"),
        "a preview may not write anything"
    );

    // A patch whose *reverse* fits is its own answer: git refuses it forward and
    // accepts it backwards, and the refusal lane is the only place that spends a
    // spawn asking which of the two happened. Pinned end-to-end because the UI
    // offers a different action for "already applied" than for "does not apply".
    let applied = router
        .preview_patch(
            &repo_id,
            &PatchRequestDto {
                patch: "diff --git a/clean.txt b/clean.txt\n--- a/clean.txt\n+++ b/clean.txt\n@@ -1,3 +1,3 @@\n one\n-Deux\n+two\n three\n".to_string(),
                cached: false,
                three_way: false,
            },
        )
        .unwrap();
    assert_eq!(applied.verdict, PatchVerdictDto::Conflict);
    assert_eq!(applied.files[0].status, PatchFileStatusDto::AlreadyApplied);

    // Genuinely stale context: neither direction fits, and the refusing path is
    // named rather than reported as an unparsable patch.
    let conflict = router
        .preview_patch(
            &repo_id,
            &PatchRequestDto {
                patch: "diff --git a/stale.txt b/stale.txt\n--- a/stale.txt\n+++ b/stale.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n".to_string(),
                cached: false,
                three_way: false,
            },
        )
        .unwrap();
    assert_eq!(conflict.verdict, PatchVerdictDto::Conflict);
    assert_eq!(conflict.files[0].status, PatchFileStatusDto::Conflict);
    assert_eq!(conflict.files[0].path, "stale.txt");
    assert!(
        fixture.read("stale.txt").contains("DOS"),
        "a preview may not write anything"
    );

    // D42: the escape is judged from the patch text, so the answer does not
    // depend on whether the external target happens to exist on this machine.
    let victim = fixture.path().join("..").join("preview-victim.txt");
    for materialize in [false, true] {
        if materialize {
            std::fs::write(&victim, "victim\n").unwrap();
        }
        let rejected = router
            .preview_patch(
                &repo_id,
                &PatchRequestDto {
                    patch: "diff --git a/../preview-victim.txt b/../preview-victim.txt\n--- a/../preview-victim.txt\n+++ b/../preview-victim.txt\n@@ -1,1 +1,1 @@\n-victim\n+pwned\n".to_string(),
                    cached: false,
                    three_way: false,
                },
            )
            .unwrap();
        assert_eq!(
            rejected.verdict,
            PatchVerdictDto::Rejected,
            "materialize={materialize}"
        );
        assert_eq!(
            rejected
                .files
                .iter()
                .map(|file| file.status)
                .collect::<Vec<_>>(),
            vec![PatchFileStatusDto::Rejected],
            "a refusal must name the path the user has to fix"
        );
        assert_eq!(rejected.files[0].path, "../preview-victim.txt");
        assert_eq!(
            fixture.read("a.txt"),
            "one\ntwo\nthree\n",
            "a refused patch may not touch the worktree"
        );
        if materialize {
            assert_eq!(
                std::fs::read_to_string(&victim).unwrap(),
                "victim\n",
                "a refused patch may not write outside the repository either"
            );
            std::fs::remove_file(&victim).unwrap();
        }
    }

    // The engine's refusal is the same answer through the write lane, so Apply
    // and Preview can never disagree about what counts as a patch.
    let failure = router
        .apply_patch(
            &repo_id,
            &PatchRequestDto {
                patch: "diff --git a/.git/hooks/pre-commit b/.git/hooks/pre-commit\n--- a/.git/hooks/pre-commit\n+++ b/.git/hooks/pre-commit\n@@ -0,0 +1 @@\n+#!/bin/sh\n".to_string(),
                cached: false,
                three_way: false,
            },
        )
        .unwrap_err();
    assert_eq!(failure.code, "E_PATCH_OUTSIDE_REPOSITORY");
    assert_eq!(failure.message_key, "patch.outside_repository");
    assert_eq!(failure.context.as_deref(), Some(".git/hooks/pre-commit"));
    assert!(!fixture.path().join(".git/hooks/pre-commit").exists());
}

#[test]
fn hunk_staging_only_moves_selected_hunk_to_index() {
    let fixture = Fixture::new();
    let lines: Vec<String> = (1..=20).map(|index| format!("line{index}")).collect();
    fixture.write("hunk.txt", &(lines.join("\n") + "\n"));
    fixture.commit_all("hunk base");
    let mut edited = lines.clone();
    edited[1] = "LINE2".into();
    edited[15] = "LINE16".into();
    fixture.write("hunk.txt", &(edited.join("\n") + "\n"));

    let router = router();
    let repo_id = open(&router, &fixture);
    router.refresh(&repo_id).unwrap();
    let diff = router
        .diff(&repo_id, "hunk.txt", &DiffBaselineDto::Head, None, None)
        .unwrap();

    // The context-lines setting is a viewer option, not a repository one: the
    // same worktree must render more surrounding text on request and fall back to
    // the design default when the caller has no viewer (2.13.1 Diff).
    let rows = |context: Option<u8>| {
        router
            .diff(&repo_id, "hunk.txt", &DiffBaselineDto::Head, None, context)
            .unwrap()
            .hunks
            .iter()
            .map(|hunk| hunk.lines.len() as u32)
            .sum::<u32>()
    };
    let default_rows = diff
        .hunks
        .iter()
        .map(|hunk| hunk.lines.len() as u32)
        .sum::<u32>();
    assert_eq!(rows(None), default_rows);
    assert_eq!(
        rows(Some(git_core::settings::DEFAULT_CONTEXT_LINES)),
        default_rows
    );
    assert!(
        rows(Some(8)) > default_rows,
        "{} > {}",
        rows(Some(8)),
        default_rows
    );
    assert!(
        rows(Some(1)) < default_rows,
        "{} < {}",
        rows(Some(1)),
        default_rows
    );
    // Zero is clamped to one context line, never to a bare hunk.
    assert_eq!(rows(Some(0)), rows(Some(1)));
    assert_eq!(diff.change_count, 2);
    // The write takes the viewer's context: this diff was read with `None`, so the
    // write says `None` too, which is what the UI does with `settings.diff.contextLines`.
    router
        .stage_hunks(&repo_id, "hunk.txt", &[0], None, None)
        .unwrap();

    let staged = fixture.git(&["diff", "--cached", "--", "hunk.txt"]);
    assert!(staged.contains("+LINE2"));
    assert!(!staged.contains("+LINE16"));
    let unstaged = fixture.git(&["diff", "--", "hunk.txt"]);
    assert!(unstaged.contains("+LINE16"));
    assert!(!unstaged.contains("+LINE2"));
}

/// Positions are only meaningful inside the partition that produced them, so the
/// write must recompute at the viewer's context — not at the design default. This
/// uses two changes four lines apart, which one context line keeps as two hunks
/// while the default of three merges into one (`2*3 >= 3` intervening lines).
#[test]
fn hunk_staging_refuses_positions_from_a_different_context() {
    let fixture = Fixture::new();
    let lines: Vec<String> = (1..=20).map(|index| format!("line{index}")).collect();
    fixture.write("near.txt", &(lines.join("\n") + "\n"));
    fixture.commit_all("near base");
    let mut edited = lines.clone();
    edited[4] = "LINE5".into();
    edited[8] = "LINE9".into();
    fixture.write("near.txt", &(edited.join("\n") + "\n"));

    let router = router();
    let repo_id = open(&router, &fixture);
    router.refresh(&repo_id).unwrap();
    let hunk_count = |context: Option<u8>| {
        router
            .diff(&repo_id, "near.txt", &DiffBaselineDto::Head, None, context)
            .unwrap()
            .hunks
            .len()
    };
    // The premise, stated as an assertion so the test cannot pass vacuously if the
    // merge rule ever changes.
    assert_eq!(hunk_count(Some(1)), 2);
    assert_eq!(hunk_count(None), 1);

    // The same index 1 against the default partition names nothing: in-range would
    // be the wrong answer, so this is a stale refusal, never a silent no-op. Asked
    // before the successful write so the two assertions share one untouched index.
    let failure = router
        .stage_hunks(&repo_id, "near.txt", &[1], None, None)
        .unwrap_err();
    assert_eq!(failure.message_key, "stage.stale_selection");
    // The diagnostic names the path and the partition it rejected, so the log tells
    // which hunk of which file was stale; the UI's sentence keeps only the path.
    let context = failure.context.expect("stale refusal names the selection");
    assert!(context.starts_with("near.txt"), "{context}");
    assert!(context.contains("1 hunk(s)"), "{context}");
    assert!(
        fixture
            .git(&["diff", "--cached", "--", "near.txt"])
            .is_empty(),
        "a refused write must leave the index alone"
    );

    // A viewer at one context line can stage the second change alone.
    router
        .stage_hunks(&repo_id, "near.txt", &[1], Some(1), None)
        .unwrap();
    let staged = fixture.git(&["diff", "--cached", "--", "near.txt"]);
    assert!(staged.contains("+LINE9"));
    assert!(!staged.contains("+LINE5"));
}

#[test]
fn git_console_runs_argument_arrays() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    let output = router
        .console(
            &repo_id,
            &[
                "git".into(),
                "rev-parse".into(),
                "--is-inside-work-tree".into(),
            ],
        )
        .unwrap();
    assert_eq!(output.code, 0);
    assert_eq!(output.stdout.trim(), "true");
    assert!(output.command.starts_with("git rev-parse"));
    let bad = router
        .console(&repo_id, &["definitely-not-a-command".into()])
        .unwrap();
    assert_ne!(bad.code, 0);
    assert!(!bad.stderr.is_empty());
}

#[test]
fn commit_options_sign_off_author_and_hooks() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);

    // Sign-off appends the trailer from the configured identity.
    fixture.write("a.txt", "signed\n");
    router.refresh(&repo_id).unwrap();
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    router
        .commit(
            &repo_id,
            "feat: signed",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto {
                sign_off: true,
                author: None,
                run_hooks: None,
                // `None` = the panel did not say, so the router answers from
                // `git.signCommits` (off in this fixture): a sign-off trailer is
                // not a GPG signature and must not imply one (2.13.1).
                sign: None,
                ..git_core::api::CommitOptionsDto::default()
            },
        )
        .unwrap();
    let body = fixture.git(&["log", "-1", "--format=%B"]);
    assert!(body.contains("Signed-off-by: Integration <integration@example.com>"));

    // Author override applies to the commit only; the committer stays configured.
    fixture.write("a.txt", "authored\n");
    router.refresh(&repo_id).unwrap();
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    router
        .commit(
            &repo_id,
            "feat: on behalf",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto {
                sign_off: false,
                author: Some(git_core::api::CommitAuthorDto {
                    name: "Grace Hopper".into(),
                    email: "grace@example.com".into(),
                }),
                run_hooks: None,
                // Explicit `Some(false)`: this is the case where the panel says
                // "not this time", which must win over any setting and produce an
                // unsigned commit even though an author override is in play.
                sign: Some(false),
                ..git_core::api::CommitOptionsDto::default()
            },
        )
        .unwrap();
    let author = fixture.git(&["log", "-1", "--format=%an <%ae>"]);
    assert_eq!(author.trim(), "Grace Hopper <grace@example.com>");
    let committer = fixture.git(&["log", "-1", "--format=%cn <%ce>"]);
    assert_eq!(committer.trim(), "Integration <integration@example.com>");

    // A failing pre-commit hook blocks the commit; disabling hooks lets it land.
    let hooks = fixture.root.join(".git").join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho blocked by hook >&2\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fixture.write("a.txt", "hooked\n");
    router.refresh(&repo_id).unwrap();
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    let error = router
        .commit(
            &repo_id,
            "feat: blocked",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap_err();
    assert_eq!(error.message_key, "commit.hook_failed");
    // Restricted mode is separate: a hook alone forces trust before commit.
    router
        .commit(
            &repo_id,
            "feat: hook skipped",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto {
                run_hooks: Some(false),
                ..git_core::api::CommitOptionsDto::default()
            },
        )
        .unwrap();
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]).trim(),
        "feat: hook skipped"
    );

    // commit-msg can rewrite the message exactly like system git.
    std::fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    let msg_hook = hooks.join("commit-msg");
    std::fs::write(
        &msg_hook,
        "#!/bin/sh\nprintf '%s\n\nRewritten-%s\n' \"$(head -n1 \"$1\")\" \"$$\" > \"$1\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&msg_hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fixture.write("a.txt", "rewritten\n");
    router.refresh(&repo_id).unwrap();
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    router
        .commit(
            &repo_id,
            "feat: original",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    let rewritten = fixture.git(&["log", "-1", "--format=%B"]);
    assert!(rewritten.starts_with("feat: original"));
    assert!(rewritten.contains("Rewritten-"));
}

#[test]
fn restricted_repository_requires_trust_for_writes() {
    let fixture = Fixture::new();
    // Executable config is exactly what DESIGN.md D11 restricts.
    fixture.git(&["config", "core.fsmonitor", "C:/evil.exe"]);
    let router = router();
    let repo_id = open(&router, &fixture);
    let report = router.trust_report(&repo_id).unwrap();
    assert!(report.restricted);
    assert!(!report.trusted);
    assert!(report
        .executable_keys
        .iter()
        .any(|key| key == "core.fsmonitor"));

    fixture.write("a.txt", "blocked\n");
    router.refresh(&repo_id).unwrap();
    let error = router.stage(&repo_id, &["a.txt".into()], true).unwrap_err();
    assert_eq!(error.message_key, "repo.restricted");

    let accepted = router.accept_trust(&repo_id).unwrap();
    assert!(accepted.trusted);
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    router
        .commit(
            &repo_id,
            "trusted commit",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
}

#[test]
fn commit_staged_only_path_keeps_the_unstaged_half_in_the_worktree() {
    // D1 (上线前功能审计报告): after a staged edit and a further unstaged edit the
    // same path has two rows (`MM a.txt`). Ticking the STAGED row only must commit
    // the index content as it stands: the unstaged half must not be folded in by a
    // re-stage, and must remain in the work tree after `sync_index_paths`.
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);

    fixture.write("a.txt", "staged line\n");
    fixture.git(&["add", "a.txt"]);
    fixture.write("a.txt", "staged line\nunstaged line\n");
    router.refresh(&repo_id).unwrap();
    let snapshot = router.snapshot(&repo_id).unwrap();
    let a_rows: Vec<_> = snapshot
        .changes
        .iter()
        .filter(|change| change.path == "a.txt")
        .collect();
    assert_eq!(
        a_rows.len(),
        2,
        "precondition: a staged and an unstaged row"
    );

    router
        .commit(
            &repo_id,
            "staged only",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto {
                staged_only: Some(vec!["a.txt".into()]),
                ..git_core::api::CommitOptionsDto::default()
            },
        )
        .unwrap();

    let committed = fixture.git(&["show", "HEAD:a.txt"]);
    assert_eq!(committed, "staged line\n");
    assert_eq!(fixture.read("a.txt"), "staged line\nunstaged line\n");
    assert_eq!(
        fixture.git(&["status", "--porcelain"]).trim_end(),
        " M a.txt"
    );
    assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
    // The snapshot the panel would draw again shows only the unstaged row.
    let after = router.snapshot(&repo_id).unwrap();
    let after_rows: Vec<_> = after
        .changes
        .iter()
        .filter(|change| change.path == "a.txt")
        .collect();
    assert_eq!(after_rows.len(), 1);
    assert_eq!(after_rows[0].stage, git_core::api::StageDto::Unstaged);
}

#[test]
fn revoked_trust_stops_an_already_open_repository() {
    // The settings page's trust row is a security control, so un-ticking it has to
    // reach the session that is already running (2.13.2 / D40's 「保存后立即生效」
    // contract). Before this lane existed the grant was one-way in-process: the
    // document said "not trusted", the settings push skipped trust entirely, and the
    // repository kept executing its own hooks until restart.
    let fixture = Fixture::new();
    fixture.git(&["config", "core.fsmonitor", "C:/evil.exe"]);
    let router = router();
    let repo_id = open(&router, &fixture);
    fixture.write("a.txt", "first\n");
    router.refresh(&repo_id).unwrap();

    router.accept_trust(&repo_id).unwrap();
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();

    // A save whose document no longer carries the decision (the user unchecked the
    // box and the settings page patched it away) revokes the open session.
    router.set_trusted_repositories(Vec::new());
    assert!(
        !router.trust_report(&repo_id).unwrap().trusted,
        "a repository with executable config and no decision in the document is restricted"
    );
    fixture.write("a.txt", "second\n");
    router.refresh(&repo_id).unwrap();
    let error = router.stage(&repo_id, &["a.txt".into()], true).unwrap_err();
    assert_eq!(error.message_key, "repo.restricted");

    // And an explicit `false` is honoured the same way as an absent key, so the two
    // shapes of "not trusted" cannot diverge.
    router.set_trusted_repositories(vec![(repo_id.clone(), false)]);
    let error = router.stage(&repo_id, &["a.txt".into()], true).unwrap_err();
    assert_eq!(error.message_key, "repo.restricted");

    // Re-trusting through the document works without re-opening the tab.
    router.set_trusted_repositories(vec![(repo_id.clone(), true)]);
    assert!(router.trust_report(&repo_id).unwrap().trusted);
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();
}

#[test]
fn granted_trust_before_open_applies_to_the_first_session() {
    // The startup path pushes the document's decisions before any repository opens;
    // a repository restored as trusted must not require a banner click first.
    let fixture = Fixture::new();
    fixture.git(&["config", "core.fsmonitor", "C:/evil.exe"]);
    let router = router();
    // The document is keyed by the repository id the engine derives, so the grant is
    // pushed after deriving it the same way `open` does.
    let repo_id = open(&router, &fixture);
    router.set_trusted_repositories(vec![(repo_id.clone(), true)]);
    fixture.write("a.txt", "granted\n");
    router.refresh(&repo_id).unwrap();
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();

    // Revoking it and re-opening (close + open) stays revoked: the router set, not
    // only the live session, is the authority for a fresh session.
    router.set_trusted_repositories(Vec::new());
    router.close(&repo_id).unwrap();
    let reopened = open(&router, &fixture);
    assert!(!router.trust_report(&reopened).unwrap().trusted);
}

#[test]
fn restricted_repository_stays_repairable_without_trust() {
    // Deleting a remote is the way *out* of a poisoned `.git/config`, so it must not
    // sit behind the trust decision the payload is waiting on: accepting trust to
    // remove one remote also enables every other executable key in the file. The
    // adapter-side measurement (`GIT_TRACE` shows `git remote remove` spawning
    // nothing) is documented on the implementation in `adapters::cli`.
    let fixture = Fixture::new();
    fixture.git(&["config", "core.fsmonitor", "C:/evil.exe"]);
    let poisoned = "--upload-pack=touch MARK";
    // Written by hand rather than through `git config`, which refuses a name it
    // cannot resolve — that refusal is exactly what a third-party config bypasses.
    let config = fixture.root.join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[remote \"--upload-pack=touch MARK\"]\n\turl = C:/victim\n");
    std::fs::write(config, text).unwrap();
    let router = router();
    let repo_id = open(&router, &fixture);
    assert!(router.trust_report(&repo_id).unwrap().restricted);

    // Reads that explain the situation stay available...
    let list = router.remotes(&repo_id).unwrap();
    assert!(
        list.remotes.iter().any(|remote| remote.name == poisoned),
        "the hostile name must be listed so the user can act on it"
    );

    // ...sync does not: it is the lane the name is dangerous in.
    let error = router.fetch(&repo_id, Some(poisoned)).unwrap_err();
    assert_eq!(error.message_key, "repo.restricted");

    // And the repair works without accepting trust.
    router.remove_remote(&repo_id, poisoned).unwrap();
    assert!(!router
        .remotes(&repo_id)
        .unwrap()
        .remotes
        .iter()
        .any(|remote| remote.name == poisoned));
    assert!(
        !router.trust_report(&repo_id).unwrap().trusted,
        "repairing must not silently trust the repository"
    );
}

#[test]
fn remote_list_never_echoes_an_embedded_credential() {
    // DESIGN.md 4.10: a credential never leaves the engine for a display surface.
    // `git remote -v` prints the configured URL verbatim, so the masking is the only
    // thing between a stored PAT and the screen, the toast and a diagnostic bundle.
    let fixture = Fixture::new();
    fixture.git(&[
        "remote",
        "add",
        "tok",
        "https://user:ghp_SECRETt0ken@host/x.git",
    ]);
    let router = router();
    let repo_id = open(&router, &fixture);

    let list = router.remotes(&repo_id).unwrap();
    let entry = list
        .remotes
        .iter()
        .find(|remote| remote.name == "tok")
        .expect("remote listed");
    assert_eq!(entry.url, "https://host/x.git");
    assert!(
        entry.credentials_embedded,
        "the dialog needs the flag to warn instead of showing a plain URL"
    );
    let leaked: Vec<&str> = list
        .remotes
        .iter()
        .filter(|remote| remote.url.contains("ghp_") || remote.url.contains("user:"))
        .map(|remote| remote.name.as_str())
        .collect();
    assert!(leaked.is_empty(), "credential leaked for {leaked:?}");
}

#[test]
fn rebase_non_interactive_interactive_and_abort() {
    let fixture = Fixture::new();
    fixture.git(&["checkout", "--quiet", "-b", "topic"]);
    fixture.write("t.txt", "t1\n");
    fixture.commit_all("topic one");
    fixture.write("t.txt", "t2\n");
    fixture.commit_all("topic two");
    fixture.write("t.txt", "t3\n");
    fixture.commit_all("topic three");
    fixture.git(&["checkout", "--quiet", "main"]);
    fixture.write("m.txt", "main\n");
    fixture.commit_all("main move");
    fixture.git(&["checkout", "--quiet", "topic"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    let main = branch_id(&router, &repo_id, "main");
    router.start_rebase(&repo_id, &main, None, None).unwrap();
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]).trim(),
        "topic three"
    );
    let linear = fixture.git(&["log", "--format=%s"]);
    assert!(linear.contains("main move") && linear.contains("topic one"));
    assert_eq!(
        fixture
            .git(&["rev-list", "--count", "--merges", "HEAD"])
            .trim(),
        "0"
    );

    // Interactive rebase: drop the middle commit, reword the tip.
    let log = router
        .log(
            &repo_id,
            &[],
            &[],
            10,
            &git_core::api::LogFilterDto::default(),
        )
        .unwrap();
    let tip = log.commits[0].id.clone();
    let middle = log.commits[1].id.clone();
    let base_parent = log.commits[2].id.clone();
    let todo = git_core::api::advanced::RebaseTodoDto {
        entries: vec![
            git_core::api::advanced::RebaseEntryDto {
                action: git_core::api::advanced::RebaseActionDto::Pick,
                id: middle.clone(),
                summary: "topic two".into(),
            },
            git_core::api::advanced::RebaseEntryDto {
                action: git_core::api::advanced::RebaseActionDto::Reword,
                id: tip,
                summary: "topic three".into(),
            },
        ],
    };
    // `upstream` is the parent of the oldest kept commit in git's todo model.
    router
        .start_rebase(&repo_id, &base_parent, None, Some(todo))
        .unwrap();
    let summary = fixture.git(&["log", "-2", "--format=%s"]);
    assert!(
        !summary.contains("topic one"),
        "dropped commit is gone: {summary}"
    );

    // Conflict rebase: abort restores the pre-rebase worktree and branch.
    fixture.git(&["checkout", "--quiet", "main"]);
    fixture.write("c.txt", "main version\n");
    fixture.commit_all("conflicting main");
    fixture.git(&["checkout", "--quiet", "-b", "conflict-topic", "HEAD~1"]);
    fixture.write("c.txt", "topic version\n");
    fixture.commit_all("conflicting topic");
    router.refresh(&repo_id).unwrap();
    let main_tip = branch_id(&router, &repo_id, "main");
    let before = fixture.head();
    router
        .start_rebase(&repo_id, &main_tip, None, None)
        .unwrap();
    assert!(router.rebase_state(&repo_id).unwrap().in_progress);
    assert!(fixture.read("c.txt").contains("<<<<<<<"));
    router.rebase_abort(&repo_id, false).unwrap();
    assert!(!router.rebase_state(&repo_id).unwrap().in_progress);
    assert_eq!(fixture.head(), before);
    assert_eq!(fixture.read("c.txt"), "topic version\n");
}

#[test]
fn line_staging_projects_only_selected_lines() {
    let fixture = Fixture::new();
    fixture.write("lines.txt", "a\nb\nc\n");
    fixture.commit_all("line base");
    fixture.write("lines.txt", "a\nB\nc\n");
    let router = router();
    let repo_id = open(&router, &fixture);
    router.refresh(&repo_id).unwrap();
    let selections = vec![
        git_core::api::advanced::StageLineDto {
            side: git_core::api::advanced::StageLineSideDto::Left,
            line: 2,
        },
        git_core::api::advanced::StageLineDto {
            side: git_core::api::advanced::StageLineSideDto::Right,
            line: 2,
        },
    ];
    router
        .stage_lines(&repo_id, "lines.txt", &selections)
        .unwrap();
    let staged = fixture.git(&["diff", "--cached", "--", "lines.txt"]);
    assert!(staged.contains("-b"));
    assert!(staged.contains("+B"));
    let unstaged = fixture.git(&["diff", "--", "lines.txt"]);
    assert!(
        unstaged.trim().is_empty(),
        "worktree matches index after full-line staging: {unstaged}"
    );
    assert_eq!(fixture.read("lines.txt"), "a\nB\nc\n");
}

/// Feature branch that rewrites `a.txt` and adds `new.txt` + `staged.txt`,
/// leaving HEAD back on main so the caller can build the dirty worktree.
fn feature_touching(repo: &Fixture) {
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    repo.write("a.txt", "feature version\n");
    repo.write("new.txt", "feature new\n");
    repo.write("staged.txt", "staged from feature\n");
    repo.commit_all("feature rewrites a.txt and adds two files");
    repo.git(&["checkout", "--quiet", "main"]);
}

/// The everyday worktree Smart Checkout has to survive: a modification and an
/// untracked file whose names the target branch also uses.
fn dirty_worktree(repo: &Fixture) {
    repo.write("a.txt", "local edit\n");
    repo.write("new.txt", "my own new file\n");
}

/// A file whose lines are numbered, so a test can edit two of them by index.
fn lines(count: usize) -> String {
    (1..=count).map(|i| format!("line {i}\n")).collect()
}

/// Replace one line of a numbered file. Edits far apart merge on a stash restore,
/// edits on neighbouring lines do not (measured against system git), so the index
/// is how a test chooses between those two outcomes.
fn edit_line(text: &str, index: usize, content: &str) -> String {
    let mut parts: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    parts[index] = format!("{content}\n");
    parts.concat()
}

#[test]
fn smart_checkout_reports_the_blocked_plan_without_touching_anything() {
    let repo = Fixture::new();
    let state = tempfile::tempdir().unwrap();
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    // The read fallback matters even for a refusal: the trust probe behind the write
    // gate has no gix implementation, so without it the session fails closed and every
    // write is refused as repo.restricted instead of answering the question asked here.
    let router = Arc::new(
        RepoRouter::new(read, write, sync, detector)
            .with_read_fallback(fallback)
            .with_oplog_dir(state.path().to_path_buf()),
    );
    let repo_id = open(&router, &repo);
    feature_touching(&repo);
    dirty_worktree(&repo);
    router.refresh(&repo_id).unwrap();

    let outcome = router.checkout_branch_smart(&repo_id, "feature").unwrap();
    let CheckoutOutcomeDto::Blocked { plan } = &outcome else {
        panic!("a target that rewrites the dirty paths must be refused, got {outcome:?}");
    };
    assert_eq!(plan.blocked_count, 2);
    assert!(!plan.truncated);
    assert_eq!(
        plan.blocked
            .iter()
            .map(|row| (row.path.as_str(), row.reason))
            .collect::<Vec<_>>(),
        vec![
            ("a.txt", BlockReasonDto::LocalChanges),
            ("new.txt", BlockReasonDto::Untracked),
        ],
        "the reason has to travel with the path so the shell can offer the right recovery"
    );
    // Refusal is a value: HEAD, worktree and stash are exactly as they were.
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
    assert_eq!(repo.read("a.txt"), "local edit\n");
    assert_eq!(repo.read("new.txt"), "my own new file\n");
    assert!(router.stash_list(&repo_id).unwrap().entries.is_empty());
    // And there is nothing to undo, so nothing was recorded.
    assert!(router.undo_state(&repo_id).unwrap().record.is_none());

    // A target that does not touch the dirty paths switches even while dirty: the
    // pre-check is about the paths a switch would overwrite, not about dirtiness in
    // general (measured: git itself allows exactly this).
    repo.git(&["branch", "sibling"]);
    let switched = router.checkout_branch_smart(&repo_id, "sibling").unwrap();
    let CheckoutOutcomeDto::Switched { snapshot, .. } = &switched else {
        panic!("switching to an identical target must not be refused, got {switched:?}");
    };
    assert_eq!(snapshot.head_branch.as_deref(), Some("sibling"));
    assert_eq!(
        repo.read("a.txt"),
        "local edit\n",
        "the worktree came along"
    );
    let record = router
        .undo_state(&repo_id)
        .unwrap()
        .record
        .expect("a switch that moved HEAD is undoable");
    assert_eq!(record.kind, "checkout");
    assert_eq!(record.summary.as_deref(), Some("sibling"));
}

#[test]
fn smart_checkout_parks_the_blocking_work_and_restores_it() {
    let repo = Fixture::new();
    let router = router();
    let repo_id = open(&router, &repo);
    let base = lines(40);
    repo.write("a.txt", &base);
    repo.commit_all("base");
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    repo.write("a.txt", &edit_line(&base, 1, "feature header"));
    repo.commit_all("feature edits the top of a.txt");
    repo.git(&["checkout", "--quiet", "main"]);
    repo.write("a.txt", &edit_line(&base, 24, "local edit"));
    // Untracked work the switch does not touch has to survive it.
    repo.write("new.txt", "my own new file\n");
    router.refresh(&repo_id).unwrap();

    let outcome = router
        .checkout_branch_stashing(&repo_id, "feature")
        .unwrap();
    let CheckoutOutcomeDto::Switched {
        snapshot,
        restore_conflicts,
    } = &outcome
    else {
        panic!("parking the blocking path must let the switch through, got {outcome:?}");
    };
    assert_eq!(snapshot.head_branch.as_deref(), Some("feature"));
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "feature");
    assert!(
        restore_conflicts.is_empty(),
        "a non-overlapping restore is clean and must not be reported as conflicted: {restore_conflicts:?}"
    );
    let after = repo.read("a.txt");
    assert!(
        after.contains("feature header\n") && after.contains("local edit\n"),
        "both sides of the file survive the restore: {after:?}"
    );
    assert!(!after.contains("<<<<<<<"), "{after:?}");
    assert_eq!(repo.read("new.txt"), "my own new file\n");
    let porcelain = repo.git(&["status", "--porcelain"]);
    let status: Vec<&str> = porcelain.lines().map(str::trim).collect();
    assert_eq!(
        status,
        vec!["M a.txt", "?? new.txt"],
        "the restore puts the work back as an unstaged modification; the untracked file survived"
    );
    assert_eq!(
        router.stash_list(&repo_id).unwrap().entries.len(),
        0,
        "the entry this command created is popped, not left behind"
    );
}

#[test]
fn smart_checkout_reports_a_conflicted_restore_and_keeps_the_entry() {
    let repo = Fixture::new();
    let router = router();
    let repo_id = open(&router, &repo);
    let base = lines(6);
    repo.write("a.txt", &base);
    repo.commit_all("base");
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    repo.write("a.txt", &edit_line(&base, 1, "feature header"));
    repo.commit_all("feature edits line 2");
    repo.git(&["checkout", "--quiet", "main"]);
    // Neighbouring line: git merges hunks with three lines of context each, so these
    // two edits overlap and the restore cannot be clean (measured: system git exits 1
    // with CONFLICT (content) and keeps the entry).
    repo.write("a.txt", &edit_line(&base, 2, "local edit"));
    router.refresh(&repo_id).unwrap();

    let outcome = router
        .checkout_branch_stashing(&repo_id, "feature")
        .unwrap();
    let CheckoutOutcomeDto::Switched {
        snapshot,
        restore_conflicts,
    } = &outcome
    else {
        panic!("a conflicted restore still means HEAD moved, got {outcome:?}");
    };
    assert_eq!(snapshot.head_branch.as_deref(), Some("feature"));
    assert_eq!(
        restore_conflicts,
        &["a.txt".to_string()],
        "the shell needs the paths this restore turned conflicted"
    );
    let after = repo.read("a.txt");
    assert!(
        after.contains("<<<<<<<"),
        "the conflict state has to be in the worktree, not swallowed: {after:?}"
    );
    let list = router.stash_list(&repo_id).unwrap();
    assert_eq!(
        list.entries.len(),
        1,
        "the parked work stays recoverable while the conflict is unresolved"
    );
    let ours = git_core::domain::checkout::smart_stash_message("feature", "main");
    assert!(
        git_core::domain::checkout::is_smart_stash_message(&list.entries[0].message, &ours),
        "and the retained entry is recognisably ours: {:?}",
        list.entries[0].message
    );
}

#[test]
fn smart_checkout_refuses_to_park_an_untracked_collision() {
    let repo = Fixture::new();
    let router = router();
    let repo_id = open(&router, &repo);
    feature_touching(&repo);
    dirty_worktree(&repo);
    router.refresh(&repo_id).unwrap();

    let outcome = router
        .checkout_branch_stashing(&repo_id, "feature")
        .unwrap();
    let CheckoutOutcomeDto::Blocked { plan } = &outcome else {
        panic!(
            "an untracked file the target branch tracks is 2.10.4's rename/delete row, not a stash case, got {outcome:?}"
        );
    };
    assert_eq!(plan.blocked_count, 2);
    // Nothing was parked and nothing was switched, so every file is where the user left
    // it - the state the dialog's rename / delete / cancel actions build on.
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
    assert_eq!(repo.read("a.txt"), "local edit\n");
    assert_eq!(repo.read("new.txt"), "my own new file\n");
    assert!(router.stash_list(&repo_id).unwrap().entries.is_empty());
    // The discard action does clear it: untracked work is deleted, the tracked half is
    // restored, and the switch goes through.
    let outcome = router
        .checkout_branch_discarding(&repo_id, "feature")
        .unwrap();
    let CheckoutOutcomeDto::Switched { snapshot, .. } = &outcome else {
        panic!("discarding the listed work must let the switch through, got {outcome:?}");
    };
    assert_eq!(snapshot.head_branch.as_deref(), Some("feature"));
    assert_eq!(repo.read("new.txt"), "feature new\n");
}

#[test]
fn smart_checkout_discard_and_switch_removes_only_the_blocking_work() {
    let repo = Fixture::new();
    let router = router();
    let repo_id = open(&router, &repo);
    feature_touching(&repo);
    dirty_worktree(&repo);
    repo.write("side.txt", "unrelated\n");
    // A path staged as new is not in HEAD, so restoring it from HEAD would leave the
    // file on disk and block the switch again; it belongs in the added bucket.
    repo.write("staged.txt", "mine\n");
    repo.git(&["add", "staged.txt"]);
    router.refresh(&repo_id).unwrap();

    let CheckoutOutcomeDto::Blocked { plan } =
        router.checkout_branch_smart(&repo_id, "feature").unwrap()
    else {
        panic!("staged new work must block as well");
    };
    assert_eq!(
        plan.blocked_count, 3,
        "a.txt, new.txt and the staged new file"
    );

    let outcome = router
        .checkout_branch_discarding(&repo_id, "feature")
        .unwrap();
    let CheckoutOutcomeDto::Switched { snapshot, .. } = &outcome else {
        panic!("discarding the listed work must let the switch through, got {outcome:?}");
    };
    assert_eq!(snapshot.head_branch.as_deref(), Some("feature"));
    assert_eq!(
        repo.read("a.txt"),
        "feature version\n",
        "the local edit is gone"
    );
    assert_eq!(
        repo.read("new.txt"),
        "feature new\n",
        "the target version wins"
    );
    assert_eq!(
        repo.read("staged.txt"),
        "staged from feature\n",
        "the staged new file is out of the index and replaced"
    );
    assert_eq!(
        repo.read("side.txt"),
        "unrelated\n",
        "unlisted work survives"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]).trim(), "?? side.txt");
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]).trim(), "");
}

#[test]
fn smart_checkout_only_touches_the_stash_entry_it_created() {
    let repo = Fixture::new();
    let router = router();
    let repo_id = open(&router, &repo);
    // An entry the user stashed earlier, unrelated to this switch.
    repo.write("a.txt", "parked earlier\n");
    router.refresh(&repo_id).unwrap();
    router
        .stash_push(&repo_id, Some("keep me"), false, false, &[])
        .unwrap();
    let base = lines(40);
    repo.write("a.txt", &base);
    repo.commit_all("base");
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    repo.write("a.txt", &edit_line(&base, 1, "feature header"));
    repo.commit_all("feature edits the top");
    repo.git(&["checkout", "--quiet", "main"]);
    repo.write("a.txt", &edit_line(&base, 24, "local edit"));
    router.refresh(&repo_id).unwrap();

    let outcome = router
        .checkout_branch_stashing(&repo_id, "feature")
        .unwrap();
    let CheckoutOutcomeDto::Switched {
        restore_conflicts, ..
    } = &outcome
    else {
        panic!("the switch must go through, got {outcome:?}");
    };
    assert!(restore_conflicts.is_empty(), "{restore_conflicts:?}");
    let after = repo.read("a.txt");
    assert!(
        after.contains("feature header\n") && after.contains("local edit\n"),
        "{after:?}"
    );
    let list = router.stash_list(&repo_id).unwrap();
    assert_eq!(list.entries.len(), 1, "the foreign entry is still there");
    assert!(
        list.entries[0].message.contains("keep me"),
        "ownership is proven by the message, never by position: {:?}",
        list.entries[0].message
    );
}

/// `behavior.maxOpenRepos` applied mid-session: saving a *smaller* cap must
/// re-decide residency right now (2.13.1 「保存后立即生效」), releasing the least
/// recently used background tabs the same way an over-cap open does (4.7 「超出按
/// LRU 关闭最久未用的 Suspended 会话」) — and the tab the user is looking at must
/// survive it.
#[test]
fn shrinking_the_tab_cap_closes_least_recently_used_tabs_to_the_new_cap() {
    use git_core::api::TabLifecycleDto;

    let dir = tempfile::tempdir().unwrap();
    let mut repos = Vec::new();
    for name in ["a", "b", "c"] {
        let root = dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        let status = std::process::Command::new("git")
            .args(["init", "--quiet", "--initial-branch=main"])
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(status.success(), "git init in {root:?}");
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        for args in [
            vec!["config", "user.name", "Integration"],
            vec!["config", "user.email", "integration@example.com"],
            vec!["add", "a.txt"],
            vec!["commit", "--quiet", "-m", "seed"],
        ] {
            let status = std::process::Command::new("git")
                .args(&args)
                .current_dir(&root)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} in {root:?}");
        }
        repos.push(root);
    }

    // A cap of three so all three fit; the shrink to two is what the test drives.
    let router = router_with_capacity(3);
    let ids: Vec<String> = repos
        .iter()
        .map(|root| router.open(root.to_str().unwrap()).unwrap().repo_id.clone())
        .collect();
    // Opening claims Active, so the two older tabs parked as their successor took
    // the slot — exactly the state a user leaves behind by clicking through tabs.
    let before = router.tabs_state().unwrap();
    assert_eq!(before.tabs.len(), 3, "all three fit under the starting cap");
    assert_eq!(
        before.active.as_deref(),
        Some(ids[2].as_str()),
        "the last opened tab owns Active"
    );
    let suspended_before: Vec<&str> = before
        .tabs
        .iter()
        .filter(|tab| tab.state == TabLifecycleDto::Suspended)
        .map(|tab| tab.repo_id.as_str())
        .collect();
    assert_eq!(
        suspended_before.len(),
        2,
        "the two tabs behind the Active one are 挂起, hence droppable: {suspended_before:?}"
    );

    router.set_ledger_capacity(2).unwrap();

    let after = router.tabs_state().unwrap();
    assert_eq!(
        after.tabs.len(),
        2,
        "over-cap by one, so one background tab is released"
    );
    assert_eq!(
        after.active.as_deref(),
        Some(ids[2].as_str()),
        "the tab being looked at is never the victim"
    );
    let remaining: Vec<&str> = after.tabs.iter().map(|tab| tab.repo_id.as_str()).collect();
    assert!(
        !remaining.contains(&ids[0].as_str()),
        "the least recently used tab is the one that goes: {remaining:?}"
    );
    assert!(
        remaining.contains(&ids[1].as_str()) && remaining.contains(&ids[2].as_str()),
        "newest background tab and Active tab stay: {remaining:?}"
    );
    // The ledger must agree with the sessions, or a forgotten close would occupy a
    // slot forever (see `close`'s comment on `ledger.forget`).
    assert_eq!(router.capacity(), 2, "the cap in force is the saved one");
    assert!(
        router.open(repos[0].to_str().unwrap()).is_ok(),
        "re-opening the released repository works — its slot was freed, not leaked"
    );
    assert_eq!(router.tabs_state().unwrap().tabs.len(), 2);
}
