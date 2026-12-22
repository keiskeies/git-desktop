//! Octopus merges (DESIGN.md 4.10 test matrix `:983` 「merge/octopus」) end-to-end
//! through the real router: the parent count and order the read lane publishes, the
//! mainline each revert/cherry-pick lands on, and the refusals the mainline dialog
//! branches on.
//!
//! What was already pinned before this file, and why it was not enough:
//! `m4_operations.rs` `merge_conflict_resolution_continue_and_abort` merges *two*
//! branches, and `core/src/domain/merge_pick.rs` `a_chosen_mainline_produces_the_measured_argv`
//! asserts `-m 3` from a hand-run probe corpus (probe6 T1) without ever opening a
//! repository. A two-parent merge cannot distinguish "reads the parent count" from
//! "hardcodes 2", and an argv assertion cannot distinguish "applies parent 2's side"
//! from "applies parent 1's side and says 2". Only a fixture with three distinct
//! sides, asserted against `git`'s own answers, pins both.
//!
//! The lane under test is spelled out at `core/src/adapters/git2.rs`
//! `revert_commit` / `cherry_pick`: the parent count is read from the object
//! database through libgit2 *before* any spawn, `Plan::decide` refuses or accepts,
//! and an accepted plan spawns the system `git` (`git revert --no-edit -m <n> <hex>`,
//! `git cherry-pick -m <n> <hex>`). Assertions here are therefore about **content** —
//! which files exist with which bytes, which tree HEAD lands on, which parent git
//! names in the revert message — never about a substring of argv.
//!
//! Topology measured in `.tmp/octopus-fixture-probe` on git 2.56.0.windows.2 with an
//! isolated config (rule 4), and re-measured by the negative-control test below:
//! main advances *before* the merge so all three parent diffs are distinct. An
//! earlier probe merged from the merge-base itself and git printed
//! 「Fast-forwarding to:」/「Trying simple merge with」; the octopus still formed,
//! but two of its three parent diffs were then empty, which is exactly the fixture
//! weakness this topology removes.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, ReadFallbackFactory, SyncFactory, WriteFactory};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// An octopus merge has three parents in this fixture — the smallest case git itself
/// names. `git-merge.adoc`, `--no-ff`/commit docs: 「Specifying more than one commit
/// will create a merge with more than two parents (affectionately called an Octopus
/// merge)」; the glossary entry for *octopus* reads 「To merge more than two
/// branches」. Both measured on this machine's docs under
/// `C:/Program Files/Git/ucrt64/share/doc/git-doc`. Two parents is an ordinary
/// merge and two-side assertions cannot tell a parent-counting engine from a
/// hardcoding one, so every constant and count in this file is *this* number, and
/// `the_fixture_is_an_octopus_merge_by_git_own_record` proves it is.
const OCTOPUS_PARENTS: usize = 3;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

/// The three sides of the octopus, in git's recorded parent order, plus the merge
/// itself. `merge_base` is the commit all three sides descend from — the check that
/// the topology really is three-way rather than one branch with two labels on it.
struct Octopus {
    oct: String,
    parents: Vec<String>,
    merge_base: String,
}

impl Fixture {
    /// An empty repository on `main` with one seed commit, exactly as
    /// `revert_subset.rs` builds one.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let fixture = Self { _dir: dir, root };
        fixture.git(&["init", "--quiet", "--initial-branch=main"]);
        fixture.git(&["config", "user.name", "Octopus Fixture"]);
        fixture.git(&["config", "user.email", "octopus@example.com"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write("seed.txt", "seed\n");
        fixture.git(&["add", "seed.txt"]);
        fixture.git(&["commit", "--quiet", "-m", "seed"]);
        fixture
    }

    /// The measured octopus topology. Each side owns exactly one file with content
    /// no other side can produce, so "which mainline did this apply" is answerable
    /// by reading files off the disk.
    ///
    /// 1. `a-side` branches from the seed and adds `a.txt`.
    /// 2. `b-side` branches from the seed and adds `b.txt`.
    /// 3. `main` moves on alone and adds `main.txt` — the commit that makes the
    ///    first-parent diff non-trivial and all three parent diffs distinct.
    /// 4. `git merge --no-ff -m "octopus a and b" a-side b-side` → three parents
    ///    `[main tip, a-side tip, b-side tip]`.
    fn octopus() -> (Self, Octopus) {
        let fixture = Self::new();
        // Captured before any branch moves: the seed is the one commit all three
        // sides descend from. (`main~1` would *not* answer this after the merge —
        // `main` points at the octopus then, so `main~1` is the first parent, not
        // the root.)
        let merge_base = fixture.head();
        fixture.git(&["checkout", "--quiet", "-b", "a-side"]);
        fixture.write("a.txt", "only a\n");
        fixture.commit_all("a side adds a.txt");
        let a_side = fixture.head();
        fixture.git(&["checkout", "--quiet", "main"]);
        fixture.git(&["checkout", "--quiet", "-b", "b-side"]);
        fixture.write("b.txt", "only b\n");
        fixture.commit_all("b side adds b.txt");
        let b_side = fixture.head();
        fixture.git(&["checkout", "--quiet", "main"]);
        fixture.write("main.txt", "main work\n");
        fixture.commit_all("main work adds main.txt");
        let main_tip = fixture.head();
        // `--quiet` only because the probe showed the informational
        // 「Trying simple merge with」 lines; rc 0 and three parents are asserted,
        // not inferred from them.
        fixture.git(&[
            "merge",
            "--quiet",
            "--no-ff",
            "-m",
            "octopus a and b",
            "a-side",
            "b-side",
        ]);
        let oct = fixture.head();
        (
            fixture,
            Octopus {
                oct,
                parents: vec![main_tip, a_side, b_side],
                merge_base,
            },
        )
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

    /// rc-only git, for the checks whose answer *is* the exit status
    /// (`diff --quiet`, `merge-base --is-ancestor`, `cat-file -e`).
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

/// The full message of HEAD exactly as git stores it — see the long note on the same
/// helper in `revert_subset.rs`: `%B` appends a separator newline no commit object
/// contains, so a revert-message assertion built on it demands bytes that are not there.
fn head_message(fixture: &Fixture) -> String {
    let raw = fixture.git(&["cat-file", "commit", "HEAD"]);
    let (_, body) = raw
        .split_once("\n\n")
        .expect("a commit object separates its headers from its message with a blank line");
    body.to_string()
}

/// `--name-status` rows of HEAD, one per line.
fn head_name_status(fixture: &Fixture) -> Vec<String> {
    fixture
        .git(&["show", "--name-status", "--format=", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect()
}

/// Revert the whole octopus through the router, mainline `n`, no paths, no commit
/// panel — the exact shape the mainline dialog dispatches once the user picks a side
/// (`revert_subset.rs` `revert()` is the same call with `Some(&["path"])`).
fn revert_octopus(
    router: &Arc<RepoRouter>,
    repo_id: &str,
    oct: &str,
    mainline: usize,
) -> Result<git_core::api::Snapshot, git_core::api::ApiError> {
    router.revert(
        repo_id,
        &[oct.to_string()],
        false,
        None,
        Some(mainline),
        git_core::api::CommitOptionsDto::default(),
    )
}

/// The three git state paths an accepted revert/cherry-pick would leave behind. A
/// refusal must leave none: `merge_pick.rs` refuses *before* the spawn, and the UI's
/// continue/abort affordances exist only for a sequencer that was never started
/// (their codes are deliberately separate — see `Refusal::refusal_codes`).
const OPERATION_MARKERS: [&str; 3] = [
    ".git/REVERT_HEAD",
    ".git/CHERRY_PICK_HEAD",
    ".git/sequencer",
];

/// Everything a refused operation could have changed, captured as one opaque blob:
/// work tree vs index vs HEAD (`status --porcelain`), the index itself
/// (`ls-files -s`), HEAD's id, the commit count and the three marker paths. The
/// refusal tests compare a whole snapshot rather than picking a few signals —
/// a refusal that changed *anything* is the defect, whatever it changed.
fn state_snapshot(fixture: &Fixture) -> String {
    let markers: Vec<String> = OPERATION_MARKERS
        .iter()
        .map(|marker| format!("{marker}={}", fixture.exists(marker)))
        .collect();
    format!(
        "status\n{}\n--index\n{}\n--head\n{}\n--count\n{}\n--markers\n{}",
        fixture.git(&["status", "--porcelain"]),
        fixture.git(&["ls-files", "-s"]),
        fixture.head(),
        fixture.git(&["rev-list", "--count", "HEAD"]),
        markers.join("\n"),
    )
}

/// Coverage area 5 (and the precondition of every other test here): the fixture is
/// an octopus by *git's own record*, not by the name we gave it.
///
/// DESIGN.md 11 round-80 「a guard that cannot fail is not a guard」: the parent-order
/// test below compares the app's answer to git's answer, and if the fixture silently
/// degraded to a two-parent merge the two answers would still agree. So this test
/// asserts the count against the constant the file hardcodes. The two-parent control
/// at the end is the other half: the same counting code, run over a merge this fixture
/// also builds, must report *two* — a counter that always returns 3 fails here too.
#[test]
fn the_fixture_is_an_octopus_merge_by_git_own_record() {
    let (fixture, oct) = Fixture::octopus();
    // `rev-list --parents` prints the commit followed by its parents: one more oid
    // than there are parents, in the same recorded order.
    let parents_line = fixture.git(&["rev-list", "--parents", "-1", &oct.oct]);
    let tokens: Vec<&str> = parents_line.split_whitespace().collect();
    assert_eq!(
        tokens.len(),
        OCTOPUS_PARENTS + 1,
        "commit + {OCTOPUS_PARENTS} parents: {tokens:?}"
    );
    assert_eq!(tokens[0], oct.oct);
    let recorded: Vec<String> = tokens[1..].iter().map(|oid| oid.to_string()).collect();
    assert_eq!(recorded, oct.parents, "git's recorded parent order");

    // The object itself: three `parent` header lines, byte for byte.
    let raw = fixture.git(&["cat-file", "commit", &oct.oct]);
    let parent_lines = raw
        .lines()
        .filter(|line| line.starts_with("parent "))
        .count();
    assert_eq!(parent_lines, OCTOPUS_PARENTS, "commit object header: {raw}");

    // Three distinct sides, not one side counted three times, and one shared root.
    let mut unique: Vec<&str> = oct.parents.iter().map(String::as_str).collect();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), OCTOPUS_PARENTS, "three distinct parents");
    assert_eq!(
        fixture
            .git(&["merge-base", &oct.parents[0], &oct.parents[1]])
            .trim(),
        oct.merge_base,
        "parent 2 branches from the seed"
    );
    assert_eq!(
        fixture
            .git(&["merge-base", &oct.parents[0], &oct.parents[2]])
            .trim(),
        oct.merge_base,
        "parent 3 branches from the seed"
    );
    // The octopus is *not* a fast-forward of any side: every parent is a genuine
    // ancestor reached by a merge, and the octopus is not an ancestor of its parents.
    assert!(!fixture.try_git(&["merge-base", "--is-ancestor", &oct.oct, &oct.parents[0]]));

    // Two-parent control: same topology minus the third side. The same counting code
    // must report *two*, because two is the number a hardcoded-2 engine would answer
    // everywhere, and it must not inflate the ordinary merge into an octopus.
    let plain = Fixture::new();
    plain.git(&["checkout", "--quiet", "-b", "side"]);
    plain.write("s.txt", "side\n");
    plain.commit_all("side work");
    let side = plain.head();
    plain.git(&["checkout", "--quiet", "main"]);
    plain.write("m.txt", "main\n");
    plain.commit_all("main work");
    plain.git(&[
        "merge",
        "--quiet",
        "--no-ff",
        "-m",
        "two parent merge",
        "side",
    ]);
    let two_line = plain.git(&["rev-list", "--parents", "-1", "HEAD"]);
    let two_tokens: Vec<&str> = two_line.split_whitespace().collect();
    assert_eq!(two_tokens.len(), 3, "commit + 2 parents: {two_tokens:?}");
    assert_eq!(
        two_tokens[2], side,
        "the side branch is parent 2 of an ordinary merge"
    );
    let raw2 = plain.git(&["cat-file", "commit", "HEAD"]);
    assert_eq!(
        raw2.lines()
            .filter(|line| line.starts_with("parent "))
            .count(),
        2,
        "the two-parent object has two parent lines"
    );
}

/// Coverage area 1: the parent count and order the UI decides on arrives through the
/// app's own read lane.
///
/// The UI branches on `CommitDto.parents` (the log row) and `CommitDetailDto.parents`
/// (the detail pane) — see `ui/src/i18n/engineMessages.ts` merge_pick copy and the
/// dialog-side mainline pins in `ui/src/__tests__/revert-scope.test.ts`. Both come
/// from `gix`'s `parent_ids()` (`core/src/adapters/gix.rs` `meta_from_commit`), which
/// yields the order the object stores. Asserted against `rev-list --parents` on the
/// same repository: git's answer, not a reimplementation.
#[test]
fn the_read_lane_publishes_three_parents_in_recorded_order() {
    let (fixture, oct) = Fixture::octopus();
    let router = router();
    let repo_id = open(&router, &fixture);

    let page = router
        .log(
            &repo_id,
            &[],
            &[],
            20,
            &git_core::api::LogFilterDto::default(),
        )
        .unwrap();
    let row = page
        .commits
        .iter()
        .find(|commit| commit.id == oct.oct)
        .expect("the octopus is in the log page");
    assert_eq!(row.parents.len(), OCTOPUS_PARENTS, "log row parent count");
    assert_eq!(row.parents, oct.parents, "log row parent order");

    let detail = router.log_detail(&repo_id, &oct.oct).unwrap();
    assert_eq!(detail.parents.len(), OCTOPUS_PARENTS, "detail parent count");
    assert_eq!(detail.parents, oct.parents, "detail parent order");
    assert_eq!(detail.id, oct.oct);
    // The seed at the other end of the same page is a root commit — the count is a
    // fact about the commit, not a constant the read lane returns.
    let seed = page
        .commits
        .iter()
        .find(|commit| commit.summary == "seed")
        .expect("the seed commit is in the page");
    assert!(seed.parents.is_empty(), "a root commit has no parents");
}

/// Coverage area 2 (mainline 2): reverting the octopus against parent 2 (the a-side)
/// rolls the repository back to parent 2's own view — everything the octopus gained
/// from the other two sides (b-side's `b.txt`, main's `main.txt`) is reversed away,
/// and `a.txt`, which parent 2 already had, stays.
///
/// The three facts pin different failures: the file contents say which side the
/// result matches, the tree equality says the result *is* parent 2's tree (no stray
/// hunks), and the message says the engine passed `-m 2` rather than letting git
/// default or quietly using parent 1 — measured bytes in
/// `.tmp/octopus-fixture-probe`:
/// `Revert "octopus a and b"\n\nThis reverts commit <oct>, reversing\nchanges made to <parent 2>.\n`.
#[test]
fn revert_of_the_octopus_against_parent_two_rolls_back_to_the_second_parent() {
    let (fixture, oct) = Fixture::octopus();
    let router = router();
    let repo_id = open(&router, &fixture);

    revert_octopus(&router, &repo_id, &oct.oct, 2).unwrap();

    assert_eq!(
        fixture.read("a.txt"),
        "only a\n",
        "parent 2 had a.txt; it stays"
    );
    assert!(!fixture.exists("b.txt"), "b-side's file is reversed away");
    assert!(
        !fixture.exists("main.txt"),
        "main's work arrived after parent 2, so the rollback removes it too"
    );
    assert_eq!(
        head_name_status(&fixture),
        vec!["D\tb.txt", "D\tmain.txt"],
        "exactly parent 2's two absences"
    );
    // The strongest statement available: the whole tree, not just the touched paths.
    assert!(
        fixture.try_git(&["diff", "--quiet", "HEAD", &oct.parents[1]]),
        "HEAD's tree is parent 2's tree, byte for byte"
    );
    assert_eq!(
        head_message(&fixture),
        format!(
            "Revert \"octopus a and b\"\n\nThis reverts commit {}, reversing\nchanges made to {}.\n",
            oct.oct, oct.parents[1]
        ),
        "git's revert message names the mainline it reversed against"
    );
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "6");
}

/// Coverage area 2 (mainline 3): the mirror image, so a hypothetical "always uses the
/// last parent" or "always uses the second" defect cannot pass both tests. Parent 3
/// is the b-side: `b.txt` stays, `a.txt` and `main.txt` are reversed away, and the
/// tree is parent 3's.
#[test]
fn revert_of_the_octopus_against_parent_three_rolls_back_to_the_third_parent() {
    let (fixture, oct) = Fixture::octopus();
    let router = router();
    let repo_id = open(&router, &fixture);

    revert_octopus(&router, &repo_id, &oct.oct, 3).unwrap();

    assert!(!fixture.exists("a.txt"), "a-side's file is reversed away");
    assert_eq!(
        fixture.read("b.txt"),
        "only b\n",
        "parent 3 had b.txt; it stays"
    );
    assert!(!fixture.exists("main.txt"));
    assert_eq!(
        head_name_status(&fixture),
        vec!["D\ta.txt", "D\tmain.txt"],
        "exactly parent 3's two absences"
    );
    assert!(
        fixture.try_git(&["diff", "--quiet", "HEAD", &oct.parents[2]]),
        "HEAD's tree is parent 3's tree, byte for byte"
    );
    assert_eq!(
        head_message(&fixture),
        format!(
            "Revert \"octopus a and b\"\n\nThis reverts commit {}, reversing\nchanges made to {}.\n",
            oct.oct, oct.parents[2]
        ),
        "git's revert message names parent 3"
    );
}

/// Coverage area 2 (forward lane): cherry-picking the octopus with `-m 2` onto a
/// foreign commit applies the diff *from parent 2 to the octopus* — everything the
/// octopus has that parent 2 (the a-side) lacked: `main.txt` appears (main work
/// parent 2 never had) and `b.txt` appears (the other side's arrival), while
/// `a.txt` does **not**, because parent 2 already had it and the diff is computed
/// against parent 2, not against the target's merge base. Measured end states in
/// `.tmp/octopus-fixture-probe`: `-m 2` → {seed, d, b, main}, `-m 3` → {seed, d, a, main}.
///
/// The pick target branches from the seed and owns `d.txt`, so the octopus is not an
/// ancestor of HEAD and this is a real pick, not a no-op.
#[test]
fn cherry_pick_of_the_octopus_against_parent_two_applies_the_second_side() {
    let (fixture, oct) = Fixture::octopus();
    fixture.git(&["checkout", "--quiet", "-b", "pick-target", &oct.merge_base]);
    fixture.write("d.txt", "target\n");
    fixture.commit_all("target work");

    let router = router();
    let repo_id = open(&router, &fixture);
    router
        .cherry_pick(&repo_id, std::slice::from_ref(&oct.oct), false, Some(2))
        .unwrap();

    assert_eq!(
        fixture.read("main.txt"),
        "main work\n",
        "main work arrived after parent 2"
    );
    assert_eq!(
        fixture.read("b.txt"),
        "only b\n",
        "the other side arrived after parent 2"
    );
    assert!(
        !fixture.exists("a.txt"),
        "parent 2 already had a.txt, so it is not part of the diff from parent 2"
    );
    assert_eq!(
        fixture.read("d.txt"),
        "target\n",
        "the target's own work stands"
    );
    // seed + target work + the pick: the octopus itself stays unreachable — a pick
    // copies a diff, it does not graft the source commit into the history.
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "3");
    // The picked commit is a normal single-parent commit: the mainline chose a diff,
    // it did not transplant the octopus topology.
    let picked = fixture.git(&["rev-list", "--parents", "-1", "HEAD"]);
    assert_eq!(picked.split_whitespace().count(), 2, "one parent: {picked}");
    // Measured subject: git reuses the merge's own subject for the picked commit —
    // which is exactly why the dialog has to ask *before* dispatching
    // (merge_pick.needs_choice copy contract).
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]).trim(),
        "octopus a and b"
    );
}

/// The mirror pick with `-m 3`: `main.txt` and `a.txt` appear (both arrived after
/// parent 3, the b-side), `b.txt` does not (parent 3 already had it). Together the
/// two pick tests prove the number the user chose is the side the diff is computed
/// from, in both directions of the octopus.
#[test]
fn cherry_pick_of_the_octopus_against_parent_three_applies_the_third_side() {
    let (fixture, oct) = Fixture::octopus();
    fixture.git(&["checkout", "--quiet", "-b", "pick-target", &oct.merge_base]);
    fixture.write("d.txt", "target\n");
    fixture.commit_all("target work");

    let router = router();
    let repo_id = open(&router, &fixture);
    router
        .cherry_pick(&repo_id, std::slice::from_ref(&oct.oct), false, Some(3))
        .unwrap();

    assert_eq!(fixture.read("main.txt"), "main work\n");
    assert_eq!(fixture.read("a.txt"), "only a\n");
    assert!(!fixture.exists("b.txt"), "parent 3 already had b.txt");
    assert_eq!(fixture.read("d.txt"), "target\n");
}

/// Coverage area 3, out of range: `mainline` is a user's dialog choice, so `4` on a
/// three-parent merge is reachable by a stale dialog, not only by a scripted caller.
/// The typed refusal is the pair `E_MERGE_PICK_REFUSED` /
/// `merge_pick.mainline_out_of_range` with `"4/3"` in `context`
/// (`Refusal::refusal_codes` — requested/parents, the shape the failure dialog
/// renders), and nothing was spawned: HEAD, index and work tree are the same bytes
/// as before the click.
#[test]
fn revert_refuses_a_mainline_beyond_the_octopus_parent_count() {
    let (fixture, oct) = Fixture::octopus();
    let before = state_snapshot(&fixture);
    let router = router();
    let repo_id = open(&router, &fixture);

    let error = revert_octopus(&router, &repo_id, &oct.oct, OCTOPUS_PARENTS + 1).unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_REFUSED);
    assert_eq!(error.message_key, "merge_pick.mainline_out_of_range");
    assert_eq!(
        error.context.as_deref(),
        Some(format!("{}/{}", OCTOPUS_PARENTS + 1, OCTOPUS_PARENTS)).as_deref(),
        "the refusal carries requested/parents so the dialog can say it back"
    );
    assert_eq!(
        state_snapshot(&fixture),
        before,
        "a refusal before the spawn changes no bytes anywhere"
    );

    // Same decision on the forward lane — `cherry_pick` runs the same
    // `Plan::decide(parent_count, mainline)` gate (`git2.rs`).
    let error = router
        .cherry_pick(
            &repo_id,
            std::slice::from_ref(&oct.oct),
            false,
            Some(OCTOPUS_PARENTS + 1),
        )
        .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_REFUSED);
    assert_eq!(error.message_key, "merge_pick.mainline_out_of_range");
    assert_eq!(state_snapshot(&fixture), before);
}

/// Coverage area 3, zero: `Mainline::new` checks `index == 0` *first*
/// (`merge_pick.rs`, order of checks), so 0 never reaches the range comparison and
/// answers `merge_pick.mainline_not_positive` with an empty context — there is no
/// requested index worth quoting. 0 is exactly what an uninitialised counter or a
/// cleared numeric input sends.
#[test]
fn revert_refuses_a_zero_mainline_as_not_positive() {
    let (fixture, oct) = Fixture::octopus();
    let before = state_snapshot(&fixture);
    let router = router();
    let repo_id = open(&router, &fixture);

    let error = revert_octopus(&router, &repo_id, &oct.oct, 0).unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_REFUSED);
    assert_eq!(error.message_key, "merge_pick.mainline_not_positive");
    assert_eq!(error.context, None, "there is no valid index to name");
    assert_eq!(state_snapshot(&fixture), before);

    let error = router
        .cherry_pick(&repo_id, std::slice::from_ref(&oct.oct), false, Some(0))
        .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_REFUSED);
    assert_eq!(error.message_key, "merge_pick.mainline_not_positive");
    assert_eq!(state_snapshot(&fixture), before);
}

/// Coverage area 3, not a merge: a mainline on a single-parent commit is a caller
/// defect, and the refusal distinguishes it from the recoverable
/// 「which parent?」 answer: `merge_pick.not_a_merge` with the *real* parent count
/// (`"1"`) in context. The commit is the a-side tip — one of the octopus's own
/// parents — so the count comes from the same object DB read the merge path uses.
#[test]
fn revert_refuses_a_mainline_on_a_single_parent_commit() {
    let (fixture, oct) = Fixture::octopus();
    let plain = oct.parents[1].clone();
    let before = state_snapshot(&fixture);
    let router = router();
    let repo_id = open(&router, &fixture);

    let error = revert_octopus(&router, &repo_id, &plain, 1).unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_REFUSED);
    assert_eq!(error.message_key, "merge_pick.not_a_merge");
    assert_eq!(error.context.as_deref(), Some("1"));
    assert_eq!(state_snapshot(&fixture), before);

    let error = router
        .cherry_pick(&repo_id, std::slice::from_ref(&plain), false, Some(2))
        .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_REFUSED);
    assert_eq!(error.message_key, "merge_pick.not_a_merge");
    assert_eq!(state_snapshot(&fixture), before);

    // Control: the same commit *without* a mainline is the Plain plan and the revert
    // succeeds — the refusal is about the (non-merge, mainline) pair, not the commit.
    router
        .revert(
            &repo_id,
            &[plain],
            false,
            None,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap();
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "6");
}

/// Coverage area 4 — the user-harm case. A merge with **no** mainline chosen must be
/// refused with the recoverable `E_MERGE_PICK_NEEDS_MAINLINE` /
/// `merge_pick.needs_choice` (context = the parent count, so the dialog can offer one
/// row per parent), never silently answered with parent 1. The silent answer is the
/// harm: it reverts the *first* parent's side, i.e. it throws away main-line work the
/// user was trying to keep, and it commits that decision for them.
///
/// The state assertions carry the proof: if the engine had guessed parent 1, the
/// octopus would have been reverted away (`main.txt` and `a.txt` gone, HEAD moved,
/// count +1) and every line below would fail.
#[test]
fn a_merge_without_a_mainline_is_refused_rather_than_answered_with_parent_one() {
    let (fixture, oct) = Fixture::octopus();
    let before = state_snapshot(&fixture);
    let router = router();
    let repo_id = open(&router, &fixture);

    let error = router
        .revert(
            &repo_id,
            std::slice::from_ref(&oct.oct),
            false,
            None,
            None,
            git_core::api::CommitOptionsDto::default(),
        )
        .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_NEEDS_MAINLINE);
    assert_eq!(error.message_key, "merge_pick.needs_choice");
    assert_eq!(
        error.context.as_deref(),
        Some(OCTOPUS_PARENTS.to_string()).as_deref(),
        "the count is what lets the UI ask 「which of {}?」 with one row per parent",
        OCTOPUS_PARENTS
    );
    assert_eq!(
        state_snapshot(&fixture),
        before,
        "nothing was reverted, staged or committed on a guessed mainline"
    );
    // Belt and braces against a partial state a byte-comparison of `status` alone
    // could miss: the working files are still the octopus's own.
    assert_eq!(fixture.read("a.txt"), "only a\n");
    assert_eq!(fixture.read("b.txt"), "only b\n");
    assert_eq!(fixture.read("main.txt"), "main work\n");
    assert_eq!(fixture.head(), oct.oct);

    // The forward lane gives the same answer for the same reason.
    let error = router
        .cherry_pick(&repo_id, std::slice::from_ref(&oct.oct), false, None)
        .unwrap_err();
    assert_eq!(error.code, git_core::ports::E_MERGE_PICK_NEEDS_MAINLINE);
    assert_eq!(error.message_key, "merge_pick.needs_choice");
    assert_eq!(state_snapshot(&fixture), before);
}

/// Coverage area 3, closing: the refusal is *typed*, and the type is the UI's branch
/// condition. `needs_choice` is the recoverable code — the dialog offers the parent
/// list and the user clicks again. `mainline_out_of_range` /
/// `mainline_not_positive` / `not_a_merge` share `E_MERGE_PICK_REFUSED`, which the UI
/// must not render as "pick a parent" (there is nothing to pick) and which is
/// deliberately distinct from `E_REVERT_FAILED`/`E_CHERRY_PICK_FAILED`, because those
/// codes carry continue/abort affordances for a sequencer that was never spawned
/// (`Refusal::refusal_codes` says so at length; `ui/src/i18n/engineMessages.ts` holds
/// the four copy keys this test pins). Asserted over the octopus with all four shapes
/// at once: three distinct (code, message_key) pairs from two codes, so a refusal that
/// collapsed them into one key would fail.
#[test]
fn the_four_merge_pick_refusals_keep_their_distinct_ui_codes_and_keys() {
    let (fixture, oct) = Fixture::octopus();
    let router = router();
    let repo_id = open(&router, &fixture);
    let plain = oct.parents[2].clone();

    let needs = router
        .cherry_pick(&repo_id, std::slice::from_ref(&oct.oct), false, None)
        .unwrap_err();
    let zero = revert_octopus(&router, &repo_id, &oct.oct, 0).unwrap_err();
    let range = revert_octopus(&router, &repo_id, &oct.oct, OCTOPUS_PARENTS + 1).unwrap_err();
    let not_merge = router
        .cherry_pick(&repo_id, &[plain], false, Some(1))
        .unwrap_err();

    assert_eq!(needs.code, git_core::ports::E_MERGE_PICK_NEEDS_MAINLINE);
    for error in [&zero, &range, &not_merge] {
        assert_eq!(
            error.code,
            git_core::ports::E_MERGE_PICK_REFUSED,
            "{error:?}"
        );
    }
    let keys: Vec<&str> = [
        needs.message_key.as_str(),
        zero.message_key.as_str(),
        range.message_key.as_str(),
        not_merge.message_key.as_str(),
    ]
    .to_vec();
    assert_eq!(
        keys,
        vec![
            "merge_pick.needs_choice",
            "merge_pick.mainline_not_positive",
            "merge_pick.mainline_out_of_range",
            "merge_pick.not_a_merge",
        ],
        "the four shapes the copy keys exist for"
    );
    // The recoverable refusal is the only one whose code differs, and its context is
    // a bare count (rows for the dialog), where the out-of-range one is a pair
    // (what was asked vs what exists).
    assert_ne!(needs.code, zero.code);
    assert_eq!(needs.context.as_deref(), Some("3"));
    assert_eq!(range.context.as_deref(), Some("4/3"));
    assert_eq!(not_merge.context.as_deref(), Some("1"));
    // And nothing anywhere on disk moved, for any of the four: the octopus is still
    // on top, the tree is clean, and no sequencer marker exists — the tree stayed
    // clean through four refusals, checked against the fixture's own pre-state.
    assert!(fixture.git(&["status", "--porcelain"]).is_empty());
    assert!(!fixture.exists(".git/REVERT_HEAD"));
    assert!(!fixture.exists(".git/CHERRY_PICK_HEAD"));
    assert!(!fixture.exists(".git/sequencer"));
    assert_eq!(fixture.head(), oct.oct);
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "5");
}
