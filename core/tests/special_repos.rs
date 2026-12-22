//! Special-repository fixtures (DESIGN.md 978/983): shallow clones, blobless
//! partial clones and bare repositories, exercised through the same production
//! lane wiring `src-tauri/src/main.rs:1780-1786` builds (gix primary read, CLI
//! fallback, git2 write, CLI sync, CLI clone).
//!
//! Every repository here is built by the system git (2.56.0.windows.2) inside a
//! private `tempfile::tempdir()`. Nothing outside the tempdir is touched, and no
//! assertion is made about behaviour the engine does not implement: where the
//! engine's answer is a refusal or a degrade, the refusal/degrade itself is
//! pinned (that *is* the implemented contract), and where the two read lanes
//! answer differently (gix `Err` vs the CLI lane's system-git lazy fetch) both
//! answers are pinned side by side, because a reader must be able to tell which
//! lane produced which sentence.
//!
//! The blobless fixture honesty gate (the task's 「verify a local file-protocol
//! remote honors the filter」 clause) is measured, not assumed: git 2.56 refuses
//! `--filter` over the file protocol unless the *source* advertises
//! `uploadpack.allowFilter`, printing `warning: filtering not recognized by
//! server, ignoring` while still reporting a successful clone. The fixture sets
//! that switch on the seed and then proves the child really defers blobs (a
//! pre-HEAD blob is unreadable under `GIT_NO_LAZY_FETCH=1` and two pack files
//! carry the `.promisor` marker) before any engine assertion runs on it.
//!
//! Lazy fetching itself is a property of the *lane*, not of the repository:
//! [`CliGit`] spawns system git with only `GIT_TERMINAL_PROMPT=0` in the
//! environment (`core/src/adapters/cli.rs:888` — `GIT_NO_LAZY_FETCH` is never
//! set), so a CLI-lane blob read on a reachable promisor lazy-loads, while the
//! gix lane (`GixRepo::open` uses `gix::open::Options::isolated()`,
//! `core/src/adapters/gix.rs:50-57`) never fetches and must fail with a typed
//! error. The DESIGN:549 lie class — answering 「there is no such blob」
//! (`Absent`) for a blob that is merely deferred — is what the blob tests pin
//! out of existence: every deferred-blob answer is either real bytes or an
//! `Err`, never `Absent`.

use git_core::adapters::cli::{CliGit, CliSync, GitCli};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::{DiffBaselineDto, LogFilterDto};
use git_core::app::router::RepoRouter;
use git_core::app::{
    CloneFactory, DetectorFactory, ReadFactory, ReadFallbackFactory, SyncFactory, WriteFactory,
};
use git_core::domain::clone::{clone_args, clone_source, CloneOptions};
use git_core::domain::errorscan::{self, Diagnosis, GitFailure, Recovery};
use git_core::domain::ids::{Oid, RepoPath};
use git_core::domain::repo_locator::{discover, Discovery};
use git_core::ports::{
    BlobBytes, GitRead, GitSync, E_BARE_REPOSITORY, E_FETCH_FAILED, E_IO,
    E_SOURCE_NOT_A_REPOSITORY, E_UNKNOWN_REVISION, E_UNSHALLOW_REDUNDANT,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

/// One isolated laboratory: everything lives under a private tempdir that the OS
/// reclaims with the test. `root` is the directory fixtures are built in.
struct Lab {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_path_buf();
        Self { _dir: dir, root }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

/// Every git spawn used to *build* fixtures carries the same isolation triple:
/// the file protocol is the transport under test (`protocol.file.allow=always`,
/// DESIGN 2.11.1's local-clone guard is exactly what would otherwise refuse the
/// lab), the identity is explicit so no global profile can leak in, and
/// `core.autocrlf=false` keeps blob bytes identical to what the test wrote
/// (blobless byte assertions compare against literal expectations).
fn git(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        .arg("-c")
        .arg("protocol.file.allow=always")
        .arg("-c")
        .arg("user.name=Special Repos")
        .arg("-c")
        .arg("user.email=special@repos.test")
        .arg("-c")
        .arg("core.autocrlf=false")
        .args(args);
    command.output().expect("spawn git")
}

/// `git` that must succeed; the full stderr rides into the assertion message so
/// a fixture failure is legible from the log alone.
fn git_ok(dir: &Path, args: &[&str]) -> String {
    let output = git(dir, args);
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// The source spelling for a fixture (or clone-lane) clone: a local path as a
/// git `file://` URL, so the clone travels the transport protocol and honours
/// `--depth`/`--filter` instead of silently taking git's local fast path. Two
/// slashes is git's documented local-file spelling for an absolute Windows path
/// (`file://C:/x`); the empty-authority `file:///C:/x` variant is what
/// `clone_source` mints — pinned as a string by the domain test — but this
/// machine's MSYS argv handling rewrites it to `/C:/x` before git sees it, so
/// the argv the tests hand over uses the two-slash form, measured to survive.
fn file_url(path: &Path) -> String {
    format!("file://{}", path.to_string_lossy().replace('\\', "/"))
}

/// The three-commit seed: `a.txt` "hello", `b.txt` "deep" (commit one), `b.txt`
/// gains "more" (commit two), `a.txt` gains "even" (commit three). The middle
/// blob of `b.txt` ("deep", 5 bytes) is what a blobless clone defers once HEAD
/// has moved past it, and the HEAD blobs are what it must already carry.
fn seed_repo(dir: &Path) {
    std::fs::create_dir_all(dir).expect("seed dir");
    git_ok(dir, &["init", "--quiet", "--initial-branch=main"]);
    write(&dir.join("a.txt"), "hello\n");
    write(&dir.join("b.txt"), "deep\n");
    git_ok(dir, &["add", "-A"]);
    git_ok(dir, &["commit", "--quiet", "-m", "one"]);
    write(&dir.join("b.txt"), "deep\nmore\n");
    git_ok(dir, &["commit", "--quiet", "-am", "two"]);
    write(&dir.join("a.txt"), "hello\neven\n");
    git_ok(dir, &["commit", "--quiet", "-am", "three"]);
}

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent dir");
    }
    std::fs::write(path, content).expect("write");
}

/// The production wiring (`src-tauri/src/main.rs:1780-1786`) with the clone lane
/// attached — `RepoRouter::clone_repository` refuses with `clone.unavailable`
/// without `with_clone` (router.rs:2673/1696), so every fixture router here is
/// the full lane set, not a read-only subset.
fn router() -> Arc<RepoRouter> {
    let read: ReadFactory = Arc::new(|path| Ok(Box::new(GixRepo::open(path)?)));
    let fallback: ReadFallbackFactory = Arc::new(|path| Ok(Box::new(CliGit::new(path))));
    let write: WriteFactory = Arc::new(|path| Ok(Box::new(Git2Repo::open(path)?)));
    let sync: SyncFactory = Arc::new(|path| Ok(Box::new(CliSync::new(path))));
    let detector: DetectorFactory = Arc::new(|| Box::new(FsModuleDetector::new()));
    let clone: CloneFactory = Arc::new(|| Box::new(GitCli::new()));
    Arc::new(
        RepoRouter::new(read, write, sync, detector)
            .with_read_fallback(fallback)
            .with_clone(clone),
    )
}

fn open(router: &Arc<RepoRouter>, path: &Path) -> String {
    router
        .open(&path.to_string_lossy())
        .expect("open")
        .repo_id
        .clone()
}

fn log_page(router: &Arc<RepoRouter>, repo_id: &str) -> git_core::api::LogPageDto {
    router
        .log(repo_id, &[], &[], 20, &LogFilterDto::default())
        .expect("log")
}

/// A `--depth 1` clone of `seed` with the lab's isolation flags, over the file
/// URL so the promise survives (a path-form clone takes git's local fast path,
/// which silently ignores `--depth`).
fn shallow_clone_1(seed: &Path, dest: &Path) {
    git_ok(
        seed.parent().unwrap_or(seed),
        &[
            "clone",
            "--quiet",
            "--depth",
            "1",
            &file_url(seed),
            &dest.to_string_lossy(),
        ],
    );
}

/// Coverage row 「shallow」 (DESIGN.md 983) + the shallow half of DESIGN.md 978:
/// a depth-1 clone opens, reads (log/status/diff) and reports its boundary
/// honestly through the application lane.
///
/// Pinned facts, in order:
/// * the snapshot carries `shallow: true` — the gix lane stats `.git/shallow`
///   natively (gix.rs:198) and the session folds it in as a disclosure flag
///   (session.rs:783-807), so the UI's shallow badge has a real source;
/// * the log page shows exactly the one commit the clone fetched and answers
///   `has_more: false` — the boundary is the *end* of the walk, not a page cut
///   (the `has_more` convention of DESIGN 4.5, `logwalk.rs:997`);
/// * status and diff keep working on the shallow repository (a changed file is
///   listed and renders as a text diff);
/// * the boundary commit's detail still resolves, with both files reported as
///   changed even though its first parent was never fetched (the gix lane
///   compares against the empty tree, gix.rs:379-391, instead of failing).
#[test]
fn shallow_clone_depth_one_opens_reads_and_reports_its_boundary() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let shallow = lab.at("shallow1");
    shallow_clone_1(&seed, &shallow);

    let router = router();
    let repo_id = open(&router, &shallow);
    let snapshot = router.refresh(&repo_id).expect("refresh");
    assert!(snapshot.shallow, "a depth-1 clone must report shallow");
    assert!(snapshot.head.is_some(), "the shallow clone has a HEAD");

    let page = log_page(&router, &repo_id);
    assert_eq!(
        page.commits.len(),
        1,
        "a depth-1 clone carries exactly one commit"
    );
    assert!(
        !page.has_more,
        "the shallow boundary is the end of the walk, not a page cut"
    );

    // Status and diff on the shallow repository.
    write(&shallow.join("a.txt"), "hello\neven\nlocal\n");
    router.refresh(&repo_id).expect("refresh after edit");
    let snapshot = router.refresh(&repo_id).expect("refresh again");
    assert_eq!(
        snapshot
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect::<Vec<_>>(),
        vec!["a.txt".to_string()],
        "the edited file is the one listed change"
    );
    let diff = router
        .diff(&repo_id, "a.txt", &DiffBaselineDto::Head, None, None)
        .expect("diff");
    assert_eq!(
        diff.status,
        git_core::api::DiffStatusDto::Text,
        "the shallow repository diffs text like any other"
    );

    // The boundary commit: the parent *object* was never fetched (the
    // fixture's own `HEAD^` is unresolvable here — measured rc 128, see the
    // boundary-revision test below), yet the detail lane answers. Measured on
    // this fixture: the raw commit object still carries the parent *pointer*
    // (`git cat-file commit HEAD` shows the parent line — the shallow file
    // grafts traversal, it does not rewrite the object), so the lane reports
    // exactly that one parent id, while the diff itself falls back to the
    // empty tree because the parent commit cannot be loaded
    // (gix.rs:379-391) instead of failing.
    let detail = router
        .log_detail(&repo_id, &page.commits[0].id)
        .expect("boundary commit detail");
    assert_eq!(
        detail.parents.len(),
        1,
        "the boundary object keeps its raw parent pointer; only the parent commit is absent"
    );
    assert_eq!(
        // The DTO lane renders ids as lowercase hex strings
        // (`CommitDetailDto::new`, api/mod.rs:1165), so the raw `rev-parse`
        // output is the string to compare against.
        detail.parents[0],
        git_ok(&seed, &["rev-parse", "HEAD~1"]),
        "the pointer names the seed's second commit — the object the clone never fetched"
    );
    assert_eq!(
        detail.changed_files.len(),
        2,
        "with the parent commit unresolvable, both tracked files are reported changed"
    );
}

/// The boundary *revision* `HEAD^` does not exist in a depth-1 clone at all.
/// Raw git is measured first (the fixture's own ground truth), then the errorscan
/// rule that names the failure the CLI lane would surface: rc 128 with
/// `fatal: ambiguous argument 'HEAD^': unknown revision or path not in the
/// working tree.` (measured on this very fixture shape), which rule 21 maps to
/// `Diagnosis::UnknownRevision` → `E_UNKNOWN_REVISION`/"revision.unknown"
/// (errorscan.rs:1579). Pinned so a future shallow-boundary failure that used to
/// reach the user as a generic git failure keeps its specific sentence.
#[test]
fn shallow_clone_boundary_revision_names_the_unknown_revision_diagnosis() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let shallow = lab.at("shallow1");
    shallow_clone_1(&seed, &shallow);

    let boundary = git(&shallow, &["rev-parse", "HEAD^"]);
    assert_eq!(
        boundary.status.code(),
        Some(128),
        "HEAD^ in a depth-1 clone is measured to exit 128"
    );
    let stderr = String::from_utf8_lossy(&boundary.stderr).to_string();
    assert!(
        stderr.contains("unknown revision or path not in the working tree"),
        "measured stderr: {stderr}"
    );

    let diagnosis = errorscan::classify(&GitFailure::new(128, stderr.as_bytes()));
    assert_eq!(diagnosis, Diagnosis::UnknownRevision);
    assert_eq!(diagnosis.error_code(), E_UNKNOWN_REVISION);
    assert_eq!(diagnosis.message_key(), "revision.unknown");
}

/// A deeper shallow clone (`--depth 2`) is still shallow but two commits deep:
/// the disclosure flag tracks the boundary rather than the clone command, and
/// the walk again ends (has_more false) instead of claiming more.
#[test]
fn shallow_clone_depth_two_stays_shallow_with_two_commits() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let dest = lab.at("shallow2");
    git_ok(
        &lab.root,
        &[
            "clone",
            "--quiet",
            "--depth",
            "2",
            &file_url(&seed),
            &dest.to_string_lossy(),
        ],
    );

    let router = router();
    let repo_id = open(&router, &dest);
    let snapshot = router.refresh(&repo_id).expect("refresh");
    assert!(snapshot.shallow, "depth 2 is still a shallow clone");
    let page = log_page(&router, &repo_id);
    assert_eq!(page.commits.len(), 2, "depth 2 fetched two commits");
    assert!(!page.has_more);
}

/// The deepening half of DESIGN.md 978 「shallow」: `fetch_unshallow` runs the
/// sync lane's measured `fetch --prune --unshallow` argv (cli.rs:4421-4436)
/// against the shallow clone and the repository arrives complete — the snapshot
/// stops reporting `shallow`, and the full three-commit history is readable.
/// The job lane is write-class, so the repository is trusted first, exactly as
/// the UI's trust banner does (m4_operations.rs precedent).
#[test]
fn shallow_clone_unshallow_through_the_sync_lane_completes_the_history() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let shallow = lab.at("shallow1");
    shallow_clone_1(&seed, &shallow);

    let router = router();
    let repo_id = open(&router, &shallow);
    router.set_trusted_repositories(vec![(repo_id.clone(), true)]);
    let result = router
        .fetch_unshallow(&repo_id, None)
        .expect("unshallow a shallow clone with a reachable origin");
    println!("PROBE UNSHALLOW_SUMMARY={}", result.summary_key);
    assert!(
        result.failed.is_empty(),
        "no remote failed: {:?}",
        result.failed
    );
    assert!(
        !result.snapshot.shallow,
        "after --unshallow the repository is complete and must say so"
    );
    let page = log_page(&router, &repo_id);
    assert_eq!(
        page.commits.len(),
        3,
        "the deepened clone carries the whole seed history"
    );
    assert!(!page.has_more);
}

/// The clone *domain*'s argv rules for the shallow dialog switches
/// (`domain/clone.rs:420`): depth becomes `--no-local --depth N` (the
/// `--no-local` is what stops git from silently hardlinking a local clone and
/// ignoring the promise), recursion becomes `--recurse-submodules`, and
/// `--shallow-submodules` is sent exactly when the pairing rule holds —
/// recursion AND shallow AND depth (`for_request`, clone.rs:384). The
/// shallow-plus-submodules combination must therefore send **both** flags;
/// turning depth off must drop `--shallow-submodules` rather than send a no-op,
/// and `clone_source` rewrites an absolute local path into a `file:///…` URL
/// only when such a promise is actually being made (clone.rs:171-186).
#[test]
fn clone_argv_pairs_shallow_and_submodule_flags_per_the_promise_rules() {
    let shallow = CloneOptions::SHALLOW;
    assert_eq!(shallow.depth, Some(1));
    let argv = clone_args(&shallow, "https://example.test/x.git", "D:/clone/x");
    assert_eq!(
        argv,
        vec![
            "--no-local".to_string(),
            "--depth".to_string(),
            "1".to_string(),
            "--".to_string(),
            "https://example.test/x.git".to_string(),
            "D:/clone/x".to_string(),
        ],
        "the shallow switch is exactly --no-local --depth 1 ahead of the separator"
    );

    // Both switches on: recursion + shallow must travel together.
    let both = CloneOptions::for_request(Some(1), true);
    assert!(both.recurse_submodules && both.shallow_submodules);
    let argv = clone_args(&both, "https://example.test/x.git", "D:/clone/x");
    assert!(
        argv.contains(&"--recurse-submodules".to_string())
            && argv.contains(&"--shallow-submodules".to_string()),
        "shallow + submodules sends both flags: {argv:?}"
    );

    // Recursion without depth: the shallow-submodule flag is a no-op and git
    // would be right to ignore it — the engine drops it instead.
    let recurse_only = CloneOptions::for_request(None, true);
    assert!(!recurse_only.shallow_submodules);
    let argv = clone_args(&recurse_only, "https://example.test/x.git", "D:/clone/x");
    assert!(argv.contains(&"--recurse-submodules".to_string()));
    assert!(
        !argv.contains(&"--shallow-submodules".to_string()),
        "no depth promise, no --shallow-submodules: {argv:?}"
    );

    // Source spelling: a promise over an absolute local path becomes the file
    // URL git's own warning demands; a promise-free local clone passes the
    // path through (git's hardlink fast path is kept), and a network URL is
    // never rewritten.
    let url = clone_source("D:\\repos\\seed", &both);
    assert_eq!(url, "file:///D:/repos/seed");
    assert_eq!(
        clone_source("D:\\repos\\seed", &CloneOptions::PLAIN),
        "D:\\repos\\seed"
    );
    assert_eq!(
        clone_source("https://example.test/x.git", &both),
        "https://example.test/x.git"
    );
}

/// The application-level shallow clone (DESIGN 2.9.1's Clone dialog shallow
/// switch): `clone_repository` runs the argv the domain test above pins, opens
/// the destination with the full lane set and reports `clone.done`. The opened
/// snapshot already carries `shallow: true` — the disclosure flag is true from
/// the first paint, not only after a refresh round-trip.
#[test]
fn shallow_clone_through_the_clone_lane_opens_shallow() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let dest = lab.at("clone-dest");

    let router = router();
    // A file URL so the clone travels the transport protocol rather than the
    // local fast path (the `--no-local` clone_args already forces transport, but
    // the URL is what `clone_source` would hand a promised local path). The
    // two-slash spelling is the one measured to survive this machine's argv
    // handling; see [`file_url`].
    let url = file_url(&seed);
    let result = router
        .clone_repository(&url, &dest.to_string_lossy(), CloneOptions::SHALLOW, None)
        .expect("clone with the shallow switch");
    assert_eq!(result.summary_key, "clone.done");
    assert!(result.failed_submodules.is_empty());
    let repo_id = result.open.repo_id.clone();
    assert!(result.open.snapshot.shallow, "the clone opened shallow");
    let page = log_page(&router, &repo_id);
    assert_eq!(page.commits.len(), 1);
    assert!(!page.has_more);
}

/// Build the blobless fixture and prove the *fixture itself* is honest before
/// any engine assertion runs (the task's anti-silent-swap clause).
///
/// Measured on git 2.56.0.windows.2: over the file protocol a `--filter` clone
/// only defers blobs when the source advertises `uploadpack.allowFilter` —
/// without it git prints `warning: filtering not recognized by server,
/// ignoring` and ships everything. So the seed gets that switch. The proof
/// bundle: `remote.origin.promisor=true`, `remote.origin.partialclonefilter=
/// blob:none`, two `.promisor` pack markers, the HEAD blob present locally, and
/// the pre-HEAD blob of `b.txt` unreadable under `GIT_NO_LAZY_FETCH=1` (measured
/// rc 128) while readable once lazy fetch is allowed. Also measured and pinned
/// here: git 2.56 records the promisor facts **only** under `remote.origin.*` —
/// `extensions.partialClone` is *not* set by this git version, which matters to
/// the fsck flag test below.
fn blobless(lab: &Lab) -> PathBuf {
    let seed = lab.at("blobseed");
    seed_repo(&seed);
    git_ok(&seed, &["config", "uploadpack.allowFilter", "true"]);
    let dest = lab.at("blobless");
    git_ok(
        &lab.root,
        &[
            "clone",
            "--quiet",
            "--filter=blob:none",
            &file_url(&seed),
            &dest.to_string_lossy(),
        ],
    );
    assert_eq!(
        git_ok(&dest, &["config", "--get", "remote.origin.promisor"]),
        "true"
    );
    assert_eq!(
        git_ok(
            &dest,
            &["config", "--get", "remote.origin.partialclonefilter"]
        ),
        "blob:none"
    );
    let missing_config = git(&dest, &["config", "--get", "extensions.partialClone"]);
    assert!(
        !missing_config.status.success(),
        "measured: git 2.56 records the promisor under remote.origin.*, not extensions.partialClone"
    );
    // The pre-HEAD blob of b.txt is not local until lazy fetch fetches it.
    let old = git_ok(&dest, &["rev-parse", "HEAD~2:b.txt"]);
    let probe = Command::new("git")
        .current_dir(&dest)
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["cat-file", "-e", &old])
        .output()
        .expect("spawn git");
    assert!(
        !probe.status.success(),
        "the fixture must actually defer the old blob (oid {old})"
    );
    dest
}

fn oid(hex: &str) -> Oid {
    Oid::from_hex(hex.trim()).expect("oid")
}

/// DESIGN.md 978 「partial clone（blobless）走系统 git 懒加载」, first half —
/// the repository-level answers the application lane gives on a blobless clone:
/// it opens, the commit-level reads are *complete* (commits and trees are all
/// fetched under `blob:none`, so the log shows all three commits with the walk
/// ending honestly), and it does not report shallow.
#[test]
fn blobless_clone_opens_and_walks_commits_like_a_full_repository() {
    let lab = Lab::new();
    let blobless = blobless(&lab);

    let router = router();
    let repo_id = open(&router, &blobless);
    let snapshot = router.refresh(&repo_id).expect("refresh");
    assert!(!snapshot.shallow, "a blobless clone is not a shallow one");
    let page = log_page(&router, &repo_id);
    assert_eq!(
        page.commits.len(),
        3,
        "blob:none keeps the whole commit graph, so the log is complete"
    );
    assert!(!page.has_more);
}

/// The gix half of the DESIGN:549 anti-lie clause: on the blobless fixture the
/// primary read lane is `isolated()` gix, which never fetches, so a deferred
/// blob must answer with a **typed error** — never `BlobBytes::Absent` (which
/// the port doc reserves for 「no such commit / no such path」, ports/mod.rs
/// 2808-2811; answering it for a merely-deferred blob would tell the UI the
/// file never existed there). Measured answer: `E_IO` from the header-first
/// peel (`blob header {path}`, gix.rs:1378-1416). The HEAD blob — the one the
/// checkout already carries — still reads as real bytes.
#[test]
fn blobless_gix_lane_fails_typed_and_never_answers_absent() {
    let lab = Lab::new();
    let blobless = blobless(&lab);
    let gix = GixRepo::open(&blobless).expect("gix opens a promisor repository");

    let old_hex = git_ok(&blobless, &["rev-parse", "HEAD~2"]);
    let answer = gix.read_blob_at(&RepoPath::new("b.txt").unwrap(), oid(&old_hex));
    match answer {
        Err(error) => {
            println!("PROBE GIX_BLOB_ERR={} {}", error.code, error.message_key);
            assert_eq!(
                error.code, E_IO,
                "the header-first peel fails as an IO error"
            );
        }
        Ok(BlobBytes::Absent) => {
            panic!("the gix lane answered Absent for a deferred blob — the DESIGN:549 lie class")
        }
        Ok(other) => panic!("deferred blob unexpectedly readable as {other:?}"),
    }

    // And the blob that *is* local reads intact — the error above is about
    // absence from the local store, not about the lane being broken.
    let head_hex = git_ok(&blobless, &["rev-parse", "HEAD"]);
    let bytes = gix
        .read_blob_at(&RepoPath::new("a.txt").unwrap(), oid(&head_hex))
        .expect("HEAD blob is local on a blobless clone");
    assert_eq!(bytes, BlobBytes::Bytes(b"hello\neven\n".to_vec()));
}

/// The CLI half of the same clause, which is where DESIGN 978's 「走系统 git
/// 懒加载」 lives: the CLI lane spawns system git without `GIT_NO_LAZY_FETCH`
/// (cli.rs:888 sets only `GIT_TERMINAL_PROMPT=0`), so reading the deferred blob
/// through `CliGit::read_blob_at` *lazy-fetches* it from the reachable promisor
/// and returns the real bytes — measured to leave the object in the local
/// store afterwards, which is the laziness the design names.
#[test]
fn blobless_cli_lane_lazy_loads_through_the_system_git() {
    let lab = Lab::new();
    let blobless = blobless(&lab);
    let cli = CliGit::new(&blobless);

    let old_hex = git_ok(&blobless, &["rev-parse", "HEAD~2"]);
    let bytes = cli
        .read_blob_at(&RepoPath::new("b.txt").unwrap(), oid(&old_hex))
        .expect("the system-git lane lazy-fetches from a reachable promisor");
    assert_eq!(
        bytes,
        BlobBytes::Bytes(b"deep\n".to_vec()),
        "the deferred middle version of b.txt arrives as its real bytes"
    );

    // After the lazy load the object is local: the same absence probe that the
    // fixture gate runs now passes with fetching disabled.
    let blob_hex = git_ok(&blobless, &["rev-parse", "HEAD~2:b.txt"]);
    let probe = Command::new("git")
        .current_dir(&blobless)
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["cat-file", "-e", &blob_hex])
        .output()
        .expect("spawn git");
    assert!(
        probe.status.success(),
        "the CLI read left the fetched blob in the store (oid {blob_hex})"
    );
}

/// The failure face of the same clause: with the promisor unreachable (origin
/// repointed at a path that is not a repository), neither lane may answer
/// `Absent`. Measured answers, pinned per lane:
/// * CLI: the gate's `cat-file --batch-check` dies rc 128 with git printing two
///   fatal lines in one block — `'…/NOPE.git' does not appear to be a git
///   repository` first, `could not fetch <oid> from promisor remote` last — and
///   answers `E_SOURCE_NOT_A_REPOSITORY`/"error.source_not_a_repository", because
///   ladder rule 3d keys on the first. The class is right: the remote *is* the
///   broken address here, which is why the copy behind that key names the address
///   and not the operation (`engineMessages.ts` records that `git ls-remote` and
///   `git fetch` print this same block, so it was never clone-only). The promisor
///   sentence itself still has no needle of its own — pinned as a measurement
///   below, so a future dedicated rule fails on purpose.
/// * gix: the same typed `E_IO` as with a reachable promisor — the isolated
///   lane never contacts the remote at all, so reachability is not its variable.
///
/// Re-pinned 2026-12-17 (round 119). The `E_GIT_FAILED` this test used to demand
/// was a true measurement of the state before ladder rule 3d existed (D161,
/// round 97, 2026-12-14): git's remote-refusal wording is unchanged (git
/// 2.56.0.windows.2 throughout), the added needle is what made rule 3d see this
/// block. Both sides of that claim are measured here rather than assumed — the
/// expectation below is the classifier's answer for the exact stderr git prints.
#[test]
fn blobless_unreachable_promisor_still_never_answers_absent() {
    let lab = Lab::new();
    let blobless = blobless(&lab);
    let old_hex = git_ok(&blobless, &["rev-parse", "HEAD~2"]);
    let gone = format!("{}/NOPE.git", lab.root.to_string_lossy().replace('\\', "/"));
    git_ok(&blobless, &["remote", "set-url", "origin", &gone]);

    let cli = CliGit::new(&blobless);
    let answer = cli.read_blob_at(&RepoPath::new("b.txt").unwrap(), oid(&old_hex));
    match answer {
        Err(error) => {
            println!(
                "PROBE CLI_UNREACHABLE_ERR={} {}",
                error.code, error.message_key
            );
            assert_eq!(
                error.code, E_SOURCE_NOT_A_REPOSITORY,
                "measured: rule 3d sees git's leading remote-refusal line in this block"
            );
            assert_eq!(error.message_key, "error.source_not_a_repository");
        }
        Ok(BlobBytes::Absent) => panic!("unreachable promisor answered Absent — the lie class"),
        Ok(other) => panic!("blob readable without a reachable promisor: {other:?}"),
    }

    let gix = GixRepo::open(&blobless).expect("gix opens regardless of the remote");
    let error = gix
        .read_blob_at(&RepoPath::new("b.txt").unwrap(), oid(&old_hex))
        .expect_err("the deferred blob is still not local");
    assert_eq!(error.code, E_IO);

    // The gap the *promisor sentence* still leaves, stated as a measurement
    // rather than a fix: errorscan has no rule keyed on
    // 「could not fetch … from promisor remote」 itself. Above, this block is
    // classified by git's *neighbouring* line; a future git that prints the
    // promisor verdict without that neighbour — or a transport-shaped promisor
    // failure, where the neighbour is a network line — still folds generic.
    // Isolate the sentence to pin exactly that, so adding a dedicated needle
    // later will fail this test on purpose.
    let raw = git(
        &blobless,
        &[
            "cat-file",
            "-e",
            &git_ok(&blobless, &["rev-parse", "HEAD~2:b.txt"]),
        ],
    );
    let stderr = String::from_utf8_lossy(&raw.stderr).to_string();
    println!("PROBE PROMISOR_STDERR={stderr}");
    let diagnosis = errorscan::classify(&GitFailure::new(
        raw.status.code().unwrap_or(-1),
        stderr.as_bytes(),
    ));
    assert_eq!(
        diagnosis,
        Diagnosis::SourceNotARepository,
        "measured: the real block carries rule 3d's needle, so the answer is the address card"
    );
    let isolated = stderr
        .lines()
        .find(|line| line.contains("could not fetch"))
        .expect("git printed the promisor verdict in this block")
        .to_string();
    let alone = errorscan::classify(&GitFailure::new(128, isolated.as_bytes()));
    assert!(
        matches!(alone, Diagnosis::Unknown { .. }),
        "measured: the promisor sentence alone still has no needle of its own: {alone:?}"
    );
}

/// The fsck lane's promise for partial clones (advanced.rs:2545 「absent objects
/// are expected」) measured end to end on the fixture: `git fsck
/// --connectivity-only` on the blobless clone exits 0 with an empty report —
/// git's own fsck knows the `.promisor` packs — so nothing needs the
/// `partial_clone` mitigation flag to stay silent, and the DTO says so.
/// Measured on git 2.56: because that version never sets
/// `extensions.partialClone` (the key `partial_clone_flag`, cli.rs:4782/4908,
/// reads), the DTO's `partial_clone` flag comes back **false** even on a true
/// promisor repository. The flag is therefore pinned as false *with its reason
/// recorded*: the mitigation exists for older-git promisor repositories that do
/// set the key, and a git-2.56 partial clone simply never needs it because the
/// fsck report is empty by itself.
#[test]
fn blobless_fsck_reports_no_damage_and_states_the_promisor_flag_it_can_see() {
    let lab = Lab::new();
    let blobless = blobless(&lab);
    let router = router();
    let repo_id = open(&router, &blobless);
    let fsck = router.fsck(&repo_id).expect("fsck");
    assert_eq!(
        fsck.code, 0,
        "fsck rc 0 on a blobless clone: {}",
        fsck.report
    );
    assert!(!fsck.damaged);
    assert!(
        !fsck.report.to_lowercase().contains("missing"),
        "git 2.56 fsck knows the promisor packs: {}",
        fsck.report
    );
    println!("PROBE FSCK_PARTIAL={}", fsck.partial_clone);
    assert!(
        !fsck.partial_clone,
        "git 2.56 does not set extensions.partialClone, so the engine's flag reads false"
    );
}

/// DESIGN.md 978 「bare 仓库只读打开或明确拒绝」 — the engine's answer is the
/// second arm, and it is pinned so it cannot silently drift: opening a bare
/// repository through the router fails with the dedicated
/// `E_BARE_REPOSITORY`/"error.bare_repository" (`Git2Repo::open`,
/// git2.rs:131-146), because the router builds every lane including the write
/// lane before a session exists (router.rs:1947) and that lane refuses bare
/// repositories outright. The refusal is *real* (a specific code with its own
/// message key), not a generic open failure — asserted directly on the write
/// factory too. The read lanes themselves do open the bare directory (gix
/// answers `is_shallow` there), which is what makes the router-level refusal
/// the deliberate posture rather than an accident of one broken lane.
#[test]
fn bare_repository_open_is_an_explicit_typed_refusal() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let bare = lab.at("mirror.git");
    git_ok(&lab.root, &["init", "--quiet", "--bare", "mirror.git"]);

    let router = router();
    let error = router
        .open(&bare.to_string_lossy())
        .expect_err("bare repositories are refused, not opened read-only");
    assert_eq!(error.code, E_BARE_REPOSITORY);
    assert_eq!(error.message_key, "error.bare_repository");

    // The refusal is the write lane's, minted once at the factory.
    let direct = match Git2Repo::open(&bare) {
        Ok(_) => panic!("git2 refuses bare"),
        Err(error) => error,
    };
    assert_eq!(direct.code, E_BARE_REPOSITORY);
    assert_eq!(direct.message_key, "error.bare_repository");

    // The read lane does open it — so the refusal is the router's posture,
    // not a lane that cannot read the directory.
    let gix = GixRepo::open(&bare).expect("gix reads a bare repository");
    assert!(!gix.is_shallow().expect("shallow flag on bare"));

    // The locator still *finds* it (this is the open-dialog path, which runs
    // before any lane): a bare `.git`-suffixed directory with HEAD+objects is
    // reported as the repository at this path, levels_up 0 — the refusal
    // happens at open, not at discovery.
    match discover(&bare) {
        Discovery::Repository { root, levels_up } => {
            assert_eq!(levels_up, 0);
            assert_eq!(
                root,
                std::fs::canonicalize(&bare).expect("canonical bare"),
                "the discovered root is the bare directory itself"
            );
        }
        other => panic!("the bare directory must be discovered as a repository: {other:?}"),
    }
    let _ = seed;
}

/// The linked-worktree fixture from the matrix: a `git worktree add` checkout
/// is an ordinary opening through the application lane — same HEAD as the
/// shared repository, shallow flag false, and edits there produce ordinary
/// status rows and text diffs. (`--absolute-git-dir` handles the gitfile indirection;
/// cli.rs:1495-1508 records that, and this pins it through the router.)
#[test]
fn bare_matrix_worktree_reads_through_the_application_lane() {
    let lab = Lab::new();
    let main = lab.at("main");
    seed_repo(&main);
    let worktree = lab.at("linked");
    git_ok(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "linked",
            &worktree.to_string_lossy(),
        ],
    );

    let router = router();
    let repo_id = open(&router, &worktree);
    let snapshot = router.refresh(&repo_id).expect("refresh");
    assert!(!snapshot.shallow);
    let head = snapshot.head.clone().expect("worktree has a HEAD");
    assert_eq!(
        head,
        git_ok(&main, &["rev-parse", "main"]),
        "same commit object"
    );

    write(&worktree.join("new.txt"), "from the worktree\n");
    router.refresh(&repo_id).expect("refresh after edit");
    let snapshot = router.refresh(&repo_id).expect("refresh again");
    assert!(snapshot
        .changes
        .iter()
        .any(|change| change.path == "new.txt"));
    let page = log_page(&router, &repo_id);
    assert_eq!(
        page.commits.len(),
        3,
        "the worktree shares the main history"
    );
    assert!(!page.has_more);
}

/// errorscan's shallow-family rules, pinned with the two exact stderr shapes
/// this suite measured: rule 25 (errorscan.rs:1604) turns the complete-repository
/// unshallow refusal — measured as rc 128 with
/// `fatal: --unshallow on a complete repository does not make sense` — into
/// `E_UNSHALLOW_REDUNDANT`/"fetch.unshallow_redundant". The diagnosis carries
/// **no** recovery action on purpose (errorscan.rs:488-492, 935-939): the
/// honest button for "already complete" is no button, so an unshallow-then-retry
/// recovery is deliberately not minted. Rule 「shallow update not allowed」
/// (errorscan.rs:1519) names a shallow-push refusal, and there
/// `Recovery::FetchUnshallow` *is* the right press.
/// A malformed-object stderr (`fatal: Not a valid object name <oid>`, measured
/// from `git cat-file` on this machine) lands on rule 24's
/// `object.invalid` fold — the classification a shallow-boundary user actually
/// receives when they paste a nonexistent revision.
#[test]
fn errorscan_shallow_family_rules_classify_the_measured_stderr() {
    let stderr = "fatal: --unshallow on a complete repository does not make sense\n";
    let diagnosis = errorscan::classify(&GitFailure::new(128, stderr.as_bytes()));
    assert_eq!(diagnosis, Diagnosis::UnshallowRedundant);
    assert_eq!(diagnosis.error_code(), E_UNSHALLOW_REDUNDANT);
    assert_eq!(diagnosis.message_key(), "fetch.unshallow_redundant");
    assert_eq!(
        diagnosis.recovery(),
        Recovery::NoSafeAction,
        "measured: the classifier mints no recovery for an unshallow on a
         complete repository — re-running the same fetch would be the lie"
    );

    let push = "To file:///D:/repos/emptyremote\n ! [remote rejected] HEAD -> main (shallow update not allowed)\nerror: failed to push some refs\n";
    let push_refusal =
        errorscan::push_refusal(push).expect("the shallow push refusal is recognized");
    assert_eq!(push_refusal, Diagnosis::PushShallowRejected);
    assert_eq!(push_refusal.recovery(), Recovery::FetchUnshallow);

    let bad = "fatal: Not a valid object name 01234567890123456789012345678901234567890\n";
    let diagnosis = errorscan::classify(&GitFailure::new(128, bad.as_bytes()));
    assert_eq!(diagnosis, Diagnosis::InvalidObject);
    assert_eq!(diagnosis.message_key(), "object.invalid");
}

/// The 「拉全历史」 button on an *already complete* repository reports the
/// classifier's verdict intact: `E_UNSHALLOW_REDUNDANT`/「fetch.unshallow_redundant」
/// with no safe action — not the generic 「fetch failed」 dialog this lane used to
/// answer with.
///
/// This is the lane half of the rule-25 promise. The raw ground truth is measured
/// on this exact fixture shape (a full clone of the three-commit seed): the very
/// argv the engine builds (`git fetch --prune --unshallow -- origin`) exits 128
/// with `fatal: --unshallow on a complete repository does not make sense`, and
/// `errorscan` rule 25 has named that text ever since the shallow family shipped
/// (pinned in the test above). What used to be missing was the lane: `spawn_fetch`
/// routes every non-zero fetch through `classify_fetch_error`, which answered its
/// own marker list and never consulted the ladder — so 「拉全历史」 on a complete
/// repository opened a generic fetch-failure dialog for a state that is neither a
/// failure nor fixable. `classify_fetch_error` now asks
/// `errorscan::fetch_refusal` between its auth check and its catch-all, mirroring
/// what `classify_push_error` has long done for push refusals.
///
/// The recovery is part of the verdict, not a footnote: `Recovery::NoSafeAction`
/// ("recognised, no button"). An unshallow-then-retry recovery is deliberately not
/// minted — re-running the identical fetch would claim to change something. (The
/// shallow *push* refusal 「shallow update not allowed」 really does want
/// `Recovery::FetchUnshallow`, and gets it; see the test above. Fetch and push are
/// opposite directions of the same lie avoided.)
#[test]
fn unshallow_on_complete_repository_reports_the_classifier_verdict() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let dest = lab.at("full");
    git_ok(
        &lab.root,
        &[
            "clone",
            "--quiet",
            &seed.to_string_lossy(),
            &dest.to_string_lossy(),
        ],
    );

    // Ground truth first: the raw command the engine will run.
    let raw = git(&dest, &["fetch", "--prune", "--unshallow"]);
    assert_eq!(raw.status.code(), Some(128));
    let stderr = String::from_utf8_lossy(&raw.stderr).to_string();
    assert!(stderr.contains("--unshallow on a complete repository"));

    // The classifier knows.
    let diagnosis = errorscan::classify(&GitFailure::new(128, stderr.as_bytes()));
    assert_eq!(diagnosis.error_code(), E_UNSHALLOW_REDUNDANT);

    // And the lane delivers that verdict: code, key, the raw git text as
    // context, and the recognised-but-no-button recovery.
    let mut sync = CliSync::new(&dest);
    let error = sync
        .unshallow(None)
        .expect_err("unshallow on a complete repository fails");
    assert_eq!(error.code, E_UNSHALLOW_REDUNDANT);
    assert_eq!(error.message_key, "fetch.unshallow_redundant");
    assert!(
        error
            .context
            .as_deref()
            .unwrap_or_default()
            .contains("--unshallow on a complete repository"),
        "the raw git text rides along as context: {:?}",
        error.context
    );
    assert_eq!(
        error.recovery,
        Some(Recovery::NoSafeAction),
        "recognised state, no safe action — Some(NoSafeAction) must reach the \
         dialog, not the None that means 「not recognised」"
    );
}

/// The other direction of the pair: the fetch lane's generic fold still owns
/// everything the ladder does not name. A fetch that genuinely fails — here, the
/// remote directory deleted out from under a complete clone (measured: rc 128,
/// `does not appear to be a git repository` plus `Could not read from remote
/// repository`) — keeps `E_FETCH_FAILED`/"fetch.failed" with no recovery.
///
/// That stderr is the exact shape the lane's marker lists were measured to leave
/// generic: 「Could not read from remote repository」 is *deliberately absent* from
/// `NETWORK_MARKERS` (cli.rs records why — git also prints it for a plain path
/// that does not exist), it matches no `AUTH_MARKERS` entry, and the ladder
/// answers `Unknown`, so the ladder consult cannot touch it. `recovery` stays
/// `None` — "not recognised" — which is precisely the value the pair's other test
/// pins as distinct from `Some(NoSafeAction)`.
///
/// The first arm re-pins the fix from this test's angle: the same lane, called one
/// line earlier for the state the ladder *does* name, must NOT fold into the
/// generic code. Both arms changed together with
/// `unshallow_on_complete_repository_reports_the_classifier_verdict`; the pair is
/// the contract.
#[test]
fn a_genuinely_failing_fetch_still_answers_the_generic_fetch_failure() {
    let lab = Lab::new();
    let seed = lab.at("seed");
    seed_repo(&seed);
    let dest = lab.at("full");
    git_ok(
        &lab.root,
        &[
            "clone",
            "--quiet",
            &seed.to_string_lossy(),
            &dest.to_string_lossy(),
        ],
    );

    let mut sync = CliSync::new(&dest);

    // Same lane, ladder-named state: not the generic fold.
    let redundant = sync
        .unshallow(None)
        .expect_err("unshallow on a complete repository fails");
    assert_ne!(redundant.code, E_FETCH_FAILED);
    assert_eq!(redundant.code, E_UNSHALLOW_REDUNDANT);

    // Now make the remote genuinely unreachable and fetch normally.
    std::fs::remove_dir_all(&seed).expect("seed directory is removable");
    let error = sync
        .fetch(Some("origin"))
        .expect_err("the remote no longer exists");
    assert_eq!(error.code, E_FETCH_FAILED);
    assert_eq!(error.message_key, "fetch.failed");
    assert!(
        error
            .context
            .as_deref()
            .unwrap_or_default()
            .contains("does not appear to be a git repository"),
        "the raw git text rides along as context: {:?}",
        error.context
    );
    assert_eq!(
        error.recovery, None,
        "an unrecognised transport failure has no recovery — `None` stays the \
         「not recognised」 value the three-state contract reserves for it"
    );
}
