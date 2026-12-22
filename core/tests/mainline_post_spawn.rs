//! Why no post-spawn mainline-refusal classifier is needed (and why none exists).
//!
//! `domain/merge_pick.rs` carried a `classify_mainline_refusal` stderr matcher plus a
//! `MainlineRefusal` enum for "the one path this module cannot pre-empt: an operation
//! whose target's parent count was not known when it was planned". Both were deleted
//! 2026-12-13 (module header, "Why no post-spawn classifier and no dialog-row builder
//! live here anymore") because that path is not reachable through any engine lane:
//!
//! * `adapters/git2.rs` `revert_commit` / `cherry_pick` read the parent count from the
//!   object database (`parent_count`, libgit2, same repo handle) and run `Plan::decide`
//!   *before* spawning, returning `refusal.to_git_error()` — so git never sees a merge
//!   without `-m`, an index above the count, or index 0. `octopus_fixture.rs` pins all
//!   four refusal shapes end-to-end and that nothing is spawned.
//! * The parent count cannot change between the read and the spawn: a commit's parent
//!   list is part of the commit object's content, so the oid pins it forever. The
//!   classifier's "re-merged in the meantime" scenario would need a different object
//!   under the same oid.
//! * The only post-spawn sequencer lane, `continue_operation`, spawns
//!   `cherry-pick --continue` / `revert --continue` with no `-m` at all — the mainline
//!   of the parked operation is git's own stored state, not a re-asked question. The
//!   two `--continue` tests below pin that inheritance; if git ever started demanding
//!   `-m` again at `--continue`, those tests go red before any user does.
//!
//! What this file keeps from the deleted matcher is the *observation* that motivated it:
//! the three refusals are live git behavior for argv the engine never builds, pinned
//! here by exit code against a real merge, so deleting the matcher never quietly
//! amputates a fact about git. The exit codes (128 / 128 / 129) come from the
//! module-header table (`.tmp/cpmerge-probe/probe6.log`, git 2.56.0.windows.2) and are
//! re-measured here against this machine's git, not transcribed.
//!
//! Topology: seed `f.txt = S`; `topic` moves it to T; `main` moves it to M; the merge G
//! resolves the conflict to R (so both parent diffs are non-trivial and distinct, and
//! git records parents `[main, topic]`); `work` then moves the file to T — the side of
//! parent 2 — so applying G's parent-1 diff (M→R) onto work collides for real, which is
//! the parked state the `--continue` arms exist to finish.

use std::path::PathBuf;
use std::process::{Command, ExitStatus};

/// probe6.log B1/B4: mainline refusals that are repo-shaped usage errors exit 128.
const RC_MAINLINE_REFUSAL: i32 = 128;
/// probe6.log B6: `-m 0` is an option-usage error — git exits 129, not 128.
const RC_OPTION_USAGE: i32 = 129;
/// A conflicted pick/revert exits 1 and parks the sequencer (module header, point 3 —
/// this is the shape that is *not* a mainline refusal).
const RC_CONFLICT: i32 = 1;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

/// The merge under test.
struct Merge {
    /// Hex id of the merge commit G (parents: `main` tip, then `topic` tip).
    oct: String,
    /// G's commit subject — `--continue` must land it unchanged on the finished commit.
    subject: String,
}

impl Fixture {
    fn with_merge() -> (Self, Merge) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let fixture = Self { _dir: dir, root };
        fixture.git(&["init", "--quiet", "--initial-branch=main"]);
        fixture.git(&["config", "user.name", "Post-Spawn Fixture"]);
        fixture.git(&["config", "user.email", "post-spawn@example.com"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write("f.txt", "S\n");
        fixture.commit_all("seed");
        // `work` branches at the seed and only moves to T *after* G exists, so HEAD at
        // pick time is a real commit whose f.txt is parent 2's side.
        fixture.git(&["branch", "work"]);
        fixture.git(&["checkout", "--quiet", "-b", "topic"]);
        fixture.write("f.txt", "T\n");
        fixture.commit_all("topic changes f to T");
        fixture.git(&["checkout", "--quiet", "main"]);
        fixture.write("f.txt", "M\n");
        fixture.commit_all("main changes f to M");
        // The merge conflicts (M vs T); resolving to R gives G two distinct parent
        // diffs — the fixture weakness `octopus_fixture.rs` names for its own topology.
        assert!(
            !fixture.try_git(&["merge", "--no-ff", "-m", "merge topic into main", "topic"]),
            "the fixture merge must conflict, or the pick will not park"
        );
        fixture.write("f.txt", "R\n");
        fixture.git(&["add", "f.txt"]);
        fixture.git(&["commit", "--quiet", "--no-edit"]);
        let oct = fixture.head();
        let subject = fixture
            .git(&["show", "-s", "--format=%s", "HEAD"])
            .trim()
            .to_string();
        // The -m numbers below read parents by position, so pin the order rather than
        // trust it: `rev-list --parents` prints `G p1 p2`.
        let parents = fixture.git(&["rev-list", "--parents", "-n", "1", &oct]);
        let listed: Vec<&str> = parents.split_whitespace().collect();
        assert_eq!(
            listed.len(),
            3,
            "G must have exactly two parents: {parents}"
        );
        fixture.git(&["checkout", "--quiet", "work"]);
        fixture.write("f.txt", "T\n");
        fixture.commit_all("work at T content");
        (fixture, Merge { oct, subject })
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self
            .command(args)
            .output()
            .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    }

    /// rc-only git for checks whose answer *is* the exit status (same convention as
    /// `octopus_fixture.rs`).
    fn try_git(&self, args: &[&str]) -> bool {
        self.command(args)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    /// Run a spawning command and return `(exit code, stderr)`. Unlike `git`, failures
    /// are the answer, not an assertion.
    fn run(&self, args: &[&str]) -> (i32, String) {
        let output = self.command(args).output().expect("spawn git");
        (
            exit_code(&output.status),
            String::from_utf8_lossy(&output.stderr).to_string(),
        )
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(&self.root)
            // English message wording regardless of the machine's locale — the
            // assertions quote git's sentences, and 4.10 forbids reading stderr by
            // locale-dependent dialect in production, which is exactly why production
            // refuses before the spawn instead of parsing this text.
            .env("LC_ALL", "C")
            // Same editor suppression the engine's `continue_operation` arms use
            // (git2.rs, `("GIT_EDITOR", "true")`), so `--continue` cannot block.
            .env("GIT_EDITOR", "true");
        command
    }

    fn write(&self, relative: &str, content: &str) {
        std::fs::write(self.root.join(relative), content).unwrap();
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.join(relative)).unwrap()
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "-m", message]);
    }

    /// The sequencer state a parked pick/revert leaves behind — the same marker set as
    /// `octopus_fixture.rs::OPERATION_MARKERS`. `CHERRY_PICK_HEAD`/`REVERT_HEAD` are
    /// what the engine's `continue_operation` dispatches on (git2.rs, the `exists()`
    /// chain), so "parked" here means exactly "the 继续 button would appear".
    fn parked(&self) -> bool {
        let git_dir = self.root.join(".git");
        ["CHERRY_PICK_HEAD", "REVERT_HEAD", "sequencer"]
            .iter()
            .any(|marker| git_dir.join(marker).exists())
    }

    /// Resolve the conflicted `f.txt` and stage it — the user's step before the engine's
    /// generic 继续 button can run (`continue_operation` refuses while conflicts remain).
    fn resolve_conflict(&self, content: &str) {
        self.write("f.txt", content);
        self.git(&["add", "f.txt"]);
    }
}

/// Exit code of a finished git (small non-negative numbers on both platforms; `-1`
/// only if the OS reports none, i.e. a signal, which no assertion here can want).
fn exit_code(status: &ExitStatus) -> i32 {
    status.code().unwrap_or(-1)
}

/// ① The deleted matcher's corpus, kept alive as measured git behavior: a bare merge
/// pick still fails rc 128 with the exact sentence, *and* leaves nothing parked — so a
/// future unguarded spawn could never blame a classifier the engine no longer has.
#[test]
fn a_bare_merge_pick_is_git_s_rc_128_and_parks_nothing() {
    let (fixture, merge) = Fixture::with_merge();
    let (code, stderr) = fixture.run(&["cherry-pick", &merge.oct]);
    assert_eq!(code, RC_MAINLINE_REFUSAL, "stderr: {stderr}");
    assert!(
        stderr.contains("is a merge but no -m option was given"),
        "git's own wording is the module-header table's: {stderr}"
    );
    assert!(
        !fixture.parked(),
        "a usage refusal must not start a sequencer"
    );
}

/// ② The deleted `MainlineRefusal::ParentIndexOutOfRange` arm's live shape: `-m` above
/// the count is rc 128 here, but `Mainline::new` refuses it first (`Plan::decide`), and
/// the parent list is part of the commit object, so the count cannot drift between the
/// engine's read and its spawn.
#[test]
fn a_mainline_above_the_parent_count_is_git_s_rc_128_and_parks_nothing() {
    let (fixture, merge) = Fixture::with_merge();
    // The fixture merge has exactly two parents (asserted at construction), so 3 is one
    // past the end — the same off-by-one a stale two-row dialog would smuggle.
    let (code, stderr) = fixture.run(&["cherry-pick", "-m", "3", &merge.oct]);
    assert_eq!(code, RC_MAINLINE_REFUSAL, "stderr: {stderr}");
    assert!(
        stderr.contains("does not have parent 3"),
        "git's own wording is the module-header table's: {stderr}"
    );
    assert!(
        !fixture.parked(),
        "a usage refusal must not start a sequencer"
    );
}

/// ③ The deleted `MainlineRefusal::MainlineMustBePositive` arm's live shape: rc 129
/// (usage, not repo error) — unreachable from the engine because `Mainline::new` makes
/// index 0 unconstructable and `Plan::decide` answers `merge_pick.mainline_not_positive`
/// before any spawn.
#[test]
fn a_zero_mainline_is_git_s_rc_129_and_parks_nothing() {
    let (fixture, merge) = Fixture::with_merge();
    let (code, stderr) = fixture.run(&["cherry-pick", "-m", "0", &merge.oct]);
    assert_eq!(code, RC_OPTION_USAGE, "stderr: {stderr}");
    assert!(
        stderr.contains("expects a number greater than zero"),
        "git's own wording is the module-header table's: {stderr}"
    );
    assert!(
        !fixture.parked(),
        "a usage refusal must not start a sequencer"
    );
}

/// ④ The engine's cherry-pick `--continue` arm (git2.rs `continue_operation`, the
/// `CHERRY_PICK_HEAD` branch) spawns `cherry-pick --continue` with **no `-m`**. This
/// proves that is safe: a `-m 1` pick of a merge that parked on conflict finishes with
/// the mainline git stored for it — no new `-m` demanded, the resolution committed, the
/// sequencer cleared. If git ever re-asked here, this test goes red before any user does.
#[test]
fn a_parked_conflict_pick_continues_without_a_new_mainline() {
    let (fixture, merge) = Fixture::with_merge();
    let (code, stderr) = fixture.run(&["cherry-pick", "-m", "1", &merge.oct]);
    assert_eq!(
        code, RC_CONFLICT,
        "the fixture pick must park on conflict: {stderr}"
    );
    assert!(
        fixture.parked(),
        "the conflicted pick must leave sequencer state"
    );
    fixture.resolve_conflict("RESOLVED\n");
    let (code, stderr) = fixture.run(&["cherry-pick", "--continue"]);
    assert_eq!(
        code, 0,
        "continue must inherit the stored mainline, not demand a new -m: {stderr}"
    );
    assert!(
        !fixture.parked(),
        "a finished continue must clear the sequencer"
    );
    assert_eq!(fixture.read("f.txt"), "RESOLVED\n");
    assert_eq!(
        fixture.git(&["show", "-s", "--format=%s", "HEAD"]).trim(),
        merge.subject,
        "the finished commit is the pick, message and all"
    );
}

/// ⑤ The symmetric revert arm (`REVERT_HEAD` branch of `continue_operation`): the same
/// inheritance through `revert --continue`, so both engine markers pin the rule.
#[test]
fn a_parked_conflict_revert_continues_without_a_new_mainline() {
    let (fixture, merge) = Fixture::with_merge();
    let (code, stderr) = fixture.run(&["revert", "--no-edit", "-m", "1", &merge.oct]);
    assert_eq!(
        code, RC_CONFLICT,
        "the fixture revert must park on conflict: {stderr}"
    );
    assert!(
        fixture.parked(),
        "the conflicted revert must leave sequencer state"
    );
    fixture.resolve_conflict("RESOLVED\n");
    let (code, stderr) = fixture.run(&["revert", "--continue"]);
    assert_eq!(
        code, 0,
        "continue must inherit the stored mainline, not demand a new -m: {stderr}"
    );
    assert!(
        !fixture.parked(),
        "a finished continue must clear the sequencer"
    );
    assert_eq!(fixture.read("f.txt"), "RESOLVED\n");
}
