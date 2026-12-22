//! Real-engine integration: Router + gix reads + git2 writes + system-git sync.
//! This is the closest automated equivalent of the desktop smoke test.

use git_core::adapters::cli::CliSync;
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::{DiffBaselineDto, LineStatusDto, LogFilterDto, RefKindDto};
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, SyncFactory, WriteFactory};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

struct Fixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let fixture = Self { _dir: dir, root };
        fixture.git(&["init", "--quiet", "--initial-branch=main"]);
        fixture.git(&["config", "user.name", "Integration"]);
        fixture.git(&["config", "user.email", "integration@example.com"]);
        // Pin the checkout conversion policy off, the same reason `edit_lane.rs`
        // pins it: the machine's global `core.autocrlf` otherwise decides what
        // bytes a file holds after any git write (including `git apply` of our
        // own export), which would make the byte-for-byte assertions below
        // depend on the test host rather than on the product.
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write("a.txt", "one\n");
        fixture.git(&["add", "a.txt"]);
        fixture.git(&["commit", "--quiet", "-m", "seed"]);
        fixture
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

    fn write(&self, relative: &str, content: &str) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

fn router() -> Arc<RepoRouter> {
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: git_core::app::ReadFallbackFactory =
        Arc::new(|path| Ok(Box::new(git_core::adapters::cli::CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    Arc::new(RepoRouter::new(read, write, sync, detector).with_read_fallback(fallback))
}

#[test]
fn commit_diff_log_and_branch_flow_on_real_repository() {
    let fixture = Fixture::new();
    let router = router();
    let opened = router.open(fixture.path().to_str().unwrap()).unwrap();
    let repo_id = opened.repo_id.clone();
    assert_eq!(opened.snapshot.head_branch.as_deref(), Some("main"));
    assert!(opened.snapshot.changes.is_empty());

    // Working-tree change is visible after refresh, then staged and committed.
    fixture.write("a.txt", "two\n");
    let snapshot = router.refresh(&repo_id).unwrap();
    assert_eq!(snapshot.changes.len(), 1);
    assert_eq!(snapshot.changes[0].path, "a.txt");
    let staged = router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    assert_eq!(staged.changes[0].stage, git_core::api::StageDto::Staged);
    let commit = router
        .commit(
            &repo_id,
            "feat: two",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(commit.id.len(), 40);
    assert!(router.snapshot(&repo_id).unwrap().changes.is_empty());

    // Log window data: summary, parents, refs, detail and commit-vs-parent diff.
    let page = router
        .log(&repo_id, &[], &[], 10, &LogFilterDto::default())
        .unwrap();
    assert_eq!(page.commits.len(), 2);
    assert_eq!(page.commits[0].summary, "feat: two");
    assert!(page.commits[0]
        .refs
        .iter()
        .any(|badge| badge.name == "main" && badge.kind == RefKindDto::CurrentBranch));
    let detail = router.log_detail(&repo_id, &page.commits[0].id).unwrap();
    assert!(detail.message.contains("feat: two"));
    assert_eq!(detail.changed_files.len(), 1);
    let diff = router
        .commit_diff(&repo_id, &page.commits[0].id, "a.txt", None, None)
        .unwrap();
    assert!(diff.change_count >= 1);

    // Recent-message dropdown.
    let recent = router.recent_messages(&repo_id, 5).unwrap();
    assert_eq!(recent.messages[0], "feat: two");

    // Branch tree + checkout (double-click semantics).
    router
        .dispatch(git_core::api::RepoCommand::BranchTree {
            repo_id: repo_id.clone(),
        })
        .unwrap();
    fixture.git(&["branch", "feature"]);
    let tree = router.branch_tree(&repo_id).unwrap();
    assert_eq!(tree.local.len(), 2);
    assert!(tree
        .local
        .iter()
        .any(|branch| branch.is_head && branch.name == "main"));
    let checked_out = router.checkout_branch(&repo_id, "feature").unwrap();
    assert_eq!(checked_out.head_branch.as_deref(), Some("feature"));
    assert_eq!(fixture.git(&["branch", "--show-current"]).trim(), "feature");

    // Rollback: tracked restore + added file deletion.
    fixture.write("a.txt", "three\n");
    fixture.write("c.txt", "new\n");
    router.stage(&repo_id, &["c.txt".into()], true).unwrap();
    router.refresh(&repo_id).unwrap();
    let result = router
        .rollback(&repo_id, &["a.txt".into(), "c.txt".into()], true)
        .unwrap();
    assert_eq!(result.tracked_count, 1);
    assert_eq!(result.added_count, 1);
    assert!(!fixture.path().join("c.txt").exists());
    assert_eq!(fixture.git(&["status", "--porcelain"]).trim(), "");

    // Ignore an untracked file.
    fixture.write("notes.tmp", "tmp\n");
    router.refresh(&repo_id).unwrap();
    let ignored = router
        .ignore(
            &repo_id,
            &["notes.tmp".into()],
            git_core::api::IgnoreTargetDto::Gitignore,
        )
        .unwrap();
    assert_eq!(ignored.written, 1);
    assert!(std::fs::read_to_string(fixture.path().join(".gitignore"))
        .unwrap()
        .contains("notes.tmp"));
}

#[test]
fn commit_and_push_pushes_to_bare_remote() {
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
    let repo_id = router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    fixture.write("a.txt", "pushed\n");
    router.refresh(&repo_id).unwrap();
    router.stage(&repo_id, &["a.txt".into()], true).unwrap();
    let result = router
        .commit_and_push(
            &repo_id,
            "feat: push",
            &["a.txt".into()],
            false,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(result.push, git_core::api::PushStatusDto::Pushed);
    let remote_head = Command::new("git")
        .args([
            "--git-dir",
            remote_dir.path().to_str().unwrap(),
            "rev-parse",
            "main",
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&remote_head.stdout).trim(),
        result.commit.id
    );
}

#[test]
fn diff_viewer_shows_untracked_and_modified_files() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    fixture.write("a.txt", "one\ntwo\n");
    fixture.write("fresh.txt", "hello\n");
    router.refresh(&repo_id).unwrap();

    let modified = router
        .diff(&repo_id, "a.txt", &DiffBaselineDto::Head, None, None)
        .unwrap();
    assert_eq!(modified.change_count, 1);
    let untracked = router
        .diff(&repo_id, "fresh.txt", &DiffBaselineDto::Head, None, None)
        .unwrap();
    assert_eq!(untracked.status, git_core::api::DiffStatusDto::Text);
    assert_eq!(untracked.change_count, 1);
    assert!(untracked.hunks[0]
        .lines
        .iter()
        .any(|line| line.status == LineStatusDto::Added));
}

#[test]
fn generated_worktree_patch_passes_git_apply_check() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    fixture.write("a.txt", "one\nTWO\n");
    fixture.write("new.txt", "brand new\n");
    router.refresh(&repo_id).unwrap();

    let patch = router.worktree_patch(&repo_id, &[], None).unwrap();
    assert!(patch.text.contains("diff --git a/a.txt b/a.txt"));
    assert!(patch.text.contains("diff --git a/new.txt b/new.txt"));
    let patch_path = fixture.path().join("changes.patch");
    std::fs::write(&patch_path, &patch.text).unwrap();
    let output = Command::new("git")
        .args(["apply", "--cached", "--check"])
        .arg(&patch_path)
        .current_dir(fixture.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git apply --check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The base-path half of the rename read (DESIGN.md D106 ⑤, closed by the `-M`
/// listing): the diff pane must read the LEFT column at the rename source. With
/// the destination as the base the answer is `Absent` — the path never existed in
/// HEAD — so every line of a byte-identical file renders as added, one centimetre
/// from a header saying 「由 a.txt 改名而来」. These are the two shapes the pane
/// can show, and each has a different honest answer.
#[test]
fn staged_diff_reads_a_rename_base_at_the_source_path() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    fixture.git(&["mv", "a.txt", "renamed.txt"]);
    router.refresh(&repo_id).unwrap();

    let pure = router
        .staged_diff(&repo_id, "renamed.txt", None, None)
        .unwrap();
    assert_eq!(
        pure.rename_from.as_deref(),
        Some("a.txt"),
        "a staged rename must state its source"
    );
    // git's own answer under `-M`: the bytes did not change, so there is no line.
    assert_eq!(pure.status, git_core::api::DiffStatusDto::Text);
    assert_eq!(
        pure.change_count, 0,
        "a pure rename rendered as added lines is the bug this guards: {:?}",
        pure.hunks
    );

    // A rename that also edits content: only the edited line may show, and the
    // source must still be named. This needs a multi-line file — replacing the
    // single line of `a.txt` would drop similarity below git's own 50 % pairing
    // threshold, and git would then honestly report delete + add instead of a
    // rename (the threshold the engine's `-M`/`Rewrites` reads are pinned to).
    fixture.write("story.txt", "one\ntwo\nthree\nfour\n");
    fixture.git(&["add", "story.txt"]);
    fixture.git(&["commit", "--quiet", "-m", "seed story"]);
    fixture.git(&["mv", "story.txt", "tales.txt"]);
    fixture.write("tales.txt", "one\nTWO\nthree\nfour\n");
    fixture.git(&["add", "tales.txt"]);
    router.refresh(&repo_id).unwrap();
    let edited = router
        .staged_diff(&repo_id, "tales.txt", None, None)
        .unwrap();
    assert_eq!(
        edited.rename_from.as_deref(),
        Some("story.txt"),
        "a rename with an edit is still a rename: {:?}",
        edited
    );
    assert_eq!(edited.change_count, 1);
    let statuses: Vec<_> = edited.hunks[0]
        .lines
        .iter()
        .map(|line| line.status)
        .collect();
    assert!(
        statuses.contains(&LineStatusDto::Removed) && statuses.contains(&LineStatusDto::Added),
        "a rename-with-edit must show the edit, not the whole file: {:?}",
        edited.hunks
    );
    assert_eq!(
        edited.hunks[0]
            .lines
            .iter()
            .filter(|line| line.status == LineStatusDto::Added)
            .count(),
        1,
        "the only added line is the edited one"
    );
}

/// The commit-tab half of the same rule, plus the listing it is derived from: the
/// details pane lists this commit's rows from `commit_detail`, so when that read
/// answers a `renamed` row the diff header must agree — one read, two surfaces
/// (D106 ⑤). The pre-`-M` shape was an added row and a deleted row, which lists
/// as two files and renders the destination as all-added.
#[test]
fn commit_diff_of_a_committed_rename_is_one_renamed_row_sourced_at_the_old_path() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    fixture.git(&["mv", "a.txt", "renamed.txt"]);
    fixture.git(&["commit", "--quiet", "-m", "rename a"]);
    let page = router
        .log(&repo_id, &[], &[], 10, &LogFilterDto::default())
        .unwrap();
    let id = page.commits[0].id.clone();

    let detail = router.log_detail(&repo_id, &id).unwrap();
    assert_eq!(
        detail.changed_files.len(),
        1,
        "-M must pair the rename into one row: {:?}",
        detail.changed_files
    );
    let row = &detail.changed_files[0];
    assert_eq!(row.path, "renamed.txt");
    assert_eq!(row.kind, git_core::api::ChangeKindDto::Renamed);
    assert_eq!(row.old_path.as_deref(), Some("a.txt"));

    let diff = router
        .commit_diff(&repo_id, &id, "renamed.txt", None, None)
        .unwrap();
    assert_eq!(diff.rename_from.as_deref(), Some("a.txt"));
    assert_eq!(
        diff.change_count, 0,
        "the commit tab must not paint a pure rename as new content: {:?}",
        diff.hunks
    );
    // The premise this re-aim removes, measured on a path whose base really is
    // absent: an absent side has no lines, so the pane renders every line as
    // added. That is what the un-re-aimed rename read produced — a rename whose
    // hunks claim all of the content is new. The seed commit is that shape
    // legitimately (a root commit has no parent), so its answer is the control.
    let seed = &page.commits[1].id;
    let added = router
        .commit_diff(&repo_id, seed, "a.txt", None, None)
        .unwrap();
    assert_eq!(added.status, git_core::api::DiffStatusDto::Text);
    assert_eq!(added.rename_from, None, "an addition states no source");
    assert_eq!(added.change_count, 1);
    assert_eq!(
        added.hunks[0]
            .lines
            .iter()
            .filter(|line| line.status == LineStatusDto::Removed)
            .count(),
        0,
        "an absent base contributes no removed lines — the shape the rename must not take"
    );
}

/// The export half of the commit tab: `-M` made `commit_patch_inner`'s rename arm
/// the live path, so a committed rename now exports as ONE rename section instead of
/// an add row plus a delete row. The value of that section is cross-repository: this
/// replays the export in a second clone rolled back to the parent — the shape of
/// "apply the patch from this commit on my machine" — and demands the file actually
/// moved rather than being duplicated.
#[test]
fn commit_patch_of_a_rename_applies_in_another_clone_and_moves_the_file() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    let parent = fixture.git(&["rev-parse", "HEAD"]).trim().to_string();
    fixture.git(&["mv", "a.txt", "renamed.txt"]);
    fixture.git(&["commit", "--quiet", "-m", "rename a"]);
    let page = router
        .log(&repo_id, &[], &[], 10, &LogFilterDto::default())
        .unwrap();
    let id = page.commits[0].id.clone();

    let patch = router.commit_patch(&repo_id, &id, None).unwrap();
    assert!(
        patch
            .text
            .contains("rename from a.txt\nrename to renamed.txt\n"),
        "commit export lost the rename lines: {:?}",
        patch.text
    );
    assert!(
        !patch.text.contains("rename to a.txt") && !patch.text.contains("new file mode"),
        "the export must be one rename section, not add + delete: {:?}",
        patch.text
    );

    let other = tempfile::tempdir().unwrap();
    // `-c` rather than a later `config` call because the clone's own checkout is
    // the first thing that converts bytes: a new clone does not inherit the
    // fixture's local `core.autocrlf=false`, and the host's global setting would
    // otherwise decide what the seed file and the applied patch both land with.
    fixture.git(&[
        "clone",
        "--quiet",
        "--no-hardlinks",
        "-c",
        "core.autocrlf=false",
        ".",
        other.path().to_str().unwrap(),
    ]);
    let other_git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(other.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} in clone: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    // Land the clone on the patch's own base, which is where a reviewer of this
    // commit would be standing.
    other_git(&["reset", "--hard", "--quiet", &parent]);
    assert!(other.path().join("a.txt").exists());
    assert!(!other.path().join("renamed.txt").exists());

    let patch_path = other.path().join("rename.patch");
    std::fs::write(&patch_path, &patch.text).unwrap();
    let output = Command::new("git")
        .args(["apply", "--index"])
        .arg(&patch_path)
        .current_dir(other.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git apply --index failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !other.path().join("a.txt").exists(),
        "applying the commit export must remove the rename source"
    );
    assert_eq!(
        std::fs::read_to_string(other.path().join("renamed.txt")).unwrap(),
        "one\n"
    );
    // `--index` stages it: git's own answer must be one rename entry, which is the
    // whole point of exporting a rename rather than an add plus a delete.
    assert!(
        other_git(&["status", "--porcelain=v2", "--untracked-files=no"]).starts_with("2 R. "),
        "the applied export must stage a rename: {}",
        other_git(&["status", "--porcelain=v2"])
    );
}

/// The rename-awareness regression (probe `.tmp/r46-rnprobe/apply`): the
/// pre-fix `staged_patch` encoded a staged rename as an add-only section for
/// the destination, which `git apply` *accepted* while leaving the source on
/// disk — accepted and silently wrong. This replays the export against the
/// pre-rename state and demands that both halves of the rename actually move.
#[test]
fn staged_rename_export_applies_as_rename_and_removes_source() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id;
    fixture.git(&["mv", "a.txt", "renamed.txt"]);
    router.refresh(&repo_id).unwrap();

    let patch = router.staged_patch(&repo_id, &[], None).unwrap();
    assert!(
        patch
            .text
            .contains("rename from a.txt\nrename to renamed.txt\n"),
        "export lost the rename lines: {:?}",
        patch.text
    );
    assert!(
        patch.text.contains("diff --git a/a.txt b/renamed.txt\n"),
        "rename header must name the source on the a/ side: {:?}",
        patch.text
    );
    // The exact pre-fix bug shape: an add-only section for the destination.
    assert!(
        !patch.text.contains("new file mode"),
        "rename exported as an addition: {:?}",
        patch.text
    );

    // Roll the repo back to the pre-rename state (a.txt in worktree and
    // index, no renamed.txt) and replay the export the way a user on another
    // clone would.
    fixture.git(&["reset", "--hard", "--quiet"]);
    assert!(fixture.path().join("a.txt").exists());
    assert!(!fixture.path().join("renamed.txt").exists());
    // Captured after the reset, not from the fixture literal: checkout
    // applies the platform's eol filter, so the worktree bytes the patch must
    // reproduce are the bytes on disk, not the bytes in the blob.
    let source_bytes = std::fs::read(fixture.path().join("a.txt")).unwrap();

    let patch_path = fixture.path().join("rename.patch");
    std::fs::write(&patch_path, &patch.text).unwrap();
    let output = Command::new("git")
        .args(["apply"])
        .arg(&patch_path)
        .current_dir(fixture.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git apply failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // Both halves moved: the source is GONE (the pre-fix patch left it), the
    // destination exists with the source's content.
    assert!(
        !fixture.path().join("a.txt").exists(),
        "applying the export must remove the rename source"
    );
    assert_eq!(
        std::fs::read(fixture.path().join("renamed.txt")).unwrap(),
        source_bytes
    );
}
