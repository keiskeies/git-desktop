//! Compare view integration (DESIGN.md 2.14.2): three-dot uses the merge base,
//! two-dot the left tip, paging continues without overlap, and unrelated
//! histories fail with a localizable key instead of an empty page.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::CompareModeDto;
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, ReadFallbackFactory, SyncFactory, WriteFactory};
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

fn open(router: &Arc<RepoRouter>, fixture: &Fixture) -> String {
    router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id
}

/// Rev-parse trimmed: the ground truth for the ids the compare reports.
fn rev(fixture: &Fixture, name: &str) -> String {
    fixture.git(&["rev-parse", name]).trim().to_string()
}

fn compare(
    router: &Arc<RepoRouter>,
    repo_id: &str,
    left: &str,
    right: &str,
    mode: CompareModeDto,
    limit: u32,
    cursor: Option<u32>,
) -> git_core::api::CompareDto {
    router
        .compare(repo_id, left, right, mode, limit, cursor)
        .unwrap()
}

#[test]
fn three_dot_compare_uses_merge_base_and_reports_change_kinds() {
    let fixture = Fixture::new();
    // keep.txt exists at the merge base so renaming it on the branch yields a
    // real R entry: git only pairs a rename with a deletion visible on the base
    // side of the diff.
    fixture.write("keep.txt", "kept\n");
    fixture.commit_all("base keep");
    fixture.git(&["checkout", "--quiet", "-b", "topic"]);
    fixture.write("t.txt", "t1\n");
    fixture.commit_all("topic one");
    // Delete one file, add another and rename the third so Added/Deleted/Renamed
    // all appear in one comparison.
    fixture.git(&["rm", "--quiet", "a.txt"]);
    fixture.write("t.txt", "t1\nt2\n");
    fixture.commit_all("topic edit and delete");
    fixture.git(&["mv", "keep.txt", "moved.txt"]);
    fixture.commit_all("topic rename");
    fixture.git(&["checkout", "--quiet", "main"]);
    fixture.write("m.txt", "main\n");
    fixture.commit_all("main one");

    let router = router();
    let repo_id = open(&router, &fixture);

    let page = compare(
        &router,
        &repo_id,
        "main",
        "topic",
        CompareModeDto::ThreeDots,
        100,
        None,
    );
    assert_eq!(page.mode, CompareModeDto::ThreeDots);
    let merge_base = fixture
        .git(&["merge-base", "main", "topic"])
        .trim()
        .to_string();
    assert_eq!(page.base, merge_base);
    assert_eq!(page.left, rev(&fixture, "main"));
    assert_eq!(page.right, rev(&fixture, "topic"));

    let summaries: Vec<&str> = page.commits.iter().map(|c| c.summary.as_str()).collect();
    assert_eq!(
        summaries,
        vec!["topic rename", "topic edit and delete", "topic one"],
        "three-dot lists only the right side, newest first"
    );
    assert!(!page.has_more);
    assert_eq!(page.next, 3);

    let kinds: std::collections::BTreeMap<&str, _> = page
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.kind))
        .collect();
    assert_eq!(
        kinds.get("a.txt"),
        Some(&git_core::api::ChangeKindDto::Deleted)
    );
    assert_eq!(
        kinds.get("moved.txt"),
        Some(&git_core::api::ChangeKindDto::Renamed),
        "rename detection (-M) reports the destination path"
    );
    assert_eq!(
        kinds.get("t.txt"),
        Some(&git_core::api::ChangeKindDto::Added)
    );
    assert_eq!(page.files.len(), 3, "delete + add + rename");
}

#[test]
fn two_dot_compare_uses_left_tip_as_base() {
    let fixture = Fixture::new();
    fixture.write("m.txt", "main\n");
    fixture.commit_all("main one");
    fixture.git(&["checkout", "--quiet", "-b", "topic", "HEAD~1"]);
    fixture.write("t.txt", "topic\n");
    fixture.commit_all("topic one");

    let router = router();
    let repo_id = open(&router, &fixture);
    let page = compare(
        &router,
        &repo_id,
        "topic",
        "main",
        CompareModeDto::TwoDots,
        100,
        None,
    );
    assert_eq!(page.base, rev(&fixture, "topic"));
    // A two-dot range excludes the base commit itself (git `topic..main`).
    let summaries: Vec<&str> = page.commits.iter().map(|c| c.summary.as_str()).collect();
    assert_eq!(summaries, vec!["main one"]);
    // The two-dot *diff* is symmetric even though the commit list is not: main
    // adds m.txt and lacks the file topic introduced.
    let observed: Vec<(&str, _)> = page
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.kind))
        .collect();
    assert_eq!(
        observed,
        vec![
            ("m.txt", git_core::api::ChangeKindDto::Added),
            ("t.txt", git_core::api::ChangeKindDto::Deleted),
        ]
    );
}

#[test]
fn compare_pages_without_overlap() {
    let fixture = Fixture::new();
    fixture.git(&["checkout", "--quiet", "-b", "topic"]);
    for index in 0..5 {
        fixture.write(&format!("f{index}.txt"), "x\n");
        fixture.commit_all(&format!("topic {index}"));
    }
    fixture.git(&["checkout", "--quiet", "main"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    let first = compare(
        &router,
        &repo_id,
        "main",
        "topic",
        CompareModeDto::ThreeDots,
        2,
        None,
    );
    assert_eq!(first.commits.len(), 2);
    assert!(first.has_more, "five commits with limit two must page");
    let second = compare(
        &router,
        &repo_id,
        "main",
        "topic",
        CompareModeDto::ThreeDots,
        2,
        Some(first.next as u32),
    );
    assert_eq!(second.commits.len(), 2);
    assert!(second.has_more);
    let third = compare(
        &router,
        &repo_id,
        "main",
        "topic",
        CompareModeDto::ThreeDots,
        2,
        Some(second.next as u32),
    );
    assert_eq!(third.commits.len(), 1);
    assert!(!third.has_more);

    let ids: Vec<&str> = first
        .commits
        .iter()
        .chain(&second.commits)
        .chain(&third.commits)
        .map(|commit| commit.id.as_str())
        .collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(ids.len(), 5);
    assert_eq!(
        unique.len(),
        5,
        "pages must neither overlap nor drop commits"
    );
}

#[test]
fn compare_rejects_unrelated_histories_and_unknown_revisions() {
    let fixture = Fixture::new();
    fixture.git(&["checkout", "--quiet", "--orphan", "island"]);
    fixture.write("island.txt", "x\n");
    fixture.commit_all("island one");

    let router = router();
    let repo_id = open(&router, &fixture);

    let error = router
        .compare(
            &repo_id,
            "main",
            "island",
            CompareModeDto::ThreeDots,
            100,
            None,
        )
        .unwrap_err();
    assert_eq!(error.message_key, "compare.unrelated");
    assert!(!error.code.is_empty());

    // Two-dot has no merge-base requirement, so unrelated histories still
    // compare (what IDEA's "Show changes between" does).
    let page = compare(
        &router,
        &repo_id,
        "island",
        "main",
        CompareModeDto::TwoDots,
        100,
        None,
    );
    // island..main lists what main has and the island branch lacks.
    assert_eq!(
        page.commits
            .iter()
            .map(|c| c.summary.as_str())
            .collect::<Vec<_>>(),
        vec!["seed"]
    );
    // `checkout --orphan` keeps the previous tree staged, so the island commit
    // also contains a.txt and the only difference back to main is island.txt.
    assert_eq!(
        page.files
            .iter()
            .map(|file| (file.path.as_str(), file.kind))
            .collect::<Vec<_>>(),
        vec![("island.txt", git_core::api::ChangeKindDto::Deleted)]
    );

    let missing = router
        .compare(
            &repo_id,
            "main",
            "no-such-revision",
            CompareModeDto::TwoDots,
            100,
            None,
        )
        .unwrap_err();
    assert_eq!(missing.message_key, "compare.unknown_revision");
    assert_eq!(missing.context.as_deref(), Some("no-such-revision"));
}

#[test]
fn compare_dispatch_round_trip_matches_typed_call() {
    let fixture = Fixture::new();
    fixture.git(&["checkout", "--quiet", "-b", "topic"]);
    fixture.write("t.txt", "t\n");
    fixture.commit_all("topic one");
    fixture.git(&["checkout", "--quiet", "main"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    let value = router
        .dispatch(git_core::api::RepoCommand::Compare {
            repo_id: repo_id.clone(),
            left: "main".into(),
            right: "topic".into(),
            mode: CompareModeDto::default(),
            limit: 50,
            cursor: None,
        })
        .unwrap();
    assert_eq!(value["mode"], "threeDots");
    assert_eq!(value["commits"].as_array().unwrap().len(), 1);
    assert_eq!(value["files"][0]["kind"], "added");
    assert_eq!(value["hasMore"], false);

    let typed = compare(
        &router,
        &repo_id,
        "main",
        "topic",
        CompareModeDto::ThreeDots,
        50,
        None,
    );
    assert_eq!(value["base"], typed.base);
}

#[test]
fn compare_accepts_tags_and_remote_branches_as_revisions() {
    let fixture = Fixture::new();
    let seed = rev(&fixture, "main");
    fixture.git(&["tag", "v1.0", &seed]);
    fixture.write("m.txt", "main\n");
    fixture.commit_all("main one");

    // A fetched remote branch is what the compare entries pass in. The ref is
    // written with update-ref so the test does not depend on the transport
    // helpers Git for Windows spawns through its bundled shell.
    fixture.git(&[
        "remote",
        "add",
        "origin",
        "https://example.invalid/ai-git.git",
    ]);
    fixture.git(&["update-ref", "refs/remotes/origin/main", &fixture.head()]);

    let router = router();
    let repo_id = open(&router, &fixture);

    let page = compare(
        &router,
        &repo_id,
        "v1.0",
        "main",
        CompareModeDto::TwoDots,
        100,
        None,
    );
    assert_eq!(page.base, seed, "tags resolve to their commit");
    assert_eq!(
        page.commits
            .iter()
            .map(|c| c.summary.as_str())
            .collect::<Vec<_>>(),
        vec!["main one"]
    );

    let remote_page = compare(
        &router,
        &repo_id,
        "v1.0",
        "origin/main",
        CompareModeDto::ThreeDots,
        100,
        None,
    );
    assert_eq!(remote_page.right, fixture.head());
    assert_eq!(
        remote_page.base, seed,
        "merge base of a tag and its descendant"
    );
    assert_eq!(
        remote_page
            .commits
            .iter()
            .map(|c| c.summary.as_str())
            .collect::<Vec<_>>(),
        vec!["main one"]
    );
}
