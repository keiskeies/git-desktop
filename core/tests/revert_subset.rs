//! Subset revert (DESIGN.md 2.11.4 `:535` 「可取消勾选文件」 / `:536` 「Revert
//! Selected Changes」) end-to-end through the real router: reverse-patch lane,
//! rename expansion, `:(literal)` pathspecs, merge commits read against the first
//! parent, and the refusals the checklist depends on.
//!
//! The lane's unit tests (`core/src/domain/revert.rs`, `core/src/adapters/git2.rs`)
//! pin argv and byte parsing against measured probe corpora (probe13–probe22);
//! what only a test like this one can pin is that the *composed* lane — listing →
//! expand → show → gate → staged-oracle → apply → commit — actually lands the
//! content, the message and the error contract on disk. Assertions are against
//! `git`'s own answers (`cat-file commit`, `--name-status`, `rev-list`), not
//! against a reimplementation of them.
//!
//! This file deliberately lives beside `m4_operations.rs` rather than inside it:
//! `m4_operations.rs` is a shared write point, and the revert lane (DD-1) needed
//! a test home of its own.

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
        fixture.git(&["config", "user.name", "Subset Revert"]);
        fixture.git(&["config", "user.email", "subset@example.com"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write("seed.txt", "seed\n");
        fixture.git(&["add", "seed.txt"]);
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

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.join(relative)).unwrap()
    }

    fn exists(&self, relative: &str) -> bool {
        self.root.join(relative).exists()
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.commit_staged(message);
        self.head()
    }

    /// Commit exactly what is already staged — never `add -A`, because several
    /// tests here keep an unrelated file staged on purpose (the oracle trap: a
    /// revert commit that swept it in is the defect under test).
    fn commit_staged(&self, message: &str) {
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

/// The full message of HEAD exactly as git stores it.
///
/// Deliberately *not* `log --format=%B`: `%B` prints the stored bytes plus one
/// separator newline. Measured in `.tmp/r41-msgprobe/probe.sh`, a message fed to
/// `git commit -F` ending in one, two or no newline always stores as
/// `Subject\n\nBody\n`, while `%B` always returns `Subject\n\nBody\n\n` — so an
/// oracle built on `%B` demands a trailing blank line that no commit object
/// contains. Reading the object skips that question: everything after the header
/// block is the message, byte for byte.
fn head_message(fixture: &Fixture) -> String {
    let raw = fixture.git(&["cat-file", "commit", "HEAD"]);
    let (_, body) = raw
        .split_once("\n\n")
        .expect("a commit object separates its headers from its message with a blank line");
    body.to_string()
}

/// `--name-status` rows of HEAD, one per line (renames carry the score).
fn head_name_status(fixture: &Fixture) -> Vec<String> {
    fixture
        .git(&["show", "--name-status", "--format=", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect()
}

/// Revert `ids` through the router with every commit option left at "follow the
/// settings" — the exact shape the log context menu sends (no commit panel).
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

/// The core promise of 2.11.4 `:535`: reverting one file of a multi-file commit
/// leaves the other file's change in place, and records the subset in the message.
#[test]
fn subset_revert_reverts_only_the_selected_file() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\ntwo\nthree\n");
    fixture.write("b.txt", "b\n");
    let target = fixture.commit_all("touch a and b");

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(
        &router,
        &repo_id,
        std::slice::from_ref(&target),
        Some(&["a.txt"]),
    )
    .unwrap();

    // The target ADDED a.txt, so reverting that subset removes the file again;
    // the unselected file keeps the target commit's addition.
    assert!(!fixture.exists("a.txt"), "the added file is removed again");
    assert_eq!(fixture.read("b.txt"), "b\n", "the unselected file survives");
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "3");

    // Message bytes: git's revert subject/body (probe19 M1) plus the part-of
    // trailer — a whole-commit revert cannot express a subset, so the note is
    // the honest record of what this commit did *not* do.
    assert_eq!(
        head_message(&fixture),
        format!(
            "Revert \"touch a and b\"\n\nThis reverts commit {target}.\n\nX-Git-Revert-Paths: a.txt\n"
        ),
        "the revert commit message is git's revert message plus the part-of trailer"
    );

    // The commit is attributed to the reverted file and nothing else.
    assert_eq!(head_name_status(&fixture), vec!["D\ta.txt"]);
}

/// A commit that modifies a tracked file, subset-reverted: the content goes back,
/// the file stays.
#[test]
fn subset_revert_of_an_edit_restores_the_previous_content() {
    let fixture = Fixture::new();
    fixture.write("keep.txt", "keep\n");
    fixture.write("edit.txt", "first\nsecond\n");
    fixture.commit_all("base");
    fixture.write("edit.txt", "first\nSECOND\nthird\n");
    let target = fixture.commit_all("edit second line");

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(&router, &repo_id, &[target], Some(&["edit.txt"])).unwrap();

    assert!(fixture.exists("edit.txt"));
    assert_eq!(fixture.read("edit.txt"), "first\nsecond\n");
    assert_eq!(fixture.read("keep.txt"), "keep\n");
}

/// Trap 1 (probe18 L2b / probe20 N1): selecting one side of a rename must drag the
/// other side into the patch, or the "revert" renames in one direction and deletes
/// the content instead of putting it back.
#[test]
fn subset_revert_of_one_rename_side_reverts_the_whole_rename() {
    let fixture = Fixture::new();
    fixture.write("old.txt", "content\n");
    fixture.write("other.txt", "other\n");
    fixture.commit_all("base");
    fixture.git(&["mv", "old.txt", "new.txt"]);
    fixture.write("other.txt", "other changed\n");
    let target = fixture.commit_all("rename old to new");

    let router = router();
    let repo_id = open(&router, &fixture);
    // The UI can only ever offer the *new* name (the work tree knows `new.txt`).
    revert(&router, &repo_id, &[target], Some(&["new.txt"])).unwrap();

    assert_eq!(fixture.read("old.txt"), "content\n", "the old name is back");
    assert!(
        !fixture.exists("new.txt"),
        "the new name is gone — a rename, not a copy"
    );
    assert_eq!(
        fixture.read("other.txt"),
        "other changed\n",
        "the unselected file keeps the target commit's edit"
    );
    // The revert commit itself is recorded as a rename (backwards), not D+A.
    let rows = head_name_status(&fixture);
    assert_eq!(rows.len(), 1, "one row: {rows:?}");
    assert!(
        rows[0].starts_with('R'),
        "the reverse is a rename row: {rows:?}"
    );
    assert!(rows[0].ends_with("new.txt\told.txt"), "backwards: {rows:?}");
}

/// D38: a `*`/`?`/`[` in a filename is a pathspec metacharacter. The checklist
/// offers `a[1].txt`; without `:(literal)` it is a glob that also matches `a1.txt`
/// (measured: the bare spelling matched the wrong file). Both names exist in the
/// target commit so a non-literal spelling shows up as the wrong file reverting.
#[test]
fn subset_revert_treats_metacharacters_in_names_as_literals() {
    let fixture = Fixture::new();
    fixture.write("a1.txt", "one\n");
    fixture.write("a[1].txt", "two\n");
    let target = fixture.commit_all("metacharacter names");

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(&router, &repo_id, &[target], Some(&["a[1].txt"])).unwrap();

    assert_eq!(
        fixture.read("a1.txt"),
        "one\n",
        "the glob twin is not touched"
    );
    assert!(!fixture.exists("a[1].txt"), "the literal file is reverted");
}

/// probe22 E4: `git show` on a merge emits nothing, so the lane pins
/// `--first-parent` unconditionally — measured byte-identical to
/// `--diff-merges=first-parent` for patches and listings alike, and inert for
/// ordinary commits. End-to-end this means a merge's side-branch content is a
/// revertible subset.
#[test]
fn subset_revert_of_a_merge_uses_the_first_parent_diff() {
    let fixture = Fixture::new();
    fixture.write("main.txt", "main\n");
    fixture.commit_all("main line");
    fixture.git(&["checkout", "--quiet", "-b", "side"]);
    fixture.write("s.txt", "side\n");
    fixture.commit_all("side adds s.txt");
    fixture.git(&["checkout", "--quiet", "main"]);
    fixture.write("main.txt", "main more\n");
    fixture.commit_all("main moves on");
    fixture.git(&["merge", "--quiet", "--no-ff", "-m", "merge side", "side"]);
    let merge = fixture.head();

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(&router, &repo_id, &[merge], Some(&["s.txt"])).unwrap();

    assert!(!fixture.exists("s.txt"), "the merged file is reverted away");
    assert_eq!(
        fixture.read("main.txt"),
        "main more\n",
        "first-parent content stands"
    );
}

/// The refusal the checklist relies on before it can even offer a path: a path the
/// commit never touched is `E_PATHSPEC_NO_MATCH`, never a stack-trace-shaped
/// `fatal: pathspec ... did not match any files` (probe13 N1 measured rc=128).
#[test]
fn subset_revert_refuses_paths_the_commit_never_touched() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "a\n");
    let target = fixture.commit_all("adds a");

    let router = router();
    let repo_id = open(&router, &fixture);
    let error = revert(
        &router,
        &repo_id,
        std::slice::from_ref(&target),
        Some(&["nope.txt"]),
    )
    .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_PATHSPEC_NO_MATCH);
    assert_eq!(error.message_key, "revert.no_file_changes");
    // The refusal is atomic: HEAD is still the commit the user selected, so nothing
    // was staged or committed on top of it. (The previous pin here expected the seed
    // commit's `A seed.txt`, but `commit_all("adds a")` already moved HEAD past the
    // seed — the row it was really reading was the target's own, which is the same
    // fact stated honestly.)
    assert_eq!(
        fixture.head(),
        target,
        "the refusal left HEAD at the target"
    );
    assert_eq!(head_name_status(&fixture), vec!["A\ta.txt"]);
}

/// A path that *exists* in the repository but arrived after the commit is the same
/// answer, not a 128: probe13 N1 counts the deleted-after case with it.
#[test]
fn subset_revert_refuses_paths_that_postdate_the_commit() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "a\n");
    let target = fixture.commit_all("adds a");
    fixture.write("future.txt", "later\n");
    fixture.commit_all("adds future");

    let router = router();
    let repo_id = open(&router, &fixture);
    let error = revert(&router, &repo_id, &[target], Some(&["future.txt"])).unwrap_err();
    assert_eq!(error.code, git_core::ports::E_PATHSPEC_NO_MATCH);
    assert_eq!(
        fixture.read("future.txt"),
        "later\n",
        "nothing was reverted"
    );
}

/// `no_commit` + a file subset is refused with its own copy key: a subset revert
/// *is* the "left staged" state (the reverse patch goes into the index), and a
/// silent commit would contradict the checkbox the user just ticked.
#[test]
fn subset_revert_refuses_the_no_commit_spelling() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "a\n");
    let target = fixture.commit_all("adds a");

    let router = router();
    let repo_id = open(&router, &fixture);
    let paths = ["a.txt"].map(str::to_string);
    let error = router
        .revert(
            &repo_id,
            &[target],
            true,
            Some(&paths[..]),
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_INVALID_ARGS);
    assert_eq!(error.message_key, "revert.no_commit_with_paths");
}

/// The sibling refusal: a mainline choice cannot ride on a file subset, because
/// `domain::revert` diffs against the *first* parent unconditionally. Accepting the
/// pair would let the dialog answer "parent 2" and then apply parent 1, so the
/// combination is refused rather than silently downgraded.
#[test]
fn subset_revert_refuses_a_mainline_choice() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "a\n");
    let target = fixture.commit_all("adds a");

    let router = router();
    let repo_id = open(&router, &fixture);
    let paths = ["a.txt"].map(str::to_string);
    let error = router
        .revert(
            &repo_id,
            &[target],
            false,
            Some(&paths[..]),
            Some(1),
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_REFUSED);
    assert_eq!(error.message_key, "revert.mainline_with_paths");
    assert_eq!(
        fixture.read("a.txt"),
        "a\n",
        "the refusal happens before anything is applied"
    );
}

/// `Some([])` is not "a subset with no files" — the checklist's *empty selection*
/// means "all files" (the picker was never narrowed), and the wire keeps that
/// meaning: the whole-commit lane runs, with git's own revert of every path and
/// git's own message (no part-of trailer — the whole-commit lane is `git revert`).
#[test]
fn empty_path_selection_is_the_whole_commit_revert() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "a\n");
    fixture.write("b.txt", "b\n");
    let target = fixture.commit_all("adds a and b");

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(&router, &repo_id, std::slice::from_ref(&target), Some(&[])).unwrap();

    assert!(!fixture.exists("a.txt"));
    assert!(!fixture.exists("b.txt"));
    assert_eq!(
        head_message(&fixture),
        format!("Revert \"adds a and b\"\n\nThis reverts commit {target}.\n")
    );
}

/// The oracle trap `staged_state` exists for (probe21 D1–D5): an unrelated file the
/// user had already staged must not ride into the revert commit. `git diff --cached
/// --quiet` rc cannot tell that state apart from "our reversal staged something";
/// the blob-id pair can, and the commit lane is path-scoped to the reverted files.
#[test]
fn subset_revert_leaves_pre_staged_files_out_of_its_commit() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "a\n");
    fixture.write("z.txt", "z\n");
    fixture.commit_all("base");
    fixture.write("a.txt", "a changed\n");
    fixture.write("z.txt", "z changed\n");
    fixture.git(&["add", "a.txt", "z.txt"]);
    fixture.commit_staged("changes a and z");
    let target = fixture.head();
    // After the target commit, stage a fresh unrelated edit — the pre-existing
    // staged state the oracle must not mistake for its own work.
    fixture.write("z.txt", "z staged by the user\n");
    fixture.git(&["add", "z.txt"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(&router, &repo_id, &[target], Some(&["a.txt"])).unwrap();

    assert_eq!(
        head_name_status(&fixture),
        vec!["M\ta.txt"],
        "only the reverted path is in the revert commit"
    );
    assert_eq!(
        fixture.read("z.txt"),
        "z staged by the user\n",
        "the user's staged edit is still there"
    );
    let z_still_staged = fixture
        .git(&["diff", "--cached", "--name-only"])
        .lines()
        .any(|line| line == "z.txt");
    assert!(z_still_staged, "the user's staged z.txt is still staged");
}

/// Two ids in one dispatch become two revert commits — a single shared message
/// could only quote one `This reverts commit <hex>`, and a wrong-but-plausible
/// second line is worse than two honest commits. The ids here are deliberately
/// *independent* (one per side branch, disjoint hunks): a chain of ancestry-related
/// ids has its own order constraint (newest-first is the only one a reverse patch
/// can apply — probe23), and that contract is pinned in `history_order_ops.rs`, not
/// here. Keeping the two files apart is what let the ordering pass be written without
/// first rewriting a test that would otherwise have pinned the defect.
#[test]
fn subset_revert_of_several_commits_makes_one_revert_commit_each() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "l1\nl2\nl3\n");
    fixture.commit_all("base");
    fixture.git(&["checkout", "--quiet", "-b", "side"]);
    fixture.write("a.txt", "L1\nl2\nl3\n");
    fixture.commit_all("side edits line 1");
    let side = fixture.head();
    fixture.git(&["checkout", "--quiet", "main"]);
    fixture.write("a.txt", "l1\nl2\nL3\n");
    fixture.commit_all("main edits line 3");
    let main = fixture.head();
    fixture.git(&["merge", "--quiet", "--no-ff", "-m", "merge side", "side"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    revert(
        &router,
        &repo_id,
        &[side.clone(), main.clone()],
        Some(&["a.txt"]),
    )
    .unwrap();

    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "7");
    let all = fixture.git(&["log", "--format=%B"]);
    assert!(
        all.contains(&format!("This reverts commit {main}.")),
        "one revert names the main-line commit"
    );
    assert!(
        all.contains(&format!("This reverts commit {side}.")),
        "the other names the side commit"
    );
    assert_eq!(
        fixture.read("a.txt"),
        "l1\nl2\nl3\n",
        "both reversals landed"
    );
}

/// A deletion the user made in the work tree is theirs to keep: reverting a commit's
/// file must not put the file back.
///
/// This is the shape the lane's pre-flight used to *write* instead of answer. With the
/// gate spelled `apply --reverse --index --binary --check`, the pre-flight restored the
/// file from the index — rc=0, `git status` clean — and the real apply then succeeded, so
/// a click meaning "undo this commit on this file" silently cancelled the user's
/// deletion and nothing in the lane was left to object (`refuse_resurrection` runs only
/// on the branch the gate refuses to enter). Measured in
/// `.tmp/r42-guard/matrix.txt` S2/S3 (old spelling: rc=0 + MUTATED; current spelling:
/// rc=1 + clean) and isolated in `.tmp/r42-guard/isolate.sh` case B.
///
/// The refusal is the point of this test, but the *state* assertions are the load-bearing
/// half: a revert that fails while restoring the file is still the bug.
#[test]
fn subset_revert_refuses_to_restore_a_file_the_user_deleted() {
    let fixture = Fixture::new();
    fixture.write("f.txt", "a\nb2\nb3\n");
    fixture.commit_all("base");
    fixture.write("f.txt", "B\nb2\nb3\n");
    fixture.commit_all("target edits line 1");
    let target = fixture.head();
    std::fs::remove_file(fixture.path().join("f.txt")).unwrap();
    let before = fixture.git(&["status", "--porcelain"]);
    let before_index = fixture.git(&["ls-files", "-s"]);
    assert_eq!(
        before.trim_end(),
        " D f.txt",
        // `trim_end`, never `trim`: porcelain's first column is the index/HEAD state and
        // a leading space is the answer "nothing is staged", which is this shape's point.
        "the repository is built in the state the bug needed"
    );

    let router = router();
    let repo_id = open(&router, &fixture);
    let error = revert(&router, &repo_id, &[target], Some(&["f.txt"])).unwrap_err();

    assert_eq!(error.code, git_core::ports::E_REVERT_FAILED);
    assert_eq!(error.message_key, "revert.failed");
    assert!(
        !fixture.exists("f.txt"),
        "a refused revert must leave the user's deletion standing"
    );
    assert_eq!(
        fixture.git(&["status", "--porcelain"]),
        before,
        "and the pre-flight is a read: the work tree and index are byte-identical"
    );
    assert_eq!(fixture.git(&["ls-files", "-s"]), before_index);
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "3");
}

/// The same deleted file on the branch that *can* land it.
///
/// When a later commit edited other lines, the reversal is mergeable: the merge branch
/// resolves it rc=0 and would write the file back, which is exactly why
/// `refuse_resurrection` exists. Under the old gate spelling this shape never reached
/// that guard — the pre-flight itself restored the file while returning rc=1
/// (`.tmp/r42-guard/gate2.txt` S12: MUTATED *and* refusing). The context names the path
/// rather than git's wording because the engine, not git, is the component that decided.
#[test]
fn a_mergeable_reversal_still_refuses_to_restore_a_deleted_file() {
    let fixture = Fixture::new();
    fixture.write("f.txt", "a\nb2\nb3\n");
    fixture.commit_all("base");
    fixture.write("f.txt", "B\nb2\nb3\n");
    fixture.commit_all("target edits line 1");
    let target = fixture.head();
    fixture.write("f.txt", "B\nb2\nC3\n");
    fixture.commit_all("later commit edits line 3 only");
    std::fs::remove_file(fixture.path().join("f.txt")).unwrap();
    let before = fixture.git(&["status", "--porcelain"]);

    let router = router();
    let repo_id = open(&router, &fixture);
    let error = revert(&router, &repo_id, &[target], Some(&["f.txt"])).unwrap_err();

    assert_eq!(error.code, git_core::ports::E_REVERT_FAILED);
    assert_eq!(error.message_key, "revert.failed");
    assert!(
        error
            .context
            .as_deref()
            .is_some_and(|context| context.contains("f.txt")),
        "the refusal has to name the file it refused to recreate: {error:?}"
    );
    assert!(!fixture.exists("f.txt"), "the deletion still stands");
    assert_eq!(fixture.git(&["status", "--porcelain"]), before);
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "4");
}

/// Reverting a delete must not overwrite an untracked file that grew into the vacancy.
///
/// The user's own bytes have no second copy anywhere, so this is the one refusal where
/// "it applied cleanly" would be unrecoverable. Measured through the lane's own argv in
/// `.tmp/r42-guard/gate5.sh`: the plain gate refuses with `already exists in working
/// directory`, the scratch 3-way check *disagrees* (rc=0 — it cannot see the work tree),
/// the real merge apply refuses with `cannot read the current contents of 'u.txt'`, and
/// the merge branch then reports the gate's diagnosis with the file untouched. Asserting
/// the user's bytes rather than the exact sentence is deliberate: which of the two
/// refusals answers depends on git's merge machinery, and either answer is correct as
/// long as nothing was written.
#[test]
fn subset_revert_refuses_to_overwrite_an_untracked_file() {
    let fixture = Fixture::new();
    fixture.write("keep.txt", "base\n");
    fixture.commit_all("base");
    fixture.write("u.txt", "from-commit\n");
    fixture.commit_all("adds u.txt");
    fixture.git(&["rm", "-q", "u.txt"]);
    let deleted = fixture.commit_all("delete u.txt");
    fixture.write("u.txt", "MY OWN UNCOMMITTED DATA\n");
    assert_eq!(fixture.git(&["status", "--porcelain"]).trim(), "?? u.txt");

    let router = router();
    let repo_id = open(&router, &fixture);
    let error = revert(&router, &repo_id, &[deleted], Some(&["u.txt"])).unwrap_err();

    assert_eq!(error.code, git_core::ports::E_REVERT_FAILED);
    assert_eq!(error.message_key, "revert.failed");
    assert_eq!(
        fixture.read("u.txt"),
        "MY OWN UNCOMMITTED DATA\n",
        "the user's untracked bytes are the whole point"
    );
    assert_eq!(
        fixture.git(&["status", "--porcelain"]).trim(),
        "?? u.txt",
        "and the file is still untracked — nothing was staged behind it"
    );
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "4");
}
