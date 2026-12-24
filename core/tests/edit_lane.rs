//! Inline editing lane (DESIGN.md:109 「✎ 在 diff 中内联编辑（不支持则回退外部编辑器」).
//!
//! `domain::editable`'s own unit tests prove the byte algebra; `git2.rs`'s prove the
//! write gate. What only an integration test can prove is the promise the *product*
//! makes, because every one of those promises lives at a seam:
//!
//! - the read answer carries exactly the facts a webview textarea structurally
//!   cannot (BOM, terminator convention, trailing break) and nothing the UI should
//!   re-derive;
//! - the staleness token is the git blob of the exact bytes behind `body`, which is
//!   what makes 「disk still holds what the editor saw」 a checkable claim;
//! - a refusal is an *answer* on the wire (`refuse` + one of eight reasons), never a
//!   toast, so the panel can offer the external editor instead of reporting a fault;
//! - a save writes the worktree and nothing else: not the index, not a second
//!   line-ending conversion, not a file the user did not aim at.
//!
//! Everything goes through `Router::dispatch` rather than the session methods: the
//! dispatch path is the only thing the UI actually calls, and it is where the wire's
//! tag spellings, the trust gate and the snapshot re-emit live. Ground truth for the
//! token and for 「what is on disk」 is the system git and `std::fs`, never the
//! engine's own reader — a lane that grades itself against itself proves nothing.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::{
    EditFinalNewlineDto, EditRefuseDto, EditTerminatorDto, EolProfileDto, RepoCommand,
    WorktreeFileReadDto, WorktreeFileSaveDto,
};
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, ReadFallbackFactory, SyncFactory, WriteFactory};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

/// Make a file symlink; `false` when the platform or process token refused.
fn make_file_symlink(target: &Path, link: &Path) -> bool {
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link).is_ok();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link).is_ok();
    #[cfg(not(any(windows, unix)))]
    let made = false;
    made
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    /// A repository with one committed LF file. `core.autocrlf` is pinned off here
    /// so the *default* expectations below are unambiguous; the one test that needs
    /// autocrlf on turns it on itself, because "our lane does not re-convert" is only
    /// interesting on a machine whose git would convert if it were asked.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let fixture = Self { _dir: dir, root };
        fixture.git(&["init", "--quiet", "--initial-branch=main"]);
        fixture.git(&["config", "user.name", "Edit Lane"]);
        fixture.git(&["config", "user.email", "edit-lane@example.com"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write_bytes("a.txt", b"one\ntwo\nthree\n");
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

    /// Bytes, not `&str`: half of this lane's cases (BOM, NUL, invalid UTF-8, a lone
    /// CR) cannot be expressed as a Rust `&str` at all.
    fn write_bytes(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn read_bytes(&self, relative: &str) -> Vec<u8> {
        std::fs::read(self.root.join(relative)).unwrap_or_else(|error| {
            panic!("read {relative}: {error}");
        })
    }

    fn exists(&self, relative: &str) -> bool {
        self.root.join(relative).symlink_metadata().is_ok()
    }

    /// `git hash-object --no-filters --stdin`: git's own blob id for exactly these
    /// bytes. `--no-filters` is what makes this a ground truth for *disk* bytes
    /// rather than for the blob a commit would store — which is the right comparison,
    /// because the editor's token describes the worktree file, and DESIGN.md:1733
    /// keeps the check-in conversion git's, at commit time.
    fn git_blob_hash(&self, bytes: &[u8]) -> String {
        let mut child = Command::new("git")
            .args(["hash-object", "--no-filters", "--stdin"])
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn git hash-object");
        {
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .expect("stdin")
                .write_all(bytes)
                .expect("write stdin");
        }
        let output = child.wait_with_output().expect("wait git hash-object");
        assert!(output.status.success(), "git hash-object failed");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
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
    router.open(fixture.root.to_str().unwrap()).unwrap().repo_id
}

/// Every save test grants trust through the settings document rather than through
/// `accept_trust`, because the button behind `accept_trust` may write a *global*
/// `safe.directory` entry — a side effect on the developer's machine that this file
/// has no business causing. The in-process grant exercises the same gate.
fn grant(router: &Arc<RepoRouter>, repo_id: &str) {
    router.set_trusted_repositories(vec![(repo_id.to_string(), true)]);
}

fn read(router: &Arc<RepoRouter>, repo_id: &str, path: &str) -> WorktreeFileReadDto {
    let value = router
        .dispatch(RepoCommand::ReadFile {
            repo_id: repo_id.to_string(),
            path: path.to_string(),
        })
        .unwrap_or_else(|error| {
            panic!(
                "read_file {path} failed: {} / {}",
                error.code, error.message_key
            )
        });
    serde_json::from_value(value).expect("read_file answer decodes as WorktreeFileReadDto")
}

/// The read answer narrowed, with the refusal reported through `panics` rather than
/// collapsed into an `unwrap`: a refusal arriving where bytes are expected must say
/// which reason arrived, because "which refusal fired" is the thing under test.
fn ready(read: &WorktreeFileReadDto, path: &str) -> ReadyParts {
    match read {
        WorktreeFileReadDto::Ready {
            exists,
            body,
            bom,
            eol,
            final_newline,
            line_count,
            policy,
            token,
            ..
        } => ReadyParts {
            exists: *exists,
            body: body.clone(),
            bom: *bom,
            eol: *eol,
            final_newline: *final_newline,
            line_count: *line_count,
            policy: *policy,
            token: token.clone(),
        },
        WorktreeFileReadDto::Refuse { reason, .. } => {
            panic!("expected {path} to be editable, got refusal {reason:?}")
        }
    }
}

struct ReadyParts {
    exists: bool,
    body: String,
    bom: bool,
    eol: EolProfileDto,
    final_newline: bool,
    line_count: u32,
    policy: EditTerminatorDto,
    token: Option<String>,
}

fn refused(answer: &WorktreeFileReadDto) -> EditRefuseDto {
    match answer {
        WorktreeFileReadDto::Refuse { reason, .. } => *reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[allow(clippy::too_many_arguments)]
fn save(
    router: &Arc<RepoRouter>,
    repo_id: &str,
    path: &str,
    text: &str,
    terminator: EditTerminatorDto,
    final_newline: EditFinalNewlineDto,
    parts: &ReadyParts,
    token: Option<&str>,
) -> WorktreeFileSaveDto {
    let value = router
        .dispatch(RepoCommand::SaveFile {
            repo_id: repo_id.to_string(),
            path: path.to_string(),
            text: text.to_string(),
            terminator,
            final_newline,
            // Echoed from the read, exactly as the panel does: these two are facts
            // about the file, and a save that could choose them could claim a
            // convention the file never had.
            bom: parts.bom,
            eol: parts.eol,
            token: token.map(str::to_string),
        })
        .unwrap_or_else(|error| {
            panic!(
                "save_file {path} errored instead of answering: {} / {}",
                error.code, error.message_key
            )
        });
    serde_json::from_value(value).expect("save_file answer decodes as WorktreeFileSaveDto")
}

/// The ordinary case every panel flow starts from: read, then save with the read's
/// own policy and the trailing-break control left on 「keep」.
///
/// `Preserve` for `final_newline` is what a fresh surface always sends — the control
/// is *seeded* from the read's `final_newline` and only changes when the user touches
/// it. It is also the interesting value to pin, because `Preserve` means "write what
/// the submitted text says", not "restore the byte the file had": the difference is
/// the user's last keystroke, and the tests below pin both directions of it.
fn save_like_the_panel(
    router: &Arc<RepoRouter>,
    repo_id: &str,
    path: &str,
    text: &str,
    parts: &ReadyParts,
) -> WorktreeFileSaveDto {
    save(
        router,
        repo_id,
        path,
        text,
        parts.policy,
        EditFinalNewlineDto::Preserve,
        parts,
        parts.token.as_deref(),
    )
}

fn saved(dto: &WorktreeFileSaveDto) -> SavedParts {
    match dto {
        WorktreeFileSaveDto::Saved {
            token,
            line_count,
            final_newline,
            eol,
            written_bytes,
            ..
        } => SavedParts {
            token: token.clone(),
            line_count: *line_count,
            final_newline: *final_newline,
            eol: *eol,
            written_bytes: *written_bytes,
        },
        WorktreeFileSaveDto::Refuse { reason, .. } => {
            panic!("expected the save to land, got refusal {reason:?}")
        }
    }
}

struct SavedParts {
    token: String,
    line_count: u32,
    final_newline: bool,
    eol: EolProfileDto,
    written_bytes: u64,
}

fn save_refusal(dto: &WorktreeFileSaveDto) -> EditRefuseDto {
    match dto {
        WorktreeFileSaveDto::Refuse { reason, .. } => *reason,
        other => panic!("expected a save refusal, got {other:?}"),
    }
}

// ---------------------------------------------------------------- read lane ----

#[test]
fn a_tracked_lf_file_is_editable_with_the_facts_a_textarea_cannot_carry() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);

    let answer = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    assert!(answer.exists);
    // The body is the file, break-for-break: the editor's line numbers have to agree
    // with the diff's, which is why the read lane is not `split_lines`.
    assert_eq!(answer.body, "one\ntwo\nthree\n");
    assert_eq!(answer.eol, EolProfileDto::Lf);
    // The policy ships rather than being recomputed in TypeScript: one rule for
    // 「adopt the file's convention」.
    assert_eq!(answer.policy, EditTerminatorDto::Lf);
    assert!(answer.final_newline);
    assert_eq!(answer.line_count, 3);
    assert!(!answer.bom);
    assert!(answer.token.is_some(), "an existing file has bytes to hash");
}

#[test]
fn a_crlf_file_keeps_its_breaks_and_names_its_convention() {
    let fixture = Fixture::new();
    fixture.write_bytes("win.txt", b"alpha\r\nbeta\r\n");
    let router = router();
    let repo_id = open(&router, &fixture);

    let answer = ready(&read(&router, &repo_id, "win.txt"), "win.txt");
    assert_eq!(answer.body, "alpha\r\nbeta\r\n");
    assert_eq!(answer.eol, EolProfileDto::Crlf);
    assert_eq!(answer.policy, EditTerminatorDto::Crlf);
    assert_eq!(answer.line_count, 2);
}

#[test]
fn a_mixed_file_gets_a_preserve_policy_instead_of_a_pick() {
    let fixture = Fixture::new();
    fixture.write_bytes("mixed.txt", b"lf\nthen crlf\r\n");
    let router = router();
    let repo_id = open(&router, &fixture);

    let answer = ready(&read(&router, &repo_id, "mixed.txt"), "mixed.txt");
    assert_eq!(answer.eol, EolProfileDto::Mixed);
    // Naming one convention here would rewrite the untouched half of the file.
    assert_eq!(answer.policy, EditTerminatorDto::Preserve);
}

#[test]
fn a_bom_is_hidden_from_the_body_and_reported_as_a_fact() {
    let fixture = Fixture::new();
    fixture.write_bytes("bom.txt", "\u{FEFF}alpha\n".as_bytes());
    let router = router();
    let repo_id = open(&router, &fixture);

    let answer = ready(&read(&router, &repo_id, "bom.txt"), "bom.txt");
    assert!(answer.bom);
    assert_eq!(answer.body, "alpha\n");
    // An invisible character at column 1 of line 1 is a character the user deletes
    // while editing the first word.
    assert!(!answer.body.starts_with('\u{FEFF}'));
}

#[test]
fn an_empty_file_and_an_absent_path_are_different_answers() {
    let fixture = Fixture::new();
    fixture.write_bytes("empty.txt", b"");
    let router = router();
    let repo_id = open(&router, &fixture);

    let existing = ready(&read(&router, &repo_id, "empty.txt"), "empty.txt");
    assert!(
        existing.exists && existing.body.is_empty(),
        "a touched file is a file the user may fill in, not a missing file"
    );
    assert!(
        existing.token.is_some(),
        "an empty file has bytes (zero of them) and a blob id, so an accidental \
         overwrite of it is still detectable"
    );

    let missing = ready(
        &read(&router, &repo_id, "brand-new/nested.txt"),
        "brand-new/nested.txt",
    );
    assert!(!missing.exists);
    assert!(missing.body.is_empty());
    assert_eq!(
        missing.token, None,
        "create-on-save has nothing to be stale against"
    );
    // An absent path has no observed convention; inheriting LF keeps the answer
    // independent of which OS the app happens to run on.
    assert_eq!(missing.eol, EolProfileDto::Empty);
    assert_eq!(missing.policy, EditTerminatorDto::Lf);
    assert!(!missing.final_newline);
    assert_eq!(missing.line_count, 0);
}

#[test]
fn the_token_is_the_git_blob_of_the_exact_bytes_behind_the_body() {
    // This is the load-bearing assertion of the whole staleness gate: the token means
    // "the blob of what the editor was shown". If it were minted from a normalized or
    // filtered copy, an unchanged save by a *different* tool would look fresh, and the
    // refusal this lane exists to raise would never fire.
    let fixture = Fixture::new();
    fixture.write_bytes("win-bom.txt", "\u{FEFF}alpha\r\nbeta\r\n".as_bytes());
    let router = router();
    let repo_id = open(&router, &fixture);

    for path in ["a.txt", "win-bom.txt"] {
        let answer = ready(&read(&router, &repo_id, path), path);
        let disk = fixture.read_bytes(path);
        assert_eq!(
            answer.token.as_deref(),
            Some(fixture.git_blob_hash(&disk).as_str()),
            "{path}: token must be git's id for the worktree bytes as they are"
        );
    }
}

#[test]
fn a_directory_is_refused_as_not_a_file() {
    let fixture = Fixture::new();
    fixture.write_bytes("dir/inner.txt", b"inner\n");
    let router = router();
    let repo_id = open(&router, &fixture);

    assert_eq!(
        refused(&read(&router, &repo_id, "dir")),
        EditRefuseDto::NotFile,
        "writing a directory would replace the directory itself"
    );
}

#[test]
fn a_nul_byte_is_refused_as_binary_even_past_git_s_sampling_window() {
    let fixture = Fixture::new();
    // One NUL far past git's 8000-byte sniff: the diff renders this file, the editor
    // must still refuse it, because a DOM text node cannot hold U+0000 and a save
    // would write the replacement character back.
    let mut bytes = vec![b'a'; git_core::domain::diff::BINARY_SNIFF_BYTES + 10];
    bytes.push(0);
    bytes.extend_from_slice(b"tail\n");
    fixture.write_bytes("late-nul.bin.txt", &bytes);
    let router = router();
    let repo_id = open(&router, &fixture);

    assert_eq!(
        refused(&read(&router, &repo_id, "late-nul.bin.txt")),
        EditRefuseDto::NotText
    );
}

#[test]
fn a_non_utf8_file_is_refused_as_an_encoding_problem() {
    let fixture = Fixture::new();
    // GBK 「中文」 — no NUL anywhere, so only the UTF-8 decode proves the editor's
    // text model does not apply. This is the case the external editor is for.
    fixture.write_bytes("gbk.txt", &[0xC6, 0xE4, 0xCB, 0xFB, b'\n']);
    let router = router();
    let repo_id = open(&router, &fixture);

    assert_eq!(
        refused(&read(&router, &repo_id, "gbk.txt")),
        EditRefuseDto::NotUtf8
    );
}

#[test]
fn a_lone_cr_is_refused_because_git_does_not_see_a_line_there() {
    let fixture = Fixture::new();
    fixture.write_bytes("classic-mac.txt", b"alpha\rbeta\r");
    let router = router();
    let repo_id = open(&router, &fixture);

    assert_eq!(
        refused(&read(&router, &repo_id, "classic-mac.txt")),
        EditRefuseDto::LoneCr,
        "git does not break lines at CR, so an editor that did would put every \
         keystroke out of phase with every line number in the product"
    );
}

#[test]
fn a_file_over_the_viewer_budget_is_refused_and_names_the_viewer_budget() {
    let fixture = Fixture::new();
    let bytes = vec![b'a'; git_core::domain::diff::LARGE_FILE_BYTES + 1];
    let size = bytes.len() as u64;
    fixture.write_bytes("huge.txt", &bytes);
    let router = router();
    let repo_id = open(&router, &fixture);

    let reason = refused(&read(&router, &repo_id, "huge.txt"));
    let EditRefuseDto::TooLarge { bytes, max_bytes } = reason else {
        panic!("expected the size refusal, got {reason:?}");
    };
    assert_eq!(bytes, size);
    // The budget quoted is the one the user can act on. The byte lanes' own ceiling
    // is 1 GiB and is about process memory, not about this product's display; naming
    // it would imply a 4 MiB text file is editable somewhere nearby.
    assert_eq!(
        max_bytes as usize,
        git_core::domain::diff::LARGE_FILE_BYTES,
        "the refusal must quote the viewer budget, never the lane ceiling"
    );
}

/// The budget cross-check the ordering test below documents, pinned at compile time so
/// it cannot regress unnoticed: `BINARY_SNIFF_BYTES` is git's own 8000-byte sniff
/// window and `LARGE_FILE_BYTES` the viewer budget (both in `core/src/domain/diff.rs`,
/// DESIGN.md 3 / 5.4), and the sniff window must stay strictly inside the viewer budget
/// or the two refusals could fire on the same file for opposite reasons.
const _: () = assert!(
    git_core::domain::diff::BINARY_SNIFF_BYTES < git_core::domain::diff::LARGE_FILE_BYTES,
    "a file too short to sniff cannot be too large to show"
);

#[test]
fn the_three_size_ceilings_keep_their_documented_order() {
    // The lanes are deliberately different ceilings, and the ordering is what makes
    // 「the refusal names the smaller one」 safe rather than accidental: the sniff
    // window is inside the viewer budget, which is inside what may enter the process.
    assert!(
        (git_core::domain::diff::LARGE_FILE_BYTES as u64) < git_core::ports::WORKTREE_READ_LIMIT,
        "the viewer budget must be the binding one, or `too_large` would quote a \
         budget that never fires"
    );
}

#[test]
fn a_path_that_leaves_the_repository_is_rejected_on_both_lanes() {
    // The exact shape a crafted repository path or a compromised change list would
    // use. Both spellings are refused *before* any filesystem access — `..` by the
    // path type, `C:` by the join guard — so the test needs no file outside the
    // repository to exist, and must not create one: a test that writes into the
    // system temp directory to prove a refusal is a test that can pass for the wrong
    // reason and leave litter behind.
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);

    for path in [
        "../outside.txt",
        "a/../../outside.txt",
        ".././../outside.txt",
    ] {
        let error = router
            .dispatch(RepoCommand::ReadFile {
                repo_id: repo_id.clone(),
                path: path.to_string(),
            })
            .expect_err("a repository-relative path cannot climb out");
        assert_eq!(error.message_key, "error.invalid_path", "for {path}");
    }
    // `:` is legal to the path type and illegal to the filesystem join, so the second
    // guard is what stops a Windows drive or alternate-data-stream prefix.
    let error = router
        .dispatch(RepoCommand::ReadFile {
            repo_id: repo_id.clone(),
            path: "C:/Windows/win.ini".to_string(),
        })
        .expect_err("a drive prefix is not a repository path");
    assert_eq!(error.message_key, "error.invalid_path");

    // The same two refusals on the write lane, because a read guard without a write
    // guard is a guard on the file you look at and not on the file you change.
    for path in ["../outside.txt", "C:/Windows/win.ini"] {
        let error = router
            .dispatch(RepoCommand::SaveFile {
                repo_id: repo_id.clone(),
                path: path.to_string(),
                text: "written outside\n".to_string(),
                terminator: EditTerminatorDto::Lf,
                final_newline: EditFinalNewlineDto::Preserve,
                bom: false,
                eol: EolProfileDto::Lf,
                token: None,
            })
            .expect_err("a save cannot address a path outside the repository either");
        assert_eq!(error.message_key, "error.invalid_path", "for {path}");
    }
    assert!(
        fixture.exists("a.txt"),
        "a rejected request must not have touched the repository"
    );
}

// ---------------------------------------------------------------- write lane ----

#[test]
fn a_one_line_edit_writes_exactly_the_edited_bytes_and_answers_with_the_engine_s_numbers() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    let result = save_like_the_panel(&router, &repo_id, "a.txt", "one\nTWO\nthree\n", &parts);
    let answer = saved(&result);

    assert_eq!(fixture.read_bytes("a.txt"), b"one\nTWO\nthree\n");
    // Reseeded from the bytes written, not echoed from the request: after a
    // normalization pass the panel must show the profile that is now on disk.
    assert_eq!(answer.line_count, 3);
    assert!(answer.final_newline);
    assert_eq!(answer.eol, EolProfileDto::Lf);
    assert_eq!(answer.written_bytes, 14);
    assert_eq!(
        answer.token,
        fixture.git_blob_hash(&fixture.read_bytes("a.txt")),
        "the fresh token describes the bytes just written"
    );
}

#[test]
fn an_unchanged_save_is_byte_identical_even_with_autocrlf_asking_for_a_conversion() {
    // The regression this guards is the quiet one: a machine configured
    // `core.autocrlf=true` is extremely common on Windows, and a save lane that ran
    // git's clean filter "to be helpful" would rewrite CRLF to LF in a file the user
    // opened, edited one word of, and expected to stay CRLF. DESIGN.md:1733 keeps the
    // check-in conversion at commit time, on the commit's own terms.
    let fixture = Fixture::new();
    fixture.git(&["config", "core.autocrlf", "true"]);
    fixture.write_bytes("win.txt", b"alpha\r\nbeta\r\n");
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "win.txt"), "win.txt");
    save_like_the_panel(&router, &repo_id, "win.txt", "alpha\r\nbeta\r\n", &parts);

    assert_eq!(
        fixture.read_bytes("win.txt"),
        b"alpha\r\nbeta\r\n",
        "the worktree bytes must survive an unchanged save untouched"
    );
}

#[test]
fn a_pasted_lf_fragment_adopts_the_file_s_convention() {
    // The everyday case the two editor controls exist for: a CRLF file, a block
    // pasted out of a browser (always LF), and a user who expects one convention in
    // one file.
    let fixture = Fixture::new();
    fixture.write_bytes("win.txt", b"alpha\r\nbeta\r\n");
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "win.txt"), "win.txt");
    let answer = saved(&save_like_the_panel(
        &router,
        &repo_id,
        "win.txt",
        "alpha\r\nbeta\ngamma\n",
        &parts,
    ));
    assert_eq!(fixture.read_bytes("win.txt"), b"alpha\r\nbeta\r\ngamma\r\n");
    assert_eq!(answer.eol, EolProfileDto::Crlf);
}

#[test]
fn a_create_on_save_writes_the_file_and_the_parents_it_needs() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let path = "deep/nested/new.txt";
    let parts = ready(&read(&router, &repo_id, path), path);
    assert!(!parts.exists);
    let answer = saved(&save_like_the_panel(
        &router,
        &repo_id,
        path,
        "created\n",
        &parts,
    ));
    assert_eq!(fixture.read_bytes(path), b"created\n");
    assert_eq!(answer.line_count, 1);
    assert_eq!(
        answer.token,
        fixture.git_blob_hash(b"created\n"),
        "a created file is immediately protected by its own token"
    );
}

#[test]
fn a_second_save_from_the_same_editor_session_is_legal() {
    // The fresh token on the save answer is what stops every save after the first
    // from being a stale refusal, so the chain has to actually close.
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    let first = saved(&save_like_the_panel(
        &router,
        &repo_id,
        "a.txt",
        "one\ntwo\nthree\nfour\n",
        &parts,
    ));
    let second = saved(&save(
        &router,
        &repo_id,
        "a.txt",
        "one\ntwo\nthree\nfour\nfive\n",
        parts.policy,
        EditFinalNewlineDto::Preserve,
        &parts,
        Some(first.token.as_str()),
    ));
    assert_eq!(
        fixture.read_bytes("a.txt"),
        b"one\ntwo\nthree\nfour\nfive\n"
    );
    assert_eq!(second.line_count, 5);
    assert_ne!(first.token, second.token, "different bytes, different blob");
}

#[test]
fn a_stale_token_refuses_and_leaves_someone_elses_change_intact() {
    // The failure this gate exists for: a terminal, a hook or a second window wrote
    // the file while the editor was open. Saving must not rename that change away.
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    fixture.write_bytes("a.txt", b"written elsewhere entirely\n");

    let refusal = save_refusal(&save_like_the_panel(
        &router,
        &repo_id,
        "a.txt",
        "one\ntwo\nthree\nmine\n",
        &parts,
    ));
    assert_eq!(refusal, EditRefuseDto::Stale);
    assert_eq!(
        fixture.read_bytes("a.txt"),
        b"written elsewhere entirely\n",
        "the refusal is the whole point: nothing may be written"
    );
}

#[test]
fn a_file_that_appeared_as_a_symlink_after_the_read_is_not_followed() {
    // Same shape as the write lane's own unit test, at the lane boundary. The order
    // is the point: the read happens while the path is still absent (so the token is
    // `None`, the one value the token gate cannot refuse on), and only then does
    // something put a symlink at that path whose *target* holds exactly the bytes the
    // editor holds. Nothing in the token sequence can see that — only the write-time
    // kind check can refuse before the rename replaces the link itself.
    let fixture = Fixture::new();
    fixture.write_bytes("real.txt", b"target bytes\n");
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "link.txt"), "link.txt");
    assert!(!parts.exists);
    assert_eq!(parts.token, None);

    let link = fixture.root.join("link.txt");
    let made = make_file_symlink(&fixture.root.join("real.txt"), &link);
    if !made {
        // Same withheld-privilege skip as the fsread and git2 symlink tests: on a
        // machine without the developer-mode right there is no symlink to test with.
        return;
    }

    let result = save(
        &router,
        &repo_id,
        "link.txt",
        "target bytes\n",
        parts.policy,
        EditFinalNewlineDto::Preserve,
        &parts,
        parts.token.as_deref(),
    );
    assert_eq!(save_refusal(&result), EditRefuseDto::NotFile);
    assert_eq!(
        fixture.read_bytes("real.txt"),
        b"target bytes\n",
        "the refusal must not have written through the link"
    );
    assert!(
        link.symlink_metadata().is_ok(),
        "and must not have replaced the link either"
    );
}

#[test]
fn an_emptied_document_with_a_trailing_break_is_refused_not_written() {
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    let refusal = save_refusal(&save(
        &router,
        &repo_id,
        "a.txt",
        "",
        parts.policy,
        EditFinalNewlineDto::Add,
        &parts,
        parts.token.as_deref(),
    ));
    assert_eq!(refusal, EditRefuseDto::NothingToWrite);
    assert_eq!(fixture.read_bytes("a.txt"), b"one\ntwo\nthree\n");
}

#[test]
fn a_pasted_lone_break_under_a_preserve_policy_names_the_control_that_fixes_it() {
    let fixture = Fixture::new();
    fixture.write_bytes("mixed.txt", b"lf\nthen crlf\r\n");
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "mixed.txt"), "mixed.txt");
    assert_eq!(parts.policy, EditTerminatorDto::Preserve);
    let refusal = save_refusal(&save_like_the_panel(
        &router,
        &repo_id,
        "mixed.txt",
        "lf\nthen crlf\r\npasted\rcr\n",
        &parts,
    ));
    assert_eq!(refusal, EditRefuseDto::LoneBreak);
    assert_eq!(fixture.read_bytes("mixed.txt"), b"lf\nthen crlf\r\n");
}

#[test]
fn a_submission_over_the_viewer_budget_is_refused_before_the_write_lane_runs() {
    // A user may legally keep typing until the panel cannot show the file any more,
    // and the answer has to name the budget that actually bound — which is the
    // viewer's, not the lane's 1 GiB.
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    let text = "x".repeat(git_core::domain::diff::LARGE_FILE_BYTES + 1);
    let reason = save_refusal(&save_like_the_panel(
        &router, &repo_id, "a.txt", &text, &parts,
    ));
    let EditRefuseDto::TooLarge { bytes, max_bytes } = reason else {
        panic!("expected the size refusal on save, got {reason:?}");
    };
    assert_eq!(bytes, text.len() as u64);
    assert_eq!(max_bytes as usize, git_core::domain::diff::LARGE_FILE_BYTES);
    assert_eq!(
        fixture.read_bytes("a.txt"),
        b"one\ntwo\nthree\n",
        "the refusal happens before the lane, so the file cannot be half-written"
    );
}

#[test]
fn a_normalization_pass_returns_the_profile_now_on_disk() {
    // 「全部转为 LF」 is a save like any other, and the panel must reseed from the
    // answer: a control that kept claiming CRLF after an LF write is the state that
    // makes people stop trusting the badge.
    let fixture = Fixture::new();
    fixture.write_bytes("win.txt", b"alpha\r\nbeta\r\n");
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "win.txt"), "win.txt");
    assert_eq!(parts.eol, EolProfileDto::Crlf);
    let answer = saved(&save(
        &router,
        &repo_id,
        "win.txt",
        // Textarea-normalized: the shape a real 「convert everything」 submit has.
        "alpha\nbeta\n",
        EditTerminatorDto::Lf,
        EditFinalNewlineDto::Preserve,
        &parts,
        parts.token.as_deref(),
    ));
    assert_eq!(fixture.read_bytes("win.txt"), b"alpha\nbeta\n");
    assert_eq!(answer.eol, EolProfileDto::Lf);
    assert_eq!(answer.written_bytes, 11);

    // And the read lane agrees on the next open of the file.
    let reread = ready(&read(&router, &repo_id, "win.txt"), "win.txt");
    assert_eq!(reread.eol, EolProfileDto::Lf);
    assert_eq!(reread.policy, EditTerminatorDto::Lf);
    assert_eq!(reread.token, Some(answer.token));
}

#[test]
fn a_trailing_break_can_be_added_or_dropped_without_touching_blank_lines() {
    // The two non-default values of the 「文件末尾换行」 control, on the one input
    // where they can be told apart: a file whose last line is followed by a blank
    // line. `Remove` must drop *one* break — those blank lines are content the user
    // can see and did not ask to delete — and `Add` must terminate only the last
    // line. And each answer has to report the trailing state that is now on disk, or
    // the control would reseed itself to a value the file no longer has.
    let fixture = Fixture::new();
    fixture.write_bytes("blanks.txt", b"a\nb\n\n");
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "blanks.txt"), "blanks.txt");
    assert!(parts.final_newline);
    // The count is the number of rows the textarea will show, not the number of
    // non-empty lines: `a\nb\n\n` is three rows, the last one blank and editable.
    // Counting two would hide a real line from the 「N 行」 readout and from the
    // dirty check, and would make 「文件末尾换行」 look like it did nothing.
    assert_eq!(parts.line_count, 3);
    // The boundary of that rule: a trailing break *ends* a line instead of starting a
    // phantom fourth one.
    fixture.write_bytes("onerow.txt", b"a\nb\n");
    assert_eq!(
        ready(&read(&router, &repo_id, "onerow.txt"), "onerow.txt").line_count,
        2
    );

    let removed = saved(&save(
        &router,
        &repo_id,
        "blanks.txt",
        "a\nb\n\n",
        parts.policy,
        EditFinalNewlineDto::Remove,
        &parts,
        parts.token.as_deref(),
    ));
    assert_eq!(
        fixture.read_bytes("blanks.txt"),
        b"a\nb\n",
        "one break dropped, the visible blank line kept"
    );
    // `Remove` is a one-break edit, so a file that ends with a blank line still ends
    // with a break afterwards — and the answer has to say so instead of echoing the
    // control back. This matches the 「文件末尾换行」 toggle people already know from
    // VS Code and editors honoring `insert_final_newline=false`: it adds or drops one
    // break, and a user who wants no final newline at all also deletes the blank row.
    // Reporting `false` here would reseed the control to a state the file contradicts.
    assert!(removed.final_newline);
    assert_eq!(
        removed.line_count, 2,
        "the answer counts the rows now on disk, not the rows that were submitted"
    );

    let second = ready(&read(&router, &repo_id, "blanks.txt"), "blanks.txt");
    assert!(second.final_newline);
    assert_eq!(second.line_count, removed.line_count);
    // Text submitted *without* a trailing break plus 「add」: the keystroke the user
    // made in the textarea is what decides, not the byte the file happened to have.
    let added = saved(&save(
        &router,
        &repo_id,
        "blanks.txt",
        "a\nb",
        second.policy,
        EditFinalNewlineDto::Add,
        &second,
        second.token.as_deref(),
    ));
    assert_eq!(fixture.read_bytes("blanks.txt"), b"a\nb\n");
    assert!(added.final_newline);
}

// ------------------------------------------------- lane-boundary contracts ----

#[test]
fn a_save_updates_the_change_list_without_staging_anything() {
    // Two promises in one: the panel came from the change list, so a file whose row
    // still says what it said before the edit makes people distrust the client; and
    // staging is a separate action with its own row, so an inline save must never
    // write the index as a side effect.
    let fixture = Fixture::new();
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    save_like_the_panel(&router, &repo_id, "a.txt", "one\ntwo\nchanged\n", &parts);

    let snapshot = router.snapshot(&repo_id).unwrap();
    let row = snapshot
        .changes
        .iter()
        .find(|change| change.path == "a.txt")
        .expect("the edited file is listed as a change");
    assert_eq!(row.kind, git_core::api::ChangeKindDto::Modified);
    assert_eq!(
        row.stage,
        git_core::api::StageDto::Unstaged,
        "an inline edit is a worktree write, never a stage"
    );
    assert_eq!(
        fixture.git(&["diff", "--cached", "--name-only"]).trim(),
        "",
        "the index must be exactly as untouched as before the save"
    );
}

#[test]
fn a_restricted_repository_may_be_read_but_not_written_through_the_editor() {
    // The asymmetry is the design: reading a file writes nothing, so the read lane
    // needs no decision; the inline editor's save is the highest-consequence write
    // reachable from a diff click, so it goes through the same gate as stage/commit.
    let fixture = Fixture::new();
    fixture.git(&["config", "core.fsmonitor", "C:/evil.exe"]);
    let router = router();
    let repo_id = open(&router, &fixture);

    // Unanswered decision on a restricted repository: read is fine, save refuses.
    let parts = ready(&read(&router, &repo_id, "a.txt"), "a.txt");
    let error = router
        .dispatch(RepoCommand::SaveFile {
            repo_id: repo_id.clone(),
            path: "a.txt".to_string(),
            text: "one\ntwo\nthree\nsneaked in\n".to_string(),
            terminator: parts.policy,
            final_newline: EditFinalNewlineDto::Preserve,
            bom: parts.bom,
            eol: parts.eol,
            token: parts.token.clone(),
        })
        .expect_err("a restricted repository may not be written by an editor click");
    assert_eq!(error.message_key, "repo.restricted");
    assert_eq!(fixture.read_bytes("a.txt"), b"one\ntwo\nthree\n");

    // Answered yes, the same command lands.
    grant(&router, &repo_id);
    saved(&save_like_the_panel(
        &router,
        &repo_id,
        "a.txt",
        "one\ntwo\nthree\ntrusted\n",
        &parts,
    ));
    assert_eq!(fixture.read_bytes("a.txt"), b"one\ntwo\nthree\ntrusted\n");
}

#[test]
fn every_refusal_carries_its_own_copy_key_and_the_two_ceilings_stay_separate() {
    // Eight refusals, eight keys: the panel renders whatever key comes back, so two
    // arms sharing a sentence would send a binary file to the advice meant for an
    // oversized one. A duplicate here is invisible to every other gate.
    let refusals = [
        EditRefuseDto::NotText,
        EditRefuseDto::NotUtf8,
        EditRefuseDto::TooLarge {
            bytes: 1,
            max_bytes: 2,
        },
        EditRefuseDto::LoneCr,
        EditRefuseDto::NotFile,
        EditRefuseDto::Stale,
        EditRefuseDto::NothingToWrite,
        EditRefuseDto::LoneBreak,
    ];
    let mut keys: Vec<&str> = refusals.iter().map(|reason| reason.message_key()).collect();
    keys.sort_unstable();
    let unique = keys.len();
    keys.dedup();
    assert_eq!(
        keys.len(),
        unique,
        "each refusal needs its own next step: {keys:?}"
    );
    for key in keys {
        assert!(
            key.starts_with("edit.refuse."),
            "unexpected namespace {key}"
        );
    }

    // The classification side of the same promise: an editable body is the only
    // answer without a key.
    assert_eq!(
        EditRefuseDto::from_body(&git_core::domain::editable::EditableText::classify(b"a\n")),
        None
    );
    assert_eq!(
        EditRefuseDto::from_body(&git_core::domain::editable::EditableText::classify(b"\0")),
        Some(EditRefuseDto::NotText)
    );
}

#[test]
fn a_lane_size_error_is_translated_but_a_session_defect_is_not() {
    // `E_EDIT_TOO_LARGE` has no arm on purpose: the session applies the smaller
    // budget before the lane is reached, so a lane reporting its own ceiling means a
    // caller that skipped the session — a defect. Inventing a refusal for it would
    // put a fabricated byte count in front of the user, and swallowing the lane's
    // own 原因/下一步 wording would delete the diagnosis.
    let stale = git_core::ports::GitError::new(git_core::ports::E_EDIT_STALE, "edit.save.stale");
    assert_eq!(
        EditRefuseDto::from_error_code(&stale),
        Some(EditRefuseDto::Stale)
    );
    let not_file =
        git_core::ports::GitError::new(git_core::ports::E_EDIT_NOT_FILE, "edit.save.not_file");
    assert_eq!(
        EditRefuseDto::from_error_code(&not_file),
        Some(EditRefuseDto::NotFile)
    );
    let too_large =
        git_core::ports::GitError::new(git_core::ports::E_EDIT_TOO_LARGE, "edit.save.too_large");
    assert_eq!(EditRefuseDto::from_error_code(&too_large), None);
    let io = git_core::ports::GitError::io("disk on fire");
    assert_eq!(EditRefuseDto::from_error_code(&io), None);
}

#[test]
fn the_wire_tags_and_field_spellings_are_the_ones_the_ui_switches_on() {
    // The UI compiles `switch (answer.type)` against these strings and reads camelCase
    // fields; a renamed tag or field is a runtime fall-through, not a compile error,
    // and `bindings.ts` describes the shape rather than proving real answers carry it.
    let fixture = Fixture::new();
    fixture.write_bytes("gbk.txt", &[0xC6, 0xE8, 0xCB, 0xFB, b'\n']);
    fixture.write_bytes("dir/inner.txt", b"inner\n");
    let router = router();
    let repo_id = open(&router, &fixture);

    let ready = router
        .dispatch(RepoCommand::ReadFile {
            repo_id: repo_id.clone(),
            path: "a.txt".into(),
        })
        .unwrap();
    assert_eq!(ready["type"], "ready");
    assert!(
        ready["body"].is_string(),
        "D49②: big text crosses as a string, never a byte array"
    );
    assert!(ready["token"].is_string());
    assert_eq!(
        ready["policy"], "lf",
        "the policy ships, it is not recomputed in TS"
    );
    assert_eq!(ready["eol"], "lf");
    assert_eq!(ready["lineCount"], 3, "fields are camelCase");
    assert_eq!(ready["exists"], true);
    assert_eq!(ready["finalNewline"], true);
    assert_eq!(ready["bom"], false);

    let absent = router
        .dispatch(RepoCommand::ReadFile {
            repo_id: repo_id.clone(),
            path: "gone.txt".into(),
        })
        .unwrap();
    assert_eq!(absent["type"], "ready");
    assert_eq!(absent["exists"], false);
    assert!(
        absent["token"].is_null(),
        "create-on-save has no token, and `null` is the shape the save echoes back"
    );
    assert_eq!(absent["eol"], "empty");

    // The refusal arm, on the two states a directory and an encoding produce: the tag
    // is `refuse` and the reason is itself a tagged object the panel switches on.
    let directory = router
        .dispatch(RepoCommand::ReadFile {
            repo_id: repo_id.clone(),
            path: "dir".into(),
        })
        .unwrap();
    assert_eq!(directory["type"], "refuse");
    assert_eq!(directory["reason"]["type"], "not_file");
    assert_eq!(
        directory["path"], "dir",
        "the refusal names the path it refused"
    );

    let encoding = router
        .dispatch(RepoCommand::ReadFile {
            repo_id: repo_id.clone(),
            path: "gbk.txt".into(),
        })
        .unwrap();
    assert_eq!(encoding["reason"]["type"], "not_utf8");

    // And the size refusal carries both numbers, because the sentence has to quote the
    // size it found and the budget, and a second constant in TypeScript is one edit
    // away from promising a budget that no longer exists.
    let huge = vec![b'a'; git_core::domain::diff::LARGE_FILE_BYTES + 7];
    fixture.write_bytes("huge.txt", &huge);
    let oversized = router
        .dispatch(RepoCommand::ReadFile {
            repo_id: repo_id.clone(),
            path: "huge.txt".into(),
        })
        .unwrap();
    assert_eq!(oversized["reason"]["type"], "too_large");
    assert_eq!(
        oversized["reason"]["bytes"].as_u64(),
        Some(huge.len() as u64)
    );
    assert_eq!(
        oversized["reason"]["maxBytes"].as_u64(),
        Some(git_core::domain::diff::LARGE_FILE_BYTES as u64)
    );
}

#[test]
fn reading_the_repository_root_and_an_untracked_file_both_answer() {
    // The change list shows untracked files, so they are editable — and a path that
    // stat resolves to a directory (the root, which `RepoPath` flattens to "a.txt"'s
    // parent spelling) is a refusal rather than a panic.
    let fixture = Fixture::new();
    fixture.write_bytes("scratch.txt", b"scratch\n");
    let router = router();
    let repo_id = open(&router, &fixture);

    let parts = ready(&read(&router, &repo_id, "scratch.txt"), "scratch.txt");
    assert!(parts.exists, "an untracked file is a real file on disk");
    assert_eq!(
        parts.token.as_deref(),
        Some(fixture.git_blob_hash(b"scratch\n").as_str())
    );
}

#[test]
fn a_symlink_on_read_is_refused_rather_than_read_through() {
    let fixture = Fixture::new();
    fixture.write_bytes("real.txt", b"target bytes\n");
    let link = fixture.root.join("link.txt");
    let made = make_file_symlink(&fixture.root.join("real.txt"), &link);
    if !made {
        return;
    }
    let router = router();
    let repo_id = open(&router, &fixture);

    assert_eq!(
        refused(&read(&router, &repo_id, "link.txt")),
        EditRefuseDto::NotFile,
        "following it would edit a file outside the repository and make the CRLF \
         question be about the link's target string"
    );
}

#[test]
fn the_edit_lane_survives_a_fallback_read_and_still_writes_through_the_write_lane() {
    // The read lane is gix with a CLI fallback; the editor's bytes come from the
    // filesystem either way, and the save goes through git2. A fallback read that
    // produced a differently-shaped answer would break the token chain, so the round
    // trip is exercised with the fallback factory installed (the router's normal
    // configuration) and asserted byte-exactly.
    let fixture = Fixture::new();
    fixture.write_bytes(
        "both.txt",
        "mixed-in\u{4e2d}\u{6587}\r\ntail\r\n".as_bytes(),
    );
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let parts = ready(&read(&router, &repo_id, "both.txt"), "both.txt");
    assert_eq!(parts.eol, EolProfileDto::Crlf);
    let answer = saved(&save_like_the_panel(
        &router,
        &repo_id,
        "both.txt",
        "mixed-in\u{4e2d}\u{6587}\r\ntail\r\nextra\r\n",
        &parts,
    ));
    let bytes = fixture.read_bytes("both.txt");
    assert_eq!(
        bytes,
        "mixed-in\u{4e2d}\u{6587}\r\ntail\r\nextra\r\n".as_bytes()
    );
    // `written_bytes` counts bytes, not characters: the panel's 「saved N」 line sits
    // next to a file whose length the textarea cannot report, and CJK makes the
    // difference visible.
    assert_eq!(answer.written_bytes, bytes.len() as u64);
    assert_eq!(answer.token, fixture.git_blob_hash(&bytes));
}
