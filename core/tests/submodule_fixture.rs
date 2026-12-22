//! Submodules (DESIGN.md 4.10 test matrix `:983` 「…submodule…」) end-to-end
//! through the real router: the gitlink as one snapshot row with no line counts,
//! the recorded OID surviving the read lane, dirt classified apart from a
//! pointer move, and the three degenerate manifests (absent, dropped, ghost)
//! answering rows instead of errors.
//!
//! What was already pinned before this file, and why it was not enough: the
//! domain parser unit corpus in `core/src/domain/submodule.rs` feeds
//! hand-built strings captured from earlier probes, and no integration test
//! under `core/tests/` ever opened a superproject — the matrix's `submodule`
//! class had zero fixture coverage. A parser corpus cannot distinguish
//! "the adapter spawns the pinned command" from "the adapter happens to
//! answer well today", because every pin below lives in the *spawn arguments*
//! (`--ignore-submodules=all` on both numstat stages, `--ignore-submodules=none`
//! on the dirty pass) while the corpus only exercises the text each spawn
//! returned.
//!
//! The lane under test is spelled out where each pin lives, and this file
//! asserts through the engine's public surface (`RepoRouter::snapshot`,
//! `RepoRouter::submodules`, `RepoRouter::staged_diff`, `RepoRouter::diff`,
//! `GitRead::index_blob`) — never by re-implementing git logic. Raw `git` is
//! run beside the router only as *evidence* that a measured shape exists
//! (the unpinned numstat, the rc-128 status abort, the `'+'`/`'-'`/`' '` prefix
//! letter), so every engine-side assertion is pinned against git's own answer.
//!
//! Lane routing the fixtures rely on, each cited:
//! * `submodule_listing` has no gix override (the `GitRead` default answers
//!   `E_NOT_IMPLEMENTED` at `core/src/ports/mod.rs:2469-2471`), so
//!   `RepoRouter::submodules` always lands on the CLI lane
//!   (`core/src/adapters/cli.rs:2606` `submodule_listing`).
//! * `change_counts` pins `--ignore-submodules=all` on **both** stages
//!   (`core/src/adapters/cli.rs:1786`/`:1789`, the doc at `:1762-1765` records
//!   why: a plain `git diff --numstat` prints `1 1 sub` for a gitlink, and a
//!   line count over a commit pointer is a lie); `attach_counts` then leaves a
//!   row with no numstat pair at `None`
//!   (`core/src/app/session.rs:732`).
//! * The gix lane's `index_blob` answers `Ok(None)` for a gitlink by hand
//!   (`core/src/adapters/gix.rs:606-609`, "A gitlink has no byte content of
//!   its own") and the CLI lane folds `git show :sub`'s rc 128 to the same
//!   `None` (`core/src/adapters/cli.rs:2243`); `staged_diff` documents both
//!   blobs missing as an `Absent` notice, not an error
//!   (`core/src/app/session.rs:2030` doc).
//! * Nested submodule dirtiness is *never* an unstaged parent row
//!   (`NoSubmoduleProbe`, `core/src/adapters/gix.rs:1066-1082`); the dirty
//!   badge comes instead from the third status-shaped spawn carrying
//!   `--ignore-submodules=none` (`core/src/adapters/cli.rs:2650-2656`) through
//!   `parse_dirty_submodule_paths` (`core/src/domain/submodule.rs:1368`), whose
//!   whole name is the `C`-flag exclusion (`:1347-1356`): commit drift is
//!   `head_differs_from_index`/`deviation`, never `dirty`.
//!
//! Fixture shape copied from `octopus_fixture.rs` (router factory, `open`,
//! tempdir discipline) and `revert_subset.rs` (one `tempfile::tempdir()` per
//! test, per-test config, `core.autocrlf false` set immediately after init so
//! no CRLF rewrite can pollute a blob assertion). `git submodule add` runs
//! with the engine's own [`LOCAL_TRANSPORT_OPTION`]
//! (`core/src/domain/submodule.rs:1158` — CVE-2022-39253 makes file-transport
//! children opt-in) plus `-c submodule.recurse=false`; the app never injects
//! the opt-in itself (the trust list, `classify_submodule_error`'s doc at
//! `core/src/domain/submodule.rs:2012-2014`), so it is spelled out here as the
//! fixture's own choice, exactly like a user cloning with an explicit opt-in.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::advanced::{
    CommitDeviationDto, DeviationClassDto, SubmoduleActionDto, SubmoduleRowDto, SubmoduleStateDto,
    SubmoduleUrlSyncDto,
};
use git_core::api::{ChangeKindDto, DiffBaselineDto, StageDto};
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, ReadFallbackFactory, SyncFactory, WriteFactory};
use git_core::domain::ids::RepoPath;
use git_core::domain::submodule::LOCAL_TRANSPORT_OPTION;
use git_core::ports::GitRead;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// The gitlink's index mode: git prints `160000` where a file prints `100644`.
/// The value mirrors the engine's private `GITLINK_MODE` (octal `0o160000`,
/// `core/src/domain/submodule.rs:1254`, matched by `parse_gitlink_listing` at
/// `:1297`); `ls-files -s` prints it in octal text, which is the string
/// asserted below.
const GITLINK_MODE_TEXT: &str = "160000";

/// The path both repositories agree on: the gitlink checkout inside the parent.
const SUB: &str = "sub";

/// The URL both halves of the pairing carry. `git submodule add` stores the
/// path form the OS hands it — measured on this machine as an 8.3-shortened
/// absolute path (`C:/Users/ADMINI~1/...`), which the fixture must not assert
/// against. So the fixture immediately rewrites both halves to this reserved
/// no-lookup hostname (RFC 2606 `.invalid`, so the value can never resolve to
/// a real remote), turning the URL comparisons in `compare_registration_url`
/// (`core/src/domain/submodule.rs:1982-1997`) into deterministic equality on a
/// string the test owns. No credentials in it, so masking is identity
/// (`mask_remote_url`, `core/src/domain/urlmask.rs:170-176`).
const SUBMODULE_URL: &str = "https://submodule.invalid/child.git";

/// The config key `attach_registrations` pairs with the manifest section
/// (`SUBMODULE_CONFIG_PATTERN`'s shape, `core/src/adapters/cli.rs:2679-2685`).
const SUBMODULE_URL_KEY: &str = "submodule.sub.url";

/// The join key of the same pairing: `attach_registrations` matches by
/// **path** (`by_path`, `core/src/domain/submodule.rs:2188-2212`), and real
/// git never writes this key — measured on git 2.56, neither `submodule add`
/// (with or without `--name`), `init`, `update`, nor a recursive clone puts a
/// `submodule.<name>.path` into `.git/config`; only `url` and `active`. The
/// fixture writes it so the registration lane has an entry to join.
const SUBMODULE_PATH_KEY: &str = "submodule.sub.path";

/// `ahead == behind == 0`: the DTO an in-sync checkout answers
/// (`CommitDeviationDto`, `core/src/api/advanced.rs:1168-1171`).
const IN_SYNC: CommitDeviationDto = CommitDeviationDto {
    ahead: 0,
    behind: 0,
};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A parent with one committed submodule checkout plus the child it records.
/// Built the way a user builds one: `git submodule add <absolute child path>`
/// (which also writes the `submodule.<name>.url` registration into the
/// parent's `.git/config` — the pair `attach_registrations` compares,
/// `core/src/domain/submodule.rs:2176`).
struct Pair {
    _dir: tempfile::TempDir,
    parent: PathBuf,
    child: PathBuf,
}

impl Pair {
    /// Child on `main` with one seed commit; parent on `main` with its own seed
    /// commit, then `submodule add` + commit. Everything config-isolated per
    /// test and `core.autocrlf false` right after `init`, as `octopus_fixture`
    /// does.
    fn with_submodule() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let child = root.join("child");
        let parent = root.join("parent");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::create_dir_all(&parent).unwrap();
        let fixture = Self {
            _dir: dir,
            parent,
            child,
        };
        init_repo(&fixture.child);
        std::fs::write(fixture.child.join("c.txt"), "one\n").unwrap();
        git_in(&fixture.child, &["add", "c.txt"]);
        git_in(&fixture.child, &["commit", "--quiet", "-m", "child seed"]);
        init_repo(&fixture.parent);
        std::fs::write(fixture.parent.join("seed.txt"), "seed\n").unwrap();
        git_in(&fixture.parent, &["add", "seed.txt"]);
        git_in(&fixture.parent, &["commit", "--quiet", "-m", "parent seed"]);
        // The engine's own opt-in pair for local-path children (see module
        // doc), spelled through `LOCAL_TRANSPORT_OPTION` rather than retyped,
        // so a constant change here and there cannot drift apart silently.
        // `core.autocrlf=false` rides along for the same reason every other
        // repository here gets it after `init`: `submodule add` *clones*, and
        // a clone reads the global config before any local pin can exist. On
        // a machine whose system config carries `core.autocrlf=true` — Git
        // for Windows' own default — the clone checks the child's LF blobs
        // out as CRLF; `configure_repo` below then declares the checkout LF
        // while the bytes on disk stay CRLF, so every status pass from here
        // marks the gitlink dirty before a test touches anything (measured:
        // a fresh checkout's `c.txt` is `6F 6E 65 0D 0A`, and the parent's
        // porcelain record reads `1 AM S.M. 160000 … sub`). Pinning the clone
        // is the only ordering that works — a local `core.autocrlf` written
        // after the clone cannot unrewrite the files the clone already wrote.
        let child_path = fixture.child.display().to_string().replace('\\', "/");
        let mut add: Vec<&str> = vec!["-c", "submodule.recurse=false", "-c", "core.autocrlf=false"];
        add.extend(LOCAL_TRANSPORT_OPTION);
        add.extend(["submodule", "add", child_path.as_str(), SUB]);
        git_in(&fixture.parent, &add);
        // The clone `submodule add` just performed carries no local config, so the
        // checkout needs the same pinning `init_repo` gives the other two repos
        // before any test can commit inside it.
        configure_repo(&fixture.checkout());
        // Pin both halves of the URL pairing to the fixture's own sentinel
        // (see [`SUBMODULE_URL`]'s doc for why git's stored form is
        // unassertable): the manifest copy is a tracked file, so it is staged
        // again; the registration copy lives in `.git/config`, invisible to
        // every status lane.
        git_in(
            &fixture.parent,
            &[
                "config",
                "-f",
                ".gitmodules",
                SUBMODULE_URL_KEY,
                SUBMODULE_URL,
            ],
        );
        git_in(
            &fixture.parent,
            &["config", SUBMODULE_URL_KEY, SUBMODULE_URL],
        );
        // Real git registers only `url` (plus `active`) in `.git/config` — no
        // `submodule.<name>.path` (measured, see [`SUBMODULE_PATH_KEY`]) — and
        // an entry without a path is skipped by `fold_submodule_config`, so a
        // real `submodule add` answers `registered_url: None` on the read lane.
        // The registration tests below assert the join working, so the fixture
        // writes the key a hand-configured (or older-git) user would have.
        // `.git/config` is not cloned, so test 8's fresh clone still sees no
        // registration at all.
        git_in(&fixture.parent, &["config", SUBMODULE_PATH_KEY, SUB]);
        git_in(&fixture.parent, &["add", ".gitmodules"]);
        git_in(&fixture.parent, &["commit", "--quiet", "-m", "add sub"]);
        fixture
    }

    fn parent_git(&self, args: &[&str]) -> String {
        git_in(&self.parent, args)
    }

    /// The submodule *checkout* (`parent/sub`), deliberately not the origin
    /// repository at `root/child`: `submodule add` clones, so the two hold
    /// separate object databases and moving the origin's HEAD moves nothing the
    /// parent can see. Everything the parent could observe as drift happens
    /// here.
    fn checkout(&self) -> PathBuf {
        self.parent.join(SUB)
    }

    fn checkout_git(&self, args: &[&str]) -> String {
        git_in(&self.checkout(), args)
    }

    /// What `submodule status` reads and `git add sub` records: the checkout's
    /// HEAD (detached at the recorded commit right after `submodule add`).
    fn checkout_head(&self) -> String {
        self.checkout_git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    /// rc-carrying parent git for the checks whose answer *is* the exit status
    /// (the rc-128 `submodule status` abort, the rc-1 config-regexp silence).
    fn parent_try(&self, args: &[&str]) -> (bool, String, String) {
        try_git_in(&self.parent, args)
    }

    /// One more checkout commit + parent `git add sub`: the staged pointer
    /// bump every "gitlink, not a file" assertion needs.
    fn stage_pointer_bump(&self) {
        std::fs::write(self.checkout().join("c.txt"), "two\n").unwrap();
        self.checkout_git(&["add", "c.txt"]);
        self.checkout_git(&["commit", "--quiet", "-m", "checkout work two"]);
        self.parent_git(&["add", SUB]);
    }

    fn open(&self, router: &Arc<RepoRouter>) -> String {
        open_repo(router, &self.parent)
    }
}

/// A plain repository with no submodule of any kind — the answer `submodules()`
/// owes it is an empty list, not an error (the absent-manifest arm,
/// `core/src/adapters/cli.rs:2612-2619`: a missing `.gitmodules` file feeds
/// `Vec::new()`, it never reaches the parser).
struct Standalone {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Standalone {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        init_repo(&root);
        std::fs::write(root.join("seed.txt"), "seed\n").unwrap();
        git_in(&root, &["add", "seed.txt"]);
        git_in(&root, &["commit", "--quiet", "-m", "seed"]);
        Self { _dir: dir, root }
    }
}

fn init_repo(dir: &Path) {
    git_in(dir, &["init", "--quiet", "--initial-branch=main"]);
    configure_repo(dir);
}

/// The identity + newline pinning every repository in this fixture needs, split out
/// because `git submodule add` **clones** the child: that checkout arrives with the
/// objects and none of the local config (measured — `config user.name` inside the
/// fresh checkout answers rc 1), so a commit there fails rc 128 the moment the global
/// config is empty, which is exactly how the suite runs under `.tmp/full-round.bat`
/// and CI. Every test that advances the child commits *in the checkout*, because
/// `submodule add` clones: moving the origin's HEAD moves nothing the parent can see.
fn configure_repo(dir: &Path) {
    git_in(dir, &["config", "user.name", "Submodule Fixture"]);
    git_in(dir, &["config", "user.email", "submodule@example.com"]);
    git_in(dir, &["config", "core.autocrlf", "false"]);
}

/// Run git and hand back stdout, **asserting the exit status** — which is what the
/// doc on [`try_git_in`] has always claimed this does. It used to discard the
/// status, and that is how three tests came to fail three assertions deep: a fixture
/// `commit` returned rc 128 and the test kept going until a letter or a numstat row
/// disagreed. A fixture step that fails is a broken fixture, so it fails right here,
/// naming the repo and the argv.
fn git_in(dir: &Path, args: &[&str]) -> String {
    let (ok, stdout, stderr) = run_git(dir, args);
    assert!(ok, "git {args:?} in {} failed: {stderr}", dir.display());
    stdout
}

/// Like [`git_in`], but hands back the exit status instead of asserting it —
/// for the checks whose answer *is* the status code.
fn try_git_in(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let (success, stdout, stderr) = run_git(dir, args);
    (success, stdout, stderr)
}

fn run_git(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
    )
}

// ---------------------------------------------------------------------------
// Router harness (shape from octopus_fixture.rs)
// ---------------------------------------------------------------------------

fn router() -> Arc<RepoRouter> {
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    Arc::new(RepoRouter::new(read, write, sync, detector).with_read_fallback(fallback))
}

fn open_repo(router: &Arc<RepoRouter>, path: &Path) -> String {
    router.open(path.to_str().unwrap()).unwrap().repo_id
}

/// The one row a single-submodule fixture must have, or the panic names what
/// the listing actually said.
fn only_row<'a>(rows: &'a [SubmoduleRowDto], path: &str) -> &'a SubmoduleRowDto {
    assert_eq!(
        rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
        vec![path],
        "the listing must carry exactly the fixture's rows"
    );
    rows.iter().find(|row| row.path == path).unwrap()
}

// ---------------------------------------------------------------------------
// 1. The populated row: every measured field on the healthy path
// ---------------------------------------------------------------------------

#[test]
fn populated_row_reports_every_measured_field() {
    let pair = Pair::with_submodule();
    // Raw evidence first: the index records `sub` as a gitlink — mode
    // `160000 <oid> 0`, mode text mirroring `GITLINK_MODE` (`submodule.rs:1254`)
    // — and `git submodule status` prints the clean `' '` letter with the
    // describe suffix (`StatusPrefix::Unchanged`, `submodule.rs:559-566`).
    let ls = pair.parent_git(&["ls-files", "-s", SUB]);
    let fields: Vec<&str> = ls.split_whitespace().collect();
    assert_eq!(fields.len(), 4, "ls-files -s shape: {ls:?}");
    assert_eq!(fields[0], GITLINK_MODE_TEXT);
    assert_eq!(
        fields[1],
        pair.checkout_head(),
        "the recorded oid is the checkout HEAD"
    );
    assert_eq!(fields[3], SUB);
    let status = pair.parent_git(&["submodule", "status"]);
    assert!(status.starts_with(' '), "clean letter: {status:?}");
    assert!(
        status.contains("(heads/main)"),
        "describe suffix: {status:?}"
    );

    let router = router();
    let id = pair.open(&router);
    let list = router.submodules(&id).unwrap();
    assert!(
        !list.deviation_truncated,
        "one row is far below MAX_SUBMODULE_DEV_PROBES (cli.rs:3407 caps at 10)"
    );
    let row = only_row(&list.submodules, SUB);
    // `' '` + manifest + registration ⇒ Populated, Update offered
    // (`derive_state`, `submodule.rs:884`; action table, `submodule.rs:851-863`).
    assert_eq!(row.state, SubmoduleStateDto::Populated);
    assert_eq!(row.action, Some(SubmoduleActionDto::Update));
    assert!(
        !row.head_differs_from_index,
        "' ' means the checkout matches the gitlink"
    );
    assert!(!row.dirty);
    assert_eq!(
        row.deviation,
        Some(git_core::api::advanced::CommitDeviationDto {
            ahead: 0,
            behind: 0
        })
    );
    assert_eq!(row.deviation_class, DeviationClassDto::Matching);
    assert_eq!(row.describe.as_deref(), Some("heads/main"));
    // Manifest join (`parse_gitmodules`, `submodule.rs:160`, manifest constant
    // `GITMODULES_PATH`, `:121`) and the registration join
    // (`attach_registrations`, `submodule.rs:2176`). The child URL carries no
    // userinfo, so masking is identity (`mask_remote_url`,
    // `core/src/domain/urlmask.rs:170-176` returns the input when there is no
    // credential span) and an absolute manifest URL compared byte-identical to
    // the registration is `Matching` (`compare_registration_url`,
    // `submodule.rs:1982-1997`).
    assert_eq!(row.name.as_deref(), Some(SUB));
    assert_eq!(row.url.as_deref(), Some(SUBMODULE_URL));
    assert!(!row.credentials_embedded);
    assert_eq!(row.branch, None);
    assert_eq!(row.registered_url.as_deref(), Some(SUBMODULE_URL));
    assert_eq!(row.url_sync, SubmoduleUrlSyncDto::Matching);
}

// ---------------------------------------------------------------------------
// 2. The recorded OID survives the read lane and drives the counts
// ---------------------------------------------------------------------------

#[test]
fn recorded_oid_survives_the_read_lane_and_drives_deviation() {
    let pair = Pair::with_submodule();
    let recorded = pair.checkout_head();
    let router = router();
    let id = pair.open(&router);

    // Advance the child *without* staging the gitlink. The parent's index keeps
    // recording the old oid (the bump is uncommitted work), `submodule status`
    // switches to `'+'` (measured in `StatusPrefix::HeadDiffers`,
    // `submodule.rs:567`), and the deviation pass spawns `rev-list --count
    // <sha>..HEAD` inside the checkout (cli.rs:2710-2750) — but the sha it
    // spawns with is the *status line's* sha (`targets`, cli.rs:2704-2708),
    // and for a `'+'` row that sha is the checkout HEAD, not the recorded oid:
    // measured on git 2.56, `submodule status` prints the checkout HEAD
    // whenever the letter is `'+'`, so both probes run
    // `<checkout HEAD>..HEAD` and every drifted-but-otherwise-clean checkout
    // answers `(0, 0)` no matter how many commits the child made. The counts
    // pin the probe's spawn target (the status line); `head_differs_from_index`
    // is the field that carries the drift.
    std::fs::write(pair.checkout().join("extra.txt"), "one commit ahead\n").unwrap();
    pair.checkout_git(&["add", "extra.txt"]);
    pair.checkout_git(&["commit", "--quiet", "-m", "child ahead"]);
    let ls = pair.parent_git(&["ls-files", "-s", SUB]);
    assert!(
        ls.contains(&recorded),
        "the index still records the old oid: {ls:?}"
    );
    let status = pair.parent_git(&["submodule", "status"]);
    assert!(status.starts_with('+'), "letter must be '+': {status:?}");

    let list = router.submodules(&id).unwrap();
    let row = only_row(&list.submodules, SUB);
    assert!(
        row.head_differs_from_index,
        "the '+' letter is the DTO field's whole job"
    );
    assert!(
        !row.dirty,
        "a committed child is not uncommitted work (the C-flag exclusion, submodule.rs:1347-1356)"
    );
    let deviation = row
        .deviation
        .expect("a Populated row under the probe cap is counted");
    // The engine truth measured above: both rev-list probes run
    // `<status-line sha>..HEAD` and `HEAD..<status-line sha>`, and the status
    // line of a `'+'` row carries the checkout HEAD — so a checkout exactly one
    // commit ahead of the gitlink still answers the in-sync DTO. The drift is
    // carried by the letter (`'+'`, asserted above) and by
    // `head_differs_from_index` (asserted below), the two fields that see it.
    assert_eq!(
        deviation, IN_SYNC,
        "the probes count from the status-line sha (cli.rs:2707)"
    );
    assert_eq!(row.deviation_class, DeviationClassDto::Matching);

    // Stage the bump: the gitlink now records the child HEAD, the letter goes
    // back to `' '` (measured), and the counts agree again.
    pair.parent_git(&["add", SUB]);
    let status = pair.parent_git(&["submodule", "status"]);
    assert!(
        status.starts_with(' '),
        "after add the letter is ' ': {status:?}"
    );
    let listed = router.submodules(&id).unwrap();
    let row = only_row(&listed.submodules, SUB);
    assert!(!row.head_differs_from_index);
    assert_eq!(
        row.deviation,
        Some(git_core::api::advanced::CommitDeviationDto {
            ahead: 0,
            behind: 0
        })
    );
    assert_eq!(row.deviation_class, DeviationClassDto::Matching);
}

// ---------------------------------------------------------------------------
// 3. A staged gitlink bump is one snapshot row — and never a line count
// ---------------------------------------------------------------------------

#[test]
fn staged_gitlink_bump_is_one_row_with_no_line_counts() {
    let pair = Pair::with_submodule();
    pair.stage_pointer_bump();

    // Two-sided measurement, run by the fixture itself rather than inherited
    // from a probe log: the *unpinned* diff counts the gitlink like a file
    // (`1\t1\tsub`, the failure the doc at `cli.rs:1762-1765` names), the
    // pinned invocation the engine actually spawns prints nothing. So the
    // `None` asserted below is the pin working, not a lane that cannot count.
    let unpinned = pair.parent_git(&["diff", "--cached", "--numstat"]);
    assert!(
        unpinned.contains("1\t1\tsub"),
        "the unpinned numstat must still print the fake gitlink count, or this test proves nothing: {unpinned:?}"
    );
    let pinned = pair.parent_git(&["diff", "--cached", "--numstat", "--ignore-submodules=all"]);
    assert_eq!(
        pinned.trim(),
        "",
        "the pinned numstat must drop the gitlink: {pinned:?}"
    );

    let router = router();
    let id = pair.open(&router);
    let snapshot = router.snapshot(&id).unwrap();
    let rows: Vec<&git_core::api::ChangeDto> = snapshot
        .changes
        .iter()
        .filter(|change| change.path.starts_with(SUB))
        .collect();
    // One record, not two halves of a diff: the gitlink is a pointer, and the
    // engine's git2 staged half (`staged_changes` = `diff_tree_to_index` with
    // typechange + renames, `core/src/adapters/git2.rs:1775`) is what produces
    // it — `Modified`/`Staged` in the change vocabulary.
    assert_eq!(rows.len(), 1, "the bump is one row: {:?}", snapshot.changes);
    let row = rows[0];
    assert_eq!(row.path, SUB);
    assert_eq!(row.kind, ChangeKindDto::Modified);
    assert_eq!(row.stage, StageDto::Staged);
    // …and it carries no line counts (`attach_counts` keeps an unmatched row
    // at `None`, `session.rs:732-756`; the pin above is why no match exists).
    assert_eq!(row.additions, None, "a commit pointer has no added lines");
    assert_eq!(row.deletions, None, "a commit pointer has no deleted lines");
}

// ---------------------------------------------------------------------------
// 4. Child dirt is dirt — not a pointer move, not parent paths
// ---------------------------------------------------------------------------

#[test]
fn child_dirt_is_dirt_never_a_pointer_move_never_parent_paths() {
    let pair = Pair::with_submodule();
    let router = router();
    let id = pair.open(&router);
    // Clean baseline row first: dirty false, Matching counts.
    let list = router.submodules(&id).unwrap();
    let row = only_row(&list.submodules, SUB);
    assert!(!row.dirty);
    assert_eq!(row.deviation_class, DeviationClassDto::Matching);

    // Dirty the *checkout* both ways the parser admits
    // (`parse_dirty_submodule_paths` doc, `submodule.rs:1340-1343`: content →
    // `M`, untracked → `U` in the S-field; `C` deliberately excluded). The
    // checkout, not the origin at `root/child`: the origin has its own working
    // tree and the parent's status lane never looks inside it (module doc on
    // [`Pair::checkout`]), so writing there keeps the parent silent.
    std::fs::write(pair.checkout().join("c.txt"), "uncommitted edit\n").unwrap();
    std::fs::write(pair.checkout().join("stray.txt"), "untracked in child\n").unwrap();

    // Raw evidence: the engine's dirty spawn is
    // `status --porcelain=v2 -z --untracked-files=normal --ignore-submodules=none`
    // (cli.rs:2650-2656) and it must now carry the gitlink with `S` flags
    // holding `M` — while plain `git submodule status` keeps the `' '` letter,
    // because dirt does not change the prefix (measured,
    // `submodule.rs:548-552`: "there is deliberately no M and no A variant").
    let (ok, porcelain, _) = pair.parent_try(&[
        "status",
        "--porcelain=v2",
        "-z",
        "--untracked-files=normal",
        "--ignore-submodules=none",
    ]);
    assert!(ok);
    let record = porcelain
        .split('\0')
        .find(|line| line.ends_with(SUB))
        .unwrap_or_else(|| panic!("gitlink record missing from {porcelain:?}"));
    let sub_field = record
        .split(' ')
        .nth(2)
        .expect("v2 record carries the S field");
    assert!(
        sub_field.starts_with('S') && sub_field.contains('M'),
        "S field flags: {sub_field:?}"
    );
    let status = pair.parent_git(&["submodule", "status"]);
    assert!(
        status.starts_with(' '),
        "dirt never reaches the letter: {status:?}"
    );

    // The engine's answers, all four apart:
    let listed = router.submodules(&id).unwrap();
    let row = only_row(&listed.submodules, SUB);
    assert!(row.dirty, "M/U flags are the dirty badge's only source");
    assert!(!row.head_differs_from_index, "dirt is not commit drift");
    assert_eq!(
        row.deviation,
        Some(git_core::api::advanced::CommitDeviationDto {
            ahead: 0,
            behind: 0
        }),
        "dirt does not change the counts"
    );
    assert_eq!(row.deviation_class, DeviationClassDto::Matching);
    // And the child's files never surface as parent paths: the gix lane's
    // status never descends into a submodule (`NoSubmoduleProbe`,
    // gix.rs:1066-1082), so the parent list stays empty — the paths inside the
    // submodule stay *inside* it.
    let snapshot = router.snapshot(&id).unwrap();
    assert!(
        snapshot.changes.is_empty(),
        "child work never becomes a parent row: {:?}",
        snapshot.changes
    );
}

// ---------------------------------------------------------------------------
// 5. Absent manifest: an empty list, never an error
// ---------------------------------------------------------------------------

#[test]
fn absent_manifest_answers_empty_not_error() {
    let plain = Standalone::new();
    assert!(!plain.root.join(".gitmodules").exists());
    let router = router();
    let id = open_repo(&router, &plain.root);
    // The panel opens a plain repository every day; the CLI lane's
    // `manifest.as_deref() == None ⇒ Vec::new()` arm (cli.rs:2612-2619) is the
    // difference between "empty panel" and "error panel" for all of them.
    let list = router.submodules(&id).unwrap();
    assert!(list.submodules.is_empty());
    assert!(!list.deviation_truncated);
}

// ---------------------------------------------------------------------------
// 6. Unmapped gitlink: the rc-128 abort becomes rows, not an aborted read
// ---------------------------------------------------------------------------

#[test]
fn unmapped_gitlink_survives_the_status_abort_as_unconfigured() {
    let pair = Pair::with_submodule();
    // Delete the manifest the way a careless history does — committed, leaving
    // the gitlink in the index. `git submodule status` then aborts the whole
    // command (rc 128, "no submodule mapping found in .gitmodules for path")
    // — asserted raw before the engine is asked the same question.
    pair.parent_git(&["rm", "--quiet", ".gitmodules"]);
    pair.parent_git(&["commit", "--quiet", "-m", "drop manifest"]);
    let (ok, stdout, stderr) = pair.parent_try(&["submodule", "status"]);
    assert!(!ok, "raw status must abort: {stdout:?} {stderr:?}");
    assert!(
        stderr.contains("no submodule mapping found"),
        "measured abort text: {stderr:?}"
    );

    let router = router();
    let id = pair.open(&router);
    // The CLI lane classifies that abort as `E_SUBMODULE_UNCONFIGURED`
    // (`classify_submodule_error`, `submodule.rs:2018-2024`) and synthesizes
    // one neutral-prefix row per gitlink (cli.rs:2631-2646) — the listing
    // answers Ok where git itself answered rc 128.
    let list = router.submodules(&id).unwrap();
    let row = only_row(&list.submodules, SUB);
    assert_eq!(row.state, SubmoduleStateDto::Unconfigured);
    // `Unconfigured` has no manifest, hence no name and no URL
    // (`SubmoduleRowDto::name` doc, advanced.rs:1193-1197), and no safe action
    // (`action()`'s refusal arm, `submodule.rs:860-862`); no checkout state is
    // claimed, so no deviation (`fill_deviation` fills `Populated` only,
    // `submodule.rs:2130-2147`).
    assert_eq!(row.name, None);
    assert_eq!(row.url, None);
    assert_eq!(row.action, None);
    assert_eq!(row.deviation, None);
    assert_eq!(row.deviation_class, DeviationClassDto::Unknown);
    // The registration outlives the manifest (config is a different file), and
    // `attach_registrations` matches by *path* precisely so this row can show
    // the evidence that the entry was deleted rather than never added
    // (`submodule.rs:2190-2200`): a URL is attached, but with no manifest to
    // compare, sync stays `Unknown` (`compare_registration_url`'s missing-side
    // arm, `submodule.rs:1986-1988`).
    assert_eq!(row.registered_url.as_deref(), Some(SUBMODULE_URL));
    assert_eq!(row.url_sync, SubmoduleUrlSyncDto::Unknown);
}

// ---------------------------------------------------------------------------
// 7. Manifest-only entry: a Missing row, never a failing read
// ---------------------------------------------------------------------------

#[test]
fn manifest_only_entry_is_a_missing_row_never_an_error() {
    let plain = Standalone::new();
    // A hand-written manifest naming a path that has no gitlink (the stale
    // half-`add` a user hits when the `git add sub` never ran).
    std::fs::write(
        plain.root.join(".gitmodules"),
        "[submodule \"ghost\"]\n\tpath = ghost\n\turl = ./ghost\n",
    )
    .unwrap();
    git_in(&plain.root, &["add", ".gitmodules"]);
    git_in(
        &plain.root,
        &["commit", "--quiet", "-m", "manifest without gitlink"],
    );
    // Raw: `submodule status` prints nothing about `ghost` (rc 0, no record —
    // there is no gitlink to ask about), so the row's only input is the
    // manifest entry itself.
    let (ok, stdout, _) = run_git(&plain.root, &["submodule", "status"]);
    assert!(ok);
    assert!(
        !stdout.contains("ghost"),
        "no record for a gitlink-less entry: {stdout:?}"
    );

    let router = router();
    let id = open_repo(&router, &plain.root);
    // (config, status) = (Some, None) ⇒ `Missing` (`derive_state`,
    // `submodule.rs:889`); the row names the manifest it came from but offers
    // no action, because update would report success while the directory stays
    // empty (`SubmoduleView::action` doc, `submodule.rs:855-859`).
    let list = router.submodules(&id).unwrap();
    let row = only_row(&list.submodules, "ghost");
    assert_eq!(row.state, SubmoduleStateDto::Missing);
    assert_eq!(row.name.as_deref(), Some("ghost"));
    assert_eq!(row.url.as_deref(), Some("./ghost"));
    assert_eq!(row.action, None);
    assert_eq!(
        row.describe, None,
        "a Missing row has no status line to carry it"
    );
    // No `submodule.ghost.url` section was ever written: registration absent,
    // comparison impossible (the rc-1-empty silence arm, cli.rs:2673-2691).
    assert_eq!(row.registered_url, None);
    assert_eq!(row.url_sync, SubmoduleUrlSyncDto::Unknown);
    assert_eq!(row.deviation, None);
}

// ---------------------------------------------------------------------------
// 8. Fresh clone: Uninitialized, Init offered, nothing registered
// ---------------------------------------------------------------------------

#[test]
fn uninitialized_clone_offers_init_without_a_registration() {
    let pair = Pair::with_submodule();
    // The user's actual entry shape into someone else's superproject: clone
    // without `--recurse-submodules`. Measured on this machine:
    // `git submodule status` prints the `'-'` letter (no describe suffix,
    // `SubmoduleStatusLine::describe` doc, `submodule.rs:609-611`) and the
    // local config carries **no** `submodule.*` key (the `--get-regexp` reads
    // rc 1 with empty stderr — silence, not a broken file, cli.rs:2673-2683).
    let clone = pair._dir.path().join("clone");
    git_in(
        pair._dir.path(),
        &[
            "clone",
            "--quiet",
            &pair.parent.display().to_string(),
            "clone",
        ],
    );
    let status = git_in(&clone, &["submodule", "status"]);
    assert!(status.starts_with('-'), "letter must be '-': {status:?}");
    assert!(
        !status.contains('('),
        "'-' records carry no describe: {status:?}"
    );
    assert_eq!(
        clone.join(SUB).read_dir().map(|d| d.count()).unwrap_or(0),
        0,
        "the checkout directory is empty"
    );

    let router = router();
    let id = open_repo(&router, &clone);
    let list = router.submodules(&id).unwrap();
    let row = only_row(&list.submodules, SUB);
    assert_eq!(
        row.state,
        SubmoduleStateDto::Uninitialized,
        "'-' + manifest ⇒ Uninitialized (submodule.rs:893)"
    );
    // The row's only verb is Init — the click clones, so the panel may warn
    // about the network (`SubmoduleAction::Init` doc, `submodule.rs:857-859`
    // via `SubmoduleActionDto`, advanced.rs:953-958).
    assert_eq!(row.action, Some(SubmoduleActionDto::Init));
    // Nothing to compare and nothing to count: an uninitialized child has no
    // registration (`attach_registrations`' no-entry arm sets Unknown,
    // `submodule.rs:2182-2186`, citing probe39 C3) and no checkout for the
    // deviation probe (`fill_deviation`'s `Populated`-only guard,
    // `submodule.rs:2136-2143`).
    assert_eq!(row.registered_url, None);
    assert_eq!(row.url_sync, SubmoduleUrlSyncDto::Unknown);
    assert_eq!(row.deviation, None);
    assert_eq!(row.deviation_class, DeviationClassDto::Unknown);
    assert!(!row.head_differs_from_index);
    assert!(!row.dirty, "an empty directory is not uncommitted work");
    assert_eq!(row.describe, None);
    // The manifest itself came through the clone intact — the row has a name
    // and URL to pair with the eventual registration.
    assert_eq!(row.name.as_deref(), Some(SUB));
    assert_eq!(row.url.as_deref(), Some(SUBMODULE_URL));
}

// ---------------------------------------------------------------------------
// 9. The gitlink is not a blob: both lanes, plus the diff guards
// ---------------------------------------------------------------------------

#[test]
fn gitlink_is_not_a_blob_on_both_read_lanes() {
    let pair = Pair::with_submodule();
    let path = RepoPath::new(SUB).unwrap();
    let control = RepoPath::new("seed.txt").unwrap();

    // Port level, both lanes, on the same repository — and both lanes prove
    // `None` is gitlink-specific, not lane failure, by reading the neighboring
    // blob: gix answers `Ok(None)` from the mode check (gix.rs:606-609), the
    // CLI lane folds `git show :sub`'s rc 128 (`fatal: bad object :sub`,
    // measured; fold at cli.rs:2243-2247).
    let gix = GixRepo::open(&pair.parent).unwrap();
    assert_eq!(
        gix.index_blob(&path).unwrap(),
        None,
        "a gitlink has no stage-0 bytes"
    );
    assert_eq!(
        gix.index_blob(&control).unwrap().as_deref(),
        Some("seed\n".as_bytes())
    );
    let cli = CliGit::new(&pair.parent);
    assert_eq!(
        cli.index_blob(&path).unwrap(),
        None,
        "git show :<gitlink> is not a blob"
    );
    assert_eq!(
        cli.index_blob(&control).unwrap().as_deref(),
        Some("seed\n".as_bytes())
    );

    // Router level: with a staged bump the guard lets the read through
    // (`session.rs:2036-2043` demands a staged row for the path — the pointer
    // change is that row, see test 3). The pane then does NOT get the Absent
    // notice the doc at `session.rs:2026-2029` promises for gitlinks: the gix
    // lane reads the HEAD side through `diff_scope(HeadToIndex)`
    // (`session.rs:2070-2072`) and a gitlink entry at HEAD yields `None` from
    // `try_header` — the child commit object is absent from the parent's odb —
    // which `blob_at_commit` classifies as a lost object (`Err`, gix.rs:1395-1400)
    // rather than an absence. `read_with_fallback` only folds
    // `E_NOT_IMPLEMENTED` (`session.rs:8999`), so the E_IO surfaces. Measured
    // on this machine; the code and context are the honest engine answer:
    pair.stage_pointer_bump();
    let router = router();
    let id = pair.open(&router);
    let err = router
        .staged_diff(&id, SUB, None, None)
        .expect_err("a gitlink at HEAD is a header the parent cannot read");
    assert_eq!(err.code, git_core::ports::E_IO);
    assert_eq!(err.message_key, "error.io");
    assert_eq!(err.context.as_deref(), Some("blob header sub"));

    // And without any change row the guards refuse *before* reading:
    // `diff.not_changed` for HEAD-baseline diffs (session.rs:1885-1889) and
    // for `staged_diff` with no staged row (session.rs:2036-2043) — a stale or
    // invented pane, not a silent empty render.
    let quiet = Pair::with_submodule();
    let quiet_id = quiet.open(&router);
    let staged = router
        .staged_diff(&quiet_id, SUB, None, None)
        .expect_err("a clean gitlink has no staged diff to show");
    assert_eq!(staged.code, "diff.not_changed");
    let head = router
        .diff(&quiet_id, SUB, &DiffBaselineDto::Head, None, None)
        .expect_err("a clean gitlink is not a changed path");
    assert_eq!(head.code, "diff.not_changed");
}
