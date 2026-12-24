//! Encoding/EOL fixture lane (DESIGN.md:983 test matrix 「merge/octopus、shallow、
//! submodule、LFS 指针、**GBK/UTF-16**、**CRLF**、10 万文件、100 万 commit」).
//!
//! Why this file exists: a repo-wide grep of `core/tests/` before writing it found
//! CRLF content in seven files, GBK in exactly one (`edit_lane.rs`'s NotUtf8 refusal)
//! and UTF-16 in **zero**. The matrix row names the encodings because each is a
//! distinct corruption opportunity, and none of the opportunities closes on itself:
//!
//! - **UTF-16** carries NUL in every ASCII pair, so `domain::editable::classify`
//!   (NUL → `NotText`) and `domain::diff::ContentKind::of` (NUL in the first
//!   `BINARY_SNIFF_BYTES = 8000`) both fire on the NUL rule *before* any UTF-8
//!   question is asked — with or without the FF FE BOM, because only the UTF-8 BOM
//!   `EF BB BF` is recognised. The product promise pinned here is the *classification
//! * ordering: the panel falls back to the external editor for the right reason, and
//!   the commit/revert lane carries the bytes untouched (it must not "repair" what it
//!   was never able to edit).
//! - **GBK/CP936 filenames**: git stores path *bytes*. The read lane decodes them
//!   lossily (`String::from_utf8_lossy` at `core/src/adapters/cli.rs:1372`,
//!   `:1540`, `:1598`; the gix side is lossy by the same `native_string` policy), so
//!   the name the app *publishes* can differ from the name on disk. A published name
//!   that is not the real name is a pathspec that silently targets the wrong file —
//!   the same defect shape as the `RepoPath` embedded-NUL bug that lane already
//!   documents. Both shapes are pinned: the recoverable one (valid Unicode name,
//!   stored UTF-8 — must round-trip *exactly*) and the plumbing-only raw-byte one
//!   (must be published as lossy, and never rewritten).
//! - **GBK/CP936 content**: display may go lossy (`split_lines` uses
//!   `from_utf8_lossy` — a render, not a rewrite); the edit lane must refuse
//!   (`NotUtf8`); the hunk-revert lane must refuse (`revert.lossy_bytes`, via
//!   `terminator_of`'s strict `std::str::from_utf8`, `hunk_revert.rs:640`); disk
//!   bytes must be unchanged after all of it.
//! - **CRLF**: `domain::hunk_revert`'s module doc (lines 71–113, probes in
//!   `.tmp/hreol/out.log`) rules: uniform terminator per side is accepted and the
//!   write re-emits with the *worktree's own* terminator (probe B/B2 — this is the
//!   Git-for-Windows `autocrlf=true` shape where blob LF + worktree CRLF is normal);
//!   mixed endings or a lone CR are refused (probe C: even `git restore` flattens
//!   those, so no per-line answer exists); the tail rule — the side supplying the
//!   last line decides whether a terminator is present.
//!
//! Refusals are pinned in **both directions**: the key must fire on the inputs that
//! need it and must NOT fire on safe inputs (an over-firing `revert.lossy_bytes`
//! disables 「还原此 Hunk」 for the majority of real Windows files, which is exactly
//! what the old refuse-on-any-`\r` rule did — see the module doc cited above — and a
//! CRLF guard that cries wolf trains the user to dismiss the one dialog that
//! prevents silent byte rewrite).
//!
//! Ground truth is always the system `git` and `std::fs`, never the engine's own
//! reader. `core.autocrlf=false` is pinned in every fixture (Git for Windows ships
//! `true` in `/etc/gitconfig`, so an unpinned fixture is host-dependent); the one
//! test that *needs* autocrlf on turns it on itself. The autocrlf-conversion
//! assertions in `the_crlf_gate_…` are host-native by nature (git converts to the
//! platform's native ending) and are written for the Windows host this suite's
//! evidence chain runs on, as `app/eol.rs`'s own measured unit
//! `an_autocrlf_true_batch_flags_the_growth_on_a_windows_host` is.

use git_core::adapters::cli::{CliGit, CliSync};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::hunk_revert::RevertOutcomeDto;
use git_core::api::{
    CommitOptionsDto, DiffBaselineDto, DiffStatusDto, EditRefuseDto, EditTerminatorDto,
    EolAssessmentDto, EolDirectionDto, EolProfileDto, FileDiffDto, RepoCommand,
    WorktreeFileReadDto,
};
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, ReadFallbackFactory, SyncFactory, WriteFactory};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    /// A repository on `main` with one committed seed. `core.autocrlf` is pinned
    /// off for host-independence — see the module doc; a test that wants the
    /// opposite pins it itself before opening a session.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let fixture = Self { _dir: dir, root };
        fixture.git(&["init", "--quiet", "--initial-branch=main"]);
        fixture.git(&["config", "user.name", "Encoding Fixture"]);
        fixture.git(&["config", "user.email", "encoding-fixture@example.com"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.write_bytes("seed.txt", b"seed\n");
        fixture.git(&["add", "seed.txt"]);
        fixture.git(&["commit", "--quiet", "-m", "seed"]);
        fixture
    }

    fn git(&self, args: &[&str]) -> String {
        String::from_utf8_lossy(&self.git_raw(args)).to_string()
    }

    /// stdout as *bytes*: half of this file's ground truth (raw CP936 path bytes
    /// from `ls-files -z`, blob bytes from `cat-file blob`) is not valid UTF-8, and
    /// a lossy helper would silently grade the corruption this file exists to catch.
    fn git_raw(&self, args: &[&str]) -> Vec<u8> {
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
        output.stdout
    }

    /// git fed raw bytes on stdin (`hash-object -w --stdin`, `mktree`) — the only
    /// way to hand git a path or blob containing bytes that cannot appear in a
    /// Windows argv string at all.
    fn git_with_stdin(&self, args: &[&str], input: &[u8]) -> String {
        let mut child = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
        {
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .expect("stdin")
                .write_all(input)
                .expect("write stdin");
        }
        let output = child.wait_with_output().expect("wait git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn write_bytes(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn read_bytes(&self, relative: &str) -> Vec<u8> {
        std::fs::read(self.root.join(relative))
            .unwrap_or_else(|error| panic!("read {relative}: {error}"))
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    /// Seed a named file with given bytes and one commit — the HEAD side most of
    /// these tests diff against.
    fn seed_file(&self, name: &str, bytes: &[u8]) {
        self.write_bytes(name, bytes);
        self.git(&["add", "--", name]);
        self.git(&["commit", "--quiet", "-m", &format!("seed {name}")]);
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
        .open(fixture.root.to_str().unwrap())
        .unwrap_or_else(|error| {
            panic!(
                "open {} failed: {} / {}",
                fixture.root.display(),
                error.code,
                error.message_key
            )
        })
        .repo_id
}

/// `open` with the fixture's role in the test spelled out in the panic — with four
/// repos in one test, a random tempdir name cannot say which phase died.
fn open_tagged(router: &Arc<RepoRouter>, fixture: &Fixture, tag: &str) -> String {
    router
        .open(fixture.root.to_str().unwrap())
        .unwrap_or_else(|error| {
            panic!(
                "open [{tag}] {} failed: {} / {} / {:?}",
                fixture.root.display(),
                error.code,
                error.message_key,
                error.context
            )
        })
        .repo_id
}

/// Grant through the settings document, not `accept_trust` — the button behind
/// `accept_trust` may write a *global* `safe.directory` entry, a side effect on the
/// developer's machine this file has no business causing (same reasoning as
/// `edit_lane.rs`).
fn grant(router: &Arc<RepoRouter>, repo_id: &str) {
    router.set_trusted_repositories(vec![(repo_id.to_string(), true)]);
}

/// The edit lane's read through `dispatch` — the only path the UI actually calls,
/// wire tags and all.
fn read_edit(router: &Arc<RepoRouter>, repo_id: &str, path: &str) -> WorktreeFileReadDto {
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

/// The refusal, with the *identity* of whatever arrived printed on failure —
/// "which refusal fired" is the thing under test in this file, so collapsing a
/// wrong refusal into a bare panic would hide the finding.
fn refused(answer: &WorktreeFileReadDto) -> EditRefuseDto {
    match answer {
        WorktreeFileReadDto::Refuse { reason, .. } => *reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn file_diff(router: &Arc<RepoRouter>, repo_id: &str, path: &str) -> FileDiffDto {
    router
        .diff(repo_id, path, &DiffBaselineDto::Head, None, None)
        .unwrap_or_else(|error| panic!("diff {path}: {} / {}", error.code, error.message_key))
}

/// 「还原此 Hunk」 through the router: the router is where refusals turn into
/// error frames (`RevertOutcomeDto::as_result`), so the *wire* code is what the UI
/// toast shows and what these assertions quote. `confirm = true` because these
/// fixtures never stage an overlapping draft, and the domain doc
/// (`hunk_revert.rs:414-418`) rules `confirm` inert in that case — a `NeedsConfirmation`
/// answer here would itself be a finding.
fn revert_hunk(
    router: &Arc<RepoRouter>,
    repo_id: &str,
    path: &str,
    hunks: &[u32],
    viewed_token: Option<&str>,
) -> Result<RevertOutcomeDto, git_core::api::ApiError> {
    router.revert_hunks(repo_id, path, hunks, None, None, viewed_token, true)
}

fn contains_sub(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && (0..=haystack.len() - needle.len()).any(|i| &haystack[i..i + needle.len()] == needle)
}

/// UTF-16LE bytes for ASCII text — every pair carries the ASCII byte plus a NUL,
/// which is the fact every classification in this file turns on. BOM parameter
/// spells out the two shapes real files arrive in (Windows editors write the BOM,
/// `iconv` and pipes usually do not) without hiding a magic byte array in a call.
fn utf16le(text: &str, bom: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    if bom {
        // The UTF-16LE byte-order mark. Distinct from `domain::editable`'s
        // UTF-8 BOM `EF BB BF` — nothing in the engine claims to strip this one.
        bytes.extend_from_slice(&[0xFF, 0xFE]);
    }
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// 「ab\n」 in UTF-16LE — 8 bytes with BOM, 6 without; every variant puts a NUL
/// inside the first `BINARY_SNIFF_BYTES` (domain/diff.rs) *and* inside the
/// editable NUL window (domain/editable.rs), which is the rule the tests below
/// pin, as opposed to any BOM- or UTF-8-specific rule.
fn utf16_ab(bom: bool) -> Vec<u8> {
    utf16le("ab\n", bom)
}

// ---------------------------------------------------------------------------
// UTF-16 content: classification lane
// ---------------------------------------------------------------------------

/// UTF-16LE *with* BOM: both lanes must refuse it **as binary/`NotText`**, not as
/// "invalid UTF-8". The distinction is a product promise, not pedantry: the panel
/// branches on the reason (`edit_lane.rs` module doc — a refusal is an answer, not a
/// fault), and `edit.refuse.binary` says "this is a binary file, use the external
/// editor", which is true, while `edit.refuse.encoding` would say "pick a different
/// encoding in your editor and it may work", which is a promise this lane can never
/// keep. The diff lane must classify `Binary` so the waterfall renders the binary
/// notice instead of a pane of U+FFFD soup.
#[test]
fn utf16le_with_bom_is_refused_as_binary_by_the_editor_and_the_diff() {
    let fixture = Fixture::new();
    fixture.seed_file("text.txt", b"hello\n");
    // Modify the seeded file to UTF-16: this is the ordinary real-world shape —
    // a user's editor re-saved a text file as UTF-16.
    fixture.write_bytes("text.txt", &utf16_ab(true));
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let reason = refused(&read_edit(&router, &repo_id, "text.txt"));
    // `NotText`, *not* `NotUtf8`: the NUL rule fires first (domain::editable
    // classify order), and the BOM `FF FE` is no rescue — only `EF BB BF` is a
    // recognised BOM. A wrong arm here mis-routes the panel's fallback copy.
    assert_eq!(reason, EditRefuseDto::NotText);

    let diff = file_diff(&router, &repo_id, "text.txt");
    assert_eq!(
        diff.status,
        DiffStatusDto::Binary,
        "the diff lane must call UTF-16 binary (NUL inside the first 8000 sniff \
         bytes), never render a text hunk of replacement characters"
    );
}

/// UTF-16LE *without* BOM: identical classification to the BOM variant. The
/// promise pinned is BOM-independence — the engine has no "maybe it is UTF-16"
/// branch, the NUL is the whole rule, and the no-BOM variant (what a pipe or
/// `iconv` produces) must not sneak into a text lane just because its first two
/// bytes are `61 00` rather than `FF FE`.
#[test]
fn utf16le_without_bom_classifies_identically_because_the_nul_rule_is_bom_independent() {
    let fixture = Fixture::new();
    fixture.seed_file("text.txt", b"hello\n");
    fixture.write_bytes("text.txt", &utf16_ab(false));
    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let with_bom = EditRefuseDto::NotText;
    assert_eq!(refused(&read_edit(&router, &repo_id, "text.txt")), with_bom);
    assert_eq!(
        file_diff(&router, &repo_id, "text.txt").status,
        DiffStatusDto::Binary,
        "no-BOM UTF-16 is the same NUL-first case; a different classification here \
         would mean a BOM sniff, and BOM-less UTF-16 would open in the text editor \
         and save back as replacement characters"
    );
}

// ---------------------------------------------------------------------------
// UTF-16 content: byte-faithful storage lane
// ---------------------------------------------------------------------------

/// UTF-16 bytes go in through stage+commit and come back byte-exact from the object
/// database, and a commit-revert restores the *previous* bytes byte-exact. This is
/// the "must not be lossily rewritten if accepted" promise: the engine never edits
/// this file (both lanes refused it above), so the only thing that may touch it is
/// the storage lane, and the storage lane's contract is to treat non-text as
/// verbatim bytes (`--no-filters` semantics; DESIGN.md:1733 keeps check-in
/// conversion git's). Ground truth is `git cat-file blob` — git's own stored bytes —
/// not the engine's reader.
#[test]
fn utf16_bytes_survive_commit_and_commit_revert_byte_for_byte() {
    let fixture = Fixture::new();
    fixture.seed_file("doc.txt", b"plain ascii original\n");
    let utf16 = utf16le("报告\n", true);
    fixture.write_bytes("doc.txt", &utf16);

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);
    router
        .stage(&repo_id, &["doc.txt".to_string()], true)
        .expect("stage the UTF-16 modification");
    let committed = router
        .commit(
            &repo_id,
            "re-save doc.txt as UTF-16",
            &["doc.txt".to_string()],
            false,
            None,
            CommitOptionsDto::default(),
        )
        .expect("commit the UTF-16 modification");

    // Stored bytes == fixture bytes, byte for byte — no BOM strip, no re-encode,
    // no newline conversion (autocrlf is pinned off, so a difference here could
    // only come from this engine's own byte handling).
    let stored = fixture.git_raw(&["cat-file", "blob", "HEAD:doc.txt"]);
    assert_eq!(stored, utf16, "commit must store UTF-16 verbatim");
    assert_eq!(committed.id, fixture.head(), "commit id is HEAD");

    // Revert the commit: the *original* ASCII bytes must return verbatim.
    router
        .revert(
            &repo_id,
            std::slice::from_ref(&committed.id),
            false,
            None,
            None,
            CommitOptionsDto::default(),
        )
        .expect("revert the UTF-16 commit");
    assert_eq!(
        fixture.read_bytes("doc.txt"),
        b"plain ascii original\n",
        "a commit revert of a file that replaced ASCII with UTF-16 must restore \
         the ASCII exactly — anything else is the revert lane editing bytes it \
         was told to treat as opaque"
    );
}

// ---------------------------------------------------------------------------
// GBK/CP936 filenames
// ---------------------------------------------------------------------------

/// A Chinese-named file (valid Unicode on the filesystem; git stores the name as
/// UTF-8 on Windows) must round-trip stage → commit → commit-revert with the exact
/// name published at every hop and the exact name on disk after every hop. The
/// user-visible stake: the published name is what every later command — unstage,
/// revert, diff — sends back as a pathspec. If any hop re-encodes it, the later
/// command silently targets a file that does not exist (or worse, a different one),
/// and 「还原」 quietly does nothing to the file the user clicked. `ls-files -z`
/// gives the raw index bytes without git's octal quoting, and `-c core.quotePath=false`
/// is unnecessary precisely because `-z` paths are raw.
#[test]
fn a_chinese_named_file_round_trips_stage_commit_and_revert_under_its_exact_bytes() {
    let fixture = Fixture::new();
    let name = "中文.txt"; // 中文 — U+4E2D U+6587, UTF-8 E4 B8 AD E6 96 87.
    fixture.seed_file(name, b"v1\n");
    fixture.write_bytes(name, b"v2\n");

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    // ① The change row the panel shows carries the exact name.
    let snapshot = router.snapshot(&repo_id).expect("snapshot");
    assert!(
        snapshot.changes.iter().any(|c| c.path == name),
        "the published path must equal the real name; a lossy path here is a \
         pathspec aimed at nothing, got {:?}",
        snapshot
            .changes
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>()
    );

    // ② Stage and commit *through the engine* using the engine's own published
    // name — the exact hop the UI performs. A name the session cannot match is a
    // membership failure (`session.path_not_changed`), i.e. the defect this pins.
    router
        .stage(&repo_id, &[name.to_string()], true)
        .expect("stage under the exact published name");
    let committed = router
        .commit(
            &repo_id,
            "v2 中文",
            &[name.to_string()],
            false,
            None,
            CommitOptionsDto::default(),
        )
        .expect("commit under the exact published name");

    // ③ Ground truth: index bytes are the UTF-8 of the name (not GBK, not octal,
    // not mangled), and the blob content arrived intact.
    let ls = fixture.git_raw(&["ls-files", "-z", "--", name]);
    assert!(
        contains_sub(&ls, name.as_bytes()),
        "git must store the raw UTF-8 name bytes, got {ls:02x?}"
    );
    assert_eq!(
        fixture.git_raw(&["cat-file", "blob", "HEAD:中文.txt"]),
        b"v2\n",
        "content stored verbatim under the non-ASCII name"
    );

    // ④ The commit-detail row (the Log pane's file list, and the row a 「revert
    // these files」 click is built from) carries the exact name too.
    let detail = router
        .log_detail(&repo_id, &committed.id)
        .expect("commit detail");
    assert!(
        detail
            .changed_files
            .iter()
            .any(|f| f.path == name && f.kind == git_core::api::ChangeKindDto::Modified),
        "commit detail must list {name} exactly, got {:?}",
        detail
            .changed_files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>()
    );

    // ⑤ Revert the commit through the engine: v1 bytes back, file still under the
    // exact name on disk (the name itself surviving a revert is as much a promise
    // as the content — a revert that recreates the file under a re-encoded name
    // leaves two files where the user expects one).
    router
        .revert(
            &repo_id,
            std::slice::from_ref(&committed.id),
            false,
            None,
            None,
            CommitOptionsDto::default(),
        )
        .expect("revert the 中文 commit");
    assert_eq!(fixture.read_bytes(name), b"v1\n");
    let mut txt: Vec<String> = std::fs::read_dir(&fixture.root)
        .expect("read_dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .to_string()
        })
        .filter(|n| n.ends_with(".txt"))
        .collect();
    txt.sort();
    assert_eq!(
        txt,
        vec!["seed.txt".to_string(), name.to_string()],
        "exactly the two original .txt files must exist after the round trip — a \
         second, differently-encoded twin is the corruption this hop catches"
    );
    assert_eq!(
        fixture.git_raw(&["ls-files", "-z"]),
        format!("seed.txt\0{name}\0").into_bytes(),
        "the whole index is exactly the two original raw names after every engine \
         write above"
    );
}

/// Raw CP936 index bytes — the shape this repo *cannot* produce through the
/// filesystem (a Windows filename is UTF-16, so git on Windows stores UTF-8; a GBK
/// name arrives only from an index/commit made on a legacy-CN system or through
/// plumbing, which is exactly how `git mktree` + `git read-tree` plant one here).
///
/// This first half pins the *fixture shape* itself against git, because every
/// claim about engine behavior on legacy names is worthless if the planted entry
/// is not what a legacy repository really contains:
/// - `mktree`/`read-tree` accept the raw bytes `D6 D0 CE C4` ("中文" in CP936) —
///   measured here, and in the earlier host probe, as rc 0;
/// - `status --porcelain` cannot print them, so it octal-quotes (`\326\320\316\304`);
/// - `status --porcelain -z` prints them *raw* — the byte stream the engine's
///   `from_utf8_lossy` (e.g. `core/src/adapters/cli.rs:1372`) then decodes to
///   U+FFFD. Displaying the lossy form is documented, at least, but sending it
///   back as a pathspec silently targets a file that does not exist — the same
///   defect shape as the `RepoPath` embedded-NUL bug.
///
/// The earlier host probe additionally measured `git checkout-index -a -f`
/// succeeding while materialising the entry under *different* bytes (the raw index
/// row then reads as worktree-deleted) — the corruption of a legacy name begins
/// inside git itself, before this engine sees anything. That hazard is recorded
/// here rather than asserted because it depends on git's own conversion order, not
/// on this engine; no engine change is proposed by this file, per the standing rule.
#[test]
fn a_raw_cp936_index_entry_is_planted_accepted_and_octal_quoted_by_git_itself() {
    let fixture = Fixture::new();
    let blob = fixture.git_with_stdin(&["hash-object", "-w", "--stdin"], b"legacy\n");
    let seed_blob = fixture
        .git(&["rev-parse", "HEAD:seed.txt"])
        .trim()
        .to_string();
    // argv on Windows cannot carry the CP936 bytes; stdin can.
    let mut tree_in =
        format!("100644 blob {seed_blob}\tseed.txt\n100644 blob {blob}\t").into_bytes();
    tree_in.extend_from_slice(&[0xD6, 0xD0, 0xCE, 0xC4, b'.', b't', b'x', b't', b'\n']);
    let tree = fixture.git_with_stdin(&["mktree"], &tree_in);
    fixture.git(&["read-tree", &tree]);

    let ls = fixture.git_raw(&["ls-files", "-z"]);
    assert!(
        contains_sub(&ls, &[0xD6, 0xD0, 0xCE, 0xC4, b'.', b't', b'x', b't']),
        "git must store the entry under its raw CP936 name bytes, got {ls:02x?}"
    );
    // The entry is in the index but not HEAD/the worktree — `AD` is the honest
    // status for exactly that state, so the octal row below is about *one* file.
    let porcelain = fixture.git(&["status", "--porcelain"]);
    assert!(
        porcelain.contains("\\326\\320\\316\\304"),
        "porcelain must octal-quote the non-UTF-8 name (core.quotePath default), \
         got {porcelain:?}"
    );
    let raw_status = fixture.git_raw(&["status", "--porcelain", "-z"]);
    assert!(
        contains_sub(&raw_status, &[0xD6, 0xD0, 0xCE, 0xC4]),
        "-z must print the raw name bytes — this byte stream is what the engine's \
         lossy decode turns into U+FFFD, got {raw_status:02x?}"
    );
}

/// The engine's *answer* to such a repository. Measured 2026-12-13 in
/// `.tmp/encoding-int.log` (run of this same fixture, git-core through the real
/// router): the read lane does not degrade gracefully and does not answer `Err` —
/// **it panics**:
///
/// ```text
/// thread 'gix_status::index_as_worktree' panicked at gix-path-0.10.22\src\convert.rs:135:26:
/// prefix path doesn't contain ill-formed UTF-8: Utf8Error
/// thread '<test>' panicked at gix-status-0.13.0\src\index_as_worktree_with_renames\mod.rs:328:86:
/// no panic: Any { .. }
/// ```
///
/// User-visible consequence: a single legacy GBK-named file in the index of an
/// otherwise ordinary repository takes the repository open (and with it the tab,
/// since the panic crosses `RepoRouter::open` → the session) down as a process
/// panic instead of an error frame the UI can show. One legacy file must not take
/// the app down for the other thousand. The engine fix (below) decodes the name
/// lossily as the CLI lane already does, and leaves the index bytes alone.
///
/// The body asserts the *wanted* behavior — opening and snapshotting answer
/// (either `Ok` or a graceful `Err`), never panic. Fixed 2026-12-23: the gix
/// status lane rebuilds its in-memory index state with the non-UTF-8 path bytes
/// lossily decoded to U+FFFD (never written back), and the git2 staged-half
/// reader uses `DiffFile::path_bytes()` instead of the panicking `path()`
/// conversion, so opening and snapshotting now publish rows under the
/// documented lossy name with the index bytes untouched.
#[test]
fn a_raw_cp936_index_entry_answers_gracefully_instead_of_panicking() {
    let fixture = Fixture::new();
    let blob = fixture.git_with_stdin(&["hash-object", "-w", "--stdin"], b"legacy\n");
    let seed_blob = fixture
        .git(&["rev-parse", "HEAD:seed.txt"])
        .trim()
        .to_string();
    let mut tree_in =
        format!("100644 blob {seed_blob}\tseed.txt\n100644 blob {blob}\t").into_bytes();
    tree_in.extend_from_slice(&[0xD6, 0xD0, 0xCE, 0xC4, b'.', b't', b'x', b't', b'\n']);
    let tree = fixture.git_with_stdin(&["mktree"], &tree_in);
    fixture.git(&["read-tree", &tree]);

    let router = router();
    // This line used to panic inside the gix status lane. It now answers `Ok` and
    // the snapshot below shows the row published under the documented lossy decode
    // (U+FFFD), index bytes left untouched — the two claims this pair of tests
    // exists to enforce.
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);
    let snapshot = router.snapshot(&repo_id).expect("graceful answer");
    let rows: Vec<&str> = snapshot.changes.iter().map(|c| c.path.as_str()).collect();
    assert!(
        rows.iter().any(|p| p.contains('\u{FFFD}')),
        "if the lane can answer at all it must publish the documented lossy name, \
         never silently drop the row: rows {rows:?}"
    );
    // And the read must not launder the lossy name into the index — the raw
    // CP936 bytes must still be what `ls-files -z` prints after the open.
    let after = fixture.git_raw(&["ls-files", "-z"]);
    assert!(
        contains_sub(&after, &[0xD6, 0xD0, 0xCE, 0xC4, b'.', b't', b'x', b't']),
        "a snapshot must not rewrite index path bytes, got {after:02x?}"
    );
}

/// Two legacy (non-UTF-8) index names at once: the lossy rebuild must handle
/// more than the single planted name the expected-value test uses, and the
/// read-only calls the UI makes after a snapshot (refresh, the two diff reads)
/// must answer instead of panicking. Distinct byte lengths keep the two lossy
/// names apart in the change map (2 vs 4 U+FFFD before `.txt`).
#[test]
fn two_legacy_names_and_the_followup_reads_stay_graceful() {
    let fixture = Fixture::new();
    let blob = fixture.git_with_stdin(&["hash-object", "-w", "--stdin"], b"legacy\n");
    let seed_blob = fixture
        .git(&["rev-parse", "HEAD:seed.txt"])
        .trim()
        .to_string();
    let mut tree_in = format!("100644 blob {seed_blob}\tseed.txt\n").into_bytes();
    // CP936 "中.txt" (D6 D0) and "中文.txt" (D6 D0 CE C4).
    for name in [&[0xD6u8, 0xD0][..], &[0xD6, 0xD0, 0xCE, 0xC4][..]] {
        tree_in.extend_from_slice(format!("100644 blob {blob}\t").as_bytes());
        tree_in.extend_from_slice(name);
        tree_in.extend_from_slice(b".txt\n");
    }
    let tree = fixture.git_with_stdin(&["mktree"], &tree_in);
    fixture.git(&["read-tree", &tree]);

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);
    let snapshot = router.snapshot(&repo_id).expect("graceful snapshot");
    let mut lossy: Vec<String> = snapshot
        .changes
        .iter()
        .map(|change| change.path.as_str().to_string())
        .filter(|path| path.contains('\u{FFFD}'))
        .collect();
    lossy.sort();
    lossy.dedup();
    assert_eq!(
        lossy,
        [
            "\u{FFFD}\u{FFFD}.txt",
            "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}.txt"
        ]
        .map(String::from)
        .to_vec(),
        "both legacy rows must appear under distinct lossy names, got {lossy:?}"
    );
    // The follow-up read-only calls must answer without taking the process down:
    // a full refresh re-runs the same status pass, and the two diff reads take a
    // path string the UI just got from the snapshot.
    router.refresh(&repo_id).expect("refresh answers");
    for row in &lossy {
        let _ = router.diff(&repo_id, row, &DiffBaselineDto::Head, None, None);
        let _ = router.staged_diff(&repo_id, row, None, None);
    }
    let after = fixture.git_raw(&["ls-files", "-z"]);
    for name in [&[0xD6u8, 0xD0][..], &[0xD6, 0xD0, 0xCE, 0xC4][..]] {
        let mut needle = name.to_vec();
        needle.extend_from_slice(b".txt");
        assert!(
            contains_sub(&after, &needle),
            "read-only calls must not rewrite index path bytes, got {after:02x?}"
        );
    }
}

// ---------------------------------------------------------------------------
// GBK/CP936 content
// ---------------------------------------------------------------------------

/// GBK *content* through the render/edit lane: the diff must not panic on the
/// non-UTF-8 boundary, must not report the bytes as valid UTF-8 (the render goes
/// through `from_utf8_lossy`, so U+FFFD appearing *in the text* is the honest
/// signal that these are not UTF-8 bytes), the edit lane must refuse `NotUtf8`
/// (the "pick an encoding" refusal — accurate here, where the UTF-16 refusal above
/// is not), and none of the reads may touch the disk bytes. The stake: a save that
/// went through this lane with the U+FFFD render as its `body` would replace every
/// Chinese character with U+FFFD permanently — a data-loss class; the refusal above
/// is what prevents it, and the byte equality here proves the read really read-only.
#[test]
fn gbk_content_renders_lossily_but_the_edit_lane_refuses_and_disk_stays_exact() {
    let fixture = Fixture::new();
    // 「其他」 in CP936: C6 E4 CB FB — bytes invalid as UTF-8 and NUL-free, so
    // this is the pure "not UTF-8 but not binary" shape (edit_lane.rs' refusal case
    // reached from the *diff* side instead of a cold open).
    let gbk_old = b"ok\n\xc6\xe4\xcb\xfb\n";
    let gbk_new = b"changed\n\xc6\xe4\xcb\xfb\n";
    fixture.seed_file("gbk.txt", gbk_old);
    fixture.write_bytes("gbk.txt", gbk_new);

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let diff = file_diff(&router, &repo_id, "gbk.txt");
    // Text (no NUL in the first 8000), not Binary: the file IS text — just not
    // UTF-8. Collapsing it to Binary would hide a reviewable diff behind a notice.
    assert_eq!(diff.status, DiffStatusDto::Text);
    let rendered: String = diff
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter().map(|l| l.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rendered.contains('\u{FFFD}'),
        "the render is display-only lossy (split_lines' from_utf8_lossy); a render \
         without U+FFFD would be claiming these bytes decode as UTF-8: {rendered:?}"
    );
    // The changed line is present in the render — refusing the *editor* must not
    // cost the user the ability to see what changed.
    assert!(rendered.contains("changed"), "hunk content: {rendered:?}");

    assert_eq!(
        refused(&read_edit(&router, &repo_id, "gbk.txt")),
        EditRefuseDto::NotUtf8,
        "the editor must say 「encoding」 (pick an external editor), never open a \
         textarea whose body would be the U+FFFD render"
    );
    assert_eq!(
        fixture.read_bytes("gbk.txt"),
        gbk_new,
        "inspection lane is read-only at the byte level"
    );
}

/// GBK content refuses the *hunk revert* with `revert.lossy_bytes` instead of
/// re-emitting replacement characters. This is the write-side twin of the refusal
/// above and the one a user can trigger: 「还原此 Hunk」 on a GBK file. The differ
/// decodes with `from_utf8_lossy` and re-joins text lines (`hunk_revert.rs` module
/// doc), so a permissive lane would splice U+FFFD-corrected text into the file and
/// report success — silently destroying every non-UTF-8 byte in the reverted
/// regions. `terminator_of`'s strict `std::str::from_utf8` (hunk_revert.rs:640) is
/// the gate; the router delivers the refusal as an error frame whose `code` is the
/// reason key the toast shows.
#[test]
fn gbk_content_refuses_hunk_revert_instead_of_reemitting_replacement_bytes() {
    let fixture = Fixture::new();
    let gbk_old = b"ok\n\xc6\xe4\xcb\xfb\n";
    let gbk_new = b"changed\n\xc6\xe4\xcb\xfb\n";
    fixture.seed_file("gbk.txt", gbk_old);
    fixture.write_bytes("gbk.txt", gbk_new);

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);
    let diff = file_diff(&router, &repo_id, "gbk.txt");
    assert!(
        !diff.hunks.is_empty(),
        "fixture must produce a hunk to click"
    );

    let error = revert_hunk(
        &router,
        &repo_id,
        "gbk.txt",
        &[0],
        diff.worktree_token.as_deref(),
    )
    .expect_err("a non-UTF-8 worktree must refuse, not write");
    assert_eq!(
        error.code, "revert.lossy_bytes",
        "the honest refusal key for bytes that would not survive the differ's \
         line model — a different key would mis-route the toast"
    );
    assert_eq!(
        fixture.read_bytes("gbk.txt"),
        gbk_new,
        "the refusal is *before* the rename, so the user's file is exactly what it \
         was — this is the whole product promise of the gate"
    );
}

// ---------------------------------------------------------------------------
// EOL: mixed, lone CR, uniform CRLF, uniform LF, final newline
// ---------------------------------------------------------------------------

/// Mixed CRLF/LF in one worktree file: the editor reports the profile (`Mixed`)
/// with the 「保持原样」 (`Preserve`) policy — a truth the textarea structurally
/// cannot hold on its own — and the hunk revert *refuses* it. The refusal basis is
/// probe C in `.tmp/hreol/out.log` (cited by the hunk_revert module doc): even
/// `git restore` flattens a mixed file to one uniform ending, so no honest
/// per-line restore exists; writing anyway would rewrite break shapes on lines the
/// user never selected.
#[test]
fn a_mixed_crlf_lf_file_is_reported_to_the_editor_and_refused_by_hunk_revert() {
    let fixture = Fixture::new();
    fixture.seed_file("mix.txt", b"a\nb\nc\n");
    // One CRLF break and one bare LF break: the exact Mixed profile.
    fixture.write_bytes("mix.txt", b"a\r\nB\nc\n");

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    let answer = read_edit(&router, &repo_id, "mix.txt");
    let WorktreeFileReadDto::Ready { eol, policy, .. } = &answer else {
        panic!("a mixed file is still openable with the truth attached, got {answer:?}");
    };
    assert_eq!(*eol, EolProfileDto::Mixed);
    assert_eq!(
        *policy,
        EditTerminatorDto::Preserve,
        "domain::editable's stated policy for Mixed — inventing Lf or Crlf here \
         would seed a save that re-stripes breaks nobody chose"
    );

    let diff = file_diff(&router, &repo_id, "mix.txt");
    let error = revert_hunk(
        &router,
        &repo_id,
        "mix.txt",
        &[0],
        diff.worktree_token.as_deref(),
    )
    .expect_err("mixed endings must refuse, per probe C");
    assert_eq!(error.code, "revert.lossy_bytes");
    assert_eq!(fixture.read_bytes("mix.txt"), b"a\r\nB\nc\n");
}

/// A lone CR (old-Mac break) as the file's break shape: the editor refuses
/// `LoneCr` and the revert refuses `revert.lossy_bytes`, both without touching the
/// file. The stated product stakes are in the DTOs themselves: git does not treat a
/// bare CR as a line break, so an editor that opened it would put every line number
/// out of phase with the user's keystrokes (`EditRefuseDto::LoneCr` doc), and the
/// differ's model cannot represent it at all (`RevertRefusal::LossyEncoding`).
#[test]
fn a_lone_cr_file_is_refused_by_editor_and_revert_and_stays_untouched() {
    let fixture = Fixture::new();
    fixture.seed_file("mac.txt", b"a\nb\nc\n");
    // Pure lone-CR breaks (old-Mac spelling), no LF/CRLF anywhere: the shape
    // `inspect_worktree` classifies LoneCr, so the read refusal below cannot
    // arrive as `Mixed` from a break shape nobody wrote.
    fixture.write_bytes("mac.txt", b"a\rB\rc");

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);

    assert_eq!(
        refused(&read_edit(&router, &repo_id, "mac.txt")),
        EditRefuseDto::LoneCr,
        "the lone-CR refusal must fire (this is the file the line model cannot \
         number), and it must be LoneCr — NotText/NotUtf8 would tell the user \
         their text file is binary"
    );
    let error = revert_hunk(&router, &repo_id, "mac.txt", &[0], None)
        .expect_err("a lone-CR side has no honest per-line answer");
    assert_eq!(error.code, "revert.lossy_bytes");
    assert_eq!(
        fixture.read_bytes("mac.txt"),
        b"a\rB\rc",
        "byte-exact against what the fixture wrote at the top of this test — the \
         refusal must be a true no-op, not a no-op followed by a normalization"
    );
}

/// The Git-for-Windows shape, accepted: LF blob + uniformly-CRLF worktree (the
/// state `core.autocrlf=true` in `/etc/gitconfig` ships for most real working
/// trees). The revert must **succeed** — the old refuse-on-any-`\r` rule refused
/// exactly this and disabled 「还原此 Hunk」 for most files on Windows (hunk_revert
/// module doc) — and the written file must keep the file's own CRLF everywhere:
/// probes B/B2 measured git's own restore doing the same (restored lines come back
/// CRLF, `bareLF=0`). Re-striping to LF would rewrite every untouched line in the
/// file into the diff the user is trying to shrink. Fixture note: with the local
/// `core.autocrlf=false` pin, plain `git add` stores the LF bytes verbatim, so the
/// LF-blob/CRLF-worktree split is created honestly without touching conversion
/// config.
#[test]
fn a_uniform_crlf_worktree_against_an_lf_blob_reverts_and_keeps_its_crlf() {
    let fixture = Fixture::new();
    let head = b"l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nl12\n";
    fixture.seed_file("crlf.txt", head);
    let crlf_line = |n: u32, changed: bool| format!("{}{n}\r\n", if changed { "X" } else { "l" });
    let mut worktree = String::new();
    for n in 1..=12 {
        worktree.push_str(&crlf_line(n, n == 2));
    }
    fixture.write_bytes("crlf.txt", worktree.as_bytes());

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);
    let diff = file_diff(&router, &repo_id, "crlf.txt");
    assert_eq!(diff.hunks.len(), 1, "one changed line inside 12 → one hunk");

    let outcome = revert_hunk(
        &router,
        &repo_id,
        "crlf.txt",
        &[0],
        diff.worktree_token.as_deref(),
    )
    .expect(
        "uniform CRLF must be accepted — refusing it is the regression the \
                 module doc's probe B/B2 corpus exists to prevent",
    );
    assert!(
        matches!(
            outcome,
            RevertOutcomeDto::Done {
                reverted_hunks: 1,
                ..
            }
        ),
        "expected a Done with exactly the one clicked hunk, got {outcome:?}"
    );

    let after = fixture.read_bytes("crlf.txt");
    let expected: String = (1..=12).map(|n| crlf_line(n, false)).collect();
    assert_eq!(
        after,
        expected.as_bytes(),
        "line 2 back to HEAD's text, rest kept"
    );
    let lf_count = after.iter().filter(|b| **b == b'\n').count();
    let crlf_count = after.windows(2).filter(|w| w == b"\r\n").count();
    assert_eq!(
        (lf_count, crlf_count),
        (12, 12),
        "every LF must still ride a CR — a bare LF anywhere means the write \
         re-stripes the file away from the convention the user edits in (probe B)"
    );
}

/// The uniform-LF control for the test above (probe D bounds the rule): a plain LF
/// file reverts to HEAD's exact bytes including the final newline. Two promises in
/// one: the safe input is NOT refused (the lossy gate must not over-fire on the
/// most common file shape — over-firing is a capability regression, the other
/// half of every honest-refusal rule in this file), and the tail rule fires in the
/// *restore* direction — HEAD's terminating LF is restored, so the file is
/// genuinely identical to HEAD afterwards (「还原」 must not leave the row still
/// modified because a newline the commit had was not put back).
#[test]
fn a_uniform_lf_full_revert_restores_heads_exact_bytes_including_the_final_newline() {
    let fixture = Fixture::new();
    fixture.seed_file("lf.txt", b"one\ntwo\nthree\n");
    // Change the first line AND drop the final newline: HEAD must supply both.
    fixture.write_bytes("lf.txt", b"ONE\ntwo\nthree");

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);
    let diff = file_diff(&router, &repo_id, "lf.txt");
    let all: Vec<u32> = (0..diff.hunks.len() as u32).collect();
    let outcome = revert_hunk(
        &router,
        &repo_id,
        "lf.txt",
        &all,
        diff.worktree_token.as_deref(),
    )
    .expect("uniform LF is the baseline accepted shape");
    assert!(
        matches!(outcome, RevertOutcomeDto::Done { .. }),
        "{outcome:?}"
    );

    assert_eq!(
        fixture.read_bytes("lf.txt"),
        b"one\ntwo\nthree\n",
        "byte-exact HEAD restoration, final newline included — the tail rule's \
         promise that the side supplying the last line (here HEAD, full revert) \
         decides whether the file ends with a terminator"
    );
    // The row is gone: the engine's own report and the ground-truth status agree.
    assert!(
        router
            .snapshot(&repo_id)
            .expect("snapshot")
            .changes
            .is_empty(),
        "a Done that left the file modified would be the false claim this lane's \
         DTO docs exist to prevent"
    );
}

/// NUL bytes on the worktree side (here a UTF-16 re-save of a committed text file,
/// tying this back to the UTF-16 class): the revert refuses `revert.binary` before
/// any staleness or hunk question. The panel never shows hunks for a binary diff,
/// so a selection here can only come from the engine lane being reached directly
/// (shortcut, stale panel) — and splicing text into binary bytes is unrecoverable
/// corruption. The file stays byte-exact.
#[test]
fn nul_in_the_worktree_side_refuses_the_revert_as_binary() {
    let fixture = Fixture::new();
    fixture.seed_file("bin.txt", b"line one\nline two\n");
    fixture.write_bytes("bin.txt", &utf16le("line one\nline two changed\n", true));

    let router = router();
    let repo_id = open(&router, &fixture);
    grant(&router, &repo_id);
    // No `file_diff` here: the binary pair answers without hunks, and the revert
    // must refuse from its own classification, not from a panel convenience.
    let error =
        revert_hunk(&router, &repo_id, "bin.txt", &[0], None).expect_err("a NUL side must refuse");
    assert_eq!(error.code, "revert.binary");
    assert!(
        !fixture.read_bytes("bin.txt").is_empty(),
        "the file is still the user's UTF-16 bytes, untouched"
    );
    assert_eq!(
        fixture.read_bytes("bin.txt"),
        utf16le("line one\nline two changed\n", true),
        "byte-exact: the refusal wrote nothing"
    );
}

// ---------------------------------------------------------------------------
// The commit-time CRLF guard: fires and does not fire
// ---------------------------------------------------------------------------

/// The 「CRLF 提交前警告」 gate (`assess_eol`, DESIGN.md 2.10.4) in both honesty
/// directions, on independent repositories so config state cannot leak:
///
/// - **does not over-fire**: `core.autocrlf=false`, LF worktree — nothing converts,
///   so a warning here would train the user to dismiss the dialog that prevents
///   real data loss (the wolf-cry regression an always-flag guard is).
/// - **fires**: `core.autocrlf=true` on a Windows host — git rewrites LF to CRLF
///   at commit, so `LFToCrlf` must be flagged with the exact path (the measured
///   unit `app/eol.rs`'s `an_autocrlf_true_batch_flags_the_growth_on_a_windows_host`
///   states the same rule over fabricated bytes; this proves it over a real
///   repository through the router). `blocks_commit` stays false because
///   `core.safecrlf` is unset — 「Commit As Is」 must remain offered.
/// - **blocks**: the same plus `core.safecrlf=true` — git itself refuses the
///   irreversible file at stage time, so `blocks_commit` must be true or the dialog
///   offers a button whose commit will fail with git's raw fatal sentence (the
///   `blocks_commit` field's own doc). That arm lives in its own test,
///   `a_safecrlf_true_repository_opens_and_the_gate_names_the_block`: the
///   repository opens (the read-only status lane does not enforce safecrlf)
///   while the gate still reports git's stage-time refusal.
/// - **suppresses**: guard `Some(false)` answers `Suppressed` even on the repo ②
///   just flagged — the settings switch means no config read and no content read at
///   all (app/eol.rs `resolve_policy` returns `Suppressed` before touching config),
///   so a user who turned the gate off never sees a dialog.
///
/// Why the `Unusable` arm is *not* fixture-tested here: the engine's parse set is
/// deliberately identical to git's (`domain/eol.rs:96-99` — "git aborts the whole
/// command with `fatal: bad boolean config value …`"), so every value the engine
/// would call Unusable is one git itself chokes on, and the session's own status
/// pass dies first. Measured 2026-12-13: with `core.safecrlf=bogus-not-a-value`
/// (and `core.autocrlf=false`), `git status`, `git add`, and `git diff` all exit
/// 128 with that fatal; through the router even `open()` fails `E_IO / error.io`
/// (first `.tmp/encoding-int.log` run). The arm is pure-function territory and the
/// existing unit tests own it (`app/eol.rs`'s `an_unusable_autocrlf_is_reported_rather_than_defaulted`,
/// `an_unusable_safecrlf_names_its_own_key`, `autocrlf_is_read_before_safecrlf_like_git_does`).
///
/// Host note: the conversion direction is git's platform-native choice; these arms
/// assert the Windows side (autocrlf=true ⇒ CRLF), matching the host this suite's
/// evidence is produced on.
#[test]
fn the_crlf_gate_fires_exactly_where_git_would_actually_rewrite_bytes() {
    // ① autocrlf=false: quiet, but still an assessment (not Suppressed — the
    // guard is on, the *repository* simply converts nothing).
    let quiet = Fixture::new();
    quiet.seed_file("g.txt", b"g1\n");
    quiet.write_bytes("g.txt", b"g2\n");
    // A distinct binding name per repository: several routers in one scope would
    // shadow the `router()` factory with their own first result.
    let rt = router();
    let repo_id = open_tagged(&rt, &quiet, "arm1 autocrlf=false");
    grant(&rt, &repo_id);
    let answer = rt
        .assess_eol(&repo_id, &["g.txt".to_string()])
        .expect("assess on autocrlf=false");
    match answer {
        EolAssessmentDto::Assessed {
            flagged,
            unreadable,
            blocks_commit,
            ..
        } => {
            assert!(
                flagged.is_empty(),
                "no conversion happens here; a flag would be the wolf-cry: {flagged:?}"
            );
            assert!(
                unreadable.is_empty(),
                "the file and its attributes are both readable: {unreadable:?}"
            );
            assert!(!blocks_commit);
        }
        other => panic!("an enabled guard on a live repo must Assess, got {other:?}"),
    }
    drop(rt);

    // ② autocrlf=true: the same bytes now convert, so the same dialog must flag.
    let growth = Fixture::new();
    growth.seed_file("g.txt", b"g1\n");
    growth.git(&["config", "core.autocrlf", "true"]);
    growth.write_bytes("g.txt", b"g2\n"); // LF worktree under autocrlf=true.
    let rt = router();
    let repo_id = open_tagged(&rt, &growth, "arm2 autocrlf=true");
    grant(&rt, &repo_id);
    match rt
        .assess_eol(&repo_id, &["g.txt".to_string()])
        .expect("assess on autocrlf=true")
    {
        EolAssessmentDto::Assessed {
            flagged,
            blocks_commit,
            ..
        } => {
            assert_eq!(flagged.len(), 1, "exactly the one LF file, got {flagged:?}");
            assert_eq!(
                flagged[0].path, "g.txt",
                "the flag must name the file the panel row is for"
            );
            assert_eq!(
                flagged[0].direction,
                EolDirectionDto::LfToCrlf,
                "Windows + autocrlf=true rewrites LF up to CRLF at commit — the \
                 irreversible direction the dialog explains"
            );
            assert_eq!(flagged[0].profile, EolProfileDto::Lf);
            assert!(
                !blocks_commit,
                "safecrlf is unset, so git will still make this commit; 「Commit \
                 As Is」 must stay offered"
            );
        }
        other => panic!("autocrlf=true on native-CRLF must Assess with a flag, got {other:?}"),
    }

    // ③ guard off: the guard switch must be the *only* difference between Assessed
    // and Suppressed, so this arm replays ②'s exact shape (autocrlf=true, LF
    // worktree) on its own repo and shows both answers from one router.
    let suppressed = Fixture::new();
    suppressed.seed_file("g.txt", b"g1\n");
    suppressed.git(&["config", "core.autocrlf", "true"]);
    suppressed.write_bytes("g.txt", b"g2\n");
    let rt = router();
    let repo_id = open_tagged(&rt, &suppressed, "arm4 guard-off");
    grant(&rt, &repo_id);
    assert!(
        matches!(
            rt.assess_eol(&repo_id, &["g.txt".to_string()])
                .expect("assess with the guard at its default"),
            EolAssessmentDto::Assessed { .. }
        ),
        "control arm: this repo must still Assess while the guard follows config, \
         otherwise the Suppressed below would only prove the fixture differs from \
         ②, not that the switch works"
    );
    rt.set_crlf_guard(Some(false));
    assert_eq!(
        rt.assess_eol(&repo_id, &["g.txt".to_string()])
            .expect("a suppressed gate answers, it does not error"),
        EolAssessmentDto::Suppressed,
        "guard Some(false) must skip config and content entirely (resolve_policy \
         short-circuit) — the user turned the gate off; every dialog after that is \
         the app arguing with a setting"
    );
}

/// The 「blocks」 arm of the CRLF gate: a repository deliberately configured
/// `core.autocrlf=true` + `core.safecrlf=true` must open, and `assess_eol` must
/// answer `Assessed { blocks_commit: true }` for the flagged LF file — the whole
/// point of `blocks_commit` is to grey out 「Commit As Is」 exactly when git's own
/// stage-time `fatal: LF would be replaced by CRLF in …` would kill the commit
/// (domain::eol's `EolBatchVerdict::blocks_commit` doc).
///
/// Previously (measured 2026-12-13) the repository could not even be opened:
/// `router.open` failed `E_IO / error.io / Some("status: IO
/// error while writing blob or reading file metadata or changing filetype")` —
/// verbatim tag-panic line in `.tmp/encoding-int.log` (the tagged `open [arm3
/// safecrlf=true]` run). Deterministic across repeated runs and across arm order.
/// Ground truth from the same config, replayed with system git in a throwaway
/// directory the same day: `git status --porcelain` exits 0 printing `M g.txt`
/// (git's *status* does not enforce safecrlf — the check belongs to check-in), and
/// only `git add g.txt` exits 128 with `fatal: LF would be replaced by CRLF in
/// g.txt`. So the engine runs a read-only status pass that fails where the git it
/// wraps succeeds: the gix status pipeline applies the check-in filter with the
/// safecrlf round-trip check attached (`gix` 0.66 `filter.rs` wires
/// `core.safecrlf` into `crlf_roundtrip_check` for *all* pipeline conversions) and
/// gix-status folds the pipeline failure into its generic `Error::Io` display —
/// the exact sentence in the context above.
///
/// User-visible consequence: a user who deliberately set `core.safecrlf=true` —
/// precisely the population the 2.10.4 「CRLF 提交前警告」 dialog exists for —
/// cannot open the repository in the app at all: the tab dies with an
/// IO-error toast instead of showing the guarded commit dialog. Fixed
/// 2026-12-23: the read-only gix status pass overrides `core.safecrlf` to a
/// non-fatal value in its thread-local in-memory config snapshot only (never
/// written to disk); the gate's own config read still sees the real value, so
/// `assess_eol` keeps naming the block.
#[test]
fn a_safecrlf_true_repository_opens_and_the_gate_names_the_block() {
    let blocked = Fixture::new();
    blocked.seed_file("g.txt", b"g1\n");
    blocked.git(&["config", "core.autocrlf", "true"]);
    blocked.git(&["config", "core.safecrlf", "true"]);
    blocked.write_bytes("g.txt", b"g2\n");
    let rt = router();
    let repo_id = open_tagged(&rt, &blocked, "safecrlf=true defect");
    grant(&rt, &repo_id);
    match rt
        .assess_eol(&repo_id, &["g.txt".to_string()])
        .expect("assess on safecrlf=true")
    {
        EolAssessmentDto::Assessed {
            flagged,
            blocks_commit,
            ..
        } => {
            assert!(!flagged.is_empty(), "the LF file converts; got {flagged:?}");
            assert!(
                blocks_commit,
                "safecrlf=true + a flagged file = git refuses while staging, so \
                 the dialog must disable 「Commit As Is」 (domain::eol's blocks_commit \
                 rule), got {flagged:?}"
            );
        }
        other => panic!("expected an assessment that names the block, got {other:?}"),
    }
}
