//! Multi-commit application order (DESIGN.md 2.11.4 D54) end-to-end through the
//! real router, on an **ancestor chain** — the only selection shape where the order
//! is a correctness constraint rather than a preference.
//!
//! `revert_subset.rs` pins the subset lane's content, messages and path refusals and
//! deliberately uses two *independent* side branches for its multi-commit case,
//! because pinning a chain before the ordering pass existed would have pinned the
//! defect. This file is the other half: it asserts the chain now works, in both
//! directions (revert applies descendants first, cherry-pick applies ancestors
//! first), and that the two refusals arrive **before** anything is written.
//!
//! Assertions are against git's own answers (`rev-list --count`, `log --format=%B`,
//! `status --porcelain`, the file contents on disk), never against a
//! reimplementation of the ordering.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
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
        fixture.git(&["config", "user.name", "Order Ops"]);
        fixture.git(&["config", "user.email", "order@example.com"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write("seed.txt", "seed\n");
        fixture.git(&["add", "seed.txt"]);
        fixture.commit_staged("seed");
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

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.join(relative)).unwrap()
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn commit_staged(&self, message: &str) -> String {
        let output = Command::new("git")
            .args(["commit", "--quiet", "-m", message])
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "commit: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.head()
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.commit_staged(message)
    }

    /// `base → c1 → c2` on one path, the probe23/probe31 shape: every commit rewrites
    /// the same line, so each one's patch only applies against its own parent's tree.
    ///
    /// Returns `(base, c1, c2)` with the work tree and HEAD at `c2`.
    fn chain(&self) -> (String, String, String) {
        self.write("a.txt", "v0\n");
        let base = self.commit_all("base v0");
        self.write("a.txt", "v1\n");
        let first = self.commit_all("c1 v1");
        self.write("a.txt", "v2\n");
        let second = self.commit_all("c2 v2");
        (base, first, second)
    }

    /// The whole message body of every commit reachable from HEAD, newest first.
    fn messages(&self) -> String {
        self.git(&["log", "--format=%B"])
    }

    fn commit_count(&self) -> usize {
        self.git(&["rev-list", "--count", "HEAD"])
            .trim()
            .parse()
            .unwrap()
    }
}

fn factories() -> (
    ReadFactory,
    ReadFallbackFactory,
    WriteFactory,
    SyncFactory,
    DetectorFactory,
) {
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    (read, fallback, write, sync, detector)
}

fn router() -> Arc<RepoRouter> {
    let (read, fallback, write, sync, detector) = factories();
    Arc::new(RepoRouter::new(read, write, sync, detector).with_read_fallback(fallback))
}

/// A router whose read lane has no system-git fallback — the shape of a build (or a
/// test harness) that ships only the native reader.
fn router_without_fallback() -> Arc<RepoRouter> {
    let (read, _fallback, write, sync, detector) = factories();
    Arc::new(RepoRouter::new(read, write, sync, detector))
}

fn open(router: &Arc<RepoRouter>, fixture: &Fixture) -> String {
    router
        .open(fixture.path().to_str().unwrap())
        .unwrap()
        .repo_id
}

fn revert(
    router: &Arc<RepoRouter>,
    repo_id: &str,
    ids: &[String],
    paths: Option<&[&str]>,
) -> Result<git_core::api::Snapshot, git_core::api::ApiError> {
    let owned: Option<Vec<String>> =
        paths.map(|paths| paths.iter().map(|path| path.to_string()).collect());
    router.revert(
        repo_id,
        ids,
        false,
        owned.as_deref(),
        None,
        git_core::api::CommitOptionsDto::default(),
    )
}

/// The defect D54 describes, pinned as a passing contract: the log pane dispatches a
/// multi-selection in the order the list shows it (newest first on screen, and the
/// engine must not depend on that), and an ancestor chain reverted through the
/// whole-commit sequencer must produce two clean revert commits rather than a
/// conflict left mid-sequencer.
///
/// Measured on git 2.56.0.windows.2 (probe23 ③c): `revert c1 c2` →
/// `CONFLICT (content)` rc=1 with `UU` left behind, `revert c2 c1` → two clean
/// commits. The engine therefore re-ranks, and a caller that hands it the other order
/// gets the same clean result.
#[test]
fn whole_commit_revert_of_an_ancestor_chain_does_not_conflict() {
    let fixture = Fixture::new();
    let (_base, first, second) = fixture.chain();

    let router = router();
    let repo_id = open(&router, &fixture);
    // Oldest-first on purpose: this is the order the UI used to dispatch in, and the
    // one that made git itself conflict.
    revert(&router, &repo_id, &[first.clone(), second.clone()], None).unwrap();

    assert_eq!(
        fixture.commit_count(),
        6,
        "seed + base + c1 + c2 + two revert commits, with no sequencer left mid-way"
    );
    assert_eq!(fixture.read("a.txt"), "v0\n", "both reversals landed");
    let all = fixture.messages();
    assert!(
        all.contains(&format!("This reverts commit {second}.")),
        "the newer commit is reverted by its own revert commit"
    );
    assert!(
        all.contains(&format!("This reverts commit {first}.")),
        "and so is the older one"
    );
    assert!(
        fixture
            .git(&["status", "--porcelain"])
            .lines()
            .all(|line| !line.starts_with("U")),
        "no unmerged path survives the batch"
    );
}

/// The same chain through the file-by-file lane. This is the lane where the wrong
/// order was worst: it refuses with `patch.failed`, whose wording points at the work
/// tree while the real cause was our own application order (D54②).
#[test]
fn subset_revert_of_an_ancestor_chain_applies_descendants_first() {
    let fixture = Fixture::new();
    let (_base, first, second) = fixture.chain();

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(
        &router,
        &repo_id,
        &[first.clone(), second.clone()],
        Some(&["a.txt"]),
    )
    .unwrap();

    assert_eq!(fixture.read("a.txt"), "v0\n", "the line is back at v0");
    assert_eq!(
        fixture.commit_count(),
        6,
        "one revert commit per selected commit, in its own message"
    );
    let all = fixture.messages();
    assert!(all.contains(&format!("This reverts commit {second}.")));
    assert!(all.contains(&format!("This reverts commit {first}.")));
}

/// Cherry-pick reads the same walk in the **opposite** direction. Measured directly
/// (probe31): `cherry-pick c1 c2` → rc=0 and content `v2`; `cherry-pick c2 c1` → rc=1
/// `CONFLICT (content): Merge conflict in a.txt` with conflict markers left in the
/// work tree. One walk, two dispatch ends — so a selection delivered newest-first has
/// to be applied oldest-first.
#[test]
fn cherry_pick_of_an_ancestor_chain_applies_ancestors_first() {
    let fixture = Fixture::new();
    let (base, first, second) = fixture.chain();
    // A target branch that stops at `base`, so both chain commits are inbound.
    fixture.git(&["checkout", "--quiet", "-b", "target", base.as_str()]);
    assert_eq!(fixture.read("a.txt"), "v0\n", "target starts at v0");

    let router = router();
    let repo_id = open(&router, &fixture);
    router
        .cherry_pick(&repo_id, &[second.clone(), first.clone()], false, None)
        .unwrap();

    assert_eq!(
        fixture.read("a.txt"),
        "v2\n",
        "both picks applied, ending at v2"
    );
    assert_eq!(
        fixture.commit_count(),
        4,
        "seed + base on the target branch, plus the two picked commits"
    );
    // No `-x`, so git adds no `(cherry picked from commit …)` line; what pins the
    // *order* is that the two subjects appear oldest-first and the file ends at v2 —
    // newest-first would have stopped on the second pick with a content conflict.
    let all = fixture.git(&["log", "--format=%s"]);
    assert!(all.contains("c1 v1") && all.contains("c2 v2"), "{all}");
    assert!(
        all.find("c2 v2") < all.find("c1 v1"),
        "the newest picked commit is on top, so the older one was applied first:\n{all}"
    );
    assert!(
        fixture
            .git(&["status", "--porcelain"])
            .lines()
            .all(|line| !line.starts_with("U")),
        "no conflict markers or unmerged paths"
    );
    assert!(
        !fixture.path().join(".git/CHERRY_PICK_HEAD").exists(),
        "the sequencer finished rather than stopping on the second commit"
    );
}

/// A selection that repeats one commit is one application. Duplicates are not exotic
/// (a click-drag plus a Ctrl-click, or a script repeating an id), and applying the
/// same commit twice is a second, unrequested change.
#[test]
fn a_repeated_selection_is_applied_once() {
    let fixture = Fixture::new();
    let (_base, _first, second) = fixture.chain();

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(&router, &repo_id, &[second.clone(), second.clone()], None).unwrap();

    assert_eq!(
        fixture.commit_count(),
        5,
        "one revert commit for a commit selected twice"
    );
    assert_eq!(fixture.read("a.txt"), "v1\n", "one reversal, not two");
}

/// The second refusal, reachable through the public command: an id that resolves to
/// an object which is **not a commit**. Measured (probe33/probe34b) — a blob id fed to
/// `rev-list` exits 0 and contributes nothing while the real tip still ranks normally,
/// so the walk succeeds and the only honest answer is "this selection is not what it
/// claims to be". Refusing here is what keeps the refusal honest rather than a wrong
/// order: applying the blob as if it were the second commit of a chain would either
/// fail with a lane-specific error or, worse, silently order against nothing.
#[test]
fn a_selection_that_does_not_reach_is_refused_before_anything_is_written() {
    let fixture = Fixture::new();
    let (_base, _first, second) = fixture.chain();
    let blob = fixture
        .git(&["hash-object", "-w", "seed.txt"])
        .trim()
        .to_string();
    assert_eq!(
        blob.len(),
        git_core::domain::ids::OID_LEN * 2,
        "a bare object id, valid hex and not a commit"
    );
    let commits_before = fixture.commit_count();

    let router = router();
    let repo_id = open(&router, &fixture);
    let error = revert(&router, &repo_id, &[second.clone(), blob], None).unwrap_err();

    assert_eq!(error.code, git_core::ports::E_HISTORY_ORDER_STALE_SELECTION);
    assert_eq!(error.message_key, "history_order.stale_selection");
    assert_eq!(
        error.context.as_deref(),
        Some("1"),
        "the message can say how many selected commits are stale"
    );
    assert_eq!(
        fixture.commit_count(),
        commits_before,
        "nothing was applied — the refusal is not a partial batch"
    );
    assert_eq!(commits_before, 4, "seed + base + c1 + c2, untouched");
    assert_eq!(fixture.read("a.txt"), "v2\n", "the work tree is untouched");
    assert!(
        fixture.git(&["status", "--porcelain"]).trim().is_empty(),
        "and so is the index"
    );
}

/// A tip that no longer resolves at all is git's own hard failure (`fatal: bad
/// object`, rc=128, **zero** stdout — probe33), reported through the normal
/// classification rather than dressed up as our ordering refusal. The two refusals
/// differ in the user's next step, so they must not collapse into one code.
#[test]
fn an_unresolvable_tip_keeps_gits_own_diagnosis() {
    let fixture = Fixture::new();
    let (_base, _first, second) = fixture.chain();

    let router = router();
    let repo_id = open(&router, &fixture);
    let error = revert(&router, &repo_id, &[second.clone(), "0".repeat(40)], None).unwrap_err();

    assert_ne!(
        error.code,
        git_core::ports::E_HISTORY_ORDER_STALE_SELECTION,
        "a missing object is git's answer, not a stale-selection answer"
    );
    assert_eq!(fixture.commit_count(), 4, "nothing was applied");
    assert!(fixture.git(&["status", "--porcelain"]).trim().is_empty());
}

/// The read fallback is *per method*, and this port is the first read capability the
/// native reader cannot answer (gix exposes no `--topo-order` equivalent, DESIGN.md
/// D54③). But the gate that speaks first is the trust gate, and it asks the *same*
/// lane for its audit — so with no fallback configured the refusal a user actually
/// sees is 「this program could not check the repository」, not 「your selection is
/// wrong」 and not a bare capability note (DESIGN.md D105). Split into two tests on
/// purpose: they are the two halves of one gate, and pinning only the second would
/// hide that an untrusted repository never reaches the ordering read at all.
#[test]
fn without_a_fallback_an_untrusted_repository_is_refused_for_the_missing_check() {
    let fixture = Fixture::new();
    let (_base, first, second) = fixture.chain();

    let router = router_without_fallback();
    let repo_id = open(&router, &fixture);
    let error = revert(&router, &repo_id, &[first, second], None).unwrap_err();

    assert_eq!(error.code, git_core::ports::E_REPO_AUDIT_UNAVAILABLE);
    assert_eq!(error.message_key, "repo.audit_unavailable");
    assert_ne!(
        error.message_key, "repo.restricted",
        "an audit that could not read the repository must not accuse it of anything"
    );
    // 「信任此仓库」 is still the way through — not because the repository is dangerous,
    // but because the switch is an explicit override that works whatever the check did.
    assert!(
        matches!(
            error.recovery.as_ref().map(|r| &r.action),
            Some(git_core::api::RecoveryActionDto::TrustRepository)
        ),
        "the refusal must still offer the one control that unblocks it: {error:?}"
    );
    assert_eq!(fixture.commit_count(), 4, "and still nothing was applied");
}

/// The same build, after the user trusts the repository: the gate steps aside and the
/// missing capability answers under its own name. This is the half that keeps the
/// refusal honest in the other direction — the ordering read is a property of the
/// build, so it says 本程序未实现 rather than blaming the selection.
#[test]
fn once_trusted_the_same_build_names_the_missing_capability() {
    let fixture = Fixture::new();
    let (_base, first, second) = fixture.chain();

    let router = router_without_fallback();
    let repo_id = open(&router, &fixture);
    router.accept_trust(&repo_id).unwrap();

    let error = revert(&router, &repo_id, &[first, second], None).unwrap_err();

    assert_eq!(error.code, git_core::ports::E_NOT_IMPLEMENTED);
    assert_eq!(error.message_key, "error.not_implemented");
    assert_eq!(fixture.commit_count(), 4, "and still nothing was applied");
}

/// The common case must not pay for the pass: one selected commit has no order to get
/// wrong, so no walk happens and the lane behaves exactly as it did before the pass
/// existed.
#[test]
fn a_single_commit_selection_is_unaffected() {
    let fixture = Fixture::new();
    let (_base, _first, second) = fixture.chain();

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(&router, &repo_id, std::slice::from_ref(&second), None).unwrap();

    assert_eq!(fixture.commit_count(), 5);
    assert_eq!(fixture.read("a.txt"), "v1\n");
    assert!(fixture.git(&["status", "--porcelain"]).trim().is_empty());
}
