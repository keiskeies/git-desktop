//! System-git fallback read lane plus the network sync lane.
//!
//! - `CliGit` implements `GitRead` for repositories the primary (gix) engine
//!   cannot serve (corrupt caches, features libgit2/gix lack) and acts as the
//!   parity oracle for adapter tests (4.12.8).
//! - `CliSync` implements `GitSync`: push/fetch/pull and remote management need
//!   the user's real credentials, ssh-agent and proxy configuration, so they
//!   shell out to git and never touch the index or HEAD (D3, 4.12.3).
//! - `GitCli` implements the repository-less `GitClone` port (2.11.1); `CliSync`
//!   delegates to it so a clone uses the same configured executable.
//!
//! Every invocation uses an argument array (never a shell string, 4.10), runs
//! with `CREATE_NO_WINDOW` on Windows, decodes stdout as UTF-8 with a lossy
//! fallback, and surfaces stderr only as `GitError::context` (2.10.4).

use crate::api::GitProbeDto;
use crate::domain::argv::PATHSPEC_LITERAL;
use crate::domain::change::{Change, ChangeKey, ChangeKind, ConflictState, Stage};
use crate::domain::config::ScopedValue;
use crate::domain::credentials::{
    credential_helper_values, CredentialHelperScope, CredentialSource, SyncCredentialPlan,
    CONFIG_INCLUDES_ARG, CRED_FILL_VERB, CRED_HELPER_KEY,
};
use crate::domain::divergence::Divergence;
use crate::domain::eol::{
    build_attr_request, fold_attr_records, parse_check_attr_stream, EolAttributes, QUERY_ATTRIBUTES,
};
use crate::domain::errorscan::{self, GitFailure, Recovery};
use crate::domain::history_order::HistoryWalk;
use crate::domain::identity::{parse_config_list_scoped, IdentityLayers};
use crate::domain::ids::{Oid, RepoPath};
use crate::domain::ignored::{IgnoreRule, IgnoredFile, IgnoredListing};
use crate::domain::logwalk::{CommitMeta, PathTouch, PathTouchReport};
use crate::domain::patch::IndexMode;
use crate::domain::remote::RemoteConfig;
use crate::domain::repair::{self, ConfigRepair, ConfigScope};
use crate::domain::restore;
use crate::domain::stash::{parse_list_row, StashEntry};
use crate::domain::state::GitOpFlags;
use crate::domain::submodule::{
    attach_registrations, classify_submodule_error, fill_deviation, fold_submodule_config, link,
    parse_dirty_submodule_paths, parse_gitlink_listing, parse_gitmodules, parse_submodule_status,
    submodule_sync_args, submodule_update_args, CommitDeviation, StatusPrefix,
    SubmoduleConfigError, SubmoduleError, SubmoduleRequestError, SubmoduleState,
    SubmoduleStatusLine, SubmoduleUpdate, GITMODULES_PATH, SUBMODULE_CONFIG_PATTERN,
};
use crate::domain::sync::{FailedRemote, FetchOutcome, PullOptions, PullStrategy};
use crate::domain::trace::TraceSink;
use crate::domain::trust::{self, TrustReport};
use crate::domain::update::{
    parse_branch_track_rows, parse_prune_report, BranchTrackRow, PruneMode,
};
use crate::domain::watchlane::{
    config_env, daemon_reports_not_watching, daemon_reports_watching, understands_boolean_option,
    Capability, CapabilityCell, WatchPolicy, FSMONITOR_STATUS_ARGV, FSMONITOR_STOP_ARGV,
    FSMONITOR_VALUE_WATCH,
};
use crate::domain::worktree::{
    classify_worktree_error, dirty_state_from_status, parse_worktree_list, worktree_add_args,
    worktree_remove_args, WorktreeAdd, WorktreeDirtiness, WorktreeEntry, WorktreeRequestError,
};
use crate::ports::{
    BlameLine, BlamePrevious, BlobBytes, ChangeCountsResult, ChangedFile, CommitDetail,
    CommitGraphWrite, ConfigRepairOutcome, ConflictStages, ConsoleOutput, EntryModesResult,
    EolAttrRows, EolConfigRaw, FsckOutput, GitClone, GitError, GitRead, GitSubmodule, GitSync,
    GitWorktree, GraphArtefact, HeadInfo, IgnoredFilesResult, ModeSource, PushOutcome, PushReport,
    RefCategory, RefInfo, ReflogEntry, RemoteProgress, SubmoduleListResult, SubmoduleRows,
    TagPushMode, TreeEntries, Upstream, WorktreeBytes, E_CONFIG_FAILED, E_CONFIG_UNSAFE,
    E_GIT_FAILED, E_INVALID_OBJECT, E_UNKNOWN_REVISION, KEY_AUTOCRLF, KEY_EOL, KEY_SAFE_CRLF,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// Interval at which an interruptible network spawn looks at its cancellation flag
/// while the child is running (DESIGN.md 4.12.4: "取消 … shell git 可 kill").
///
/// It bounds exactly one thing: the delay between the Stop press and `kill`. Two
/// published numbers place the ceiling — the 50 ms click-to-response budget (§3
/// 操作反馈) applies to the feedback of the press, and a Stop on a network operation is
/// judged against the round trip it aborts (git's own credential helper round trip is
/// ~35 ms, DESIGN.md D36), not against a repaint. The floor is not ours to choose: the
/// Windows system clock resolution defaults to ~15.6 ms, so a shorter interval cannot
/// be delivered by `sleep` and would only add wakeups. 20 ms is the smallest interval
/// that is inside the response budget *and* representable, and one
/// sleep-plus-`try_wait` pair per interval costs nothing measurable next to a spawn.
const CANCEL_POLL_MS: u64 = 20;

/// Which flag a spawn on this adapter polls for Stop.
///
/// Interior mutability rather than a bare `Arc<AtomicBool>` field because the two ports
/// this file implements disagree about ownership: [`crate::ports::GitSync`] mutates
/// through `&mut self` while [`crate::ports::GitClone`] is `&self` (its clone methods
/// cannot take `&mut`). Sharing one cell means both ports arm *the same* authority for
/// the operation they are about to run, so a lane can never hold two notions of "was Stop
/// pressed" — which matters because the same `CliSync` is both the sync lane and a clone
/// lane.
///
/// A cell holds the flag of the operation currently in flight. Reads clone the `Arc`, so
/// a spawn keeps the flag it started with even if a later operation re-arms the cell;
/// the session mutex serialises operations on one lane, so that cannot happen today, but
/// the property costs nothing and prevents a Stop press from leaking into the next
/// operation if that serialisation is ever relaxed.
#[derive(Default)]
struct CancellationCell(std::sync::Mutex<Arc<std::sync::atomic::AtomicBool>>);

impl CancellationCell {
    /// A cell holding a fresh, unset flag: "nobody pressed Stop".
    fn new() -> Self {
        Self(std::sync::Mutex::new(Arc::new(
            std::sync::atomic::AtomicBool::new(false),
        )))
    }

    /// Installs the flag of the operation about to run.
    fn arm(&self, cancelled: Arc<std::sync::atomic::AtomicBool>) {
        let mut guard = self.lock();
        *guard = cancelled;
    }

    /// The flag a spawn about to run should poll.
    ///
    /// A poisoned mutex means a previous writer panicked while holding it. The recovery
    /// is a fresh unset flag: the stored value is a single bit with no invariant a panic
    /// can corrupt, and guessing "cancelled" would silently drop a user's push, whereas
    /// guessing "not cancelled" only lets an operation that was already orphaned finish.
    fn flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        Arc::clone(&self.lock())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Arc<std::sync::atomic::AtomicBool>> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// The execution-trace sink of the spawn currently in flight on this lane
/// (DESIGN.md 4.12.8 「记录所有 shell 调用」).
///
/// A cell here rather than timing at the trait-method level because the
/// duration a trace line reports can only be measured *inside*
/// [`run_spawn_inner`]: that is where the child is spawned and reaped, and any
/// outer wrapper would time its own bookkeeping (lock acquisition, the session
/// mutex) as part of the command's cost. The cell is how a lane's trait method
/// hands the sink down to that free function without every helper growing a
/// store parameter of its own.
///
/// `Default` is the disabled sink — the ordinary state, since most spawns
/// (snapshot polls, status bar) belong to no job. Reads clone the `Arc` inside
/// [`TraceSink`], so a spawn keeps the sink it started with even if a later
/// operation re-arms the cell; the session mutex serialises operations on one
/// lane, but the property costs nothing and keeps a finished job's store from
/// capturing the next operation's output if that serialisation is relaxed.
#[derive(Default)]
struct TraceSinkCell(std::sync::Mutex<TraceSink>);

impl TraceSinkCell {
    /// A cell holding the disabled sink: "record nothing".
    fn new() -> Self {
        Self(std::sync::Mutex::new(TraceSink::empty()))
    }

    /// Installs the sink of the operation about to run.
    fn arm(&self, sink: TraceSink) {
        let mut guard = self.lock();
        *guard = sink;
    }

    /// The sink a spawn about to run should record into.
    ///
    /// A poisoned mutex goes to a fresh disabled sink rather than the value the
    /// panicking writer left behind: a trace is diagnostics, and dropping one
    /// operation's records beats trusting a possibly half-written sink to be
    /// the right one.
    fn sink(&self) -> TraceSink {
        match self.0.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => {
                std::mem::drop(poisoned.into_inner());
                TraceSink::empty()
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TraceSink> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// `git push` destination fallback when nothing else is configured; only used
/// as the push target, never invented as an upstream.
const DEFAULT_REMOTE: &str = "origin";

/// ASCII unit separator (0x1f), used as the `%x1f` field separator in pretty
/// formats. It cannot appear in ref names, selectors or commit subjects that git
/// renders, so splitting on it is unambiguous (domain::stash::parse_list_row
/// relies on the same convention).
const FIELD_SEP: char = '\u{1f}';

/// `git pull` exits 1 when the merge/rebase stopped on conflicts: a normal
/// outcome, not a failure (2.10.1). Every other non-zero code is an error.
const EXIT_CONFLICT: i32 = 1;

/// Lowercased stderr fragments git emits for credential/SSH failures (2.10.4).
const AUTH_MARKERS: &[&str] = &[
    "authentication failed",
    "could not read username",
    "could not read password",
    "permission denied (publickey)",
    "publickey",
    "terminal prompts disabled",
];

/// Lowercased stderr fragments for transport/proxy/DNS failures (2.10.4).
/// "Could not read from remote repository" is deliberately absent: git also
/// prints it for a plain "path does not exist", which is not a network fault.
const NETWORK_MARKERS: &[&str] = &[
    "could not resolve host",
    "could not resolve hostname",
    "failed to connect",
    "connection refused",
    "connection timed out",
    "network is unreachable",
    "unable to access",
    "ssl",
    "certificate",
    "proxy",
    "timeout",
];

/// NUL-separated commit fields shared by `log` and `commit_meta`; `%B` is the
/// full message and must stay last. `%x1e` terminates each record so bodies with
/// newlines stay unambiguous.
///
/// Every use must pass it as `--format=<this>%x1e`, never as a bare argv: git resolves a
/// bare argument as a revision first, and measured (`git log --topo-order '%H…' a..b` on a
/// two-commit repo) it exits 128 with 「ambiguous argument … unknown revision」. A pattern
/// is one missing `--format=` away from being a repository-shaped error.
const META_FORMAT: &str = "%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ce%x00%ct%x00%s%x00%B";

/// Detail variant: `%T` (tree) follows the commit time.
const DETAIL_FORMAT: &str = "%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ce%x00%ct%x00%T%x00%B";

/// Record header for a batched probe that only needs to know *which* commit a
/// block of paths belongs to — [`GitRead::commits_touch_paths`].
const OBJECT_ID_FORMAT: &str = "%H";

struct GitOutput {
    success: bool,
    /// `None` when the child died on a signal (not possible on Windows).
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
    command: String,
    /// Spawn-to-reap wall clock, measured by [`run_inner`] where the child's lifetime
    /// actually is bracketed. The trace and the Git console's 耗时 (DESIGN.md 4.12.8)
    /// both read this rather than starting a second clock higher up, which would time
    /// the calling lane's own work as if it were git's.
    duration_ms: u64,
}

impl GitOutput {
    fn text(&self) -> String {
        decode_locale(&self.stdout)
    }

    /// "command: stderr" for `GitError::context` (2.10.4). The command line is
    /// built from an argument array, so it never came through a shell.
    ///
    /// Both halves go through [`scrub_credentials`] because this string is the
    /// only error text the UI shows and the only thing a diagnostic bundle
    /// carries (DESIGN.md 4.10: no credential in a log at any layer). A remote
    /// URL may legitimately be `https://user:token@host/…` — git tolerates it
    /// and people write it — and it reaches this string twice: as an argument
    /// of the command we spawned, and quoted inside git's own stderr
    /// (`fatal: unable to access '<url>': …`). Text with no credential comes
    /// back byte-identical, so the common error is unaffected.
    fn context(&self) -> String {
        let command = crate::domain::urlmask::scrub_credentials(&self.command);
        if self.stderr.is_empty() {
            command
        } else {
            format!(
                "{command}: {}",
                crate::domain::urlmask::scrub_credentials(&self.stderr)
            )
        }
    }

    /// Every non-zero system-`git` result that reaches the user (2.10.4).
    ///
    /// The default stays the generic `E_GIT_FAILED`/`error.git_failed` pair and
    /// only a *recognised* diagnosis replaces it, which makes this a strict
    /// improvement over the pre-classifier behaviour: a diagnosis the corpus
    /// never covered produces exactly the error this function used to build, so
    /// no call site can regress. Recognition shows up as the diagnosis answering
    /// with a code of its own, so the code is required to differ from the generic
    /// one — [`Diagnosis::Unknown`] already answers with that pair, and stating
    /// the condition keeps the intent legible if a future arm reuses
    /// `error.git_failed`.
    ///
    /// Two lane fallbacks deliberately ignore this error and must keep their own
    /// wording: the worktree and submodule classifiers answer with the
    /// panel-specific `worktree.failed`/`submodule.failed` keys they own, and
    /// they call [`GitError::new`] directly rather than reaching here.
    ///
    /// The stdout of the failed command is handed over as raw bytes: rules
    /// 27/28 read stdout because the conflict stop, the rebase stop and a
    /// no-op commit all report rc 1 with *empty* stderr, and without stdout the
    /// classifier degrades those three to `Unknown` rather than guessing — which
    /// is the same dialog the user saw before this interception.
    ///
    /// `code` is `None` when the child died on a signal (unix only). `-1` is
    /// passed instead of inventing a code: it matches no rule, so a killed
    /// child keeps the generic error. Deriving 128 + signal would need the
    /// platform's signal number, which `std::process::ExitStatus` does not
    /// expose portably, and the unix crash path has its own reporting lane.
    fn failure(&self) -> GitError {
        let diagnosis = errorscan::classify(
            &GitFailure::new(
                self.code.unwrap_or(-1),
                // Classified *after* scrubbing, like every other string this
                // type produces (4.10): a credential in a remote URL is the one
                // thing that must not leave this process, and the marker list
                // never reads a userinfo, so scrubbing cannot cost a match.
                crate::domain::urlmask::scrub_credentials(&self.stderr).as_bytes(),
            )
            .with_stdout(&self.stdout),
        );
        let code = diagnosis.error_code();
        // Substitute only when the diagnosis names a *specific* error. `E_OK` is
        // `Diagnosis::Success`'s sentinel — a zero exit is never a failure
        // (errorscan rule 1), and `failure()` is only documented for non-zero
        // results, so ruling it out here keeps a future caller that forgets the
        // success check from surfacing 「no error」 as an error. `E_GIT_FAILED`
        // is `Diagnosis::Unknown`'s code, and substituting it would be a no-op
        // written as if it were a decision.
        if code == crate::ports::E_GIT_FAILED || code == crate::ports::E_OK {
            return GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                .with_context(self.context());
        }
        GitError::new(code, diagnosis.message_key())
            .with_context(self.context())
            .with_recovery(diagnosis.recovery())
    }
}

/// Minimum system git version (DESIGN.md 4.10 "Git 环境"): 2.30 is the floor
/// because that is the first release where `status --porcelain=v2` reports
/// submodule and worktree state the read lane depends on; 2.38+ is recommended
/// for `--sort=-committerdate` stability on huge repositories.
pub const MIN_GIT_MAJOR: u32 = 2;
pub const MIN_GIT_MINOR: u32 = 30;
/// Recommended version (DESIGN.md 4.10 "推荐 2.38+"): 2.38 hardened the
/// sort-based log walk and completed the status2/fsmonitor fixes the status
/// lane leans on, so anything below it works but is worth flagging.
pub const RECOMMENDED_GIT_MAJOR: u32 = 2;
pub const RECOMMENDED_GIT_MINOR: u32 = 38;

/// Map a parsed version onto the support verdict.
pub fn classify_version(major: u32, minor: u32) -> crate::api::GitSupportDto {
    use crate::api::GitSupportDto;
    if major > RECOMMENDED_GIT_MAJOR
        || (major == RECOMMENDED_GIT_MAJOR && minor >= RECOMMENDED_GIT_MINOR)
    {
        GitSupportDto::Recommended
    } else if major > MIN_GIT_MAJOR || (major == MIN_GIT_MAJOR && minor >= MIN_GIT_MINOR) {
        GitSupportDto::Supported
    } else {
        GitSupportDto::Unsupported
    }
}

/// `git version 2.45.2.windows.1` / `... 2.30.0` / `... 2.39` -> (major, minor).
pub fn parse_git_version(text: &str) -> Option<(u32, u32)> {
    version_pair(text.trim().strip_prefix("git version")?)
}

/// The leading numeric run of a *bare* dotted version (`2.45.2.windows.1`,
/// `2.39.5 (Apple Git-154)`) -> (major, minor), with a missing minor read as 0.
///
/// Split from [`parse_git_version`] because the watch lane resolves its version through
/// [`probe_cached`], whose `version` field is already the bare form — re-adding the
/// `git version ` prefix just to strip it again would be a lie about the data's shape.
fn version_pair(head: &str) -> Option<(u32, u32)> {
    // "2.45.2.windows.1" / "2.39.5 (Apple Git-154)": only the leading numeric
    // run matters, so cut at the first character that cannot be part of it.
    let head = head
        .trim()
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()?;
    let mut numbers = head.split('.').filter_map(|part| part.parse::<u32>().ok());
    let major = numbers.next()?;
    let minor = numbers.next().unwrap_or(0);
    Some((major, minor))
}

/// `git --version` for the configured executable, plus the support verdict.
pub fn probe(program: &Path) -> GitProbeDto {
    let base = GitProbeDto {
        program: program.to_string_lossy().to_string(),
        version: None,
        verdict: crate::api::GitSupportDto::default(),
        minimum: format!("{MIN_GIT_MAJOR}.{MIN_GIT_MINOR}"),
        recommended: format!("{RECOMMENDED_GIT_MAJOR}.{RECOMMENDED_GIT_MINOR}"),
        error_key: None,
    };
    match run_in(program, None, &["--version"], &TraceSink::empty()) {
        Err(error) => GitProbeDto {
            error_key: Some(error.message_key.to_string()),
            ..base
        },
        Ok(output) if !output.success => GitProbeDto {
            error_key: Some("error.git_failed".to_string()),
            ..base
        },
        Ok(output) => match parse_git_version(&output.text()) {
            None => GitProbeDto {
                error_key: Some("error.git_unparsable_version".to_string()),
                ..base
            },
            Some((major, minor)) => GitProbeDto {
                version: Some(format!("{major}.{minor}")),
                verdict: classify_version(major, minor),
                ..base
            },
        },
    }
}

/// The executable to run: `settings.git.git_path` when set, otherwise `git`
/// from PATH (DESIGN.md 4.10 "设置页可手动切换").
pub fn resolve_program(configured: Option<&str>) -> PathBuf {
    match configured.map(str::trim).filter(|text| !text.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from("git"),
    }
}

/// Shared handle to the git executable. One handle per process, cloned into
/// every adapter, so changing `settings.git.git_path` takes effect on the next
/// command without closing and re-opening the repositories (2.13.1).
pub type GitProgram = Arc<std::sync::Mutex<PathBuf>>;

/// New handle from the raw setting (None/blank means `git` from PATH).
pub fn shared_program(configured: Option<&str>) -> GitProgram {
    Arc::new(std::sync::Mutex::new(resolve_program(configured)))
}

/// Point a handle at another executable (settings.git.git_path changed). The
/// value is normalized the same way as at startup, so clearing the setting
/// returns to `git` from PATH.
pub fn set_program(handle: &GitProgram, configured: Option<&str>) {
    let next = resolve_program(configured);
    let mut guard = handle
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if *guard != next {
        *guard = next;
        // The old executable is no longer relevant; re-probe on next use.
        clear_probe_cache();
    }
}

/// Executable a handle currently points at (settings page, diagnostics).
pub fn program_of(handle: &GitProgram) -> PathBuf {
    current_program(handle)
}

/// Probe the executable a handle points at. The shell asks about the handle,
/// never about a path it extracted itself, so there is one source of truth.
pub fn probe_handle(handle: &GitProgram) -> GitProbeDto {
    probe_cached(&current_program(handle))
}

/// Current value of a handle. A poisoned lock keeps the configured path rather
/// than silently falling back to another executable.
fn current_program(handle: &GitProgram) -> PathBuf {
    handle
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Locate a usable git when `git` is not reachable on PATH (DESIGN.md 4.10
/// "PATH → 常见安装路径"). Returns None when PATH already works (the common case)
/// or when nothing usable was found; the caller then keeps `git` and the
/// probe surfaces error.git_not_found to the user.
///
/// Windows installers place the CLI-first binary in `bin`\ and the wrapper
/// in `cmd`\; `PROGRAMFILES(X86)` covers 32-bit installs on 64-bit Windows and
/// scoop shims cover the common developer install. A registry lookup
/// (GitForWindows\\GitPath) would add a third source; these directories cover
/// the same installs without a registry dependency in the read lane.
pub fn discover() -> Option<PathBuf> {
    if spawnable(Path::new("git")) {
        return None;
    }
    // The well-known install locations below are Windows-only, so on other
    // platforms this vector stays empty and never needs mutation.
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        for variable in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Some(dir) = std::env::var_os(variable) {
                let base = PathBuf::from(dir);
                candidates.push(base.join("Git").join("bin").join("git.exe"));
                candidates.push(base.join("Git").join("cmd").join("git.exe"));
            }
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            candidates.push(
                PathBuf::from(home)
                    .join("scoop")
                    .join("shims")
                    .join("git.exe"),
            );
        }
    }
    candidates
        .into_iter()
        .filter(|candidate| candidate.is_file())
        .find(|candidate| spawnable(candidate))
}

/// A candidate is usable when it runs and meets the minimum version.
fn spawnable(program: &Path) -> bool {
    !matches!(
        probe_cached(program).verdict,
        crate::api::GitSupportDto::Unsupported
    )
}

// ---------------------------------------------------------------------------
// SSH host-key lane (DESIGN.md 2.10.4 「Host key verification failed → 指纹对话框」)
// ---------------------------------------------------------------------------
//
// The sync lane's *failure* half already exists: `domain::errorscan` turns git's
// `Host key verification failed.` stderr into `Recovery::ReviewHostKey`. These
// helpers are the *dialog* half: they run the same OpenSSH binaries the user's
// ssh is (see the resolution rules on [`resolve_ssh_tools`]) to offer the
// remote's fingerprint and to write the acceptance, and they are the only
// place in the engine that touches `~/.ssh/known_hosts`.
//
// Why separate binaries instead of `GIT_SSH_COMMAND`: git splits that variable
// on whitespace before exec, so a program path containing a space dies as
// `C:/Program: No such file or directory` (measured, `.tmp/hostkey/probe.log`
// S25), and msys git does not honour quoting. Spawning argv directly through
// the same pipe discipline as every git child avoids the entire class.

/// The ssh binaries the host-key lane runs, resolved once per call from the
/// *configured git* so the lane follows `settings.git.git_path` exactly like
/// the sync lane follows it (DESIGN.md 4.10 「复用系统 OpenSSH」).
///
/// Basis for the candidate order, all measured on this machine:
/// - Git for Windows keeps ssh in `<install>\usr\bin` while git lives in
///   `<install>\cmd` or `<install>\bin` (`cmd\git.exe` and `bin\git.exe` are
///   hardlinks to the same file here, both 45 400 bytes, and
///   `usr\bin\ssh.exe`/`ssh-keyscan.exe`/`ssh-keygen.exe` are the binaries the
///   sync lane's ssh actually executes).
/// - A ucrt64-style install (scoop `git-ucrt64`, present on this box at
///   `\ucrt64\bin\git.exe`) ships **no** ssh next to git — the search must not
///   stop at "next to git" or that install would never find a scanner.
/// - Bare names are the last resort and always attempted: PATH may know ssh
///   even when no candidate file exists.
struct SshTools {
    keyscan: PathBuf,
    keygen: PathBuf,
}

/// Resolve one ssh tool by name against the configured git executable (see
/// [`SshTools`] for the measured layout basis). Never fails: with no usable
/// candidate the bare name is kept and the *spawn* reports
/// `error.git_not_found`-style unavailability through [`run_spawn_inner`]'s
/// mapping.
fn resolve_ssh_tool(git_program: &Path, name: &str) -> PathBuf {
    let exe_name = if cfg!(windows) && !name.ends_with(".exe") {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    // <install>\usr\bin — reached as parent/usr/bin from `bin\git.exe` and as
    // grandparent/usr/bin from `cmd\git.exe`; a non-git absolute path simply
    // finds nothing here and falls through.
    for up in 1..=2 {
        let mut dir = git_program.parent().map(PathBuf::from);
        for _ in 1..up {
            dir = dir.and_then(|d| d.parent().map(PathBuf::from));
        }
        if let Some(dir) = dir {
            candidates.push(dir.join("usr").join("bin").join(&exe_name));
        }
    }
    // Same directory as git: covers installs where ssh really is next to it.
    if let Some(dir) = git_program.parent() {
        candidates.push(dir.join(&exe_name));
    }
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn resolve_ssh_tools(git_program: &Path) -> SshTools {
    SshTools {
        keyscan: resolve_ssh_tool(git_program, "ssh-keyscan"),
        keygen: resolve_ssh_tool(git_program, "ssh-keygen"),
    }
}

/// The `~/.ssh/known_hosts` a spawn from *this process* will read and write.
///
/// Measured (probe.log S29/S30/S36/S37): the sync lane's ssh resolves `~` from
/// `HOME` **when the parent already provides one** (an engine spawn does not —
/// git then injects the Windows account profile into its ssh child, S36), and
/// a Rust parent on Windows resolves the same profile from `USERPROFILE` while
/// ignoring an msys-style `HOME` (S29: HOME pointing into a temp dir was
/// ignored by the msys bash parent, ssh still opened
/// `C:\Users\<user>\.ssh\known_hosts`). So from the engine's own environment
/// `USERPROFILE` first, `HOME` as fallback, is the same file the ssh child of
/// the next push opens — one file, two spellings.
fn ssh_known_hosts_path() -> Option<PathBuf> {
    let home = {
        #[cfg(windows)]
        {
            std::env::var_os("USERPROFILE")
                .filter(|value| !value.is_empty())
                .or_else(|| std::env::var_os("HOME").filter(|value| !value.is_empty()))
        }
        #[cfg(not(windows))]
        {
            std::env::var_os("HOME").filter(|value| !value.is_empty())
        }
    }?;
    Some(PathBuf::from(home).join(".ssh").join("known_hosts"))
}

/// Run one ssh-lane child (keyscan/keygen) with the same discipline as a git
/// child: piped stdio, pinned C locale through `run_spawn_inner`,
/// `CREATE_NO_WINDOW`, closed stdin. `label` is the display name used in
/// error context, never a secret (these tools take hosts and key files only).
fn run_ssh_tool(
    program: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    run_spawn_inner(program, None, args, stdin, &[], cancel, sink).map_err(|error| {
        // `run_spawn_inner` reports every spawn failure as git-unavailable with
        // the program path; re-key it so the dialog never blames git for a
        // missing ssh (2.10.4: the message must name what actually failed).
        // The original context, which embeds the real OS error, is kept.
        if error.code == crate::ports::E_GIT_UNAVAILABLE {
            GitError::new(crate::ports::E_SSH_UNAVAILABLE, "hostkey.tool_unavailable").with_context(
                format!(
                    "{}: {}",
                    program.display(),
                    error.context.unwrap_or_default()
                ),
            )
        } else {
            error
        }
    })
}

/// `ssh-keygen -l -f -` on one known_hosts-format line, both hash spellings
/// (the exact two commands measured in probe.log S2/S36). The MD5 pass is a
/// display extra: if SHA256 parses and MD5 does not, the SHA256 still stands.
fn fingerprint_known_hosts_line(
    keygen: &Path,
    line: &str,
    sink: &TraceSink,
) -> Result<(u32, String, Option<String>), GitError> {
    let listing = run_ssh_tool(
        keygen,
        &["-l", "-f", "-"],
        Some(line.as_bytes()),
        None,
        sink,
    )?;
    if !listing.success {
        return Err(
            GitError::new(crate::ports::E_SSH_OUTPUT, "hostkey.tool_output")
                .with_context(listing.context()),
        );
    }
    let text = listing.text();
    let line_out = text
        .lines()
        .find_map(crate::domain::hostkey::parse_keygen_listing)
        .ok_or_else(|| {
            GitError::new(crate::ports::E_SSH_OUTPUT, "hostkey.tool_output")
                .with_context(listing.context())
        })?;
    let (bits, sha256, _, _) = line_out;
    let md5 = run_ssh_tool(
        keygen,
        &["-E", "md5", "-l", "-f", "-"],
        Some(line.as_bytes()),
        None,
        sink,
    )
    .ok()
    .filter(|output| output.success)
    .and_then(|output| {
        output
            .text()
            .lines()
            .find_map(crate::domain::hostkey::parse_keygen_listing)
    })
    .map(|(_, hash, _, _)| hash);
    Ok((bits, sha256, md5))
}

fn run(
    program: &Path,
    root: &Path,
    args: &[&str],
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    run_in(program, Some(root), args, sink)
}

/// `cwd: None` inherits the caller's working directory; clone needs that because
/// it runs before any repository exists (2.11.1).
fn run_in(
    program: &Path,
    cwd: Option<&Path>,
    args: &[&str],
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    run_spawn(program, cwd, args, None, &[], sink)
}

/// Spawns a network command under a [`SyncCredentialPlan`]: the plan's `-c` pairs
/// go in front of the subcommand and its environment variables are exported into
/// the child.
///
/// This is the *only* spawn path a credential may travel through, and it takes the
/// plan rather than a secret so that no call site can hand over a password without
/// also going through the helper-list reset (domain::credentials).
///
/// `cancel` is the Stop button for the operation about to run: `Some` makes the child
/// killable (DESIGN.md 4.12.4 "shell git 可 kill"), `None` lets it run to completion. The
/// auto-fetch tick passes `None` because nothing can stop it; every user-triggered
/// network command passes the flag its job carries. Passing `None` does not weaken the
/// credential plan in any way — the two halves are independent.
fn run_plan(
    program: &Path,
    cwd: Option<&Path>,
    plan: &SyncCredentialPlan,
    args: &[&str],
    cancel: Option<&std::sync::atomic::AtomicBool>,
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    let mut argv: Vec<&str> = Vec::with_capacity(args.len() + 2);
    // Borrowing from a temporary Vec would dangle, so the owned prefix keeps the
    // backing storage alive for the whole call.
    let prefix = plan.config_args();
    for arg in &prefix {
        argv.push(arg.as_str());
    }
    argv.extend_from_slice(args);
    let env = plan.env_overrides();
    match cancel {
        Some(flag) => run_spawn_cancellable(program, cwd, &argv, &env, flag, sink),
        None => run_spawn(program, cwd, &argv, None, &env, sink),
    }
}

/// `stdin` is written from a helper thread: `wait_with_output` drains stdout
/// concurrently, so a large batch payload cannot deadlock against the pipe
/// buffer (the writer blocks while the child drains, never both at once).
/// The handle is dropped by the thread after the write, which is how the child
/// sees EOF -- `--stdin` readers wait for it before exiting.
fn run_with_stdin(
    program: &Path,
    cwd: Option<&Path>,
    args: &[&str],
    stdin: Option<&[u8]>,
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    run_spawn(program, cwd, args, stdin, &[], sink)
}

/// [`run_plan`] plus a stdin payload.
///
/// Currently unused by the sync lane: the credential-protocol spawn deliberately does
/// *not* go through this path, because a plan always resets the helper list and a
/// protocol spawn needs the user's own helpers replayed behind that reset
/// ([`CliSync::credential_protocol_args`]). It stays because it is the only correct
/// shape for any future spawn that must carry both a secret and a stdin payload, and
/// `#[allow(dead_code)]` marks that as a deliberate seam rather than leftover code.
#[allow(dead_code)]
fn run_plan_with_stdin(
    program: &Path,
    cwd: Option<&Path>,
    plan: &SyncCredentialPlan,
    args: &[&str],
    stdin: &[u8],
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    let prefix = plan.config_args();
    let mut argv: Vec<&str> = Vec::with_capacity(args.len() + prefix.len());
    for arg in &prefix {
        argv.push(arg.as_str());
    }
    argv.extend_from_slice(args);
    run_spawn(
        program,
        cwd,
        &argv,
        Some(stdin),
        &plan.env_overrides(),
        sink,
    )
}

/// `true` when one of the newline-separated lines in a credential-protocol reply
/// starts with `prefix`.
///
/// Line-anchored rather than a plain substring search: the reply echoes the query
/// fields back, so a host named e.g. `username.example` would satisfy a naive
/// `stdout.contains("username=")` without any helper having supplied a username.
/// Operates on bytes so the secret half is never decoded into a `String` that then
/// has to be remembered to drop (4.10).
fn contains_line_prefix(stdout: &[u8], prefix: &[u8]) -> bool {
    stdout.split(|byte| *byte == b'\n').any(|line| {
        line.strip_suffix(&[b'\r'][..])
            .unwrap_or(line)
            .starts_with(prefix)
    })
}

fn run_spawn(
    program: &Path,
    cwd: Option<&Path>,
    args: &[&str],
    stdin: Option<&[u8]>,
    env: &[(String, String)],
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    run_spawn_inner(program, cwd, args, stdin, env, None, sink)
}

/// As [`run_spawn`], but watching `cancel` while the child runs and killing it when the
/// flag is set.
///
/// Only the network lane uses this. A local command is short enough that killing it
/// would cost more than waiting for it, and every local write is a mutation whose
/// halfway state (index lock held, ref half-written) is worse than the few milliseconds
/// the user waits.
fn run_spawn_cancellable(
    program: &Path,
    cwd: Option<&Path>,
    args: &[&str],
    env: &[(String, String)],
    cancel: &std::sync::atomic::AtomicBool,
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    run_spawn_inner(program, cwd, args, None, env, Some(cancel), sink)
}

fn run_spawn_inner(
    program: &Path,
    cwd: Option<&Path>,
    args: &[&str],
    stdin: Option<&[u8]>,
    env: &[(String, String)],
    cancel: Option<&std::sync::atomic::AtomicBool>,
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    use std::io::Write;
    let mut command = Command::new(program);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command.args(args);
    // A terminal prompt would block the write lane forever; credential helpers
    // and the ssh agent still work.
    command.env("GIT_TERMINAL_PROMPT", "0");
    for (key, value) in env {
        command.env(key, value);
    }
    // Applied after the caller-supplied environment on purpose: this is a precondition
    // of `domain::errorscan::classify`, not a preference. That classifier recognises a
    // failure by matching fixed English fragments of git's stderr, and git translates
    // those fragments from `LC_ALL`/`LC_MESSAGES`/`LANG`. Left to the user's locale, an
    // untranslatable-but-known failure (a locked index, an unmerged path) would degrade
    // into "unknown error" on exactly the machines where the user least expects it.
    // Setting all three is required: `LC_ALL` wins over `LC_MESSAGES` which wins over
    // `LANG`, so pinning one alone leaves the others in charge when it is overridden
    // further down the priority chain. `C` rather than `C.UTF-8` because the goal is a
    // message language, and `C` is the only locale guaranteed to exist on every
    // platform's git build; payload encoding is handled separately by
    // `core.quotepath=false` and the byte-level decoders.
    command.env("LC_ALL", "C");
    command.env("LC_MESSAGES", "C");
    command.env("LANG", "C");
    // `wait_with_output` only fills `Output::stdout`/`stderr` when the streams
    // were piped -- inheriting them yields empty buffers, which the version probe
    // then reads as an unparsable version. `Command::output()` did this implicitly.
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    if stdin.is_some() {
        command.stdin(std::process::Stdio::piped());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: never flash a console window for a git child.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    // Spawn-to-reap: the trace's duration is measured here because this is the
    // only scope that brackets the child's actual lifetime (see TraceSinkCell).
    let started = std::time::Instant::now();
    let mut child = command.spawn().map_err(|error| {
        GitError::new(crate::ports::E_GIT_UNAVAILABLE, "error.git_not_found")
            .with_context(format!("{}: {error}", program.display()))
    })?;
    if let (Some(data), Some(handle)) = (stdin, child.stdin.take()) {
        let payload = data.to_vec();
        std::thread::spawn(move || {
            let mut handle = handle;
            // A closed pipe means the child decided it needs nothing more; the
            // exit status below is the authoritative signal.
            let _ = handle.write_all(&payload);
            let _ = handle.flush();
        });
    }
    let Some(cancel) = cancel else {
        let output = child.wait_with_output().map_err(|error| {
            GitError::new(crate::ports::E_GIT_UNAVAILABLE, "error.git_not_found")
                .with_context(format!("{}: {error}", program.display()))
        })?;
        let duration_ms = started.elapsed().as_millis() as u64;
        let result = GitOutput {
            success: output.status.success(),
            code: output.status.code(),
            stdout: output.stdout,
            stderr: decode_locale(&output.stderr).trim().to_string(),
            command: format!("git {}", args.join(" ")),
            duration_ms,
        };
        if sink.is_enabled() {
            sink.record(
                program,
                args,
                result.code,
                duration_ms,
                trace_output(&result.stdout, &result.stderr),
            );
        }
        return Ok(result);
    };
    // The pipes are drained by reader threads *while* the child runs, because `fetch`
    // and `push` write their progress to stderr and a 64 KB burst is ordinary there:
    // collecting only after `wait` would deadlock against the pipe buffer. EOF arrives
    // when the child exits, or the instant it is killed.
    fn drain<R>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>>
    where
        R: std::io::Read + Send + 'static,
    {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            if let Some(mut pipe) = pipe {
                // A read error is a truncated log, not a failed command: the exit
                // status below stays the authority on whether git succeeded.
                let _ = pipe.read_to_end(&mut buffer);
            }
            buffer
        })
    }
    let stdout_thread = drain(child.stdout.take());
    let stderr_thread = drain(child.stderr.take());
    // Tracked separately from `status.code()` because on Windows a killed child
    // still reports an exit code (`Some(1)` from TerminateProcess), while the
    // trace must say "killed", i.e. no code at all. `GitOutput.code` keeps its
    // existing meaning; only the record is honest about the kill.
    let mut killed = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    // `kill` then `wait`: an unreaped child would keep the index lock
                    // and the temp files of an in-progress fetch behind it.
                    let _ = child.kill();
                    killed = true;
                    break child.wait().map_err(|error| {
                        GitError::new(crate::ports::E_GIT_UNAVAILABLE, "error.git_not_found")
                            .with_context(format!("{}: {error}", program.display()))
                    })?;
                }
                std::thread::sleep(std::time::Duration::from_millis(CANCEL_POLL_MS));
            }
            Err(error) => {
                return Err(
                    GitError::new(crate::ports::E_GIT_UNAVAILABLE, "error.git_not_found")
                        .with_context(format!("{}: {error}", program.display())),
                )
            }
        }
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr_raw = stderr_thread.join().unwrap_or_default();
    let duration_ms = started.elapsed().as_millis() as u64;
    let result = GitOutput {
        success: status.success(),
        code: status.code(),
        stdout,
        stderr: decode_locale(&stderr_raw).trim().to_string(),
        command: format!("git {}", args.join(" ")),
        duration_ms,
    };
    if sink.is_enabled() {
        sink.record(
            program,
            args,
            if killed { None } else { result.code },
            duration_ms,
            trace_output(&result.stdout, &result.stderr),
        );
    }
    Ok(result)
}

/// The trace record's `output`: stdout (lossily decoded — a trace may legitimately
/// carry binary diff payloads) followed by stderr, the same two halves the UI
/// copy buttons distinguish (DESIGN.md D112 「复制命令」「复制输出」).
/// Byte counts are bounded by `TraceLine`'s per-line budget; concatenation here
/// only needs to be non-lossy about *which half is which*.
fn trace_output(stdout: &[u8], stderr: &str) -> String {
    let mut text = String::from_utf8_lossy(stdout).into_owned();
    if !stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(stderr);
    }
    text
}

/// Git on Windows may emit output in the active OEM/ANSI code page (GBK on
/// zh-CN) or UTF-16LE (BOM). DESIGN.md 4.10 requires a fallback instead of
/// silently mangling bytes. UTF-8 is tried first because every modern git
/// configuration emits it.
fn decode_locale(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (decoded, _, _) = encoding_rs::UTF_16LE.decode(rest);
        return decoded.into_owned();
    }
    // Heuristic: UTF-16LE without BOM has NULs in the high byte of ASCII text.
    if bytes.len() >= 4 {
        let odd_nuls = bytes
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|byte| **byte == 0)
            .count();
        if odd_nuls * 3 > bytes.len() / 2 {
            let (decoded, _, _) = encoding_rs::UTF_16LE.decode(bytes);
            return decoded.into_owned();
        }
    }
    let (decoded, _, _) = encoding_rs::GBK.decode(bytes);
    decoded.into_owned()
}

/// One probe per distinct executable per process: git --version costs a process
/// spawn, which must not be paid per command (3 节预算).
fn probe_cache() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, GitProbeDto>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, GitProbeDto>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Drop cached probes (executable choice changed).
pub fn clear_probe_cache() {
    if let Ok(mut cache) = probe_cache().lock() {
        cache.clear();
    }
}

/// Cached variant of probe().
pub fn probe_cached(program: &Path) -> GitProbeDto {
    if let Ok(cached) = probe_cache().lock() {
        if let Some(hit) = cached.get(program) {
            return hit.clone();
        }
    }
    let probed = probe(program);
    if let Ok(mut cache) = probe_cache().lock() {
        cache.insert(program.to_path_buf(), probed.clone());
    }
    probed
}

/// One scope of `git config --list -z` as (lowercased key, value).
/// Scopes are read explicitly instead of asking for the effective config: the
/// settings page describes the machine, so values from whichever repository the
/// process happens to have as its working directory must not leak into it.
fn config_scope(program: &Path, scope: &str) -> Vec<(String, String)> {
    let Ok(output) = run_in(
        program,
        None,
        &["config", scope, "--list", "-z"],
        &TraceSink::empty(),
    ) else {
        return Vec::new();
    };
    if !output.success {
        return Vec::new();
    }
    decode_locale(&output.stdout)
        .split("\0")
        .filter_map(|entry| {
            let (key, value) = entry.split_once('=')?;
            let value = value.trim();
            if value.is_empty() {
                return None;
            }
            Some((key.to_ascii_lowercase(), value.to_string()))
        })
        .collect()
}

/// Effective capabilities of the configured git (DESIGN.md 4.10 "能力探测
/// lfs/ssh/gpg/credential helper 设置页可见"). Reads git's own answers: the probe
/// never executes a program it read out of the user configuration, because a
/// settings page must not become a code-execution path.
pub fn capabilities(program: &Path) -> crate::api::GitCapabilitiesDto {
    // System first so a user-level value wins on single-valued keys.
    let mut config = config_scope(program, "--system");
    config.extend(config_scope(program, "--global"));
    let pick = |want: &str| {
        config
            .iter()
            .rev()
            .find(|(key, _)| key == want)
            .map(|(_, value)| value.clone())
    };
    let mut credential_helpers: Vec<String> = config
        .iter()
        .filter(|(key, _)| key == "credential.helper")
        .map(|(_, value)| value.clone())
        .collect();
    credential_helpers.dedup();
    // "git: 'lfs' is not a git command" exits non-zero, which is exactly the
    // answer we want: the extension is not installed.
    let lfs_version = run_in(program, None, &["lfs", "version"], &TraceSink::empty())
        .ok()
        .filter(|output| output.success)
        .map(|output| output.text().trim().to_string())
        .filter(|text| !text.is_empty());
    crate::api::GitCapabilitiesDto {
        lfs_version,
        ssh_command: pick("core.sshcommand"),
        gpg_format: pick("gpg.format"),
        gpg_program: pick("gpg.program"),
        signing_key: pick("user.signingkey"),
        credential_helpers,
        wsl_distro: detect_wsl(),
    }
}

/// First installed WSL distribution (DESIGN.md 4.10 "PATH 找不到 Git 时，探测
/// WSL 中的 git"). Detection only: a git inside a distribution sees a different
/// filesystem view (/mnt/d/...), line-ending defaults and agent setup, so it can
/// never be the executable this Windows client shells out to. The settings page
/// reports what was found and why it stays informational. None when wsl.exe is
/// absent, disabled, or has no distribution installed.
pub fn detect_wsl() -> Option<String> {
    #[cfg(windows)]
    {
        let output = run_in(
            Path::new("wsl.exe"),
            None,
            &["--list", "--quiet"],
            &TraceSink::empty(),
        )
        .ok()?;
        if !output.success {
            return None;
        }
        // The usage text and the "no installed distributions" notice are also
        // written to stdout; a distribution name never contains a '<'.
        decode_locale(&output.stdout)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.contains('<'))
            .map(str::to_string)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Capabilities of the executable a handle points at.
pub fn capabilities_of(handle: &GitProgram) -> crate::api::GitCapabilitiesDto {
    capabilities(&current_program(handle))
}

/// DESIGN.md 4.10: below the minimum version the shell lane is disabled with an
/// explicit message instead of failing with an opaque git error.
pub fn ensure_supported(program: &Path) -> Result<(), GitError> {
    let probed = probe_cached(program);
    if !matches!(probed.verdict, crate::api::GitSupportDto::Unsupported) {
        return Ok(());
    }
    let found = probed
        .version
        .clone()
        .or(probed.error_key.clone())
        .unwrap_or_else(|| "unknown".to_string());
    Err(
        GitError::new(crate::ports::E_GIT_TOO_OLD, "error.git_version_unsupported").with_context(
            format!("{}: {} (minimum {})", probed.program, found, probed.minimum),
        ),
    )
}

fn run_checked(
    program: &Path,
    root: &Path,
    args: &[&str],
    sink: &TraceSink,
) -> Result<GitOutput, GitError> {
    ensure_supported(program)?;
    let output = run(program, root, args, sink)?;
    if output.success {
        Ok(output)
    } else {
        Err(output.failure())
    }
}

/// Fallback read lane over the system `git` executable.
pub struct CliGit {
    program: GitProgram,
    root: PathBuf,
    sink: TraceSinkCell,
    /// The 「Git 文件监听」 lane: `None` until [`GitRead::attach_watch_policy`] runs, and a
    /// lane that is never attached injects nothing — byte-identical to the pre-feature behaviour,
    /// which is what every existing test of this file asserts.
    watch: Option<WatchLane>,
}

/// The attached watch state: the setting plus this repository's watcher measurement.
///
/// A pair rather than two fields because the two only ever exist together: an
/// [`CapabilityCell`] without a policy would have nothing to consult and a policy without the
/// cell could not derive daemon ownership.
struct WatchLane {
    policy: WatchPolicy,
    capability: CapabilityCell,
}

impl CliGit {
    /// Uses `git` from `PATH` (the shell stub resolves the real binary).
    pub fn new(root: &Path) -> Self {
        Self {
            program: shared_program(None),
            root: root.to_path_buf(),
            sink: TraceSinkCell::new(),
            watch: None,
        }
    }

    /// Explicit executable, used by capability probing and tests.
    pub fn with_program(root: &Path, program: impl Into<PathBuf>) -> Self {
        Self {
            program: Arc::new(std::sync::Mutex::new(program.into())),
            root: root.to_path_buf(),
            sink: TraceSinkCell::new(),
            watch: None,
        }
    }

    /// Attach to the process-wide handle so a settings change is picked up
    /// without re-opening the repository.
    pub fn with_handle(root: &Path, program: GitProgram) -> Self {
        Self {
            program,
            root: root.to_path_buf(),
            sink: TraceSinkCell::new(),
            watch: None,
        }
    }

    fn git(&self) -> PathBuf {
        current_program(&self.program)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The sink the spawn about to run should record into.
    fn spawn_sink(&self) -> TraceSink {
        self.sink.sink()
    }

    fn run(&self, args: &[&str]) -> Result<GitOutput, GitError> {
        run(&self.git(), &self.root, args, &self.spawn_sink())
    }

    fn run_checked(&self, args: &[&str]) -> Result<GitOutput, GitError> {
        self.run_checked_env(args, &[])
    }

    /// [`Self::run_checked`] plus extra environment — the shape the watch lane needs,
    /// because its injection rides git's `GIT_CONFIG_*` channel rather than a `-c`
    /// prefix (watchlane::config_env states why). With an empty `env` the spawn is
    /// identical to the plain path.
    fn run_checked_env(
        &self,
        args: &[&str],
        env: &[(String, String)],
    ) -> Result<GitOutput, GitError> {
        ensure_supported(&self.git())?;
        let output = run_spawn(
            &self.git(),
            Some(&self.root),
            args,
            None,
            env,
            &self.spawn_sink(),
        )?;
        if output.success {
            Ok(output)
        } else {
            Err(output.failure())
        }
    }

    fn run_text(&self, args: &[&str]) -> Result<String, GitError> {
        self.run_checked(args).map(|output| output.text())
    }

    fn run_text_env(&self, args: &[&str], env: &[(String, String)]) -> Result<String, GitError> {
        self.run_checked_env(args, env).map(|output| output.text())
    }

    /// [`Self::run`] plus extra environment, for a watch-injected spawn whose caller
    /// inspects `success` itself (a non-zero answer is a value there, not an error).
    fn run_env(&self, args: &[&str], env: &[(String, String)]) -> Result<GitOutput, GitError> {
        run_spawn(
            &self.git(),
            Some(&self.root),
            args,
            None,
            env,
            &self.spawn_sink(),
        )
    }

    /// (major, minor) of the executable this handle currently points at, `None` when it
    /// could not be run or did not answer in a parseable way. `None` means "not
    /// understood", which [`WatchPolicy::status_env_for`] treats exactly like "too old" —
    /// injecting a spelling the running git reads as a hook pathname is the failure
    /// `BOOLEAN_FLOOR_MAJOR` exists to make impossible, and the executable can be swapped
    /// under a live handle (see `WatchPolicy::boolean_safe`), which is why this resolves
    /// per call instead of at attach time.
    fn watch_version(&self) -> Option<(u32, u32)> {
        version_pair(probe_cached(&self.git()).version.as_deref()?)
    }

    /// Ask this repository once whether a watcher is already running. ≈7–8 ms measured
    /// (`.tmp/r81u-probe.log`, size-independent), claimed through the cell so two lanes
    /// sharing a repository pay at most one spawn. Every path that claims reaches a
    /// `record_*` call, and recording clears the claim, so nothing strands in flight.
    fn probe_watcher(&self, cell: &CapabilityCell) {
        // Once per lane: a recorded answer is what stops the next caller, and a lane that
        // lost the claim race to another thread's probe simply proceeds with `Unknown`,
        // which is a legal (speed-accepting) state for the injection.
        if cell.get() != Capability::Unknown || !cell.claim_probe() {
            return;
        }
        // Zero injection on the question itself: an injected answer would describe the
        // injection, not the repository, and the ownership derivation in
        // [`Self::watch_env`] only works on the pre-injection state
        // (`CapabilityCell::claim_probe` records why after-the-fact is too late).
        let text = match run(
            &self.git(),
            &self.root,
            &FSMONITOR_STATUS_ARGV,
            &self.spawn_sink(),
        ) {
            Ok(output) => {
                // Both streams: git prints the phrase on stdout, but a refusal for the
                // *question* (the UNC-path case) was only ever observed on stderr
                // (`.tmp/r81u-probe.log` lists the question-on-UNC as untested), and an
                // unrecognisable answer records `Unmeasurable`, which is the correct
                // answer for "git said something we cannot take at its word".
                format!("{}{}", output.text(), output.stderr)
            }
            Err(_) => {
                cell.record_unmeasurable();
                return;
            }
        };
        if daemon_reports_watching(&text) {
            cell.record_observation(true);
        } else if daemon_reports_not_watching(&text) {
            cell.record_observation(false);
        } else {
            cell.record_unmeasurable();
        }
    }

    /// The environment a status-shaped spawn should carry. Empty — the byte-identical
    /// pre-feature spawn — unless a policy is attached; otherwise the config-env channel
    /// for the pair the policy decides, with the one-shot probe given its chance first
    /// (the first injected read asks, per `CapabilityCell::claim_probe`'s placement rule).
    fn watch_env(&self) -> Vec<(String, String)> {
        let Some(lane) = &self.watch else {
            return Vec::new();
        };
        let Some((major, minor)) = self.watch_version() else {
            return Vec::new();
        };
        if !understands_boolean_option(major, minor) {
            // Below the floor the pair is `None` in every capability state, so the probe
            // would have no consumer — skip its spawn rather than pay ≈7 ms for a
            // measurement nothing will read.
            return Vec::new();
        }
        self.probe_watcher(&lane.capability);
        let Some(pair) = lane
            .policy
            .status_env_for(major, minor, lane.capability.get())
        else {
            return Vec::new();
        };
        // Ownership, derived at the moment of the decision, never guessed later: the
        // probe above answered *before* any injected status of ours ran, so a repository
        // measured `NotWatching` whose daemon appears afterwards can only have been
        // started by this injection, while one measured `Watching` already had its daemon
        // from somebody else. Asking later cannot tell the two apart — a second probe on
        // a repository whose first read started the daemon reads `Watching`, and the only
        // safe reading of that is to leave the daemon running.
        if pair.1 == FSMONITOR_VALUE_WATCH && lane.capability.get() == Capability::NotWatching {
            lane.capability.mark_started_by_us();
        }
        config_env(&[pair])
    }

    /// Paths the index holds in stages 1/2/3, i.e. every unmerged path.
    ///
    /// One extra spawn per counts call (twice per snapshot; best 6.8 ms with no
    /// conflicts and 7.1 ms with one, on the 580-file fixture in
    /// `.tmp/probe84.log`) is the price of self-containment: a
    /// caller-supplied set would make every future caller responsible for
    /// remembering why conflicted rows carry no numbers.
    fn unmerged_paths(&self) -> Result<std::collections::BTreeSet<RepoPath>, GitError> {
        let output = self.run_checked(&["ls-files", "-u", "-z"])?;
        Ok(crate::domain::change::parse_ls_files_u(&output.stdout))
    }

    /// Batch query over stdin (`--stdin`); the caller decides whether a
    /// non-zero exit is meaningful, so this returns the raw output.
    fn run_stdin(&self, args: &[&str], input: &[u8]) -> Result<GitOutput, GitError> {
        run_with_stdin(
            &self.git(),
            Some(&self.root),
            args,
            Some(input),
            &self.spawn_sink(),
        )
    }

    /// One `config --get <key>` decoded onto the [`EolConfigRaw`] spelling.
    /// Split out so [`GitRead::eol_config`] is three symmetric calls and the
    /// measured exit-status table lives in the pure [`config_get_answer`].
    fn config_raw(&self, key: &str) -> Result<Option<String>, GitError> {
        let output = self.run(&["config", "--get", key])?;
        config_get_answer(&output).ok_or_else(|| output.failure())
    }

    /// `rev-parse --verify --quiet <rev>`: `None` when the revision does not
    /// resolve (unborn HEAD, unknown tag target, ...).
    fn resolve(&self, rev: &str) -> Result<Option<Oid>, GitError> {
        let output = self.run(&["rev-parse", "--verify", "--quiet", rev])?;
        if !output.success {
            return Ok(None);
        }
        let text = output.text();
        let hex = text.trim();
        if hex.is_empty() {
            return Ok(None);
        }
        Oid::from_hex(hex).map(Some).map_err(|_| {
            GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                .with_context(format!("unexpected rev-parse output for {rev}: {hex}"))
        })
    }

    fn symbolic_branch(&self) -> Result<Option<String>, GitError> {
        symbolic_branch_at(&self.git(), &self.root, &self.spawn_sink())
    }

    /// Absolute git directory, resolved once per flag query. `MERGE_HEAD` and
    /// the rebase directories live there, and `--absolute-git-dir` also works
    /// for subdirectory roots, linked worktrees and bare repositories (2.10.2).
    fn git_dir(&self) -> Result<PathBuf, GitError> {
        let output = self.run(&["rev-parse", "--absolute-git-dir"])?;
        if !output.success {
            return Err(GitError::not_a_repository(&self.root));
        }
        let text = output.text();
        let path = text.trim();
        if path.is_empty() {
            return Err(GitError::not_a_repository(&self.root));
        }
        Ok(PathBuf::from(path))
    }

    /// Bytes of `path` at `rev`, or `None` when the path is absent there.
    /// Missing revisions (unborn HEAD, never-fetched object) also read as
    /// "no baseline" so a diff viewer can render a placeholder.
    fn blob_at(&self, rev: &str, path: &str) -> Result<Option<Vec<u8>>, GitError> {
        let spec = format!("{rev}:{path}");
        let output = self.run(&["show", &spec])?;
        if output.success {
            return Ok(Some(output.stdout));
        }
        let stderr = output.stderr.to_lowercase();
        if is_missing_blob(&stderr) {
            return Ok(None);
        }
        Err(output.failure())
    }

    /// One `cat-file --batch-check -Z` answer for one object spec — the size
    /// query every capped read on this lane prices first (contract and measured
    /// record shapes documented at [`BatchCheck`]).
    fn batch_check_spec(&self, spec: &str) -> Result<BatchCheck, GitError> {
        let output = self.run_stdin(
            &["cat-file", "--batch-check", "-Z"],
            &[spec.as_bytes(), b"\0"].concat(),
        )?;
        if !output.success {
            return Err(output.failure());
        }
        match output
            .stdout
            .split(|byte| *byte == 0)
            .next()
            .map(parse_batch_check)
        {
            Some(answer) => Ok(answer),
            // rc 0 with no record at all means the stream does not match the
            // measured contract; nothing in it can be trusted.
            None => Err(
                GitError::new(E_GIT_FAILED, "error.git_failed").with_context(format!(
                    "unexpected cat-file --batch-check answer for {spec}: {:?}",
                    String::from_utf8_lossy(&output.stdout)
                )),
            ),
        }
    }

    /// Bytes of `path` at `rev` as [`BlobBytes`], sized *before* they are read.
    ///
    /// The probe prices the spec, `git show` only runs for content the cap
    /// already accepted — the D65 split [`CliGit::read_blob_at`] documents,
    /// exposed at the spec level so the diff pair pays it per column. The
    /// `Missing`/`NotBlob` fold to `Absent` exactly as `read_blob_at` folds
    /// them, keeping the two repo-column entry points one answer set.
    fn blob_at_gated(&self, rev: &str, path: &str) -> Result<BlobBytes, GitError> {
        let spec = format!("{rev}:{path}");
        match self.batch_check_spec(&spec)? {
            BatchCheck::Blob { size } if !crate::ports::blob_size_allowed(size) => {
                Ok(BlobBytes::TooLarge { size })
            }
            BatchCheck::Blob { .. } => {
                // In range: fetch the content. The spec just resolved, so the
                // only ways `blob_at` can answer `None` now are a repository
                // that changed underneath us or a classification miss —
                // reporting absence keeps the old envelope for both.
                match self.blob_at(rev, path)? {
                    Some(bytes) => Ok(BlobBytes::from_read(bytes)),
                    None => Ok(BlobBytes::Absent),
                }
            }
            BatchCheck::Missing | BatchCheck::NotBlob => Ok(BlobBytes::Absent),
            BatchCheck::Garbage => Err(GitError::new(E_GIT_FAILED, "error.git_failed")
                .with_context(format!(
                    "unparsable cat-file --batch-check record for {spec}"
                ))),
        }
    }

    /// Stage-0 index blob as [`BlobBytes`], sized *before* it is read — the
    /// diff pair's index column beside [`CliGit::blob_at_gated`]'s commit column.
    ///
    /// The `Blob` arm gates on the probe's size like every other capped read.
    /// The `Missing`/`NotBlob` arms deliberately fall through to the existing
    /// [`CliGit::index_blob`] mapping instead of answering `Absent` from the
    /// probe: measured on git 2.56.0.windows.2 (`.tmp/diffgate-probe/r6`), an
    /// *unmerged* path answers `:f.txt missing` with rc 0 while `git show :f.txt`
    /// exits 128 — and unborn HEAD and gitlink entries answer non-`Blob` too,
    /// shapes the port doc freezes to the same "no content" answer both lanes
    /// already give (probe `.tmp/lu-probe/probe.log` §Q4/§Q6). The fall-through
    /// preserves those answers verbatim; only the `Blob` arm — the one the probe
    /// actually priced — takes the new gate.
    fn index_blob_gated(&self, path: &RepoPath) -> Result<BlobBytes, GitError> {
        let spec = format!(":{}", path.as_str());
        match self.batch_check_spec(&spec)? {
            BatchCheck::Blob { size } if !crate::ports::blob_size_allowed(size) => {
                Ok(BlobBytes::TooLarge { size })
            }
            BatchCheck::Blob { .. } => match blob_of_spec(self.run(&["show", &spec])?)? {
                Some(bytes) => Ok(BlobBytes::from_read(bytes)),
                None => Ok(BlobBytes::Absent),
            },
            BatchCheck::Missing | BatchCheck::NotBlob => match self.index_blob(path)? {
                Some(bytes) => Ok(BlobBytes::from_read(bytes)),
                None => Ok(BlobBytes::Absent),
            },
            BatchCheck::Garbage => Err(GitError::new(E_GIT_FAILED, "error.git_failed")
                .with_context(format!(
                    "unparsable cat-file --batch-check record for {spec}"
                ))),
        }
    }

    /// Rule provenance for `paths`, in one batched `check-ignore` call.
    ///
    /// Exit status 1 with empty stdout means "none of these paths is excluded" --
    /// a normal answer (the caller asked about paths `status` reported as ignored,
    /// and `check-ignore` without `--no-index` deliberately refuses to name a rule
    /// for a path that is ignored because it is tracked). It must not be turned
    /// into an error, so this goes through `run_stdin` and inspects the status
    /// instead of `run_checked`.
    fn ignore_rules(&self, paths: &[&str]) -> Result<BTreeMap<String, IgnoreRule>, GitError> {
        if paths.is_empty() {
            return Ok(BTreeMap::new());
        }
        // `--stdin` reads one path per line; the caller already speaks NUL so the
        // payload is exactly that framing (paths cannot contain a NUL).
        let mut payload = Vec::new();
        for path in paths {
            payload.extend_from_slice(path.as_bytes());
            payload.push(0);
        }
        let output = self.run_stdin(&["check-ignore", "-v", "-z", "--stdin"], &payload)?;
        if !output.success {
            if output.code == Some(1) && output.stdout.is_empty() {
                return Ok(BTreeMap::new());
            }
            return Err(output.failure());
        }
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        Ok(parse_check_ignore_z(&text))
    }

    fn upstream_of(&self, branch: &str) -> Result<Option<Upstream>, GitError> {
        read_upstream(&self.git(), &self.root, branch, &self.spawn_sink())
    }
}

/// The `git log` argv for one file's history. `rev` is already a resolved
/// commit tip: the session rejects unknown revisions before either adapter is
/// called, so this value can never be an option or a range expression. `None`
/// leaves the original HEAD-scoped argv exactly as it was — no revision
/// positional is added.
fn file_history_argv(path: &RepoPath, rev: Option<Oid>, limit: usize) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "log".to_string(),
        "--follow".to_string(),
        "--no-color".to_string(),
        format!("--format={META_FORMAT}%x1e"),
        format!("--max-count={limit}"),
    ];
    if let Some(rev) = rev {
        args.push(rev.to_hex());
    }
    args.push("--".to_string());
    args.push(format!("{PATHSPEC_LITERAL}{}", path.as_str()));
    args
}

impl GitRead for CliGit {
    fn set_trace_sink(&self, sink: TraceSink) {
        self.sink.arm(sink);
    }

    fn head(&self) -> Result<Option<HeadInfo>, GitError> {
        let branch = self.symbolic_branch()?;
        let Some(id) = self.resolve("HEAD")? else {
            return Ok(None);
        };
        Ok(Some(HeadInfo {
            id,
            detached: branch.is_none(),
            branch,
        }))
    }

    fn refs(&self) -> Result<Vec<RefInfo>, GitError> {
        // Ref names cannot contain a tab, so it is a safe field separator. The
        // `%xNN` escape is pretty-format only and is *not* expanded by
        // for-each-ref (discovered against git 2.56 on Windows).
        let format = "%(refname)\t%(objectname)\t%(objecttype)";
        let text = self.run_text(&["for-each-ref", &format!("--format={format}")])?;
        let mut refs = Vec::new();
        for line in text.lines() {
            let mut fields = line.splitn(3, '\t');
            let (Some(name), Some(oid_hex), Some(object_type)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let category = if name.starts_with("refs/heads/") {
                RefCategory::LocalBranch
            } else if name.starts_with("refs/remotes/") {
                RefCategory::RemoteBranch
            } else if name.starts_with("refs/tags/") {
                RefCategory::Tag
            } else {
                RefCategory::Other
            };
            let mut target = Oid::from_hex(oid_hex.trim()).map_err(|_| {
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                    .with_context(format!("bad object name for {name}: {oid_hex}"))
            })?;
            if object_type.trim() == "tag" {
                // Annotated tags point at a tag object; the UI wants the commit.
                if let Some(peeled) = self.resolve(&format!("{name}^{{commit}}"))? {
                    target = peeled;
                }
            }
            refs.push(RefInfo {
                name: name.to_string(),
                target,
                category,
            });
        }
        refs.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(refs)
    }

    fn status(&self) -> Result<Vec<Change>, GitError> {
        // The watch lane injects here: status is the read the +39.6% measurement covers
        // (`.tmp/r81o-lanesites/r81o-summary.log`) and the one the Changes badge lives on.
        let text = self.run_text_env(
            &["status", "--porcelain=v2", "-z", "--untracked-files=normal"],
            &self.watch_env(),
        )?;
        let mut changes: BTreeMap<ChangeKey, Change> = BTreeMap::new();
        for change in parse_porcelain_v2(&text) {
            changes.insert(change.key(), change);
        }
        Ok(changes.into_values().collect())
    }

    /// One spawn per stage (`.tmp/probe89.log`: best 54.0 ms staged / 79.8 ms
    /// worktree with 580 rows each; `.tmp/probe90.log` 28.8–31.6 ms per call on
    /// the same repository once clean — bounded, so the session attaches counts
    /// eagerly). Raw `run()` bytes instead of
    /// `run_text`: `decode_locale` falls back to a GBK heuristic for non-UTF-8
    /// console output on this platform, which would mangle legitimate UTF-8
    /// paths that `--numstat -z` prints raw between NULs. Unborn HEAD is not
    /// special-cased: `--cached --numstat` measures the index against the
    /// empty tree and exits 0 with real numbers (`.tmp/probe74.log`).
    ///
    /// Rename detection is deliberately left at the repository's own setting.
    /// Pinning `--no-renames` would split a rename into delete+add rows
    /// (`.tmp/probe82.log` §B: `30 0 pure-moved.txt` / `0 30 pure.txt` against
    /// the single rename row git prints by default), and the staged rows come
    /// from the libgit2 write lane with renames *on*
    /// (`GitWrite::staged_changes`, keyed by the new path), so a pinned flag
    /// would leave every renamed row without a matching key — silently back to
    /// "no number", or worse an add count on a row the user reads as a rename.
    ///
    /// Two hazards are answered by *omitting* numbers rather than reporting
    /// what git printed:
    /// * `--ignore-submodules=all` drops gitlink rows. A submodule change
    ///   prints `1 1 vendor` by default (pointer moves and dirty contents
    ///   alike, `.tmp/probe78.log` §A/§A2, `.tmp/probe80.log`) — git counts the
    ///   one-line gitlink record it replaced, so the row claims one line while
    ///   the pointer may skip hundreds of real commits. The status list still
    ///   shows the pointer move; the count is what would lie. Measured no-op for regular
    ///   files and on a submodule-free repo: identical bytes with and without
    ///   the flag (`.tmp/probe82.log` §A/§C).
    /// * Unmerged paths are filtered out. git prints a conflicted path twice
    ///   in the worktree stream (stage1→2 then stage2→worktree) and once with
    ///   `0 0` on the staged side (`.tmp/probe81.log` §A); neither half is the
    ///   file a commit would record, so both go. The set comes from
    ///   `git ls-files -u` — the index itself, 7.3 ms on a 580-file repo
    ///   (`.tmp/probe89.log`) — because a repeated path is *not* a reliable
    ///   conflict marker: with copy detection on, one staged copy repeats the
    ///   source path (`src.txt` twice in `--numstat -z -C`,
    ///   `.tmp/probe81.log` §C).
    fn change_counts(&self, stage: Stage) -> ChangeCountsResult {
        let args: &[&str] = match stage {
            Stage::Staged => &[
                "diff",
                "--cached",
                "--numstat",
                "-z",
                "--ignore-submodules=all",
            ],
            Stage::Unstaged => &["diff", "--numstat", "-z", "--ignore-submodules=all"],
        };
        // A missing unmerged set must not become "no conflicts": propagate, so
        // the session keeps that side at `None` instead of inventing numbers.
        let unmerged = self.unmerged_paths()?;
        let output = self.run_checked(args)?;
        let rows = crate::domain::change::parse_numstat_z(&output.stdout, stage);
        if unmerged.is_empty() {
            return Ok(rows);
        }
        Ok(rows
            .into_iter()
            .filter(|(path, ..)| !unmerged.contains(path))
            .collect())
    }

    /// Ignored paths plus the rule that hid them (DESIGN.md 2.11.1).
    ///
    /// Two git invocations, deliberately:
    /// * `status --ignored --untracked-files=normal` is the only place that
    ///   knows which paths git itself considers ignored *for this worktree* --
    ///   reproducing that answer with `check-ignore --no-index` would ignore the
    ///   index and tracked-file rules and disagree with the command line.
    /// * `status` never says *why*, and a greyed-out row without a reason is the
    ///   failure mode this feature exists to remove, so provenance comes from
    ///   `check-ignore -v` in bounded stdin batches (see constants below).
    ///
    /// Measured enumeration shape (`--untracked-files=normal`): a wholly ignored
    /// directory collapses to one `build/` row, while ignored files inside tracked
    /// trees are listed individually (`src/a.log`, `src/b.class`). `normal` is the
    /// deliberate middle setting -- `--untracked-files=all` expands the collapsed
    /// directory into every contained file (`build/f0.jar` … `build/sub/deep.jar`,
    /// measured), which is precisely the flood the cap exists for.
    ///
    /// Paths git cannot attribute to a rule are still returned with an unknown
    /// rule rather than dropped: the file is genuinely invisible to commits and
    /// the user deserves to see it.
    fn ignored_files(&self) -> IgnoredFilesResult {
        // Second status-shaped spawn (`--ignored`, +29.8% measured, same log): the
        // neutralisation argument applies unchanged — a repository-supplied watcher runs
        // on a read this app starts unprompted here too.
        let text = self.run_text_env(
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--ignored",
                "--untracked-files=normal",
            ],
            &self.watch_env(),
        )?;
        let rows: Vec<IgnoredFile> = parse_ignored_entries(&text)
            .into_iter()
            .map(|(raw, directory)| IgnoredFile::new(RepoPath::from_git_output(&raw), directory))
            .collect();
        // Capping before the provenance query is deliberate. Querying the first
        // `MAX_IGNORED_FILES` paths in git's walk order while keeping the first
        // `MAX_IGNORED_FILES` alphabetically would leave the tail of the visible
        // list greyed out for no stated reason -- the exact failure mode this
        // read exists to remove -- and would also spend `check-ignore` on rows
        // that are never shown.
        let listing = IgnoredListing::cap(rows);
        let queries: Vec<String> = listing.entries.iter().map(ignored_query_path).collect();
        let borrowed: Vec<&str> = queries.iter().map(String::as_str).collect();
        let rules = self.ignore_rules(&borrowed)?;
        let entries = listing
            .entries
            .into_iter()
            .map(|file| match rules.get(ignored_query_path(&file).as_str()) {
                Some(rule) => file.with_rule(rule.clone()),
                None => file,
            })
            .collect();
        Ok(IgnoredListing {
            entries,
            truncated: listing.truncated,
        })
    }

    fn log(&self, start: Option<Oid>, limit: usize) -> Result<Vec<CommitMeta>, GitError> {
        if self.head()?.is_none() && start.is_none() {
            return Ok(Vec::new());
        }
        let format = format!("--format={META_FORMAT}%x1e");
        let count = format!("--max-count={limit}");
        let mut args: Vec<String> = vec![
            "log".to_string(),
            "--first-parent".to_string(),
            "--no-color".to_string(),
            format,
            count,
        ];
        if let Some(start) = start {
            args.push(start.to_hex());
        }
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let text = self.run_text(&borrowed)?;
        Ok(parse_records(&text)
            .filter_map(|record| parse_meta(&record))
            .collect())
    }

    fn diff_content(
        &self,
        path: &RepoPath,
        from: Option<Oid>,
        to: Option<Oid>,
    ) -> Result<crate::ports::FileContentPair, GitError> {
        let base = match from {
            Some(oid) => self.blob_at_gated(&oid.to_hex(), path.as_str())?,
            None => self.blob_at_gated("HEAD", path.as_str())?,
        };
        let worktree = match to {
            Some(oid) => self.blob_at_gated(&oid.to_hex(), path.as_str())?,
            None => crate::adapters::fsread::read_one_gated(&self.root, path)?,
        };
        Ok(crate::ports::FileContentPair { base, worktree })
    }

    /// Scope pairs composed from the same primitives `diff_content` uses, so
    /// the three scopes agree with each other by construction (probe
    /// `.tmp/lu-probe/probe.log` §Q3a/§Q3b: `diff --cached` line output is
    /// identical to the H-vs-index blob-pair diff, including blank lines,
    /// CRLF stored verbatim and the no-tail-newline marker). `index_blob_gated`
    /// maps every unreadable stage-0 entry (gitlink, unmerged path) to `Absent`
    /// — probe §Q4/§Q6 — which is exactly the two-`Absent`s answer the port doc
    /// requires for those shapes instead of an engine error, and prices an
    /// existing stage-0 blob before reading it.
    fn diff_scope(
        &self,
        path: &RepoPath,
        scope: crate::ports::DiffScope,
    ) -> crate::ports::FileContentPairResult {
        use crate::ports::DiffScope;
        match scope {
            DiffScope::HeadToWorktree => self.diff_content(path, None, None),
            DiffScope::HeadToIndex => Ok(crate::ports::FileContentPair {
                base: self.blob_at_gated("HEAD", path.as_str())?,
                worktree: self.index_blob_gated(path)?,
            }),
            DiffScope::IndexToWorktree => Ok(crate::ports::FileContentPair {
                base: self.index_blob_gated(path)?,
                worktree: crate::adapters::fsread::read_one_gated(&self.root, path)?,
            }),
        }
    }

    fn read_blob_at(&self, path: &RepoPath, commit: Oid) -> Result<BlobBytes, GitError> {
        // Size before bytes (D65): one `cat-file --batch-check -Z` prices the spec
        // without materialising it, which is the only way this lane can honour
        // the cap — `git show` streams the whole content to stdout before any
        // length exists (measured, `.tmp/blobcap-probe/batchcheck.log`). The
        // probe also closes a `git show` hole: `<rev>:<dir>` prints a tree
        // listing as if it were file content (probe2.log), while the probe
        // reports the entry's kind and this lane answers `Absent` like gix does.
        // Same code path as the diff pair's repo column (`blob_at_gated`), so
        // the two entry points cannot disagree about the cap.
        self.blob_at_gated(&commit.to_hex(), path.as_str())
    }

    fn upstream_of_branch(&self, branch: &str) -> Result<Option<Upstream>, GitError> {
        self.upstream_of(branch)
    }

    fn divergence_of(&self, ours: Oid, theirs: Oid) -> Result<Divergence, GitError> {
        if ours == theirs {
            // Equal tips: skip a subprocess (M3 Step 17 parity shortcut).
            return Ok(Divergence::default());
        }
        let range = format!("{}...{}", ours.to_hex(), theirs.to_hex());
        let text = self.run_text(&["rev-list", "--left-right", "--count", &range])?;
        let mut counts = text.split_whitespace();
        let ahead = counts
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| {
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                    .with_context(format!("unparsable rev-list counts: {text:?}"))
            })?;
        let behind = counts
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| {
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                    .with_context(format!("unparsable rev-list counts: {text:?}"))
            })?;
        Ok(Divergence { ahead, behind })
    }

    fn commit_detail(&self, id: Oid) -> Result<CommitDetail, GitError> {
        let format = format!("--format={DETAIL_FORMAT}%x1e");
        let text = self.run_text(&["show", "-s", &format, &id.to_hex()])?;
        let record = parse_records(&text).next().ok_or_else(|| {
            GitError::not_found(format!("commit {}", id.to_hex()))
                .with_context("git show produced no record")
        })?;
        let fields: Vec<&str> = record.split('\0').collect();
        if fields.len() < 10 {
            return Err(
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                    .with_context(format!("malformed commit record: {record:?}")),
            );
        }
        let parents = parse_parents(fields[1]);
        let tree = Oid::from_hex(fields[8].trim()).ok();
        let message = fields[9].trim_end_matches('\n').to_string();

        // Changed files relative to the first parent (2.4.3). A merge commit's
        // combined diff is not "vs first parent", so use diff-tree between the
        // two trees; the root commit diffs against the empty tree via --root.
        //
        // `-M` is load-bearing, not a display nicety, because `diff-tree` is
        // plumbing: measured on git 2.56.0 (`.tmp/r46-rnprobe/w2`) it ignores
        // `diff.renames` entirely — `-c diff.renames=true` still printed
        // `A|new.txt|D|old.txt|`, and only an explicit `-M` printed
        // `R100|old.txt|new.txt|` (which also beats `-c diff.renames=false`).
        // Without the flag this list answers 「是不是改名」 with "never", so the
        // 「由 … 改名而来」 header on the diff pane could not fire for a commit,
        // and the export lanes that read this list would keep encoding a rename
        // as an add-only section (which `git apply` accepts while silently
        // dropping the source's deletion half — `.tmp/r46-rnprobe/apply`).
        //
        // Bare `-M` is the one spelling with three independent sources agreeing
        // on the number behind it: git documents the omitted threshold as 50 %
        // (diff-options `-M[<n>]`), that is exactly `gix_diff::Rewrites::default()
        // .percentage == Some(0.5)` used by the gix lane, and it is what the two
        // working-tree reads already pass (`changed_files_between`,
        // `changed_files_vs_worktree`). So the commit list, the working-tree list
        // and the other engine pair a rename at the same similarity — a user
        // setting can no longer make one surface see a rename the other splits
        // into two rows.
        //
        // Copies are deliberately NOT detected (no `-C`): git's own
        // `diff.renames=true` default is renames-only, and the model has no
        // `Copied` kind, so a `C` row would arrive as `Added` carrying a source
        // path the list must not label. Keeping detection at git's default also
        // keeps the cost bounded — similarity checks are the expensive part and
        // copy tracking is the exponential half.
        let changed_files = match parents.first() {
            Some(parent) => {
                let parent_hex = parent.to_hex();
                let id_hex = id.to_hex();
                let text = self.run_text(&[
                    "diff-tree",
                    "--no-commit-id",
                    "-r",
                    "-M",
                    "--name-status",
                    "-z",
                    &parent_hex,
                    &id_hex,
                ])?;
                parse_name_status(&text)
            }
            None => {
                // No `-M` here by design: the root commit compares against the
                // empty tree, so there is no source side for any path to be
                // rename-detected from. Every row is an addition, and paying for
                // similarity checks that cannot pair anything would be pure loss
                // on the one commit whose answer is already certain.
                let id_hex = id.to_hex();
                let text = self.run_text(&[
                    "diff-tree",
                    "--root",
                    "--no-commit-id",
                    "-r",
                    "--name-status",
                    "-z",
                    &id_hex,
                ])?;
                parse_name_status(&text)
            }
        };

        Ok(CommitDetail {
            id,
            parents,
            tree,
            author_name: fields[2].to_string(),
            author_email: fields[3].to_string(),
            author_time: fields[4].parse().map_err(|_| {
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                    .with_context(format!("bad author time: {:?}", fields[4]))
            })?,
            committer_name: fields[5].to_string(),
            committer_email: fields[6].to_string(),
            committer_time: fields[7].parse().map_err(|_| {
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed")
                    .with_context(format!("bad committer time: {:?}", fields[7]))
            })?,
            message,
            changed_files,
        })
    }

    fn commits_touch_paths(
        &self,
        ids: &[Oid],
        paths: &[RepoPath],
    ) -> Result<PathTouchReport, GitError> {
        if ids.is_empty() {
            return Ok(PathTouchReport::default());
        }
        // Nothing was selected, so nothing can have been touched. The walker
        // checks `paths.is_empty()` before probing; this keeps the answer honest
        // for any other caller instead of inventing a vacuous "yes".
        if paths.is_empty() {
            return Ok(PathTouchReport {
                answers: ids.iter().map(|id| (*id, PathTouch::No)).collect(),
            });
        }

        let format = format!("--format={}%x1e", OBJECT_ID_FORMAT);
        let mut args: Vec<&str> = vec![
            "log",
            "--no-walk",
            "--stdin",
            &format,
            // Compare against the first parent only, matching
            // [`GitRead::commit_detail`]: a row the list claims touched a path has
            // to show that path in its details pane. `--first-parent` is older than
            // the 2.30 floor (1.5.6 era), so no version gate is needed; the newer
            // `--diff-merges=first-parent` spelling would force one.
            "--first-parent",
            // Rename detection off: a rename then reports both the old and the new
            // path, so a filter on either spelling matches. Leaving it on would
            // report only the new spelling and silently drop the old one.
            "--no-renames",
            "--name-only",
            "-z",
            "--",
        ];
        // `:(literal)` disables git's fnmatch/wildcard handling of `*`, `?` and
        // `[`, which would otherwise make `star*.txt` match `star.txt` — a
        // surprise the native engine could never reproduce. A directory prefix
        // still expands to everything below it (`:(literal)src` → `src/b.txt`),
        // which is the segment-boundary prefix rule [`RepoPath::starts_with_path`]
        // implements, so both engines agree.
        let literals: Vec<String> = paths
            .iter()
            .map(|path| format!("{PATHSPEC_LITERAL}{path}"))
            .collect();
        args.extend(literals.iter().map(String::as_str));

        // Ids travel over stdin rather than argv: a page can ask for 1000 of them
        // (~41k characters) and the Windows command line caps at 32,767.
        let mut input = String::with_capacity(ids.len() * (crate::domain::ids::OID_LEN * 2 + 1));
        for id in ids {
            input.push_str(&id.to_hex());
            input.push('\n');
        }
        let output = self.run_stdin(&args, input.as_bytes())?;
        if !output.success {
            // `--no-walk` aborts the whole batch on one unreachable object
            // (measured: exit 128, `fatal: bad object …`, no partial output). One
            // GC'd or grafted commit must not fail the page, so every id becomes
            // "cannot tell" and the UI reports the filter as incomplete.
            if is_missing_object(&output.stderr) {
                return Ok(PathTouchReport::all_unknown(ids));
            }
            return Err(output.failure());
        }
        Ok(parse_path_touch_records(&output.stdout, ids))
    }

    fn history_order_rank(&self, tips: &[Oid], max_rows: usize) -> Result<HistoryWalk, GitError> {
        if tips.is_empty() || max_rows == 0 {
            return Ok(HistoryWalk::Complete { ranked: Vec::new() });
        }
        // `rev-list` is the only lane that can rank an unordered selection: it emits
        // each reachable commit once, in an order where every commit follows all of
        // its descendants. `--topo-order` is what buys that property; date order
        // would put a clock-skewed child before its parent (measured in probe25:
        // child `ct=946684800` vs parent `ct=1796771210`) and `--no-walk` merely
        // replays the argument order (probe24). Topo order costs ~6% over date order
        // on a 200 000-commit fixture (probe33), so paying for it is not a tradeoff.
        //
        // One row beyond the caller's ceiling is asked for, and only a *seen* extra
        // row is reported as truncation: the ceiling is a cost limit, not a fact about
        // the history, so a repository that simply ends inside it is a complete answer
        // (probe33 measured exactly that — 200 000 rows returned for 250 001 asked).
        // `overfetch` rather than a literal `+ 1` because this lane reports its own
        // boundary (`HistoryWalk::Truncated`) instead of returning the page, so this is
        // the place the extra row has to be paid for — see `domain/bounded.rs` for why
        // the two shapes are not folded together.
        let probe = format!(
            "--max-count={}",
            crate::domain::bounded::overfetch(max_rows)
        );
        // Ids over stdin, never argv: 1000 of them on the command line exits 126
        // `Argument list too long` (probe29), and the payload follows the same
        // one-per-line rule as [`GitRead::commits_touch_paths`] — no blank line (one
        // silently truncates the id list, probe29) and no surrounding whitespace (a
        // padded id exits 128 `fatal: bad revision '  <oid>  '`).
        let mut input = String::with_capacity(tips.len() * (crate::domain::ids::OID_LEN * 2 + 1));
        for tip in tips {
            input.push_str(&tip.to_hex());
            input.push('\n');
        }
        let output = self.run_stdin(
            &["rev-list", "--stdin", "--topo-order", &probe],
            input.as_bytes(),
        )?;
        if !output.success {
            // A tip that no longer resolves aborts the whole walk (measured, probe33:
            // exit 128 `fatal: bad object <oid>`, **zero** stdout). Reported rather than
            // swallowed: unlike the touch probe above, a partial order is never safe to
            // apply, and the caller's contract is that a failed walk orders nothing.
            return Err(output.failure());
        }
        let mut ranked = parse_order_rows(&output.stdout)?;
        if ranked.len() > max_rows {
            return Ok(HistoryWalk::Truncated);
        }
        ranked.truncate(max_rows);
        Ok(HistoryWalk::Complete { ranked })
    }

    fn commit_meta(&self, id: Oid) -> Result<Option<CommitMeta>, GitError> {
        let format = format!("--format={META_FORMAT}%x1e");
        let output = self.run(&["show", "-s", &format, &id.to_hex()])?;
        if !output.success {
            // A degraded/missing object must not fail a whole log page.
            let stderr = output.stderr.to_lowercase();
            if is_missing_object(&stderr) {
                return Ok(None);
            }
            return Err(output.failure());
        }
        let text = output.text();
        let Some(record) = parse_records(&text).next() else {
            return Ok(None);
        };
        Ok(parse_meta(&record))
    }

    fn operation_flags(&self) -> Result<GitOpFlags, GitError> {
        let git_dir = self.git_dir()?;
        // `ls-files -u` lists unmerged index entries (stages 1/2/3).
        let unmerged = !self.run_text(&["ls-files", "-u", "-z"])?.is_empty();
        let rebase_merge = git_dir.join("rebase-merge").is_dir();
        let rebase_apply = git_dir.join("rebase-apply").is_dir();
        Ok(GitOpFlags {
            merge_head: git_dir.join("MERGE_HEAD").is_file(),
            rebase_merge,
            rebase_apply,
            cherry_pick_head: git_dir.join("CHERRY_PICK_HEAD").is_file(),
            revert_head: git_dir.join("REVERT_HEAD").is_file(),
            unmerged_paths: unmerged,
            // `git_dir` here is `rev-parse --absolute-git-dir`, which is already the
            // worktree's own directory — the precondition `read_pause` documents.
            rebase_pause: super::pause::read_pause(&git_dir, unmerged),
        })
    }

    fn index_blob(&self, path: &RepoPath) -> Result<Option<Vec<u8>>, GitError> {
        // `:<path>` is stage 0: an empty file yields empty stdout with exit 0,
        // which is a valid empty blob; a missing entry exits non-zero.
        blob_of_spec(self.run(&["show", &format!(":{}", path.as_str())])?)
    }

    fn staged_bytes(&self, path: &RepoPath) -> Result<BlobBytes, GitError> {
        // Same code path as the index half of `diff_scope`, so the two entry
        // points cannot disagree about the cap (the rule `read_blob_at` follows
        // for its commit side).
        self.index_blob_gated(path)
    }

    fn conflict_stages(&self, path: &RepoPath) -> Result<ConflictStages, GitError> {
        let path = path.as_str();
        Ok(ConflictStages {
            base: blob_of_spec(self.run(&["show", &format!(":1:{path}")])?)?,
            ours: blob_of_spec(self.run(&["show", &format!(":2:{path}")])?)?,
            theirs: blob_of_spec(self.run(&["show", &format!(":3:{path}")])?)?,
        })
    }

    fn stash_list(&self) -> Result<Vec<StashEntry>, GitError> {
        // `git stash list` is newest first; `%gd` is the selector, `%H` the entry
        // commit (its durable identity — see `domain::stash::StashEntry::oid`),
        // `%ct` the moment the entry was written and `%gs` the message that carries
        // the source branch (2.14.1 列表: 消息、来源分支、时间). `%ct` is the
        // committer column rather than `%at` because the author clock of a stash
        // commit follows `GIT_AUTHOR_DATE` while the committer clock is the clock
        // of the stash operation itself (measured diverging under a pinned author
        // date), and it is the same clock the gix lane reads off the reflog line.
        let text = self.run_text(&["stash", "list", "--format=%gd%x1f%H%x1f%ct%x1f%gs"])?;
        Ok(text.lines().filter_map(parse_list_row).collect())
    }

    fn blame(&self, path: &RepoPath, rev: Option<Oid>) -> Result<Vec<BlameLine>, GitError> {
        let mut args: Vec<String> = vec!["blame".to_string(), "--line-porcelain".to_string()];
        if let Some(rev) = rev {
            args.push(rev.to_hex());
        }
        // `--` keeps a path that looks like an option from being read as one.
        //
        // Deliberately **without** [`PATHSPEC_LITERAL`], unlike every pathspec site in
        // this adapter: `blame` takes a rev-relative *blob path*, not a pathspec, so there
        // is no glob layer to widen through and the magic prefix is not understood at all.
        // Measured on git 2.56.0.windows.2 (`.tmp/verget/probe21.log` X4): the bracket name
        // blamed exactly one file (`filename a[1].txt`), a bracket *class* failed with
        // `fatal: no such path 'x[12].txt' in HEAD` rather than matching two files, and
        // `git blame -- ':(literal)a[1].txt'` failed with the same fatal (probe20 W1). So
        // the prefix here would be a regression, and the absence of a pathspec layer is
        // what makes the plain spelling safe — a difference worth knowing before
        // "consistency" is applied to this line.
        args.push("--".to_string());
        args.push(path.as_str().to_string());
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = self.run(&borrowed)?;
        if !output.success {
            return Err(GitError::new(crate::ports::E_BLAME_FAILED, "blame.failed")
                .with_context(output.context()));
        }
        Ok(parse_blame(&output.text()))
    }

    fn file_history(
        &self,
        path: &RepoPath,
        rev: Option<Oid>,
        limit: usize,
    ) -> Result<Vec<CommitMeta>, GitError> {
        // With an explicit resolved revision the walk does not depend on HEAD:
        // an unborn current branch must not hide another branch's valid history.
        if rev.is_none() && self.head()?.is_none() {
            // `git log` exits 128 on an unborn branch; there is no history.
            return Ok(Vec::new());
        }
        // `--follow` tracks a single path across renames and keeps git's default
        // newest-first order. The metadata format is shared with `log`.
        //
        // The path keeps the D38 literal prefix because this pathspec *does* go through
        // git's glob layer, and the answer here is read as "the history of this file":
        // measured on git 2.56.0.windows.2 (`.tmp/verget/probe21.log` X3), `log --follow`
        // on the bracket name `a[1].txt` matched the character class and walked the history
        // of both `a[1].txt` and `a1.txt`, while `:(literal)a[1].txt` walked only the one.
        // The prefix costs nothing in capability (X1: plain and prefixed both returned the
        // same 5-commit rename chain), and a widened history would feed the very next
        // request — "take this version" — a commit that never touched the selected file.
        // A resolved rev is a positional before `--`, so it selects the walk
        // tip while the literal path stays only a pathspec.
        let args = file_history_argv(path, rev, limit);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let text = self.run_text(&refs)?;
        Ok(parse_records(&text)
            .filter_map(|record| parse_meta(&record))
            .collect())
    }

    fn reflog(&self, limit: usize) -> Result<Vec<ReflogEntry>, GitError> {
        if self.head()?.is_none() {
            // `git reflog` exits 128 while HEAD is unborn.
            return Ok(Vec::new());
        }
        let count = format!("--max-count={limit}");
        let text = self.run_text(&["reflog", &count, "--format=%gd%x1f%H%x1f%gs%x1f%ct"])?;
        Ok(parse_reflog(&text))
    }

    fn ahead_commits(
        &self,
        tip: crate::domain::ids::Oid,
        upstream: crate::domain::ids::Oid,
        limit: usize,
    ) -> Result<Vec<CommitMeta>, GitError> {
        let count = format!("--max-count={limit}");
        let range = format!("{}..{}", upstream.to_hex(), tip.to_hex());
        // `--format=` is load-bearing, not style: a bare pattern argv is resolved as a
        // revision first, and measured (`git log --topo-order '%H…' a..b` on a two-commit
        // repo) git exits 128 with 「ambiguous argument … unknown revision」. This is the
        // only lane for the port — the gix adapter leaves it unimplemented — so the failure
        // had no fallback: a branch with an upstream would fail every push preview.
        //
        // No `--no-color`/`--no-show-signature` unlike the sibling `log`: measured under
        // `color.ui=always` and `log.showSignature=true` (same probe), a `--format=` body
        // carries neither ANSI nor a signature header, so both flags would be noise here.
        let format = format!("--format={META_FORMAT}%x1e");
        let text = self.run_text(&["log", "--topo-order", &format, &count, &range])?;
        Ok(parse_records(&text)
            .filter_map(|record| parse_meta(&record))
            .collect())
    }

    fn rev_parse(&self, rev: &str) -> Result<Option<Oid>, GitError> {
        let output = self.run(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ])?;
        if !output.success {
            return Ok(None);
        }
        let hex = output.text();
        Ok(Oid::from_hex(hex.trim()).ok())
    }

    fn merge_base(&self, left: Oid, right: Oid) -> Result<Option<Oid>, GitError> {
        let output = self.run(&["merge-base", &left.to_hex(), &right.to_hex()])?;
        if !output.success {
            // Exit 1 with empty output = unrelated histories; anything else is a
            // real failure (bad object, corrupted graph).
            if output.code == Some(1) && output.text().trim().is_empty() {
                return Ok(None);
            }
            return Err(output.failure());
        }
        let hex = output.text();
        let hex = hex.trim();
        if hex.is_empty() {
            return Ok(None);
        }
        Ok(Oid::from_hex(hex).ok())
    }

    fn range_commits(
        &self,
        base: Oid,
        right: Oid,
        skip: usize,
        limit: usize,
    ) -> Result<Vec<CommitMeta>, GitError> {
        let range = format!("{}..{}", base.to_hex(), right.to_hex());
        // The caller's `limit` is the cap, not `limit + 1`: an adapter that quietly fetches
        // one extra row moves half of the 4.5 boundary rule (D143) into a file that cannot
        // see the DTO it is feeding. The caller asks for `bounded::overfetch(limit)` instead,
        // so the extra row is requested where the boolean is reported.
        let count = format!("--max-count={limit}");
        let skip_arg = format!("--skip={skip}");
        // `--format=` is load-bearing, not style; the measured case is written once, on
        // `ahead_commits`, which shipped this wrong until a test caught it.
        let format = format!("--format={META_FORMAT}%x1e");
        let text = self.run_text(&[
            "log",
            "--topo-order",
            "--no-color",
            &format,
            &count,
            &skip_arg,
            &range,
        ])?;
        Ok(parse_records(&text)
            .filter_map(|record| parse_meta(&record))
            .collect())
    }

    fn changed_files_between(&self, from: Oid, to: Oid) -> Result<Vec<ChangedFile>, GitError> {
        let text = self.run_text(&[
            "diff",
            "--name-status",
            "-z",
            "-M",
            &from.to_hex(),
            &to.to_hex(),
        ])?;
        Ok(parse_name_status(&text))
    }

    fn changed_files_vs_worktree(&self, from: Oid) -> Result<Vec<ChangedFile>, GitError> {
        // One revision argument is the whole difference from
        // `changed_files_between`: `git diff <commit>` is commit → worktree, and
        // measured on git 2.56 it collapses the staged and unstaged halves into
        // one row per path (`M\0both.txt\0` for a file edited both ways). That
        // merge is the answer this feature wants — the question is "what does my
        // checkout look like next to that commit", not "what did I stage".
        // Untracked paths are absent from this output by definition; the session
        // adds them from the status lane, which owns ignore handling.
        let text = self.run_text(&["diff", "--name-status", "-z", "-M", &from.to_hex()])?;
        Ok(parse_name_status(&text))
    }

    fn stash_untracked_files(&self, stash: Oid) -> Result<Vec<RepoPath>, GitError> {
        // Measured on git 2.56: `git stash push -u` builds a merge-shaped entry
        // whose third parent is a parentless commit holding ONLY the untracked
        // files. Resolve it first: an entry without `-u` has no third parent and
        // `rev-parse --verify` exits 1 for it — that is a normal empty answer,
        // not a failure.
        let output = self.run(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{}^3", stash.to_hex()),
        ])?;
        if !output.success {
            return Ok(Vec::new());
        }
        let hex = output.text();
        let Ok(p3) = Oid::from_hex(hex.trim()) else {
            return Ok(Vec::new());
        };
        // Enumerate the tree itself; `diff base..p3` would fabricate deletions
        // for every tracked file the entry leaves untouched.
        let text = self.run_text(&["ls-tree", "-r", "--name-only", "-z", &p3.to_hex()])?;
        Ok(text
            .split('\0')
            .filter(|line| !line.is_empty())
            .map(RepoPath::from_git_output)
            .collect())
    }

    /// `git config --list --show-scope -z`: every `user.name` / `user.email`
    /// entry with the layer it came from, in git's resolution order.
    ///
    /// System git is the only implementation (see the port doc): the answer is
    /// whatever the command line would sign with, including layers reached through
    /// `include.path`, which no in-process reader would re-derive identically.
    /// `-z` is mandatory rather than cosmetic — a name containing a newline is
    /// representable in gitconfig and would desynchronise a line-oriented parse
    /// (verified against the parser's `multiline_value_survives_nul_separation`).
    ///
    /// `--list` exits 0 on a config it cannot fully read (a broken `include.path`
    /// is reported on stderr while the rest of the listing is printed), so a
    /// non-zero exit here really means "git refused to answer" and surfaces as a
    /// failure instead of a silently empty identity.
    fn identity_layers(&self) -> Result<IdentityLayers, GitError> {
        let output = self.run(&["config", "--list", "--show-scope", "-z"])?;
        if !output.success {
            return Err(output.failure());
        }
        Ok(parse_config_list_scoped(&output.text()))
    }

    /// One spawn, three flags, and the answer is what `git commit` would use —
    /// see the port doc for why each of the three is load-bearing:
    /// `--includes` so a template reached through `include.path` counts (git's
    /// default, stated rather than assumed because the alternative flag
    /// `--no-includes` exists), `--path` for git's own `~` expansion, and
    /// `--show-scope` for the layer. `-z` because a value containing a real LF is
    /// representable and the tab/newline framing would desynchronise
    /// (`.tmp/ct-p10.log` Q27g keeps `first\nsecond` inside one field).
    ///
    /// The exit-status table is the same shape as [`config_get_answer`]'s and was
    /// measured separately for this flag combination (Q30: unset exits 1 with
    /// **zero** stdout bytes, so the unset answer cannot be confused with a value
    /// set to the empty string, which is Q27e's `local\0\0`). Anything that is
    /// neither of those — an unexpandable `~` with no home available
    /// (`.tmp/ct-p8.log` Q24c) or an unreadable config file — surfaces git's own
    /// failure rather than reading as "no template".
    ///
    /// Note what is *not* checked here: the file is not opened, so a value naming
    /// a directory or a missing path still answers successfully (Q32 prints the
    /// directory). Deciding that a template is broken is the caller's job, which
    /// is what lets it name the path it tried.
    fn scoped_path_value(&self, key: &str) -> Result<Option<ScopedValue>, GitError> {
        let output = self.run(&[
            "config",
            "--includes",
            "--path",
            "--show-scope",
            "--get",
            "-z",
            key,
        ])?;
        if output.code == Some(1) && output.stdout.is_empty() && output.stderr.is_empty() {
            return Ok(None);
        }
        if !output.success {
            return Err(output.failure());
        }
        crate::domain::config::parse_scoped_get_stream(&output.stdout).map_err(|problem| {
            // `config.failed` is the honest key: the read did fail, and only the
            // reason is unusual. rc=0 with framing outside the measured shapes
            // means a git newer than this build changed `--show-scope`'s output —
            // an older one refuses the flag outright and lands on the
            // `!output.success` branch above with git's own words. Guessing a
            // value out of an unreadable framing would put the wrong file in the
            // user's commit box, so the raw bytes go into `context` for 「显示详情」.
            GitError::new(E_CONFIG_FAILED, "config.failed").with_context(format!(
                "git config --path --show-scope --get -z {key} answered a shape this build cannot read: {problem:?}"
            ))
        })
    }

    /// Submodule panel rows (DESIGN.md 2.9.2 采纳 3), three superproject spawns
    /// plus a bounded child-repo probe pass — every parse in the pure
    /// [`crate::domain::submodule`] module, so the measured output shapes live
    /// with their tests:
    ///
    /// * `.gitmodules` is read as *file content* through
    ///   [`crate::adapters::fsread::read_one`] — the same gated path-check the
    ///   `.gitignore` and diff reads use — and handed to [`parse_gitmodules`]. `git config
    ///   --file .gitmodules --list` was the alternative, but it normalises away
    ///   the malformed shapes the strict parser exists to catch (unterminated
    ///   section, duplicate path), and the manifest is repository-controlled
    ///   input (2.13.2) whose only reader should be the parser. Absent file =
    ///   empty manifest, not an error: a repo can carry gitlinks with no
    ///   manifest at all (that is [`SubmoduleState::Unconfigured`]). No parsed
    ///   `url` is ever handed to a spawn from here: sync/update are write lanes
    ///   this read never triggers (port doc).
    /// * `ls-files -s -z` gives the gitlink side [`link`] needs
    ///   ([`parse_gitlink_listing`]; `-z` because unquoted paths — measured,
    ///   module header).
    /// * `submodule status` (no `--porcelain`/`-z` exists — measured) gives the
    ///   lifecycle prefixes. Its abort on the first unmapped gitlink (rc 128,
    ///   *empty* stdout, module header) is the expected `Unconfigured` state, so
    ///   `E_SUBMODULE_UNCONFIGURED` degrades to synthesizing status lines from
    ///   the gitlinks: rows appear with their recorded OIDs, and only the
    ///   lifecycle letter is lost (an uninitialized child reads `Populated`)
    ///   while the dirty and deviation lanes still discriminate. Every other
    ///   classified failure surfaces via [`classify_submodule_error`].
    /// * Dirtiness needs the porcelain v2 S-fields, which [`GitRead::status`]
    ///   parses away (it returns [`Change`] rows; the raw bytes are not
    ///   exposed), and which git omits from computation (`N…`) whenever
    ///   `submodule.<name>.ignore` / `diff.ignoreSubmodules` is set. Hence the
    ///   extra spawn with `--ignore-submodules=none` — one ~15 ms spawn
    ///   (measured, see [`GitRead::commits_touch_paths`] doc) buying the answer
    ///   "does the child worktree hold unsaved work" under every config, which
    ///   [`parse_dirty_submodule_paths`] reads without guessing.
    ///
    /// The deviation pass runs *last and bounded*: each populated row costs two
    /// `rev-list --count` spawns inside the child checkout (`-C <child>` via
    /// `run_in`, so a relocated `.git` file resolves from inside). Rows past
    /// [`MAX_SUBMODULE_DEV_PROBES`] keep `deviation: None` and set
    /// `deviation_truncated` (D32: the panel must not render "in sync" for a
    /// row it never counted). A failed or unparsable probe leaves `None` for
    /// the same reason — no checkout, no answer.
    fn submodule_listing(&self) -> SubmoduleListResult {
        let manifest_path =
            RepoPath::new(GITMODULES_PATH).map_err(|_| GitError::invalid_path(GITMODULES_PATH))?;
        // Lossy decode matches every other git-facing text read here
        // (`GitOutput::text`): an invalid byte becomes U+FFFD inside a value,
        // which the manifest parser rejects or drops by shape — never a crash,
        // never a silently wrong path.
        let manifest = crate::adapters::fsread::read_one(&self.root, &manifest_path)?;
        let configs = match manifest.as_deref() {
            Some(bytes) => {
                parse_gitmodules(&String::from_utf8_lossy(bytes)).map_err(submodule_parse_error)?
            }
            None => Vec::new(),
        };
        let gitlinks = parse_gitlink_listing(&self.run_checked(&["ls-files", "-s", "-z"])?.stdout);
        // Deliberately *not* a watch-lane site, unlike the two status spawns in this
        // method: `submodule status` was measured at +0.4% with the answer unresolved
        // (`.tmp/r81o-summary.log`), and the parent's `status --ignore-submodules=none`
        // below already carries the injection for the worktree-level dirtiness question,
        // so injecting here would buy a measurement nobody could read.
        let status_output = self.run(&["submodule", "status"])?;
        let statuses: Vec<SubmoduleStatusLine> = if status_output.success {
            parse_submodule_status(&status_output.text()).map_err(submodule_parse_error)?
        } else {
            let (code, _) = classify_submodule_error(&status_output.stderr.to_lowercase());
            if code != crate::ports::E_SUBMODULE_UNCONFIGURED {
                return Err(submodule_failure(&status_output));
            }
            gitlinks
                .iter()
                .map(|entry| SubmoduleStatusLine {
                    // Neutral prefix: the abort means git refuses to say
                    // anything about lifecycle, so nothing may be *claimed*
                    // here; the field only exists to make `link` join the row.
                    prefix: StatusPrefix::Unchanged,
                    sha: entry.oid,
                    path: entry.path.clone(),
                    describe: None,
                })
                .collect()
        };
        // Third status-shaped spawn (`--ignore-submodules=none`, +39.9% measured): the
        // dirty-submodule rows come from this very scan, so it gets the same treatment as
        // `GitRead::status`.
        let dirty_output = self.run_env(
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
            &self.watch_env(),
        )?;
        if !dirty_output.success {
            return Err(dirty_output.failure());
        }
        let dirty =
            parse_dirty_submodule_paths(&dirty_output.stdout).map_err(submodule_parse_error)?;
        let mut rows = link(&configs, &statuses, &dirty);
        // One spawn for every row's registration, deliberately *not* one
        // `git -C <child> config --get remote.origin.url` per row: see
        // `SUBMODULE_CONFIG_PATTERN`'s doc for the budget argument and for what
        // that trade costs (a hand-edited child remote stays invisible).
        //
        // rc 1 with empty stderr means "no `submodule.*` key in local config",
        // the ordinary case for a repository with no submodule or with nothing
        // initialized (`.tmp/probe46.log` B2 / B3: a genuinely broken config is
        // rc 128 with `fatal: bad config line`, so silence here is never a
        // damaged file being reported as empty). Any other failure is a real
        // read failure and fails the listing like its neighbours do — a panel
        // that silently omits every "out of date" badge is worse than an error,
        // because the absence of that badge reads as "up to date".
        let registration_output = self.run(&[
            "config",
            "--local",
            "--get-regexp",
            "-z",
            SUBMODULE_CONFIG_PATTERN,
        ])?;
        if !(registration_output.success
            || registration_output.code == Some(1) && registration_output.stderr.is_empty())
        {
            return Err(submodule_failure(&registration_output));
        }
        let registration_text = String::from_utf8_lossy(&registration_output.stdout);
        let registrations =
            fold_submodule_config(&registration_text).map_err(submodule_config_error)?;
        attach_registrations(&mut rows, &registrations);
        // `link` orders rows by path (BTreeMap), so the panel gets a
        // deterministic alphabetical list without a second sort here.
        let git = self.git();
        // Take the probe targets before mutating: `fill_deviation` needs `&mut
        // rows`, and a row list that shifts under a positional walk would
        // probe the wrong child. A `Populated` row always has a status line
        // (derive_state), so the `filter_map` only drops states the state
        // machine already excludes — those rows need no probe and set no
        // truncation.
        let targets: Vec<(RepoPath, Oid)> = rows
            .iter()
            .filter(|row| row.state == SubmoduleState::Populated)
            .filter_map(|row| row.status.as_ref().map(|line| (row.path.clone(), line.sha)))
            .collect();
        let mut deviation_truncated = false;
        for (probes, (path, recorded)) in targets.into_iter().enumerate() {
            if probes >= MAX_SUBMODULE_DEV_PROBES {
                // Every remaining row would answer the same question with the
                // same two spawns; say "not counted" once and stop.
                deviation_truncated = true;
                break;
            }
            let mut child = self.root.clone();
            for component in path.components() {
                child.push(component);
            }
            // A deleted child directory makes the spawn itself fail (the cwd
            // does not exist); that is the "no checkout" case the doc above
            // promises to *skip*, not to fail the whole panel over. The same
            // reasoning covers a non-zero exit ("not a git repository",
            // unresolved OID after a child GC): the question has no answer
            // here, so the row stays `None` rather than guessing `Matching`.
            let Ok(ahead) = run_in(
                &git,
                Some(&child),
                &[
                    "rev-list",
                    "--count",
                    &format!("{}..HEAD", recorded.to_hex()),
                ],
                &self.spawn_sink(),
            ) else {
                continue;
            };
            let Ok(behind) = run_in(
                &git,
                Some(&child),
                &[
                    "rev-list",
                    "--count",
                    &format!("HEAD..{}", recorded.to_hex()),
                ],
                &self.spawn_sink(),
            ) else {
                continue;
            };
            if !ahead.success || !behind.success {
                continue;
            }
            let parsed = |output: &GitOutput| output.text().trim().parse::<u32>().ok();
            if let (Some(ahead), Some(behind)) = (parsed(&ahead), parsed(&behind)) {
                fill_deviation(&mut rows, &path, Some(CommitDeviation { ahead, behind }));
            }
        }
        Ok(SubmoduleRows {
            entries: rows,
            deviation_truncated,
        })
    }

    /// Raw text of the three EOL config keys, one plain `--get` each (2.10.4
    /// 「CRLF 警告」). See [`GitRead::eol_config`] for why this lane exists at
    /// all; the adapter contract it writes against is entirely about exit
    /// statuses, all measured against git 2.56 in probe `.tmp/eol35`:
    ///
    /// - rc=1 with *both* streams empty means the key is simply unset
    ///   (`q3_absent`/`q3_null`) and answers `None`; it is not an error.
    /// - rc=0 prints the value on stdout — the raw text, including a value the
    ///   typed reader would reject (`q3_bogus`: `core.autocrlf=bogus` prints
    ///   `bogus`). It stays `Some(raw)` here: [`crate::domain::eol::AutoCrlf::parse`]
    ///   and [`crate::domain::eol::parse_boolean`] own classification, and the
    ///   explanation row has to quote the typo verbatim, so pre-classifying in
    ///   the adapter would either duplicate that table or lose the typo.
    /// - any *other* status is a real failure and surfaces as
    ///   [`GitOutput::failure`]. The status quo is the trap this rule avoids:
    ///   `config --bool --get` on the same bogus value exits 128 with
    ///   `fatal: bad boolean config value` (`q3_bogus_bool`) — using `--bool`
    ///   here would turn the exact "git would reject this" case the port must
    ///   *report* into an error that hides it.
    ///
    /// Repeated keys answer with the last value (`q3_repeat`), which is
    /// git's own precedence — `--get-all` would report a value nothing uses.
    ///
    /// The key names are [`crate::app::eol`] constants rather than local
    /// literals: the diagnostic for an unusable value tells the user to edit
    /// *that* key, so the read here and the message there cannot drift apart.
    fn eol_config(&self) -> Result<EolConfigRaw, GitError> {
        Ok(EolConfigRaw {
            autocrlf: self.config_raw(KEY_AUTOCRLF)?,
            eol: self.config_raw(KEY_EOL)?,
            safecrlf: self.config_raw(KEY_SAFE_CRLF)?,
        })
    }

    /// `check-attr -z text eol crlf --stdin`, one spawn per chunk of at most
    /// [`MAX_ATTR_QUERY_CHUNK`] paths. The measured contract is on
    /// [`GitRead::eol_attributes`]; the three adapter-side decisions:
    ///
    /// - **Any non-zero exit discards the chunk's stdout entirely.** Probe
    ///   `eol36` `B_mixed` fed a repo-escaping path after a good one and got
    ///   rc=128 with 17 bytes of the preceding record (`a.mac\0text\0unset\0`)
    ///   already flushed — salvaging that prefix would attribute a half-written
    ///   answer to a file. Those paths are `incomplete`, the chunks that
    ///   answered stand, per the [`EolAttrRows`] contract. A chunk never aborts
    ///   the batch, so one poisoned path cannot turn off the gate for a large
    ///   commit; the whole call fails only when a spawn itself cannot start.
    /// - The attribute names come from [`QUERY_ATTRIBUTES`] and are *named* on
    ///   the command line; `--all` is never added (it refuses to combine with
    ///   named attributes — rc=129, probe `eol37`).
    /// - Only canonical [`RepoPath`] text is ever written, which is what makes
    ///   the byte-for-byte echo matchable against the request in
    ///   [`fold_attr_chunk`].
    fn eol_attributes(&self, paths: &[RepoPath]) -> Result<EolAttrRows, GitError> {
        // The exactly-once invariant has to hold across chunk boundaries too,
        // so repeats are folded out of the *request* first (request order
        // preserved); a chunk then only ever answers distinct paths.
        let mut seen: HashSet<&str> = HashSet::with_capacity(paths.len());
        let mut unique: Vec<RepoPath> = Vec::with_capacity(paths.len());
        for path in paths {
            if !seen.insert(path.as_str()) {
                continue;
            }
            unique.push(path.clone());
        }
        let mut rows = EolAttrRows {
            entries: Vec::with_capacity(unique.len()),
            incomplete: Vec::new(),
        };
        for chunk in unique.chunks(MAX_ATTR_QUERY_CHUNK) {
            let payload = build_attr_request(chunk.iter().map(RepoPath::as_str))
                .map_err(|error| GitError::invalid_path(error.to_string()))?;
            let mut args: Vec<&str> = Vec::with_capacity(QUERY_ATTRIBUTES.len() + 3);
            args.extend(["check-attr", "-z"]);
            args.extend(QUERY_ATTRIBUTES);
            args.push("--stdin");
            let output = self.run_stdin(&args, &payload)?;
            // The exit status is the *whole* rc discipline: rc=0 with everything
            // `unspecified` is a real answer, and so is rc=0 for a directory, a
            // nonexistent path, `.` or the empty path (probe `eol35` `q1` —
            // none of those is an error). Anything else kills the chunk,
            // stdout included; [`fold_attr_chunk`] is the pure half.
            let answered = fold_attr_chunk(chunk, &output.stdout, output.code == Some(0));
            rows.entries.extend(answered.entries);
            rows.incomplete.extend(answered.incomplete);
        }
        Ok(rows)
    }

    /// Working-tree bytes for the CRLF gate. Implemented here rather than left to
    /// the default so the *fallback* lane answers it too: the gix lane already
    /// reads the same files through [`crate::adapters::fsread`], and a session
    /// whose primary lane is libgit2 (which answers nothing on this port) must not
    /// lose the gate just because it fell back to git for the config and
    /// attributes. One reader for all three lanes is also what keeps the
    /// path-traversal guard single-sourced (2.13.2).
    fn worktree_bytes(&self, paths: &[RepoPath]) -> Result<WorktreeBytes, GitError> {
        crate::adapters::fsread::read_batch(&self.root, paths)
    }

    /// Sizes without content, through the same shared reader and the same traversal
    /// guard as [`Self::worktree_bytes`] — the guard is the reason both live here rather
    /// than as a one-line `std::fs::metadata` loop at the call site.
    fn worktree_sizes(&self, paths: &[RepoPath]) -> Result<crate::ports::WorktreeSizes, GitError> {
        crate::adapters::fsread::size_batch(&self.root, paths)
    }

    /// The editor's read through the same shared reader as every other
    /// file-content lane: the bytes live on the filesystem, so this lane
    /// answers them in-process exactly like `worktree_bytes` above — and the
    /// traversal guard stays single-sourced (2.13.2), which matters more here
    /// than anywhere because the same path later feeds a write.
    fn worktree_file_body(&self, path: &RepoPath) -> crate::ports::WorktreeFileBodyResult {
        crate::adapters::fsread::read_one_editable(&self.root, path)
    }

    /// Ignore-file bodies through the same discipline as every other lane
    /// (gap ④): git answers *where* the file is (`--show-toplevel` for the
    /// worktree half, `--git-path info/exclude` for the local exclude file,
    /// which is measured to resolve through to the common dir on linked
    /// worktrees), and the shared fsread helper does the stat-before-read.
    /// Resolving via git rather than hand-joining `.git/info/exclude` is the
    /// point: `.git` may be a file, a symlink or an odd name, and system git
    /// is the definition of where its own files live.
    fn read_ignore_body(
        &self,
        address: &crate::domain::ignore::IgnoreAddress,
    ) -> crate::ports::IgnoreBodyResult {
        use crate::domain::ignore::IgnoreAddress;
        let path = match address {
            IgnoreAddress::Gitignore { directory } => {
                let output = self.run_checked(&["rev-parse", "--show-toplevel"])?;
                let text = output.text();
                let top = text.trim();
                if top.is_empty() {
                    return Err(GitError::not_a_repository(&self.root));
                }
                let mut dir = PathBuf::from(top);
                if let Some(directory) = directory {
                    dir = crate::adapters::fsread::worktree_path(&dir, directory)?;
                }
                dir.push(".gitignore");
                dir
            }
            IgnoreAddress::Exclude => {
                let output = self.run_checked(&["rev-parse", "--git-path", "info/exclude"])?;
                let text = output.text();
                let raw = text.trim();
                if raw.is_empty() {
                    return Err(GitError::not_a_repository(&self.root));
                }
                let candidate = PathBuf::from(raw);
                // `--git-path` answers relative to the process cwd unless the
                // resolved path is already absolute; our spawn cwd is
                // `self.root`, so a relative answer completes against it.
                if candidate.is_absolute() {
                    candidate
                } else {
                    self.root.join(candidate)
                }
            }
        };
        crate::adapters::fsread::read_ignore_body_at(&path, &address.display_path())
    }

    /// One `git cat-file --batch-check` spawn fed `<oid>^{commit>` plus one
    /// `<oid>:<path>` line per requested path on stdin.
    ///
    /// Two measured facts decide the shape of this arm, both from
    /// `.tmp/verget/probe26.log` / `probe27.log` on git 2.56.0.windows.2:
    ///
    /// - **The exit status carries no information about absence, only about
    ///   failure.** Every answerable question exits 0 — a present path, an absent
    ///   path, *all* paths absent, an unresolvable commit, and even an empty query
    ///   list (cases A1-A5, A9). The only non-zero exit measured on this channel is
    ///   128 for "not a git repository" (case C9). So a non-zero rc here is always a
    ///   real failure and is reported as one, and it can never be mistaken for
    ///   "nothing matched" — which is the mistake [`GitRead::tree_entries`] forbids.
    /// - **One spawn is enough** for any selection the UI can produce: 20 000 path
    ///   queries answered in a single process, 20 001 lines, rc 0 (case C11). The
    ///   [`super::fsread`] and [`GitRead::eol_attributes`] lanes chunk because their
    ///   output is per-record *and* their failure mode is per-record; here the whole
    ///   batch is one atomic answer, so chunking would only add spawns that could
    ///   disagree with each other.
    ///
    /// Nothing is added to the argv beyond [`restore::BATCH_CHECK_ARGV`]: no
    /// `core.quotePath` override, because a ` missing` answer echoes the query as raw
    /// UTF-8 whether or not the setting is on (case C1-C7 — spaces, quotes,
    /// backslashes, a path literally named `missing`, non-ASCII, all byte-verbatim),
    /// so [`restore::parse_batch_check`]'s byte-equality check holds without changing
    /// the user's configuration.
    ///
    /// [`restore::BatchCheckError`] is *not* folded into one generic error, because the
    /// three groups say different things to the user:
    /// - `UnknownCommit` reuses the pair the classifier itself mints for an
    ///   unresolvable revision, so the sentence is the same whether git refused to
    ///   resolve it or the probe line came back `missing`.
    /// - `NotACommit` (the oid resolved to a blob/tree/tag that does not peel) is the
    ///   object the caller passed is not a commit — [`E_INVALID_OBJECT`].
    /// - `Short` / `Extra` / `Desync` / `UnknownType` mean the answer could not be read
    ///   at all. These reach the generic git failure on purpose: there is no honest
    ///   specific sentence, and the alternative — falling back to `Absent` — is the one
    ///   answer that makes the user act on a lie.
    fn tree_entries(&self, commit: Oid, paths: &[RepoPath]) -> Result<TreeEntries, GitError> {
        let payload = restore::batch_check_input(&commit, paths);
        let output = self.run_stdin(&restore::BATCH_CHECK_ARGV, &payload)?;
        if !output.success {
            return Err(output.failure());
        }
        let kinds =
            restore::parse_batch_check(&payload, &output.stdout, paths).map_err(|error| {
                let code: &str = match &error {
                    restore::BatchCheckError::UnknownCommit => E_UNKNOWN_REVISION,
                    restore::BatchCheckError::NotACommit => E_INVALID_OBJECT,
                    restore::BatchCheckError::Short { .. }
                    | restore::BatchCheckError::Extra
                    | restore::BatchCheckError::Desync
                    | restore::BatchCheckError::UnknownType(_) => E_GIT_FAILED,
                };
                let key = match &error {
                    restore::BatchCheckError::UnknownCommit => "revision.unknown",
                    restore::BatchCheckError::NotACommit => "object.invalid",
                    _ => "error.git_failed",
                };
                GitError::new(code, key).with_context(format!(
                    "cat-file --batch-check for {commit}: {error:?} ({} paths queried)",
                    paths.len()
                ))
            })?;
        Ok(TreeEntries {
            entries: paths.iter().cloned().zip(kinds).collect(),
        })
    }

    /// Entry modes from `ls-tree -z` (commit trees) and `ls-files -s -z`
    /// (stage-0 index), plus [`IndexMode::from_worktree_file`] for the untracked
    /// half of `ModeSource::Worktree` — the same rule the gix lane documents and
    /// the same answers (the gix-lane test asserts equality on one fixture).
    /// The `-z` record shapes and the "missing path is no record, rc 0" rule are
    /// measured on git 2.56.0.windows.2 in `.tmp/mode-wt2/probe3.log` (L2–L5).
    fn entry_modes(&self, paths: &[&RepoPath], source: ModeSource) -> EntryModesResult {
        // Never spawn with an empty pathspec set: `ls-files`/`ls-tree` without
        // paths would answer for the *whole* repository.
        if paths.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut out = BTreeMap::new();
        let list_index = |out: &mut BTreeMap<String, IndexMode>| -> Result<(), GitError> {
            for chunk in chunk_pathspecs_for_argv(paths) {
                let mut args: Vec<&str> = vec!["ls-files", "-s", "-z", "--"];
                args.extend(chunk.iter().map(String::as_str));
                let output = self.run(&args)?;
                if !output.success {
                    return Err(output.failure());
                }
                parse_ls_files_s_z(&output.stdout, &mut *out);
            }
            Ok(())
        };
        match source {
            ModeSource::Commit(commit) => {
                // `{oid}^{commit}` instead of the bare oid: raw, `ls-tree`
                // resolves a tree oid to that very tree and answers rc 0 with
                // tree entries — a silently different answer from the gix lane
                // (measured on git 2.56.0.windows.2, `.tmp/mode-wt3/probe5.log`).
                // The peel makes every non-commit, present or absent, fail, and
                // both failure spellings land in `is_missing_object`
                // (`expected commit type` / `Not a valid object name`), so the
                // empty-revision answer matches the gix lane's `find_commit`
                // degradation for every oid shape.
                let rev = format!("{}^{{commit}}", commit.to_hex());
                for chunk in chunk_pathspecs_for_argv(paths) {
                    let mut args: Vec<&str> = vec!["ls-tree", "-z", &rev, "--"];
                    args.extend(chunk.iter().map(String::as_str));
                    let output = self.run(&args)?;
                    if !output.success {
                        if is_missing_object(&output.stderr.to_lowercase()) {
                            return Ok(BTreeMap::new());
                        }
                        return Err(output.failure());
                    }
                    parse_ls_tree_z(&output.stdout, &mut out);
                }
            }
            ModeSource::Index => list_index(&mut out)?,
            ModeSource::Worktree => {
                list_index(&mut out)?;
                // Tracked paths are done — a tracked file's worktree mode *is*
                // its index mode on this platform (`.tmp/mode-wt/probe2.log`
                // Q1). Untracked (and deleted-from-worktree-but-tracked, which
                // `ls-files` still reports, probe3.log L5) paths take git's own
                // add heuristic, matching the gix lane arm for arm.
                for path in paths {
                    if out.contains_key(path.as_str()) {
                        continue;
                    }
                    let mode = IndexMode::from_worktree_file(&self.root, path.as_str());
                    if mode != IndexMode::Unknown {
                        out.insert(path.as_str().to_string(), mode);
                    }
                }
            }
        }
        Ok(out)
    }

    fn trust_report(&self) -> Result<TrustReport, GitError> {
        let probe = run(
            &self.git(),
            &self.root,
            &["rev-parse", "--absolute-git-dir"],
            &self.spawn_sink(),
        )?;
        if !probe.success {
            // `safe.directory` mismatch makes git refuse; surface it as an
            // ownership warning instead of a generic failure (2.10.4).
            if probe.stderr.to_lowercase().contains("dubious ownership") {
                return Ok(TrustReport {
                    executable_keys: Vec::new(),
                    hooks_present: false,
                    unsafe_ownership: true,
                    // A refusal we understood is an answer, not a missing check.
                    audit_unavailable: false,
                });
            }
            return Err(probe.failure());
        }
        let git_dir_text = probe.text();
        let hooks_present = trust::hooks_present(std::path::Path::new(git_dir_text.trim()));
        let output = run(
            &self.git(),
            &self.root,
            // `--includes` expands the repository's own include chain while keeping the
            // local scope: global and system config are still excluded, and every file in
            // the chain is read as local config. Without it, a `.git/config` whose only
            // executable settings live behind `include.path`/`includeIf` would pass the
            // audit. A missing include target is not an error to git (the include key
            // itself is flagged in `domain::trust`), while an unreadable, malformed or
            // cyclic chain exits non-zero and becomes `audit_unavailable` fail-closed.
            &["config", "--local", CONFIG_INCLUDES_ARG, "--list", "-z"],
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Err(output.failure());
        }
        let mut entries: Vec<(String, String)> = Vec::new();
        for chunk in output.stdout.split(|byte| *byte == 0) {
            if chunk.is_empty() {
                continue;
            }
            let (key, value) = match chunk.iter().position(|byte| *byte == b'\n') {
                Some(index) => (&chunk[..index], &chunk[index + 1..]),
                None => (chunk, &[][..]),
            };
            entries.push((
                String::from_utf8_lossy(key).into_owned(),
                String::from_utf8_lossy(value).into_owned(),
            ));
        }
        Ok(trust::audit(&entries, hooks_present, false))
    }

    fn attach_watch_policy(&mut self, policy: WatchPolicy) {
        // A fresh cell per attach: a re-attach is the app re-opening (or re-configuring)
        // the repository, and an ownership claim earned under the previous policy must
        // not survive it — the old daemon's fate is what the previous lane's
        // [`Self::stop_watch_lane`] call, if any, decided.
        self.watch = Some(WatchLane {
            policy,
            capability: CapabilityCell::new(),
        });
    }

    fn stop_watch_lane(&self) {
        // `take_ownership` consumes the flag, so exactly one stop spawn per claimed
        // start, and a daemon a foreign tool started is left running (the port doc
        // states why this is a method rather than `Drop`: a spawn inside `Drop` cannot
        // report its failure; the trace sink below is where that report lands).
        let Some(lane) = &self.watch else {
            return;
        };
        if !lane.capability.take_ownership() {
            return;
        }
        // Stop must be asked *from inside* the repository — the daemon's own command
        // line carries no repo path, so `stop` is resolved against the cwd
        // (`.tmp/r81p2-handles.log`). The outcome is deliberately ignored: an already-
        // stopped daemon exits 1 harmlessly (`watchlane::FSMONITOR_STOP_ARGV`'s doc), and
        // nothing the caller could do differently would follow from any other outcome.
        // The spawn still records through the sink, so a diagnostic can see it happened.
        let _ = self.run(&FSMONITOR_STOP_ARGV);
    }
}

/// Worktree lane over the system `git` executable (DESIGN.md 2.9.2 / 2.9.8).
///
/// Lives on the read lane because everything here is `&self` and non-network, and
/// because a second lane would be a second `CliGit` with nothing second about it. The
/// writes (`add` / `remove` / `prune`) mutate the *repository's* worktree registry, not
/// its index or refs. The trust audit needs no worktree-specific key (DESIGN.md 2.13.2):
/// no configuration key redirects this lane — every spawn is the configured git binary
/// itself — and the one repository-controlled execution surface the lane reaches, the
/// `post-checkout` hook that fires on `add` (measured, git 2.56), is already covered by
/// the audit: [`crate::domain::trust::TrustReport::hooks_present`] flags any real hook in
/// `.git/hooks`, and a repository that relocates hooks does so through `core.hooksPath`,
/// which is one of the report's `executable_keys`. Either way the existing audit answers
/// the question this lane would ask, so the session layer's single trust gate in front of
/// [`GitWorktree::add`] is sufficient.
impl GitWorktree for CliGit {
    fn set_trace_sink(&self, sink: TraceSink) {
        // One cell for every port this struct implements: a worktree add on the
        // same adapter as a status poll records into whichever sink is armed.
        self.sink.arm(sink);
    }

    fn list(&self) -> Result<Vec<WorktreeEntry>, GitError> {
        let output = self.run_checked(&["worktree", "list", "--porcelain"])?;
        Ok(parse_worktree_list(&output.text()))
    }

    /// One `git status --porcelain` against one working copy, run with that directory as
    /// the child's cwd.
    ///
    /// No `-C` and no pathspec: `run_in` sets the child's working directory directly, and
    /// measured on git 2.56 the plain form in the target directory is what costs the 20 ms
    /// warm / 58 ms cold documented on
    /// [`crate::domain::worktree::DIRTY_SCAN_COLD_MS_PER_WORKTREE`]. The path never
    /// reaches argv, so it cannot be re-read as a switch — the channel that
    /// [`crate::domain::worktree::validate_worktree_path`] exists to close for `add` is
    /// not even opened here.
    ///
    /// `--porcelain=v1 -z` rather than the main lane's `v2`: v2 always leads with its
    /// `# branch.oid` / `# branch.head` headers, so "did it print anything" — the whole
    /// test this badge needs, see [`crate::domain::worktree::status_output_has_rows`] —
    /// would answer "dirty" for every worktree on a branch. v1 prints literally nothing
    /// for a clean tree (`.tmp/m50-wtdirty/probe6.log` A1). `-z` keeps paths raw instead
    /// of quoted-and-escaped, and `--untracked-files=normal` is the main lane's value so
    /// the badge and the Changes view agree about untracked files. `--no` was measured and
    /// rejected on both counts (`.tmp/m50-wtdirty/probe7.log`): on a cold 2 000-file tree it
    /// costs 53.9 ms against 53.6 ms for `normal` — no saving at all — and with one untracked
    /// file present it prints nothing (0 bytes against 20), which would badge a tree "clean"
    /// while an uncommitted build output sits in it.
    ///
    /// `--no-optional-locks` is *not* passed. It looks like the safety-relevant flag
    /// (it stops status from rewriting `.git/index`), but the measurement that mattered
    /// says otherwise: on a stat-dirty tree the scan ran the repository's own clean filter
    /// 3 times *with* the flag and rewrote nothing, and 1 time without it while rewriting
    /// the index (`.tmp/m50-wtdirty/probe6.log` A2 vs A5). The flag buys a quieter index
    /// and no filter safety at all; the safety comes from the caller's trust gate. Adding
    /// it would also change the answer shape — a scan that cannot take the lock may
    /// report a tree as clean when a concurrent write is mid-flight, which is exactly the
    /// lie the tri-state exists to prevent.
    fn dirtiness(&self, worktree_path: &Path) -> Result<WorktreeDirtiness, GitError> {
        // Neutralise-only: `status_env_for(.., Capability::Unmeasurable)` answers `false`
        // with the switch off (the security half — a foreign hook must not run on this
        // read — is free) and `None` with the switch on. Enabling here is deliberately
        // unmeasured: the probe's answer describes `self.root`, not `worktree_path`, and
        // a linked worktree would need its own probe and its own daemon per badge —
        // enabling unmeasured is exactly what the Unmeasurable state declines.
        let env = match &self.watch {
            Some(lane) => match self.watch_version() {
                Some((major, minor)) => lane
                    .policy
                    .status_env_for(major, minor, Capability::Unmeasurable)
                    .map(|pair| config_env(&[pair]))
                    .unwrap_or_default(),
                None => Vec::new(),
            },
            None => Vec::new(),
        };
        let output = run_spawn(
            &self.git(),
            Some(worktree_path),
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
                "--no-renames",
            ],
            None,
            &env,
            &self.spawn_sink(),
        )?;
        // Bytes, never `output.text()`: `-z` separates records with NUL and prints paths
        // in the filesystem's own encoding, so the locale-heuristic decoder would corrupt
        // the very paths a non-ASCII working copy is made of. Only emptiness is read.
        //
        // A non-zero exit is *not* an error here — it becomes `Unknown`, because one
        // broken registration must not blank the whole panel's badges (port contract).
        // Measured rc 128 shapes: directory vanished (8.8 ms,
        // `.tmp/m50-wtdirty/probe2.log`) and bare repository (8.5 ms,
        // `.tmp/m50-wtdirty/probe3.log`).
        Ok(dirty_state_from_status(output.success, &output.stdout))
    }

    fn add(&self, request: &WorktreeAdd<'_>) -> Result<(), GitError> {
        // Everything that decides *what git will do* is decided in the pure builder, so
        // the measured argv ordering is covered by unit tests instead of by an
        // integration test nobody runs before a release. Nothing is spawned before it
        // returns Ok: the reason git's own behaviour cannot be relied on here is that a
        // rejected path still leaves the created branch behind.
        //
        // `run_hooks` also resolves in the builder, which places the `-c` override *before*
        // the `worktree` subcommand — `self.run` forwards argv verbatim, so a suffix
        // position would make git read it as a path.
        let args = worktree_add_args(request).map_err(|error| {
            // The builder already knows which slot it refused and what value was in it
            // (see `WorktreeRequestError`), so the reported value needs no guesswork here:
            // the earlier code had to re-derive "was this the branch or the path?" from the
            // same arguments, which is the kind of duplication that drifts.
            worktree_request_error(&error)
        })?;
        let output = self.run(&args)?;
        if output.success {
            return Ok(());
        }
        Err(worktree_failure(&output))
    }

    fn remove(&self, path: &str, force: bool) -> Result<(), GitError> {
        // Deliberately the weaker check: removing is the *recovery* path for a registry
        // entry, including one an older version or another tool put somewhere this client
        // would not create (see [`validate_existing_worktree_path`]).
        let args =
            worktree_remove_args(path, force).map_err(|error| worktree_request_error(&error))?;
        let output = self.run(&args)?;
        if output.success {
            return Ok(());
        }
        Err(worktree_failure(&output))
    }

    fn prune(&self, dry_run: bool) -> Result<Vec<String>, GitError> {
        // The list is read from git's own registry rather than from the prune's output,
        // because there is nothing to read: `prune --porcelain` does not exist (rc 129),
        // `--dry-run` prints its `Removing worktrees/<name>: <reason>` lines on stderr
        // with the `<name>` being the admin directory's *basename* rather than the path,
        // and a real prune is silent on both streams even with `-v`.
        let prunable: Vec<String> = self
            .list()?
            .into_iter()
            .filter(|entry| entry.is_prunable())
            .map(|entry| entry.path)
            .collect();
        if prunable.is_empty() {
            // Nothing stale, so nothing to spawn. A user pressing Prune on a clean
            // repository gets an empty answer rather than a git run whose stderr they
            // could not distinguish from a failure.
            return Ok(Vec::new());
        }
        if dry_run {
            return Ok(prunable);
        }
        let output = self.run(&["worktree", "prune"])?;
        if !output.success {
            return Err(worktree_failure(&output));
        }
        // What git actually forgot, by diffing against the registry it had. Anything the
        // dry run promised and git kept (a lock, a race) stays out of the list, so the
        // panel never reports a removal that did not happen.
        let after = self.list()?;
        let remaining: std::collections::HashSet<&str> =
            after.iter().map(|entry| entry.path.as_str()).collect();
        Ok(prunable
            .into_iter()
            .filter(|path| !remaining.contains(path.as_str()))
            .collect())
    }
}

impl GitSubmodule for CliGit {
    fn set_trace_sink(&self, sink: TraceSink) {
        // Same single cell as the read and worktree ports on this struct.
        self.sink.arm(sink);
    }

    fn submodule_update(&self, request: &SubmoduleUpdate<'_>) -> Result<(), GitError> {
        // Same division of labour as [`GitWorktree::add`]: the pure builder decides
        // what git will do (and refuses what it cannot make safe) so the measured
        // argv ordering is covered by unit tests, and nothing is spawned before it
        // returns `Ok`. The refusal that matters here is the path validator — a
        // submodule update is a fetch *plus a checkout into a directory*, so an
        // option-shaped or absolute path would act on repositories outside this one
        // rather than merely list them.
        let args =
            submodule_update_args(request).map_err(|error| submodule_request_failure(&error))?;
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = self.run(&borrowed)?;
        if output.success {
            return Ok(());
        }
        // No swallow-and-retry, and no retry with the transport override. A blocked
        // local transport is reported as blocked (see the port contract): the
        // override changes what the operation is *allowed to touch*, so it belongs to
        // a user-confirmed re-run, not to an adapter's idea of helpfulness.
        Err(submodule_failure(&output))
    }

    fn submodule_sync(&self, paths: &[&str]) -> Result<(), GitError> {
        // Deliberately not folded into `submodule_update`: `.tmp/probe40.log` P1a
        // shows an update alone leaves both the parent's `submodule.<name>.url` and
        // the child's `remote.origin.url` on the old location, and the child's next
        // fetch then fails against a path the user already moved. The output lines
        // are ignored on purpose (P2: one line per *registered* child, not per
        // changed URL), so a caller can never build a claim from them.
        let args = submodule_sync_args(paths).map_err(|error| submodule_request_failure(&error))?;
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = self.run(&borrowed)?;
        if output.success {
            return Ok(());
        }
        Err(submodule_failure(&output))
    }
}

/// Turns a failed `git worktree …` into the error the panel can act on (2.10.4).
///
/// The message comes from the domain classifier, never from git's stderr: git localizes
/// nothing today but a raw stderr in a dialog teaches the user to read git rather than
/// the app. git's own text is preserved in `context`, credential-scrubbed like every
/// other command failure.
fn worktree_failure(output: &GitOutput) -> GitError {
    let (code, key) = classify_worktree_error(&output.stderr.to_lowercase());
    GitError::new(code, key).with_context(output.context())
}

/// A refused worktree request, before git ever ran.
///
/// The code, the message key *and* the offending value all come from the domain enum, so
/// the distinction the panel needs (bad path vs. bad branch name vs. bad revision) cannot
/// drift from the distinction the builder actually made -- nor can the value the task
/// centre shows disagree with the field the panel marks.
fn worktree_request_error(error: &WorktreeRequestError) -> GitError {
    GitError::new(error.code(), error.message_key()).with_context(error.value().to_string())
}

/// How many populated submodule rows the deviation pass counts before reporting
/// `deviation_truncated` (see [`crate::ports::SubmoduleRows`]).
///
/// Derivation: one row costs two `rev-list --count` spawns and one CLI spawn
/// measures ~15ms (the same measurement [`crate::ports::GitRead::commits_touch_paths`]
/// documents and `MAX_PATH_SCAN_BATCHES` reuses), so a row costs ~30ms and 10
/// rows land on the 300ms interactive-read budget DESIGN §3 already commits to
/// for incremental status — the panel refresh a submodule read joins. A
/// repo-wide row cap would be the wrong unit: rows whose child has no checkout
/// cost zero spawns, so the honest limit is on *probes actually run*, not on
/// rows shown. Realistic submodule counts are single digits (the feature exists
/// for vendored dependencies, not for `node_modules`), so the cap only engages
/// on configurations that would already price the click above budget.
const MAX_SUBMODULE_DEV_PROBES: usize = 10;

/// Turns a failed `git submodule status` into the error the panel can act on
/// (2.10.4) — the worktree lane's [`worktree_failure`] posture with the
/// submodule classifier.
fn submodule_failure(output: &GitOutput) -> GitError {
    let (code, key) = classify_submodule_error(&output.stderr.to_lowercase());
    GitError::new(code, key).with_context(output.context())
}

/// A submodule request the pure builder refused before git ran.
///
/// Mirrors [`worktree_request_error`]: code, message key and the offending value
/// all come from [`SubmoduleRequestError`], so the path the panel highlights is
/// the path the validator actually rejected rather than one re-derived here.
fn submodule_request_failure(error: &SubmoduleRequestError) -> GitError {
    GitError::new(error.code(), error.message_key()).with_context(error.value().to_string())
}

/// A manifest or status output the pure parser refused. Unlike
/// [`submodule_failure`] there is no git stderr to preserve (git ran fine, or
/// was never asked — `.gitmodules` is read as a file): the parse failed on the
/// *content*, and re-reading attacker-shaped bytes into `context` would put
/// manifest text into a dialog. The structured identity (line number, section
/// name) is what the detail panel needs. `SubmoduleError` has no stable code of
/// its own (unlike [`crate::domain::submodule::SubmoduleRequestError`]), so the
/// family's parse arm is fixed here and the message key comes from the error.
fn submodule_parse_error(error: SubmoduleError) -> GitError {
    GitError::new(crate::ports::E_SUBMODULE_PARSE_FAILED, error.message_key())
        .with_context(format!("{error:?}"))
}

/// A registration view this reader could not interpret (see
/// [`SubmoduleConfigError`]). Shares the parse-failure code with the manifest
/// parser because the user's action is identical — the panel is wrong, not the
/// repository — and carries the variant name as its message key.
fn submodule_config_error(error: SubmoduleConfigError) -> GitError {
    GitError::new(crate::ports::E_SUBMODULE_PARSE_FAILED, error.message_key())
        .with_context(format!("{error:?}"))
}

/// Paths per `git check-attr -z --stdin` spawn in
/// [`GitRead::eol_attributes`].
///
/// Derivation: probe `eol36` `D_batch2000` resolved 2000 paths × 3 attributes
/// in one spawn in 26 ms — ~9% of the 300 ms interactive-read budget DESIGN §3
/// commits to and that `MAX_PATH_SCAN_BATCHES` and [`MAX_SUBMODULE_DEV_PROBES`]
/// are derived against — with 126 679 stdout bytes, orders of magnitude below
/// any pipe limit, and [`crate::domain::eol::fold_attr_records`]'s doc treats
/// 20 000 records as routine. 2000 is therefore a width git was *measured* at
/// rather than extrapolated to: it is at least four times the largest commit a
/// desktop client normally stages whole (the lane's other per-path cap,
/// `MAX_IGNORED_FILES`, is 500 for a UI-list budget, and this query feeds a
/// gate, not a list), while keeping every chunk inside one budgeted spawn even
/// on hardware several times slower than the probe machine. Chunking — rather
/// than one spawn for the whole batch — is what the [`EolAttrRows`] contract
/// requires: a poisoned path fatals exactly its own chunk (rc=128 kills a whole
/// spawn), so the cap also sets how much of a batch one bad path can turn into
/// `incomplete`.
const MAX_ATTR_QUERY_CHUNK: usize = 2000;

/// Decode one `git config --get <key>` output onto the [`EolConfigRaw`]
/// spelling: `Some(Some(value))` = set, `Some(None)` = unset, `None` = the
/// spawn failed and the caller must surface [`GitOutput::failure`].
///
/// Basis: probe `.tmp/eol35` `q3_*` against git 2.56 — an unset key exits 1
/// with both streams empty (`q3_absent`, `q3_null`); a set key exits 0 and
/// prints the raw text, including a value the typed reader fatals on
/// (`q3_bogus` prints `bogus` where `--bool --get` exits 128, `q3_bogus_bool`);
/// a repeated key prints the last value (`q3_repeat`). The 1-vs-128 split is
/// the whole contract: 1 is the documented "no match" and only *other* exits
/// are errors, which is why the adapter never adds `--bool` — it would convert
/// the exact unusable-value case the port must report into a spawn failure.
///
/// Only the line terminator is trimmed: config values legitimately end in
/// spaces and the port's job is to quote git's answer verbatim.
fn config_get_answer(output: &GitOutput) -> Option<Option<String>> {
    if output.code == Some(0) {
        let text = output.text();
        let line = text.strip_suffix('\n').unwrap_or(&text);
        return Some(Some(line.strip_suffix('\r').unwrap_or(line).to_string()));
    }
    if output.code == Some(1) && output.stdout.is_empty() && output.stderr.is_empty() {
        return Some(None);
    }
    None
}

/// Fold one chunk's `check-attr -z` stdout onto its requested paths, honouring
/// the [`EolAttrRows`] invariant for that chunk: every *distinct* requested
/// path appears exactly once in `entries` — with [`EolAttributes::NONE`] when
/// unknown — and every unknown one is additionally named in `incomplete`, in
/// request order.
///
/// The pure layer owns the framing ([`parse_check_attr_stream`],
/// [`fold_attr_records`]); what is left for the adapter is the *degradation*
/// rule, and that rule is a pure function of (request, stdout, rc), so it
/// lives here rather than inline in the spawn loop:
///
/// - `accepted == false` kills the whole chunk regardless of stdout — probe
///   `eol36` `B_mixed` proves a fatal rc=128 can leave 17 flushed bytes of a
///   complete-looking record (`a.mac\0text\0unset\0`) on stdout, and
///   attributing that prefix to a file is the one outcome the gate must never
///   produce. A parse error on an rc=0 stream (framing we do not recognise)
///   degrades identically.
/// - Matching is by the canonical request string: [`RepoPath`] is already
///   slash-canonical, git echoes the request bytes untouched (probe `eol35`
///   `q1`), and [`build_attr_request`] refuses the only byte (`\0`) that could
///   break that echo — so an echo that is not exactly a requested path is
///   something else answering and is dropped, never re-canonicalised onto a
///   real path.
/// - A path that never appears, or appears with a missing attribute, is
///   unknown: absence is never the benign-looking all-`unspecified` answer,
///   and only what git actually printed all three values for becomes `Some`
///   ([`crate::domain::eol::CheckAttrValues::is_complete`]).
/// - Repeated request paths share one answer and are named once — "exactly
///   once" is what lets the caller index by position without double-counting
///   a path staged under two statuses.
fn fold_attr_chunk(chunk: &[RepoPath], stdout: &[u8], accepted: bool) -> EolAttrRows {
    let mut answered: HashMap<String, EolAttributes> = HashMap::new();
    if accepted {
        if let Ok(records) = parse_check_attr_stream(stdout) {
            for (echoed, values) in fold_attr_records(records) {
                if let Some(attributes) = values.to_attributes() {
                    // First echo wins, mirroring `fold_attr_records`: a stream
                    // that answers one path twice says the same thing twice,
                    // and "first" is the choice no later caller can undo.
                    answered.entry(echoed).or_insert(attributes);
                }
            }
        }
    }
    let mut rows = EolAttrRows {
        entries: Vec::with_capacity(chunk.len()),
        incomplete: Vec::new(),
    };
    let mut seen: HashSet<&str> = HashSet::new();
    for path in chunk {
        let key = path.as_str();
        if !seen.insert(key) {
            continue;
        }
        match answered.get(key) {
            Some(attributes) => rows.entries.push((path.clone(), *attributes)),
            None => {
                rows.entries.push((path.clone(), EolAttributes::NONE));
                rows.incomplete.push(path.clone());
            }
        }
    }
    rows
}

/// Fold one chunk's `check-attr -z filter` stdout onto its requested paths for
/// [`crate::ports::GitLfs::filter_attribution`], returning git's **raw answer value** per
/// answered path and *nothing* for unanswered ones — absence is how this port
/// spells "unknown", so a degraded chunk must never degrade into the
/// benign-looking `unspecified` (the port doc states why the two sentences
/// differ).
///
/// The same degradation rule as [`fold_attr_chunk`], because it is a pure
/// function of (request, stdout, rc) and the probe evidence is the same probe
/// (`eol36` `B_mixed`: a fatal rc=128 leaves flushed bytes of a *complete-
/// looking* record on stdout, and attributing a flushed prefix to a file is
/// the one outcome no attribute fold may produce):
///
/// - `accepted == false` answers nothing. A parse error on an rc=0 stream
///   (`parse_check_attr_stream` refuses `Truncated`/`Ragged`) degrades
///   identically for the same reason.
/// - Records are keyed on the canonical request string; git echoes the request
///   bytes untouched (probe `laneA-attr-1213` `out3.bin`: spaces, non-ASCII
///   and even a literal backslash come back byte-identical) and
///   [`build_attr_request`] refuses the only byte that could break the echo.
///   An echo that is not exactly a requested path is dropped, never
///   re-canonicalised onto a real path.
/// - Records for a *different* attribute name than `filter` are ignored: the
///   fold does not assume the stream only carries what we asked for.
/// - Repeated echoes keep the first, mirroring [`fold_attr_records`].
fn fold_filter_chunk(
    chunk: &[RepoPath],
    stdout: &[u8],
    accepted: bool,
) -> BTreeMap<String, String> {
    let mut answered: HashMap<&str, String> = HashMap::new();
    if accepted {
        if let Ok(records) = parse_check_attr_stream(stdout) {
            for record in records {
                if record.name == "filter" {
                    answered
                        .entry(record.path)
                        .or_insert_with(|| record.value.to_string());
                }
            }
        }
    }
    let mut answers = BTreeMap::new();
    for path in chunk {
        if let Some(value) = answered.get(path.as_str()) {
            answers.insert(path.as_str().to_string(), value.clone());
        }
    }
    answers
}

/// `git symbolic-ref --short -q HEAD`; shared by the read and sync lanes
/// because pull/reset needs the current branch too.
fn symbolic_branch_at(
    program: &Path,
    root: &Path,
    sink: &TraceSink,
) -> Result<Option<String>, GitError> {
    let output = run(
        program,
        root,
        &["symbolic-ref", "--short", "-q", "HEAD"],
        sink,
    )?;
    if !output.success {
        // Detached HEAD (or not a repository); head() decides which.
        return Ok(None);
    }
    let name = output.text().trim().to_string();
    if name.is_empty() {
        Ok(None)
    } else {
        Ok(Some(name))
    }
}

/// Index-stage blob: success means the stage exists (an empty blob is still
/// present), failure means the stage is absent.
fn blob_of_spec(output: GitOutput) -> Result<Option<Vec<u8>>, GitError> {
    if output.success {
        Ok(Some(output.stdout))
    } else {
        Ok(None)
    }
}

/// Network sync lane over the system `git` executable (D3).
pub struct CliSync {
    program: GitProgram,
    root: PathBuf,
    /// This repository's credential handle, installed once at open. `None` is the
    /// testing/tooling lane: every spawn then falls back to the keyring plan, i.e. it
    /// behaves exactly like terminal git. A production session always has one — see
    /// [`crate::app::session::RepoSession::attach_credentials`].
    credentials: Option<Arc<crate::domain::credentials::CredentialHandle>>,
    /// The cancellation flag of the operation currently running on this lane. Always a
    /// fresh unset flag until [`GitSync::set_cancellation`] replaces it, so a lane that
    /// nobody armed is "nobody pressed Stop" rather than a stale cancelled token that
    /// would skip the next remote.
    ///
    /// A cell around the flag rather than the flag itself because [`crate::ports::GitClone`]
    /// is `&self` (clone methods take `&self`) while [`crate::ports::GitSync`] is
    /// `&mut self`: both ports arm the *same* authority for the operation they are about
    /// to run, and one lane must not end up with two notions of "was Stop pressed".
    cancellation: CancellationCell,
    /// The execution-trace sink of the operation currently running on this lane;
    /// same cell reasoning as [`Self::cancellation`] — see [`TraceSinkCell`].
    sink: TraceSinkCell,
    /// This repository's 「运行 Git hooks」 answer, installed by the session next to the copy
    /// handed to the write lane. `None` is the unattached lane and resolves through
    /// [`crate::domain::hooks::HookPolicy::resolve`] with `None`, i.e. the documented
    /// baseline — the same honest fallback an unattached session gives.
    ///
    /// A live cell rather than a resolved bool, so a settings save reaches an already-open
    /// repository (DESIGN.md 2.11.2 applies to repositories that are already tabs), and shared
    /// with the write lane so the two lanes cannot answer one switch two ways: see
    /// [`crate::ports::GitSync::attach_hook_policy`] for what that inconsistency measured like.
    hooks: Option<crate::domain::hooks::HookPolicy>,
}

impl CliSync {
    pub fn new(root: &Path) -> Self {
        Self {
            program: shared_program(None),
            root: root.to_path_buf(),
            credentials: None,
            cancellation: CancellationCell::new(),
            sink: TraceSinkCell::new(),
            hooks: None,
        }
    }

    pub fn with_program(root: &Path, program: impl Into<PathBuf>) -> Self {
        Self {
            program: Arc::new(std::sync::Mutex::new(program.into())),
            root: root.to_path_buf(),
            credentials: None,
            cancellation: CancellationCell::new(),
            sink: TraceSinkCell::new(),
            hooks: None,
        }
    }

    /// Attach to the process-wide handle (see CliGit::with_handle).
    pub fn with_handle(root: &Path, program: GitProgram) -> Self {
        Self {
            program,
            root: root.to_path_buf(),
            credentials: None,
            cancellation: CancellationCell::new(),
            sink: TraceSinkCell::new(),
            hooks: None,
        }
    }

    /// Test-only mirror of [`GitCli::clone_plan_for`]: the credential plan this clone
    /// lane would use, assertable without spawning git.
    #[cfg(test)]
    fn clone_plan_for(
        &self,
        url: &str,
        credential: Option<&crate::domain::credentials::SessionCredential>,
    ) -> SyncCredentialPlan {
        clone_plan(self.credentials.as_deref(), url, credential)
    }

    fn git(&self) -> PathBuf {
        current_program(&self.program)
    }

    /// The flag to hand a spawn about to run, from the shared cell.
    fn cancel_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.cancellation.flag()
    }

    /// The sink a spawn about to run should record into.
    fn spawn_sink(&self) -> TraceSink {
        self.sink.sink()
    }

    /// Every network spawn on this lane goes through here rather than calling
    /// [`run_plan`] directly, which is what makes "the Stop button works for every
    /// network operation" a structural property instead of something each call site has
    /// to remember. The flag is read *before* the spawn and carried through it, so a Stop
    /// pressed after git started still flips the Arc this spawn is polling.
    fn spawn_plan(&self, plan: &SyncCredentialPlan, args: &[&str]) -> Result<GitOutput, GitError> {
        let cancel = self.cancel_flag();
        run_plan(
            &self.git(),
            Some(&self.root),
            plan,
            args,
            Some(&cancel),
            &self.spawn_sink(),
        )
    }

    fn is_cancelled(&self) -> bool {
        self.cancel_flag().load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The directory whose `objects/info/` holds the commit-graph, plus the same directory as
    /// `PathBuf` for the write's cwd.
    ///
    /// `rev-parse --git-common-dir`, *not* the `--absolute-git-dir` that
    /// [`CliGit::git_dir`] uses for `MERGE_HEAD`. Measured across five repository shapes
    /// (`.tmp/cg-probe12.log`, git 2.56.0.windows.2):
    ///
    /// | shape | `--absolute-git-dir` | where `commit-graph write` put the file |
    /// |---|---|---|
    /// | plain checkout | `<root>/.git` | there (matches) |
    /// | **linked worktree** | `<root>/.git/worktrees/wt` | **`<root>/.git` — the common dir** |
    /// | submodule (`.git` is a `gitdir:` pointer) | `<super>/.git/modules/lib` | there |
    /// | bare clone | `<bare>.git` | there |
    /// | superproject | `<super>/.git` | there |
    ///
    /// The worktree row is the bug this prevents, and it is a *loop*, not a cosmetic miss: the
    /// per-worktree directory has no `objects/` at all, so a policy keyed on it reads "no graph"
    /// forever, writes one (successfully, into the common dir) and then reads "no graph" again on the
    /// next tick — writing a 60-byte-per-commit artefact once a minute, forever, in a repository whose
    /// history was never the problem. The graph is an object-store artefact and the object store is
    /// shared, which is the same reason [`crate::adapters::volume::object_store_dir`] exists.
    ///
    /// The value is anchored at the root when git reports it relatively — measured, a plain checkout
    /// answers `.git` and a bare clone answers `.` — because a relative path resolved against the
    /// process cwd rather than the repository would point at whatever directory the app happened to
    /// start in. An absolute value is used as given, exactly like `gitdir_link_target`'s rule.
    fn graph_dir(&self) -> Result<PathBuf, GitError> {
        let output = run_spawn(
            &self.git(),
            Some(&self.root),
            &["rev-parse", "--git-common-dir"],
            None,
            &[],
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Err(GitError::not_a_repository(&self.root));
        }
        let text = output.text();
        let raw = text.trim();
        if raw.is_empty() {
            return Err(GitError::not_a_repository(&self.root));
        }
        let path = PathBuf::from(raw);
        Ok(if path.is_absolute() {
            path
        } else {
            self.root.join(path)
        })
    }

    /// The two `stat`s behind the commit-graph policy — see [`GitSync::graph_artefact`].
    ///
    /// Zero spawns for the file reads themselves; the one spawn is the directory resolution, which
    /// is also what makes the answer correct for worktrees and submodules rather than accidentally
    /// correct for plain checkouts.
    pub fn graph_artefact(&self) -> Result<GraphArtefact, GitError> {
        read_graph_artefact(&self.graph_dir()?)
    }

    /// Write the graph, then decide from the filesystem whether it worked. See
    /// [`GitSync::write_commit_graph`] for the port contract and
    /// [`commit_graph_write_args`] for the argv.
    pub fn write_commit_graph(&self) -> Result<CommitGraphWrite, GitError> {
        let dir = self.graph_dir()?;
        let before = read_graph_artefact(&dir)?;
        // The state gate is enforced here as well as in the policy, because this is the only place
        // that can see the files at the instant of writing. Two reasons, one per usable state:
        // - **[`GraphState::Chain`](crate::domain::commitgraph::GraphState::Chain) is somebody
        //   else's.** A chain belongs to whoever made it — `git gc`, a bare shared repository, a
        //   server-side hook — and the measurement is that this argv *deletes* those layers (probe 11
        //   C: 2 files in `commit-graphs/` before, 0 after). Refusing costs one `stat`; getting it
        //   wrong destroys an artefact this app cannot rebuild.
        // - **[`GraphState::Present`](crate::domain::commitgraph::GraphState::Present) buys nothing.**
        //   A policy that rewrites a graph merely because it is stale would write a
        //   60-byte-per-commit artefact on a hunch: probe 9 measured a bounded walk at 22-37 ms with
        //   152 501 ungraphed commits on top, i.e. a stale graph walks like a fresh one. Rewriting
        //   costs 2 040 ms at 498 806 commits and cannot make the next walk faster.
        if before.classify().is_usable() {
            return Ok(CommitGraphWrite::AlreadyPresent);
        }
        let cancel = self.cancel_flag();
        let args = commit_graph_write_args();
        let output = run_spawn_cancellable(
            &self.git(),
            Some(&self.root),
            &args,
            &[],
            &cancel,
            &self.spawn_sink(),
        )?;
        let after = read_graph_artefact(&dir)?;
        match after.classify() {
            crate::domain::commitgraph::GraphState::Present => {
                // Bytes appeared where there were none — or the file was already there and git
                // rewrote it, which the size law cannot distinguish and does not need to: either way
                // the reader now has a graph. `covered_commits` is the size law's answer, never a
                // spawn (`verify` costs 1 487-2 218 ms and `commit-graph read` does not exist).
                Ok(CommitGraphWrite::Written {
                    covered_commits: after.covered_commits(),
                })
            }
            crate::domain::commitgraph::GraphState::Chain => {
                // Somebody else's chain, resolved between our two `stat`s — a concurrent `gc` or a
                // server-side write. Reported as present rather than as a failure: the readers have a
                // graph, and this app did not touch it.
                Ok(CommitGraphWrite::AlreadyPresent)
            }
            crate::domain::commitgraph::GraphState::Corrupt => {
                // A file exists and is too short to be a graph. That is git having written something
                // we cannot use — a full disk is the realistic cause, and `errorscan` maps ENOSPC
                // separately for the spawns that can see it in stderr. It is *not* reported as
                // success, because the caller's whole purpose is to know whether the readers got
                // their graph.
                Err(
                    GitError::new(E_GIT_FAILED, "error.git_failed").with_context(format!(
                        "commit-graph write left a {}-byte artefact at {}",
                        after.single_bytes.unwrap_or_default(),
                        dir.join("objects")
                            .join("info")
                            .join("commit-graph")
                            .display()
                    )),
                )
            }
            crate::domain::commitgraph::GraphState::Missing => {
                if commit_graph_disabled(&output.stderr) {
                    // rc 0, a warning, nothing written (probe 7). A repository the owner configured
                    // off; retrying cannot change that, so the caller stops trying for this
                    // repository. Silent by design — see [`GitSync::write_commit_graph`].
                    return Ok(CommitGraphWrite::Refused);
                }
                Err(if output.success {
                    // rc 0 and no artefact, with none of the known explanations. Minting a success
                    // here is the exact failure mode this method exists to avoid, so it is an error
                    // carrying git's own words.
                    GitError::new(E_GIT_FAILED, "error.git_failed").with_context(output.context())
                } else {
                    output.failure()
                })
            }
        }
    }

    /// Probe the ssh host the remote `remote` points at and build the payload
    /// of the host-key fingerprint dialog (DESIGN.md 2.10.4 「SSH host key /
    /// 指纹对话框」, 2.11 「复用系统 OpenSSH」).
    ///
    /// Shape of one probe, each step measured in `.tmp/hostkey/probe.log`:
    /// 1. resolve the remote URL through [`Self::resolve_remote_url`] — the
    ///    *exact* endpoint git would contact, `insteadOf` applied;
    /// 2. parse it with [`crate::domain::hostkey::parse_ssh_remote`] (a
    ///    non-ssh remote reaching this command is a caller bug, surfaced as
    ///    `hostkey.not_ssh` rather than a silent empty dialog);
    /// 3. look the known_hosts pattern up with `ssh-keygen -F` against the
    ///    file the user's ssh reads ([`ssh_known_hosts_path`]) — rc 0 with
    ///    lines = recorded, rc 1 = miss, rc 255 "Cannot stat" = no file yet
    ///    (all three exit shapes measured, plus S38 for bracketed patterns);
    /// 4. `ssh-keyscan -T 5 -p <port> -t ed25519,ecdsa,rsa <host>` asks the
    ///    server what it offers today (S1; failure shapes S9a nxdomain with
    ///    stderr, S9b refused port with *empty* stderr);
    /// 5. every offered line is fingerprinted with `ssh-keygen -l` (SHA256)
    ///    and `ssh-keygen -E md5 -l` (S2) so the dialog shows exactly the
    ///    strings ssh itself prints in its refusal banner (S4).
    ///
    /// `state` is `Changed` whenever the pattern already has recorded keys —
    /// the S4 banner case — and the recorded-but-not-offered keys are carried
    /// in `recorded_conflicts` so the dialog can show both halves of the
    /// mismatch instead of making the user diff two dialogs.
    ///
    /// Deliberately NOT done here: accepting `StrictHostKeyChecking=accept-new`
    /// as a shortcut. Measured (S6, well-formed conflicting key): accept-new
    /// refuses a *changed* key and writes nothing, and on first contact it
    /// would record the key BEFORE the user sees the fingerprint — the exact
    /// opposite of the dialog this command exists for.
    pub fn probe_host_key(
        &self,
        remote: &str,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, GitError> {
        let url = self.resolve_remote_url(remote)?;
        probe_host_key_core(
            &self.git(),
            &url,
            Some(remote),
            &self.cancel_flag(),
            &self.spawn_sink(),
        )
    }
}

/// The string an ssh-lane error names itself with.
///
/// Two modes share one probe: the sync lane resolved a *remote name* and the clone
/// lane has only the URL the user typed. A [`GitError::remote`] is rendered verbatim
/// in the detail pane and is what the retry action keys on, so the name mode keeps
/// its name and the URL mode gets [`crate::domain::urlmask::mask_remote_url`] — the
/// form this codebase treats as safe to render or log (4.10: no credential at any
/// layer; measured T8, `git ls-remote --get-url` echoes a credential-bearing URL
/// byte-for-byte, so the *resolved* URL must never reach an error unmasked).
fn host_key_error_label(url: &str, label: Option<&str>) -> String {
    match label {
        Some(name) => name.to_string(),
        None => crate::domain::urlmask::mask_remote_url(url),
    }
}

/// Probe `url` — already resolved, see [`CliSync::probe_host_key`] — for the host-key
/// fingerprint dialog.
///
/// This is the whole probe, shared verbatim by the repository-scoped sync lane and the
/// repository-less clone lane ([`GitHostKey`]); neither lane may keep a private copy,
/// because two implementations of "which key does this host offer" is how a dialog
/// ends up showing a fingerprint that is not the one ssh will check.
///
/// Shape of one probe, each step measured in `.tmp/hostkey/probe.log`:
/// 1. the URL arrives resolved — the sync lane through
///    [`CliSync::resolve_remote_url`], the clone lane through
///    [`resolve_url_for_probe`], both applying `insteadOf`;
/// 2. parse it with [`crate::domain::hostkey::parse_ssh_remote`] (a non-ssh remote
///    reaching this command is a caller bug, surfaced as `hostkey.not_ssh` rather
///    than a silent empty dialog);
/// 3. look the known_hosts pattern up with `ssh-keygen -F` against the
///    file the user's ssh reads ([`ssh_known_hosts_path`]) — rc 0 with
///    lines = recorded, rc 1 = miss, rc 255 "Cannot stat" = no file yet
///    (all three exit shapes measured, plus S38 for bracketed patterns);
/// 4. `ssh-keyscan -T 5 -p <port> -t ed25519,ecdsa,rsa <host>` asks the
///    server what it offers today (S1; failure shapes S9a nxdomain with
///    stderr, S9b refused port with *empty* stderr);
/// 5. every offered line is fingerprinted with `ssh-keygen -l` (SHA256)
///    and `ssh-keygen -E md5 -l` (S2) so the dialog shows exactly the
///    strings ssh itself prints in its refusal banner (S4).
///
/// `state` is `Changed` whenever the pattern already has recorded keys —
/// the S4 banner case — and the recorded-but-not-offered keys are carried
/// in `recorded_conflicts` so the dialog can show both halves of the
/// mismatch instead of making the user diff two dialogs.
///
/// `label` is the remote *name* when the caller has one, and the DTO carries it as
/// `remote`; `None` means URL mode, where there is no name to report and
/// [`crate::domain::hostkey::HostKeyProbeDto::target`] is the only human handle.
///
/// Deliberately NOT done here: accepting `StrictHostKeyChecking=accept-new`
/// as a shortcut. Measured (S6, well-formed conflicting key): accept-new
/// refuses a *changed* key and writes nothing, and on first contact it
/// would record the key BEFORE the user sees the fingerprint — the exact
/// opposite of the dialog this command exists for.
fn probe_host_key_core(
    git_program: &Path,
    url: &str,
    label: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
    sink: &TraceSink,
) -> Result<crate::domain::hostkey::HostKeyProbeDto, GitError> {
    use crate::domain::hostkey as hk;

    let error_label = host_key_error_label(url, label);
    let endpoint = match hk::parse_ssh_remote(url) {
        hk::SshRemoteParse::Endpoint(endpoint) => endpoint,
        hk::SshRemoteParse::NotSsh => {
            // Both lanes only raise ReviewHostKey after an ssh refusal, so reaching
            // this arm means the remote changed between failure and dialog — report,
            // never probe a non-ssh URL.
            //
            // The key depends on the door, because the honest sentence does. The
            // repository door resolved a remote the user has, so 「这个远程已经不是 SSH
            // 地址」 is true and actionable (the remote was changed). The clone door was
            // handed a URL that was never an ssh address at all, and telling the user it
            // "no longer is" one sends them to a config file that does not exist yet.
            return Err(GitError::new(
                crate::ports::E_HOSTKEY_NOT_SSH,
                if label.is_some() {
                    "hostkey.not_ssh"
                } else {
                    "hostkey.not_ssh_url"
                },
            )
            .with_remote(error_label));
        }
    };
    let known_hosts = ssh_known_hosts_path()
        .ok_or_else(|| GitError::new(crate::ports::E_HOSTKEY_NO_HOME, "hostkey.no_home"))?;
    let tools = resolve_ssh_tools(git_program);
    let pattern = endpoint.known_hosts_pattern();

    // Step 3: what is recorded right now. A missing file is not an error:
    // first-ever ssh to any host starts exactly there (measured S5).
    let recorded_lines: Vec<String> = match run_ssh_tool(
        &tools.keygen,
        &["-f", &known_hosts.display().to_string(), "-F", &pattern],
        None,
        None,
        sink,
    ) {
        Ok(output) if output.success => output
            .text()
            .lines()
            .map(str::to_string)
            .filter(|line| !hk::is_keyscan_comment(line) && !line.trim().is_empty())
            .collect(),
        Ok(_) => Vec::new(),
        Err(error) => return Err(error),
    };

    // Step 4: what the server offers right now. The Stop flag applies —
    // this is the only network step of the dialog.
    let port = endpoint.port.to_string();
    let scan = run_ssh_tool(
        &tools.keyscan,
        &[
            "-T",
            hk::KEYSCAN_TIMEOUT_SECS,
            "-p",
            &port,
            "-t",
            hk::PREFERRED_KEY_TYPES,
            &endpoint.keyscan_argument(),
        ],
        None,
        Some(cancel),
        sink,
    )?;
    if cancel.load(std::sync::atomic::Ordering::SeqCst) {
        // Stop pressed during the scan: the canonical cancellation key
        // (`app::jobs::Cancelled::MESSAGE_KEY`), so the dialog's error
        // line says the same sentence as the task center.
        return Err(GitError::new(crate::ports::E_CANCELLED, "job.cancelled"));
    }
    let offered_lines: Vec<String> = scan
        .text()
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty() && !hk::is_keyscan_comment(line))
        .filter(|line| hk::validate_known_hosts_line(line).is_ok())
        .map(str::to_string)
        .collect();
    if offered_lines.is_empty() {
        let context = if scan.stderr.is_empty() {
            // Measured S9b: a refused port exits 1 with EMPTY stderr —
            // "no output at all" is itself the diagnostic, so say so
            // instead of showing a blank detail pane.
            format!("{pattern}: ssh-keyscan returned no key")
        } else {
            scan.context()
        };
        return Err(if endpoint.possibly_alias {
            // The host token looked like a ~/.ssh/config alias (S10/S27:
            // alias semantics are only ever what the user's ssh resolves;
            // we never guess one) and DNS-level probing failed with it.
            GitError::new(crate::ports::E_HOSTKEY_ALIAS, "hostkey.alias_unresolved")
                .with_remote(error_label)
                .with_context(context)
        } else {
            GitError::new(crate::ports::E_HOSTKEY_PROBE, "hostkey.probe_failed")
                .with_remote(error_label)
                .with_context(context)
        });
    }

    // Step 5: fingerprints. A line keygen cannot read is dropped from the
    // offer — keygen rejected malformed material with rc 255 (measured),
    // and a half-parsed key on screen would be worse than no key.
    let mut offered = Vec::new();
    for line in &offered_lines {
        let Some(key_type) = line.split_whitespace().nth(1).map(str::to_string) else {
            continue;
        };
        let Ok((bits, sha256, md5)) = fingerprint_known_hosts_line(&tools.keygen, line, sink)
        else {
            continue;
        };
        offered.push(hk::OfferedKeyDto {
            key_type,
            bits,
            sha256,
            md5: md5.unwrap_or_default(),
            known_hosts_line: line.clone(),
        });
    }
    if offered.is_empty() {
        return Err(
            GitError::new(crate::ports::E_SSH_OUTPUT, "hostkey.tool_output")
                .with_remote(error_label)
                .with_context(scan.context()),
        );
    }
    // Presentation order = ssh's own preference order (S10b), so the UI
    // shows `offered[0]` and `select_primary` agrees by construction.
    offered.sort_by_key(|key| {
        hk::PRIMARY_ALGORITHM_ORDER
            .iter()
            .position(|wanted| *wanted == key.key_type)
            .unwrap_or(hk::PRIMARY_ALGORITHM_ORDER.len())
    });

    let mut recorded_conflicts = Vec::new();
    for line in &recorded_lines {
        let Some(key_type) = line.split_whitespace().nth(1).map(str::to_string) else {
            continue;
        };
        if offered.iter().any(|key| &key.known_hosts_line == line) {
            continue;
        }
        if let Ok((bits, sha256, md5)) = fingerprint_known_hosts_line(&tools.keygen, line, sink) {
            recorded_conflicts.push(hk::OfferedKeyDto {
                key_type,
                bits,
                sha256,
                md5: md5.unwrap_or_default(),
                known_hosts_line: line.clone(),
            });
        }
    }

    Ok(hk::HostKeyProbeDto {
        state: if recorded_lines.is_empty() {
            hk::HostKeyStateDto::FirstContact
        } else {
            hk::HostKeyStateDto::Changed
        },
        pattern,
        target: endpoint.display_target(),
        remote: label.map(str::to_string),
        host: endpoint.host.clone(),
        port: endpoint.port,
        possibly_alias: endpoint.possibly_alias,
        offered,
        recorded_conflicts,
    })
}

/// Ask git, *outside any repository*, which URL it would contact for `url`.
///
/// The clone lane must probe the endpoint the clone will actually connect to, and a
/// configured `insteadOf` can rewrite one into another host entirely. Measured on this
/// machine (`.tmp/r98-hostkey`, git 2.56.0.windows.2): `git ls-remote --get-url`
/// resolves repo-lessly (T1, rc 0 in a plain directory) and applies `insteadOf`
/// exactly like the in-repository form (T2: `git@example.com:foo/bar.git` →
/// `ssh://git@example.com:foo/bar.git`), whereas `git remote get-url` refuses with
/// rc 128 `not a git repository` (T6). Probing the typed URL instead of the resolved
/// one would fingerprint `git://internal.example.com/x` while the clone connects to
/// `ssh://git@github.com/x` — the dialog would then write trust for the wrong host.
///
/// The `--` guard is mandatory here and measured sufficient: the separator is accepted
/// (T5) and a value that *looks* like an option comes back as data rather than being
/// parsed (T7: `--upload-pack=touch /tmp/pwned` echoed verbatim), so a URL from a
/// hostile clone command line cannot become an option.
///
/// An empty input is refused before the spawn: git answers it with rc 128
/// `fatal: bad repository ''` (T9), which is git's words about a repository the caller
/// never claimed to have. The caller's own validation rejects an empty URL first; this
/// keeps the function honest standalone.
///
/// A spawn that *fails* returns the input unchanged rather than an error. A rewrite can
/// only apply to a URL git can parse, and the spawn failing means git could not tell us
/// anything — refusing here would turn "git had an opinion we cannot read" into a dead
/// dialog, while falling back reproduces the pre-feature behaviour (probe what was
/// typed). The clone that follows runs the same rewrite itself, so the worst case is
/// that this probe describes the pre-rewrite host and the user's acceptance is refused
/// by ssh on the next attempt; that is a worse-but-safe outcome, never a wrong-host
/// trust.
fn resolve_url_for_probe(git_program: &Path, url: &str, sink: &TraceSink) -> String {
    if url.trim().is_empty() {
        return url.to_string();
    }
    match run_in(
        git_program,
        None,
        &["ls-remote", "--get-url", "--", url],
        sink,
    ) {
        Ok(output) if output.success => {
            let resolved = output.text().trim().to_string();
            if resolved.is_empty() {
                url.to_string()
            } else {
                resolved
            }
        }
        _ => url.to_string(),
    }
}

/// Write one user-accepted known_hosts line: the shared body of both
/// [`GitHostKey`] implementations and of [`CliSync::record_host_key`].
///
/// Writes exactly the one line the dialog displayed — the write scope OpenSSH
/// itself takes (measured S5: accept-new appends exactly one negotiated key
/// line, bare pattern, trailing `\n`) — and follows its changed-key rule too:
/// accept-new *never overwrites* (measured S6: a well-formed conflicting key
/// makes it refuse and write nothing), so a replacement here is an explicit
/// `ssh-keygen -R` (measured S8b/S8c: removes the bare and bracketed pattern,
/// leaves a `.old` backup) followed by the append.
///
/// The line is validated twice before anything touches the disk: the pure
/// shape check ([`crate::domain::hostkey::validate_known_hosts_line`]) and the
/// authoritative parser the user's own ssh uses (`ssh-keygen -l`, measured to
/// reject malformed key material, rc 255). No shell, no string interpolation:
/// argv arrays and one `write_all`, per 4.10.
///
/// Notably absent: any repository path. Nothing here reads a working copy — the
/// whole write is under the user's `~/.ssh` — which is what makes the
/// repository-less clone lane able to share it rather than grow a second one.
fn record_host_key_core(git_program: &Path, line: &str, sink: &TraceSink) -> Result<(), GitError> {
    use crate::domain::hostkey as hk;
    if let Err(reason) = hk::validate_known_hosts_line(line) {
        // The validator's reason *is* the message key — the same convention the
        // submodule and worktree path validators use — so a user who pastes a
        // truncated line is told which part failed to read rather than being shown one
        // generic "not a valid line" sentence for five different mistakes. Collapsing
        // them onto `hostkey.line_shape` would also leave the four sibling keys
        // unreachable copy.
        return Err(GitError::new(crate::ports::E_HOSTKEY_LINE, reason));
    }
    let pattern = hk::pattern_of_line(line).unwrap_or_default().to_string();
    let known_hosts = ssh_known_hosts_path()
        .ok_or_else(|| GitError::new(crate::ports::E_HOSTKEY_NO_HOME, "hostkey.no_home"))?;
    let tools = resolve_ssh_tools(git_program);

    // Authoritative validation before any write.
    fingerprint_known_hosts_line(&tools.keygen, line, sink)?;

    let kh = known_hosts.display().to_string();
    let existing = run_ssh_tool(
        &tools.keygen,
        &["-f", &kh, "-F", &pattern],
        None,
        None,
        sink,
    )?;
    if existing.success {
        // Changed key: drop the recorded entry first, exactly like the
        // measured `ssh-keygen -R` behaviour (rc 0, `.old` backup kept).
        let removed = run_ssh_tool(
            &tools.keygen,
            &["-f", &kh, "-R", &pattern],
            None,
            None,
            sink,
        )?;
        if !removed.success {
            return Err(
                GitError::new(crate::ports::E_HOSTKEY_WRITE, "hostkey.write_failed")
                    .with_context(removed.context()),
            );
        }
    }

    if let Some(parent) = known_hosts.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| GitError::io(format!("{}: {error}", parent.display())))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&known_hosts)
        .map_err(|error| GitError::io(format!("{kh}: {error}")))?;
    use std::io::Write;
    // Trailing newline is part of the measured append shape (kh fixture
    // files end `…GKJl\n`).
    file.write_all(line.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .map_err(|error| {
            GitError::new(crate::ports::E_HOSTKEY_WRITE, "hostkey.write_failed")
                .with_context(format!("{kh}: {error}"))
        })
}

impl CliSync {
    /// 「接受并写入 known_hosts」 (DESIGN.md 2.10.4 error table, SSH host key row).
    ///
    /// Delegates to [`record_host_key_core`], which states the measured write shape
    /// and the two-stage validation. Shared with the repository-less clone lane
    /// through [`GitHostKey`] so the sync and clone dialogs cannot diverge about what
    /// "accept this fingerprint" does to `~/.ssh/known_hosts`.
    pub fn record_host_key(&self, line: &str) -> Result<(), GitError> {
        record_host_key_core(&self.git(), line, &self.spawn_sink())
    }

    /// The plan for a spawn about to contact `url`, from this repository's handle.
    ///
    /// Resolved per spawn rather than cached, because the answer depends on the
    /// effective URL of *this* spawn's remote and on a store the user may have just
    /// changed through the login dialog.
    fn plan_for_url(&self, url: &str) -> SyncCredentialPlan {
        match &self.credentials {
            Some(handle) => handle.plan_for(url),
            None => SyncCredentialPlan::Keyring,
        }
    }

    /// Resolves a remote name to the URL git will actually contact.
    ///
    /// `git remote get-url` (not `git config --get remote.<n>.url`) because it applies
    /// `insteadOf` — measured on git 2.56, a configured `git://example.com/x/y.git` is
    /// printed as `https://example.com/x/y.git`. A credential keyed on the raw config
    /// value would be looked up for the wrong host and the user would be asked for a
    /// password they already entered.
    ///
    /// The `--` guard is accepted by this git (measured: an unknown name fails with
    /// `error: No such remote 'nope'`, rc 2), so a name from a poisoned config cannot
    /// become an option here either.
    fn resolve_remote_url(&self, remote: &str) -> Result<String, GitError> {
        let output = run(
            &self.git(),
            &self.root,
            &["remote", "get-url", "--", remote],
            &self.spawn_sink(),
        )?;
        if !output.success {
            // The name is in the message, never the URL: an unknown remote has no URL,
            // and a known one might.
            return Err(GitError::new(crate::ports::E_NOT_FOUND, "remote.not_found")
                .with_remote(remote)
                .with_context(crate::domain::urlmask::scrub_credentials(&output.stderr)));
        }
        Ok(output.text().trim().to_string())
    }

    /// The plan for a spawn aimed at `remote`, or the policy's default when the name
    /// cannot be resolved.
    ///
    /// A failure to resolve deliberately does *not* abort the spawn: git is about to
    /// report the same unknown remote in its own words, and turning that into a
    /// credential-layer error would hide the real cause. Falling back to keyring is
    /// also the conservative choice — no credential is offered anywhere the target
    /// host is unknown.
    fn plan_for_remote(&self, remote: &str) -> SyncCredentialPlan {
        match self.resolve_remote_url(remote) {
            Ok(url) => self.plan_for_url(&url),
            Err(_) => SyncCredentialPlan::Keyring,
        }
    }

    /// Plan for `git pull`, whose target is only implicit when the caller named no
    /// remote.
    ///
    /// `named` is the remote that will end up on the command line, if any. When it is
    /// `None`, git resolves the remote from the current branch's upstream — so that is
    /// what is resolved here too. An unresolvable upstream (detached HEAD, branch with
    /// no tracking ref) leaves git to report the problem, and the keyring default keeps
    /// a credential from being offered to a host nobody has identified.
    fn plan_for_pull_target(&self, named: Option<&str>) -> Result<SyncCredentialPlan, GitError> {
        if let Some(remote) = named {
            return Ok(self.plan_for_remote(remote));
        }
        match self.upstream_pair()? {
            Some((remote, _)) => Ok(self.plan_for_remote(&remote)),
            None => Ok(SyncCredentialPlan::Keyring),
        }
    }

    /// The argv for one `git credential` spawn: the reset plus the user's own helpers,
    /// read back through git's config reader.
    ///
    /// Why a reset at all, when it also silences the user's helpers: it is the only
    /// measured way to keep a repository-supplied helper out of a spawn that handles a
    /// user secret. Running the protocol with the repository as cwd executed that
    /// repository's `!`-helper, and `GIT_CEILING_DIRECTORIES` did not stop it (the
    /// ceiling does not apply to the repository the cwd is already inside), so there is
    /// no cwd trick that makes the local config safe. The reset also silences the
    /// host-scoped form (`credential.<url>.helper`) — measured.
    ///
    /// Why the replay: with an empty helper list `credential approve` exits 0 while
    /// storing nothing, so a reset-only spawn cannot save anything. Re-adding the
    /// values from the user's own files restores exactly the chain their terminal git
    /// would use. The values come from `git config` rather than from parsing config
    /// files by hand, so quoting, `include.path`, and the system/user precedence stay
    /// git's job, not ours.
    fn credential_protocol_args(
        &self,
        verb: &str,
        scope: CredentialHelperScope,
    ) -> Result<Vec<String>, GitError> {
        let mut args = scope.helper_args(&self.user_helpers(scope)?);
        args.push("credential".to_string());
        // Verb comes last and is one of the three fixed literals this crate produces;
        // `credential` takes no options before it, so no `--` guard is needed.
        args.push(verb.to_string());
        Ok(args)
    }

    /// One config scope's `credential.helper` values, read on its own.
    ///
    /// The include flag matters: a helper declared only in a file pulled in through
    /// `include.path` is one git would honour, and missing it would aim a save at an empty
    /// chain and report a working helper as broken.
    fn scope_helpers(&self, scope_flag: &str) -> Result<Vec<String>, GitError> {
        let output = run(
            &self.git(),
            &self.root,
            &[
                "config",
                scope_flag,
                CONFIG_INCLUDES_ARG,
                "--get-all",
                CRED_HELPER_KEY,
            ],
            &self.spawn_sink(),
        )?;
        match output.code {
            // 0 = at least one value; 1 = no value in this scope, which is the
            // ordinary state on a machine whose user file does not exist at all
            // (measured: rc 1, empty stdout). Not an error: a user with no helper
            // gets the reset alone, and the session layer then reports honestly that
            // nothing could be stored.
            Some(0) | Some(1) => Ok(credential_helper_values(&output.stdout)),
            // Anything else (unreadable config file, broken include) is deliberately
            // not swallowed: continuing with a half-built chain would store the
            // credential in a helper the user did not choose.
            _ => Err(GitError::new(
                crate::ports::E_CREDENTIAL_FAILED,
                "credential.config_unreadable",
            )
            .with_context(crate::domain::urlmask::scrub_credentials(&output.stderr))),
        }
    }

    /// Every `credential.helper` value in the scopes `scope` allows, in git's own
    /// precedence order.
    fn user_helpers(&self, scope: CredentialHelperScope) -> Result<Vec<String>, GitError> {
        let mut helpers = Vec::new();
        for scope_flag in scope.config_flags() {
            helpers.extend(self.scope_helpers(scope_flag)?);
        }
        Ok(helpers)
    }

    fn upstream_of(&self, branch: &str) -> Result<Option<Upstream>, GitError> {
        read_upstream(&self.git(), &self.root, branch, &self.spawn_sink())
    }

    /// Every configured remote, git lists them alphabetically (2.11.1).
    fn remote_names(&self) -> Result<Vec<String>, GitError> {
        let text = run_checked(&self.git(), &self.root, &["remote"], &self.spawn_sink())?.text();
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// First configured remote, used for the "Push -u" hint and as the push
    /// destination fallback.
    fn configured_remote(&self) -> Result<Option<String>, GitError> {
        Ok(self.remote_names()?.into_iter().next())
    }

    /// Upstream remote, else the first configured remote, else origin. Used
    /// when only a branch is named: `git pull <branch>` would read the branch
    /// as a remote name.
    fn default_remote(&self) -> Result<String, GitError> {
        if let Some((remote, _)) = self.upstream_pair()? {
            return Ok(remote);
        }
        Ok(self
            .configured_remote()?
            .unwrap_or_else(|| DEFAULT_REMOTE.to_string()))
    }

    fn current_branch(&self) -> Result<Option<String>, GitError> {
        symbolic_branch_at(&self.git(), &self.root, &self.spawn_sink())
    }

    /// `origin/main` for the current branch. `@{u}` is the same shorthand git
    /// itself resolves, so worktrees and non-origin remotes just work.
    fn upstream_pair(&self) -> Result<Option<(String, String)>, GitError> {
        let output = run(
            &self.git(),
            &self.root,
            &["rev-parse", "--abbrev-ref", "@{u}"],
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Ok(None);
        }
        let text = output.text();
        let value = text.trim();
        Ok(parse_remote_branch(value))
    }

    /// Reads the target's live tip from the remote and builds the
    /// `--force-with-lease=<refname>:<oid>` argument for an explicit target.
    ///
    /// The expectation is the OID `git ls-remote` reports right now, never the
    /// local tracking ref or a cached preview OID: a push may target a branch we
    /// have no tracking ref for at all, and a stale view would turn a lease into
    /// a silent overwrite. An absent target becomes the empty-expectation form
    /// (`<refname>:`), which lets git create the ref only while it still does not
    /// exist. Failure to read the tip is an ordinary push failure — there is no
    /// fallback to an unleased `--force`.
    fn explicit_target_lease_arg(&self, remote: &str, target: &str) -> Result<String, GitError> {
        let refname = format!("refs/heads/{target}");
        let plan = self.plan_for_remote(remote);
        let output = self.spawn_plan(&plan, &["ls-remote", POSITIONAL_GUARD, remote, &refname])?;
        if !output.success {
            return Err(classify_push_error(&output.stderr).with_remote(remote.to_string()));
        }
        match expected_lease_oid(&output.text(), &refname) {
            Ok(Some(oid)) => Ok(format!("--force-with-lease={refname}:{oid}")),
            Ok(None) => Ok(format!("--force-with-lease={refname}:")),
            Err(()) => Err(GitError::new(crate::ports::E_PUSH_FAILED, "push.failed")
                .with_context(format!("unexpected git ls-remote output for {refname}"))
                .with_remote(remote.to_string())),
        }
    }

    /// One `git push`, with the deliberate absence of a hooks answer documented on the argv.
    ///
    /// No other spawn-shaped write in this adapter ignores [`Self::hooks`], so the absence
    /// needs a reason rather than a silence — and the reason is a measurement, not an
    /// incompatibility. `-c core.hooksPath=` does silence `pre-push`
    /// (`.tmp/clonepush-1212/out5.log` P1 against P2), so the app *could* honour the switch
    /// here. It declines because `pre-push` is the one hook whose failure is the operation's
    /// result rather than a check along the way: with the hook exiting 1 the push is refused
    /// (P3, rc 1, remote unmoved) and with the option the same hook is skipped and the same
    /// push lands (P4, rc 0). D88 ⑤(e) leaves the "are the LFS objects this push needs all
    /// present" decision to git's own `pre-push` rather than reimplementing it, and a global
    /// 「运行 Git hooks」 tick is not a statement that the user wants that guard gone — the
    /// settings copy says the switch covers the operations this app *runs*, and the push
    /// guard protects the remote, not the run.
    fn push_internal(
        &mut self,
        branch: &str,
        remote: Option<&str>,
        set_upstream: bool,
        force_with_lease: bool,
        tags: TagPushMode,
        remote_branch: Option<&str>,
    ) -> Result<PushReport, GitError> {
        let upstream = self.upstream_of(branch)?;
        let configured = match remote {
            Some(remote) => Some(remote.to_string()),
            None => match upstream.as_ref() {
                Some(upstream) => Some(upstream.remote.clone()),
                None => self.configured_remote()?,
            },
        };

        if upstream.is_none() && !set_upstream && remote_branch.is_none() {
            // Caller shows "Push -u" (2.10.3); nothing is pushed here. An
            // explicit target branch is allowed without an upstream: the push
            // destination is fully spelled out, and `set_upstream` alone decides
            // whether tracking is recorded afterwards.
            return Ok(PushReport {
                outcome: PushOutcome::NoUpstream {
                    remote: configured,
                    branch: branch.to_string(),
                },
                upstream: None,
            });
        }

        let destination = match remote {
            Some(remote) => remote.to_string(),
            None => configured.unwrap_or_else(|| DEFAULT_REMOTE.to_string()),
        };
        // Checked after resolution so the name read out of `.git/config`
        // (upstream / first remote) passes the same gate as a name from the UI.
        reject_bad_remote_name(&destination)?;
        // The target is a remote branch name typed into the dialog. The session
        // already trims and validates the public path; repeat the gate here so a
        // direct port caller cannot put an unvalidated name into a refspec or a
        // `--force-with-lease=<refname>` option.
        if let Some(target) = remote_branch {
            crate::domain::refname::validate_ref_name(target).map_err(|error| {
                GitError::new(crate::ports::E_INVALID_REF, error.message_key()).with_context(target)
            })?;
        }
        let mut args: Vec<String> = vec!["push".to_string()];
        // Only --force-with-lease is offered (2.11.3); a plain --force is never
        // constructed by the adapter. For an explicit target the lease has to
        // name that ref and the OID we just read from the remote: bare
        // `--force-with-lease` checks the upstream's tracking ref, which may not
        // be the branch this push writes.
        if force_with_lease {
            match remote_branch {
                Some(target) => args.push(self.explicit_target_lease_arg(&destination, target)?),
                None => args.push("--force-with-lease".to_string()),
            }
        }
        if set_upstream {
            args.push("-u".to_string());
        }
        match tags {
            TagPushMode::All => args.push("--tags".to_string()),
            TagPushMode::CurrentBranch => args.push("--follow-tags".to_string()),
            TagPushMode::None => {}
        }
        // Our flags come first, then the guard, so git cannot read the remote as
        // an option (see [`POSITIONAL_GUARD`]).
        args.push(POSITIONAL_GUARD.to_string());
        args.push(destination.clone());
        args.push(match remote_branch {
            Some(target) => format!("refs/heads/{branch}:refs/heads/{target}"),
            None => branch.to_string(),
        });
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let plan = self.plan_for_remote(&destination);
        let output = self.spawn_plan(&plan, &borrowed)?;
        if !output.success {
            return Err(classify_push_error(&output.stderr).with_remote(destination));
        }

        // `-u` may have just created the upstream; read it back.
        let upstream = self.upstream_of(branch)?;
        Ok(PushReport {
            outcome: PushOutcome::Pushed,
            upstream,
        })
    }

    /// The flag prefix every fetch-shaped spawn emits: `fetch --prune`, plus
    /// `--unshallow` when the caller is completing a shallow clone.
    fn fetch_argv(unshallow: bool) -> Vec<String> {
        // `--prune` drops remote-tracking refs deleted on the remote; without it
        // a merged-and-deleted branch lingers in the tree (2.11.3). It is kept on
        // the unshallow path too: the operation is still a fetch, and a user who
        // completes their history has no reason to inherit stale tracking refs.
        let mut args: Vec<String> = vec!["fetch".to_string(), "--prune".to_string()];
        if unshallow {
            // Measured in `.tmp/shallowprobe4.sh`: `fetch --prune --unshallow --
            // origin` exits 0 on a shallow clone and flips
            // `rev-parse --is-shallow-repository` to `false`; on a complete
            // repository the same argv exits 128 with `--unshallow on a complete
            // repository`, which `errorscan` rule 25 already names.
            args.push("--unshallow".to_string());
        }
        args
    }

    /// Runs one already-built fetch argv and turns its result into a
    /// [`FetchOutcome`].
    ///
    /// Shared by the two fetch commands on purpose: the interesting part of this
    /// function is not the spawn, it is the three-way read of a non-zero exit
    /// (cancelled / refused / unknown), and the wording of that read is the
    /// project's cancellation contract. Two copies would let the unshallow lane
    /// drift into reporting a Stop press as a remote failure — the exact mistake
    /// the comments below record as already having been made once.
    fn spawn_fetch(
        &self,
        args: &[String],
        plan: &SyncCredentialPlan,
        remote: Option<&str>,
    ) -> Result<FetchOutcome, GitError> {
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = self.spawn_plan(plan, &borrowed)?;
        if output.success {
            return Ok(FetchOutcome::Fetched);
        }
        if self.is_cancelled() {
            // Stop pressed during this spawn: git exited non-zero because this adapter
            // killed it, not because the remote refused anything. Reporting a failure
            // would tell the user to fix an account that answered perfectly well, and
            // reporting success would claim refs that were never written — so the
            // remote is listed as *not fetched*, the one statement that is true.
            return Ok(FetchOutcome::Cancelled {
                fetched: 0,
                failed: Vec::new(),
                remaining: remote
                    .map(|name| vec![name.to_string()])
                    .unwrap_or_default(),
            });
        }
        Err(match remote {
            // A named remote carries its identity to the login dialog (4.10).
            Some(name) => {
                classify_fetch_error(&output.stderr, output.code).with_remote(name.to_string())
            }
            None => classify_fetch_error(&output.stderr, output.code),
        })
    }

    /// `git fetch --prune -- <remote>`, or the per-remote loop for "every remote".
    fn fetch_remote(
        &self,
        remote: Option<&str>,
        progress: RemoteProgress<'_>,
    ) -> Result<FetchOutcome, GitError> {
        let mut args = Self::fetch_argv(false);
        let Some(remote) = remote else {
            return self.fetch_all_remotes(progress);
        };
        reject_bad_remote_name(remote)?;
        // A name that reaches here is always a positional and always guarded.
        args.push(POSITIONAL_GUARD.to_string());
        args.push(remote.to_string());
        let plan = self.plan_for_remote(remote);
        self.spawn_fetch(&args, &plan, Some(remote))
    }

    /// `git fetch --prune --unshallow [-- <remote>]` — DESIGN.md 2.10.4
    /// 「浅克隆缺对象 → Fetch --unshallow」.
    ///
    /// `None` leaves git to resolve the remote from the current branch's
    /// upstream, which is the shape measured to work (`.tmp/shallowprobe4.sh`,
    /// rc 0). Unlike [`Self::fetch_remote`] it never loops over every remote: an
    /// unshallow downloads a bounded-but-large history from *one* server, and the
    /// history the failed push needed is by definition the one reachable from
    /// that branch.
    fn unshallow_remote(&self, remote: Option<&str>) -> Result<FetchOutcome, GitError> {
        let mut args = Self::fetch_argv(true);
        let plan = match remote {
            Some(remote) => {
                reject_bad_remote_name(remote)?;
                args.push(POSITIONAL_GUARD.to_string());
                args.push(remote.to_string());
                self.plan_for_remote(remote)
            }
            None => self.plan_for_pull_target(None)?,
        };
        self.spawn_fetch(&args, &plan, remote)
    }

    /// "Fetch every remote": one spawn per configured remote.
    ///
    /// `git fetch --all` is *not* used, even though it is the shorter command, for the
    /// reason already documented on the `--multiple` path this replaced: git resolves
    /// the remote list itself and re-parses each name as its own option list when it
    /// spawns the per-remote fetch. Measured against git 2.56 in this workspace:
    /// `git fetch --prune --multiple -- ok '--dry-run'` spawns `git fetch … --prune
    /// '--dry-run'` per remote and the tracking ref is *not* updated — so a repo-local
    /// `[remote "--dry-run"]` silently disables that remote's fetch, and
    /// `[remote "--upload-pack=<prog>"]` redirects the transport to a program of the
    /// repository's choosing (the payload did not execute for a local-path URL, so the
    /// reachable damage there is option injection rather than code execution; that is
    /// still "fetch did not do what the user clicked"). `--` cannot help because the
    /// re-parse happens inside git, after our argv is fixed, and
    /// `remote.<name>.skipFetchAll` is not honoured by `--all` on this git version
    /// either. Enumerating the names ourselves puts every one of them through
    /// [`reject_bad_remote_name`] before git ever sees it.
    ///
    /// Per-remote spawns rather than one `--multiple` spawn, for two more reasons:
    ///
    /// * **Credentials.** The session credential helper answers for exactly one host
    ///   ([`crate::domain::credentials`]) and must never be offered to a host the user
    ///   did not enter it for. One spawn per remote is the only shape that keeps that
    ///   promise while still contacting every remote.
    /// * **Honest results.** `git fetch --multiple` continues after a failing remote
    ///   and exits 1 while the *healthy* remotes are still updated (measured: with
    ///   `good`, `dead`, `dead2` configured, rc 1 came back and `refs/remotes/good/main`
    ///   was still created). Reporting that as a flat failure tells the user nothing
    ///   fetched when most of it did, and naming the culprit would then mean parsing
    ///   localized git output.
    fn fetch_all_remotes(&self, progress: RemoteProgress<'_>) -> Result<FetchOutcome, GitError> {
        let names = self.remote_names()?;
        if names.is_empty() {
            // Measured on git 2.56: `git fetch --prune` with no positionals exits 0
            // without doing anything — the honest answer for a repo with no remotes.
            let output = run(
                &self.git(),
                &self.root,
                &["fetch", "--prune"],
                &self.spawn_sink(),
            )?;
            if !output.success {
                return Err(classify_fetch_error(&output.stderr, output.code));
            }
            return Ok(FetchOutcome::Fetched);
        }
        for name in &names {
            reject_bad_remote_name(name)?;
        }
        let total = names.len();
        let mut failed: Vec<FailedRemote> = Vec::new();
        let mut fetched = 0usize;
        let mut remaining: Vec<String> = Vec::new();
        for (index, name) in names.iter().enumerate() {
            if self.is_cancelled() {
                // Stopped between remotes: what already succeeded stays succeeded, and
                // the remotes never reached are reported as *not attempted* rather than
                // as failures — the user must not be told to fix an account that was
                // never contacted, and `total - failed.len()` would credit them as
                // fetched.
                remaining = names[index..].to_vec();
                break;
            }
            if let Some(progress) = progress {
                progress(index, total, name);
            }
            if let Err(error) = self.fetch_remote(Some(name), None) {
                if self.is_cancelled() {
                    // Stop pressed *during* this spawn: git exited non-zero because we
                    // killed it, not because the remote rejected anything. Crediting it
                    // to `failed` would tell the user to fix an account that answered
                    // fine, so the interrupted remote joins `remaining` — "not fetched",
                    // which is the only honest statement about it.
                    remaining = names[index..].to_vec();
                    break;
                }
                failed.push(FailedRemote {
                    remote: name.clone(),
                    message_key: error.message_key.to_string(),
                });
            } else {
                fetched += 1;
            }
        }
        if !remaining.is_empty() {
            return Ok(FetchOutcome::Cancelled {
                fetched,
                failed,
                remaining,
            });
        }
        if failed.is_empty() {
            return Ok(FetchOutcome::Fetched);
        }
        Ok(FetchOutcome::Partial { fetched, failed })
    }

    /// `git remote prune [--dry-run] -- <remote>`, or the per-remote loop when
    /// `remote` is `None` — DESIGN.md 2.9.7 「是否清理已删除分支」.
    ///
    /// The all-remotes form enumerates through [`Self::remote_names`] for the two
    /// reasons already proven on [`Self::fetch_all_remotes`] (per-remote credential
    /// isolation, and refusing to let git re-parse a repo-controlled name as options)
    /// and adds a third of its own: `git remote prune` has no batch mode at all — its
    /// usage banner lists `-n, --[no-]dry-run` as the command's only option (git 2.56,
    /// `.tmp/updateprobe-1210b/logs/q2a.log`) — so there is no batch shape even to be
    /// tempted by. A repository with no configured
    /// remotes returns empty without spawning — prune demands a name, which its own
    /// usage banner records as `[<options>] <name>` (git 2.56,
    /// `.tmp/updateprobe-1210b/logs/q2a.log`; measured: the nameless call exits 129),
    /// so "nothing configured" is answered here rather than by forwarding a guaranteed
    /// misuse to git.
    ///
    /// The first failing remote aborts the whole call with that remote's error rather
    /// than returning the refs already reported: a `Vec<String>` cannot distinguish
    /// "pruned everything, nothing else was stale" from "half the remotes were never
    /// asked", and the second meaning must never be delivered under the first
    /// appearance.
    fn prune_remotes(&self, remote: Option<&str>, dry_run: bool) -> Result<Vec<String>, GitError> {
        let mode = if dry_run {
            PruneMode::DryRun
        } else {
            PruneMode::Execute
        };
        if let Some(remote) = remote {
            return self.prune_one(remote, mode);
        }
        let names = self.remote_names()?;
        for name in &names {
            reject_bad_remote_name(name)?;
        }
        let mut pruned = Vec::new();
        for name in &names {
            if self.is_cancelled() {
                // Stopped between remotes — report it instead of quietly pruning the
                // rest: the caller's only other reading of a short list is "nothing
                // else was stale", which would be false.
                return Err(GitError::new(crate::ports::E_CANCELLED, "job.cancelled"));
            }
            pruned.extend(self.prune_one(name, mode)?);
        }
        Ok(pruned)
    }

    /// One remote's prune spawn. Network-capable like the fetch it mirrors: prune
    /// asks the remote which refs still exist before deciding which tracking refs
    /// are stale, so it goes through [`Self::spawn_plan`] (credential plan + the
    /// armed Stop flag), never the plain `run`.
    ///
    /// The `--` guard follows the same placement rule measured for push/fetch (see
    /// [`POSITIONAL_GUARD`]): measured against git 2.56 in this workspace,
    /// `remote prune -- --dry-run origin` dies with `strange pathname '--dry-run'
    /// blocked` (rc 128) while `remote prune --dry-run -- origin` prints its report
    /// and prunes (rc 0), so the guard goes after our own flags and
    /// only when a positional follows.
    fn prune_one(&self, remote: &str, mode: PruneMode) -> Result<Vec<String>, GitError> {
        reject_bad_remote_name(remote)?;
        let args = Self::prune_argv(remote, mode == PruneMode::DryRun);
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let plan = self.plan_for_remote(remote);
        let output = self.spawn_plan(&plan, &borrowed)?;
        if !output.success {
            if self.is_cancelled() {
                // Killed by Stop, not refused by the remote — the canonical
                // cancellation key (`app::jobs::Cancelled::MESSAGE_KEY`), matching
                // [`Self::probe_host_key`]. `Vec<String>` has no Cancelled arm, so
                // the error carries it; the fetch lane's `FetchOutcome::Cancelled`
                // is not this lane's to borrow.
                return Err(
                    GitError::new(crate::ports::E_CANCELLED, "job.cancelled").with_remote(remote)
                );
            }
            // Classified like a fetch because it fails like one: the same credential
            // plan contacted the same host, so an auth refusal here needs the same
            // login-dialog code (`fetch.auth_failed`) rather than the generic
            // `error.git_failed`, which cannot offer the credential recovery.
            return Err(classify_fetch_error(&output.stderr, output.code).with_remote(remote));
        }
        // An empty report is the documented "nothing was stale", not a parse
        // failure: measured, both streams are 0 bytes with rc 0 in that case
        // (`.tmp/updateprobe-1210b/logs/q2c.log`), and `parse_prune_report` anchors
        // on the bracketed tag — a URL or ref echoing the tag inside a line cannot
        // join the list (D42/D43).
        Ok(parse_prune_report(&output.text(), mode))
    }

    /// The measured argv for one prune: flags first, [`POSITIONAL_GUARD`], then the
    /// name. `--dry-run` is the long form of the only reporting mode the command
    /// has: `--verbose` is not an option of `remote prune` (rc 129,
    /// `.tmp/updateprobe-1210b/logs/q2a.log`), so the `[would prune]`/`[pruned]` tags
    /// are the only machine-readable output this spawn can produce.
    fn prune_argv(remote: &str, dry_run: bool) -> Vec<String> {
        let mut args: Vec<String> = vec!["remote".to_string(), "prune".to_string()];
        if dry_run {
            args.push("--dry-run".to_string());
        }
        args.push(POSITIONAL_GUARD.to_string());
        args.push(remote.to_string());
        args
    }

    /// Exit 1 from pull/merge means "stopped on conflicts" only when the index
    /// actually holds unmerged entries; the UI then reads `operation_flags`.
    fn is_conflict_stop(&self, output: &GitOutput) -> Result<bool, GitError> {
        if output.code != Some(EXIT_CONFLICT) {
            return Ok(false);
        }
        let unmerged = run_checked(
            &self.git(),
            &self.root,
            &["ls-files", "-u", "-z"],
            &self.spawn_sink(),
        )?;
        Ok(!unmerged.text().is_empty())
    }
}

/// Folds one `config --get-all <key>` result onto the list of values git reports.
///
/// `Some(vec![])` means "the key is unset", which is the answer the repair lane
/// needs (an unset key is exactly the case where a write is required), so unset is
/// *not* an error here — unlike [`config_get_answer`], whose single-value shape
/// cannot express "unset" without an `Option` the EOL panel already has to unwrap.
/// The rc table is measured on this machine (git 2.56.0.windows.2): unset key → rc 1
/// with both streams empty; set key → rc 0 with one line per entry; a broken
/// repository or an unusable config file → a non-zero rc *with* stderr, which is the
/// same "empty means absent, noise means failure" rule `config_get_answer` uses and
/// for the same reason — git exits 1 for both "absent" and "failed", and only the
/// text tells them apart.
fn config_get_all_answer(output: &GitOutput) -> Option<Vec<String>> {
    if output.code == Some(1) && output.stdout.is_empty() && output.stderr.is_empty() {
        return Some(Vec::new());
    }
    if output.code == Some(0) {
        // `-z` is not used: `--get-all` already puts each value on its own line, and
        // a config *value* may legitimately contain a newline (git quotes it as `\n`
        // in this output, unquoted in `-z`), so line mode is the form that survives
        // a round-trip. The settings written here (`true`, a path) contain neither,
        // but the reader should not depend on that.
        return Some(
            output
                .text()
                .lines()
                .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
                .collect(),
        );
    }
    None
}

/// Whether this repository has a promisor remote, i.e. whether objects that are not
/// local are *expected*.
///
/// `extensions.partialClone` is the key git itself sets on a `--filter` clone, and
/// the presence of a value is the question — its content (a remote name) is not used,
/// because the scan does not care which remote lazily fills the gaps. Read through
/// the same rc table as every other config read, so a repository whose config is
/// unreadable yields an error rather than a confident `false`: the caller then
/// refuses to certify the repository healthy, which is the right way to fail.
fn partial_clone_flag(output: &GitOutput) -> Option<bool> {
    config_get_all_answer(output).map(|values| values.iter().any(|value| !value.is_empty()))
}

/// Environment for a spawn that must touch *only* the global config file.
///
/// The reason this exists is a measurement, not a theory: `git config --global`
/// still performs repository discovery in its cwd, and in a directory holding a
/// broken gitfile it dies before writing anything —
/// `fatal: gitfile does not point to a valid repository`, rc 128 (probe
/// `.tmp/recprobe3/n2`, cwd = the broken repository vs its parent with
/// `GIT_CEILING_DIRECTORIES` set: 128 vs 0, same command and args). That is the
/// worst possible interaction, because "I cannot open this repository" is precisely
/// the failure the `safe.directory` repair exists to fix: without this guard the
/// repair would be refused by the very damage it repairs.
///
/// `GIT_CEILING_DIRECTORIES` stops the upward search at the directory we choose, so
/// combined with [`global_config_cwd`] the child sees no repository at all — which
/// `--global` does not need. The variable is set rather than the repository being
/// moved or bypassed with `GIT_DIR=/dev/null`: it is git's documented mechanism for
/// "do not look above here", it affects only this child, and it leaves the user's
/// own environment untouched.
fn global_only_env(cwd: &Path) -> Vec<(String, String)> {
    vec![(
        "GIT_CEILING_DIRECTORIES".to_string(),
        cwd.to_string_lossy().into_owned(),
    )]
}

/// The working directory for a global-only config spawn: the repository's parent, so
/// the upward discovery walk starts outside the repository it is escaping.
///
/// Falls back to the repository root when there is no parent (a repository mounted at
/// a filesystem root). The fallback can fail for the broken-gitfile case measured
/// above, and that is acceptable: the failure surfaces as the git error itself, and a
/// repository with no parent has no safer directory to borrow.
fn global_config_cwd(root: &Path) -> &Path {
    root.parent().unwrap_or(root)
}

/// One repair spawn, fully decided: argv, working directory, environment.
///
/// Shaped as a value rather than built inline at the two call sites because the
/// cwd/env pair is the part that is easy to get wrong and easy to "simplify" later:
/// both the read and the write of a global-scope repair need the discovery guard from
/// [`global_only_env`], and a helper that returns all three makes a call site that
/// spawns in the repository impossible to write by accident.
struct RepairSpawn {
    args: Vec<String>,
    cwd: PathBuf,
    env: Vec<(String, String)>,
}

impl RepairSpawn {
    fn argv(&self) -> Vec<&str> {
        self.args.iter().map(String::as_str).collect()
    }
}

/// Where and how a repair spawn of this scope must run, independent of whether it is
/// the read or the write.
///
/// Both halves matter and neither is optional: the repository scope *must* spawn
/// inside the repository (that is how git picks `.git/config`), and the global scope
/// *must* spawn outside it (see [`global_only_env`]). Returning them as a pair is what
/// makes a call site that spawns a global write inside a broken repository impossible
/// to write by accident.
fn repair_location(scope: ConfigScope, root: &Path) -> (PathBuf, Vec<(String, String)>) {
    match scope {
        ConfigScope::Repository => (root.to_path_buf(), Vec::new()),
        ConfigScope::GlobalAppend => {
            let cwd = global_config_cwd(root).to_path_buf();
            (cwd.clone(), global_only_env(&cwd))
        }
    }
}

/// Reads every value of the key one repair writes: `git config [--global] --get-all
/// -- <key>`.
///
/// `--get-all` for both scopes rather than `--get` for one: the shape has to be
/// uniform for [`CliSync::repair_values`] to return one type, and `--get-all` on a
/// single-valued key returns exactly the one line (measured). `--` is git's separator,
/// measured to be accepted on both the read and the write; the key comes from the
/// allowlist and never from user text, so the separator is defence in depth against a
/// future allowlist entry that begins with `-`, not a fix for a present bug.
fn repair_read_shape(repair: ConfigRepair, root: &Path) -> RepairSpawn {
    let (cwd, env) = repair_location(repair.scope, root);
    let mut args = vec!["config".to_string()];
    if matches!(repair.scope, ConfigScope::GlobalAppend) {
        args.push("--global".to_string());
    }
    args.push("--get-all".to_string());
    args.extend(separator_value(repair.setting));
    RepairSpawn { args, cwd, env }
}

/// The write form of one repair: `git config -- <key> <value>` for a repository
/// scope, `git config --global --add -- <key> <value>` for the multi-valued global
/// list. `--add` (rather than `=`) is what git's own refusal instructs, and the
/// read-before-write gate in [`CliSync::apply_config_repair`] is what keeps `--add`
/// from ever storing a duplicate.
fn repair_write_shape(repair: ConfigRepair, root: &Path, value: &str) -> RepairSpawn {
    let (cwd, env) = repair_location(repair.scope, root);
    let mut args = vec!["config".to_string()];
    match repair.scope {
        ConfigScope::Repository => {}
        ConfigScope::GlobalAppend => {
            args.push("--global".to_string());
            args.push("--add".to_string());
        }
    }
    args.extend(separator_value(repair.setting));
    args.push(value.to_string());
    RepairSpawn { args, cwd, env }
}

/// `-- <value>`, the separator form used by every repair spawn so no argument is ever
/// positionally ambiguous with an option.
fn separator_value(value: &str) -> [String; 2] {
    ["--".to_string(), value.to_string()]
}

/// `extensions.partialClone`, the key git sets on a `--filter` clone. Named because
/// the fsck lane reads it and a typo here silently turns every partial clone's
/// expected absences into reported damage.
const KEY_PARTIAL_CLONE: &str = "extensions.partialClone";

/// The integrity scan argv: `git fsck --connectivity-only --no-progress`.
///
/// Both flags are measured, not decorative:
/// - `--connectivity-only` prints the same findings at the same exit codes as the
///   full scan (probes `.tmp/recprobe3`: rc 2 deleted blob, rc 10 deleted reachable
///   tree, rc 128 overwritten object) while skipping the tree/blob content walk,
///   which is minutes on a real repository. `--connect-only` is not a flag at all
///   (measured: rc 129 plus a usage dump).
/// - `--no-progress` keeps the progress meter out of the captured text; the meter
///   writes to stderr when it is a terminal, and this report is shown verbatim.
///
/// Deliberately absent, with the reason: `--dangling` (dangling objects are normal
/// and would add noise to a dialog whose only question is "is this repository
/// damaged"), `--no-dangling`/`--strict` (not needed once the default is no report),
/// and `--full` (contradicts the flag above).
fn fsck_args() -> [&'static str; 3] {
    ["fsck", "--connectivity-only", "--no-progress"]
}

/// The commit-graph write argv: `git commit-graph write --reachable`.
///
/// Three measured decisions in four words:
/// - **no `--split`.** Split mode is the one shape this feature can damage: measured on 498 806
///   commits, a plain `write --reachable` over a repository that has a split chain **deletes those
///   layers** (`commit-graphs/` goes from 2 files to 0) and writes into the single-file slot instead
///   (`.tmp/cg-probe11.log` C). The inverse trap is equally real — `--split` over an existing single
///   file is a 17-32 ms no-op that exits 0 (probe 7). Fixing the mode here, rather than adopting
///   whatever the repository already has, is what keeps either trap from firing at runtime.
/// - **`--reachable`, no `--stdin`.** `--reachable` covers every ref, which is what the log pane
///   walks; `--stdin` would make the write only as good as the caller's id list, and the ids worth
///   graphing are exactly the ones the caller is not holding.
/// - **no `--max-commits`.** A ceiling would silently produce a partial graph, and a partial graph is
///   indistinguishable from a complete one to a reader (probe 7: truncated and garbage artefacts are
///   both read silently, at the no-graph speed).
///
/// What the exit code is *not*: measured, a repository-local `core.commitGraph=false` makes this
/// argv print `warning: attempting to write a commit-graph, but 'core.commitGraph' is disabled`,
/// write nothing, and exit 0 (probe 7). Success is decided by re-stat'ing the artefacts, in
/// [`CliSync::write_commit_graph`].
fn commit_graph_write_args() -> [&'static str; 3] {
    ["commit-graph", "write", "--reachable"]
}

/// The exact stderr fragment git prints when commit-graph support is off in the repository.
///
/// Matched case-insensitively against the whole stderr because the string is a *warning* line that
/// can be preceded by anything git decides to print first. It is pinned to the English text, which
/// is safe here for the reason documented in [`run_spawn_inner`]: every spawn on this lane pins
/// `LC_ALL`/`LC_MESSAGES`/`LANG` to `C`, so git cannot localise this fragment away from the matcher.
const COMMIT_GRAPH_DISABLED: &str = "'core.commitgraph' is disabled";

/// Whether git's answer is the measured "support is switched off in this repository" refusal.
fn commit_graph_disabled(stderr: &str) -> bool {
    stderr.to_lowercase().contains(COMMIT_GRAPH_DISABLED)
}

/// The chain layer count, from the bytes of `commit-graphs/commit-graph-chain`.
///
/// A layer is a line holding exactly one object name in the form git writes there: 40 characters,
/// all hex. Two independent facts, both load-bearing:
///
/// - **The length is the hex length, `OID_LEN * 2`.** `OID_LEN` is the *byte* length (20) and the
///   chain file holds the textual name, so 40. The first version of this function compared against
///   20, and the test caught it — every real chain counted zero layers, classified
///   [`GraphState::Missing`](crate::domain::commitgraph::GraphState::Missing), and the app would have
///   written straight over a chain it had just promised never to touch. That is why the fixture in
///   `commit_graph_adapter_tests` is a chain git wrote itself rather than a hand-written file.
/// - **Junk must count as zero layers.** A file holding a stray word would otherwise claim a layer,
///   the policy would answer `Chain`, and the app would refuse to write a graph for a repository that
///   has none — *permanently*, since refusing is the correct behaviour for a genuine chain. Junk
///   therefore reads as "no layers", which is `Missing` and repairable.
///
/// Case is accepted either way: the probes show git writing lowercase, but rejecting uppercase would
/// turn a format change into a permanent refusal to help.
fn chain_layer_count(bytes: &[u8]) -> u64 {
    const HEX_LEN: usize = crate::domain::ids::OID_LEN * 2;
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .filter(|line| line.len() == HEX_LEN && line.bytes().all(|b| b.is_ascii_hexdigit()))
        .count() as u64
}

/// Reads the two artefacts under `git_dir`. Errors only when a path that should be inspectable
/// cannot be inspected — see [`GitSync::graph_artefact`] for why "could not look" must not be
/// reported as "provably absent".
fn read_graph_artefact(git_dir: &Path) -> Result<GraphArtefact, GitError> {
    let info = git_dir.join("objects").join("info");
    let single = info.join("commit-graph");
    let chain_file = info.join("commit-graphs").join("commit-graph-chain");
    // `NotFound` is the answer "there is no artefact", which is ordinary — the whole point of
    // DESIGN 4.5's 「缺失时后台生成」 is that this is the common case. Anything else (permission,
    // a share violation while `git gc` runs, an I/O error) is *not* evidence of absence and must not
    // be flattened into it, because absence is what authorises creating a file in the user's `.git`.
    let single_bytes = match std::fs::metadata(&single) {
        Ok(meta) => Some(meta.len()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed").with_context(
                    format!(
                        "commit-graph artefact unreadable: {}: {error}",
                        single.display()
                    ),
                ),
            );
        }
    };
    let chain_layers = match std::fs::read(&chain_file) {
        Ok(bytes) => Some(chain_layer_count(&bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(
                GitError::new(crate::ports::E_GIT_FAILED, "error.git_failed").with_context(
                    format!(
                        "commit-graph chain unreadable: {}: {error}",
                        chain_file.display()
                    ),
                ),
            );
        }
    };
    Ok(GraphArtefact {
        single_bytes,
        chain_layers,
    })
}

/// A config failure, always with [`E_CONFIG_FAILED`].
///
/// Not [`GitOutput::failure()`]: the generic classifier reads git's stderr for
/// repository-level damage (locked index, corrupted object) and a config write
/// failure is a different user problem — "this program could not touch your git
/// config" — whose guidance is the manual `git config` command. The raw text still
/// rides along in `context` for the details disclosure, which is what
/// [`crate::ports::GitError`] exists to carry.
fn config_failure(output: &GitOutput) -> GitError {
    let detail = if output.stderr.is_empty() {
        output.text()
    } else {
        output.stderr.clone()
    };
    GitError::new(E_CONFIG_FAILED, "config.failed").with_context(format!(
        "{}: rc {:?} {}",
        output.command,
        output.code,
        detail.trim()
    ))
}

impl GitSync for CliSync {
    fn repair_values(&self, repair: ConfigRepair) -> Result<Vec<String>, GitError> {
        let spawn = repair_read_shape(repair, &self.root);
        let output = run_spawn(
            &self.git(),
            Some(&spawn.cwd),
            &spawn.argv(),
            None,
            &spawn.env,
            &self.spawn_sink(),
        )?;
        config_get_all_answer(&output).ok_or_else(|| config_failure(&output))
    }

    fn apply_config_repair(
        &mut self,
        repair: ConfigRepair,
    ) -> Result<ConfigRepairOutcome, GitError> {
        // Read first, write second: the domain rule (`needs_write`) refuses a write
        // that would not change anything, and the measurement behind it (a duplicate
        // `safe.directory` makes the entry undeletable with the obvious command) is
        // the reason this lane cannot simply `--add` and hope.
        let current = self.repair_values(repair)?;
        let wanted = repair.value_for(&self.root).render();
        if wanted.is_empty() {
            // [`crate::domain::repair::safe_directory_entry`] returns "" for a
            // filesystem root, because trusting a whole volume is not "trust this
            // repository". Refusing with the *unsafe* code rather than
            // `E_CONFIG_FAILED` is what lets the dialog say "this one needs the
            // manual steps" instead of "your config is broken".
            return Err(GitError::new(E_CONFIG_UNSAFE, "config.repair_refused")
                .with_context(format!("{}: value resolves to nothing", repair.setting)));
        }
        if !repair::needs_write(repair, &wanted, &current) {
            return Ok(ConfigRepairOutcome::AlreadyEffective { value: wanted });
        }

        let spawn = repair_write_shape(repair, &self.root, &wanted);
        let output = run_spawn(
            &self.git(),
            Some(&spawn.cwd),
            &spawn.argv(),
            None,
            &spawn.env,
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Err(config_failure(&output));
        }
        // The read-back reuses the *same* domain rule as the gate above: after a
        // successful write, `needs_write` must say "nothing left to do". Reusing it is
        // deliberate — a second comparison here would be a second definition of "this
        // setting is in effect", and the two drifting is how a tool ends up reporting a
        // repair that git does not agree with. It also means a write that did not land
        // (read-only share, full disk, a `git config` that exits 0 on a partial
        // update) is reported as the failure it is, rather than as the success the
        // user is waiting on.
        let after = self.repair_values(repair)?;
        if repair::needs_write(repair, &wanted, &after) {
            return Err(
                GitError::new(E_CONFIG_FAILED, "config.failed").with_context(format!(
                    "{}: wrote {} but the repository still reports {:?}",
                    repair.setting, wanted, after
                )),
            );
        }
        Ok(ConfigRepairOutcome::Applied { value: wanted })
    }

    fn fsck(&self) -> Result<FsckOutput, GitError> {
        // Cancelled through the armed cell rather than a flag argument, exactly like
        // [`CliSync::spawn_plan`]: the session arms this lane with the running job's Stop
        // flag (`RepoSession::set_cancellation`, paired with the operation by
        // `Router::with_armed_session`), so reading the cell is what makes "Stop works for
        // every long operation" a structural property instead of something each call site
        // has to remember. The scan is the one local command that does need it:
        // `--connectivity-only` walks every reachable object, which is seconds on a toy
        // repository and minutes on a real one.
        let cancel = self.cancel_flag();
        // The scan and the promisor check are two spawns on purpose: folding the
        // second into the first (a `-c` override, a parse of fsck's own output) would
        // make "are absent objects expected?" depend on the scan being judged. See
        // [`FsckOutput::partial_clone`].
        let args = fsck_args();
        let output = run_spawn_cancellable(
            &self.git(),
            Some(&self.root),
            &args,
            &[],
            &cancel,
            &self.spawn_sink(),
        )?;
        let promisor = run_spawn_cancellable(
            &self.git(),
            Some(&self.root),
            &["config", "--get-all", "--", KEY_PARTIAL_CLONE],
            &[],
            &cancel,
            &self.spawn_sink(),
        )?;
        // A killed scan is reported as it left things — no findings, an exit code that
        // says nothing about the object database — because deciding what it means is the
        // caller's job and the caller can see the same flag. Minting "the scan failed"
        // here would be worse than useless: `domain::repair::classify_fsck` would read the
        // empty report plus that code as its `Unclassified` arm and the dialog would say
        // 「无法解读的检查结果」 to a user who pressed Stop. See
        // [`crate::app::session::RepoSession::fsck`], which checks the flag first.
        let partial_clone =
            partial_clone_flag(&promisor).ok_or_else(|| config_failure(&promisor))?;
        Ok(FsckOutput {
            code: output.code.unwrap_or(-1),
            // Scrubbed like the console output: an integrity report names objects, not
            // URLs, but a `fatal:` line can echo the remote it was talking to and the
            // report goes into a dialog the user can copy out (4.10).
            stdout: crate::domain::urlmask::scrub_credentials(&output.text()),
            stderr: crate::domain::urlmask::scrub_credentials(&output.stderr),
            partial_clone,
        })
    }

    /// Forwarding only — the directory resolution (why it is the *common* dir, measured across five
    /// repository shapes) and the parsing live on the inherent [`CliSync::graph_artefact`].
    fn graph_artefact(&self) -> Result<GraphArtefact, GitError> {
        CliSync::graph_artefact(self)
    }

    /// Forwarding only — the argv, the refusal gate and the "rc is not evidence" re-stat live on the
    /// inherent [`CliSync::write_commit_graph`]; see [`GitSync::write_commit_graph`] for the contract.
    fn write_commit_graph(&self) -> Result<CommitGraphWrite, GitError> {
        CliSync::write_commit_graph(self)
    }

    /// Forwarding only — the procedure (resolve, parse, `-F`, keyscan, `-l`)
    /// and every measurement behind it live on the inherent
    /// [`CliSync::probe_host_key`]; see [`GitSync::probe_host_key`] for why the
    /// port itself is CLI-only.
    fn probe_host_key(
        &self,
        remote: &str,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, GitError> {
        self.probe_host_key(remote)
    }

    /// Forwarding only — the double validation and the `-R`-then-append write
    /// shape live on the inherent [`CliSync::record_host_key`].
    fn record_host_key(&self, line: &str) -> Result<(), GitError> {
        self.record_host_key(line)
    }

    fn attach_credentials(&mut self, handle: Arc<crate::domain::credentials::CredentialHandle>) {
        self.credentials = Some(handle);
    }

    fn attach_hook_policy(&mut self, policy: crate::domain::hooks::HookPolicy) {
        self.hooks = Some(policy);
    }

    fn set_cancellation(&mut self, cancelled: Arc<std::sync::atomic::AtomicBool>) {
        self.cancellation.arm(cancelled);
    }

    fn set_trace_sink(&mut self, sink: TraceSink) {
        self.sink.arm(sink);
    }

    fn push(
        &mut self,
        branch: &str,
        remote: Option<&str>,
        set_upstream: bool,
    ) -> Result<PushReport, GitError> {
        self.push_internal(branch, remote, set_upstream, false, TagPushMode::None, None)
    }

    fn upstream_of(&self, branch: &str) -> Result<Option<Upstream>, GitError> {
        CliSync::upstream_of(self, branch)
    }

    fn fetch(&mut self, remote: Option<&str>) -> Result<FetchOutcome, GitError> {
        self.fetch_remote(remote, None)
    }

    fn unshallow(&mut self, remote: Option<&str>) -> Result<FetchOutcome, GitError> {
        self.unshallow_remote(remote)
    }

    fn fetch_all(&mut self, progress: RemoteProgress<'_>) -> Result<FetchOutcome, GitError> {
        self.fetch_all_remotes(progress)
    }

    fn remote_prune(
        &mut self,
        remote: Option<&str>,
        dry_run: bool,
    ) -> Result<Vec<String>, GitError> {
        self.prune_remotes(remote, dry_run)
    }

    fn list_branch_tracking(&mut self) -> Result<Vec<BranchTrackRow>, GitError> {
        read_branch_tracking(&self.git(), &self.root, &self.spawn_sink())
    }

    fn remote_url(&self, remote: &str) -> Result<String, GitError> {
        self.resolve_remote_url(remote)
    }

    fn run_credential_protocol(
        &self,
        verb: &str,
        payload: &[u8],
        scope: CredentialHelperScope,
    ) -> Result<(), GitError> {
        let args = self.credential_protocol_args(verb, scope)?;
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = run_with_stdin(
            &self.git(),
            Some(&self.root),
            &borrowed,
            Some(payload),
            &self.spawn_sink(),
        )?;
        if !output.success {
            // The payload never reaches the error: `GitOutput::command` echoes argv
            // only, and the credential was passed on stdin (4.10).
            return Err(GitError::new(
                crate::ports::E_CREDENTIAL_FAILED,
                "credential.helper_failed",
            )
            .with_context(crate::domain::urlmask::scrub_credentials(&output.stderr)));
        }
        Ok(())
    }

    fn credential_present(
        &self,
        query: &[u8],
        scope: CredentialHelperScope,
    ) -> Result<bool, GitError> {
        let args = self.credential_protocol_args(CRED_FILL_VERB, scope)?;
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = run_with_stdin(
            &self.git(),
            Some(&self.root),
            &borrowed,
            Some(query),
            &self.spawn_sink(),
        )?;
        if output.success {
            // A helper that answers with no username has produced nothing the sync lane
            // could use, so it does not count as present. Only the field's *presence* is
            // inspected: `password=` is never read out of this buffer (4.10).
            return Ok(contains_line_prefix(&output.stdout, b"username="));
        }
        // rc 128 under `GIT_TERMINAL_PROMPT=0` is git's "no helper had it" answer
        // (measured), which is a negative result rather than a failure.
        Ok(false)
    }

    fn credential_helper_inventory(
        &self,
    ) -> Result<crate::domain::credentials::HelperInventory, GitError> {
        // Each scope is read on its own and a failure is kept separate, because the whole
        // point of the inventory is to compare the two: propagating the first error would
        // hide "the user file is unreadable but the system one has a helper" behind an
        // error the caller can only report as "cannot tell". `HelperInventory` treats a
        // scope it could not read as declaring nothing, and the caller still verifies the
        // save with the existence probe, so the worst case is an honest "not stored".
        let read = |scope: CredentialHelperScope| {
            self.scope_helpers(scope.scope_flag()).unwrap_or_default()
        };
        Ok(crate::domain::credentials::HelperInventory {
            system: read(CredentialHelperScope::WithSystem),
            user: read(CredentialHelperScope::User),
        })
    }

    fn pull(
        &mut self,
        options: PullOptions,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<Option<String>, GitError> {
        options.validate().map_err(|error| {
            // Rejected before invoking git so the dialog can disable the
            // combination instead of surfacing a usage dump (2.11.3).
            GitError::new(crate::ports::E_INVALID_ARGS, "pull.invalid_options")
                .with_context(error.message_key())
        })?;

        if matches!(options.strategy, PullStrategy::Reset) {
            return self.pull_reset(remote, branch);
        }

        // The argv itself is the domain's (`domain::sync::pull_args`), for the reason the
        // clone and restore builders are: the flag order is a measured property and has to be
        // assertable without a spawn against a real remote. What stays here is only what the
        // domain cannot know — which remote and branch git will be handed.
        //
        // The 「运行 Git hooks」 answer is resolved here and passed in as a bool. This lane used
        // to answer with `--no-verify`, and the switch did not mean the same thing on the two
        // lanes as a result. Measured on git 2.56.0.windows.2, with marker hooks installed and
        // every leg's fixture shape asserted first (`.tmp/pullhooks-1212/EVIDENCE.md`):
        // `--no-verify` left `prepare-commit-msg` **and `post-merge`** firing on a divergent
        // merge pull (P2) where the write lane's option silenced all four (P3); it silences
        // nothing at all on a fast-forward or a `--squash` pull, because neither creates a
        // commit for a check-hook to guard (P7, out3.log S4 against S5, out4.log T5 against
        // S2); and on the rebase arm eleven hooks fire with it present, byte-identical to
        // without it (P4 against P5) while the option silences all eleven (P6). So the flag
        // was not a weaker version of the switch, it was a different question: it speaks only
        // to the commit-check hooks, and `post-merge` is not one. A user who turned the switch
        // off and pressed 合并 got a silent repository; the same user pressing 更新 got the
        // repository's own code running. One switch, one mechanism.
        //
        // `--no-commit` no longer cancels the answer either, which is a change of ruling and
        // rests on a measurement rather than a re-reading: the old drop reasoned that a
        // withheld commit leaves nothing to suppress — true of the commit hooks, and no longer
        // sufficient, because a `--no-commit` pull of an ff-able branch does not stop anywhere
        // (it fast-forwards and moves HEAD, `.tmp/pulladv-agent/out.log` P3) and that
        // fast-forward fires `post-merge` (out4.log T1) which the option silences (T2). On the
        // divergent shape both legs still fire nothing (T3 ≡ T4), so the drop was inert where
        // it was written and wrong where it was not.
        let mut args = crate::domain::sync::pull_args(
            &options,
            crate::domain::hooks::HookPolicy::resolve(self.hooks.as_ref(), options.run_hooks),
        );
        // Naming remote/branch explicitly also works when the local branch has
        // no upstream yet; omitting them keeps `git pull`'s tracking behaviour.
        let named = match remote {
            Some(remote) => Some(remote.to_string()),
            None if branch.is_some() => Some(self.default_remote()?),
            None => None,
        };
        // The credential decision follows the remote git will actually contact, which
        // for a bare `git pull` is the current branch's upstream rather than a guess at
        // "origin" — a repo whose default remote is not named `origin` (or whose branch
        // tracks a fork) would otherwise get the credential for the wrong host, or none.
        let plan = self.plan_for_pull_target(named.as_deref())?;
        let mut args_tail: Vec<String> = Vec::new();
        if let Some(remote) = named.as_deref() {
            reject_bad_remote_name(remote)?;
            // Both trailing values are positionals, so one guard in front of
            // them covers the pair (see [`POSITIONAL_GUARD`]).
            args_tail.push(POSITIONAL_GUARD.to_string());
            args_tail.push(remote.to_string());
        }
        if let Some(branch) = branch {
            args_tail.push(branch.to_string());
        }
        args.append(&mut args_tail);
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = self.spawn_plan(&plan, &borrowed)?;
        // `named` and `branch` are the exact pair argv carried, so the ref built from them
        // cannot disagree with what ran. Asked *after* the run, because naming the ref costs
        // a spawn and a run that failed integrated nothing worth naming.
        if output.success {
            return Ok(self.pull_tip_ref(named.as_deref(), branch));
        }
        if self.is_conflict_stop(&output)? {
            // Conflicts are surfaced through operation_flags (2.10.2). The tip still
            // arrived — DESIGN.md 2.10.1 counts the merged half of a conflicted run — so it
            // is named here too, and 2.10.1's summary has a number to show.
            return Ok(self.pull_tip_ref(named.as_deref(), branch));
        }
        Err(classify_pull_error(&output.stderr, output.code))
    }

    fn push_with(
        &mut self,
        branch: &str,
        remote: Option<&str>,
        set_upstream: bool,
        force_with_lease: bool,
        tags: TagPushMode,
        remote_branch: Option<&str>,
    ) -> Result<PushReport, GitError> {
        self.push_internal(
            branch,
            remote,
            set_upstream,
            force_with_lease,
            tags,
            remote_branch,
        )
    }

    fn remotes(&self) -> Result<Vec<RemoteConfig>, GitError> {
        let text = run_checked(
            &self.git(),
            &self.root,
            &["remote", "-v"],
            &self.spawn_sink(),
        )?
        .text();
        Ok(parse_remotes(&text))
    }

    fn add_remote(&mut self, remote: &RemoteConfig) -> Result<(), GitError> {
        remote
            .validate()
            .map_err(|error| GitError::new(crate::ports::E_INVALID_REMOTE, error.message_key()))?;
        // `--` before the name keeps a hostile URL/name from being read as a
        // flag (4.10).
        let output = run(
            &self.git(),
            &self.root,
            &["remote", "add", "--", remote.name.trim(), remote.url.trim()],
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Err(output.failure());
        }
        Ok(())
    }

    fn remove_remote(&mut self, name: &str) -> Result<(), GitError> {
        // Deliberately *not* [`reject_bad_remote_name`]: this is the repair path for
        // the repository that name came from. A poisoned `.git/config` is exactly the
        // case where the user must be able to delete the remote, and the only
        // alternative is hand-editing the file (which is what the trust banner tells
        // them not to do) or trusting the repository to fix it — which runs the
        // payload. Safety does not come from the name check here: removal never
        // touches a transport, and measured against git 2.56 with `GIT_TRACE`,
        // `git remote remove` spawns no external program even when the repository
        // configures hooks, a `core.hooksPath`, a `credential.helper` and a
        // `filter.*` driver. The `--` guard is what makes the name inert, so a
        // name is only rejected when it cannot be passed as one argv atom at all.
        //
        // The name is used verbatim, without trimming: a config-injected
        // `[remote " evil"]` is listed with its leading space, and trimming would
        // aim the removal at a different, non-existent remote.
        if name.is_empty() {
            return Err(GitError::new(
                crate::ports::E_INVALID_REMOTE_NAME,
                "refname.empty",
            ));
        }
        if name.chars().any(char::is_control) {
            return Err(GitError::new(
                crate::ports::E_INVALID_REMOTE_NAME,
                "refname.control_or_space",
            ));
        }
        let output = run(
            &self.git(),
            &self.root,
            &["remote", "remove", "--", name],
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Err(output.failure());
        }
        Ok(())
    }

    fn push_commit(
        &mut self,
        remote: Option<&str>,
        commit: crate::domain::ids::Oid,
        branch: &str,
        force_with_lease: bool,
        remote_branch: Option<&str>,
    ) -> Result<PushReport, GitError> {
        let remote = remote.unwrap_or(crate::domain::remote::DEFAULT_REMOTE);
        reject_bad_remote_name(remote)?;
        // The target is a remote branch name; validate it before it becomes part
        // of a refspec or a `--force-with-lease=<refname>` option.
        let target = remote_branch.unwrap_or(branch);
        crate::domain::refname::validate_ref_name(target).map_err(|error| {
            GitError::new(crate::ports::E_INVALID_REF, error.message_key()).with_context(target)
        })?;
        let mut args: Vec<String> = vec!["push".to_string()];
        if force_with_lease {
            match remote_branch {
                Some(target) => args.push(self.explicit_target_lease_arg(remote, target)?),
                None => args.push("--force-with-lease".to_string()),
            }
        }
        args.push(POSITIONAL_GUARD.to_string());
        args.push(remote.to_string());
        args.push(format!("{}:refs/heads/{target}", commit.to_hex()));
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let plan = self.plan_for_remote(remote);
        let output = self.spawn_plan(&plan, &borrowed)?;
        if !output.success {
            return Err(classify_push_error(&output.stderr).with_remote(remote.to_string()));
        }
        Ok(PushReport {
            outcome: PushOutcome::Pushed,
            upstream: self.upstream_of(branch).ok().flatten(),
        })
    }

    fn push_tag(&mut self, remote: Option<&str>, tag: &str) -> Result<(), GitError> {
        crate::domain::refname::validate_ref_name(tag)
            .map_err(|error| GitError::new(crate::ports::E_INVALID_REF, error.message_key()))?;
        let remote = remote.unwrap_or(crate::domain::remote::DEFAULT_REMOTE);
        reject_bad_remote_name(remote)?;
        let plan = self.plan_for_remote(remote);
        let output = self.spawn_plan(
            &plan,
            &[
                "push",
                POSITIONAL_GUARD,
                remote,
                &format!("refs/tags/{tag}"),
            ],
        )?;
        if output.success {
            Ok(())
        } else {
            Err(classify_push_error(&output.stderr).with_remote(remote.to_string()))
        }
    }

    /// Deletes a branch on the remote with the empty-source refspec
    /// `:refs/heads/<branch>` -- git has no delete transport beyond a push
    /// (2.4.1 remote branch context menu). Auth/network/rejection keep their
    /// distinct push error codes through `classify_push_error`, same as
    /// `push_commit`.
    ///
    /// No `--force-with-lease`: git has accepted leases for deletes since 2.15
    /// (the repo floor is 2.30, so it is available), but we deliberately do not
    /// use one. A lease compares the remote ref against "what we last saw",
    /// which for this app is only ever the local `refs/remotes/<remote>/<branch>`
    /// tracking ref -- refreshed on fetch, nowhere near authoritative. Deleting
    /// a remote branch is tip-independent ("this branch is gone for everyone"),
    /// so a lease would reject ordinary deletes whenever anyone pushed after
    /// our last fetch, and the recovery for that rejection (fetch, decide,
    /// retry) is exactly the workflow the confirmation dialog already drives.
    /// Unlike a force-push, the lease also cannot protect the data at stake:
    /// the branch is deleted on the success path either way. The real guard is
    /// the UI confirmation (2.13.1 confirmDangerousActions); the race this
    /// lease would catch has no client-side remedy.
    fn delete_remote_branch(
        &mut self,
        remote: Option<&str>,
        branch: &str,
    ) -> Result<PushReport, GitError> {
        crate::domain::refname::validate_ref_name(branch)
            .map_err(|error| GitError::new(crate::ports::E_INVALID_REF, error.message_key()))?;
        let remote = remote.unwrap_or(crate::domain::remote::DEFAULT_REMOTE);
        reject_bad_remote_name(remote)?;
        let plan = self.plan_for_remote(remote);
        // The refspec starts with ':' (empty source), so it can never be parsed
        // as an option, and the arguments go through an argv array, never a shell.
        let output = self.spawn_plan(
            &plan,
            &[
                "push",
                POSITIONAL_GUARD,
                remote,
                &format!(":refs/heads/{branch}"),
            ],
        )?;
        if !output.success {
            return Err(classify_push_error(&output.stderr).with_remote(remote.to_string()));
        }
        Ok(PushReport {
            outcome: PushOutcome::Pushed,
            upstream: self.upstream_of(branch).ok().flatten(),
        })
    }

    fn set_remote_url(&mut self, name: &str, url: &str) -> Result<(), GitError> {
        let remote = crate::domain::remote::RemoteConfig::new(name, url);
        remote
            .validate()
            .map_err(|error| GitError::new(crate::ports::E_INVALID_REMOTE, error.message_key()))?;
        run_checked(
            &self.git(),
            &self.root,
            &["remote", "set-url", "--", name, url],
            &self.spawn_sink(),
        )?;
        Ok(())
    }

    fn console(&self, args: &[String]) -> Result<ConsoleOutput, GitError> {
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = run(&self.git(), &self.root, &borrowed, &self.spawn_sink())?;
        // The Git console shows this text verbatim and copies it to the
        // clipboard, and the user may run any command through it — including
        // one whose remote carries a PAT. The raw argv is the user's own input
        // and stays untouched; only git's answer is scrubbed (4.10).
        Ok(ConsoleOutput {
            code: output.code.unwrap_or(-1),
            stdout: crate::domain::urlmask::scrub_credentials(&output.text()),
            stderr: crate::domain::urlmask::scrub_credentials(&output.stderr),
            duration_ms: output.duration_ms,
        })
    }

    fn rename_remote(&mut self, old: &str, new: &str) -> Result<(), GitError> {
        reject_bad_remote_name(old)?;
        reject_bad_remote_name(new)?;
        let output = run(
            &self.git(),
            &self.root,
            &["remote", "rename", "--", old.trim(), new.trim()],
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Err(output.failure());
        }
        Ok(())
    }
}

impl CliSync {
    /// The remote-tracking ref a successful [`Self::pull`] integrated, or `None` when the
    /// lane cannot name one. See [`GitSync::pull`] for what the payload is for and why
    /// `FETCH_HEAD` is not it.
    ///
    /// Two shapes, in order of how directly they are known:
    ///
    /// * remote **and** branch were handed to git, so the ref git was told to merge is
    ///   `refs/remotes/<remote>/<branch>` — the destination half of the refspec every
    ///   `git remote add` writes (`+refs/heads/*:refs/remotes/<name>/*`). A repository
    ///   whose refspec was narrowed by hand will not have that ref, the caller's
    ///   `rev_parse` fails, and the answer degrades to "no summary", never to a wrong one.
    /// * one of them was omitted, so git chose the target itself and only git knows which:
    ///   `branch.<head>.merge` through [`Self::upstream_of`] *is* that answer, including
    ///   for forks and non-default refspecs. Measured (`.tmp/inctip-1212/named.log`) on the
    ///   shape the app actually sends — `git pull <remote>` with no branch, on a branch
    ///   whose upstream is not the remote's HEAD — where `origin/topic` is what arrived and
    ///   `origin/main`/`origin/HEAD` are two different, wrong commits.
    ///
    /// Read failures collapse to `None` rather than failing the pull: by the time this runs
    /// the update has already happened, and losing a summary line is a better outcome than
    /// reporting "update failed" for a command that succeeded.
    fn pull_tip_ref(&self, remote: Option<&str>, branch: Option<&str>) -> Option<String> {
        if let (Some(remote), Some(branch)) = (remote, branch) {
            return Some(format!("refs/remotes/{remote}/{branch}"));
        }
        self.current_branch()
            .ok()
            .flatten()
            .and_then(|head| self.upstream_of(&head).ok().flatten())
            .map(|upstream| upstream.remote_ref)
    }

    /// Reset strategy: fetch, then move the branch to `<remote>/<branch>`
    /// (2.11.3 "Reset to remote"). Arguments default to the upstream of the
    /// current branch, then to origin + the current branch.
    fn pull_reset(
        &mut self,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<Option<String>, GitError> {
        let upstream = self.upstream_pair()?;
        let remote = match remote {
            Some(remote) => remote.to_string(),
            None => self.default_remote()?,
        };
        let branch = match branch {
            Some(branch) => branch.to_string(),
            None => match &upstream {
                Some((_, branch)) => branch.clone(),
                None => self.current_branch()?.ok_or_else(|| {
                    GitError::new(crate::ports::E_INVALID_ARGS, "pull.no_current_branch")
                        .with_context("detached HEAD and no explicit branch")
                })?,
            },
        };
        // The fetch is the only network step; `reset --hard` is local. Its outcome is
        // deliberately not surfaced as a partial: exactly one remote is named, so a
        // failure is a failure and `--hard` must not run on a stale tracking ref.
        self.fetch_remote(Some(&remote), None)?;
        let target = format!("{remote}/{branch}");
        let output = run(
            &self.git(),
            &self.root,
            &["reset", "--hard", &target],
            &self.spawn_sink(),
        )?;
        if !output.success {
            return Err(classify_pull_error(&output.stderr, output.code));
        }
        // The branch was moved *to* this ref, so it is the far end of the inbound range by
        // construction — no resolution step that could pick a different ref than `--hard` did.
        Ok(Some(format!("refs/remotes/{remote}/{branch}")))
    }
}

fn read_upstream(
    program: &Path,
    root: &Path,
    branch: &str,
    sink: &TraceSink,
) -> Result<Option<Upstream>, GitError> {
    // One call, three tab-separated atoms. `%x09`/`%x00` are not expanded by
    // for-each-ref, so the separator is a literal tab in the argument.
    let format = "%(upstream)\t%(upstream:remotename)\t%(upstream:remoteref)";
    let head_ref = format!("refs/heads/{branch}");
    let text = run_checked(
        program,
        root,
        &["for-each-ref", &format!("--format={format}"), &head_ref],
        sink,
    )?
    .text();
    Ok(parse_upstream(text.trim_end_matches(['\r', '\n'])))
}

/// Every local branch with its upstream and git's tracking-state bracket, one
/// spawn — the listing the Update Project cleanup half is built on.
///
/// The format string is the one [`BranchTrackRow`] documents, tab-delimited for the
/// same reason [`read_upstream`] uses `%x09`: a branch name can embed almost any
/// printable character, so a real tab — which `%09` expands to inside `--format`,
/// measured on git 2.56 (`.tmp/updateprobe-1210b/logs/q1d.log`) — is the only
/// delimiter that cannot collide, and it is what the row parser splits on. The
/// listing is read through `run_checked`, non-cancellable like every other local read
/// here: it touches only refs, so no Stop press can leave it half-run, and a repo
/// with no branches prints 0 bytes with rc 0 (measured), which the row parser reads
/// as the empty list it is.
fn read_branch_tracking(
    program: &Path,
    root: &Path,
    sink: &TraceSink,
) -> Result<Vec<BranchTrackRow>, GitError> {
    // `track,short` is not a valid placeholder (`fatal: unrecognized %(upstream)
    // argument`, rc 128, `.tmp/updateprobe-1210b/logs/q1a.log`) — the plain
    // `%(upstream:track)` bracket is what `[gone]` detection needs and what the
    // domain parser compares against.
    let format = "%(refname:short)%09%(upstream:short)%09%(upstream:track)";
    let text = run_checked(
        program,
        root,
        &["for-each-ref", &format!("--format={format}"), "refs/heads"],
        sink,
    )?
    .text();
    Ok(parse_branch_track_rows(&text))
}

fn parse_upstream(line: &str) -> Option<Upstream> {
    if line.trim().is_empty() {
        return None;
    }
    let mut fields = line.splitn(3, '\t');
    let tracking = fields.next().unwrap_or("").trim().to_string();
    let remote_name = fields.next().unwrap_or("").trim().to_string();
    let merge_ref = fields.next().unwrap_or("").trim().to_string();
    if tracking.is_empty() && remote_name.is_empty() && merge_ref.is_empty() {
        return None;
    }

    let branch = if let Some(short) = merge_ref.strip_prefix("refs/heads/") {
        short.to_string()
    } else if let Some(rest) = tracking.strip_prefix("refs/remotes/") {
        match rest.split_once('/') {
            Some((_, branch)) => branch.to_string(),
            None => rest.to_string(),
        }
    } else {
        String::new()
    };
    if branch.is_empty() {
        return None;
    }

    let remote = if remote_name.is_empty() {
        tracking
            .strip_prefix("refs/remotes/")
            .and_then(|rest| rest.split_once('/'))
            .map(|(remote, _)| remote.to_string())
            .unwrap_or_default()
    } else {
        remote_name
    };
    let remote_ref = if tracking.is_empty() {
        format!("refs/remotes/{remote}/{branch}")
    } else {
        tracking
    };
    Some(Upstream {
        remote,
        branch,
        remote_ref,
    })
}

/// Splits `origin/main` into its remote and branch halves; anything without a
/// remote prefix (a local-branch upstream) is not a fetchable remote target.
fn parse_remote_branch(value: &str) -> Option<(String, String)> {
    let (remote, branch) = value.split_once('/')?;
    if remote.is_empty() || branch.is_empty() {
        return None;
    }
    Some((remote.to_string(), branch.to_string()))
}

fn is_auth_failure(stderr_lower: &str) -> bool {
    AUTH_MARKERS
        .iter()
        .any(|needle| stderr_lower.contains(needle))
}

fn is_network_failure(stderr_lower: &str) -> bool {
    NETWORK_MARKERS
        .iter()
        .any(|needle| stderr_lower.contains(needle))
}

/// Sync-lane error text, credential-free (DESIGN.md 4.10).
///
/// The transport classifiers all take raw stderr, and every one of their exit
/// paths puts that stderr into `GitError::context` — which is what the toast
/// shows and what a diagnostic bundle keeps. A URL with an embedded PAT comes
/// back from git quoted inside that stderr, so the scrub happens once here and
/// the classification then reads the *same* text the user sees. That is
/// deliberate: keeping one copy removes the "masked on display but matched on
/// raw" split, and no auth/network marker depends on userinfo bytes, so
/// scrubbing first cannot change a verdict.
fn sync_error_text(stderr: &str) -> String {
    crate::domain::urlmask::scrub_credentials(stderr)
}

/// The recovery the sync lane may offer for a transport failure.
///
/// The engine's classifier owns the general mapping, but these four call sites
/// decide their *own* code (`E_PUSH_AUTH` versus `E_FETCH_AUTH` …, because the
/// toast has to name the operation that failed) and therefore have to name the
/// action themselves. The order is the one [`crate::domain::errorscan`] uses for
/// the same reason: an unverified host key is reported *before* the auth markers
/// are consulted, because git's host-key block also carries 「make sure you have
/// the correct access rights」 and answering a key question with a credential
/// prompt sends the user to the wrong dialog. The corpus measured the split
/// directly (`ssh_unknown_host_strict`/`ssh_changed_host_key` contain neither
/// `publickey` nor `permission denied`), so the two groups cannot compete here
/// today; the order only decides what happens if a future git build blurs them.
fn sync_recovery(stderr_lower: &str) -> Option<Recovery> {
    // A credential helper that could not run is not answered by the login
    // dialog (`None` here, and the four classifiers return before any marker
    // list): the dialog shares its save path with the helper that just failed.
    if errorscan::credential_helper_failure(stderr_lower) {
        return None;
    }
    if stderr_lower.contains("host key verification failed") {
        return Some(Recovery::ReviewHostKey);
    }
    if is_auth_failure(stderr_lower) {
        return Some(Recovery::RetryWithAuthentication);
    }
    None
}

/// The honest answer when git could not run the configured credential helper.
///
/// Shared by the four sync classifiers, each of which asks
/// [`errorscan::credential_helper_failure`] before its marker lists: the
/// helper's stderr closes with the same `fatal: could not read Username …:
/// terminal prompts disabled` line `AUTH_MARKERS` reads as a refused
/// credential. `E_*_AUTH` would open the login dialog, whose save path runs
/// through the same helper chain that just failed to start, and
/// `RetryWithAuthentication` would offer that dead end as a button.
/// `Recovery::NoSafeAction` is the recognised-but-nothing-to-automate state
/// (`offerRecovery` keeps the caller's toast and opens no failure modal); the
/// scrubbed stderr rides in `context` for 「显示详情」.
fn credential_helper_error(safe: String) -> GitError {
    GitError::new(
        crate::ports::E_CREDENTIAL_HELPER_FAILED,
        "error.credential_helper_failed",
    )
    .with_context(safe)
    .with_recovery(Recovery::NoSafeAction)
}

/// Attaches a recovery only when the sync lane recognised one.
///
/// Deliberately a free function rather than another `GitError` builder method:
/// an *absent* recovery is meaningful information to the dialog (「not
/// recognised」 — generic line, no button) and must stay distinguishable from
/// [`Recovery::NoSafeAction`] (「recognised, but nothing here can be
/// automated」), so a `with_recovery(Option<..>)` overload would collapse two
/// different messages into one.
fn with_optional_recovery(error: GitError, recovery: Option<Recovery>) -> GitError {
    match recovery {
        Some(recovery) => error.with_recovery(recovery),
        None => error,
    }
}

/// Parses `git ls-remote <remote> refs/heads/<target>` stdout into the OID of
/// that exact ref.
///
/// `Ok(None)` is the unambiguous "the ref does not exist" answer: exit 0 with
/// empty stdout. Anything else — a line naming another ref, a short OID, more
/// than one matching line — is ambiguous and fails the push rather than pinning
/// a lease to a guessed value. The expected OID must be the full object id git
/// just reported, so it is round-tripped through [`crate::domain::ids::Oid`].
fn expected_lease_oid(stdout: &str, refname: &str) -> Result<Option<String>, ()> {
    let mut found: Option<String> = None;
    for raw in stdout.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (oid, name) = line
            .split_once('\t')
            .or_else(|| line.split_once(' '))
            .ok_or(())?;
        if name != refname {
            // ls-remote matches patterns by tail, so a pattern meant to name one
            // branch can still return another ref. Never pick one of several.
            return Err(());
        }
        let oid = crate::domain::ids::Oid::from_hex(oid)
            .map_err(|_| ())?
            .to_hex();
        if found.is_some() {
            return Err(());
        }
        found = Some(oid);
    }
    Ok(found)
}

fn classify_push_error(stderr: &str) -> GitError {
    let safe = sync_error_text(stderr);
    let lower = safe.to_lowercase();
    let recovery = sync_recovery(&lower);
    // Ahead of `AUTH_MARKERS`: a helper that could not run closes with
    // `could not read Username`, and answering it with the login dialog would
    // send the user to the helper that just failed (`credential_helper_error`).
    if errorscan::credential_helper_failure(&lower) {
        return credential_helper_error(safe);
    }
    if is_auth_failure(&lower) {
        return with_optional_recovery(
            GitError::new(crate::ports::E_PUSH_AUTH, "push.auth_failed").with_context(safe),
            recovery,
        );
    }
    let rejected = [
        "non-fast-forward",
        "fetch first",
        "updates were rejected",
        "rejected",
        "stale info",
    ];
    // Ahead of the catch-all below, and only for the refusals whose *advice*
    // differs: the measured shallow refusal (`! [remote rejected] HEAD -> main
    // (shallow update not allowed)`) contains the bare `rejected` needle, so left
    // to the loop it becomes 「a hook declined / pull then retry」 — both false. No
    // hook ran, and a fetch at the existing depth cannot make shallow history
    // complete; the remote needs real history, which is the download
    // `Recovery::FetchUnshallow` performs. The same reasoning covers the
    // checked-out-branch refusal, whose `pull_then_retry` would merge the remote's
    // own branch into ours to "fix" a push the remote will refuse again.
    //
    // Everything else keeps the lane's existing verdict, which is why this consult
    // returns an `Option` rather than a diagnosis: `stale info` and the plain
    // non-fast-forward shape are rejections this module's panel handles in-panel
    // (see the `push.rejected` branch in `PushDialog`), and re-routing them through
    // the dialog would take a working two-button flow and replace it with a modal.
    if let Some(refusal) = errorscan::push_refusal(&safe) {
        return GitError::new(refusal.error_code(), refusal.message_key())
            .with_context(safe)
            .with_recovery(refusal.recovery());
    }
    if rejected.iter().any(|needle| lower.contains(needle)) {
        // 2.10.4 lists Fetch & Rebase / Merge / force-with-lease for this row;
        // the descriptor carries the one non-destructive member (fetch, then
        // re-apply the local work) and the dialog adds the others from the
        // code. force-with-lease stays out of the descriptor because it is
        // destructive, and a destructive option must never be the default.
        return GitError::new(crate::ports::E_PUSH_REJECTED, "push.rejected")
            .with_context(safe)
            .with_recovery(Recovery::PullThenRetry);
    }
    with_optional_recovery(
        GitError::new(crate::ports::E_PUSH_FAILED, "push.failed").with_context(safe),
        recovery,
    )
}

/// How one failed fetch spawn names itself to the user.
///
/// Three verdicts in a fixed order, and the order is the whole design:
/// 0. **A credential helper that could not run comes before auth.** Its stderr
///    closes with the same `could not read Username` the auth markers read, but
///    nothing reached the remote and the login dialog would save through the
///    same helper ([`credential_helper_error`]).
/// 1. **Auth first.** A credential problem is the one failure whose fix this app
///    can offer directly (the login dialog, chosen from `AUTH_MARKERS`), so it wins
///    over any text reading below; a refusal and a credential problem cannot be in
///    the same stderr, so nothing is lost by checking it alone first.
/// 2. **The ladder second.** [`errorscan::fetch_refusal`] consults the shared
///    classifier for the one fetch answer that is a *state* rather than a
///    transport event — `--unshallow on a complete repository` (rule 25). Before
///    this consult the 「拉全历史」 button answered a repository that already has
///    full history with 「fetch failed」, a false statement twice over, while
///    `errorscan` had known the real answer since rule 25 shipped. The key comes
///    from the diagnosis itself (`fetch.unshallow_redundant`), so no re-keying map
///    like [`pull_refusal_copy`] is needed: unlike the pull refusals, this copy was
///    written for the fetch verb.
/// 3. **The catch-all last.** Everything else — the transport family included —
///    keeps `E_FETCH_FAILED`/`fetch.failed` and the adapter's own recovery, exactly
///    as before; the ladder narrows the catch-all, it does not replace it.
///
/// Takes the spawn's real exit code (as [`classify_pull_error`] does) because
/// [`errorscan::fetch_refusal`] threads it into the ladder rather than pinning one
/// — see that function's doc for why pinning would be dishonest here.
fn classify_fetch_error(stderr: &str, exit_code: Option<i32>) -> GitError {
    let safe = sync_error_text(stderr);
    let lower = safe.to_lowercase();
    let recovery = sync_recovery(&lower);
    if errorscan::credential_helper_failure(&lower) {
        return credential_helper_error(safe);
    }
    if is_auth_failure(&lower) {
        return with_optional_recovery(
            GitError::new(crate::ports::E_FETCH_AUTH, "fetch.auth_failed").with_context(safe),
            recovery,
        );
    }
    if let Some(refusal) = errorscan::fetch_refusal(&safe, exit_code) {
        return GitError::new(refusal.error_code(), refusal.message_key())
            .with_context(safe)
            .with_recovery(refusal.recovery());
    }
    with_optional_recovery(
        GitError::new(crate::ports::E_FETCH_FAILED, "fetch.failed").with_context(safe),
        recovery,
    )
}

/// How one worktree refusal of an integrate names itself to the user.
///
/// The *state* is the engine's — [`errorscan::pull_refusal`] recognises it through
/// the same ladder the checkout and merge lanes use, because the three verbs print
/// one instruction and the project keeps one classifier per meaning. The *sentence*
/// cannot be shared: the ladder's copy for the same two states reads 「…会被目标分支
/// 覆盖」 / "the target branch would overwrite", written for DESIGN.md 2.10.4's Smart
/// Checkout row. Reusing it for a refused update would show a sentence about a branch
/// switch inside a flow that switches nothing — a wrong statement of what the app was
/// trying to do, in the one moment the user is deciding whether to let the app touch
/// their files. So the refusal keeps the ladder's code (one meaning, one code:
/// `E_CHECKOUT_BLOCKED` stays the "your own changes are in the way" code, and the
/// update lane has never minted a second one for it) and takes its key from here.
///
/// Three arms, mirroring the three the sync entry returns. The first two take new
/// keys; the third reuses the sentence this lane already owns, because it is already
/// pull-scoped (「分离 HEAD 状态下没有可更新的分支」 / "Detached HEAD has no branch to
/// update") and the ladder's generic `head.detached` copy instead advises someone
/// who is *starting* work to pick a branch — true advice, wrong moment. Reusing the
/// existing key also keeps one sentence for one state across both pull paths:
/// [`CliSync::pull_reset`] refuses a detached HEAD before it can name a branch, and
/// mints this same key from its own pre-check.
///
/// Any other arm answers `None` rather than `unreachable!`, in this project's
/// existing style ([`crate::domain::hunk_revert`]'s verdict mapping makes the same
/// choice): pairing a code with a sentence written for a different state is the one
/// failure this map must not have, so an unlisted diagnosis falls through to the
/// lane's own catch-all instead of panicking in front of the user.
fn pull_refusal_copy(diagnosis: &errorscan::Diagnosis) -> Option<&'static str> {
    match diagnosis {
        errorscan::Diagnosis::CheckoutBlocked => Some("pull.blocked.local_changes"),
        errorscan::Diagnosis::UntrackedBlocked => Some("pull.blocked.untracked"),
        errorscan::Diagnosis::DetachedHead => Some("pull.no_current_branch"),
        _ => None,
    }
}

fn classify_pull_error(stderr: &str, exit_code: Option<i32>) -> GitError {
    let safe = sync_error_text(stderr);
    let lower = safe.to_lowercase();
    let recovery = sync_recovery(&lower);
    if errorscan::credential_helper_failure(&lower) {
        return credential_helper_error(safe);
    }
    if is_auth_failure(&lower) {
        return with_optional_recovery(
            GitError::new(crate::ports::E_PULL_AUTH, "pull.auth_failed").with_context(safe),
            recovery,
        );
    }
    // Ahead of the catch-all, for the refusals where the honest answer is a different
    // *action* rather than a different wording. Without this consult every worktree
    // refusal of an update arrived as `E_PULL_FAILED`/「更新失败」 with no recovery —
    // measured on a real repository behind a dirty or colliding path (rc 1,
    // `error: Your local changes to the following files would be overwritten by
    // merge:` / `error: The following untracked working tree files would be
    // overwritten by merge:`), where the ladder already knew the state, that a stash
    // fixes the first and that the second is destructive. DESIGN.md 2.10.4 lists both
    // rows under the update flow, so the catch-all was the bug, not the copy.
    //
    // Auth keeps priority because it is checked first: a refusal and a credential
    // problem cannot be in the same text, and the login affordance is the adapter's
    // call (see the module doc's no-duplication contract).
    if let Some(refusal) = errorscan::pull_refusal(&safe, exit_code) {
        if let Some(key) = pull_refusal_copy(&refusal) {
            return GitError::new(refusal.error_code(), key)
                .with_context(safe)
                .with_recovery(refusal.recovery());
        }
    }
    with_optional_recovery(
        GitError::new(crate::ports::E_PULL_FAILED, "pull.failed").with_context(safe),
        recovery,
    )
}

/// Turn one failed `git clone` into the error the Clone dialog shows.
///
/// Takes the spawn's real exit code, like [`classify_fetch_error`] and
/// [`classify_pull_error`] — see [`errorscan::clone_refusal`] for why threading is
/// the honest choice and pinning would assert a fact no matched rule consults.
fn classify_clone_error(stderr: &str, exit_code: Option<i32>) -> GitError {
    let safe = sync_error_text(stderr);
    let lower = safe.to_lowercase();
    let recovery = sync_recovery(&lower);
    // Ahead of both marker lists, and that ordering is measured rather than
    // defensive. The two states the ladder recognises here are refusals git writes
    // *before* it contacts or writes anything, and the marker lists below are
    // substring scans of text that quotes a path the user typed — so a path name
    // can speak for the failure. Measured on git 2.56.0.windows.2 with
    // `LC_ALL=C` (`.tmp/r97-cloneprobe/work`, all rc 128):
    // `git clone ./proxy-shop/nope`, `… ./ssl-cert-tools/x` and
    // `… ./timeout-watch/y` each print nothing but
    // `fatal: repository '<path>' does not exist`, and the old order answered all
    // three with 「检查代理与证书 / 重试」 because `proxy`, `ssl` and `timeout` are
    // [`NETWORK_MARKERS`] needles sitting inside the *directory name*. A user who
    // mistyped one folder was told to debug their corporate proxy — the exact
    // wrong-advice failure DESIGN.md 2.10.4 exists to prevent.
    //
    // The reverse hijack was checked the same way rather than assumed: no block of
    // the captured corpus (`.tmp/errcap/corpus.txt`, `.tmp/errcap/corpus5.txt`,
    // `.tmp/errcap/s4.blocks.txt`, 0 matches for `does not exist` in each) carries
    // this rule's needles alongside credential or transport text, and the measured
    // host-key refusals end with `and the repository exists` — which is not this
    // rule's needle. Auth therefore keeps its own answer whenever auth is what
    // failed; only the misattributed path names move.
    if let Some(refusal) = errorscan::clone_refusal(&safe, exit_code) {
        return GitError::new(refusal.error_code(), refusal.message_key())
            .with_context(safe)
            .with_recovery(refusal.recovery());
    }
    // Ahead of `AUTH_MARKERS` and `NETWORK_MARKERS`, for the reason
    // `credential_helper_error` gives; `clone.auth_failed` is also the key the
    // Clone dialog expands its credential form on, so a helper failure must not
    // land there.
    if errorscan::credential_helper_failure(&lower) {
        return credential_helper_error(safe);
    }
    if is_auth_failure(&lower) {
        return with_optional_recovery(
            GitError::new(crate::ports::E_CLONE_AUTH, "clone.auth_failed").with_context(safe),
            recovery,
        );
    }
    if is_network_failure(&lower) {
        // 2.10.4: 「检查代理与证书 / 重试」 — the retry is the user's, after they
        // fixed the proxy by hand; this project never auto-retries network work
        // (2.10.4 closing rule). `RetrySameCommand` is that manual retry.
        return GitError::new(crate::ports::E_CLONE_NETWORK, "clone.network_failed")
            .with_context(safe)
            .with_recovery(Recovery::RetrySameCommand);
    }
    with_optional_recovery(
        GitError::new(crate::ports::E_CLONE_FAILED, "clone.failed").with_context(safe),
        recovery,
    )
}

/// Rejects remote names that are unusable as ref components before git runs, so
/// the Manage Remotes dialog can point at the offending field (2.11.1).
///
/// This is also the sync lane's argument-injection gate (4.10): a remote name
/// reaches `git push`/`fetch`/`pull` argv, and git re-parses the name it hands the
/// transport as an option list, so `--exec=/evil/prog` or `--dry-run` changes what
/// the sync actually does. Such a name cannot be created through the Remotes dialog
/// (git itself rejects it and
/// [`crate::domain::remote::RemoteConfig::validate`] agrees), but a hand-edited
/// or third-party-supplied `.git/config` can carry one — and the sync lane
/// reads remote names straight out of that config (upstream, first remote). So
/// every name is checked here, whether it arrived from the UI or from disk;
/// see also [`POSITIONAL_GUARD`], which is the structural half of the defence.
///
/// The *exact* string is validated, without trimming, so the name that was checked
/// is the name the caller is about to put in argv. A leading space makes an
/// option-shaped name inert — measured on git 2.56, `git fetch --prune --multiple
/// -- ok ' --dry-run'` fetches both remotes and exits 0 — and a trailing space
/// reaches git as a name that does not exist. Neither is code execution, but both
/// mean the sync no longer does what the panel says it did, and our own writers trim
/// (see [`crate::domain::remote::RemoteConfig::validate`]), so a name that differs
/// from its trimmed form can only come from a hand-edited or third-party config. It
/// is refused here with a readable message, and the repository's trust banner plus
/// [`CliSync::remove_remote`] are the designed way out.
fn reject_bad_remote_name(name: &str) -> Result<(), GitError> {
    crate::domain::refname::validate_ref_name(name).map_err(|error| {
        GitError::new(crate::ports::E_INVALID_REMOTE_NAME, error.message_key())
            .with_context(name.to_string())
    })
}

/// The `--` that separates our own options from caller-supplied positionals in
/// `push`/`fetch`/`pull`.
///
/// Basis: measured against git 2.56 in this workspace — `git push -- <remote>`
/// turns an option-shaped remote into `fatal: strange hostname '--exec=C'
/// blocked` instead of executing it, and normal pushes are unaffected. Two
/// placement rules come out of the same measurement and both matter: the guard
/// goes *after* every flag we emit ourselves (otherwise `git push -- -u origin`
/// reads `-u` as the remote), and it is omitted when there is no positional to
/// protect (`git fetch -- --all` fails with `strange pathname '--all' blocked`).
/// Not a shell: argv arrays are the first defence, this is the second.
const POSITIONAL_GUARD: &str = "--";

/// `git remote -v` rows are `<name>\t<url> (fetch|push)`; the fetch URL of the
/// first row per remote is the canonical one (2.11.1 Manage Remotes).
fn parse_remotes(text: &str) -> Vec<RemoteConfig> {
    let mut remotes: BTreeMap<String, RemoteConfig> = BTreeMap::new();
    for line in text.lines() {
        // The separator is the TAB git emits, never "the first gap": a remote
        // injected straight into `.git/config` may contain spaces, and splitting
        // on whitespace would report a truncated name the user then cannot act on
        // (4.10 — the list is how a poisoned repository stays explainable).
        let Some((name, rest)) = line.split_once('\t') else {
            continue;
        };
        let Some(url) = rest.trim_end().strip_suffix("(fetch)") else {
            continue;
        };
        let url = url.trim();
        if url.is_empty() {
            continue;
        }
        remotes
            .entry(name.to_string())
            .or_insert_with(|| RemoteConfig::new(name, url));
    }
    remotes.into_values().collect()
}

/// Parses `git blame --line-porcelain`: one metadata block per group, then one
/// TAB-prefixed content line per final line. Only the fields `BlameLine` needs
/// are kept; a continuation header reuses the block's metadata.
fn parse_blame(text: &str) -> Vec<BlameLine> {
    let mut lines = Vec::new();
    let mut current: Option<Oid> = None;
    let mut final_line: u32 = 0;
    let mut author_name = String::new();
    let mut author_email = String::new();
    let mut time: i64 = 0;
    let mut summary = String::new();
    let mut boundary = false;
    let mut previous: Option<BlamePrevious> = None;
    let mut parent: Option<Oid> = None;
    for raw in text.lines() {
        if raw.starts_with('\t') {
            let Some(id) = current else {
                continue;
            };
            lines.push(BlameLine {
                line: final_line,
                id,
                author_name: author_name.clone(),
                author_email: author_email.clone(),
                time,
                summary: summary.clone(),
                boundary,
                previous: previous.clone(),
                parent,
            });
            continue;
        }
        if let Some((id, number, group_start)) = parse_blame_header(raw) {
            if group_start {
                // Each group repeats every metadata field, so reset first: a
                // continuation header can never leak the previous group.
                author_name.clear();
                author_email.clear();
                time = 0;
                summary.clear();
                boundary = false;
                previous = None;
                parent = None;
            }
            current = Some(id);
            final_line = number;
        } else if let Some(value) = raw.strip_prefix("author-mail ") {
            author_email = value.trim().trim_matches(['<', '>']).to_string();
        } else if let Some(value) = raw.strip_prefix("author-time ") {
            // Epoch seconds; a malformed value reads as 0 (epoch) instead of
            // failing the whole annotation.
            time = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = raw.strip_prefix("summary ") {
            summary = value.to_string();
        } else if let Some(value) = raw.strip_prefix("author ") {
            author_name = value.to_string();
        } else if raw == "boundary" {
            // Standalone line between `summary` and `filename` (measured on git
            // 2.56). Matched by exact equality, not `contains`, so an author or
            // summary that merely mentions "boundary" cannot flip the flag.
            boundary = true;
        } else if let Some(value) = raw.strip_prefix("previous ") {
            previous = parse_blame_previous(value);
        } else if let Some(value) = raw.strip_prefix("parent ") {
            parent = parse_blame_parent(value);
        }
    }
    lines
}

/// Payload of `previous <sha> <path>`: split once at the first space because
/// the path is raw output and may itself contain spaces (measured:
/// `previous 08b9ce13... old/old name.txt`, unquoted even for non-ASCII).
/// A malformed record leaves `previous` as `None`: a traceback that cannot be
/// trusted must read as "not traceable", never as a guessed target.
fn parse_blame_previous(value: &str) -> Option<BlamePrevious> {
    let (hex, path) = value.split_once(' ')?;
    let id = Oid::from_hex(hex).ok()?;
    if path.is_empty() {
        return None;
    }
    Some(BlamePrevious {
        id,
        path: path.to_string(),
    })
}

/// Payload of `parent <sha>`. Measured: git 2.56 never emits this line in
/// `--line-porcelain` (it is documented for `--incremental`), so this is a
/// forward-compatible capture; malformed values simply stay `None`.
fn parse_blame_parent(value: &str) -> Option<Oid> {
    Oid::from_hex(value.trim()).ok()
}

/// `<40-hex> <orig-line> <final-line> [<group-size>]`; the group size is only
/// present on the first header of a block. Returns (id, final line, is start).
fn parse_blame_header(line: &str) -> Option<(Oid, u32, bool)> {
    // The 41-byte floor is a *byte* length, and every non-TAB porcelain line is
    // probed here, `author 张三…` and `summary …` included, so byte 40 can sit
    // inside a multi-byte character and `split_at(40)` panics there. Probing the
    // separator as a byte first fixes both: an ASCII space at index 40 is itself
    // a char boundary, making the split provably safe, and reading past the end
    // simply answers "not a header".
    if line.as_bytes().get(40) != Some(&b' ') {
        return None;
    }
    let (hex, rest) = line.split_at(40);
    let id = Oid::from_hex(hex).ok()?;
    let mut fields = rest.split_whitespace();
    let _original_line = fields.next()?;
    let final_line: u32 = fields.next()?.parse().ok()?;
    let group_start = fields.next().is_some();
    Some((id, final_line, group_start))
}

/// `git reflog --format=%gd%x1f%H%x1f%gs%x1f%ct` rows, newest first.
fn parse_reflog(text: &str) -> Vec<ReflogEntry> {
    text.lines()
        .filter_map(|row| {
            let mut fields = row.split(FIELD_SEP);
            let selector = fields.next()?.trim();
            let id = Oid::from_hex(fields.next()?.trim()).ok()?;
            if selector.is_empty() {
                return None;
            }
            let summary = fields.next().unwrap_or("").trim().to_string();
            // Epoch seconds; a malformed value reads as 0 (epoch).
            let time = fields
                .next()
                .and_then(|value| value.trim().parse::<i64>().ok())
                .unwrap_or(0);
            Some(ReflogEntry {
                selector: selector.to_string(),
                id,
                action: reflog_action(&summary),
                summary,
                time,
            })
        })
        .collect()
}

/// Reflog action word: `commit: message` / `checkout: moving from ...` give
/// "commit"/"checkout"; anything else falls back to "update" so the UI always
/// has a label.
fn reflog_action(summary: &str) -> String {
    let head = summary.split(':').next().unwrap_or(summary);
    let word = head.split_whitespace().next().unwrap_or("");
    if word.is_empty() {
        "update".to_string()
    } else {
        word.to_string()
    }
}

/// Repository-less clone executor (2.11.1). Clone must run before a repository
/// exists, so it cannot hang off `CliGit`/`CliSync` instances; both delegate
/// here with their configured git executable.
pub struct GitCli {
    program: GitProgram,
    /// Policy source for a repository-less clone (see [`CliSync::credentials`]). Its
    /// handle has `repo_id == None`, so it answers from the policy alone — there is no
    /// session store to consult for a repository that does not exist yet.
    credentials: Option<Arc<crate::domain::credentials::CredentialHandle>>,
    /// Clone is the longest network operation in the app (a full history download), and
    /// DESIGN.md 2.11.1 requires its progress to be cancellable, so the clone lane arms a
    /// flag exactly like the sync lane does.
    cancellation: CancellationCell,
    /// The execution-trace sink of the clone currently running; same cell reasoning
    /// as [`CliSync::sink`] — see [`TraceSinkCell`].
    sink: TraceSinkCell,
}

impl GitCli {
    /// `git` from PATH.
    pub fn new() -> Self {
        Self {
            program: shared_program(None),
            credentials: None,
            cancellation: CancellationCell::new(),
            sink: TraceSinkCell::new(),
        }
    }

    /// Configured executable (settings.git.git_path).
    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self {
            program: Arc::new(std::sync::Mutex::new(program.into())),
            credentials: None,
            cancellation: CancellationCell::new(),
            sink: TraceSinkCell::new(),
        }
    }

    /// Attach to the process-wide handle (see CliGit::with_handle).
    pub fn with_handle(program: GitProgram) -> Self {
        Self {
            program,
            credentials: None,
            cancellation: CancellationCell::new(),
            sink: TraceSinkCell::new(),
        }
    }

    /// The credential plan this adapter would use for one clone spawn. Test-only, and
    /// deliberately *inherent*: the test reaches the adapter through `&mut dyn GitClone`
    /// (the router's dispatch) to attach, then reads the plan back on the concrete type,
    /// so a missing trait override is caught while no inherent `attach_credentials`
    /// exists to shadow the trait method the router calls.
    #[cfg(test)]
    fn clone_plan_for(
        &self,
        url: &str,
        credential: Option<&crate::domain::credentials::SessionCredential>,
    ) -> SyncCredentialPlan {
        clone_plan(self.credentials.as_deref(), url, credential)
    }
}

/// The credential plan for one clone spawn.
///
/// A typed credential wins and is pinned to the host of `url`
/// ([`crate::domain::credentials::FixedCredentialSource`]): clone follows
/// `submodule.recurse` to other URLs, and a plan that answered for every host would
/// leak this token to a submodule the user never authenticated against. Without a typed
/// credential the repository-less policy answers, so a plain clone of a public URL is
/// byte-for-byte a terminal clone in Keyring mode and helper-less in Session mode.
fn clone_plan(
    handle: Option<&crate::domain::credentials::CredentialHandle>,
    url: &str,
    credential: Option<&crate::domain::credentials::SessionCredential>,
) -> SyncCredentialPlan {
    if let Some(credential) = credential {
        if let Some(source) =
            crate::domain::credentials::FixedCredentialSource::new(url, credential.clone())
        {
            return source.plan_for(url);
        }
    }
    match handle {
        Some(handle) => handle.plan_for(url),
        None => SyncCredentialPlan::Keyring,
    }
}

impl GitCli {
    /// Runs `git clone`. `cancel` is the caller's Stop flag: clone has no repository to
    /// own the operation, so each adapter passes its own cell's flag rather than a flag
    /// chosen here. `None` is only reachable from a test that has no job to cancel.
    fn clone_with(
        program: &Path,
        url: &str,
        destination: &Path,
        options: &crate::domain::clone::CloneOptions,
        plan: &SyncCredentialPlan,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        sink: &TraceSink,
    ) -> Result<crate::domain::clone::CloneOutcome, GitError> {
        use crate::domain::clone;
        // The argv comes from the domain, not from here: the order of `--no-local`, `--depth`
        // and the `--` separator is a measured safety property and has to be assertable
        // without a spawn. See `domain::clone::clone_args` for why `--no-local` travels with a
        // depth and never without one (git 2.56 exits 0 with the *full* history and a stderr
        // warning when `--depth` meets an implicit local clone), and why
        // `--shallow-submodules` is gated on a depth rather than on recursion (probe53 `N4`:
        // with no depth it still truncates every child to one commit).
        let mut args: Vec<String> = vec!["clone".to_string()];
        // D53③: the file-transport override is a per-call `-c`, never a config write, and only
        // when the user named the source folder themselves *and* asked for submodules. A
        // published repository whose `.gitmodules` names a local directory must not be able to
        // point this application at an arbitrary folder on the user's machine.
        if clone::allow_local_transport(url, options.recurse_submodules) {
            args.extend(clone::LOCAL_TRANSPORT_OPTION.iter().map(|s| s.to_string()));
        }
        // The source is `clone_source`, not `url`: a shallow promise about the *children* does
        // not survive a path-form local clone (`--no-local` has no submodule equivalent, so
        // the children fall back to implicit local clones at full history — probe52 `U1` vs
        // `U4`), and a UNC path makes every child fail with `dubious ownership` whose only
        // documented fix is a global `safe.directory` this app will not write (probe53 `N1`).
        let source = clone::clone_source(url, options);
        args.extend(clone::clone_args(
            options,
            &source,
            &destination.display().to_string(),
        ));
        // The URL is argv, so a PAT embedded in it would be visible in the process
        // list and in `GitOutput::command`. `classify_clone_error` never echoes it and
        // `context()` scrubs the same way as everywhere else (4.10); the user's own
        // credential is never put in the URL — it goes through the helper.
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        // No cwd: the destination is resolved by git against the caller's cwd,
        // otherwise a relative destination would mean a different directory.
        //
        // A killed clone is left for git's own failure path to clean up. This adapter
        // deliberately never deletes the destination itself: it is a path the user typed,
        // and a half-written tree is indistinguishable from a directory the user was
        // already working in. The UI therefore reports the stop and lets the user clear
        // the directory (DESIGN.md 2.13.1: destructive cleanup is always user-confirmed).
        let output = run_plan(program, None, plan, &borrowed, cancel, sink)?;
        if !output.success {
            // The order matters and is the whole point of D53④. A recursive clone with an
            // unreachable child exits 1 while leaving a complete, openable parent on disk, so
            // the first question is not "what went wrong" but "did the repository arrive and
            // is only some of it missing". Both halves are required, and each is measured:
            // git must have named the children it gave up on (`Failed to clone '<path>'`,
            // probe58 `X2`), *and* the destination must answer as a repository. The second is
            // not a formality — the probe's own parent checkout was usable (`git log -1`
            // works, probe53 `N3` tree states), but a clone aborted before checkout leaves a
            // directory too, and calling that "the repository is here, one child is missing"
            // would send the user to a repository that does not exist.
            let failed = clone::parse_failed_submodule_clones(&output.stderr, destination);
            let error = classify_clone_error(&output.stderr, output.code);
            if !failed.is_empty()
                // An auth refusal keeps its designed path even when the parent arrived: the
                // Clone dialog expands the credential form on `clone.auth_failed`, which is
                // the only way the user can finish what they started, and a partial-success
                // toast would hide the one action that works.
                && error.message_key != "clone.auth_failed"
                && parent_is_usable(program, destination, sink)
            {
                // Panel membership decides the guidance line (`CloneOutcome::repair_route`), and it
                // has to be read rather than inferred: probe61 measured a direct submodule at
                // `vendor/a` (separator, panel row, repairable by path) next to probe60's
                // `child/deep` (nested, not a row). One extra read-only spawn, only on the path
                // where something is already missing, answering with the same command the panel
                // joins its rows onto (`GitRead::submodule_listing`).
                let outcome = clone::CloneOutcome {
                    failed_submodules: failed,
                    panel_paths: direct_gitlink_paths(program, destination, sink),
                };
                return Ok(outcome);
            }
            if !failed.is_empty() {
                // Both kinds of bad news at once: keep git's classification (the user's next
                // click depends on it) and name the missing children in `context`, the field
                // the failure dialog already renders under 「显示详情」 and a toast appends to
                // its line. Not `remote`: that field is documented as the remote an operation
                // targeted and is deliberately absent for clone (`api::ApiError::remote`).
                let names = clone::failure_labels(&failed);
                if names.is_empty() {
                    return Err(error);
                }
                return Err(error.with_context(names.join(", ")));
            }
            return Err(error);
        }
        Ok(clone::CloneOutcome::COMPLETE)
    }
}

/// The direct submodule paths of a freshly cloned directory, from its own index.
///
/// `None` — not an empty list — when the spawn failed or the output was unparsable. The caller
/// stores this in [`clone::CloneOutcome::panel_paths`], where the two are *not* interchangeable:
/// an empty list proves "no direct submodules" (so a failed child must be nested) while `None`
/// means nothing was answered, and [`clone::CloneOutcome::repair_route`] stays silent for the
/// second case rather than guessing.
///
/// `ls-files -s -z` without `--recurse-submodules` is the exact command
/// [`GitRead::submodule_listing`] joins its rows onto (see its doc: the gitlink side of the join),
/// so a path found here is a panel row by construction rather than by hope. The `--recurse`
/// variant would be wrong here: it walks into the children and would report a nested `deep` as
/// though this repository listed it.
fn direct_gitlink_paths(
    program: &Path,
    destination: &Path,
    sink: &TraceSink,
) -> Option<Vec<String>> {
    let output = run_in(program, Some(destination), &["ls-files", "-s", "-z"], sink).ok()?;
    if !output.success {
        return None;
    }
    Some(
        crate::domain::submodule::parse_gitlink_listing(&output.stdout)
            .into_iter()
            .map(|entry| entry.path.as_str().to_string())
            .collect(),
    )
}

/// The cheapest question that answers "did the clone deliver something openable": a checkout
/// has a `HEAD` that resolves, an aborted clone does not (a clone writes `HEAD` only as part
/// of checking out a branch, and probe53 `N3a` shows a clone refused before that leaves no
/// tree at all). This deliberately does not read the worktree — the point is that the
/// repository object store and refs are there, which is what `open()` and every later command
/// need.
fn parent_is_usable(program: &Path, destination: &Path, sink: &TraceSink) -> bool {
    match run_in(
        program,
        Some(destination),
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        sink,
    ) {
        Ok(output) => output.success,
        Err(_) => false,
    }
}

impl Default for GitCli {
    fn default() -> Self {
        Self::new()
    }
}

impl GitClone for GitCli {
    /// Clone uses the same credential policy as the rest of the network lane, even
    /// though there is no repository yet: the "session only" mode (2.10.4) has to hold
    /// for the very first network operation the user performs, or a clone of a private
    /// URL would silently open the OS credential provider's window on a machine the user
    /// just told us not to touch. This must stay a *trait* method: the router holds a
    /// `Box<dyn GitClone>`, so an inherent method of the same name here would shadow it
    /// and the router's call would land on the port's empty default instead — a clone
    /// that quietly ignores the user's policy.
    fn attach_credentials(&mut self, handle: Arc<crate::domain::credentials::CredentialHandle>) {
        self.credentials = Some(handle);
    }

    fn set_cancellation(&self, cancelled: Arc<std::sync::atomic::AtomicBool>) {
        self.cancellation.arm(cancelled);
    }

    fn set_trace_sink(&self, sink: TraceSink) {
        self.sink.arm(sink);
    }

    fn clone_repo_with_credential(
        &self,
        url: &str,
        destination: &Path,
        options: &crate::domain::clone::CloneOptions,
        credential: Option<&crate::domain::credentials::SessionCredential>,
    ) -> Result<crate::domain::clone::CloneOutcome, GitError> {
        let plan = clone_plan(self.credentials.as_deref(), url, credential);
        let cancel = self.cancellation.flag();
        Self::clone_with(
            &current_program(&self.program),
            url,
            destination,
            options,
            &plan,
            Some(&cancel),
            &self.sink.sink(),
        )
    }
    fn init_repository(&self, path: &std::path::Path) -> Result<(), GitError> {
        run_in(
            &current_program(&self.program),
            None,
            &["init", "--quiet", path.to_str().unwrap_or("")],
            &self.sink.sink(),
        )?;
        Ok(())
    }

    /// The clone lane's host-key probe: resolve the URL the way git will, then run the
    /// one probe implementation ([`probe_host_key_core`]).
    ///
    /// The resolution is [`resolve_url_for_probe`] and *not*
    /// [`CliSync::resolve_remote_url`], even though this lane's `CliSync` twin has a
    /// repository at hand: the clone connects to `url`, not to a remote name, and both
    /// doors into the dialog must resolve the same URL to the same host or the user can
    /// be shown one fingerprint and trust another. Measured (`.tmp/r98-hostkey`, git
    /// 2.56.0.windows.2) that this resolution works outside any repository (T1) and
    /// applies `insteadOf` exactly like the in-repository form (T2).
    ///
    /// Both the resolution and the probe run with `cwd: None` for the same reason clone
    /// does ([`run_in`]): nothing here may depend on a working directory that does not
    /// exist yet.
    fn probe_host_key_for_url(
        &self,
        url: &str,
        label: Option<&str>,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, GitError> {
        let sink = self.sink.sink();
        let resolved = resolve_url_for_probe(&current_program(&self.program), url, &sink);
        let cancel = self.cancellation.flag();
        probe_host_key_core(
            &current_program(&self.program),
            &resolved,
            label,
            &cancel,
            &sink,
        )
    }

    fn record_host_key_line(&self, line: &str) -> Result<(), GitError> {
        record_host_key_core(&current_program(&self.program), line, &self.sink.sink())
    }
}

impl GitClone for CliSync {
    /// Same contract as [`GitCli`]'s: the router dispatches through `Box<dyn GitClone>`,
    /// so this has to be the trait method rather than an inherent one.
    fn attach_credentials(&mut self, handle: Arc<crate::domain::credentials::CredentialHandle>) {
        self.credentials = Some(handle);
    }

    fn set_cancellation(&self, cancelled: Arc<std::sync::atomic::AtomicBool>) {
        self.cancellation.arm(cancelled);
    }

    fn set_trace_sink(&self, sink: TraceSink) {
        self.sink.arm(sink);
    }

    fn clone_repo_with_credential(
        &self,
        url: &str,
        destination: &Path,
        options: &crate::domain::clone::CloneOptions,
        credential: Option<&crate::domain::credentials::SessionCredential>,
    ) -> Result<crate::domain::clone::CloneOutcome, GitError> {
        let plan = clone_plan(self.credentials.as_deref(), url, credential);
        let cancel = self.cancel_flag();
        GitCli::clone_with(
            &self.git(),
            url,
            destination,
            options,
            &plan,
            Some(&cancel),
            &self.spawn_sink(),
        )
    }

    /// URL-mode probe, identical in meaning to [`GitCli`]'s and deliberately *not*
    /// delegated to [`CliSync::probe_host_key`]: that method takes a remote **name** and
    /// resolves it against this repository, while the argument here is the URL the
    /// failed clone was about to contact. Resolving a URL as a remote name would ask git
    /// for a remote called `git@host:org/repo.git` and fail — a correct-looking dialog
    /// for nobody, and the router's clone lane reaches this type whenever the shell wires
    /// the clone factory to a sync handle.
    fn probe_host_key_for_url(
        &self,
        url: &str,
        label: Option<&str>,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, GitError> {
        let sink = self.spawn_sink();
        let resolved = resolve_url_for_probe(&self.git(), url, &sink);
        let cancel = self.cancel_flag();
        probe_host_key_core(&self.git(), &resolved, label, &cancel, &sink)
    }

    fn record_host_key_line(&self, line: &str) -> Result<(), GitError> {
        record_host_key_core(&self.git(), line, &self.spawn_sink())
    }
}

// ---------------------------------------------------------------------------
// Git LFS lane (DESIGN.md D88)
// ---------------------------------------------------------------------------

/// The line `git lfs env` uses to name the object directory.
///
/// Basis, measured 2026-12-10 (`.tmp/m33-lfsprobe/logs/m10-readings.txt`,
/// `logs/p-env.txt`): the line is `LocalMediaDir=<absolute path>`, printed
/// with no space around the `=`. This is the *only* way to find the cache
/// that does not hard-code git-lfs's storage layout: `git lfs env` also
/// reports `TempDir`, `LocalGitStorageDir` and (in newer versions) reference
/// pools, and a `.git/lfs/objects` literal would silently read the wrong
/// — possibly empty — directory in a repository using `separate-git-dir`,
/// a worktree or `lfs.tempdir`. An empty directory is the worst possible
/// misreading, because it turns every cached object into "not cached" and
/// offers a re-download of bytes already on disk.
const LFS_ENV_MEDIA_DIR_PREFIX: &str = "LocalMediaDir=";

/// The separator `git config --list --local -z` puts between a key and its
/// value, and between records.
///
/// Basis, measured 2026-12-10 byte-for-byte with `od -c`
/// (`.tmp/m33-lfsprobe/logs/m10-readings.txt`): the stream is
/// `<key>\n<value>` records, each terminated by **one** NUL —
/// `filter.lfs.required\ntrue\0` — and the final byte is that record's NUL,
/// with **no** trailing empty record. Two consequences, both pinned by unit
/// tests below: splitting on NUL and then on the *first* `\n` is the whole
/// parser (a value containing a newline survives; only the key is
/// newline-free by config's own grammar), and an empty trailing element must
/// be skipped rather than reported as a keyless value. A trailing-NUL-free
/// tail is also tolerated, because the flag's output has changed shape once
/// already in git's history and a panic-free parser is the cheap insurance.
const CONFIG_Z_RECORD_SEP: u8 = 0;
const CONFIG_Z_FIELD_SEP: u8 = b'\n';

/// Hooks read per probe, so a hostile or misconfigured `core.hooksPath`
/// pointing at e.g. a Windows directory cannot make one repository open read
/// an unbounded number of files.
///
/// Basis: the largest set of hooks git itself ships as templates is measured
/// at 14 files in a fresh `git init` (the `*.sample` set, which this probe
/// skips by name), and git-lfs 3.8.0 owns four
/// (`.tmp/m33-lfsprobe/repo/.git/hooks`, measured). 256 is an order of
/// magnitude above that, so no real repository is affected, while a directory
/// of 100 000 files — the case this guard exists for — costs a bounded read.
/// Beyond the cap the probe reports what it read; it does not fail, because a
/// partially-read hooks directory is still a useful thing to show a user,
/// unlike a silently empty one.
const LFS_HOOKS_MAX_FILES: usize = 256;

/// The file-size ceiling for one hook file read during a probe.
///
/// Hooks are shell scripts a human wrote; the measured git-lfs hook is three
/// lines and git's own templates are tens of lines. 64 KiB is ~3 orders of
/// magnitude above that, which keeps the probe's worst-case read at
/// [`LFS_HOOKS_MAX_FILES`] × 64 KiB ≈ 16 MiB of *bounded* I/O while making it
/// structurally impossible for one giant file (a log dumped into
/// `hooks/pre-push` by some tool) to be pulled into memory and then into the
/// IPC payload. A file over the ceiling is reported with the prefix it got:
/// [`crate::domain::lfs_probe::hook_contains_lfs_call`] only ever needs the
/// line-anchored `git lfs ` call, and a hook that puts its LFS call past
/// 64 KiB of preamble is not a hook this product should be silently reading
/// all of.
const LFS_HOOK_MAX_BYTES: u64 = 64 * 1024;

/// Turn a `SpawnError` into the error the panel shows.
///
/// The three fields come from the domain's own accessors rather than from a
/// message written here: this is the "one path from engine refusal to
/// screen" rule, and an adapter that composed its own sentence would be a
/// second such path.
fn lfs_spawn_error(error: crate::domain::lfs_fetch::SpawnError) -> GitError {
    let mut failure = GitError::new(error.code(), error.message_key());
    if let Some(value) = error.value() {
        failure = failure.with_context(value);
    }
    failure
}

/// Parse `git config --list --local -z` into `(key, value)` pairs, keeping
/// every key. The caller ([`crate::domain::lfs_probe::FILTER_KEYS` consumers])
/// selects what it needs; the adapter does not pre-filter, because "which
/// keys matter" is a domain decision and a second copy of it here would drift.
fn parse_config_z(bytes: &[u8]) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = Vec::new();
    for record in bytes.split(|byte| *byte == CONFIG_Z_RECORD_SEP) {
        if record.is_empty() {
            // The trailing NUL's empty tail, and any doubled separator.
            continue;
        }
        // The first `\n` is the only split point: a config *key* cannot contain
        // one (git's own section/key grammar forbids it) while a *value* can,
        // and `-z` exists precisely so such a value survives verbatim. Written
        // with `position` rather than `split_once` because the closure form of
        // `slice::split_once` is still unstable at this crate's MSRV.
        let split = record.iter().position(|byte| *byte == CONFIG_Z_FIELD_SEP);
        match split {
            Some(at) => entries.push((
                String::from_utf8_lossy(&record[..at]).into_owned(),
                String::from_utf8_lossy(&record[at + 1..]).into_owned(),
            )),
            // A record with no field separator is a key git reported with no
            // value at all (`[section]`-shaped config, or a section header).
            // Reported as an empty value rather than dropped: an empty value
            // is what [`crate::domain::lfs_probe::LocalFilterState::from_local_config`]
            // deliberately reads as "cleared by hand", which is a real state
            // we promise to show.
            None => entries.push((String::from_utf8_lossy(record).into_owned(), String::new())),
        }
    }
    entries
}

/// Split one `git lfs ls-files -l` row into `(oid, path)`.
///
/// Shape, measured 2026-12-10 with `|`-terminated `cat -v`
/// (`.tmp/m33-lfsprobe/logs/m11-shape.txt`): `<64 hex><space><`*`|`-`><space><raw
/// path>`, where the path is emitted **raw** — `sp dir/中 文 'q'.bin` came out
/// as literal UTF-8 with its spaces and quote intact, and
/// `core.quotepath=true` vs `=false` produced byte-identical output. Two rules
/// fall out of that measurement:
///
/// * split on the **first two spaces**, never `split_whitespace`, because the
///   path legitimately contains spaces (the CJK fixture proves it) and a
///   whitespace split would truncate the path at the first one — turning a
///   tracked file into a nonexistent directory name;
/// * the separator is a single U+0020 on both platforms, so no `\r` trimming
///   is needed. It is still trimmed, on the theory that a Windows build which
///   ever changes that must degrade to "path with a stray carriage return"
///   rather than "every LFS path in the repository is wrong". Trimming
///   trailing ASCII whitespace cannot corrupt a real path: git itself refuses
///   to track a path ending in a space or period on Windows.
fn parse_ls_files_line(line: &str) -> Option<(String, String)> {
    let (oid, rest) = line.split_once(' ')?;
    let (_marker, path) = rest.split_once(' ')?;
    let path = path.trim_end_matches(['\r', ' ', '\t']);
    if oid.is_empty() || path.is_empty() {
        return None;
    }
    Some((oid.to_string(), path.to_string()))
}

/// The first `LocalMediaDir=` line of `git lfs env`, if any.
///
/// Anchored to the start of a line, per this project's rule for
/// engine-adjacent output: a repository whose remote URL contains the text
/// `LocalMediaDir=` must not be able to redirect the cache scan.
fn parse_local_media_dir(env_output: &str) -> Option<&str> {
    env_output
        .lines()
        .find_map(|line| line.strip_prefix(LFS_ENV_MEDIA_DIR_PREFIX))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Recursively collect regular-file paths under `dir`, stopping as soon as
/// `max` entries exist.
///
/// Returns `Ok(truncated)`, or `Err` when a directory inside the tree could not
/// be opened. That distinction is the whole point of the signature: a listing
/// we know is short must not be returned as if it were complete, because the
/// only consumer asks a negative question — "is this oid *not* on disk?" — and
/// a silently-skipped directory turns "I could not look" into "it isn't there",
/// which makes the UI offer a re-download of bytes the user already has. `Err`
/// is what the port's `cache: None` → [`crate::domain::lfs_fetch::ObjectLocation::Unknown`]
/// fold is for.
///
/// Nothing is filtered here — the temp files, `tmp/` leftovers and
/// reference-pool entries a real cache directory contains are exactly the input
/// [`crate::domain::lfs_fetch::LocalCache::from_object_paths`] needs in order
/// for its "skip non-oid names" rule to be a rule that actually runs. A symlink
/// is not followed and not listed: git-lfs writes regular files, and following
/// links out of `.git/lfs` into the rest of the user's disk is not something a
/// repository-open probe should do.
fn walk_cache_dir(
    dir: &std::path::Path,
    max: usize,
    paths: &mut Vec<String>,
) -> Result<bool, GitError> {
    let mut truncated = false;
    let mut stack: Vec<std::path::PathBuf> = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        if paths.len() >= max {
            truncated = true;
            break;
        }
        let entries = std::fs::read_dir(&current)
            .map_err(|error| GitError::io(format!("{}: {error}", current.display())))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(path);
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            if paths.len() >= max {
                truncated = true;
                break;
            }
            paths.push(path.to_string_lossy().into_owned());
        }
    }
    // A stack left non-empty when the cap was hit means unvisited directories
    // remain, which is the same lie as an unreported cut.
    Ok(truncated || !stack.is_empty())
}

impl crate::ports::GitLfs for CliSync {
    fn attach_credentials(
        &mut self,
        handle: std::sync::Arc<crate::domain::credentials::CredentialHandle>,
    ) {
        // Delegates rather than storing a second copy: git-lfs is a git
        // subcommand, so a transfer needs the same helper list git itself uses,
        // and one `credentials` field is what makes "a login on the git side is
        // visible to the LFS side" structural instead of a sync to remember.
        GitSync::attach_credentials(self, handle);
    }

    fn set_cancellation(&mut self, cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        GitSync::set_cancellation(self, cancelled);
    }

    fn set_trace_sink(&mut self, sink: TraceSink) {
        GitSync::set_trace_sink(self, sink);
    }

    fn probe(&self) -> Result<crate::ports::LfsProbeReadings, GitError> {
        // Every reading is collected independently. A repository without
        // git-lfs still has a hooks directory and still has config, and the
        // domain's tri-state readings (`Initialised::Unknown`,
        // `version_output: None`) exist precisely so a failure here stays
        // visible instead of becoming a confident "not installed".
        let mut readings = crate::ports::LfsProbeReadings::default();

        // 1. Binary presence. rc != 0 is git's own answer to a missing
        //    extension (`git: 'lfs' is not a git command.`, rc 1) and lands in
        //    `None`, not in `Err` — DESIGN.md 2.10.4 makes "no git-lfs" a state the
        //    panel explains, not an error the panel shows. A spawn that fails
        //    outright is different: git itself is unusable, which is the `Err`
        //    arm the port reserves for "the repository could not be read".
        let version = run(
            &self.git(),
            &self.root,
            &["lfs", "version"],
            &self.spawn_sink(),
        )?;
        if version.success {
            readings.version_output = Some(version.text());
        }

        // 2. `git lfs env`: the only non-hard-coded route to the object
        //    directory, and the source of `availability_of`'s initialisation
        //    reading. A repository without git-lfs fails this too, which is
        //    why it is checked for success rather than assumed.
        let env = run(&self.git(), &self.root, &["lfs", "env"], &self.spawn_sink())?;
        if env.success {
            readings.env_output = Some(env.text());
        }

        // 3. The repository's own filter config. `-z` is not cosmetic: without
        //    it a value containing a newline is quoted and escaped, and this
        //    reading is used to tell a user "your setup is half-removed".
        //
        // A failed config read is `Err`, deliberately unlike 1 and 2: an empty
        // `local_filter_entries` is what `LocalFilterState::from_local_config`
        // reads as `Absent`, i.e. "this repository was never set up" — and
        // reporting *that* because `.git/config` could not be read is the exact
        // "unknown laundered into a confident no" the port doc names
        // (`LfsProbeReadings`' own doc reserves `Err` for unreadable config).
        let config = run(
            &self.git(),
            &self.root,
            &["config", "--list", "--local", "-z"],
            &self.spawn_sink(),
        )?;
        if !config.success {
            return Err(GitError::io(format!(
                "git config --list --local: {}",
                config.context()
            )));
        }
        for (key, value) in parse_config_z(config.stdout.as_slice()) {
            if crate::domain::lfs_probe::FILTER_KEYS.contains(&key.as_str()) {
                readings.local_filter_entries.push((key, value));
            }
        }

        // 4. Hooks, through git's own precedence rather than a `.git/hooks`
        //    literal: `core.hooksPath` relocates them, and a probe that read
        //    the wrong directory would report "no hooks" on a repository where
        //    `git lfs install --local` has already written four.
        let hooks = self.probe_hooks()?;
        readings.hooks = hooks.0;
        readings.hooks_dir = hooks.1;
        readings.hooks_path_override = hooks.2;

        Ok(readings)
    }

    fn tracked(&self) -> Result<Vec<crate::ports::LfsTrackedEntry>, GitError> {
        let output = run_checked(
            &self.git(),
            &self.root,
            &["lfs", "ls-files", "-l"],
            &self.spawn_sink(),
        )?;
        let mut entries = Vec::new();
        for line in output.text().lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            // An unparseable row is skipped, not fatal: `tracked()` feeds a
            // *list* of tracked files, and dropping one surprising row degrades
            // one row of the panel. Aborting would turn the same row into an
            // error banner over a panel that could have shown nine of ten.
            let Some((oid, path)) = parse_ls_files_line(line) else {
                continue;
            };
            entries.push(crate::ports::LfsTrackedEntry {
                path: crate::domain::ids::RepoPath::from_git_output(&path),
                oid,
            });
        }
        Ok(entries)
    }

    fn cache_object_paths(&self, max_entries: usize) -> Result<(Vec<String>, bool), GitError> {
        let env = run(&self.git(), &self.root, &["lfs", "env"], &self.spawn_sink())?;
        if !env.success {
            // `Err` is the honest answer and the caller folds it into
            // `cache: None` → `ObjectLocation::Unknown`. Returning an empty
            // listing here would answer "nothing is cached", which is the
            // claim that makes us re-download bytes the user already has. The
            // text is a diagnostic, not a headline: nothing on this path
            // reaches the screen as a sentence, which is why it uses the
            // generic io pair rather than inventing an LFS-specific one.
            return Err(GitError::io(format!(
                "git lfs env: {}",
                crate::domain::urlmask::scrub_credentials(&env.stderr)
            )));
        }
        let env_text = env.text();
        let Some(dir) = parse_local_media_dir(&env_text) else {
            return Err(GitError::io("git lfs env printed no LocalMediaDir line"));
        };
        let mut paths: Vec<String> = Vec::new();
        let truncated = walk_cache_dir(std::path::Path::new(dir), max_entries, &mut paths)?;
        Ok((paths, truncated))
    }

    fn worktree_head_chunk(
        &self,
        paths: &[crate::domain::ids::RepoPath],
    ) -> Result<Vec<Option<Vec<u8>>>, GitError> {
        // Bounded per path by the pointer ceiling, so the cost of this call is
        // the number of selected paths and never the size of the files — the
        // property the port doc promises for a 4 GB LFS object.
        let cutoff = crate::domain::lfs::POINTER_SCAN_CUTOFF as u64;
        let mut heads = Vec::with_capacity(paths.len());
        for path in paths {
            let resolved = crate::adapters::fsread::worktree_path(&self.root, path)?;
            heads.push(match std::fs::File::open(&resolved) {
                Ok(file) => {
                    use std::io::Read;
                    let mut buf = Vec::new();
                    file.take(cutoff).read_to_end(&mut buf).map_err(|error| {
                        GitError::io(format!("{}: {error}", resolved.display()))
                    })?;
                    Some(buf)
                }
                // Absent from the worktree is a classification input
                // (`WorktreeKind::Absent`), not a failure.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(GitError::io(format!("{}: {error}", resolved.display()))),
            });
        }
        Ok(heads)
    }

    fn filter_attribution(
        &self,
        paths: &[crate::domain::ids::RepoPath],
    ) -> Result<BTreeMap<String, String>, GitError> {
        // One spawn carries `filter` for a whole chunk (DESIGN.md 5.2 note (a):
        // the cost is spawn-bound — 1 path 56 ms, 5000 paths 55 ms — so a page
        // must never spawn per path). The chunk width, request framing, and
        // exit-status discipline are the [`GitRead::eol_attributes`] machinery
        // reused verbatim, and the reuse is measured, not assumed:
        // [`MAX_ATTR_QUERY_CHUNK`]'s probe (eol36 `D_batch2000`) prices the
        // spawn on *record* count — 2000 paths × 3 attrs = 6000 records in
        // 26 ms — and this query emits one third of the records per path for
        // the same request bytes, so it is strictly inside the measured budget.
        // The fatal-poisons-exactly-its-chunk contract (eol36 `B_mixed`) is a
        // property of `check-attr --stdin`, not of the attribute list.
        //
        // Repeats fold out of the request first for the same reason as
        // `eol_attributes`: the exactly-once answer invariant holds across
        // chunk boundaries, and a repeated path costs a duplicate spawn answer
        // for nothing.
        let mut seen: HashSet<&str> = HashSet::with_capacity(paths.len());
        let mut unique: Vec<RepoPath> = Vec::with_capacity(paths.len());
        for path in paths {
            if !seen.insert(path.as_str()) {
                continue;
            }
            unique.push(path.clone());
        }
        let mut answers = BTreeMap::new();
        for chunk in unique.chunks(MAX_ATTR_QUERY_CHUNK) {
            let payload = build_attr_request(chunk.iter().map(RepoPath::as_str))
                .map_err(|error| GitError::invalid_path(error.to_string()))?;
            let output = run_with_stdin(
                &self.git(),
                Some(&self.root),
                &["check-attr", "-z", "filter", "--stdin"],
                Some(&payload),
                &self.spawn_sink(),
            )?;
            // rc=0 is the whole answer discipline — `unspecified` for an
            // uncovered, untracked or nonexistent path at rc 0 is a real
            // answer (probe `laneA-attr-1213`), anything else kills the chunk
            // and leaves its paths absent (unknown), never `unspecified`.
            answers.extend(fold_filter_chunk(
                chunk,
                &output.stdout,
                output.code == Some(0),
            ));
        }
        Ok(answers)
    }

    fn run(
        &mut self,
        plan: &crate::domain::lfs_fetch::LfsPlan,
        dry_run: bool,
    ) -> Result<crate::domain::lfs_fetch::LfsRunOutcome, GitError> {
        use crate::domain::lfs_fetch as lf;
        let argv = lf::lfs_argv(plan, dry_run).map_err(lfs_spawn_error)?;
        // The verb comes from the same match that built argv, so the classifier
        // is always told the truth about what was spawned.
        let verb = match plan {
            lf::LfsPlan::FetchAll | lf::LfsPlan::FetchPaths(_) => lf::LfsVerb::Fetch,
            lf::LfsPlan::PullAll | lf::LfsPlan::PullPaths(_) => lf::LfsVerb::Pull,
            lf::LfsPlan::PushAll { .. } | lf::LfsPlan::PushObjectIds { .. } => lf::LfsVerb::Push,
        };
        let remote = match plan {
            lf::LfsPlan::PushAll { remote } | lf::LfsPlan::PushObjectIds { remote, .. } => {
                Some(remote.as_str())
            }
            lf::LfsPlan::FetchAll
            | lf::LfsPlan::FetchPaths(_)
            | lf::LfsPlan::PullAll
            | lf::LfsPlan::PullPaths(_) => None,
        };
        // A push names its remote in argv; a fetch/pull with no positional
        // targets the current branch's upstream, which is what `plan_for_pull_target`
        // already resolves. Either way the plan is derived from the endpoint git
        // would actually contact, so a credential is never offered to a host we
        // have not identified (`plan_for_remote`'s keyring fallback).
        //
        // The remote is validated *before* the spawn, because git-lfs resolves a
        // bare positional as a filesystem path when the name is not a remote
        // (measured: `git lfs push --dry-run origin HEAD` in a repository with no
        // `origin` exits 2 with `invalid remote name: "D:\…\repo\origin"` — a
        // working-directory disclosure, and an injection surface for an
        // option-shaped name). [`POSITIONAL_GUARD`] is deliberately **not**
        // inserted here: its placement rules are measured for git's own
        // `push`/`fetch`/`pull`, and `lfs_argv` documents the same choice for the
        // `--object-id` operands — a guard appended after argv would sit *after*
        // the remote and read as a second positional, changing the very command
        // `LfsPlan` records. Our own refusal is the defence, not a reordering.
        let spawn_plan = match remote {
            Some(name) => {
                reject_bad_remote_name(name)?;
                self.plan_for_remote(name)
            }
            None => self.plan_for_pull_target(None)?,
        };
        let mut args: Vec<&str> = vec!["lfs"];
        for arg in &argv {
            args.push(arg.as_str());
        }
        let output = self.spawn_plan(&spawn_plan, &args)?;
        // A kill leaves no exit status, which `classify_run` already turns into
        // `LfsRunOutcome::Cancelled`; the flag is checked as well because a Stop
        // pressed *before* the spawn (or between spawn and wait) means the same
        // thing to the user and must not be reported as whatever rc the child
        // managed to return.
        if self.is_cancelled() {
            return Err(GitError::new(crate::ports::E_CANCELLED, "job.cancelled"));
        }
        Ok(lf::classify_run(
            verb,
            output.code,
            &output.text(),
            &output.context(),
        ))
    }

    fn install_local(&mut self, force: bool) -> Result<(), GitError> {
        let mut args: Vec<&str> = vec!["lfs", "install", "--local"];
        if force {
            args.push("--force");
        }
        let output = run(&self.git(), &self.root, &args, &self.spawn_sink())?;
        if output.success {
            return Ok(());
        }
        // git-lfs refuses without `--force` when it would replace a hook it
        // does not own; the refusal *is* the useful message, so it travels as
        // context rather than being paraphrased here. Whether to offer
        // `--force` at all is the panel's decision, made from
        // `HooksInventory::foreign` — which is a reading, not this spawn.
        Err(
            GitError::new(crate::ports::E_LFS_UNAVAILABLE, "lfs.install.failed")
                .with_context(output.context()),
        )
    }

    fn validate_remote(&self, remote: &str) -> Result<(), GitError> {
        reject_bad_remote_name(remote)
    }
}

/// What [`CliSync::probe_hooks`] answers for the LFS panel: the hook files as
/// `(name, content)` in git's display order, the resolved hooks directory, and
/// whether `core.hooksPath` relocated it.
type HooksProbe = (Vec<(String, String)>, String, bool);

impl CliSync {
    /// Read the hooks directory git itself would use, plus the two facts about
    /// it the panel needs.
    ///
    /// `git rev-parse --git-path hooks` is the resolver, measured
    /// 2026-12-10 (`.tmp/m33-lfsprobe/logs/m10-readings.txt`): it prints
    /// `.git/hooks` for an ordinary repository, the value verbatim when
    /// `core.hooksPath` is set — relative (`my-hooks`) *or* absolute
    /// (`D:/abs/hooks`) — always as one line. Relative results are resolved
    /// against the repository root, because that is how git resolves them; a
    /// `..`-shaped or absolute value is used as given and then re-checked, so a
    /// poisoned `.git/config` cannot make the probe read outside the
    /// repository's own directory tree unless the user's own config asked for
    /// exactly that (`core.hooksPath` is a documented way to share hooks
    /// across repositories, and `hooks_path_override` tells the panel that is
    /// what it is looking at).
    ///
    /// `*.sample` files are skipped by name and never read: a fresh clone ships
    /// ~14 of them and their contents are git's fixed templates, so reading
    /// them costs I/O to produce data
    /// [`crate::domain::lfs_probe::HooksInventory`] discards by name anyway.
    fn probe_hooks(&self) -> Result<HooksProbe, GitError> {
        let reported = run_checked(
            &self.git(),
            &self.root,
            &["rev-parse", "--git-path", "hooks"],
            &self.spawn_sink(),
        )?;
        let raw = reported.text().trim().to_string();
        if raw.is_empty() {
            return Err(GitError::io(
                "git rev-parse --git-path hooks printed nothing",
            ));
        }
        let override_set = run(
            &self.git(),
            &self.root,
            &["config", "--get", "core.hooksPath"],
            &self.spawn_sink(),
        )
        .map(|output| output.success && !output.text().trim().is_empty())
        .unwrap_or(false);
        let resolved = {
            let candidate = std::path::Path::new(&raw);
            if candidate.is_absolute() {
                candidate.to_path_buf()
            } else {
                self.root.join(candidate)
            }
        };
        // A missing hooks directory is `HookState::None`, i.e. a state the panel
        // has a sentence for (`lfs.hooks.none`), not a failure — the port
        // reserves `Err` for "the repository itself could not be read". An
        // unreadable one *is* a failure, because "I could not look" and "there
        // was nothing there" must not arrive at the UI as the same reading.
        let read_dir = match std::fs::read_dir(&resolved) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((
                    Vec::new(),
                    resolved.to_string_lossy().into_owned(),
                    override_set,
                ))
            }
            Err(error) => return Err(GitError::io(format!("{}: {error}", resolved.display()))),
        };
        let mut hooks: Vec<(String, String)> = Vec::new();
        let mut names: Vec<std::path::PathBuf> = Vec::new();
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path
                .file_name()
                .map(|name| name.to_string_lossy().ends_with(".sample"))
                .unwrap_or(true)
            {
                continue;
            }
            if !entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
                continue;
            }
            names.push(path);
        }
        // Sorted by name: git reads a directory in filesystem order, which is
        // not stable across platforms, and the panel lists these files to the
        // user by name.
        names.sort();
        for path in names.into_iter().take(LFS_HOOKS_MAX_FILES) {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let content = match std::fs::File::open(&path) {
                Ok(file) => {
                    use std::io::Read;
                    let mut buf: Vec<u8> = Vec::new();
                    file.take(LFS_HOOK_MAX_BYTES)
                        .read_to_end(&mut buf)
                        .unwrap_or_default();
                    String::from_utf8_lossy(&buf).into_owned()
                }
                // An unreadable hook is reported as existing with no content —
                // which classifies as *foreign* (it does not provably call
                // git-lfs), the conservative answer: we will warn before an
                // install rather than promise an install has nothing to do.
                Err(_) => String::new(),
            };
            hooks.push((name, content));
        }
        Ok((hooks, resolved.to_string_lossy().into_owned(), override_set))
    }
}

fn is_missing_blob(stderr: &str) -> bool {
    [
        "does not exist in",
        "exists on disk, but not in",
        "invalid object name",
        "unknown revision",
        "bad object",
        "not a valid object name",
        "path '",
    ]
    .iter()
    .any(|needle| stderr.contains(needle))
}

/// One record of `cat-file --batch-check -Z` output, as measured on git
/// 2.56.0.windows.2 (`.tmp/blobcap-probe/batchcheck.log`, `probe3.out`): rc 0 and
/// an empty stderr for every spec state, with one NUL-terminated record per spec —
/// `<oid> blob <size>` for a blob, `<oid> tree <size>` for a directory, and the
/// echoed `<spec> missing` for an absent path, an unknown oid *and* an unknown rev
/// name (the same three inputs [`is_missing_blob`] used to fold to absence from
/// stderr).
#[derive(PartialEq, Debug)]
enum BatchCheck {
    /// The spec resolved to a blob of exactly `size` bytes.
    Blob { size: u64 },
    /// `<spec> missing`: nothing lives at that path in that commit.
    Missing,
    /// The spec resolved but not to a blob (a tree, or a submodule commit):
    /// absence to a blob query, matching the gix lane's `try_into_blob` arm.
    NotBlob,
    /// A record the measured contract does not describe — the stream cannot be
    /// trusted (same rule as `parse_path_touch_records`).
    Garbage,
}

/// Parse one [`BatchCheck`] record. Right-anchored because only the `missing`
/// record echoes the spec, and a spec's path may contain spaces while the oid,
/// kind and size tokens never do; a bare `split_whitespace` would mis-arm a
/// record like `deadbeef…:my file.txt missing`.
fn parse_batch_check(record: &[u8]) -> BatchCheck {
    let text = match std::str::from_utf8(record) {
        Ok(text) => text,
        Err(_) => return BatchCheck::Garbage,
    };
    let (head, last) = match text.rsplit_once(' ') {
        Some(parts) => parts,
        None => return BatchCheck::Garbage,
    };
    if last == "missing" {
        return BatchCheck::Missing;
    }
    // A present record is `<oid> <kind> <size>`; right-split twice, then require
    // the size to be all ASCII digits so any other trailing token is Garbage
    // rather than a guessed number.
    if last.is_empty() || !last.bytes().all(|byte| byte.is_ascii_digit()) {
        return BatchCheck::Garbage;
    }
    let Ok(size) = last.parse::<u64>() else {
        return BatchCheck::Garbage;
    };
    let Some((_, kind)) = head.rsplit_once(' ') else {
        return BatchCheck::Garbage;
    };
    match kind {
        "blob" => BatchCheck::Blob { size },
        "tree" | "commit" | "tag" => BatchCheck::NotBlob,
        _ => BatchCheck::Garbage,
    }
}

fn is_missing_object(stderr: &str) -> bool {
    [
        "unknown revision",
        "bad object",
        "invalid object name",
        "not a valid object name",
        "ambiguous argument",
    ]
    .iter()
    .any(|needle| stderr.contains(needle))
}

/// Half of the Windows command-line ceiling (32,767 characters — the same cap
/// documented at [`CliGit::commits_touch_paths`]). `ls-tree`/`ls-files` pathspecs
/// have no stdin channel (`--stdin` is rejected with rc 129 on git
/// 2.56.0.windows.2, measured in `.tmp/mode-wt2/probe4.log`), so mode batches
/// travel as argv and must stay inside the cap — half leaves the other half for
/// the fixed arguments, the program name and the joined quoting.
const MODE_ARGV_BUDGET: usize = 32_767 / 2;

/// Group `:(literal)` pathspecs into argv chunks whose joined size stays under
/// [`MODE_ARGV_BUDGET`]. The per-path cost adds 3 for the argument separator
/// and the two quotes CreateProcess-style command-line joining inserts.
fn chunk_pathspecs_for_argv(paths: &[&RepoPath]) -> Vec<Vec<String>> {
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut used = 0usize;
    for path in paths {
        let spec = format!("{PATHSPEC_LITERAL}{}", path.as_str());
        let cost = spec.len() + 3;
        if !current.is_empty() && used + cost > MODE_ARGV_BUDGET {
            chunks.push(std::mem::take(&mut current));
            used = 0;
        }
        used += cost;
        current.push(spec);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// One `ls-tree -z` record: `<mode> SP <type> SP <oid> TAB <path> NUL` (shape
/// measured: `.tmp/mode-wt2/probe3.log` L3). The first `TAB` is a safe split
/// point because mode, type and oid never contain one. `tree` entries
/// (directories) and `commit` entries (gitlinks) carry no file mode and are
/// skipped, the same rule the gix lane's mode mapping applies.
fn parse_ls_tree_z(stdout: &[u8], out: &mut BTreeMap<String, IndexMode>) {
    for record in stdout.split(|byte| *byte == 0) {
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let (meta, path) = (&record[..tab], &record[tab + 1..]);
        let mut fields = meta.split(|byte| *byte == b' ');
        let (Some(mode), Some(kind)) = (fields.next(), fields.next()) else {
            continue;
        };
        if kind != b"blob" {
            continue;
        }
        let Some(mode) = index_mode_from_octal(mode) else {
            continue;
        };
        // [`RepoPath`] is UTF-8 by contract; a path the engine cannot name is
        // not one it asked for, so it must not enter the answer.
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        out.insert(path.to_string(), mode);
    }
}

/// One `ls-files -s -z` record: `<mode> SP <oid> SP <stage> TAB <path> NUL`
/// (shape measured: `.tmp/mode-wt2/probe3.log` L4). Non-zero stages (unmerged
/// paths) are skipped — the gix lane's stage-0 lookup has no answer for them
/// either, so both lanes leave the path absent.
fn parse_ls_files_s_z(stdout: &[u8], out: &mut BTreeMap<String, IndexMode>) {
    for record in stdout.split(|byte| *byte == 0) {
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let (meta, path) = (&record[..tab], &record[tab + 1..]);
        let mut fields = meta.split(|byte| *byte == b' ');
        let Some(mode) = fields.next() else { continue };
        // field 1 is the blob oid, field 2 the stage number.
        let Some(stage) = fields.nth(1) else {
            continue;
        };
        if stage != b"0" {
            continue;
        }
        let Some(mode) = index_mode_from_octal(mode) else {
            continue;
        };
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        out.insert(path.to_string(), mode);
    }
}

/// The three file modes git's octal strings name; every other value (`160000`
/// gitlink, `040000` tree) names an object kind rather than a file permission
/// and has no [`IndexMode`].
fn index_mode_from_octal(bytes: &[u8]) -> Option<IndexMode> {
    match bytes {
        b"100644" => Some(IndexMode::Regular),
        b"100755" => Some(IndexMode::Executable),
        b"120000" => Some(IndexMode::Symlink),
        _ => None,
    }
}

/// `status --porcelain=v2 -z --ignored`: the `! <path>` entries as
/// `(raw path, is-directory)` pairs. Untracked (`?`) and change (`1`/`2`/`u`)
/// records are skipped -- they belong to the change model, this is a different
/// read.
///
/// The path is returned *exactly as git printed it*, trailing slash included: that
/// slash is what distinguishes a collapsed directory from a file, and
/// `ignored_query_path` re-derives it for the provenance query (measured on git
/// 2.56: a directory rule resolves whether or not the query carries it). The
/// display path is trimmed later by `RepoPath::from_git_output`.
fn parse_ignored_entries(text: &str) -> Vec<(String, bool)> {
    let mut entries = Vec::new();
    for token in text.split('\0') {
        if !token.starts_with("! ") {
            continue;
        }
        let path = &token[2..];
        if path.is_empty() {
            continue;
        }
        // `--untracked-files=normal` reports a wholly ignored directory with a
        // trailing slash and nothing inside it; that collapse is the design.
        let directory = path.ends_with('/');
        if path.trim_end_matches('/').is_empty() {
            continue;
        }
        entries.push((path.to_string(), directory));
    }
    entries
}

/// The token `check-ignore` is asked about for one row: the display path with the
/// trailing slash restored for a collapsed directory, i.e. the form a directory
/// rule (`build/`) matched. Measured on git 2.56: the rule resolves for both
/// forms and `-z` echoes the queried token back as the record's path field, so
/// this function alone defines the join key on both sides.
fn ignored_query_path(file: &IgnoredFile) -> String {
    if file.directory {
        format!("{}/", file.path.as_str())
    } else {
        file.path.as_str().to_string()
    }
}

/// `check-ignore -v -z --stdin` -> path -> rule.
///
/// The `-z` record layout is
/// `<source>\0<linenum>\0<pattern>\0<path>\0` per match, all NUL-terminated, and
/// it is the only variant that survives a repository whose paths are non-ASCII:
/// the human-readable variant quotes such a path as `"\350\265\204..."` (measured
/// on git 2.56 on Windows), which would make the row unusable. Probing the `-z`
/// form also settled a second question: `path` is a real field of the record, so
/// the records are walked in field groups rather than split on a line boundary --
/// an earlier reading of the line-oriented output suggested the opposite.
///
/// A record with fewer than four fields is skipped: git has been observed to
/// report only `<pattern>\0<path>\0` for some builtin exclusions, and a row with
/// half a provenance is worse than a row that honestly says "unknown".
fn parse_check_ignore_z(text: &str) -> BTreeMap<String, IgnoreRule> {
    let mut rules = BTreeMap::new();
    let fields: Vec<&str> = text.split('\0').collect();
    let mut index = 0;
    while index + 3 < fields.len() {
        let source = fields[index];
        let line = fields[index + 1];
        let pattern = fields[index + 2];
        let path = fields[index + 3];
        index += 4;
        if path.is_empty() || source.is_empty() {
            continue;
        }
        let Some(line_number) = line.parse::<u32>().ok() else {
            continue;
        };
        rules.insert(
            path.to_string(),
            IgnoreRule::new(source, line_number, pattern),
        );
    }
    rules
}

fn parse_porcelain_v2(text: &str) -> Vec<Change> {
    let tokens: Vec<&str> = text.split('\0').collect();
    let mut changes = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        index += 1;
        if token.is_empty() || token.starts_with("# ") {
            continue;
        }
        match token.as_bytes()[0] {
            b'?' => {
                if let Some(path) = token.get(2..) {
                    changes.push(change(path, ChangeKind::Untracked, Stage::Unstaged));
                }
            }
            b'!' => {
                // Ignored files are not part of the change model.
            }
            b'u' => {
                // `u XY sub m1 m2 m3 mW h1 h2 h3 <path>`: 10 fields before path.
                let fields: Vec<&str> = token.splitn(11, ' ').collect();
                if let Some(path) = fields.get(10) {
                    let mut row = change(path, ChangeKind::Conflict, Stage::Unstaged);
                    // This lane is the one place the state comes from git's own
                    // letters instead of a stage set, and the `u` record's `XY` is
                    // measured to be exactly the seven codes (identical in v1 and v2,
                    // `.tmp/cstate-1212/measured.log`). `from_code` answers `None` for
                    // anything else, so a git that invents an eighth code yields a
                    // plain conflict row rather than a wrong word beside the path.
                    if let Some(state) = fields.get(1).copied().and_then(ConflictState::from_code) {
                        row = row.with_conflict(state);
                    }
                    changes.push(row);
                }
            }
            b'1' => {
                // `1 XY sub mH mI mW hH hI <path>`: 8 fields before path.
                let fields: Vec<&str> = token.splitn(9, ' ').collect();
                if let (Some(xy), Some(path)) = (fields.get(1), fields.get(8)) {
                    push_xy(&mut changes, xy, fields.get(2).copied(), path, None);
                }
            }
            b'2' => {
                // `2 XY sub mH mI mW hH hI Xscore <path>` then the original path
                // as the next NUL token; the change row is the new path.
                let fields: Vec<&str> = token.splitn(10, ' ').collect();
                let original = tokens.get(index).copied();
                index += 1;
                if let (Some(xy), Some(path)) = (fields.get(1), fields.get(9)) {
                    push_xy(&mut changes, xy, fields.get(2).copied(), path, original);
                }
            }
            _ => {}
        }
    }
    changes
}

/// Turn one porcelain v2 `1`/`2` record into its status rows.
///
/// No conflict state is attached here, and that is not an oversight: an ordinary
/// record's `XY` are two *independent column* letters (index-vs-HEAD, then
/// worktree-vs-index), not a stage set, so feeding them to
/// [`ConflictState::from_code`] would read two unrelated facts as one state. The
/// measurement is unambiguous on where unmerged paths go — every injected stage
/// subset and every real merge produced a `u` record and never a `1` with `U` in it
/// (`.tmp/cstate-1212/measured.log`) — which is why the `u` arm owns the state. The
/// `'U' => Conflict` mapping in [`kind_of`] stays as the tolerant reader it has
/// always been: such a row is still a conflict row, just one whose state nobody read.
///
/// `orig` is the `<origPath>` token that follows a `2` record. It is attached to
/// the **staged** row only, and only when that row is a rename: the pair is a
/// property of the index-vs-HEAD comparison (measured: `.tmp/r41-rnprobe/probe.sh`
/// §C2, where a staged rename plus a worktree edit is one `2 RM` record whose
/// `<origPath>` names the pre-rename path). The unstaged `M` of that same record
/// is a modification of the new path, so giving it a source would claim a rename
/// the index did not make.
///
/// `sub` is the record's second field, and the only thing in the row that separates a
/// submodule mount from a blob: `N...` for a blob, `S`-prefixed for a gitlink
/// (measured side by side — `1 .M N... 100644 … blob.txt` and `1 .M SCM. 160000 …
/// mods`, `1 M. S... 160000 …` for a staged bump, `1 D. S... 160000 000000 000000 …`
/// for a staged removal; `.tmp/checkoutprobe-1213/matrix15.log` P4/P5, `matrix16.log`
/// Q3, `matrix17.log` R1). It decides the [checkout](`crate::domain::checkout`)
/// pre-check on its own: git switches over a dirty mount of any shape, including a
/// staged bump the target also bumps (`matrix16.log` Q1 rc=0), while the dirty blob in
/// the same status output *is* what it refuses on (`matrix15.log` P1 rc=1). Both rows
/// get the flag because both stages are in the merged view the pre-check reads.
///
/// `None` means the caller did not read the column, which is treated as "not a mount":
/// the only such caller today is a hand-built test row, and the conservative direction
/// for an unread column is the one that keeps the switch available.
///
/// The `u` record carries the same column but is deliberately not marked here: an
/// unmerged row is already excluded from the checkout pre-check by its own kind, and
/// no other consumer asks the question, so marking it would assert a column read for a
/// shape never measured (`.tmp/checkoutprobe-1213/matrix18.log`, `matrix19.log` failed
/// to construct a conflicted gitlink at all).
fn push_xy(changes: &mut Vec<Change>, xy: &str, sub: Option<&str>, path: &str, orig: Option<&str>) {
    let mut chars = xy.chars();
    let staged = chars.next().unwrap_or('.');
    let unstaged = chars.next().unwrap_or('.');
    let gitlink = sub.is_some_and(|column| column.starts_with('S'));
    if let Some(kind) = kind_of(staged) {
        let mut row = change(path, kind, Stage::Staged);
        if gitlink {
            row = row.with_submodule();
        }
        if kind == ChangeKind::Renamed {
            if let Some(old) = orig.filter(|text| !text.is_empty()) {
                row = row.with_old_path(RepoPath::from_git_output(old));
            }
        }
        changes.push(row);
    }
    if let Some(kind) = kind_of(unstaged) {
        let mut row = change(path, kind, Stage::Unstaged);
        if gitlink {
            row = row.with_submodule();
        }
        changes.push(row);
    }
}

fn kind_of(code: char) -> Option<ChangeKind> {
    match code {
        'A' => Some(ChangeKind::Added),
        'M' => Some(ChangeKind::Modified),
        'T' => Some(ChangeKind::TypeChanged),
        'D' => Some(ChangeKind::Deleted),
        'R' => Some(ChangeKind::Renamed),
        // A copy has no dedicated kind; the destination is a new file.
        'C' => Some(ChangeKind::Added),
        'U' => Some(ChangeKind::Conflict),
        _ => None,
    }
}

fn change(path: &str, kind: ChangeKind, stage: Stage) -> Change {
    Change::new(RepoPath::from_git_output(path), kind, stage)
}

fn parse_records(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split('\x1e')
        .filter(|record| !record.trim().is_empty())
        .map(|record| record.trim_start_matches(['\n', '\r']).to_string())
}

fn parse_parents(field: &str) -> Vec<Oid> {
    field
        .split(' ')
        .filter(|parent| !parent.is_empty())
        .filter_map(|parent| Oid::from_hex(parent).ok())
        .collect()
}

fn parse_meta(record: &str) -> Option<CommitMeta> {
    let fields: Vec<&str> = record.split('\0').collect();
    if fields.len() < 10 {
        return None;
    }
    let id = Oid::from_hex(fields[0].trim()).ok()?;
    let author_time = fields[4].trim().parse().ok()?;
    let committer_time = fields[7].trim().parse().ok()?;
    let summary = fields[8].to_string();
    // `%B` carries the whole message; `CommitMeta` splits subject and body the
    // way `full_message()` re-joins them.
    let full = fields[9].trim_end_matches('\n');
    let body = match full.strip_prefix(summary.as_str()) {
        Some(rest) => rest.trim_start_matches('\n').to_string(),
        None => full.to_string(),
    };
    Some(CommitMeta {
        id,
        parents: parse_parents(fields[1]),
        // git log orders by commit date; carry that so the DAG frontier sorts
        // identically to `git log`.
        time: committer_time,
        summary,
        body,
        author_name: fields[2].to_string(),
        author_email: fields[3].to_string(),
        author_time,
        committer_name: fields[5].to_string(),
        committer_email: fields[6].to_string(),
        committer_time,
    })
}

fn parse_name_status(text: &str) -> Vec<ChangedFile> {
    let tokens: Vec<&str> = text.split('\0').filter(|token| !token.is_empty()).collect();
    let mut files = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let status = tokens[index];
        index += 1;
        let kind = match status.chars().next() {
            Some('A') => ChangeKind::Added,
            Some('M') => ChangeKind::Modified,
            Some('D') => ChangeKind::Deleted,
            Some('R') => ChangeKind::Renamed,
            Some('T') => ChangeKind::TypeChanged,
            // Copies are reported as new files (no Copied kind in the model).
            Some('C') => ChangeKind::Added,
            _ => {
                // Unknown status: skip its path payload if present.
                index += 1;
                continue;
            }
        };
        let renames = matches!(kind, ChangeKind::Renamed) || status.starts_with('C');
        if renames {
            // `R<score>\0old\0new\0`: report the destination path and keep the
            // source. The status token carries the similarity score, and for both
            // `R` and `C` the token *after* the status is the source — so the skip
            // that used to land on the destination now lands on the source one
            // step earlier. `old_path` is what lets the commit-diff pane say
            // 「重命名自」 from the same `commit_detail` read the details pane
            // lists rows from (D106 ⑤: the fact existed in this byte stream and
            // was discarded), and it costs zero extra git calls because the
            // triple was already being skipped over.
            let old_path = tokens.get(index).map(|p| RepoPath::from_git_output(*p));
            index += 1;
            if let Some(path) = tokens.get(index) {
                files.push(ChangedFile {
                    path: RepoPath::from_git_output(*path),
                    kind,
                    old_path,
                });
            }
            index += 1;
        } else {
            if let Some(path) = tokens.get(index) {
                files.push(ChangedFile {
                    path: RepoPath::from_git_output(*path),
                    kind,
                    old_path: None,
                });
            }
            index += 1;
        }
    }
    files
}

/// Decode the stream produced by [`GitRead::commits_touch_paths`].
///
/// Measured byte layout (`--format=%H%x1e --name-only -z`, split on NUL):
/// `<40 hex> 0x1e`, then one `\n`-prefixed token per changed path, then the next
/// commit. Two properties of git make the stream unambiguous:
/// - The record terminator `0x1e` cannot appear in a path (paths are NUL-safe
///   file names, and a path token always begins with the `\n` that
///   `--name-only -z` prepends), so the first byte of a token tells the two
///   kinds apart without lookahead.
/// - Only commits that match at least one pathspec are printed at all, and the
///   paths printed are exactly the ones satisfying the pathspec. So "this commit
///   printed a path" *is* git's answer, and a probed id that appears nowhere is a
///   definite "did not touch".
///
/// The paths are therefore not re-tested against [`RepoPath::starts_with_path`]
/// here: git already applied its own (literal, case-sensitive, segment-boundary)
/// match, and a second, possibly divergent filter would turn a real match into a
/// false "No". Engine agreement is established by measurement instead.
///
/// An output shape this contract does not describe (a terminator whose id is not
/// hex) marks the whole batch [`PathTouch::Unknown`]: guessing per commit from a
/// stream we cannot parse is exactly the wrong answer this type exists to avoid.
fn parse_path_touch_records(stdout: &[u8], ids: &[Oid]) -> PathTouchReport {
    let mut answers: HashMap<Oid, PathTouch> = ids.iter().map(|id| (*id, PathTouch::No)).collect();

    for token in stdout.split(|byte| *byte == b'\0') {
        if token.is_empty() {
            continue;
        }
        if let Some(hex) = token.strip_suffix(b"\x1e") {
            match Oid::from_hex(String::from_utf8_lossy(hex).as_ref()) {
                Ok(id) => {
                    // Seed `Yes` now. A commit is only printed when it matched, so
                    // the id itself is the answer and the path tokens that follow
                    // are documentation.
                    if answers.contains_key(&id) {
                        answers.insert(id, PathTouch::Yes);
                    }
                }
                Err(_) => return PathTouchReport::all_unknown(ids),
            }
        }
        // Otherwise this is a `\n`-prefixed path token: its commit already
        // answered `Yes` above, and git's own pathspec match decided it.
    }

    PathTouchReport { answers }
}

/// One 40-hex commit id per line, the shape `rev-list --topo-order` prints (every
/// row verified bare at exactly 41 bytes including its newline, from 1 to 200 000
/// rows, probe33).
///
/// A row that is not a commit id ends the parse as a format failure rather than
/// being skipped: this list *is* an ordering, and dropping one line silently would
/// reorder every commit after it. That is also why no `-z` or record format is
/// asked for upstream — with one fixed-width field per line there is nothing to
/// disambiguate, so the simplest output git has is the safest to parse.
fn parse_order_rows(stdout: &[u8]) -> Result<Vec<Oid>, GitError> {
    // Two hex chars plus a newline per row (probe33), so the buffer is sized rather
    // than grown for a walk that can legitimately run to hundreds of thousands of rows.
    let mut ids = Vec::with_capacity(stdout.len() / (crate::domain::ids::OID_LEN * 2 + 1));
    for line in stdout.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            // The final newline, and nothing else: a blank line inside the list would
            // be git printing something other than ids, which the arm below catches.
            continue;
        }
        // `\r` tolerated because this payload is raw bytes and never crosses a decoder:
        // a stray CR would otherwise reject a row that is plainly a valid id.
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match Oid::from_hex(String::from_utf8_lossy(line).as_ref()) {
            Ok(id) => ids.push(id),
            Err(_) => {
                return Err(GitError::new(
                    crate::ports::E_UNSUPPORTED_PORCELAIN,
                    "error.porcelain_unsupported",
                )
                .with_context(format!(
                    "rev-list --topo-order row: {}",
                    String::from_utf8_lossy(line)
                )))
            }
        }
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::clone::CloneOptions;
    use crate::domain::ignored::MAX_IGNORED_FILES;
    use crate::domain::rebase::{RebasePause, RebaseProgress};
    use crate::domain::state::GitOpState;
    use crate::domain::worktree::WorktreeAddShape;
    use std::process::Command;
    use tempfile::TempDir;

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("spawn git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// `run_git` for commands expected to fail (conflicts, rejected pushes).
    fn try_git(dir: &Path, args: &[&str]) -> (bool, String) {
        let output = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("spawn git {args:?}: {error}"));
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        )
    }

    fn init_repo(dir: &Path) {
        run_git(dir, &["init", "-q", "-b", "main"]);
        run_git(dir, &["config", "user.name", "Ada Lovelace"]);
        run_git(dir, &["config", "user.email", "ada@example.com"]);
        run_git(dir, &["config", "core.autocrlf", "false"]);
    }

    struct Fixture {
        dir: TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            init_repo(dir.path());
            Self { dir }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.path().join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(path, content).expect("write fixture file");
        }

        fn remove(&self, rel: &str) {
            std::fs::remove_file(self.path().join(rel)).expect("remove fixture file");
        }

        fn git(&self, args: &[&str]) -> String {
            run_git(self.path(), args)
        }

        /// The `.git` directory as a path, for tests that read something git wrote there.
        ///
        /// A plain join rather than `rev-parse --absolute-git-dir` because every fixture repo is
        /// a main worktree with `.git` next to its worktree root. The hook-side counterpart does
        /// resolve through git (see [`install_pull_hooks`]) — that is the only way a hook script
        /// can name this location without containing a path literal.
        fn git_dir(&self) -> PathBuf {
            self.path().join(".git")
        }

        fn commit_all(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn cli(&self) -> CliGit {
            CliGit::new(self.path())
        }

        fn sync(&self) -> CliSync {
            CliSync::new(self.path())
        }
    }

    fn bare_remote(dir: &Path) -> PathBuf {
        let path = dir.join("origin.git");
        let output = Command::new("git")
            // Pin the bare HEAD to main so clones check out a real branch.
            .args(["init", "--bare", "-q", "-b", "main"])
            .arg(&path)
            .output()
            .expect("spawn git init");
        assert!(output.status.success(), "init bare failed");
        path
    }

    fn triples(changes: &[Change]) -> Vec<(String, Stage, ChangeKind)> {
        changes
            .iter()
            .map(|change| (change.path.to_string(), change.stage, change.kind))
            .collect()
    }

    #[test]
    fn head_is_none_while_unborn_and_reports_branch_after_commit() {
        let fixture = Fixture::new();
        let read = fixture.cli();
        assert!(read.head().expect("head").is_none());

        fixture.write("a.txt", "a\n");
        fixture.commit_all("first");
        let head = read.head().expect("head").expect("some head");
        assert_eq!(head.branch.as_deref(), Some("main"));
        assert!(!head.detached);
        assert_eq!(head.id.to_hex(), fixture.git(&["rev-parse", "HEAD"]));

        fixture.git(&["checkout", "-q", "--detach"]);
        let detached = fixture.cli().head().expect("head").expect("some head");
        assert!(detached.detached);
        assert!(detached.branch.is_none());
    }

    #[test]
    fn status_maps_both_columns_of_porcelain_v2() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.write("c.txt", "c\n");
        fixture.write("d.txt", "d\n");
        fixture.commit_all("base");

        fixture.write("a.txt", "a staged\n");
        fixture.git(&["add", "a.txt"]);
        fixture.write("b.txt", "b unstaged\n");
        fixture.remove("c.txt");
        fixture.git(&["add", "c.txt"]);
        fixture.git(&["mv", "d.txt", "renamed.txt"]);
        fixture.write("new.txt", "new\n");

        let read = fixture.cli();
        assert_eq!(
            triples(&read.status().expect("status")),
            vec![
                ("a.txt".to_string(), Stage::Staged, ChangeKind::Modified),
                ("b.txt".to_string(), Stage::Unstaged, ChangeKind::Modified),
                ("c.txt".to_string(), Stage::Staged, ChangeKind::Deleted),
                (
                    "new.txt".to_string(),
                    Stage::Unstaged,
                    ChangeKind::Untracked
                ),
                (
                    "renamed.txt".to_string(),
                    Stage::Staged,
                    ChangeKind::Renamed
                ),
            ]
        );
    }

    #[test]
    fn status_reports_intent_to_add_on_the_unstaged_side() {
        let fixture = Fixture::new();
        fixture.write("base.txt", "base\n");
        fixture.commit_all("base");
        fixture.write("new.txt", "new\n");
        fixture.git(&["add", "-N", "new.txt"]);

        assert_eq!(
            triples(&fixture.cli().status().expect("status")),
            vec![("new.txt".to_string(), Stage::Unstaged, ChangeKind::Added)]
        );
    }

    /// The task-book pin: a file staged AND further modified (`MM`) must get
    /// its staged numbers from `--cached --numstat` and its worktree numbers
    /// from `--numstat` — never folded into one row and never a fabricated 0.
    /// Binary rows come back `(None, None)` and untracked files appear in no
    /// call at all (`.tmp/probe72.log` §Q2/§Q3).
    #[test]
    fn change_counts_attribute_each_stage_and_never_invent_numbers() {
        let fixture = Fixture::new();
        // Pin the rename row shape (probe72 §Q2) instead of inheriting the
        // developer's diff.renames setting.
        fixture.git(&["config", "diff.renames", "true"]);
        fixture.write("a.txt", "a\nb\nc\nd\ne\n");
        fixture.write("b.txt", "x\ny\n");
        fixture.write("r.txt", "keep\n");
        std::fs::write(fixture.path().join("bin.dat"), [0x01u8, 0x02, 0x00, 0x03])
            .expect("binary fixture");
        fixture.commit_all("base");

        // staged: a.txt 1+/1-; worktree: a.txt 1+/0-, bin.dat binary
        fixture.write("a.txt", "a\nmodified\nc\nd\ne\n");
        fixture.git(&["add", "a.txt"]);
        fixture.write("a.txt", "a\nmodified\nc\nd\ne\ng\n");
        std::fs::write(
            fixture.path().join("bin.dat"),
            [0xFFu8, 0xFE, 0x00, 0x01, 0x02],
        )
        .expect("binary edit");
        fixture.git(&["mv", "r.txt", "s.txt"]);
        fixture.write("new.txt", "new\n");

        let read = fixture.cli();
        assert_eq!(
            read.change_counts(Stage::Staged).expect("staged counts"),
            vec![
                (
                    RepoPath::new("a.txt").unwrap(),
                    Stage::Staged,
                    Some(1),
                    Some(1)
                ),
                // rename row lands on the NEW path, matching the status row key
                (
                    RepoPath::new("s.txt").unwrap(),
                    Stage::Staged,
                    Some(0),
                    Some(0)
                ),
            ]
        );
        assert_eq!(
            read.change_counts(Stage::Unstaged)
                .expect("unstaged counts"),
            vec![
                (
                    RepoPath::new("a.txt").unwrap(),
                    Stage::Unstaged,
                    Some(1),
                    Some(0)
                ),
                // `-	-`: no honest number, so no number
                (
                    RepoPath::new("bin.dat").unwrap(),
                    Stage::Unstaged,
                    None,
                    None
                ),
            ]
        );
    }

    /// A conflicted path must carry **no** number on either side.
    ///
    /// Mid-merge, `git diff --numstat -z` prints the path twice — `0 0` for
    /// stage1→stage2 and `6 0` for stage2→worktree (`.tmp/probe84.log`) — and
    /// neither half describes the change the user is about to commit. Rendering
    /// `+6` there is a claim about a diff that does not exist (绿色不许撒谎), so
    /// [`CliGit::unmerged_paths`] removes the path from both sides. The
    /// non-conflicted file in the same repository keeps its number, which is what
    /// stops the filter from being "drop everything while MERGE_HEAD exists".
    #[test]
    fn change_counts_omit_conflicted_paths_but_keep_the_rest() {
        let fixture = Fixture::new();
        fixture.write("base.txt", "one\ntwo\nthree\n");
        fixture.write("clean.txt", "clean\n");
        fixture.commit_all("base");

        fixture.git(&["checkout", "-q", "-b", "feature"]);
        fixture.write("base.txt", "one\nfeature\nthree\n");
        fixture.commit_all("feature side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("base.txt", "one\nmain\nthree\nextra\n");
        fixture.commit_all("main side");

        let (ok, _) = try_git(fixture.path(), &["merge", "-q", "feature"]);
        assert!(!ok, "the fixture must actually conflict");

        let read = fixture.cli();
        let staged = read.change_counts(Stage::Staged).expect("staged counts");
        let unstaged = read
            .change_counts(Stage::Unstaged)
            .expect("unstaged counts");
        for counts in [&staged, &unstaged] {
            assert!(
                !counts.iter().any(|(path, ..)| path.as_str() == "base.txt"),
                "a conflicted path has no committable line total: {counts:?}"
            );
        }
        // The status row still exists (the user must see the conflict); only the
        // number is withheld.
        assert!(triples(&read.status().expect("status"))
            .iter()
            .any(|(path, _, kind)| path == "base.txt" && *kind == ChangeKind::Conflict));
    }

    /// A moved gitlink must not borrow the child commit's numbers.
    ///
    /// `git diff --numstat` reports a submodule as `1 1 vendor` — for a staged
    /// pointer move *and* for dirty child contents alike
    /// (`.tmp/probe78.log` §A/§A2, `.tmp/probe80.log`). That is git counting the
    /// one-line gitlink record it replaced, which reads as "one line changed"
    /// next to a pointer move that may carry hundreds of real commits.
    /// `--ignore-submodules=all` removes the row and is a measured byte-for-byte
    /// no-op for ordinary files
    /// (`.tmp/probe82.log` §A/§C). The sibling text file proves the suppression
    /// is scoped to the submodule.
    #[test]
    fn change_counts_omit_a_moved_submodule_rather_than_count_the_gitlink() {
        let fixture = Fixture::new();
        let child = Fixture::new();
        child.write("child.txt", "child\n");
        child.commit_all("child base");

        fixture.write("notes.md", "notes\n");
        fixture.commit_all("host base");
        // git on Windows reads a bare `C:\…` argument as a URL and rejects the
        // backslashes, so the local child is passed with forward slashes
        // (`.tmp/probe78.log` §A does the same).
        let child_url = child
            .path()
            .to_str()
            .expect("child path")
            .replace('\\', "/");
        // git 2.36.1+ refuses `file://` submodule clones unless the operator
        // opts in; the tests are the operator here (probe78 uses the same pin).
        fixture.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &child_url,
            "vendor",
        ]);
        fixture.commit_all("add submodule");

        child.write("child.txt", "child\ngrown\n");
        child.commit_all("child grows");
        // `--remote` checks the new child commit out inside `vendor`, which moves
        // the gitlink in the work tree without staging it — the state a user is in
        // when the Commit panel offers to stage "submodule has new commits".
        fixture.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "-q",
            "--remote",
        ]);
        fixture.write("notes.md", "notes\ngrown\n");

        let counts = fixture
            .cli()
            .change_counts(Stage::Unstaged)
            .expect("unstaged counts");
        assert!(
            !counts.iter().any(|(path, ..)| path.as_str() == "vendor"),
            "a gitlink has no line total: {counts:?}"
        );
        assert_eq!(
            counts
                .iter()
                .find(|(path, ..)| path.as_str() == "notes.md")
                .map(|(_, _, adds, dels)| (*adds, *dels)),
            Some((Some(1), Some(0))),
            "the text file beside the submodule keeps its real number: {counts:?}"
        );

        // Staging the move must not smuggle the `0 0` row onto the other side.
        fixture.git(&["add", "-A"]);
        let staged = fixture
            .cli()
            .change_counts(Stage::Staged)
            .expect("staged counts");
        assert!(
            !staged.iter().any(|(path, ..)| path.as_str() == "vendor"),
            "a staged gitlink still has no line total: {staged:?}"
        );
    }

    #[test]
    fn staged_side_matches_the_libgit2_write_lane() {
        // M1 Step 5 invariant: the union of the write lane's staged half and
        // the read lane's unstaged half is exactly porcelain v2's full status.
        use crate::ports::GitWrite;

        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.write("c.txt", "c\n");
        fixture.commit_all("base");

        fixture.write("a.txt", "a staged\n");
        fixture.write("b.txt", "b staged then edited\n");
        fixture.git(&["add", "b.txt"]);
        fixture.write("b.txt", "b staged then edited again\n");
        fixture.remove("c.txt");
        fixture.git(&["add", "-A"]);
        fixture.write("untracked.txt", "u\n");

        let mut staged_from_cli: Vec<(String, ChangeKind)> = fixture
            .cli()
            .status()
            .expect("status")
            .into_iter()
            .filter(|change| change.stage == Stage::Staged)
            .map(|change| (change.path.to_string(), change.kind))
            .collect();
        let mut staged_from_write: Vec<(String, ChangeKind)> =
            crate::adapters::git2::Git2Repo::open(fixture.path())
                .expect("open write lane")
                .staged_changes()
                .expect("staged changes")
                .into_iter()
                .map(|change| (change.path.to_string(), change.kind))
                .collect();
        staged_from_cli.sort();
        staged_from_write.sort();
        assert_eq!(staged_from_cli, staged_from_write);
        assert_eq!(
            staged_from_write,
            vec![
                ("a.txt".to_string(), ChangeKind::Modified),
                ("b.txt".to_string(), ChangeKind::Modified),
                ("c.txt".to_string(), ChangeKind::Deleted),
            ]
        );
    }

    #[test]
    fn refs_are_categorised_and_annotated_tags_are_peeled() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let head = fixture.commit_all("base");
        fixture.git(&["tag", "-a", "v1", "-m", "release"]);
        fixture.git(&["tag", "lw"]);
        fixture.git(&["update-ref", "refs/notes/custom", &head]);

        let refs = fixture.cli().refs().expect("refs");
        let by_name = |name: &str| {
            refs.iter()
                .find(|reference| reference.name == name)
                .unwrap_or_else(|| panic!("missing ref {name} in {refs:?}"))
        };
        assert_eq!(
            by_name("refs/heads/main").category,
            RefCategory::LocalBranch
        );
        let tag = by_name("refs/tags/v1");
        assert_eq!(tag.category, RefCategory::Tag);
        // Peeled to the commit, not the tag object.
        assert_eq!(tag.target.to_hex(), head);
        assert_eq!(by_name("refs/tags/lw").target.to_hex(), head);
        assert_eq!(by_name("refs/notes/custom").category, RefCategory::Other);
    }

    #[test]
    fn log_and_meta_agree_and_respect_the_limit() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("first");
        fixture.write("a.txt", "two\n");
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-q", "-m", "second", "-m", "because"]);
        fixture.write("a.txt", "three\n");
        let head = fixture.commit_all("third");

        let read = fixture.cli();
        let head_oid = Oid::from_hex(&head).expect("oid");
        let page = read.log(Some(head_oid), 2).expect("log");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].summary, "third");
        assert_eq!(page[1].summary, "second");
        assert_eq!(page[1].body, "because");
        assert_eq!(page[1].full_message(), "second\n\nbecause");
        assert_eq!(page[0].parents.len(), 1);
        assert!(page[0].time >= page[1].time);

        let meta = read.commit_meta(head_oid).expect("meta").expect("present");
        assert_eq!(meta.id, head_oid);
        assert_eq!(meta.author_name, "Ada Lovelace");
        assert_eq!(meta.author_email, "ada@example.com");
        assert_eq!(meta.full_message(), "third");

        let absent = Oid::from_bytes([0x42; crate::domain::ids::OID_LEN]);
        assert!(read.commit_meta(absent).expect("absent meta").is_none());
        assert!(read.log(None, 10).expect("log default").len() == 3);
    }

    #[test]
    fn commit_detail_uses_first_parent_and_root_diff() {
        let fixture = Fixture::new();
        fixture.write("readme.md", "hello\n");
        let root = fixture.commit_all("root");
        let read = fixture.cli();

        let detail = read
            .commit_detail(Oid::from_hex(&root).expect("oid"))
            .expect("detail");
        assert!(detail.parents.is_empty());
        assert!(detail.tree.is_some());
        assert_eq!(detail.message, "root");
        assert_eq!(
            detail.changed_files,
            vec![ChangedFile {
                path: RepoPath::new("readme.md").expect("path"),
                kind: ChangeKind::Added,
                old_path: None,
            }]
        );

        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("side.txt", "side\n");
        fixture.commit_all("side work");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("main.txt", "main\n");
        fixture.commit_all("main work");
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);

        let merge = Oid::from_hex(&fixture.git(&["rev-parse", "HEAD"])).expect("oid");
        let detail = read.commit_detail(merge).expect("merge detail");
        assert_eq!(detail.parents.len(), 2);
        assert_eq!(detail.message, "merge side");
        // vs first parent only: the side-branch file, not main.txt.
        assert_eq!(
            detail.changed_files,
            vec![ChangedFile {
                path: RepoPath::new("side.txt").expect("path"),
                kind: ChangeKind::Added,
                old_path: None,
            }]
        );
    }

    /// The commit row list pairs renames, and pairs them at git's default
    /// threshold regardless of the developer's `diff.renames` setting. Pinned
    /// because two separate facts conspire: `diff-tree` is plumbing and ignores
    /// `diff.renames` (so setting it to `false` must not split the row), and the
    /// export lanes read this list to decide whether a rename needs a rename
    /// section (a split row there silently drops the source's deletion half).
    #[test]
    fn commit_detail_pairs_renames_regardless_of_diff_renames_config() {
        for setting in ["false", "true"] {
            let fixture = Fixture::new();
            fixture.write("orig.txt", "one\ntwo\nthree\n");
            fixture.commit_all("base");
            fixture.git(&["config", "diff.renames", setting]);
            fixture.git(&["mv", "orig.txt", "moved.txt"]);
            let renamed = fixture.commit_all("rename it");

            let detail = fixture
                .cli()
                .commit_detail(Oid::from_hex(&renamed).expect("oid"))
                .expect("detail");
            assert_eq!(
                detail.changed_files,
                vec![ChangedFile {
                    path: RepoPath::new("moved.txt").expect("path"),
                    kind: ChangeKind::Renamed,
                    old_path: Some(RepoPath::new("orig.txt").expect("path")),
                }],
                "diff.renames={setting} must not change the pairing"
            );
        }
    }

    /// A copy is reported at its destination as an addition carrying the source,
    /// never as a rename: the source stays on disk, so labelling it 「重命名自」
    /// would promise a deletion that never happened. `-C` is deliberately absent
    /// from the argv, but git's `diff.renames=true` config path can still emit a
    /// `C` row on the porcelain lanes, so the parser's mapping is pinned here.
    #[test]
    fn parse_name_status_maps_copy_to_added_with_source() {
        // Byte layout git prints for `C100\0src\0dst`: status, then source, then
        // destination — the same triple shape as `R`.
        let files = parse_name_status("C100\0src.txt\0dst.txt\0");
        assert_eq!(
            files,
            vec![ChangedFile {
                path: RepoPath::new("dst.txt").expect("path"),
                kind: ChangeKind::Added,
                old_path: Some(RepoPath::new("src.txt").expect("path")),
            }]
        );
    }

    #[test]
    fn path_touch_probe_matches_exact_path_and_directory_prefix() {
        let fixture = Fixture::new();
        fixture.write("readme.md", "hello\n");
        let root = fixture.commit_all("root");
        fixture.write("src/app.rs", "fn main() {}\n");
        fixture.write("docs/guide.md", "guide\n");
        let src = fixture.commit_all("add src");
        fixture.write("docs/guide.md", "guide v2\n");
        let docs = fixture.commit_all("touch docs");
        let read = fixture.cli();
        let ids = [&root, &src, &docs]
            .iter()
            .map(|id| Oid::from_hex(id.trim()).expect("oid"))
            .collect::<Vec<_>>();

        let report = read
            .commits_touch_paths(&ids, &[RepoPath::new("src").expect("path")])
            .expect("probe");
        assert!(report.is_complete_for(&ids), "engine answered every id");
        // The root commit only added readme.md, `docs/guide.md` never touched src.
        assert_eq!(report.answers[&ids[0]], PathTouch::No);
        assert_eq!(report.answers[&ids[1]], PathTouch::Yes);
        assert_eq!(report.answers[&ids[2]], PathTouch::No);

        // A file path selects that file alone; the root commit added exactly it.
        let report = read
            .commits_touch_paths(&ids, &[RepoPath::new("readme.md").expect("path")])
            .expect("probe");
        assert_eq!(report.answers[&ids[0]], PathTouch::Yes);
        assert_eq!(report.answers[&ids[1]], PathTouch::No);
    }

    #[test]
    fn path_touch_probe_compares_against_first_parent_only() {
        let fixture = Fixture::new();
        fixture.write("base.txt", "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("side.txt", "side\n");
        fixture.commit_all("side work");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("main.txt", "main\n");
        fixture.commit_all("main work");
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        let merge = Oid::from_hex(&fixture.git(&["rev-parse", "HEAD"])).expect("oid");
        let read = fixture.cli();

        // Same definition the details pane uses: a merge "touches" what it brought
        // in relative to its first parent, which is exactly what opening the row
        // will show.
        let report = read
            .commits_touch_paths(&[merge], &[RepoPath::new("side.txt").expect("path")])
            .expect("probe");
        assert_eq!(report.answers[&merge], PathTouch::Yes);
    }

    #[test]
    fn path_touch_probe_treats_wildcards_as_literal_characters() {
        let fixture = Fixture::new();
        // `star.txt` would match the pattern `star*.txt` under git's default
        // pathspec handling; `:(literal)` is what keeps the CLI lane agreeing with
        // the native engine's byte-wise prefix match.
        fixture.write("star.txt", "one\n");
        let added = fixture.commit_all("add star.txt");
        fixture.write("star-more.txt", "two\n");
        let more = fixture.commit_all("add star-more.txt");
        let read = fixture.cli();
        let ids = [&added, &more]
            .iter()
            .map(|id| Oid::from_hex(id.trim()).expect("oid"))
            .collect::<Vec<_>>();

        let report = read
            .commits_touch_paths(&ids, &[RepoPath::new("star*.txt").expect("path")])
            .expect("probe");
        assert_eq!(report.answers[&ids[0]], PathTouch::No);
        assert_eq!(report.answers[&ids[1]], PathTouch::No);

        // The literal spellings still match, so nothing about the prefix is
        // disabled wholesale.
        let report = read
            .commits_touch_paths(&ids, &[RepoPath::new("star.txt").expect("path")])
            .expect("probe");
        assert_eq!(report.answers[&ids[0]], PathTouch::Yes);
    }

    #[test]
    fn path_touch_probe_matches_either_spelling_of_a_rename() {
        let fixture = Fixture::new();
        fixture.write("src/old.rs", "content\n");
        fixture.commit_all("add old");
        fixture.git(&["mv", "src/old.rs", "src/new.rs"]);
        let renamed = fixture.commit_all("rename");
        let renamed = Oid::from_hex(renamed.trim()).expect("oid");
        let read = fixture.cli();

        for spelling in ["src/old.rs", "src/new.rs"] {
            let report = read
                .commits_touch_paths(&[renamed], &[RepoPath::new(spelling).expect("path")])
                .expect("probe");
            assert_eq!(
                report.answers[&renamed],
                PathTouch::Yes,
                "{spelling} must match a rename commit"
            );
        }
    }

    #[test]
    fn path_touch_probe_reports_unknown_for_unreachable_objects() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let real = Oid::from_hex(&fixture.commit_all("real")).expect("oid");
        // An id the object database does not know: git aborts the whole `--no-walk`
        // batch, so every id degrades rather than the page failing.
        let ghost = Oid::from_hex(&"f".repeat(40)).expect("oid");
        let read = fixture.cli();

        let report = read
            .commits_touch_paths(&[real, ghost], &[RepoPath::new("a.txt").expect("path")])
            .expect("probe");
        assert!(!report.is_complete_for(&[real, ghost]));
        assert_eq!(report.answers[&real], PathTouch::Unknown);
        assert_eq!(report.answers[&ghost], PathTouch::Unknown);
    }

    #[test]
    fn path_touch_probe_without_paths_or_ids_is_not_a_vacuous_yes() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let id = Oid::from_hex(&fixture.commit_all("real")).expect("oid");
        let read = fixture.cli();

        assert!(read
            .commits_touch_paths(&[], &[RepoPath::new("a.txt").expect("path")])
            .expect("probe")
            .answers
            .is_empty());
        let report = read.commits_touch_paths(&[id], &[]).expect("probe");
        assert_eq!(report.answers[&id], PathTouch::No);
    }

    #[test]
    fn path_touch_records_seed_no_and_promote_only_emitted_commits() {
        let first = Oid::from_bytes([1; crate::domain::ids::OID_LEN]);
        let second = Oid::from_bytes([2; crate::domain::ids::OID_LEN]);
        let ids = [first, second];
        // Measured layout: the matched commit's id, `%x1e`, NUL, then one
        // `\n`-prefixed path token per matching change; a commit that matched is
        // absent entirely.
        let mut stdout = Vec::new();
        stdout.extend_from_slice(first.to_hex().as_bytes());
        stdout.push(0x1e);
        stdout.push(0);
        stdout.extend_from_slice(b"\nsrc/p1.txt");
        stdout.push(0);
        stdout.extend_from_slice(b"docs/p2.md");
        stdout.push(0);

        let report = parse_path_touch_records(&stdout, &ids);
        assert_eq!(report.answers[&first], PathTouch::Yes);
        assert_eq!(report.answers[&second], PathTouch::No);
        assert!(report.is_complete_for(&ids));

        // A terminator that is not an object id means the stream does not match the
        // contract; nothing in it can be trusted.
        let report = parse_path_touch_records(b"not-an-id\x1e\0\nsrc/a.txt\0", &ids);
        assert_eq!(report.answers[&first], PathTouch::Unknown);
        assert_eq!(report.answers[&second], PathTouch::Unknown);
    }
    /// The record grammar of `cat-file --batch-check -Z` exactly as git
    /// 2.56.0.windows.2 printed it (`.tmp/blobcap-probe/probe3.out`): present
    /// records are `<oid> <kind> <size>`, absent ones echo the spec plus
    /// `missing` — and the echo is the dangerous input, because a spec's path
    /// can contain spaces while the trailing tokens never can.
    #[test]
    fn batch_check_records_parse_as_measured() {
        let oid_hex = "a".repeat(40);
        let blob = format!("{oid_hex} blob 5");
        assert!(matches!(
            parse_batch_check(blob.as_bytes()),
            BatchCheck::Blob { size: 5 }
        ));
        assert!(matches!(
            parse_batch_check(format!("{oid_hex} tree 0").as_bytes()),
            BatchCheck::NotBlob
        ));
        assert!(matches!(
            parse_batch_check(format!("{oid_hex} tree 37").as_bytes()),
            BatchCheck::NotBlob
        ));
        assert!(matches!(
            parse_batch_check(format!("{oid_hex} commit 178").as_bytes()),
            BatchCheck::NotBlob
        ));
        // The three measured `missing` inputs (absent path, unknown oid, unknown
        // rev name) all echo the spec; a space inside the path must not move the
        // record out of the Missing arm.
        assert_eq!(
            parse_batch_check(b"HEAD:nope.txt missing".as_slice()),
            BatchCheck::Missing
        );
        assert_eq!(
            parse_batch_check(b"nosuchrev_xyz:a.txt missing".as_slice()),
            BatchCheck::Missing
        );
        assert_eq!(
            parse_batch_check(b"HEAD:my file.txt missing".as_slice()),
            BatchCheck::Missing
        );
        // Anything else cannot be trusted, including an empty record and a size
        // that is not digits.
        assert_eq!(parse_batch_check(b""), BatchCheck::Garbage);
        assert_eq!(parse_batch_check(b"only-one-token"), BatchCheck::Garbage);
        assert_eq!(parse_batch_check(b"abc weirdtoken 5x"), BatchCheck::Garbage);
        assert_eq!(
            parse_batch_check(format!("{oid_hex} blob notanumber").as_bytes()),
            BatchCheck::Garbage
        );
        assert_eq!(parse_batch_check(b"ab\xff cd 12"), BatchCheck::Garbage);
    }

    #[test]
    fn diff_content_reads_head_and_worktree_sides() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "old\n");
        let first = fixture.commit_all("base");
        let read = fixture.cli();
        let path = RepoPath::new("a.txt").expect("path");

        fixture.write("a.txt", "new\n");
        let pair = read.diff_content(&path, None, None).expect("pair");
        assert_eq!(pair.base.as_bytes(), Some(b"old\n".as_slice()));
        assert_eq!(pair.worktree.as_bytes(), Some(b"new\n".as_slice()));

        let first_oid = Oid::from_hex(&first).expect("oid");
        assert_eq!(
            read.read_blob_at(&path, first_oid).expect("blob"),
            BlobBytes::Bytes(b"old\n".to_vec())
        );
        // Absence and directories are the two `Absent` arms, identical to the
        // gix lane (read-lane parity under `read_with_fallback`): the probe's
        // `missing`/`tree` records, not the old `git show` stderr sniffing.
        let absent = RepoPath::new("never-existed.txt").expect("path");
        assert_eq!(
            read.read_blob_at(&absent, first_oid).expect("blob"),
            BlobBytes::Absent
        );
        fixture.write("sub/c.txt", "nested\n");
        fixture.write("empty.txt", "");
        let with_dir = Oid::from_hex(&fixture.commit_all("dir")).expect("oid");
        let dir = RepoPath::new("sub").expect("path");
        assert_eq!(
            read.read_blob_at(&dir, with_dir).expect("blob"),
            BlobBytes::Absent
        );
        // Empty file is `Bytes(vec![])`, never `Absent` (D60 ④).
        assert_eq!(
            read.read_blob_at(&RepoPath::new("empty.txt").expect("path"), with_dir)
                .expect("blob"),
            BlobBytes::Bytes(Vec::new())
        );

        fixture.remove("a.txt");
        let pair = read.diff_content(&path, None, None).expect("pair");
        assert_eq!(pair.worktree, BlobBytes::Absent);

        let untracked = RepoPath::new("fresh.txt").expect("path");
        let pair = read.diff_content(&untracked, None, None).expect("pair");
        assert_eq!(pair.base, BlobBytes::Absent);
        assert_eq!(pair.worktree, BlobBytes::Absent);
    }

    #[test]
    fn upstream_and_divergence_track_the_remote() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        let remote = bare_remote(fixture.path());
        let remote_url = remote.to_str().expect("utf8 path");
        fixture.git(&["remote", "add", "origin", remote_url]);
        fixture.git(&["push", "-q", "-u", "origin", "main"]);

        let read = fixture.cli();
        let upstream = read
            .upstream_of_branch("main")
            .expect("upstream")
            .expect("configured");
        assert_eq!(upstream.remote, "origin");
        assert_eq!(upstream.branch, "main");
        assert_eq!(upstream.remote_ref, "refs/remotes/origin/main");
        assert!(read.upstream_of_branch("missing").expect("none").is_none());

        let equal = read
            .divergence_of(
                Oid::from_hex(&fixture.git(&["rev-parse", "main"])).expect("oid"),
                Oid::from_hex(&fixture.git(&["rev-parse", "origin/main"])).expect("oid"),
            )
            .expect("divergence");
        assert_eq!(equal, Divergence::default());

        // One local and one remote-only commit: ahead 1 / behind 1.
        let other = fixture.path().join("other");
        run_git(
            fixture.path(),
            &["clone", "-q", remote_url, other.to_str().expect("utf8")],
        );
        run_git(&other, &["config", "user.name", "Bob"]);
        run_git(&other, &["config", "user.email", "bob@example.com"]);
        std::fs::write(other.join("remote.txt"), "remote\n").expect("write");
        run_git(&other, &["add", "-A"]);
        run_git(&other, &["commit", "-q", "-m", "remote work"]);
        run_git(&other, &["push", "-q", "origin", "main"]);

        fixture.write("local.txt", "local\n");
        fixture.commit_all("local work");
        fixture.git(&["fetch", "-q", "origin"]);

        let local = Oid::from_hex(&fixture.git(&["rev-parse", "main"])).expect("oid");
        let remote_tip = Oid::from_hex(&fixture.git(&["rev-parse", "origin/main"])).expect("oid");
        assert_eq!(
            read.divergence_of(local, remote_tip).expect("divergence"),
            Divergence {
                ahead: 1,
                behind: 1
            }
        );
    }

    #[test]
    fn push_without_upstream_returns_hint_without_pushing() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        let remote = bare_remote(fixture.path());
        fixture.git(&[
            "remote",
            "add",
            "origin",
            remote.to_str().expect("utf8 path"),
        ]);

        let mut sync = fixture.sync();
        let report = sync.push("main", None, false).expect("push hint");
        assert_eq!(
            report.outcome,
            PushOutcome::NoUpstream {
                remote: Some("origin".to_string()),
                branch: "main".to_string()
            }
        );
        assert!(report.upstream.is_none());
        assert!(!remote.join("refs/heads/main").exists());

        let report = sync.push("main", None, true).expect("push -u");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        let upstream = report.upstream.expect("upstream after -u");
        assert_eq!(upstream.remote, "origin");
        assert_eq!(upstream.remote_ref, "refs/remotes/origin/main");
        assert!(remote.join("refs/heads/main").exists());

        // Second push reuses the configured upstream without -u.
        let report = sync.push("main", None, false).expect("push");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        assert!(report.upstream.is_some());
    }

    #[test]
    fn push_rejected_is_classified() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        let remote = bare_remote(fixture.path());
        let remote_url = remote.to_str().expect("utf8 path");
        fixture.git(&["remote", "add", "origin", remote_url]);
        fixture.git(&["push", "-q", "-u", "origin", "main"]);

        let other = fixture.path().join("other");
        run_git(
            fixture.path(),
            &["clone", "-q", remote_url, other.to_str().expect("utf8")],
        );
        run_git(&other, &["config", "user.name", "Bob"]);
        run_git(&other, &["config", "user.email", "bob@example.com"]);
        std::fs::write(other.join("remote.txt"), "remote\n").expect("write");
        run_git(&other, &["add", "-A"]);
        run_git(&other, &["commit", "-q", "-m", "remote work"]);
        run_git(&other, &["push", "-q", "origin", "main"]);

        fixture.write("local.txt", "local\n");
        fixture.commit_all("local work");

        let mut sync = fixture.sync();
        let error = sync.push("main", None, false).expect_err("rejected");
        assert_eq!(error.code, "E_PUSH_REJECTED");
        assert_eq!(error.message_key, "push.rejected");
    }

    #[test]
    fn pull_worktree_refusals_keep_their_own_code_and_sentence() {
        // The lane's half of the split: the state and the code come from the ladder,
        // the sentence is minted here. Pinned on the corpus bytes (`s4_pull_local_
        // blocked` rc 1, `s3_untracked_merge` rc 2, `s4_detach_pull` rc 1) so a
        // regression to the old catch-all — which answered all three with
        // `E_PULL_FAILED`/「更新失败」 and no recovery — fails loudly, and so a
        // future "just use `Diagnosis::message_key`" simplification fails too, which
        // would print 「目标分支」 inside a flow that switches no branch.
        let local = "error: Your local changes to the following files would be overwritten by merge:\n\ta.txt\nPlease commit your changes or stash them before you merge.\nAborting\n";
        let error = classify_pull_error(local, Some(1));
        assert_eq!(error.code, crate::ports::E_CHECKOUT_BLOCKED);
        assert_eq!(error.message_key, "pull.blocked.local_changes");
        assert_eq!(error.recovery, Some(Recovery::StashThenRetry));

        let untracked = "error: The following untracked working tree files would be overwritten by merge:\n\ts3-only.txt\nPlease move or remove them before you merge.\nAborting\nMerge with strategy ort failed.\n";
        let error = classify_pull_error(untracked, Some(2));
        assert_eq!(error.code, crate::ports::E_UNTRACKED_BLOCKED);
        assert_eq!(error.message_key, "pull.blocked.untracked");
        assert_eq!(
            error.recovery,
            Some(Recovery::DiscardUntrackedAndRetry),
            "the only honest action for an untracked collision is destructive, and the dialog reads that flag to confirm it"
        );

        let detached = "You are not currently on a branch.\nPlease specify which branch you want to merge with.\nSee git-pull(1) for details.\n\n    git pull <remote> <branch>\n";
        let error = classify_pull_error(detached, Some(1));
        assert_eq!(error.code, crate::ports::E_DETACHED_HEAD);
        assert_eq!(
            error.message_key, "pull.no_current_branch",
            "the same sentence `pull_reset` mints for the same state"
        );
        assert_eq!(error.recovery, Some(Recovery::NoSafeAction));

        // The two cases that must NOT be re-routed: the login prompt is chosen from
        // this lane's markers, and a conflict stop belongs to the conflict surface.
        let auth = classify_pull_error(
            "fatal: Authentication failed for 'https://example.invalid/repo.git/'\n",
            Some(128),
        );
        assert_eq!(auth.code, crate::ports::E_PULL_AUTH);
        assert_eq!(auth.message_key, "pull.auth_failed");

        let unmerged = classify_pull_error("error: Pulling is not possible because you have unmerged files.\nfatal: Exiting because of an unresolved conflict.\n", Some(128));
        assert_eq!(unmerged.code, crate::ports::E_PULL_FAILED);
        assert_eq!(unmerged.message_key, "pull.failed");
        assert_eq!(unmerged.recovery, None);
    }

    #[test]
    fn credential_helper_failures_bypass_the_auth_codes_on_every_sync_verb() {
        // Measured in `.tmp/helperprobe169`: every broken-helper block closes with
        // `fatal: could not read Username …: terminal prompts disabled`, which
        // `AUTH_MARKERS` reads as a refused credential. Before this, the sync lane
        // minted `E_*_AUTH`/`*.auth_failed` and the UI opened the login dialog —
        // whose save path runs through the same helper that never started.
        let close = "fatal: could not read Username for 'https://example.invalid': terminal prompts disabled\n";
        let shapes = [
            format!("git: 'credential-nonexistent-thing' is not a git command. See 'git --help'.\n{close}"),
            format!("f get: line 1: f: command not found\n{close}"),
            format!("C:/nonexistent/helper.exe get: line 1: C:/nonexistent/helper.exe: No such file or directory\n{close}"),
            format!("warning: invalid credential line: hi get\n{close}"),
            format!("sh (47864) C:\\Program Files\\Git\\usr\\bin\\sh.exe: *** fatal error - NtCreateDirectoryObject(\\BaseNamedObjects\\msys-2.0S5-1888ae32e00d56aa): 0xC0000022\n{close}"),
        ];
        for stderr in &shapes {
            let errors = [
                classify_push_error(stderr),
                classify_fetch_error(stderr, Some(128)),
                classify_pull_error(stderr, Some(128)),
                classify_clone_error(stderr, Some(128)),
            ];
            for error in &errors {
                assert_eq!(
                    error.code,
                    crate::ports::E_CREDENTIAL_HELPER_FAILED,
                    "for {stderr:?}"
                );
                assert_eq!(error.message_key, "error.credential_helper_failed");
                // Not the login dialog's recovery, and no retry: the recognised
                // no-safe-action state (the UI keeps the toast, opens no modal).
                assert_eq!(error.recovery, Some(Recovery::NoSafeAction));
                // The raw scrubbed stderr still rides along for 「显示详情」.
                assert!(error
                    .context
                    .as_deref()
                    .unwrap_or_default()
                    .contains("could not read Username"));
            }
        }
        // The auth recovery itself must not attach for these blocks.
        assert_eq!(sync_recovery(&shapes[0].to_lowercase()), None);

        // The MSYS fatal line alone is not enough: at low integrity (this repo
        // directory once carried a Low label, making every Rust test process
        // low-IL) sh.exe dies for any spawn, including git's own receive-pack,
        // whose block is the identical fatal line followed by `Could not read
        // from remote repository` with no credential step. That block must stay
        // a plain push failure — never `E_CREDENTIAL_HELPER_FAILED` and never
        // `E_PUSH_AUTH` (it has no auth marker at all).
        let receive_pack = "      0 [main] sh (54340) C:\\Program Files\\Git\\usr\\bin\\sh.exe: *** fatal error - NtCreateDirectoryObject(\\BaseNamedObjects\\msys-2.0S5-1888ae32e00d56aa): 0xC0000022\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        assert!(!errorscan::credential_helper_failure(
            &receive_pack.to_lowercase()
        ));
        let plain = classify_push_error(receive_pack);
        assert_eq!(plain.code, "E_PUSH_FAILED");
        assert_eq!(plain.message_key, "push.failed");
        assert_eq!(plain.recovery, None);

        // Negative controls: genuine credential refusals keep `E_*_AUTH` and the
        // login-dialog recovery on every verb.
        let authfail =
            "remote: nope\nfatal: Authentication failed for 'https://example.invalid/x.git/'\n";
        let notty = "Cloning into 's1_c3'...\nbash: line 1: /dev/tty: No such device or address\nerror: failed to execute prompt script (exit code 1)\nfatal: could not read Username for 'https://127.0.0.1:18443': No such file or directory\n";
        let noprompt = "fatal: could not read Username for 'https://example.invalid': terminal prompts disabled\n";
        for stderr in [authfail, notty, noprompt] {
            let errors = [
                classify_push_error(stderr),
                classify_fetch_error(stderr, Some(128)),
                classify_pull_error(stderr, Some(128)),
                classify_clone_error(stderr, Some(128)),
            ];
            for error in &errors {
                assert!(
                    error.code.ends_with("_AUTH"),
                    "for {stderr:?}: {}",
                    error.code
                );
                assert!(error.message_key.ends_with(".auth_failed"));
                assert_eq!(error.recovery, Some(Recovery::RetryWithAuthentication));
            }
        }
    }

    #[test]
    fn push_to_unreachable_remote_is_a_plain_failure() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        let mut sync = fixture.sync();
        let error = sync
            .push("main", Some("does-not-exist.git"), true)
            .expect_err("failure");
        assert_eq!(error.code, "E_PUSH_FAILED");
        assert_eq!(error.message_key, "push.failed");
        assert!(sync.upstream_of("main").expect("upstream").is_none());
    }

    /// Fixture plus a bare remote outside the worktree, so a later `git add -A`
    /// cannot pick the remote directory up as an embedded repository.
    struct SyncFixture {
        fixture: Fixture,
        _remote_dir: TempDir,
        remote: PathBuf,
    }

    impl SyncFixture {
        fn new() -> Self {
            let fixture = Fixture::new();
            fixture.write("a.txt", "base\n");
            fixture.commit_all("base");
            let remote_dir = tempfile::tempdir().expect("tempdir");
            let remote = bare_remote(remote_dir.path());
            fixture.git(&[
                "remote",
                "add",
                "origin",
                remote.to_str().expect("utf8 path"),
            ]);
            fixture.git(&["push", "-q", "-u", "origin", "main"]);
            Self {
                fixture,
                _remote_dir: remote_dir,
                remote,
            }
        }

        fn url(&self) -> String {
            self.remote.to_str().expect("utf8 path").to_string()
        }
    }

    fn clone_remote(url: &str, dir: &Path) -> PathBuf {
        let path = dir.join("clone");
        // `-c core.autocrlf=false` makes the initial checkout LF so a later
        // `git add` does not restage every file with rewritten line endings.
        run_git(
            dir,
            &[
                "-c",
                "core.autocrlf=false",
                "clone",
                "-q",
                url,
                path.to_str().expect("utf8 path"),
            ],
        );
        run_git(&path, &["config", "user.name", "Bob"]);
        run_git(&path, &["config", "user.email", "bob@example.com"]);
        run_git(&path, &["config", "core.autocrlf", "false"]);
        path
    }

    fn commit_and_push(dir: &Path, file: &str, content: &str, message: &str) {
        std::fs::write(dir.join(file), content).expect("write second clone file");
        // Only the intended file is staged; the checkout may differ in line
        // endings from the index, and restaging it would rewrite history.
        run_git(dir, &["add", "--", file]);
        run_git(dir, &["commit", "-q", "-m", message]);
        run_git(dir, &["push", "-q", "origin", "main"]);
    }

    /// `side` and `main` both rewrite the first line of `a.txt`.
    fn diverge_with_conflict(fixture: &Fixture) {
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("a.txt", "side\n");
        fixture.commit_all("side work");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("a.txt", "main\n");
        fixture.commit_all("main work");
    }

    #[test]
    fn fetch_updates_remote_tracking_refs() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        let remote_head = run_git(&other, &["rev-parse", "HEAD"]);

        let mut sync = fixture.fixture.sync();
        sync.fetch(Some("origin")).expect("fetch");
        assert_eq!(
            fixture.fixture.git(&["rev-parse", "origin/main"]),
            remote_head
        );

        // `fetch_all` reconciles every remote; a second round is a no-op here.
        sync.fetch_all(None).expect("fetch all");
        assert_eq!(
            fixture.fixture.git(&["rev-parse", "origin/main"]),
            remote_head
        );

        let error = sync.fetch(Some("missing")).expect_err("unknown remote");
        assert_eq!(error.code, "E_FETCH_FAILED");
        assert_eq!(error.message_key, "fetch.failed");
    }

    #[test]
    fn pull_merge_fast_forwards_the_tracking_branch() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");

        let mut sync = fixture.fixture.sync();
        sync.pull(PullOptions::default(), None, None).expect("pull");
        assert_eq!(
            fixture.fixture.git(&["rev-parse", "HEAD"]),
            run_git(&other, &["rev-parse", "HEAD"])
        );
        assert_eq!(
            std::fs::read_to_string(fixture.fixture.path().join("remote.txt")).expect("read"),
            "remote\n"
        );

        // A branch named without a remote must not be read as a remote name.
        sync.pull(PullOptions::default(), None, Some("main"))
            .expect("pull branch on the configured remote");
    }

    /// The ref a run names must resolve to the commit it integrated, for every shape the
    /// app actually sends. This is the whole payload of [`GitSync::pull`]: the Log strip of
    /// DESIGN.md 2.10.1 counts `head_before..this ref`, so a ref that resolves to anything
    /// else prints a wrong number rather than a missing one.
    fn assert_tip_ref_resolves_to(fixture: &Fixture, tip: Option<String>, expected: &str) {
        let tip = tip.expect("a successful pull names what it integrated");
        assert_eq!(
            fixture.git(&["rev-parse", "--verify", tip.as_str()]),
            expected,
            "{tip} is not the integrated commit"
        );
    }

    #[test]
    fn a_bare_pull_names_the_upstream_tracking_ref_it_merged() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        let remote_tip = run_git(&other, &["rev-parse", "HEAD"]);

        let mut sync = fixture.fixture.sync();
        // No remote and no branch — the shape `git pull` itself answers, so the ref cannot
        // be built from argv and has to come from `branch.<head>.merge`.
        let tip = sync
            .pull(PullOptions::default(), None, None)
            .expect("pull")
            .expect("a tracking ref");
        assert_eq!(tip, "refs/remotes/origin/main");
        assert_tip_ref_resolves_to(&fixture.fixture, Some(tip), &remote_tip);
    }

    #[test]
    fn a_named_pull_names_the_ref_git_was_handed() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        let remote_tip = run_git(&other, &["rev-parse", "HEAD"]);

        let mut sync = fixture.fixture.sync();
        let tip = sync
            .pull(PullOptions::default(), Some("origin"), Some("main"))
            .expect("pull")
            .expect("a tracking ref");
        assert_eq!(tip, "refs/remotes/origin/main");
        assert_tip_ref_resolves_to(&fixture.fixture, Some(tip), &remote_tip);
    }

    #[test]
    fn a_squash_pull_names_the_tip_even_though_head_stayed_put() {
        // The leg that makes the ref *necessary*: `--squash` leaves HEAD where it was, so
        // HEAD-after-minus-HEAD-before is empty while two commits really did arrive. Naming
        // the ref rather than reading HEAD back is what lets :387 count them.
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        let remote_tip = run_git(&other, &["rev-parse", "HEAD"]);
        let before = fixture.fixture.git(&["rev-parse", "HEAD"]);

        let mut sync = fixture.fixture.sync();
        let tip = sync
            .pull(
                PullOptions {
                    squash: true,
                    ..Default::default()
                },
                None,
                None,
            )
            .expect("squash pull")
            .expect("a tracking ref");
        assert_eq!(
            fixture.fixture.git(&["rev-parse", "HEAD"]),
            before,
            "the fixture stops meaning anything if HEAD moves"
        );
        assert_tip_ref_resolves_to(&fixture.fixture, Some(tip), &remote_tip);
    }

    #[test]
    fn a_reset_pull_names_the_ref_it_reset_to() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        let remote_tip = run_git(&other, &["rev-parse", "HEAD"]);

        let mut sync = fixture.fixture.sync();
        let tip = sync
            .pull(
                PullOptions {
                    strategy: PullStrategy::Reset,
                    ..Default::default()
                },
                None,
                None,
            )
            .expect("reset pull")
            .expect("a tracking ref");
        assert_eq!(tip, "refs/remotes/origin/main");
        // Equal to HEAD after the run by construction — `reset --hard` targeted this ref,
        // so the two can only disagree if the lane names something it did not use.
        assert_tip_ref_resolves_to(&fixture.fixture, Some(tip), &remote_tip);
        assert_eq!(fixture.fixture.git(&["rev-parse", "HEAD"]), remote_tip);
    }

    #[test]
    fn a_pull_that_stops_on_a_conflict_still_names_the_tip_that_arrived() {
        // A conflicted run is an `Ok` with a stop, and DESIGN.md 2.10.1 counts the merged half
        // of it — so the ref has to survive this leg too, or the 「自动合并 3，冲突 2」
        // summary loses the range 「查看」 opens.
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "a.txt", "remote\n", "remote work");
        let remote_tip = run_git(&other, &["rev-parse", "HEAD"]);
        fixture.fixture.write("a.txt", "local\n");
        fixture.fixture.commit_all("local work");

        let mut sync = fixture.fixture.sync();
        let tip = sync
            .pull(PullOptions::default(), None, None)
            .expect("a conflict stop is a normal outcome")
            .expect("the tip arrived even though the merge stopped");
        assert_tip_ref_resolves_to(&fixture.fixture, Some(tip), &remote_tip);
    }

    #[test]
    fn pull_conflict_stop_returns_ok_and_flags_the_state() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "a.txt", "remote\n", "remote work");

        fixture.fixture.write("a.txt", "local\n");
        fixture.fixture.commit_all("local work");

        let mut sync = fixture.fixture.sync();
        sync.pull(PullOptions::default(), None, None)
            .expect("a conflict stop is a normal outcome");

        let flags = fixture.fixture.cli().operation_flags().expect("flags");
        assert!(flags.merge_head);
        assert!(flags.unmerged_paths);
        assert_eq!(flags.detect(), GitOpState::ConflictBlocked);
        // The stop has to be a *merge* stop. `ConflictBlocked` is the same value
        // for both lanes (`detect` checks the rebase dirs first), so without this
        // the test also passes when git silently rebases instead — which is
        // exactly what a bare `git pull` did for a user with `pull.rebase` set.
        assert!(!flags.rebase_merge && !flags.rebase_apply);
    }

    #[test]
    fn merge_pull_merges_even_when_the_user_configured_rebase_or_ff_only() {
        // The defect this pins: the merge lane emitted no strategy flag at all,
        // so `PullStrategy::Merge` meant "whatever the user's config says".
        // Measured on git 2.56.0.windows.2 (`.tmp/pull-strat/probe5.log`):
        // `pull.rebase=true` turned the same call into a rebase, and
        // `pull.ff=only` into `fatal: Not possible to fast-forward, aborting.`
        // Both are wrong answers to a dialog that said "Merge".
        for (key, value) in [("pull.rebase", "true"), ("pull.ff", "only")] {
            let fixture = SyncFixture::new();
            let outside = tempfile::tempdir().expect("tempdir");
            let other = clone_remote(&fixture.url(), outside.path());
            commit_and_push(&other, "remote.txt", "remote\n", "remote work");

            // Divergence on a *different* file: mergeable, so a strategy that
            // actually merges cannot fail for content reasons.
            fixture.fixture.write("local.txt", "local\n");
            fixture.fixture.commit_all("local work");

            fixture.fixture.git(&["config", "--local", key, value]);
            let local_tip = fixture.fixture.git(&["rev-parse", "HEAD"]);

            let mut sync = fixture.fixture.sync();
            sync.pull(PullOptions::default(), None, None)
                .unwrap_or_else(|error| {
                    panic!("{key}={value} must not change the strategy: {error:?}")
                });

            let flags = fixture.fixture.cli().operation_flags().expect("flags");
            assert!(
                !flags.rebase_merge && !flags.rebase_apply,
                "{key}={value} left a rebase in progress"
            );
            // A merge commit whose second parent is the fetched tip: the strategy
            // answered, the local commit survived, and the remote work landed.
            assert_eq!(
                fixture.fixture.git(&["rev-parse", "HEAD^2"]),
                fixture.fixture.git(&["rev-parse", "origin/main"]),
                "{key}={value} did not merge the fetched tip"
            );
            assert!(fixture
                .fixture
                .git(&["merge-base", "--is-ancestor", &local_tip, "HEAD"])
                .is_empty());
            assert!(fixture.fixture.path().join("remote.txt").exists());
        }
    }

    #[test]
    fn merge_pull_ff_only_flag_survives_an_ambient_rebase_config() {
        // `--ff-only` is a *strategy* answer, so failing to fast-forward is the
        // user's chosen outcome, not the config's. With `pull.rebase=true` the
        // old flag set would have quietly rebased here instead of refusing.
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        fixture.fixture.write("local.txt", "local\n");
        fixture.fixture.commit_all("local work");
        fixture
            .fixture
            .git(&["config", "--local", "pull.rebase", "true"]);
        let before = fixture.fixture.git(&["rev-parse", "HEAD"]);

        let mut sync = fixture.fixture.sync();
        let error = sync
            .pull(
                PullOptions {
                    ff_only: true,
                    ..Default::default()
                },
                None,
                None,
            )
            .expect_err("a divergent branch cannot fast-forward");
        assert_eq!(error.code, crate::ports::E_PULL_FAILED);
        assert!(
            error
                .context
                .as_deref()
                .is_some_and(|text| text.contains("Not possible to fast-forward")),
            "the refusal must stay git's own: {error:?}"
        );
        let flags = fixture.fixture.cli().operation_flags().expect("flags");
        assert!(!flags.rebase_merge && !flags.rebase_apply);
        assert_eq!(fixture.fixture.git(&["rev-parse", "HEAD"]), before);
    }

    #[test]
    fn pull_squash_leaves_the_merge_staged_and_untouched_by_config() {
        // Squash is the one merge mode that must *not* move the branch: measured
        // (`.tmp/pull-strat/probe7.log`) that `--ff --squash --no-rebase` leaves
        // the tip where it was with the incoming file staged, under every ambient
        // config including `pull.ff=never` — which is a config-only no-ff, and the
        // explicit `--ff` is what makes git accept the pair.
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        fixture
            .fixture
            .git(&["config", "--local", "pull.ff", "never"]);
        let before = fixture.fixture.git(&["rev-parse", "HEAD"]);

        let mut sync = fixture.fixture.sync();
        sync.pull(
            PullOptions {
                squash: true,
                ..Default::default()
            },
            None,
            None,
        )
        .expect("squash pull");

        assert_eq!(fixture.fixture.git(&["rev-parse", "HEAD"]), before);
        let flags = fixture.fixture.cli().operation_flags().expect("flags");
        assert!(!flags.merge_head, "squash stops before the merge commit");
        assert!(!flags.rebase_merge && !flags.rebase_apply);
        let staged = fixture.fixture.git(&["diff", "--cached", "--name-only"]);
        assert_eq!(staged, "remote.txt");
    }

    #[test]
    fn pull_rejects_squash_together_with_no_ff() {
        // git refuses the pair itself — `fatal: options '--squash' and
        // '--no-ff.' cannot be used together` (`.tmp/pull-strat/probe5.log`) — so
        // the engine refuses it as an invalid option set instead of forwarding a
        // usage error the dialog could have disabled.
        let fixture = SyncFixture::new();
        let mut sync = fixture.fixture.sync();
        let error = sync
            .pull(
                PullOptions {
                    no_ff: true,
                    squash: true,
                    ..Default::default()
                },
                None,
                None,
            )
            .expect_err("invalid combination");
        assert_eq!(error.code, "E_INVALID_ARGS");
        assert_eq!(error.message_key, "pull.invalid_options");
    }

    #[test]
    fn pull_reset_moves_the_branch_to_the_remote() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");

        fixture.fixture.write("a.txt", "local\n");
        fixture.fixture.commit_all("local work");

        let mut sync = fixture.fixture.sync();
        let options = PullOptions {
            strategy: PullStrategy::Reset,
            ..Default::default()
        };
        sync.pull(options, None, None).expect("reset pull");
        assert_eq!(
            fixture.fixture.git(&["rev-parse", "HEAD"]),
            run_git(&other, &["rev-parse", "HEAD"])
        );
        // The local commit is discarded and the fetched file appears.
        assert_eq!(
            std::fs::read_to_string(fixture.fixture.path().join("a.txt")).expect("read"),
            "base\n"
        );
        assert!(fixture.fixture.path().join("remote.txt").exists());

        let error = sync
            .pull(
                PullOptions {
                    ff_only: true,
                    no_ff: true,
                    ..Default::default()
                },
                None,
                None,
            )
            .expect_err("invalid combination");
        assert_eq!(error.code, "E_INVALID_ARGS");
        assert_eq!(error.message_key, "pull.invalid_options");
    }

    /// The marker every hook installed by [`install_pull_hooks`] appends.
    ///
    /// Lives inside `.git` rather than in the worktree for one reason: the hook script then
    /// contains **no filesystem path at all**, so there is no Windows-vs-POSIX path spelling to
    /// get wrong inside a file that msys `sh` parses. The destination is resolved at run time by
    /// the hook itself (see the script) and read back here through [`Fixture::git_dir`].
    const HOOK_MARKER: &str = "HOOK_FIRED";

    /// Installs a marker-writing hook for every verb the two pull arms are known to fire.
    ///
    /// The roster is exactly the union measured in `.tmp/pullhooks-1212/out.log`: the merge arm
    /// (P1) reports pre-merge-commit, prepare-commit-msg, commit-msg and post-merge; the rebase
    /// arm (P4) reports pre-rebase, post-checkout, prepare-commit-msg, post-commit and
    /// post-rewrite. Installing the whole union is what lets one assertion distinguish *which*
    /// arm ran from *whether* hooks ran — a merge must show `post-merge` and never `post-rewrite`,
    /// a rebase the other way round.
    ///
    /// Two things about the script are measured, not assumed
    /// (`.tmp/hookexec-1212/out7.log`–`out12.log`):
    ///
    /// - `GIT_DIR` is **unset** for these hooks, so `$GIT_DIR/…` writes nowhere. The
    ///   `git rev-parse --absolute-git-dir` call is what actually resolves the directory, and it
    ///   works from a rebase because the hook's cwd is the worktree root throughout
    ///   (`out11.log`, R1 roster lines all showing the worktree as cwd).
    /// - The hook is extension-less with a `sh` shebang. A `.bat` variant was measured and is
    ///   **inconclusive** (`out6.log` A4: cmd could not parse the POSIX path it was handed), so
    ///   this script deliberately does not depend on that shape.
    fn install_pull_hooks(fixture: &Fixture) {
        let hooks = fixture.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).expect("hooks dir");
        // `$0` is the hook's own path when git runs it, so the script stays a single literal
        // shared by the whole roster and the log still says *which* hook fired — the two arms are
        // told apart by name, so a constant marker string would make this test blind.
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$(basename \"$0\")\" >> \"$(git rev-parse --absolute-git-dir)/{}\"\nexit 0\n",
            HOOK_MARKER
        );
        for name in [
            "pre-merge-commit",
            "prepare-commit-msg",
            "commit-msg",
            "pre-commit",
            "post-commit",
            "post-merge",
            "post-checkout",
            "post-rewrite",
            "pre-rebase",
        ] {
            let path = hooks.join(name);
            std::fs::write(&path, &script).expect("install hook");
            // On Unix the mode bit *is* the gate, and a test that only works where the
            // filesystem is forgiving is a test that is never run. Windows needs nothing:
            // msys derives the execute bit from the NTFS ACL, so a plain write is already
            // executable — and cannot be made otherwise (`out6.log` A1 fires untouched, and A5
            // shows `chmod 644` reading back as `-rwxr-xr-x`).
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("make hook executable");
            }
        }
    }

    /// The hook log as one line per firing, in firing order.
    ///
    /// A missing file is the empty string rather than a panic: "no hook fired" is one of the
    /// answers under test, and the caller that expects it should not have to special-case the
    /// filesystem.
    fn hook_marker_lines(fixture: &Fixture) -> String {
        let path = fixture.git_dir().join(HOOK_MARKER);
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// Turns the marker log into a sorted, de-duplicated roster.
    ///
    /// Sorted and de-duplicated because a rebase fires its per-commit pair once per replayed
    /// commit, so the raw log's length carries a count these assertions do not care about: one
    /// `post-commit` and four are the same finding. Which arm ran is set membership
    /// (`post-merge` versus `post-rewrite`), and every leg's assertion says so in the roster it
    /// prints on failure.
    fn hook_roster(fixture: &Fixture) -> Vec<String> {
        let mut roster: Vec<String> = hook_marker_lines(fixture)
            .lines()
            .map(|line| line.to_string())
            .filter(|line| !line.is_empty())
            .collect::<std::collections::HashSet<String>>()
            .into_iter()
            .collect();
        roster.sort();
        roster
    }

    /// A [`SyncFixture`] whose branch has genuinely diverged, with the hook roster installed.
    ///
    /// Both pull arms need the same shape and every leg of the tests below needs a *fresh* one:
    /// a hook log is appended by every git command, including the fixture's own commits, so a
    /// second measurement on a used repository reads the first leg's fires. The inbound and
    /// outbound commits are what make `--no-ff` produce a merge and `--rebase` produce a replay —
    /// on an ff-able branch both arms would report a nearly empty roster and the leg would prove
    /// nothing (the mistake behind `.tmp/hookexec-1212/out9.log` and `out11.log`).
    ///
    /// `core.hooksPath` is pinned to the repository's own hooks directory. The point is not where
    /// the hooks live but whose answer wins: `core.hooksPath` is the one setting that can send
    /// them elsewhere from *outside* the repository, and a developer's machine is allowed to set
    /// it. A command-line `-c` still beats a local value, which is what keeps this pin from also
    /// disabling the suppression it is meant to detect (`.tmp/hookexec-1212/out10.log`: C1/C2
    /// unset, C3/C4 relative, C5/C6 absolute — fires without the flag and stays silent with it in
    /// all three spellings).
    fn diverged_repo_with_hooks() -> SyncFixture {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        fixture.fixture.write("local.txt", "local\n");
        fixture.fixture.commit_all("local work");
        install_pull_hooks(&fixture.fixture);
        fixture
            .fixture
            .git(&["config", "--local", "core.hooksPath", ".git/hooks"]);
        // The remote-tracking ref has to be current for the shape check to mean anything: the
        // clone recorded the tip from before the remote moved. Fetching is safe for these
        // questions because the fetch lane fires no hook at all (`.tmp/pullhooks-1212/out2.log`
        // N4/N5, rc 0 both with and without the suppression option).
        fixture.fixture.git(&["fetch", "-q", "origin"]);
        assert_eq!(
            fixture
                .fixture
                .git(&["rev-list", "--count", "HEAD..origin/main"]),
            "1",
            "the fixture has nothing to pull"
        );
        assert_eq!(
            fixture
                .fixture
                .git(&["rev-list", "--count", "origin/main..HEAD"]),
            "1",
            "the fixture has nothing to merge or replay against"
        );
        fixture
    }

    /// How many parents HEAD has: 3 words from `rev-list --parents` means a merge commit, 2 a
    /// single-parent commit.
    ///
    /// This is the shape proof that works when the roster is empty. The negative legs assert the
    /// hook log is silent, which a pull that did nothing would also satisfy — so each of them
    /// checks here that the integration actually took the expected form. The probes in this line
    /// used the same measurement for the same reason (`.tmp/pullhooks-1212/out3.log` STATE lines).
    fn head_parent_words(fixture: &Fixture) -> usize {
        fixture
            .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
            .split_whitespace()
            .count()
    }

    /// 「运行 Git hooks」 reaches a real `git pull` spawn, on both arms and with the switch off.
    ///
    /// This is the last link of a chain that is otherwise unit-tested in pieces:
    /// [`crate::domain::hooks::HookPolicy::resolve`] turns the setting plus the per-request answer
    /// into one bool, [`crate::domain::sync::pull_args`] puts the suppression option in front of
    /// the subcommand, and both have direct tests. Neither of them has ever met git. A unit test
    /// cannot express the two ways this can still be wrong while every unit test stays green: an
    /// option built but never spliced, or spliced *after* the subcommand where git rejects it
    /// outright (`.tmp/pullhooks-1212/out.log` P8: rc 129, `unknown switch 'c'`). Both are
    /// visible only to a spawn, so this test spawns.
    ///
    /// The four legs are two arms × the two answers, which is the exact promise the 2.11.2 switch
    /// makes: one setting, same meaning on 合并 and on 更新. Before the unification that promise
    /// was false in both directions at once — `--no-verify` left post-merge firing on a divergent
    /// merge (out.log P2) while silencing nothing on the rebase arm (P4 ≡ P5) — so the arm
    /// pairing is not decoration, it is the regression being pinned.
    #[test]
    fn pull_spawns_silence_the_repository_hooks_only_when_the_answer_is_no() {
        // Merge arm, hooks wanted: no suppression option exists, so the repository's own
        // post-merge has to fire.
        let fixture = diverged_repo_with_hooks();
        let mut sync = fixture.fixture.sync();
        sync.attach_hook_policy(crate::domain::hooks::HookPolicy::with_default(true));
        std::fs::remove_file(fixture.fixture.git_dir().join(HOOK_MARKER)).ok();
        sync.pull(PullOptions::default(), None, None)
            .expect("pull with hooks");
        let merged = hook_roster(&fixture.fixture);
        assert_eq!(
            head_parent_words(&fixture.fixture),
            3,
            "a diverged pull was expected to produce a merge commit: {merged:?}"
        );
        assert!(
            merged.iter().any(|hook| hook == "post-merge"),
            "hooks were wanted and the merge ran without them: {merged:?}"
        );
        assert!(
            !merged.iter().any(|hook| hook == "post-rewrite"),
            "post-rewrite belongs to the rebase arm, not this one: {merged:?}"
        );

        // Merge arm, hooks declined — the shape the update dialog sends. Same fixture, same pull,
        // one different bool.
        let fixture = diverged_repo_with_hooks();
        let before = fixture.fixture.git(&["rev-parse", "HEAD"]);
        let mut sync = fixture.fixture.sync();
        sync.attach_hook_policy(crate::domain::hooks::HookPolicy::with_default(false));
        std::fs::remove_file(fixture.fixture.git_dir().join(HOOK_MARKER)).ok();
        sync.pull(PullOptions::default(), None, None)
            .expect("pull without hooks");
        // The update still happened, and still as a merge. Without both halves the empty hook log
        // below would be equally consistent with a pull that refused to do anything.
        assert_ne!(
            fixture.fixture.git(&["rev-parse", "HEAD"]),
            before,
            "declining hooks must not change what the pull integrates"
        );
        assert_eq!(
            head_parent_words(&fixture.fixture),
            3,
            "declining hooks must not change *how* the pull integrated"
        );
        assert!(
            fixture.fixture.path().join("remote.txt").exists(),
            "the inbound file must arrive even with hooks silenced"
        );
        assert!(
            hook_marker_lines(&fixture.fixture).is_empty(),
            "the switch was off and a hook still fired: {:?}",
            hook_roster(&fixture.fixture)
        );

        // Rebase arm, hooks wanted: a different roster, proving the same switch reaches the arm
        // whose silence `--no-verify` could never buy.
        let fixture = diverged_repo_with_hooks();
        let mut sync = fixture.fixture.sync();
        sync.attach_hook_policy(crate::domain::hooks::HookPolicy::with_default(true));
        std::fs::remove_file(fixture.fixture.git_dir().join(HOOK_MARKER)).ok();
        sync.pull(
            PullOptions {
                strategy: PullStrategy::Rebase,
                ..Default::default()
            },
            None,
            None,
        )
        .expect("rebase pull with hooks");
        let rebased = hook_roster(&fixture.fixture);
        assert_eq!(
            head_parent_words(&fixture.fixture),
            2,
            "a rebased pull replays onto the upstream tip, it does not merge: {rebased:?}"
        );
        assert!(
            rebased.iter().any(|hook| hook == "pre-rebase")
                && rebased.iter().any(|hook| hook == "post-rewrite"),
            "the rebase arm ran without its hooks: {rebased:?}"
        );
        assert!(
            !rebased.iter().any(|hook| hook == "post-merge"),
            "post-merge means this pull merged instead of rebasing: {rebased:?}"
        );

        // Rebase arm, hooks declined: `.tmp/pullhooks-1212/out.log` P4 versus P6 replayed inside
        // the app — five hook names against an empty log, with the rebase intact.
        let fixture = diverged_repo_with_hooks();
        let before = fixture.fixture.git(&["rev-parse", "HEAD"]);
        let mut sync = fixture.fixture.sync();
        sync.attach_hook_policy(crate::domain::hooks::HookPolicy::with_default(false));
        std::fs::remove_file(fixture.fixture.git_dir().join(HOOK_MARKER)).ok();
        sync.pull(
            PullOptions {
                strategy: PullStrategy::Rebase,
                ..Default::default()
            },
            None,
            None,
        )
        .expect("rebase pull without hooks");
        assert_ne!(
            fixture.fixture.git(&["rev-parse", "HEAD"]),
            before,
            "a suppressed rebase must still replay the local commits"
        );
        assert_eq!(
            head_parent_words(&fixture.fixture),
            2,
            "a suppressed rebase must still replay rather than merge"
        );
        assert!(
            hook_marker_lines(&fixture.fixture).is_empty(),
            "the switch was off on the rebase arm and a hook still fired: {:?}",
            hook_roster(&fixture.fixture)
        );
    }

    #[test]
    fn push_with_tags_upstream_and_force_with_lease() {
        let fixture = SyncFixture::new();
        let mut sync = fixture.fixture.sync();

        // Tags mode All pushes every tag in one go (2.11.3).
        fixture.fixture.git(&["tag", "v1"]);
        fixture.fixture.git(&["tag", "-a", "v2", "-m", "release"]);
        let report = sync
            .push_with("main", None, false, false, TagPushMode::All, None)
            .expect("push tags");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        assert!(fixture.remote.join("refs/tags/v1").is_file());
        assert!(fixture.remote.join("refs/tags/v2").is_file());

        // `-u` records the upstream and reports it back.
        fixture.fixture.git(&["checkout", "-q", "-b", "feature"]);
        let report = sync
            .push_with("feature", None, true, false, TagPushMode::None, None)
            .expect("push -u");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        let upstream = report.upstream.expect("upstream");
        assert_eq!(upstream.remote, "origin");
        assert_eq!(upstream.branch, "feature");

        // No upstream and no -u returns the hint unchanged (2.10.3).
        fixture.fixture.git(&["checkout", "-q", "-b", "later"]);
        let report = sync
            .push_with("later", None, false, true, TagPushMode::None, None)
            .expect("hint");
        assert_eq!(
            report.outcome,
            PushOutcome::NoUpstream {
                remote: Some("origin".to_string()),
                branch: "later".to_string(),
            }
        );

        // A remote that moved underneath us makes the lease stale.
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        commit_and_push(&other, "remote.txt", "remote\n", "remote work");
        fixture.fixture.git(&["checkout", "-q", "main"]);
        fixture.fixture.write("local.txt", "local\n");
        fixture.fixture.commit_all("local work");
        let error = sync
            .push_with("main", None, false, true, TagPushMode::None, None)
            .expect_err("stale lease");
        assert_eq!(error.code, "E_PUSH_REJECTED");
        assert_eq!(error.message_key, "push.rejected");
    }

    #[test]
    fn expected_lease_oid_accepts_only_one_unambiguous_exact_ref() {
        let lower = "a".repeat(40);
        let upper = "A".repeat(40);
        assert_eq!(
            expected_lease_oid(
                &format!("{lower}\trefs/heads/release\n"),
                "refs/heads/release"
            ),
            Ok(Some(lower.clone()))
        );
        // Uppercase hex from a server is normalised to the lowercase Oid form.
        assert_eq!(
            expected_lease_oid(
                &format!("{upper} refs/heads/release\r\n"),
                "refs/heads/release"
            ),
            Ok(Some(lower.clone()))
        );
        // Exit 0 with empty stdout is the unambiguous "target absent" answer.
        assert_eq!(expected_lease_oid("", "refs/heads/release"), Ok(None));
        assert_eq!(expected_lease_oid("\n\n", "refs/heads/release"), Ok(None));
        // A line naming another ref, a short oid, or duplicate matching lines
        // is ambiguous: failing the push beats pinning the lease to a guess.
        assert_eq!(
            expected_lease_oid(&format!("{lower}\trefs/heads/main\n"), "refs/heads/release"),
            Err(())
        );
        assert_eq!(
            expected_lease_oid("abc123\trefs/heads/release\n", "refs/heads/release"),
            Err(())
        );
        assert_eq!(
            expected_lease_oid(
                &format!("{lower}\trefs/heads/release\n{lower}\trefs/heads/release\n"),
                "refs/heads/release"
            ),
            Err(())
        );
        assert_eq!(
            expected_lease_oid("not-a-line\n", "refs/heads/release"),
            Err(())
        );
    }

    #[test]
    fn explicit_remote_branch_pushes_without_upstream_and_only_tracks_with_set_upstream() {
        let fixture = SyncFixture::new();
        let mut sync = fixture.fixture.sync();
        let main_before = fixture.fixture.git(&["rev-parse", "main"]);

        fixture.fixture.git(&["checkout", "-q", "-b", "feature"]);
        let feature_head = fixture.fixture.git(&["rev-parse", "HEAD"]);
        let report = sync
            .push_with(
                "feature",
                None,
                false,
                false,
                TagPushMode::None,
                Some("release"),
            )
            .expect("explicit target without upstream");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        assert!(report.upstream.is_none());
        assert!(sync.upstream_of("feature").expect("upstream").is_none());
        assert_eq!(
            run_git(&fixture.remote, &["rev-parse", "refs/heads/release"]),
            feature_head
        );
        assert_eq!(
            run_git(&fixture.remote, &["rev-parse", "refs/heads/main"]),
            main_before
        );
        // No `-u` was added implicitly: the new branch has no tracking config.
        let (configured, _) = try_git(
            fixture.fixture.path(),
            &["config", "--get", "branch.feature.merge"],
        );
        assert!(
            !configured,
            "explicit target without set_upstream must not write tracking config"
        );

        // `set_upstream` alone makes the explicit target the configured upstream.
        fixture.fixture.git(&["checkout", "-q", "-b", "feature2"]);
        let report = sync
            .push_with(
                "feature2",
                None,
                true,
                false,
                TagPushMode::None,
                Some("release2"),
            )
            .expect("explicit target with set_upstream");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        let upstream = report.upstream.expect("upstream");
        assert_eq!(upstream.remote, "origin");
        assert_eq!(upstream.branch, "release2");
        assert_eq!(upstream.remote_ref, "refs/remotes/origin/release2");
        assert_eq!(
            fixture
                .fixture
                .git(&["config", "--get", "branch.feature2.merge"]),
            "refs/heads/release2"
        );

        // Adapter-level validation is untrimmed and never turns a bad name into
        // argv. The session trims before calling this lane.
        let error = sync
            .push_with(
                "feature",
                None,
                false,
                false,
                TagPushMode::None,
                Some("bad..name"),
            )
            .expect_err("invalid explicit target");
        assert_eq!(error.code, "E_INVALID_REF");
        assert_eq!(error.message_key, "refname.double_dot");
        assert_eq!(error.context.as_deref(), Some("bad..name"));
        let error = sync
            .push_with("feature", None, false, false, TagPushMode::None, Some(""))
            .expect_err("empty explicit target");
        assert_eq!(error.code, "E_INVALID_REF");
        assert_eq!(error.message_key, "refname.empty");
        let error = sync
            .push_with(
                "feature",
                None,
                false,
                false,
                TagPushMode::None,
                Some(" padded "),
            )
            .expect_err("untrimmed explicit target");
        assert_eq!(error.code, "E_INVALID_REF");
        assert_eq!(error.message_key, "refname.control_or_space");
    }

    #[test]
    fn explicit_target_force_with_lease_uses_live_remote_oid_not_tracking_ref() {
        let fixture = SyncFixture::new();
        let outside = tempfile::tempdir().expect("tempdir");
        let other = clone_remote(&fixture.url(), outside.path());
        run_git(&other, &["push", "-q", "origin", "HEAD:refs/heads/release"]);
        let remote_oid = run_git(&other, &["rev-parse", "HEAD"]);
        let (tracked, _) = try_git(
            fixture.fixture.path(),
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "refs/remotes/origin/release",
            ],
        );
        assert!(
            !tracked,
            "precondition: the explicit target has no local tracking ref"
        );
        fixture.fixture.write("local.txt", "local\n");
        fixture.fixture.commit_all("local work");
        let mut sync = fixture.fixture.sync();
        let registry = crate::domain::trace::TraceRegistry::new();
        GitSync::set_trace_sink(&mut sync, registry.sink_for(21));
        let report = sync
            .push_with(
                "main",
                None,
                false,
                true,
                TagPushMode::None,
                Some("release"),
            )
            .expect("leased explicit push");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        assert_eq!(
            run_git(&fixture.remote, &["rev-parse", "refs/heads/release"]),
            fixture.fixture.git(&["rev-parse", "main"])
        );
        let lines = registry.snapshot_for(21).expect("store").lines;
        let ls = lines
            .iter()
            .find(|line| line.args.iter().any(|arg| arg == "ls-remote"))
            .expect("ls-remote spawn");
        assert!(
            ls.args.windows(4).any(|w| w[0] == "ls-remote"
                && w[1] == "--"
                && w[2] == "origin"
                && w[3] == "refs/heads/release"),
            "ls-remote must ask for the explicit target only: {:?}",
            ls.args
        );
        assert_eq!(
            ls.args.last().map(String::as_str),
            Some("refs/heads/release"),
            "the ls-remote pattern names exactly the target ref"
        );
        let push = lines
            .iter()
            .find(|line| line.args.iter().any(|arg| arg == "push"))
            .expect("push spawn");
        let lease = format!("--force-with-lease=refs/heads/release:{remote_oid}");
        assert!(
            push.args.contains(&lease),
            "lease must pin the live ls-remote oid, not the preview/tracking one: {:?}",
            push.args
        );
        assert!(push
            .args
            .contains(&"refs/heads/main:refs/heads/release".to_string()));
        assert!(lines
            .iter()
            .all(|line| !line.args.iter().any(|arg| arg == "--force")));

        // An absent target gets the empty-lease form, which only creates it.
        let registry = crate::domain::trace::TraceRegistry::new();
        GitSync::set_trace_sink(&mut sync, registry.sink_for(22));
        let report = sync
            .push_with("main", None, false, true, TagPushMode::None, Some("fresh"))
            .expect("leased push to new target");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        let lines = registry.snapshot_for(22).expect("store").lines;
        let ls = lines
            .iter()
            .find(|line| line.args.iter().any(|arg| arg == "ls-remote"))
            .expect("ls-remote spawn");
        assert!(
            ls.args.windows(4).any(|w| w[0] == "ls-remote"
                && w[1] == "--"
                && w[2] == "origin"
                && w[3] == "refs/heads/fresh"),
            "ls-remote must ask for the explicit target only: {:?}",
            ls.args
        );
        assert_eq!(
            ls.args.last().map(String::as_str),
            Some("refs/heads/fresh"),
            "the ls-remote pattern names exactly the target ref"
        );
        let push = lines
            .iter()
            .find(|line| line.args.iter().any(|arg| arg == "push"))
            .expect("push spawn");
        assert!(
            push.args
                .contains(&"--force-with-lease=refs/heads/fresh:".to_string()),
            "an absent target is leased as the empty expectation: {:?}",
            push.args
        );
        assert!(fixture.remote.join("refs/heads/fresh").is_file());
    }

    #[test]
    fn explicit_target_lease_read_failure_aborts_before_any_force_push() {
        let fixture = SyncFixture::new();
        let mut sync = fixture.fixture.sync();
        let registry = crate::domain::trace::TraceRegistry::new();
        GitSync::set_trace_sink(&mut sync, registry.sink_for(23));
        let error = sync
            .push_with(
                "main",
                Some("does-not-exist.git"),
                false,
                true,
                TagPushMode::None,
                Some("release"),
            )
            .expect_err("ls-remote must fail");
        assert_eq!(error.code, "E_PUSH_FAILED");
        assert_eq!(error.message_key, "push.failed");
        assert_eq!(error.remote.as_deref(), Some("does-not-exist.git"));
        let lines = registry.snapshot_for(23).expect("store").lines;
        assert!(lines
            .iter()
            .any(|line| line.args.iter().any(|arg| arg == "ls-remote")));
        assert!(
            lines.iter().all(|line| !line
                .args
                .iter()
                .any(|arg| arg == "push" || arg.starts_with("--force"))),
            "a failed lease read must never fall back to an unleased force push: {lines:?}"
        );
    }

    #[test]
    fn push_commit_up_to_here_honours_explicit_remote_branch() {
        let fixture = SyncFixture::new();
        let mut sync = fixture.fixture.sync();
        let head = fixture.fixture.git(&["rev-parse", "HEAD"]);
        let commit = crate::domain::ids::Oid::from_hex(&head).expect("head oid");
        let report = sync
            .push_commit(None, commit, "feature", false, Some("release"))
            .expect("explicit target push_commit");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        assert_eq!(
            run_git(&fixture.remote, &["rev-parse", "refs/heads/release"]),
            head
        );

        let registry = crate::domain::trace::TraceRegistry::new();
        GitSync::set_trace_sink(&mut sync, registry.sink_for(24));
        let report = sync
            .push_commit(Some("origin"), commit, "feature", true, Some("release"))
            .expect("leased explicit target push_commit");
        assert_eq!(report.outcome, PushOutcome::Pushed);
        let lines = registry.snapshot_for(24).expect("store").lines;
        let lease_arg = format!("--force-with-lease=refs/heads/release:{head}");
        assert!(
            lines.iter().any(|line| line.args.contains(&lease_arg)),
            "push_commit must lease the explicit target too: {lines:?}"
        );
    }

    #[test]
    fn remotes_add_list_rename_remove() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        let remote_dir = tempfile::tempdir().expect("tempdir");
        let origin_url = bare_remote(remote_dir.path())
            .to_str()
            .expect("utf8 path")
            .to_string();
        let backup = remote_dir.path().join("backup.git");
        run_git(
            remote_dir.path(),
            &["init", "--bare", "-q", backup.to_str().expect("utf8 path")],
        );
        let backup_url = backup.to_str().expect("utf8 path").to_string();

        let mut sync = fixture.sync();
        assert!(sync.remotes().expect("remotes").is_empty());
        sync.add_remote(&RemoteConfig::new("origin", origin_url))
            .expect("add origin");
        sync.add_remote(&RemoteConfig::new("backup", backup_url))
            .expect("add backup");

        let remotes = sync.remotes().expect("remotes");
        assert_eq!(
            remotes
                .iter()
                .map(|remote| remote.name.as_str())
                .collect::<Vec<_>>(),
            vec!["backup", "origin"]
        );
        // `remote -v` prints a fetch and a push row per remote; the fetch URL is
        // kept once and no duplicate rows leak through.
        assert!(remotes[0].url.contains("backup.git"), "{remotes:?}");
        assert!(remotes[1].url.contains("origin.git"), "{remotes:?}");

        sync.rename_remote("backup", "mirror").expect("rename");
        let names = |sync: &CliSync| -> Vec<String> {
            sync.remotes()
                .expect("remotes")
                .into_iter()
                .map(|remote| remote.name)
                .collect()
        };
        assert_eq!(
            names(&sync),
            vec!["mirror".to_string(), "origin".to_string()]
        );

        sync.remove_remote("mirror").expect("remove");
        assert_eq!(names(&sync), vec!["origin".to_string()]);

        let error = sync
            .add_remote(&RemoteConfig::new("-bad", "url"))
            .expect_err("invalid name");
        assert_eq!(error.code, "E_INVALID_REMOTE");
        let error = sync
            .rename_remote("origin", "bad name")
            .expect_err("invalid new name");
        assert_eq!(error.code, "E_INVALID_REMOTE_NAME");
        let error = sync.remove_remote("missing").expect_err("unknown remote");
        assert_eq!(error.code, "E_GIT_FAILED");
    }

    /// Remote names injected into `.git/config` by a third party (4.10 / 2.13.2).
    ///
    /// `init_repo` writes the identity keys with `git config --local`, and these
    /// tests never commit, so a rewrite of `.git/config` that drops them cannot
    /// change any assertion below.
    ///
    /// Basis for the payload shape, measured against git 2.56.0.windows.2 in this
    /// workspace: git resolves the remote list itself for `--all` and re-parses each
    /// name as an option list in the per-remote child (`--multiple` does the same —
    /// `git fetch --prune --multiple -- ok '--dry-run'` spawns
    /// `git fetch … '--dry-run'`, and the tracking ref stays where it was, so the
    /// option is honoured rather than treated as a positional). A name whose leading
    /// dash survives to that child is therefore an instruction from the repository,
    /// which is exactly what the sync lane must never accept.
    fn inject_remote(dir: &Path, name: &str, url: &Path) {
        let config = dir.join(".git").join("config");
        let mut text = std::fs::read_to_string(&config).expect("read .git/config");
        text.push_str(&format!(
            "[remote \"{}\"]\n\turl = {}\n",
            name,
            url.display().to_string().replace('\\', "/")
        ));
        std::fs::write(config, text).expect("write injected remote");
    }

    #[test]
    fn option_shaped_remote_is_refused_before_git_runs() {
        // SyncFixture, not Fixture: `push` returns its "Push -u" hint before the gate
        // when the branch has no upstream, so it needs a real upstream to reach it.
        let fixture = SyncFixture::new();
        let hostile = "--upload-pack=touch MARK";
        inject_remote(fixture.fixture.path(), hostile, &fixture.remote);
        let mut sync = fixture.fixture.sync();

        let cases: Vec<(&str, Result<(), GitError>)> = vec![
            ("fetch", sync.fetch(Some(hostile)).map(|_| ())),
            ("fetch_all", sync.fetch_all(None).map(|_| ())),
            (
                "push",
                sync.push("main", Some(hostile), false)
                    .map(|report| assert_eq!(report.outcome, PushOutcome::Pushed)),
            ),
            (
                "pull",
                sync.pull(PullOptions::default(), Some(hostile), Some("main"))
                    .map(|_| ()),
            ),
            (
                "delete_remote_branch",
                sync.delete_remote_branch(Some(hostile), "main").map(|_| ()),
            ),
            ("rename_remote", sync.rename_remote("origin", hostile)),
        ];
        for (lane, result) in cases {
            let error = result.unwrap_err();
            assert_eq!(
                error.code, "E_INVALID_REMOTE_NAME",
                "{lane} returned the wrong code"
            );
            assert_eq!(error.message_key, "refname.leading_dash");
        }
    }

    #[test]
    fn fetch_all_refuses_a_poisoned_remote_and_fetches_a_clean_one() {
        // A poisoned repository must fail closed: the whole fetch is refused rather
        // than silently skipping the hostile remote and reporting "up to date".
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        let remote_dir = tempfile::tempdir().expect("tempdir");
        let remote = bare_remote(remote_dir.path());
        fixture.git(&[
            "remote",
            "add",
            "origin",
            remote.to_str().expect("utf8 path"),
        ]);
        fixture.git(&["push", "-q", "origin", "main"]);
        let mut sync = fixture.sync();
        sync.fetch_all(None).expect("clean fetch_all");

        let poisoned = "--upload-pack=touch MARK";
        inject_remote(fixture.path(), poisoned, &remote);
        let error = sync
            .fetch_all(None)
            .expect_err("fetch_all must refuse the injected remote");
        assert_eq!(error.code, "E_INVALID_REMOTE_NAME");

        // And the `--multiple` path is not a downgrade: with every name validated,
        // a second healthy remote is still fetched in the same call.
        sync.remove_remote(poisoned)
            .expect("remove poisoned remote");
        let second_dir = tempfile::tempdir().expect("tempdir");
        let second = bare_remote(second_dir.path());
        fixture.git(&[
            "remote",
            "add",
            "backup",
            second.to_str().expect("utf8 path"),
        ]);
        fixture.git(&["push", "-q", "backup", "main"]);
        sync.fetch_all(None).expect("multi-remote fetch_all");
        fixture.git(&["rev-parse", "--verify", "refs/remotes/backup/main"]);
    }

    #[test]
    fn config_injected_remote_is_listed_verbatim_and_repairable() {
        // The list is not the security boundary: it must show the hostile name
        // exactly as configured, including one containing a space, so the user can
        // see what is wrong and delete it. Basis: `git remote -v` separates name and
        // URL with a TAB and prints the section name verbatim (measured on git 2.56,
        // where `[remote "evil name"]` lists as `evil name`).
        let fixture = Fixture::new();
        let hostile = "--upload-pack=touch MARK";
        let spaced = "evil name";
        inject_remote(fixture.path(), hostile, fixture.path());
        inject_remote(fixture.path(), spaced, fixture.path());

        let names = fixture
            .sync()
            .remotes()
            .expect("remotes")
            .into_iter()
            .map(|remote| remote.name)
            .collect::<Vec<_>>();
        assert!(
            names.iter().any(|name| name == hostile),
            "hostile name must be listed verbatim, got {names:?}"
        );
        assert!(
            names.iter().any(|name| name == spaced),
            "a spaced name must survive the listing, got {names:?}"
        );

        // Removal is the repair path, so it accepts the listed name unchanged.
        let mut sync = fixture.sync();
        sync.remove_remote(hostile).expect("remove hostile");
        sync.remove_remote(spaced).expect("remove spaced");
        let left = sync
            .remotes()
            .expect("remotes")
            .into_iter()
            .map(|remote| remote.name)
            .collect::<Vec<_>>();
        assert!(
            left.is_empty(),
            "both injected remotes must be gone, got {left:?}"
        );
    }

    #[test]
    fn removal_rejects_only_a_name_that_cannot_be_one_argv_atom() {
        // The repair path still cannot be handed a control character: that is what
        // makes "one argv atom" true, and no real remote name needs it.
        let fixture = Fixture::new();
        let mut sync = fixture.sync();
        assert_eq!(
            sync.remove_remote("").expect_err("empty").message_key,
            "refname.empty"
        );
        let newline = sync
            .remove_remote("bad\nname")
            .expect_err("control character");
        assert_eq!(newline.code, "E_INVALID_REMOTE_NAME");
        assert_eq!(newline.message_key, "refname.control_or_space");
    }

    #[test]
    fn prune_argv_puts_the_guard_after_our_flags_and_before_the_name() {
        // The placement is the measured difference between the command working and
        // it dying on `strange pathname` (see [`CliSync::prune_argv`]), so the order
        // is asserted as a unit, not left to the integration run nobody reruns
        // before release: a future flag added *after* the guard would silently turn
        // every prune into rc 128.
        assert_eq!(
            CliSync::prune_argv("origin", false),
            ["remote", "prune", "--", "origin"]
        );
        assert_eq!(
            CliSync::prune_argv("origin", true),
            ["remote", "prune", "--dry-run", "--", "origin"]
        );
    }

    #[test]
    fn trust_report_flags_the_option_shaped_remote_section() {
        // The banner is what explains a refused fetch (2.13.2): the key is reported
        // without its value, so a credential-bearing URL cannot leak through here.
        let fixture = Fixture::new();
        inject_remote(fixture.path(), "--upload-pack=touch MARK", fixture.path());
        let report = fixture.cli().trust_report().expect("trust report");
        assert!(report.is_restricted());
        // Keys are reported lowercased: git lowercases section and key names, and
        // the audit compares against that spelling (see `domain::trust`).
        assert!(report
            .executable_keys
            .contains(&"remote.--upload-pack=touch mark.url".to_string()));
    }

    #[test]
    fn trust_report_follows_local_include_path_chain() {
        // A repo can move executable settings into another file with include.path;
        // `--includes` expands the chain so those settings still reach the audit.
        let fixture = Fixture::new();
        fixture.write(".git/a.conf", "[include]\n path = b.conf\n");
        fixture.write(
            ".git/b.conf",
            "[core]\n editor = vim\n sshCommand = ssh -oProxyCommand=x\n",
        );
        fixture.git(&["config", "--local", "include.path", "a.conf"]);
        let report = fixture.cli().trust_report().expect("trust report");
        assert!(report.is_restricted());
        for key in ["include.path", "core.editor", "core.sshcommand"] {
            assert!(
                report.executable_keys.contains(&key.to_string()),
                "{key} missing from {:?}",
                report.executable_keys
            );
        }
    }

    #[test]
    fn trust_report_uses_include_if_only_when_its_condition_matches() {
        let fixture = Fixture::new();
        fixture.write(".git/if-match.conf", "[core]\n editor = IFEDITOR\n");
        fixture.write(".git/if-no-match.conf", "[core]\n pager = NOPAGER\n");
        // Build the condition from git's own view of the repository. On Windows
        // `tempfile` hands back an 8.3 short name (e.g. `RUNNER~1`) for Temp, but
        // includeIf gitdir matching compares against the canonical path git
        // resolves; the short spelling never equals it, so the include is
        // skipped by git itself before the audit sees any entries.
        let dir = fixture
            .git(&["rev-parse", "--show-toplevel"])
            .replace('\\', "/");
        fixture.git(&[
            "config",
            "--local",
            &format!("includeIf.gitdir:{dir}/.path"),
            "if-match.conf",
        ]);
        fixture.git(&[
            "config",
            "--local",
            "includeIf.gitdir:C:/definitely-not-here-xyz/.path",
            "if-no-match.conf",
        ]);
        let report = fixture.cli().trust_report().expect("trust report");
        assert!(report.is_restricted());
        assert!(
            report.executable_keys.contains(&"core.editor".to_string()),
            "core.editor missing from {:?}",
            report.executable_keys
        );
        assert!(!report.executable_keys.contains(&"core.pager".to_string()));
        assert!(report
            .executable_keys
            .iter()
            .any(|key| { key.starts_with("includeif.gitdir:") && key.ends_with("/.path") }));
    }

    #[test]
    fn trust_report_is_restricted_when_an_include_target_is_missing() {
        // Git accepts a missing include without failing; the include key itself is
        // what keeps the repository restricted in that case.
        let fixture = Fixture::new();
        fixture.git(&["config", "--local", "include.path", "missing.conf"]);
        let report = fixture.cli().trust_report().expect("trust report");
        assert!(report.is_restricted());
        assert!(report.executable_keys.contains(&"include.path".to_string()));
    }

    #[test]
    fn trust_report_fails_closed_on_a_cyclic_include() {
        let fixture = Fixture::new();
        fixture.write(".git/a.conf", "[include]\n path = b.conf\n");
        fixture.write(".git/b.conf", "[include]\n path = a.conf\n");
        fixture.git(&["config", "--local", "include.path", "a.conf"]);
        assert!(fixture.cli().trust_report().is_err());
    }

    #[test]
    fn spaced_remote_name_is_refused_rather_than_silently_retargeted() {
        // Measured: an untrimmed name never becomes an option (the leading space
        // makes it inert), and a trailing space resolves to no remote at all. Both
        // are silent integrity failures, so the gate reads the exact string.
        let fixture = Fixture::new();
        let mut sync = fixture.sync();
        for name in [" --upload-pack=touch MARK", "origin "] {
            let error = sync
                .fetch(Some(name))
                .expect_err("untrimmed name must be refused");
            assert_eq!(error.code, "E_INVALID_REMOTE_NAME");
        }
    }

    #[test]
    fn clone_repo_honours_depth_and_classifies_failures() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("first");
        fixture.write("a.txt", "two\n");
        fixture.commit_all("second");
        fixture.write("a.txt", "three\n");
        fixture.commit_all("third");
        let remote_dir = tempfile::tempdir().expect("tempdir");
        let remote = bare_remote(remote_dir.path());
        fixture.git(&[
            "remote",
            "add",
            "origin",
            remote.to_str().expect("utf8 path"),
        ]);
        fixture.git(&["push", "-q", "origin", "main"]);
        let url = remote.to_str().expect("utf8 path").to_string();

        let out = tempfile::tempdir().expect("tempdir");
        // A plain local path is what the Clone dialog actually receives for a
        // folder-based clone, so this is the case that matters — and the case git
        // silently refuses to shallow without `--no-local` (see `clone_with`).
        let shallow = out.path().join("shallow");
        GitCli::new()
            .clone_repo(&url, &shallow, &CloneOptions::SHALLOW)
            .expect("shallow clone");
        assert_eq!(
            run_git(&shallow, &["rev-parse", "--is-shallow-repository"]),
            "true"
        );
        assert_eq!(run_git(&shallow, &["rev-list", "--count", "HEAD"]), "1");

        // CliSync delegates to the same repository-less implementation.
        let full = out.path().join("full");
        CliSync::new(fixture.path())
            .clone_repo(&url, &full, &CloneOptions::PLAIN)
            .expect("full clone");
        assert_eq!(
            run_git(&full, &["rev-parse", "--is-shallow-repository"]),
            "false"
        );
        assert_eq!(run_git(&full, &["rev-list", "--count", "HEAD"]), "3");

        let missing = out.path().join("missing.git");
        let error = GitCli::new()
            .clone_repo(
                missing.to_str().expect("utf8 path"),
                &out.path().join("none"),
                &CloneOptions::PLAIN,
            )
            .expect_err("missing source");
        // Round 97 replaced the `E_CLONE_FAILED` this assertion used to pin. The
        // spawn is real git over a real nonexistent path, so this is the end-to-end
        // proof that `classify_clone_error` reaches rule 3d: git answers
        // `fatal: '<abs>' does not appear to be a git repository`, and the user now
        // gets 「该地址不是一个 Git 仓库」 with no 重试 button instead of 「克隆失败」
        // with one — the retry could only re-run the identical refused command.
        // The unit tests in `domain::errorscan` pin the text→diagnosis step; this
        // pins that the clone lane actually consults it.
        assert_eq!(error.code, crate::ports::E_SOURCE_NOT_A_REPOSITORY);
        assert_eq!(error.message_key, "error.source_not_a_repository");
        assert_eq!(
            error.recovery,
            Some(Recovery::NoSafeAction),
            "a retry onto a source that does not exist is the refusal 2.10.4 forbids"
        );

        // The second arm, also end-to-end: `shallow` already holds a complete clone
        // from the assertions above, so git refuses before it reads the remote. This
        // is the shape the copy must not misdescribe as "a repository is already
        // here" — git's sentence is the same one it uses for a folder holding junk.
        let occupied = GitCli::new()
            .clone_repo(&url, &shallow, &CloneOptions::PLAIN)
            .expect_err("occupied destination");
        assert_eq!(occupied.code, crate::ports::E_DESTINATION_OCCUPIED);
        assert_eq!(occupied.message_key, "error.destination_occupied");
        // The refusal happens without contacting the remote, so nothing in the
        // existing clone changed — the guarantee the 「不会写入任何东西」 claim rests on.
        assert_eq!(
            run_git(&shallow, &["rev-list", "--count", "HEAD"]),
            "1",
            "a refused clone must leave the existing repository untouched"
        );
    }

    #[test]
    fn operation_flags_track_markers_and_unmerged_paths() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        let head = fixture.commit_all("base");
        let read = fixture.cli();
        assert_eq!(
            read.operation_flags().expect("flags"),
            GitOpFlags::default()
        );
        assert_eq!(
            read.operation_flags().expect("flags").detect(),
            GitOpState::Idle
        );

        // MERGE_HEAD is the documented marker for a merge in progress (2.10.2).
        let merge_head = fixture.path().join(".git").join("MERGE_HEAD");
        std::fs::write(&merge_head, format!("{head}\n")).expect("write MERGE_HEAD");
        let flags = read.operation_flags().expect("flags");
        assert!(flags.merge_head);
        assert!(!flags.unmerged_paths);
        assert_eq!(flags.detect(), GitOpState::Merging);
        std::fs::remove_file(&merge_head).expect("remove MERGE_HEAD");

        // A rebase that stops on a conflict leaves rebase-merge/ behind.
        diverge_with_conflict(&fixture);
        let (ok, _) = try_git(fixture.path(), &["rebase", "side"]);
        assert!(!ok, "rebase should stop on the conflict");

        let flags = fixture.cli().operation_flags().expect("flags");
        assert!(flags.rebase_merge || flags.rebase_apply);
        assert!(flags.unmerged_paths);
        assert_eq!(flags.detect(), GitOpState::ConflictBlocked);

        let (ok, _) = try_git(fixture.path(), &["rebase", "--abort"]);
        assert!(ok, "abort should succeed");
        assert_eq!(
            fixture.cli().operation_flags().expect("flags").detect(),
            GitOpState::Idle
        );
    }

    /// The forward-slash form of a path for a command line git hands to `sh`.
    /// Same conversion the write lane applies (`git2::sh_path`), and for the same
    /// reason: on Windows a backslashed path survives quoting but not the shell.
    fn shell_path(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    /// Drive a real `git rebase -i` with a real todo, using the **write lane's own**
    /// sequence-editor mechanism (`git2::SEQUENCE_EDITOR_SCRIPT` + `GIT_EDITOR=true`).
    /// Reusing that shape is deliberate — it is how the shipping product starts an
    /// interactive rebase, so the markers these tests read are the markers the product
    /// will see, not a fixture's guess at them.
    ///
    /// Returns git's own success flag, because at an `edit` stop git exits **0**
    /// (measured, and asserted by the caller): a caller that treated the exit code as
    /// the pause signal would miss the one stop where the destructive Skip matters.
    fn rebase_with_todo(fixture: &Fixture, base: &str, todo: &str) -> bool {
        let todo_path = fixture.path().join("injected-todo");
        std::fs::write(&todo_path, format!("{todo}\n")).expect("write todo");
        let editor = fixture.path().join("sequence-editor.sh");
        std::fs::write(&editor, "#!/bin/sh\ncat \"$AI_GIT_TODO\" > \"$1\"\n")
            .expect("write editor");
        let output = Command::new("git")
            .current_dir(fixture.path())
            .args(["rebase", "-i", base])
            .env(
                "GIT_SEQUENCE_EDITOR",
                format!("\"{}\"", shell_path(&editor)),
            )
            .env("AI_GIT_TODO", shell_path(&todo_path))
            // Commit messages are not part of this arm; `true` keeps them.
            .env("GIT_EDITOR", "true")
            .output()
            .expect("spawn git rebase");
        output.status.success()
    }

    #[test]
    fn a_real_edit_stop_is_an_edit_stop_for_both_read_engines() {
        // The claim the destructive-action guard is built on, tested against git's own
        // bytes rather than a fixture's (`.tmp/r77ground.py`, arm A). Three things are
        // pinned at once:
        //   * exit code 0 with a pause in place — the reason `rebase_pause` exists at
        //     all, and why no caller may infer a stop from a failed command;
        //   * the `amend` marker, which nothing but an `edit` stop writes;
        //   * that marker names the commit `HEAD` has moved to, so the confirmation the
        //     UI builds from it cannot name a different commit than the one being edited.
        // And both read engines must answer identically, because the session falls back
        // from gix to the CLI (4.12.3) and a banner that changes wording mid-fallback is
        // worse than one that knows nothing.
        let fixture = Fixture::new();
        fixture.write("base.txt", "base\n");
        fixture.commit_all("base");
        fixture.write("c1.txt", "one\n");
        let edited = fixture.commit_all("first");
        fixture.write("c2.txt", "two\n");
        let tip = fixture.commit_all("second");
        let base = fixture.git(&["rev-parse", "HEAD~2"]);

        let todo = format!("edit {}\npick {}", edited, tip);
        assert!(
            rebase_with_todo(&fixture, &base, &todo),
            "an edit stop exits 0; a non-zero exit means the todo was not applied"
        );

        let flags = fixture.cli().operation_flags().expect("cli flags");
        assert!(flags.rebase_merge, "the sequencer directory must be live");
        assert!(!flags.unmerged_paths, "an edit stop leaves a clean tree");
        // Measured: `msgnum` 1 / `end` 2, so the banner may say "1 of 2" — one entry
        // done *is* the entry being edited, which is why the counter starts at 1.
        assert_eq!(
            flags.rebase_pause,
            RebasePause::Stopped {
                commit: Some(Oid::from_hex(&edited).expect("git printed an oid")),
                editing: Some(Oid::from_hex(&edited).expect("git printed an oid")),
                progress: Some(RebaseProgress { done: 1, total: 2 }),
                unmerged: false,
            }
        );
        assert!(flags.rebase_pause.is_edit_stop());
        assert_eq!(
            flags.rebase_pause.commit().map(|oid| oid.to_hex()),
            Some(edited.clone())
        );
        assert_eq!(flags.rebase_pause.label_key(), Some("rebase.pause.editing"));

        let gix_flags = crate::adapters::gix::GixRepo::open(fixture.path())
            .expect("open with gix")
            .operation_flags()
            .expect("gix flags");
        assert_eq!(
            gix_flags.rebase_pause, flags.rebase_pause,
            "gix and the CLI must not disagree about an edit stop"
        );

        let (ok, stderr) = try_git(fixture.path(), &["rebase", "--abort"]);
        assert!(ok, "abort should succeed: {stderr}");
        assert_eq!(
            fixture.cli().operation_flags().expect("flags").rebase_pause,
            RebasePause::Running,
            "the pause must clear with the directory, not linger as a claim"
        );
    }

    #[test]
    fn a_real_conflict_stop_is_a_stop_but_never_an_edit() {
        // The other half of the guard: a plain `git rebase <upstream>` conflict — the
        // most common rebase there is — must read as a stop with conflicts and must NOT
        // carry the edit claim, or every conflicted rebase would get the edit warning and
        // the extra confirmation it does not need. Measured (arms 3/5 of `.tmp/r77arms`,
        // re-checked by `.tmp/r77ground.py`): `stopped-sha` names the commit being
        // replayed, there is no `amend`, and the counters read 1/1.
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        diverge_with_conflict(&fixture);
        let replayed = fixture.git(&["rev-parse", "HEAD"]);
        let (ok, stderr) = try_git(fixture.path(), &["rebase", "side"]);
        assert!(!ok, "this rebase must stop on the conflict: {stderr}");

        let flags = fixture.cli().operation_flags().expect("flags");
        assert!(flags.unmerged_paths);
        assert_eq!(
            flags.rebase_pause,
            RebasePause::Stopped {
                commit: Some(Oid::from_hex(&replayed).expect("git printed an oid")),
                editing: None,
                progress: Some(RebaseProgress { done: 1, total: 1 }),
                unmerged: true,
            }
        );
        assert!(!flags.rebase_pause.is_edit_stop());
        assert_eq!(
            flags.rebase_pause.label_key(),
            Some("rebase.pause.conflicts"),
            "conflicts outrank the edit sentence: the user has files to resolve either way"
        );
        // The pre-existing behaviour is untouched: the flags still drive the state
        // machine exactly as before this field existed.
        assert_eq!(flags.detect(), GitOpState::ConflictBlocked);

        let gix_flags = crate::adapters::gix::GixRepo::open(fixture.path())
            .expect("open with gix")
            .operation_flags()
            .expect("gix flags");
        assert_eq!(gix_flags.rebase_pause, flags.rebase_pause);
    }

    #[test]
    fn a_rebase_in_a_linked_worktree_is_read_from_that_worktree() {
        // The bug this test exists to prevent is silent and one-sided: markers for a
        // rebase started in a linked worktree live under
        // `.git/worktrees/<name>/` (measured: `rev-parse --absolute-git-dir` returns
        // exactly that, with `commondir` pointing back at `.git`), so an adapter that
        // joins `rebase-merge` onto the shared dir reports *no pause* — no banner, no
        // progress, and a Skip/Continue surface that has stopped saying anything at all.
        // Both directions are asserted: the worktree sees its own stop, and the main
        // worktree is not told about a pause it cannot act on.
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        diverge_with_conflict(&fixture);
        fixture.git(&["worktree", "add", "-q", "linked", "-b", "side-work", "side"]);
        let worktree = fixture.path().join("linked");
        let replayed = run_git(&worktree, &["rev-parse", "HEAD"]);
        let (ok, stderr) = try_git(&worktree, &["rebase", "main"]);
        assert!(
            !ok,
            "the worktree rebase must stop on the conflict: {stderr}"
        );

        let flags = CliGit::new(&worktree)
            .operation_flags()
            .expect("worktree flags");
        assert_eq!(
            flags.rebase_pause,
            RebasePause::Stopped {
                commit: Some(Oid::from_hex(&replayed).expect("git printed an oid")),
                editing: None,
                progress: Some(RebaseProgress { done: 1, total: 1 }),
                unmerged: true,
            },
            "a paused rebase in a linked worktree must be visible there: {flags:?}"
        );
        assert_eq!(
            flags.rebase_pause.label_key(),
            Some("rebase.pause.conflicts")
        );

        // And the gix lane, which resolves the directory through its own open rather
        // than through git — the point where the worktree-specific path could silently
        // become the shared one.
        let gix_flags = crate::adapters::gix::GixRepo::open(&worktree)
            .expect("open worktree with gix")
            .operation_flags()
            .expect("gix worktree flags");
        assert_eq!(gix_flags.rebase_pause, flags.rebase_pause);

        let main = fixture
            .cli()
            .operation_flags()
            .expect("main worktree flags");
        assert_eq!(
            main.rebase_pause,
            RebasePause::Running,
            "the main worktree must not inherit another worktree's pause"
        );
        assert_eq!(main.detect(), GitOpState::Idle);
    }

    #[test]
    fn conflict_stages_and_index_blob_read_the_real_index() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        let read = fixture.cli();
        let path = RepoPath::new("a.txt").expect("path");

        fixture.write("a.txt", "staged\n");
        fixture.git(&["add", "a.txt"]);
        assert_eq!(
            read.index_blob(&path).expect("staged blob"),
            Some(b"staged\n".to_vec())
        );
        // An empty staged file is an empty blob, not an absent one.
        fixture.write("empty.txt", "");
        fixture.git(&["add", "empty.txt"]);
        let empty = RepoPath::new("empty.txt").expect("path");
        assert_eq!(
            read.index_blob(&empty).expect("empty blob"),
            Some(Vec::new())
        );
        let untracked = RepoPath::new("untracked.txt").expect("path");
        assert!(read.index_blob(&untracked).expect("absent blob").is_none());

        fixture.git(&["reset", "-q", "--hard", "HEAD"]);
        diverge_with_conflict(&fixture);
        let (ok, _) = try_git(fixture.path(), &["merge", "side"]);
        assert!(!ok, "merge should conflict");

        let stages = read.conflict_stages(&path).expect("stages");
        assert_eq!(stages.base.as_deref(), Some(b"base\n".as_slice()));
        assert_eq!(stages.ours.as_deref(), Some(b"main\n".as_slice()));
        assert_eq!(stages.theirs.as_deref(), Some(b"side\n".as_slice()));
        // Stage 0 is absent while the path stays unmerged.
        assert!(read.index_blob(&path).expect("unmerged blob").is_none());

        fixture.write("a.txt", "resolved\n");
        fixture.git(&["add", "a.txt"]);
        assert_eq!(
            read.index_blob(&path).expect("resolved blob").as_deref(),
            Some(b"resolved\n".as_slice())
        );
        assert_eq!(
            read.conflict_stages(&path).expect("stages"),
            ConflictStages::default()
        );
    }

    #[test]
    fn stash_list_parses_selectors_and_messages() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        let read = fixture.cli();
        assert!(read.stash_list().expect("empty stash").is_empty());

        fixture.write("a.txt", "first\n");
        fixture.git(&["stash", "push", "-q"]);
        fixture.write("a.txt", "second\n");
        fixture.git(&["stash", "push", "-q", "-m", "second stash"]);

        let stashes = read.stash_list().expect("stashes");
        assert_eq!(stashes.len(), 2);
        assert_eq!(stashes[0].selector, "stash@{0}");
        assert_eq!(stashes[0].index, 0);
        // git decorates `-m` messages with "On <branch>: "; the raw message is
        // kept as-is and no branch is inferred from a custom message.
        assert!(
            stashes[0].message.ends_with("second stash"),
            "{}",
            stashes[0].message
        );
        assert!(stashes[0].branch.is_none());
        assert_eq!(stashes[1].selector, "stash@{1}");
        assert_eq!(stashes[1].index, 1);
        assert!(stashes[1].message.starts_with("WIP on main:"));
        assert_eq!(stashes[1].branch.as_deref(), Some("main"));
        // The oid is the identity every stash reader resolves by, so it has to be
        // the entry commit itself rather than something derived from the selector.
        for entry in &stashes {
            let expected = fixture
                .git(&["rev-parse", &format!("refs/{}", entry.selector)])
                .trim()
                .to_string();
            assert_eq!(entry.oid.to_hex(), expected, "{}", entry.selector);
        }
        assert_ne!(stashes[0].oid, stashes[1].oid);
        // The panel's 时间 column (2.14.1) must be the instant git itself reports,
        // in the same newest-first order — a format drift (`%ct` → `%at`, a column
        // dropped) would otherwise silently show a wrong date.
        let expected: Vec<i64> = fixture
            .git(&["stash", "list", "--format=%ct"])
            .lines()
            .map(|line| line.trim().parse().expect("git prints a unix timestamp"))
            .collect();
        let actual: Vec<i64> = stashes.iter().map(|entry| entry.time).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn stash_untracked_files_lists_only_the_third_parent_tree() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        let read = fixture.cli();

        // An entry stashed without `-u` has no third parent: the answer is an
        // empty list, not an error (measured: `rev-parse <oid>^3` exits 1).
        fixture.write("a.txt", "tracked\n");
        fixture.git(&["stash", "push", "-q"]);
        let tracked_only = read
            .rev_parse("refs/stash@{0}")
            .expect("resolve")
            .expect("entry");
        assert!(read
            .stash_untracked_files(tracked_only)
            .expect("no untracked parent")
            .is_empty());

        // With `-u`, only the untracked files appear — the modified tracked
        // file must not leak into the listing (it belongs to the tracked diff).
        fixture.write("scratch.txt", "free\n");
        fixture.write("notes/deep.txt", "deep\n");
        fixture.git(&["stash", "push", "-q", "-u"]);
        let with_untracked = read
            .rev_parse("refs/stash@{0}")
            .expect("resolve")
            .expect("entry");
        assert_ne!(with_untracked, tracked_only);
        let listed = read.stash_untracked_files(with_untracked).expect("p3");
        let names: Vec<String> = listed.iter().map(|p| p.as_str().to_string()).collect();
        assert_eq!(
            names,
            vec!["notes/deep.txt".to_string(), "scratch.txt".to_string()]
        );

        // A stash commit id given directly must not be confused with HEAD: the
        // listing stays the entry's own.
        assert!(read
            .stash_untracked_files(tracked_only)
            .expect("still empty")
            .is_empty());
    }

    #[test]
    fn blame_reports_final_lines_and_commit_ids() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "one\ntwo\nthree\n");
        let first = fixture.commit_all("first");
        fixture.write("f.txt", "ONE\ntwo\nthree\n");
        let second = fixture.commit_all("second");
        let read = fixture.cli();
        let path = RepoPath::new("f.txt").expect("path");

        let lines = read.blame(&path, None).expect("blame");
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines.iter().map(|line| line.line).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(lines[0].id.to_hex(), second);
        assert_eq!(lines[0].summary, "second");
        assert_eq!(lines[1].id.to_hex(), first);
        assert_eq!(lines[2].id.to_hex(), first);
        assert_eq!(lines[0].author_name, "Ada Lovelace");
        assert_eq!(lines[0].author_email, "ada@example.com");
        assert!(lines[0].time > 0);

        let first_oid = Oid::from_hex(&first).expect("oid");
        let pinned = read.blame(&path, Some(first_oid)).expect("blame at rev");
        assert!(pinned.iter().all(|line| line.id == first_oid));

        let missing = RepoPath::new("missing.txt").expect("path");
        let error = read.blame(&missing, None).expect_err("absent path");
        assert_eq!(error.code, "E_BLAME_FAILED");
        assert_eq!(error.message_key, "blame.failed");
    }

    /// Porcelain block shape measured on git 2.56.0.windows.2 (`--line-porcelain`):
    /// `previous <sha> <path>` between `summary` and `filename`, the path raw
    /// (spaces included, unquoted); `boundary` standalone at the same slot.
    const BLAME_BLOCK_WITH_PREVIOUS: &str = concat!(
        "9640f1b523c30918509f6d49a985c504aac47b46 1 1 1\n",
        "author Probe Person\n",
        "author-mail <probe@example.com>\n",
        "author-time 1796719886\n",
        "author-tz +0800\n",
        "committer Probe Person\n",
        "committer-mail <probe@example.com>\n",
        "committer-time 1796719886\n",
        "committer-tz +0800\n",
        "summary B edit1\n",
        "previous 08b9ce13e3f2985c898754fea9368c91e33cfb8f old/old name.txt\n",
        "filename old/old name.txt\n",
        "\tALPHA\n",
    );

    #[test]
    fn parse_blame_previous_keeps_old_path_with_spaces() {
        let lines = parse_blame(BLAME_BLOCK_WITH_PREVIOUS);
        assert_eq!(lines.len(), 1);
        let previous = lines[0].previous.clone().expect("previous captured");
        assert_eq!(
            previous.id.to_hex(),
            "08b9ce13e3f2985c898754fea9368c91e33cfb8f"
        );
        // Split once: everything after the sha is the path, spaces and all.
        assert_eq!(previous.path, "old/old name.txt");
        assert!(!lines[0].boundary);
        assert_eq!(lines[0].parent, None);
    }

    /// Regression for the panic this shipped with: “end byte index 40 is not
    /// a char boundary; it is inside ‘签’”. The header floor is a byte
    /// length and every non-TAB porcelain line is probed as a header
    /// candidate, so a metadata line carrying CJK text clears the floor and
    /// the split landed inside a 3-byte character. `filename` below is 58
    /// bytes with byte 40 inside 名 (39..42) and `summary` straddles it at
    /// 38..41 — the measured shapes of the crash, kept verbatim so the
    /// coordinates stay checkable.
    const BLAME_BLOCK_MULTIBYTE_CJK: &str = concat!(
        "9640f1b523c30918509f6d49a985c504aac47b46 1 1 1\n",
        "author Probe Person\n",
        "author-mail <probe@example.com>\n",
        "author-time 1796719886\n",
        "author-tz +0800\n",
        "committer Probe Person\n",
        "committer-mail <probe@example.com>\n",
        "committer-time 1796719886\n",
        "committer-tz +0800\n",
        "summary 一次包含中文签名的提交说明文字很长很长\n",
        "filename 签名测试目录中文件的名字很长了.txt\n",
        "\tALPHA\n",
    );

    #[test]
    fn multibyte_porcelain_lines_are_never_read_as_headers() {
        let lines = parse_blame(BLAME_BLOCK_MULTIBYTE_CJK);
        assert_eq!(lines.len(), 1, "the one content line still parses");
        assert_eq!(
            lines[0].id.to_hex(),
            "9640f1b523c30918509f6d49a985c504aac47b46"
        );
        assert_eq!(lines[0].author_name, "Probe Person");
        assert_eq!(lines[0].summary, "一次包含中文签名的提交说明文字很长很长");
    }

    #[test]
    fn header_probe_rejects_a_long_multibyte_line_without_panicking() {
        // 45 bytes: "author " + é (7..9) + twelve 签, so byte 40 is inside
        // the 39..42 签 — the exact coordinates from the panic log.
        let line = format!("author é{}", "签".repeat(12));
        assert_eq!(line.len(), 45);
        assert!(parse_blame_header(&line).is_none());
        let lines = parse_blame(&format!("{line}\n\tX\n"));
        assert!(
            lines.is_empty(),
            "without a header there is no group to attribute to"
        );
    }
    /// Regression fuzz for the char-boundary panic, not a header-shape fuzz:
    /// every non-TAB porcelain line reaches parse_blame_header, and git may
    /// print author names, summaries, and paths in any script. So the probe is
    /// fed multi-byte sequences at every possible byte offset around the split,
    /// plus real git output that happens to carry multi-byte text. None may
    /// panic. (The split is guarded by an ASCII-space probe, so a panic here
    /// would mean the guard regressed, not merely a wrong answer.)
    #[test]
    fn blame_parsing_never_panics_on_multibyte_at_the_probe_offset() {
        // 签/𝄞/中 are 3- and 4-byte UTF-8; a run of them guarantees byte 40
        // (and its neighbours) lands inside a char for every pad length below.
        let scripts = ["签签签签签", "𝄞𝄞𝄞𝄞", "中中中中中", "aé签𝄞中"];
        for script in scripts {
            for pad in 0..64usize {
                // 40 spaces = a valid hex-position prefix of spaces (rejected at
                // from_hex, past the split); the payload then varies.
                let filler = script.repeat(24);
                let line = format!("{}{}", " ".repeat(pad), filler);
                // The guard must decide by byte, whatever char contains byte 40.
                let _ = parse_blame_header(&line);
                let _ = parse_blame(&format!("{}\n\tX\n", line));
                // A real header whose trailing metadata carries multi-byte text.
                let id = format!("{:040x}", pad);
                let header = format!("{} 1 2 3", id);
                let _ = parse_blame_header(&header);
                let authored = format!("author {}", filler);
                assert!(
                    parse_blame_header(&authored).is_none(),
                    "author is never a header"
                );
                let lines = parse_blame(&format!(
                    "{}\nauthor {}\nsummary {}\n\tX\n",
                    header, script, script
                ));
                assert_eq!(lines.len(), 1, "the one content line still attributes");
                assert_eq!(lines[0].author_name, script);
            }
        }
    }

    #[test]
    fn parse_blame_boundary_is_the_standalone_line_only() {
        let with_boundary =
            BLAME_BLOCK_WITH_PREVIOUS.replace("summary B edit1\n", "summary B edit1\nboundary\n");
        let lines = parse_blame(&with_boundary);
        assert!(lines[0].boundary, "standalone boundary captured");

        // The word inside free text (author, summary) must not flip the flag:
        // matching is exact line equality, never `contains`.
        let mentions = BLAME_BLOCK_WITH_PREVIOUS
            .replace("summary B edit1\n", "summary handle boundary cases\n")
            .replace("author Probe Person\n", "author boundary hunter\n");
        let lines = parse_blame(&mentions);
        assert!(
            !lines[0].boundary,
            "prose must not read as a boundary marker"
        );
        assert_eq!(lines[0].author_name, "boundary hunter");
    }

    #[test]
    fn parse_blame_parent_is_captured_when_present() {
        // Measured: git 2.56 never emits `parent` in --line-porcelain; the
        // capture is forward-looking (documented for --incremental), so the
        // parser is fed a synthetic line.
        let text = BLAME_BLOCK_WITH_PREVIOUS.replace(
            "filename old",
            "parent 1111111111111111111111111111111111111111\nfilename old",
        );
        let lines = parse_blame(&text);
        assert_eq!(
            lines[0].parent.map(|oid| oid.to_hex()),
            Some("1111111111111111111111111111111111111111".to_string())
        );
    }

    #[test]
    fn parse_blame_unknown_wording_never_reads_as_traceable() {
        // Honest fallback: if git ever rewords these records, the parse must
        // degrade to "no traceback" — never to a guessed target. Each variant
        // keeps the block otherwise intact.
        let variants = [
            // No path after the sha.
            "previous 08b9ce13e3f2985c898754fea9368c91e33cfb8f\n",
            // Sha too short / not hex.
            "previous 08b9c old/old name.txt\n",
            // A differently named record (hypothetical reword).
            "previous-file 08b9ce13e3f2985c898754fea9368c91e33cfb8f old/old name.txt\n",
        ];
        for variant in variants {
            let text = BLAME_BLOCK_WITH_PREVIOUS.replace(
                "previous 08b9ce13e3f2985c898754fea9368c91e33cfb8f old/old name.txt\n",
                variant,
            );
            let lines = parse_blame(&text);
            assert_eq!(lines.len(), 1, "block still parses for {variant:?}");
            assert_eq!(
                lines[0].previous, None,
                "{variant:?} must not produce a traceback target"
            );
        }
        // `boundary` with trailing prose is a different token, not a marker.
        let text = BLAME_BLOCK_WITH_PREVIOUS.replace(
            "summary B edit1\n",
            "summary B edit1\nboundary extra words\n",
        );
        let lines = parse_blame(&text);
        assert!(!lines[0].boundary);
    }

    #[test]
    fn parse_blame_previous_resets_between_groups() {
        // A continuation header inside a group repeats the metadata; a new
        // group without `previous` must not inherit the earlier one.
        let second_group = "216636d64e858c8d25de0b86b435b9f318cead2c 2 2 1\n\
             author Probe Person\n\
             author-mail <probe@example.com>\n\
             author-time 1796719895\n\
             summary D movedline\n\
             filename new name.txt\n\
             \tmoved\n";
        let text = format!("{}{}", BLAME_BLOCK_WITH_PREVIOUS, second_group);
        let lines = parse_blame(&text);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].previous.is_some());
        assert_eq!(
            lines[1].previous, None,
            "the second group has no previous record"
        );
        assert!(!lines[1].boundary);
    }

    #[test]
    fn blame_follows_rename_with_old_previous_path() {
        let fixture = Fixture::new();
        fixture.write("old dir/a.txt", "ALPHA\nBETA\n");
        let added = fixture.commit_all("A add");
        fixture.write("old dir/a.txt", "ALPHA\nbeta\n");
        fixture.commit_all("B edit1");
        fixture.git(&["mv", "old dir/a.txt", "b.txt"]);
        fixture.commit_all("R rename");
        let read = fixture.cli();
        let path = RepoPath::new("b.txt").expect("path");

        let lines = read.blame(&path, None).expect("blame after rename");
        assert_eq!(lines.len(), 2);
        let edited = lines
            .iter()
            .find(|line| line.summary == "B edit1")
            .expect("edited line");
        let previous = edited.previous.clone().expect("traceable");
        assert_eq!(previous.id.to_hex(), added);
        // The load-bearing fact: the old path, not the current one.
        assert_eq!(previous.path, "old dir/a.txt");
        assert!(!edited.boundary);
    }

    #[test]
    fn blame_at_a_rev_names_the_path_that_commit_used() {
        // The rev argument is a *rev-path*, so the path must be the spelling that rev
        // carries. Measured on git 2.56.0.windows.2 (`.tmp/verget/probe22.log` V1/V2/V3):
        // blaming the current name at the commit that introduced the file under its old
        // name is refused — `fatal: no such path b.txt in <rev>`, rc 128 — while the same
        // blame through the name that commit used answers cleanly, boundary-marked, with
        // no previous and no parent at the root. `--follow` is not an option here (V3: the
        // new name does not exist at the rename commit either, and blame has no pathspec
        // layer to follow), so the honest contract is git's own: the caller names the
        // commit and the path *together*, which is exactly what a commit's changed-file
        // list carries. A UI that offers "blame this file at this older commit" has to pass
        // the historical spelling it read from that commit, not the working-tree path.
        let fixture = Fixture::new();
        fixture.write("old dir/a.txt", "ALPHA\nBETA\n");
        let added = fixture.commit_all("A add");
        fixture.write("old dir/a.txt", "ALPHA\nbeta\n");
        fixture.commit_all("B edit1");
        fixture.git(&["mv", "old dir/a.txt", "b.txt"]);
        fixture.commit_all("R rename");
        let read = fixture.cli();
        let added_oid = Oid::from_hex(&added).expect("oid");

        let missing = RepoPath::new("b.txt").expect("path");
        let error = read
            .blame(&missing, Some(added_oid))
            .expect_err("a name this commit never carried has no blame");
        assert_eq!(error.code, "E_BLAME_FAILED");
        assert_eq!(error.message_key, "blame.failed");

        let as_they_named_it = RepoPath::new("old dir/a.txt").expect("path");
        let at_root = read
            .blame(&as_they_named_it, Some(added_oid))
            .expect("blame at root");
        assert_eq!(at_root.len(), 2);
        assert!(
            at_root.iter().all(|line| line.boundary),
            "root commit blame is a boundary"
        );
        assert!(at_root.iter().all(|line| line.previous.is_none()));
        assert!(at_root.iter().all(|line| line.parent.is_none()));
        assert!(at_root.iter().all(|line| line.summary == "A add"));
    }

    #[test]
    fn file_history_follows_renames_newest_first() {
        let fixture = Fixture::new();
        fixture.write("old.txt", "one\n");
        fixture.commit_all("create");
        fixture.git(&["mv", "old.txt", "new.txt"]);
        fixture.commit_all("rename");
        fixture.write("new.txt", "two\n");
        let edit = fixture.commit_all("edit");
        let read = fixture.cli();
        let path = RepoPath::new("new.txt").expect("path");

        let history = read.file_history(&path, None, 10).expect("history");
        assert_eq!(
            history
                .iter()
                .map(|commit| commit.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["edit", "rename", "create"]
        );
        assert_eq!(history[0].id.to_hex(), edit);
        assert_eq!(read.file_history(&path, None, 1).expect("limited").len(), 1);

        let unborn = Fixture::new();
        assert!(
            unborn
                .cli()
                .file_history(&path, None, 5)
                .expect("unborn")
                .is_empty(),
            "no HEAD means no history"
        );
    }

    #[test]
    fn file_history_argv_keeps_original_head_form_and_adds_resolved_rev() {
        let path = RepoPath::new("a[1].txt").expect("path");
        let oid = Oid::from_hex("0123456789abcdef0123456789abcdef01234567").expect("oid");

        let scoped = file_history_argv(&path, Some(oid), 10);
        assert_eq!(scoped[0], "log");
        assert!(scoped.iter().any(|arg| arg == "--follow"));
        assert!(scoped.iter().any(|arg| arg == "--no-color"));
        assert!(scoped.iter().any(|arg| arg == "--max-count=10"));
        let dash = scoped
            .iter()
            .position(|arg| arg == "--")
            .expect("pathspec separator");
        assert_eq!(
            scoped[dash - 1],
            oid.to_hex(),
            "resolved rev is a positional before --"
        );
        assert_eq!(scoped[dash + 1], ":(literal)a[1].txt");

        let original = file_history_argv(&path, None, 10);
        let expected: Vec<String> = vec![
            "log".to_string(),
            "--follow".to_string(),
            "--no-color".to_string(),
            format!("--format={META_FORMAT}%x1e"),
            "--max-count=10".to_string(),
            "--".to_string(),
            ":(literal)a[1].txt".to_string(),
        ];
        assert_eq!(
            original, expected,
            "None keeps the original argv byte for byte"
        );
    }

    #[test]
    fn file_history_rev_limits_the_walk_to_that_branch() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        let base = fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "feature"]);
        fixture.write("a.txt", "feature\n");
        let feature = fixture.commit_all("feature edit");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("a.txt", "main\n");
        let main = fixture.commit_all("main edit");
        let read = fixture.cli();
        let path = RepoPath::new("a.txt").expect("path");

        let feature_rev = read.rev_parse("refs/heads/feature").expect("rev parse");
        assert_eq!(feature_rev.expect("feature resolves").to_hex(), feature);
        let scoped = read
            .file_history(&path, feature_rev, 10)
            .expect("scoped history");
        assert_eq!(
            scoped
                .iter()
                .map(|commit| commit.id.to_hex())
                .collect::<Vec<_>>(),
            vec![feature.clone(), base.clone()],
            "feature history must not include a commit only on main"
        );
        assert_eq!(
            read.file_history(&path, None, 10).expect("head history")[0]
                .id
                .to_hex(),
            main
        );
        assert_eq!(
            read.file_history(&path, feature_rev, 1)
                .expect("limited scoped")
                .len(),
            1
        );
        assert!(read
            .rev_parse("refs/heads/no-such-branch")
            .expect("rev parse")
            .is_none());
    }

    #[test]
    fn ahead_commits_walks_only_the_range_between_upstream_and_tip() {
        // The push preview (2.11.3) asks this of a branch that *has* an upstream, and this is
        // the only lane that answers — `GitRead::ahead_commits` defaults to not-implemented and
        // the gix adapter never overrides it, so there is no second implementation to fall
        // back to. Before this test the call passed its pretty format as a bare argv, which git
        // reads as a revision and rejects (exit 128); no test exercised the method, so the
        // preview would have failed on every repository with an upstream.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let base = fixture.commit_all("base");
        fixture.git(&["branch", "upstream"]);
        fixture.write("a.txt", "two\n");
        let first = fixture.commit_all("first ahead");
        fixture.write("a.txt", "three\n");
        let second = fixture.commit_all("second ahead");

        let oid = |hex: &str| Oid::from_hex(hex.trim()).expect("oid");
        let read = fixture.cli();
        let ahead = read
            .ahead_commits(oid(&second), oid(&base), 10)
            .expect("ahead of upstream");
        assert_eq!(
            ahead
                .iter()
                .map(|commit| commit.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["second ahead", "first ahead"],
            "newest first, and nothing the upstream already has"
        );
        assert_eq!(ahead[0].id.to_hex(), second.trim());
        assert_eq!(ahead[1].id.to_hex(), first.trim());

        // `limit + 1` is the caller's bound-for-has_more contract (session::push_preview):
        // asking for one row must return one row, not the whole range.
        assert_eq!(
            read.ahead_commits(oid(&second), oid(&base), 1)
                .expect("limited")
                .len(),
            1,
            "the limit is honoured, or has_more is a guess"
        );

        // Nothing ahead of itself: an empty answer, not an error — the preview runs before the
        // user decides anything and a branch that is up to date is the common case.
        assert!(read
            .ahead_commits(oid(&first), oid(&first), 10)
            .expect("empty range")
            .is_empty());
    }

    #[test]
    fn reflog_returns_selectors_actions_and_times() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit_all("first");
        fixture.write("a.txt", "two\n");
        let second = fixture.commit_all("second");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        let read = fixture.cli();

        let entries = read.reflog(10).expect("reflog");
        assert!(entries.len() >= 3);
        assert_eq!(entries[0].selector, "HEAD@{0}");
        assert_eq!(entries[0].action, "checkout");
        assert_eq!(entries[0].summary, "checkout: moving from main to side");
        assert_eq!(entries[0].id.to_hex(), second);
        assert!(entries[0].time > 0);

        let commit = entries
            .iter()
            .find(|entry| entry.action == "commit")
            .expect("commit entry");
        assert!(commit.summary.starts_with("commit:"));
        assert!(entries.iter().any(|entry| entry.id.to_hex() == first));
        assert!(entries.iter().any(|entry| entry.id.to_hex() == second));

        assert_eq!(read.reflog(1).expect("limited").len(), 1);
        assert!(Fixture::new().cli().reflog(5).expect("unborn").is_empty());
    }
    #[test]
    fn version_parser_handles_windows_and_apple_suffixes() {
        // Windows builds append ".windows.N", Homebrew/Apple append a suffix
        // after a space; only the leading numeric run decides support.
        assert_eq!(
            parse_git_version("git version 2.45.2.windows.1"),
            Some((2, 45))
        );
        assert_eq!(
            parse_git_version("git version 2.39.5 (Apple Git-154)"),
            Some((2, 39))
        );
        assert_eq!(parse_git_version("git version 2.30"), Some((2, 30)));
        assert_eq!(parse_git_version("git version 3.0.0"), Some((3, 0)));
        assert_eq!(parse_git_version("not a git"), None);
        assert_eq!(parse_git_version("git version "), None);
    }

    #[test]
    fn minimum_version_boundary_is_inclusive() {
        use crate::api::GitSupportDto;
        // Floor is inclusive: 2.30 is the first release with the porcelain v2
        // submodule and worktree fields the status lane depends on.
        assert_eq!(
            classify_version(MIN_GIT_MAJOR, MIN_GIT_MINOR - 1),
            GitSupportDto::Unsupported,
            "2.29 predates porcelain v2 submodules"
        );
        assert_eq!(
            classify_version(MIN_GIT_MAJOR, MIN_GIT_MINOR),
            GitSupportDto::Supported
        );
        assert_eq!(
            classify_version(RECOMMENDED_GIT_MAJOR, RECOMMENDED_GIT_MINOR - 1),
            GitSupportDto::Supported
        );
        assert_eq!(
            classify_version(RECOMMENDED_GIT_MAJOR, RECOMMENDED_GIT_MINOR),
            GitSupportDto::Recommended
        );
        assert_eq!(classify_version(3, 0), GitSupportDto::Recommended);
    }

    #[test]
    fn configured_program_wins_over_path_lookup() {
        // An empty or blank setting must not become an empty argv[0].
        assert_eq!(resolve_program(None), PathBuf::from("git"));
        assert_eq!(resolve_program(Some("   ")), PathBuf::from("git"));
        assert_eq!(resolve_program(Some("")), PathBuf::from("git"));
        assert_eq!(
            resolve_program(Some("C:/Program Files/Git/bin/git.exe")),
            PathBuf::from("C:/Program Files/Git/bin/git.exe")
        );
    }

    // --- ignored paths (DESIGN.md 2.11.1 "Ignored Files") ---

    /// Repository with one ignored path per ignore *source*, plus a tracked file
    /// that `status --ignored` must never report.
    fn ignored_fixture() -> Fixture {
        let fixture = Fixture::new();
        fixture.write(".gitignore", "build/\n*.log\nnode_modules\n");
        fixture.write("build/out.jar", "jar");
        fixture.write("app.log", "log");
        fixture.write("node_modules/left-pad/index.js", "js");
        fixture.write("pkg/.gitignore", "secret.txt\n");
        fixture.write("pkg/sub/secret.txt", "s");
        // Sibling that is NOT ignored: keeps `pkg/sub` from collapsing into one
        // directory row, which is what makes the nested rule observable.
        fixture.write("pkg/sub/readme.md", "docs");
        fixture.write("tracked.txt", "keep");
        fixture.commit_all("seed");
        // Ignored *after* the commit so the tracked file stays visible.
        fixture.write(".gitignore", "build/\n*.log\nnode_modules\ntracked.txt\n");
        fixture
    }

    #[test]
    fn ignored_files_reports_ignored_paths_only() {
        let fixture = ignored_fixture();
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        let paths: Vec<&str> = ignored.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.contains(&"build"), "{paths:?}");
        assert!(paths.contains(&"app.log"), "{paths:?}");
        assert!(paths.contains(&"node_modules"), "{paths:?}");
        assert!(paths.contains(&"pkg/sub/secret.txt"), "{paths:?}");
        assert!(!paths.contains(&"tracked.txt"), "{paths:?}");
        assert!(!paths.contains(&".gitignore"), "{paths:?}");
    }

    #[test]
    fn ignored_directories_are_flagged_and_trimmed() {
        let fixture = ignored_fixture();
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        let build = ignored
            .iter()
            .find(|f| f.path.as_str() == "build")
            .expect("build entry");
        assert!(build.directory, "collapsed directory must be flagged");
        let log = ignored
            .iter()
            .find(|f| f.path.as_str() == "app.log")
            .expect("app.log entry");
        assert!(!log.directory);
    }

    #[test]
    fn ignored_files_carry_rule_provenance() {
        let fixture = ignored_fixture();
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        let log = ignored
            .iter()
            .find(|f| f.path.as_str() == "app.log")
            .expect("app.log entry");
        assert_eq!(log.rule.file.as_deref(), Some(".gitignore"));
        assert_eq!(log.rule.line, Some(2));
        assert_eq!(log.rule.pattern.as_deref(), Some("*.log"));
        // A nested .gitignore reports the source relative to the worktree root,
        // which is the path the UI can open.
        let nested = ignored
            .iter()
            .find(|f| f.path.as_str() == "pkg/sub/secret.txt")
            .expect("pkg/sub/secret.txt entry");
        assert_eq!(nested.rule.file.as_deref(), Some("pkg/.gitignore"));
        assert_eq!(nested.rule.pattern.as_deref(), Some("secret.txt"));
        // The untracked sibling next to it is not part of the ignored listing.
        assert!(
            !ignored
                .iter()
                .any(|f| f.path.as_str() == "pkg/sub/readme.md"),
            "untracked sibling must not appear"
        );
    }

    #[test]
    fn tracked_path_is_never_listed_as_ignored() {
        // git refuses to apply ignore rules to tracked files, so a `.gitignore`
        // entry naming a tracked path changes nothing: the file stays in the
        // change list and must not appear in the ignored listing either. Claiming
        // it would offer the user a row for a file that is very much committable.
        let fixture = Fixture::new();
        fixture.write("tracked.txt", "keep");
        fixture.commit_all("seed");
        fixture.write(".gitignore", "tracked.txt\n");
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        let paths: Vec<&str> = ignored.iter().map(|f| f.path.as_str()).collect();
        assert!(!paths.contains(&"tracked.txt"), "{paths:?}");
    }

    #[test]
    fn ignored_listing_is_empty_when_nothing_is_ignored() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a");
        fixture.commit_all("seed");
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        assert!(ignored.is_empty(), "{ignored:?}");
    }

    #[test]
    fn every_visible_row_keeps_its_rule_when_the_listing_is_capped() {
        // More ignored paths than the ceiling, enumerated individually (they live
        // inside a tracked directory). The cap and the provenance query must cover
        // the same set: if they diverge the tail of the visible list is greyed out
        // with no stated reason -- the bug this read exists to remove.
        let fixture = Fixture::new();
        fixture.write(".gitignore", "*.log\n");
        fixture.write("logs/keep.txt", "tracked");
        fixture.commit_all("seed");
        for index in 0..MAX_IGNORED_FILES + 3 {
            fixture.write(&format!("logs/run{index:04}.log"), "x");
        }
        let listing = fixture.cli().ignored_files().expect("capped listing");
        assert!(listing.truncated, "rows {:?}", listing.entries.len());
        assert_eq!(listing.entries.len(), MAX_IGNORED_FILES);
        assert_eq!(listing.entries[0].path.as_str(), "logs/run0000.log");
        let missing: Vec<&str> = listing
            .entries
            .iter()
            .filter(|file| file.rule.pattern.is_none())
            .map(|file| file.path.as_str())
            .collect();
        assert!(
            missing.is_empty(),
            "capped rows lost provenance: {missing:?}"
        );
    }

    #[test]
    fn ignored_listing_survives_non_ascii_paths() {
        // The line-oriented `check-ignore -v` quotes non-ASCII paths; `-z` must not.
        let fixture = Fixture::new();
        fixture.write(".gitignore", "\u{8d44}\u{6e90}/\n");
        fixture.write("\u{8d44}\u{6e90}/\u{65e5}\u{5fd7}.log", "x");
        fixture.write("keep.txt", "keep");
        fixture.commit_all("seed");
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        let entry = ignored
            .iter()
            .find(|f| f.path.as_str().starts_with("\u{8d44}\u{6e90}"))
            .unwrap_or_else(|| panic!("unicode entry missing in {:?}", ignored));
        assert!(entry.directory);
        assert_eq!(entry.rule.pattern.as_deref(), Some("\u{8d44}\u{6e90}/"));
    }

    #[test]
    fn parse_ignored_entries_skips_change_records() {
        let text = "? untracked\u{0}! build/\u{0}! a.log\u{0}1 .M N... 100644 100644 100644 abc def m.txt\u{0}";
        let entries = parse_ignored_entries(text);
        assert_eq!(
            entries,
            vec![("build/".to_string(), true), ("a.log".to_string(), false),]
        );
    }

    #[test]
    fn parse_ignored_entries_tolerates_malformed_tokens() {
        // "!" alone and "! " with nothing after it must not panic or fabricate.
        let entries = parse_ignored_entries("!\u{0}! \u{0}!/\u{0}! x/\u{0}");
        assert_eq!(entries, vec![("x/".to_string(), true)]);
    }

    #[test]
    fn parse_check_ignore_maps_fields_in_order() {
        let text = ".gitignore\u{0}2\u{0}*.log\u{0}app.log\u{0}.gitignore\u{0}1\u{0}build/\u{0}build/\u{0}";
        let rules = parse_check_ignore_z(text);
        assert_eq!(rules.len(), 2);
        let rule = rules.get("app.log").expect("app.log rule");
        assert_eq!(rule.file.as_deref(), Some(".gitignore"));
        assert_eq!(rule.line, Some(2));
        assert_eq!(rule.pattern.as_deref(), Some("*.log"));
    }

    #[test]
    fn parse_check_ignore_drops_partial_records() {
        // A record without a line number cannot be trusted as provenance.
        let rules = parse_check_ignore_z("*.log\u{0}app.log\u{0}.gitignore\u{0}x\u{0}p\u{0}");
        assert!(rules.is_empty(), "{rules:?}");
    }

    #[test]
    fn parse_check_ignore_handles_windows_drive_source() {
        // `core.excludesFile` is absolute on Windows: colons in the source field
        // must not shift the field boundaries (fields are NUL-delimited, so they
        // cannot - this is the regression guard).
        let text = "C:\\Users\\me\\.gitignore_global\u{0}7\u{0}*.swp\u{0}notes.swp\u{0}";
        let rules = parse_check_ignore_z(text);
        let rule = rules.get("notes.swp").expect("notes.swp rule");
        assert_eq!(
            rule.file.as_deref(),
            Some("C:\\Users\\me\\.gitignore_global")
        );
        assert_eq!(rule.line, Some(7));
    }

    #[test]
    fn ignore_rules_returns_empty_for_no_paths() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a");
        fixture.commit_all("seed");
        let rules = fixture.cli().ignore_rules(&[]).expect("empty query");
        assert!(rules.is_empty());
    }

    #[test]
    fn ignore_rules_tolerates_exit_one() {
        // No path is ignored -> exit 1 with empty stdout -> empty map, not an error.
        let fixture = Fixture::new();
        fixture.write("a.txt", "a");
        fixture.commit_all("seed");
        let rules = fixture
            .cli()
            .ignore_rules(&["a.txt", "missing.txt"])
            .expect("exit 1 is a valid answer");
        assert!(rules.is_empty(), "{rules:?}");
    }

    #[test]
    fn directory_rules_resolve_for_both_path_forms() {
        // Recorded against real git: a directory rule (`build/`) is attributed to
        // the queried path whether or not the query carries the trailing slash,
        // and `check-ignore -z` echoes the queried token back as the last field.
        // Production queries the raw token from `status` (slash included) and keys
        // the map by it; this pins that trimming would still resolve the rule, so
        // an ignored directory never silently loses its provenance.
        let fixture = ignored_fixture();
        let with_slash = fixture
            .cli()
            .ignore_rules(&["build/"])
            .expect("directory query");
        let without = fixture
            .cli()
            .ignore_rules(&["build"])
            .expect("trimmed query");
        let keyed = with_slash
            .get("build/")
            .expect("raw token is echoed as the map key");
        let trimmed = without.get("build").expect("trimmed key is echoed");
        assert_eq!(keyed.file.as_deref(), Some(".gitignore"));
        assert_eq!(keyed.line, Some(1));
        assert_eq!(keyed.pattern.as_deref(), Some("build/"));
        assert_eq!(trimmed, keyed);
        // The listing itself still reports the trimmed, displayable path.
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        let build = ignored
            .iter()
            .find(|f| f.path.as_str() == "build")
            .expect("build entry");
        assert!(build.directory, "collapsed directory must be flagged");
        assert_eq!(
            build.rule.pattern.as_deref(),
            Some("build/"),
            "display path is trimmed but provenance is kept"
        );
    }

    #[test]
    fn ignored_directory_without_a_matching_rule_is_still_reported() {
        // `*.log` ignores every file inside `logs/`, so status collapses the
        // directory to a single ignored row while no rule names the directory
        // itself. The row must survive with unknown provenance: the files really
        // are invisible to commits and dropping them would hide that.
        let fixture = Fixture::new();
        fixture.write(".gitignore", "*.log");
        fixture.write("logs/a.log", "x");
        fixture.write("keep.txt", "keep");
        fixture.commit_all("seed");
        let ignored = fixture
            .cli()
            .ignored_files()
            .expect("ignored listing")
            .entries;
        let logs = ignored
            .iter()
            .find(|f| f.path.as_str() == "logs")
            .expect("logs entry");
        assert!(logs.directory, "collapsed directory must be flagged");
        // No rule names `logs` itself (only `*.log` matches its contents), so
        // `check-ignore` reports nothing and the row keeps unknown provenance.
        // The UI explains this case with its own copy ("everything inside is
        // ignored") rather than inventing a source.
        assert!(logs.rule.is_unknown(), "unexpected rule {:?}", logs.rule);
    }

    #[test]
    fn a_host_named_like_a_field_cannot_impersonate_that_field() {
        // The false positive contains_line_prefix's docs warn about: a credential
        // fill echoes the query back, so a host named `username.example` contains
        // "username=" as a substring of its own line without any helper having
        // supplied a username. Only a line-anchored match counts, and CRLF replies
        // stay tolerated because the line split strips the trailing CR.
        assert!(
            !contains_line_prefix(b"protocol=https\nhost=username.example\n\n", b"username="),
            "an echoed host is not an answer"
        );
        assert!(contains_line_prefix(
            b"protocol=https\nhost=github.com\nusername=tok-user\n",
            b"username="
        ));
        assert!(
            contains_line_prefix(b"username=\n", b"username="),
            "credential_present inspects presence, not non-emptiness"
        );
        assert!(contains_line_prefix(
            b"protocol=https\r\nhost=github.com\r\nusername=tok-user\r\n\r\n",
            b"username="
        ));
        assert!(!contains_line_prefix(b"host=github.com\n", b"username="));
        assert!(
            !contains_line_prefix(b"password=tok-secret\n", b"username="),
            "a password-only answer is not a username answer"
        );
    }

    fn clone_handle(
        policy: crate::domain::credentials::CredentialPolicy,
    ) -> crate::domain::credentials::CredentialHandle {
        // clone has no repository yet: the store is unreachable by design.
        crate::domain::credentials::CredentialHandle::new(
            None,
            crate::domain::credentials::CredentialHandle::policy_cell(policy),
            std::sync::Arc::new(std::sync::Mutex::new(
                crate::domain::credentials::SessionCredentialStore::new(),
            )),
        )
    }

    #[test]
    fn a_typed_clone_credential_wins_over_the_handle_and_pins_its_host() {
        // clone_plan's first branch: FixedCredentialSource answers for exactly the
        // URL's host (submodule.recurse reaches other URLs and must not see this
        // token). The handle below would answer Keyring — the typed credential
        // must override that, and only for the same host.
        let handle = clone_handle(crate::domain::credentials::CredentialPolicy::Keyring);
        let url = "https://github.com/org/repo.git";
        let plan = clone_plan(
            Some(&handle),
            url,
            Some(&crate::domain::credentials::SessionCredential::new(
                "tok-user",
                "tok-secret",
            )),
        );
        match plan {
            SyncCredentialPlan::SessionWith { target, credential } => {
                assert_eq!(target.key(), "https://github.com");
                assert_eq!(credential.username, "tok-user");
            }
            other => panic!("the typed credential must ride the plan: {other:?}"),
        }
        // Same source, foreign host: the gate refuses, so a submodule host never
        // receives the token (FixedCredentialSource::plan_for's contract).
        let source = crate::domain::credentials::FixedCredentialSource::new(
            url,
            crate::domain::credentials::SessionCredential::new("tok-user", "tok-secret"),
        )
        .expect("complete credential for an https URL");
        assert!(matches!(
            source.plan_for("https://gitlab.com/other/repo.git"),
            SyncCredentialPlan::SessionWithoutCredential
        ));
    }

    #[test]
    fn a_clone_credential_git_cannot_use_falls_back_to_the_handle() {
        // FixedCredentialSource::new refuses a non-https URL (no password channel
        // for ssh), so clone_plan drops through to the handle — here Keyring,
        // meaning git's own chain (the ssh agent) answers untouched.
        let handle = clone_handle(crate::domain::credentials::CredentialPolicy::Keyring);
        let plan = clone_plan(
            Some(&handle),
            "ssh://git@github.com/org/repo.git",
            Some(&crate::domain::credentials::SessionCredential::new(
                "tok-user",
                "tok-secret",
            )),
        );
        assert!(
            matches!(plan, SyncCredentialPlan::Keyring),
            "a refused typed credential must not block the handle's answer: {plan:?}"
        );
    }

    #[test]
    fn a_plain_clone_without_handle_or_credential_is_the_keyring_plan() {
        // Byte-for-byte a terminal clone: no `-c`, no env.
        let plan = clone_plan(None, "https://github.com/org/repo.git", None);
        assert!(matches!(plan, SyncCredentialPlan::Keyring));
        assert!(plan.config_args().is_empty());
        assert!(plan.env_overrides().is_empty());
    }

    #[test]
    fn clone_credentials_reach_the_plan_through_the_trait_object() {
        // The regression this guards: the router's clone lane holds
        // `Box<dyn GitClone>` (`app::router`), so only a *trait* `attach_credentials`
        // can deliver the credential policy. An adapter that defines the method
        // inherently — same name, same body — compiles, works for every call made on the
        // concrete type, and still leaves the router on the port's empty default.
        // Measured consequence of exactly that: a Session-policy clone fell back to
        // `Keyring`, whose `config_args()` is empty, so git's own helper chain answered
        // for a user who had explicitly turned it off (2.10.4 「本次不保存」).
        //
        // The attach below goes through `&mut dyn GitClone`, which a vtable resolves:
        // an inherent shadow is unreachable here, so this fails if the override is
        // dropped. Reading the plan back on the concrete type needs no spawn, because
        // the plan is the only externally visible consequence of the field.
        let url = "https://github.com/org/repo.git";

        let mut cli = GitCli::new();
        {
            let lane: &mut dyn GitClone = &mut cli;
            lane.attach_credentials(Arc::new(clone_handle(
                crate::domain::credentials::CredentialPolicy::Session,
            )));
        }
        let plan = cli.clone_plan_for(url, None);
        assert!(
            matches!(plan, SyncCredentialPlan::SessionWithoutCredential),
            "a Session-policy GitCli clone must not fall through to git's chain: {plan:?}"
        );
        assert!(
            !plan.config_args().is_empty(),
            "Session mode has to actually carry the helper reset: {plan:?}"
        );

        let mut sync = CliSync::new(Path::new("."));
        {
            let lane: &mut dyn GitClone = &mut sync;
            lane.attach_credentials(Arc::new(clone_handle(
                crate::domain::credentials::CredentialPolicy::Session,
            )));
        }
        let plan = sync.clone_plan_for(url, None);
        assert!(
            matches!(plan, SyncCredentialPlan::SessionWithoutCredential),
            "a Session-policy CliSync clone must not fall through to git's chain: {plan:?}"
        );

        // And the Keyring policy still means "git's own chain, untouched": the fix must
        // not turn Session mode on by accident for everybody.
        let mut cli = GitCli::new();
        {
            let lane: &mut dyn GitClone = &mut cli;
            lane.attach_credentials(Arc::new(clone_handle(
                crate::domain::credentials::CredentialPolicy::Keyring,
            )));
        }
        let plan = cli.clone_plan_for(url, None);
        assert!(matches!(plan, SyncCredentialPlan::Keyring), "{plan:?}");
        assert!(plan.config_args().is_empty());
        assert!(plan.env_overrides().is_empty());

        // Unattached stays honest too: a lane with no handle clones with git's chain.
        assert!(matches!(
            GitCli::new().clone_plan_for(url, None),
            SyncCredentialPlan::Keyring
        ));
    }

    /// Last component of a path, lowercased, in either separator spelling.
    ///
    /// `worktree list` prints forward-slash paths (measured on Windows:
    /// `worktree D:/item/…/wt1`) while the session hands git backslash paths, and a
    /// Windows temp directory may additionally come back 8.3-shortened for the
    /// components *above* the worktree. The worktree directory names used below are
    /// all ≤ 8 characters so the *last* component never shortens, which makes the
    /// basename the one comparison that is stable across every spelling. Full-path
    /// equality is deliberately not asserted anywhere in this lane's tests.
    fn worktree_basename(path: &str) -> String {
        path.split(['/', '\\'])
            .rfind(|segment| !segment.is_empty())
            .unwrap_or(path)
            .to_ascii_lowercase()
    }

    /// A worktree path *beside* the fixture root (never inside `.git`), as the
    /// panel would send it: absolute, native separators.
    fn sibling_worktree(fixture: &Fixture, name: &str) -> (PathBuf, String) {
        let dir = fixture.path().join(name);
        let text = dir.to_string_lossy().to_string();
        (dir, text)
    }

    /// One `worktree add` request, as the dialog's three modes map onto it.
    ///
    /// `run_hooks` is `true` for every fixture below: these are trusted scratch
    /// repositories and this lane exercises validation, classification and the registry.
    /// The hook gate is a property of the argv the builder produces and has its own tests
    /// in [`crate::domain::worktree`], so no test here needs to spell the flag out.
    fn add_request<'a>(path: &'a str, shape: WorktreeAddShape<'a>) -> WorktreeAdd<'a> {
        WorktreeAdd {
            path,
            shape,
            run_hooks: true,
        }
    }

    #[test]
    fn worktree_list_keeps_the_main_working_copy_first() {
        // The panel highlights "this tab's worktree" at index 0, and the seed
        // assertion doubles as the proof the porcelain record survived the spawn:
        // branch *and* HEAD must both be parsed from a real `worktree list`.
        let fixture = Fixture::new();
        fixture.write("a.txt", "seed");
        let seed = fixture.commit_all("seed");
        let entries = fixture.cli().list().expect("list on a fresh repo");
        assert_eq!(entries.len(), 1, "a plain clone has one worktree");
        assert_eq!(entries[0].checked_out_branch(), Some("main"));
        assert_eq!(entries[0].head.as_deref(), Some(seed.as_str()));
        assert_eq!(
            worktree_basename(&entries[0].path),
            fixture
                .path()
                .file_name()
                .expect("fixture dir name")
                .to_string_lossy()
                .to_ascii_lowercase(),
            "the entry must name the fixture's own directory: {:?}",
            entries[0].path
        );
        assert!(!entries[0].detached && !entries[0].bare);
        assert!(!entries[0].is_locked() && !entries[0].is_prunable());
    }

    #[test]
    fn worktree_add_new_branch_appears_in_the_listing() {
        // End-to-end for the dialog's happy path: builder argv → spawn → registry →
        // parser, plus the working copy really being on disk with the seed file.
        let fixture = Fixture::new();
        fixture.write("a.txt", "seed");
        let seed = fixture.commit_all("seed");
        let (dir, path) = sibling_worktree(&fixture, "wt1");
        fixture
            .cli()
            .add(&add_request(
                &path,
                WorktreeAddShape::NewBranch {
                    name: "feat",
                    start_point: None,
                },
            ))
            .expect("create feat in wt1");
        assert!(dir.join("a.txt").exists(), "the tree must be checked out");
        let entries = fixture.cli().list().expect("list after add");
        assert_eq!(entries.len(), 2, "the new worktree must be listed");
        assert!(!entries[0].is_prunable(), "a live entry is never prunable");
        let added = entries
            .iter()
            .find(|entry| entry.checked_out_branch() == Some("feat"))
            .expect("feat entry in the listing");
        assert_eq!(worktree_basename(&added.path), "wt1");
        assert!(!added.main, "only the main working copy is main");
        assert_eq!(added.head.as_deref(), Some(seed.as_str()));
        assert!(!added.detached, "`-b` checks the new branch out");
        // The branch exists as an ordinary branch, not as registry folklore.
        assert!(fixture
            .git(&["show-ref", "--verify", "--quiet", "refs/heads/feat"])
            .is_empty());
    }

    #[test]
    fn worktree_add_new_branch_honours_a_start_point() {
        // The whole reason `NewBranch` has two fields: git accepts `-b <name> -- <path>
        // <start point>` and cuts the branch there (measured on git 2.56). A shared
        // "revision" slot could only ever mean HEAD, which is the feature this lane lost.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one");
        let first = fixture.commit_all("one");
        fixture.write("a.txt", "two");
        let second = fixture.commit_all("two");
        assert_ne!(first, second, "the fixture needs two distinct commits");
        let (dir, path) = sibling_worktree(&fixture, "wt6");
        fixture
            .cli()
            .add(&add_request(
                &path,
                WorktreeAddShape::NewBranch {
                    name: "from-first",
                    start_point: Some(first.as_str()),
                },
            ))
            .expect("cut a branch at an older commit");
        let added = fixture
            .cli()
            .list()
            .expect("list")
            .into_iter()
            .find(|entry| entry.checked_out_branch() == Some("from-first"))
            .expect("the new branch is listed");
        assert_eq!(
            added.head.as_deref(),
            Some(first.as_str()),
            "the new worktree sits on the start point, not on HEAD ({second})"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).expect("checked-out file"),
            "one",
            "the checked-out tree is the start point's tree, not HEAD's"
        );
        assert_eq!(
            fixture.git(&["rev-parse", "HEAD"]),
            second,
            "the main working copy never moves"
        );
    }

    #[test]
    fn a_new_branch_at_a_missing_start_point_leaves_nothing_behind() {
        // Why the start point is *not* ref-validated in the builder: a refusal there would
        // also reject `HEAD~2` and `v1.2.3^{commit}`, and git's own failure is already
        // clean (measured: rc 128 `fatal: invalid reference: …`, no branch in
        // `git branch`, no directory, no registry entry).
        let fixture = Fixture::new();
        fixture.write("a.txt", "seed");
        fixture.commit_all("seed");
        let (dir, path) = sibling_worktree(&fixture, "wt7");
        let error = fixture
            .cli()
            .add(&add_request(
                &path,
                WorktreeAddShape::NewBranch {
                    name: "nope",
                    start_point: Some("totally-missing"),
                },
            ))
            .expect_err("git rejects the start point");
        assert_eq!(error.code, "E_INVALID_REF");
        assert_eq!(error.message_key, "refname.invalid");
        assert!(!dir.exists(), "a rejected start point leaves no directory");
        assert_eq!(fixture.cli().list().expect("list").len(), 1);
        assert!(fixture
            .git(&["for-each-ref", "--format=%(refname:short)", "refs/heads/"])
            .split_whitespace()
            .all(|name| name != "nope"));
    }

    #[test]
    fn worktree_add_of_an_occupied_branch_fails_without_side_effects() {
        // `main` is checked out in the main worktree; the classifier must turn
        // git's stderr into the actionable code, and nothing may be left behind:
        // no directory, no registry entry (measured on git 2.56 with the exact
        // argv the builder produces: rc 128, no directory created).
        let fixture = Fixture::new();
        fixture.write("a.txt", "seed");
        fixture.commit_all("seed");
        let (dir, path) = sibling_worktree(&fixture, "wt2");
        let error = fixture
            .cli()
            .add(&add_request(
                &path,
                WorktreeAddShape::Checkout { revision: "main" },
            ))
            .expect_err("main is occupied");
        assert_eq!(error.code, "E_WORKTREE_BRANCH_IN_USE");
        assert_eq!(error.message_key, "worktree.branch_in_use");
        assert!(
            error
                .context
                .as_deref()
                .unwrap_or_default()
                .contains("main"),
            "git's own line belongs in the details: {:?}",
            error.context
        );
        assert!(!dir.exists(), "a refused add leaves no directory");
        assert_eq!(fixture.cli().list().expect("list").len(), 1);
    }

    #[test]
    fn worktree_remove_refuses_a_dirty_tree_and_force_finishes_it() {
        // The removal contract (DESIGN.md 2.13.1): dirty without force is an error
        // the dialog can render ("discard changes?" → second pass with force), and
        // force actually deletes the tree from disk, not just the registry.
        let fixture = Fixture::new();
        fixture.write("a.txt", "seed");
        fixture.commit_all("seed");
        let (dir, path) = sibling_worktree(&fixture, "wt3");
        fixture
            .cli()
            .add(&add_request(
                &path,
                WorktreeAddShape::NewBranch {
                    name: "feat",
                    start_point: None,
                },
            ))
            .expect("create feat");
        std::fs::write(dir.join("notes.txt"), "work in progress").expect("dirty file");
        let error = fixture
            .cli()
            .remove(&path, false)
            .expect_err("dirty removal must be refused");
        assert_eq!(error.code, "E_WORKTREE_DIRTY");
        assert_eq!(error.message_key, "worktree.dirty");
        assert!(dir.exists(), "a refusal deletes nothing");
        fixture
            .cli()
            .remove(&path, true)
            .expect("force removes the dirty tree");
        assert!(!dir.exists(), "force deletes the directory itself");
        assert_eq!(fixture.cli().list().expect("list").len(), 1);
    }

    #[test]
    fn worktree_prune_reports_a_vanished_tree_then_forgets_it() {
        // The user deleted the directory with a file manager; the registry still
        // lists it. The dry run must promise exactly the paths (not git's
        // `worktrees/<name>` basenames), must not consume anything, and the real
        // run must return exactly what git forgot.
        let fixture = Fixture::new();
        fixture.write("a.txt", "seed");
        fixture.commit_all("seed");
        assert!(
            fixture.cli().prune(true).expect("clean dry run").is_empty(),
            "a clean repository answers empty without pruning"
        );
        let (dir, path) = sibling_worktree(&fixture, "wt4");
        fixture
            .cli()
            .add(&add_request(
                &path,
                WorktreeAddShape::Detached { revision: None },
            ))
            .expect("detached worktree");
        std::fs::remove_dir_all(&dir).expect("user deletes the tree");
        let entries = fixture.cli().list().expect("list");
        assert_eq!(entries.len(), 2, "the ghost is still registered");
        let ghost = entries
            .iter()
            .find(|entry| entry.is_prunable())
            .expect("a vanished tree is prunable (measured: no grace period)");
        let reported = fixture.cli().prune(true).expect("dry run");
        assert_eq!(reported, vec![ghost.path.clone()], "dry run names the path");
        assert_eq!(
            fixture.cli().list().expect("list").len(),
            2,
            "a dry run must not consume the registry"
        );
        let removed = fixture.cli().prune(false).expect("real prune");
        assert_eq!(removed, vec![ghost.path.clone()]);
        assert_eq!(fixture.cli().list().expect("list").len(), 1);
    }

    #[test]
    fn worktree_dangerous_requests_are_refused_before_any_spawn() {
        // Every arm here is a channel where a value reaching git would either be
        // parsed as an option or half-mutate the repository; all refusals must
        // happen inside the builder, so the repository afterwards is untouched.
        let fixture = Fixture::new();
        fixture.write("a.txt", "seed");
        fixture.commit_all("seed");
        let cli = fixture.cli();

        // Leading-dash path: git creates the branch first and *then* dies on the
        // option parse, so this must never reach it — neither add nor remove.
        for result in [
            cli.add(&add_request(
                "-evil",
                WorktreeAddShape::NewBranch {
                    name: "keep-x",
                    start_point: None,
                },
            )),
            cli.remove("-evil", false),
        ] {
            let error = result.expect_err("dash path is an option in disguise");
            assert_eq!(error.code, "E_WORKTREE_PATH_INVALID");
            assert_eq!(error.message_key, "worktree.path_leading_dash");
        }
        assert!(!fixture.path().join("-evil").exists());

        // Leading-dash branch name: same creation-before-failure channel.
        let (_dir, path) = sibling_worktree(&fixture, "wt5");
        let error = cli
            .add(&add_request(
                &path,
                WorktreeAddShape::NewBranch {
                    name: "-x",
                    start_point: None,
                },
            ))
            .expect_err("dash branch is an option in disguise");
        assert_eq!(error.code, "E_INVALID_REF");
        assert_eq!(error.message_key, "refname.leading_dash");
        assert!(
            !fixture
                .git(&["for-each-ref", "--format=%(refname:short)", "refs/heads/"])
                .split_whitespace()
                .any(|name| name == "-x"),
            "the refusal must precede branch creation, not undo it"
        );

        // A path inside the admin directory: measured to *succeed* in git, which is
        // exactly why the client refuses it.
        let inside = fixture.path().join(".git").join("sub");
        let error = cli
            .add(&add_request(
                &inside.to_string_lossy(),
                WorktreeAddShape::NewBranch {
                    name: "keep-x",
                    start_point: None,
                },
            ))
            .expect_err("the admin directory is not a home for worktrees");
        assert_eq!(error.code, "E_WORKTREE_PATH_INVALID");
        assert_eq!(error.message_key, "worktree.path_in_git_dir");
        assert!(!inside.exists());

        // A revision whose role is unknown used to be the fourth runtime refusal. It is
        // gone: the shape type says what a value is *for*, so no request can mean "add with
        // a value we cannot classify" — which is the code path where git invents a branch
        // named after the directory. The `wt5` directory above therefore still does not
        // exist: every refusal in this test happened inside the builder.
        assert!(!_dir.exists());

        // Nothing above survived to the repository at all.
        assert_eq!(cli.list().expect("list").len(), 1);
    }

    // ---- GitRead::tree_entries: the 「取得此版本」 pre-flight channel. ----
    //
    // The parser's rules are proven in `domain::restore`'s tests over captured
    // bytes; these tests cover the four decisions that only exist once a real git
    // is spawned: what the exit status means, that the batch keeps its alignment
    // through a real stdio round trip, that a question which cannot be asked is an
    // `Err`, and that the answer is per *name* rather than per pattern.

    /// Commit whose tree holds one file, one directory and one gitlink.
    ///
    /// The gitlink is written with `update-index --cacheinfo` rather than
    /// `submodule add` because the test needs one property, not a submodule: a
    /// 160000 index entry. Measured (`.tmp/verget/probe30.log` Y1-Y4 on git
    /// 2.56.0.windows.2) that the entry is accepted, survives `write-tree` and
    /// `commit` with an oid the repository has never seen, and then answers
    /// `submodule` on this channel — so the fixture stays one repository and the
    /// mode is still the real thing. The oid below is `0…001`: syntactically a
    /// v1 oid, and deliberately not resolvable here.
    fn seed_tree(fixture: &Fixture) -> Oid {
        fixture.write("a.txt", "a\n");
        fixture.write("sub/s.txt", "s\n");
        fixture.commit_all("files");
        fixture.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000,0000000000000000000000000000000000000001,linked",
        ]);
        fixture.git(&["commit", "-q", "-m", "gitlink"]);
        Oid::from_hex(&fixture.git(&["rev-parse", "HEAD"])).expect("fixture oid")
    }

    fn answers(entries: &TreeEntries) -> Vec<(String, restore::TreeEntry)> {
        entries
            .entries
            .iter()
            .map(|(path, kind)| (path.to_string(), *kind))
            .collect()
    }

    fn repo_path(value: &str) -> RepoPath {
        RepoPath::new(value).expect("fixture path")
    }

    #[test]
    fn tree_entries_distinguishes_file_folder_submodule_and_absence() {
        let fixture = Fixture::new();
        let commit = seed_tree(&fixture);
        let read = fixture.cli();
        let paths = [
            repo_path("a.txt"),
            repo_path("sub"),
            repo_path("linked"),
            repo_path("never-committed.txt"),
        ];

        let batch = read.tree_entries(commit, &paths).expect("batch check");

        // Request order is what the caller indexes by, so it is asserted rather
        // than assumed, and the count is what the port contract promises.
        assert_eq!(
            answers(&batch),
            vec![
                ("a.txt".to_string(), restore::TreeEntry::File),
                // A directory answers `tree` (probe26 A7), which is the refusal,
                // not an absence and not "the directory's files".
                ("sub".to_string(), restore::TreeEntry::Folder),
                ("linked".to_string(), restore::TreeEntry::Submodule),
                (
                    "never-committed.txt".to_string(),
                    restore::TreeEntry::Absent
                ),
            ]
        );
    }

    #[test]
    fn tree_entries_answers_a_repeated_selection_twice_with_the_same_value() {
        // The port allows a duplicate request path (the UI may select the same row
        // twice); the pairing carries the path precisely so a duplicate cannot
        // shift the rest of the batch by one.
        let fixture = Fixture::new();
        let commit = seed_tree(&fixture);
        let batch = fixture
            .cli()
            .tree_entries(
                commit,
                &[repo_path("a.txt"), repo_path("a.txt"), repo_path("sub")],
            )
            .expect("batch check");
        assert_eq!(
            answers(&batch),
            vec![
                ("a.txt".to_string(), restore::TreeEntry::File),
                ("a.txt".to_string(), restore::TreeEntry::File),
                ("sub".to_string(), restore::TreeEntry::Folder),
            ]
        );
    }

    #[test]
    fn tree_entries_matches_names_not_patterns() {
        // The port's "exact paths only" rule, measured on the real channel: a
        // pathspec-shaped selection is answered for the name the user clicked
        // (probe26 A6: `g[1].txt` resolves, so `<rev>:<path>` has no glob layer).
        // A glob that *would* match files is still absent — which is the point: the
        // engine refuses it instead of quietly restoring what it expands to.
        let fixture = Fixture::new();
        fixture.write("g[1].txt", "one\n");
        fixture.write("plain.txt", "plain\n");
        let commit = Oid::from_hex(&fixture.commit_all("bracketed")).expect("fixture oid");

        let batch = fixture
            .cli()
            .tree_entries(
                commit,
                &[
                    repo_path("g[1].txt"),
                    repo_path("g*.txt"),
                    repo_path("*(literal)plain.txt"),
                    repo_path("plain.txt"),
                ],
            )
            .expect("batch check");

        assert_eq!(
            answers(&batch),
            vec![
                ("g[1].txt".to_string(), restore::TreeEntry::File),
                ("g*.txt".to_string(), restore::TreeEntry::Absent),
                (
                    "*(literal)plain.txt".to_string(),
                    restore::TreeEntry::Absent
                ),
                ("plain.txt".to_string(), restore::TreeEntry::File),
            ]
        );
    }

    #[test]
    fn tree_entries_matches_non_ascii_names_byte_for_byte() {
        // probe27 C1/C2: a ` missing` echo is raw UTF-8, not the quoted form, and
        // `core.quotePath` changes nothing — so the byte-equality the parser insists
        // on holds for a Chinese name. A name that is *not* in the commit still has
        // to come back absent rather than desynchronise the batch.
        let fixture = Fixture::new();
        fixture.write("说明.txt", "docs\n");
        fixture.write("目录/文件.txt", "inside\n");
        let commit = Oid::from_hex(&fixture.commit_all("cjk")).expect("fixture oid");

        let batch = fixture
            .cli()
            .tree_entries(
                commit,
                &[
                    repo_path("说明.txt"),
                    repo_path("目录/文件.txt"),
                    repo_path("缺失.txt"),
                ],
            )
            .expect("batch check");

        assert_eq!(
            answers(&batch),
            vec![
                ("说明.txt".to_string(), restore::TreeEntry::File),
                ("目录/文件.txt".to_string(), restore::TreeEntry::File),
                ("缺失.txt".to_string(), restore::TreeEntry::Absent),
            ]
        );
    }

    #[test]
    fn tree_entries_asks_for_a_path_named_like_the_absence_word() {
        // A file literally called `missing` makes the echo
        // `<oid>:missing missing`. probe27 C6 measured the double token verbatim;
        // the test pins that the adapter's answer is `File`, i.e. the parser tested
        // the shape from the end rather than reading the name.
        let fixture = Fixture::new();
        fixture.write("missing", "present\n");
        let commit = Oid::from_hex(&fixture.commit_all("named missing")).expect("fixture oid");

        let batch = fixture
            .cli()
            .tree_entries(commit, &[repo_path("missing")])
            .expect("batch check");
        assert_eq!(
            answers(&batch),
            vec![("missing".to_string(), restore::TreeEntry::File)]
        );
    }

    #[test]
    fn tree_entries_keeps_alignment_across_a_multi_buffer_payload() {
        // 2 000 paths is the figure probe26 A10 measured, and it is not a round
        // number for its own sake: a `<oid>:<name>\n` record is 51 bytes at this
        // name length, so 2 000 of them are ~100 KB — past both the 64 KiB pipe
        // buffer the payload travels through and the same buffer the answers come
        // back on. It is the first size at which a lost or duplicated answer line
        // becomes possible, so it is the size the adapter is tested at. One absent
        // name rides along to prove the count invariant holds at scale.
        const PATH_COUNT: usize = 2_000;
        let fixture = Fixture::new();
        let mut paths: Vec<RepoPath> = Vec::with_capacity(PATH_COUNT + 1);
        for index in 0..PATH_COUNT {
            let name = format!("bulk/p{index:04}.txt");
            fixture.write(&name, "line\n");
            paths.push(repo_path(&name));
        }
        let commit = Oid::from_hex(&fixture.commit_all("bulk")).expect("fixture oid");
        paths.push(repo_path("bulk/absent.txt"));

        let batch = fixture
            .cli()
            .tree_entries(commit, &paths)
            .expect("batch check");

        assert_eq!(batch.entries.len(), PATH_COUNT + 1);
        assert!(batch
            .entries
            .iter()
            .take(PATH_COUNT)
            .all(|(_, kind)| *kind == restore::TreeEntry::File));
        assert_eq!(batch.entries[PATH_COUNT].1, restore::TreeEntry::Absent);
        assert_eq!(batch.entries[PATH_COUNT].0.as_str(), "bulk/absent.txt");
    }

    #[test]
    fn tree_entries_treats_an_empty_selection_as_an_empty_answer() {
        // Nothing selected is not a failure, and the probe line still has to be
        // answered for the commit to exist (an unborn HEAD must not read as "all
        // absent"). Measured shape of the whole exchange: one query in, one line
        // out, rc 0 (probe26 A9).
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let commit = Oid::from_hex(&fixture.commit_all("seed")).expect("fixture oid");
        let batch = fixture
            .cli()
            .tree_entries(commit, &[])
            .expect("empty batch");
        assert!(batch.entries.is_empty());
    }

    #[test]
    fn tree_entries_reports_an_unresolvable_commit_instead_of_absence() {
        // The single most important failure of this lane: answering `Absent` here
        // tells the user "that file was never in this commit" about every path they
        // selected. The commit-existence probe line is what turns this into an Err.
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let commit = Oid::from_hex(&fixture.commit_all("seed")).expect("fixture oid");
        let ghost = Oid::from_hex(&"d".repeat(40)).expect("valid-shaped oid");

        let error = fixture
            .cli()
            .tree_entries(ghost, &[repo_path("a.txt")])
            .expect_err("unknown commit is not an absence");
        assert_eq!(error.code, E_UNKNOWN_REVISION);
        assert_eq!(error.message_key, "revision.unknown");
        // And the real commit still answers, so the repository itself is fine.
        assert_eq!(
            answers(
                &fixture
                    .cli()
                    .tree_entries(commit, &[repo_path("a.txt")])
                    .unwrap()
            ),
            vec![("a.txt".to_string(), restore::TreeEntry::File)]
        );
    }

    #[test]
    fn tree_entries_reports_a_non_commit_object_as_an_unresolvable_revision() {
        // The probe line is `<oid>^{commit}`, so a tree, blob or unpeelable tag oid
        // does not resolve at all — measured here (and consistent with probe15 C2,
        // where only a real commit answers `<oid> commit <size>`). That is the
        // honest sentence: "this repository has no commit by that name", rather
        // than "that name is not a commit", which the user cannot act on because
        // every row they click is a commit. It also proves the peel is load-bearing:
        // the same query without `^{commit}` answers `<oid> tree <size>` and then
        // reports every selected path as absent.
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("seed");
        let tree = Oid::from_hex(&fixture.git(&["rev-parse", "HEAD^{tree}"])).expect("tree oid");

        let error = fixture
            .cli()
            .tree_entries(tree, &[repo_path("a.txt")])
            .expect_err("a tree is not a commit");
        assert_eq!(error.code, E_UNKNOWN_REVISION);
        assert_eq!(error.message_key, "revision.unknown");
    }

    #[test]
    fn tree_entries_outside_a_repository_fails_rather_than_answering() {
        // probe27 C9: `cat-file --batch-check` outside any repository is the one
        // measured non-zero exit on this channel (rc 128). It must surface as the
        // repository error the app already knows how to explain, not as an empty or
        // all-absent batch — and the exit status is the only thing telling them
        // apart, since an all-absent batch exits 0 (probe26 A3).
        let dir = tempfile::tempdir().expect("tempdir");
        let inside = Command::new("git")
            .current_dir(dir.path())
            .args(["rev-parse", "--is-inside-work-tree"])
            .output()
            .expect("spawn git");
        assert!(
            !inside.status.success(),
            "test needs a directory that is not inside any repository"
        );

        let error = CliGit::new(dir.path())
            .tree_entries(
                Oid::from_hex(&"a".repeat(40)).expect("valid-shaped oid"),
                &[repo_path("a.txt")],
            )
            .expect_err("no repository is not an empty answer");
        assert_eq!(error.code, "E_NOT_A_REPOSITORY");
    }

    #[test]
    fn entry_modes_reads_exec_regular_and_untracked_modes() {
        // The cli read lane must answer the mode question the patch lanes ask:
        // a staged `--chmod=+x` (measured to record 100755 on this platform,
        // `.tmp/mode-wt/probe.log` P5) has to come back Executable from all
        // three sources, or the exported patch records the wrong permission.
        // Fails if `ls-tree`/`ls-files` parsing drops the mode or the Worktree
        // arm consults the filesystem for a tracked path (NTFS has no exec bit:
        // the file on disk reads 644 while all three sources must say 755).
        let fixture = Fixture::new();
        fixture.write("plain.txt", "plain\n");
        fixture.write("exec.sh", "#!/bin/sh\n");
        fixture.commit_all("files");
        fixture.git(&["update-index", "--chmod=+x", "exec.sh"]);
        fixture.git(&["commit", "-q", "-m", "modes"]);
        let commit = Oid::from_hex(&fixture.git(&["rev-parse", "HEAD"])).expect("oid");
        fixture.write("new.txt", "new\n");

        let paths: Vec<RepoPath> = ["plain.txt", "exec.sh", "new.txt", "missing.txt"]
            .into_iter()
            .map(repo_path)
            .collect();
        let refs: Vec<&RepoPath> = paths.iter().collect();
        let cli = fixture.cli();
        let answers = |source| {
            let modes = cli.entry_modes(&refs, source).expect("entry_modes");
            [
                ("plain.txt", modes.get("plain.txt").copied()),
                ("exec.sh", modes.get("exec.sh").copied()),
                ("new.txt", modes.get("new.txt").copied()),
                ("missing.txt", modes.get("missing.txt").copied()),
            ]
        };
        // Two tables, because the sources genuinely differ: an untracked path has
        // no mode in a commit tree or in the index — the gix lane documents the
        // same shape (`new.txt` answers `None` for Commit/Index and `Regular` for
        // Worktree), and `entry_modes_agrees_with_the_cli_lane` pins that the two
        // lanes never disagree. One shared table would have been a third answer.
        let tracked = [
            ("plain.txt", Some(IndexMode::Regular)),
            ("exec.sh", Some(IndexMode::Executable)),
            ("new.txt", None),
            ("missing.txt", None),
        ];
        assert_eq!(answers(ModeSource::Commit(commit)), tracked);
        assert_eq!(answers(ModeSource::Index), tracked);
        let mut with_new = tracked;
        with_new[2] = ("new.txt", Some(IndexMode::Regular));
        assert_eq!(answers(ModeSource::Worktree), with_new);

        // Unknown revision: the empty map, not an error and not a fake answer
        // (the gix lane's `find_commit` failure degrades the same way, and the
        // parity is asserted lane-for-lane in the gix test module).
        let bogus = Oid::from_hex(&"d".repeat(40)).expect("valid-shaped oid");
        assert!(cli
            .entry_modes(&refs, ModeSource::Commit(bogus))
            .expect("bogus revision")
            .is_empty());
        assert!(cli
            .entry_modes(&[], ModeSource::Index)
            .expect("empty batch")
            .is_empty());
    }

    #[test]
    fn entry_modes_parsers_ignore_rows_that_carry_no_file_mode() {
        // Pure-decision tests over the measured `-z` byte shapes
        // (`.tmp/mode-wt2/probe3.log` L3/L4): directories, gitlinks and
        // unmerged stages must never inject a mode, and a mode-changing file
        // named like a header must not be confused with one (parsing anchors on
        // record structure, never on user text).
        let mut modes = BTreeMap::new();
        parse_ls_tree_z(
            // One `-z` record stream, terminated with `\x00` rather than `\0`:
            // a hex escape takes exactly two digits, so the next record's leading
            // mode digit cannot be absorbed into the terminator the way `\0` +
            // `100755` reads as an octal escape (which rustc has never accepted).
            // Byte-identical to the joined record stream the probe measured.
            b"100644 blob aaa\tf.txt\x00\
               100755 blob bbb\trun.sh\x00\
               120000 blob ccc\tlink\x00\
               040000 tree ddd\tsub\x00\
               160000 commit eee\tlinked\x00",
            &mut modes,
        );
        assert_eq!(modes.get("f.txt"), Some(&IndexMode::Regular));
        assert_eq!(modes.get("run.sh"), Some(&IndexMode::Executable));
        assert_eq!(modes.get("link"), Some(&IndexMode::Symlink));
        assert!(!modes.contains_key("sub"), "a directory has no file mode");
        assert!(!modes.contains_key("linked"), "a gitlink is not a file");

        let mut modes = BTreeMap::new();
        parse_ls_files_s_z(
            b"100644 aaa 0\tf.txt\x00\
               100755 bbb 0\trun.sh\x00\
               100644 ccc 1\tmerged.txt\x00",
            &mut modes,
        );
        assert_eq!(modes.get("f.txt"), Some(&IndexMode::Regular));
        assert_eq!(modes.get("run.sh"), Some(&IndexMode::Executable));
        assert!(
            !modes.contains_key("merged.txt"),
            "unmerged stages have no stage-0 answer"
        );
    }

    #[test]
    fn entry_modes_pathspec_chunks_stay_under_the_argv_budget() {
        // One chunk per path would defeat the batch; one chunk for a 100 000-
        // path batch would blow the 32,767-char Windows command line. The
        // assertion pins both ends: the joined size stays within budget and a
        // small batch remains a single spawn.
        let small: Vec<RepoPath> = (0..10).map(|i| repo_path(&format!("f{i}.txt"))).collect();
        let small_refs: Vec<&RepoPath> = small.iter().collect();
        assert_eq!(chunk_pathspecs_for_argv(&small_refs).len(), 1);

        let big: Vec<RepoPath> = (0..3_000)
            .map(|i| repo_path(&format!("deep/dir/{i}/file-with-a-longish-name-{i}.rs")))
            .collect();
        let big_refs: Vec<&RepoPath> = big.iter().collect();
        let chunks = chunk_pathspecs_for_argv(&big_refs);
        assert!(chunks.len() > 1, "a big batch must split");
        let total: usize = chunks.iter().map(|chunk| chunk.len()).sum();
        assert_eq!(total, big.len(), "no path may be dropped or duplicated");
        for chunk in &chunks {
            let joined: usize = chunk.iter().map(|spec| spec.len() + 3).sum();
            assert!(joined <= MODE_ARGV_BUDGET, "chunk over budget: {joined}");
        }
    }

    /// The raw text a `git fsmonitor--daemon status` answers from inside `dir`, both
    /// streams — the same feed [`CliGit::probe_watcher`] gives the matchers, so the test
    /// and the lane read the question the same way (`.tmp/r81u-probe.log`: the phrase
    /// lands on stdout, rc 0 watching / rc 1 not watching).
    fn daemon_status_text(dir: &Path) -> String {
        let output = Command::new("git")
            .current_dir(dir)
            .args(FSMONITOR_STATUS_ARGV)
            .output()
            .expect("spawn git fsmonitor--daemon status");
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    /// The daemon appears and disappears asynchronously (the start happens inside a
    /// status spawn, the stop inside a child process), so every watching assertion
    /// polls with a deadline rather than trusting one snapshot.
    fn wait_daemon_watch(dir: &Path, want_watching: bool) -> bool {
        for _ in 0..50 {
            let text = daemon_status_text(dir);
            if want_watching && daemon_reports_watching(&text) {
                return true;
            }
            if !want_watching && daemon_reports_not_watching(&text) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    }

    /// Belt-and-braces daemon cleanup for tests that may have left one running:
    /// stopping an already-stopped daemon exits 1 harmlessly
    /// (`watchlane::FSMONITOR_STOP_ARGV`'s doc), and the stop must be issued from
    /// *inside* the repository (`.tmp/r81p2-handles.log`: the daemon's command line
    /// carries no repo path). A daemon still holding the worktree open would poison
    /// the TempDir removal and every later test on Windows.
    fn ensure_daemon_stopped(dir: &Path) {
        try_git(dir, &FSMONITOR_STOP_ARGV);
        assert!(
            wait_daemon_watch(dir, false),
            "a daemon survived the test's stop attempt"
        );
        // Let the exited daemon release its handle before the TempDir drop races it.
        std::thread::sleep(std::time::Duration::from_millis(200));
    }

    /// Installs a `core.fsmonitor` hook script at the repository root and points the
    /// config at it — the "foreign watcher" shape measured in
    /// `.tmp/r81q2-neutralise.log` / `.tmp/r81r-brokenhook.log` (the relative
    /// `./name.sh` spelling is what those probes confirmed git resolves).
    ///
    /// The script itself carries **no path literal**: like [`install_pull_hooks`] it
    /// resolves its own destination through `git rev-parse --absolute-git-dir`, so the
    /// marker lands inside `.git` — outside the worktree, where a watcher's own index
    /// bookkeeping can never produce it by accident. Extension-less with a `sh` shebang
    /// and no chmod: msys derives the execute bit from the ACL
    /// (`.tmp/hookexec-1212/out6.log` A1 fires untouched).
    fn install_fsmonitor_hook(fixture: &Fixture, rel: &str, script: &str) {
        std::fs::write(fixture.path().join(rel), script).expect("write fsmonitor hook");
        fixture.git(&["config", "core.fsmonitor", &format!("./{rel}")]);
    }

    fn hook_marker_text(fixture: &Fixture) -> String {
        std::fs::read_to_string(fixture.git_dir().join(HOOK_MARKER)).unwrap_or_default()
    }

    fn clear_hook_marker(fixture: &Fixture) {
        let path = fixture.git_dir().join(HOOK_MARKER);
        let _ = std::fs::remove_file(path);
    }

    /// The lane's central negative: an un-attached `CliGit` spawns no probe and reads
    /// exactly what it always read, and the attached lane demonstrably does run its
    /// one-shot probe — so the absence assertion above cannot be an artefact of a lane
    /// that never injects at all. The env *contents* are pinned by the next test;
    /// the trace records argv only, never environment, so "the status spawn carried
    /// the pair" is observable here solely through the probe line.
    #[test]
    fn an_unattached_lane_spawns_no_probe_while_an_attached_lane_probes_exactly_once() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.commit_all("base");
        fixture.write("b.txt", "b changed\n");
        fixture.write("new.txt", "new\n");

        let probe_args: Vec<String> = FSMONITOR_STATUS_ARGV
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let registry = crate::domain::trace::TraceRegistry::new();

        let plain = fixture.cli();
        GitRead::set_trace_sink(&plain, registry.sink_for(11));
        let plain_rows = triples(&plain.status().expect("un-attached status"));
        let lines = registry
            .snapshot_for(11)
            .expect("sink_for creates the store")
            .lines;
        assert!(
            lines.iter().all(|line| line.args != probe_args),
            "an un-attached lane must never ask the daemon: {lines:?}"
        );

        let mut watched = fixture.cli();
        watched.attach_watch_policy(WatchPolicy::fixed(false));
        GitRead::set_trace_sink(&watched, registry.sink_for(12));
        let watched_rows = triples(&watched.status().expect("attached-off status"));
        assert_eq!(
            watched_rows, plain_rows,
            "attaching a policy must not change what status reports"
        );
        let lines = registry.snapshot_for(12).expect("store").lines;
        let probes: Vec<&crate::domain::trace::TraceLine> = lines
            .iter()
            .filter(|line| line.args == probe_args)
            .collect();
        assert_eq!(
            probes.len(),
            1,
            "the first injected read asks the daemon exactly once: {lines:?}"
        );
    }

    /// Off means `core.fsmonitor=false` reaches the spawn through the config-env
    /// channel, proven twice: against the literal pair [`CliGit::watch_env`] returns
    /// (order fixed by git's positional channel), and behaviourally — a repository's
    /// own watcher hook fires for an un-attached status and goes silent once the
    /// switch-off spawn carries the pair (`.tmp/r81q2-neutralise.log`: `false`
    /// silences the foreign hook while every answer stays correct).
    #[test]
    fn the_off_switch_reaches_git_through_the_config_env_and_silences_a_watcher_hook() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        install_fsmonitor_hook(
            &fixture,
            "fire.sh",
            &format!(
                "#!/bin/sh\nprintf 'FIRED\\n' >> \"$(git rev-parse --absolute-git-dir)/{}\"\nexit 0\n",
                HOOK_MARKER
            ),
        );
        // The hook script is *committed*: an untracked script would ride every status
        // assertion below as a spurious untracked row. Firing it during this commit is
        // harmless (exit 0), and the spawn that would record a firing is the control
        // below — but the commit's own refreshes may have written the marker, so it is
        // cleared just before the control.
        fixture.commit_all("base");
        fixture.write("a.txt", "changed\n");

        // Positive control: with no lane at all the hook runs — otherwise the silent
        // assertion below would pass on a machine where the hook never fires anyway.
        clear_hook_marker(&fixture);
        let rows = triples(&fixture.cli().status().expect("status with foreign hook"));
        assert_eq!(
            rows,
            vec![("a.txt".to_string(), Stage::Unstaged, ChangeKind::Modified)]
        );
        assert!(
            !hook_marker_text(&fixture).is_empty(),
            "the hook must fire un-injected"
        );

        let mut read = fixture.cli();
        read.attach_watch_policy(WatchPolicy::fixed(false));
        let env = read.watch_env();
        assert_eq!(
            env,
            vec![
                ("GIT_CONFIG_KEY_0".to_string(), "core.fsmonitor".to_string()),
                ("GIT_CONFIG_VALUE_0".to_string(), "false".to_string()),
                ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
            ],
            "off injects exactly the boolean false through the positional channel"
        );
        // The probe inside watch_env above ran *without* injection (that is the point
        // of it) and may or may not have fired the hook on the way; clear whatever it
        // left so only the injected status spawn below can append.
        clear_hook_marker(&fixture);
        let rows = triples(&read.status().expect("status with switch off"));
        assert_eq!(
            rows,
            vec![("a.txt".to_string(), Stage::Unstaged, ChangeKind::Modified)],
            "neutralising the watcher must not cost a single answer"
        );
        assert!(
            hook_marker_text(&fixture).is_empty(),
            "core.fsmonitor=false must silence the repository's watcher hook"
        );
    }

    /// The ownership derivation, end to end: a repository measured `NotWatching` whose
    /// daemon appears after our first injected read is *ours* and `stop_watch_lane`
    /// stops it; a daemon somebody else started is left running no matter what the
    /// lane does (`.tmp/r81p2-handles.log`: stop must come from inside the repo, so
    /// both halves of this assert through a plain `Command` in `dir`).
    #[test]
    fn an_attached_on_lane_owns_the_daemon_it_started_and_leaves_a_foreign_daemon_alone() {
        // Repo A: no fsmonitor config, no daemon — the injection starts the watcher.
        let own = Fixture::new();
        own.write("a.txt", "a\n");
        own.commit_all("base");
        let mut read = own.cli();
        read.attach_watch_policy(WatchPolicy::fixed(true));
        own.write("a.txt", "changed\n");
        assert_eq!(
            triples(&read.status().expect("status with watch on")),
            vec![("a.txt".to_string(), Stage::Unstaged, ChangeKind::Modified)]
        );
        assert!(
            wait_daemon_watch(own.path(), true),
            "the injected status spawn must have started the daemon"
        );
        read.stop_watch_lane();
        assert!(
            wait_daemon_watch(own.path(), false),
            "a daemon our own injection started must not outlive stop_watch_lane"
        );
        ensure_daemon_stopped(own.path());

        // Repo B: the daemon predates us — foreign, and not ours to stop.
        let foreign = Fixture::new();
        foreign.write("a.txt", "a\n");
        foreign.commit_all("base");
        foreign.git(&["fsmonitor--daemon", "start"]);
        assert!(
            wait_daemon_watch(foreign.path(), true),
            "the externally started daemon must report watching before the lane runs"
        );
        let mut read = foreign.cli();
        read.attach_watch_policy(WatchPolicy::fixed(true));
        foreign.write("a.txt", "changed\n");
        assert_eq!(
            triples(&read.status().expect("status beside a foreign daemon")),
            vec![("a.txt".to_string(), Stage::Unstaged, ChangeKind::Modified)]
        );
        assert_eq!(
            read.watch.as_ref().expect("lane attached").capability.get(),
            Capability::Watching,
            "the probe must record the daemon that was already running"
        );
        read.stop_watch_lane();
        assert!(
            daemon_reports_watching(&daemon_status_text(foreign.path())),
            "stop_watch_lane must leave a daemon it did not start running"
        );
        ensure_daemon_stopped(foreign.path());
    }

    /// The correctness guarantee the whole injection rests on
    /// (`.tmp/r81r-brokenhook.log`, exit-7 arm "AGREES", rows=3 = ground truth): with
    /// the switch on, a repository whose watcher hook is broken still reports every
    /// modification, deletion and untracked file through `status` — a watcher, working
    /// or broken, is never allowed to hide a change.
    #[test]
    fn a_broken_fsmonitor_hook_still_reports_every_change_when_the_watch_switch_is_on() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.write("c.txt", "c\n");
        install_fsmonitor_hook(&fixture, "broken.sh", "#!/bin/sh\nexit 7\n");
        // The hook is committed before the three changes so the ground truth is
        // exactly three rows — the script itself must not pose as a fourth
        // (`.tmp/r81r-brokenhook.log` staged its watcher scripts the same way).
        fixture.commit_all("base");
        fixture.write("a.txt", "a changed\n");
        fixture.remove("b.txt");
        fixture.write("new.txt", "new\n");

        let mut read = fixture.cli();
        read.attach_watch_policy(WatchPolicy::fixed(true));
        let rows = triples(&read.status().expect("status over a broken hook"));
        assert_eq!(
            rows,
            vec![
                ("a.txt".to_string(), Stage::Unstaged, ChangeKind::Modified),
                ("b.txt".to_string(), Stage::Unstaged, ChangeKind::Deleted),
                (
                    "new.txt".to_string(),
                    Stage::Unstaged,
                    ChangeKind::Untracked
                ),
            ],
            "three changes in, three rows out, whatever the hook exits with"
        );
        // If the probe happened to answer NotWatching, the `true` injection may have
        // started a real daemon over the broken hook; never leave one for the TempDir.
        read.stop_watch_lane();
        ensure_daemon_stopped(fixture.path());
    }

    /// Structural pin on the one status-shaped spawn deliberately left alone:
    /// `submodule status` must keep its exact argv (no `-c`, no extra argument), and
    /// the listing must still work on a repository without any submodule. The trace
    /// records argv but not environment, so "no `GIT_CONFIG_*` rides this spawn" is
    /// NOT MEASURED here — it is the caller's choice the injection sites make
    /// (this spawn calls [`CliGit::run`], which takes no env at all).
    #[test]
    fn submodule_status_keeps_its_argv_and_receives_no_watch_injection() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");

        let read = fixture.cli();
        let registry = crate::domain::trace::TraceRegistry::new();
        GitRead::set_trace_sink(&read, registry.sink_for(13));
        read.submodule_listing()
            .expect("a plain repo still lists (empty) submodules");
        let lines = registry.snapshot_for(13).expect("store").lines;
        let submodule_lines: Vec<&crate::domain::trace::TraceLine> = lines
            .iter()
            .filter(|line| line.args.first().map(String::as_str) == Some("submodule"))
            .collect();
        assert_eq!(
            submodule_lines
                .iter()
                .map(|line| line.args.clone())
                .collect::<Vec<_>>(),
            vec![vec!["submodule".to_string(), "status".to_string()]],
            "the submodule spawn stays exactly `git submodule status`"
        );
    }
}

/// EOL adapter framing tests: pure decisions over measured byte fixtures, no
/// spawns (the spawning behaviour they encode is probed in `.tmp/eol35`–
/// `.tmp/eol38` and documented on the port).
#[cfg(test)]
mod eol_adapter_tests {
    use super::{config_get_answer, fold_attr_chunk, GitOutput};
    use crate::domain::eol::{EolAttr, EolAttributes, TextAttr};
    use crate::domain::ids::RepoPath;

    fn path(value: &str) -> RepoPath {
        RepoPath::new(value).expect("fixture path")
    }

    fn output(code: Option<i32>, stdout: &[u8], stderr: &str) -> GitOutput {
        GitOutput {
            success: code == Some(0),
            code,
            stdout: stdout.to_vec(),
            stderr: stderr.to_string(),
            command: "test".to_string(),
            // Fixtures describe an already-finished child, so the only honest duration
            // is zero: a non-zero number here would be a made-up measurement and the
            // tests that read it would be asserting on a constant.
            duration_ms: 0,
        }
    }

    /// Probe `eol35` `A_f.txt`, byte for byte: `* text=auto` in the root
    /// `.gitattributes`, three records in command-line attribute order.
    const F_TXT_STREAM: &[u8] =
        b"f.txt\0text\0auto\0f.txt\0eol\0unspecified\0f.txt\0crlf\0unspecified\0";

    /// Probe `eol36` `B_mixed`: the 17 bytes flushed before the rc=128 fatal.
    const PARTIAL_STREAM: &[u8] = b"a.mac\0text\0unset\0";

    fn stream(rows: &[(&str, &str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (p, name, value) in rows {
            out.extend_from_slice(p.as_bytes());
            out.push(0);
            out.extend_from_slice(name.as_bytes());
            out.push(0);
            out.extend_from_slice(value.as_bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn well_formed_stream_answers_every_path_in_request_order() {
        // Two paths, second requested first: entries follow the request, and
        // the stream's own order must not leak through.
        let chunk = vec![path("sub/b.txt"), path("a.txt")];
        let stdout = stream(&[
            ("a.txt", "text", "set"),
            ("a.txt", "eol", "lf"),
            ("a.txt", "crlf", "unset"),
            ("sub/b.txt", "text", "unspecified"),
            ("sub/b.txt", "eol", "unspecified"),
            ("sub/b.txt", "crlf", "unspecified"),
        ]);
        let rows = fold_attr_chunk(&chunk, &stdout, true);
        assert_eq!(
            rows.entries,
            vec![
                (
                    path("sub/b.txt"),
                    EolAttributes {
                        text: TextAttr::Unspecified,
                        eol: EolAttr::Unspecified,
                        crlf: crate::domain::eol::CrlfAttr::Unspecified,
                    }
                ),
                (
                    path("a.txt"),
                    EolAttributes {
                        text: TextAttr::Forced,
                        eol: EolAttr::Lf,
                        crlf: crate::domain::eol::CrlfAttr::Disabled,
                    }
                ),
            ]
        );
        // All-unspecified is a real answer, so `incomplete` stays empty.
        assert!(rows.incomplete.is_empty());
    }

    #[test]
    fn measured_f_txt_stream_folds_to_auto() {
        let chunk = vec![path("f.txt")];
        let rows = fold_attr_chunk(&chunk, F_TXT_STREAM, true);
        assert_eq!(
            rows.entries,
            vec![(
                path("f.txt"),
                EolAttributes {
                    text: TextAttr::Auto,
                    eol: EolAttr::Unspecified,
                    crlf: crate::domain::eol::CrlfAttr::Unspecified,
                }
            )]
        );
        assert!(rows.incomplete.is_empty());
    }

    #[test]
    fn fatal_with_partial_stdout_answers_nothing() {
        // The hostile case: rc=128 after 17 complete-looking bytes were
        // flushed. Nothing may be attributed, every path is incomplete.
        let chunk = vec![path("a.mac"), path("b.txt")];
        let rows = fold_attr_chunk(&chunk, PARTIAL_STREAM, false);
        assert_eq!(
            rows.entries,
            vec![
                (path("a.mac"), EolAttributes::NONE),
                (path("b.txt"), EolAttributes::NONE)
            ]
        );
        assert_eq!(rows.incomplete, vec![path("a.mac"), path("b.txt")]);
    }

    #[test]
    fn truncated_record_on_a_zero_exit_degrades_the_chunk() {
        // rc=0 but the stream stops mid-field (no trailing NUL): framing we do
        // not recognise is treated exactly like the fatal, not salvaged.
        let chunk = vec![path("f.txt")];
        let truncated = &F_TXT_STREAM[..F_TXT_STREAM.len() - 1];
        let rows = fold_attr_chunk(&chunk, truncated, true);
        assert_eq!(rows.entries, vec![(path("f.txt"), EolAttributes::NONE)]);
        assert_eq!(rows.incomplete, vec![path("f.txt")]);
    }

    #[test]
    fn empty_stdout_is_not_an_error_but_is_no_answer() {
        // Probe `eol35` `A_empty_stdin` shape applied to a poisoned chunk: zero
        // bytes on an accepted stream parses to zero records, so the paths are
        // unknown, never all-unspecified.
        let chunk = vec![path("f.txt")];
        let rows = fold_attr_chunk(&chunk, b"", true);
        assert_eq!(rows.entries, vec![(path("f.txt"), EolAttributes::NONE)]);
        assert_eq!(rows.incomplete, vec![path("f.txt")]);
    }

    #[test]
    fn missing_or_partial_answers_are_incomplete_not_none_of_the_kind() {
        // f.txt answered fully; g.txt got two of three values; h.txt never
        // echoed; an unrequested echo (`ghost.txt`) must not land anywhere.
        let chunk = vec![path("f.txt"), path("g.txt"), path("h.txt")];
        let stdout = stream(&[
            ("f.txt", "text", "auto"),
            ("f.txt", "eol", "unspecified"),
            ("f.txt", "crlf", "unspecified"),
            ("g.txt", "text", "set"),
            ("g.txt", "eol", "lf"),
            ("ghost.txt", "text", "set"),
            ("ghost.txt", "eol", "lf"),
            ("ghost.txt", "crlf", "unset"),
        ]);
        let rows = fold_attr_chunk(&chunk, &stdout, true);
        assert_eq!(rows.entries.len(), 3);
        assert_eq!(rows.entries[0].1.text, TextAttr::Auto);
        assert_eq!(rows.entries[1], (path("g.txt"), EolAttributes::NONE));
        assert_eq!(rows.entries[2], (path("h.txt"), EolAttributes::NONE));
        assert_eq!(rows.incomplete, vec![path("g.txt"), path("h.txt")]);
    }

    #[test]
    fn repeated_request_path_is_named_exactly_once() {
        // git repeats every value for a repeated --stdin path; the invariant
        // is one entry and at most one incomplete mention per distinct path.
        let chunk = vec![path("f.txt"), path("g.txt"), path("f.txt")];
        let stdout = stream(&[
            ("f.txt", "text", "auto"),
            ("f.txt", "eol", "unspecified"),
            ("f.txt", "crlf", "unspecified"),
            ("f.txt", "text", "auto"),
            ("f.txt", "eol", "unspecified"),
            ("f.txt", "crlf", "unspecified"),
        ]);
        let rows = fold_attr_chunk(&chunk, &stdout, true);
        assert_eq!(
            rows.entries,
            vec![
                (
                    path("f.txt"),
                    EolAttributes {
                        text: TextAttr::Auto,
                        eol: EolAttr::Unspecified,
                        crlf: crate::domain::eol::CrlfAttr::Unspecified,
                    }
                ),
                // Requested but never answered, so it keeps its own entry: the
                // duplicate fold must not be read as "entries lists only the
                // paths that got an answer".
                (path("g.txt"), EolAttributes::NONE),
            ]
        );
        assert_eq!(rows.incomplete, vec![path("g.txt")]);
    }

    #[test]
    fn tab_and_space_paths_match_their_byte_for_byte_echo() {
        // Probe `eol35` `q1` fed `sub/with space.txt` and `weird\tname.txt`
        // (real tab) and got both names back untouched; `-z` framing must keep
        // them addressable rather than splitting on the whitespace.
        let chunk = vec![path("sub/with space.txt"), path("weird\tname.txt")];
        let stdout = stream(&[
            ("sub/with space.txt", "text", "unspecified"),
            ("sub/with space.txt", "eol", "unspecified"),
            ("sub/with space.txt", "crlf", "unspecified"),
            ("weird\tname.txt", "text", "unset"),
            ("weird\tname.txt", "eol", "unspecified"),
            ("weird\tname.txt", "crlf", "unset"),
        ]);
        let rows = fold_attr_chunk(&chunk, &stdout, true);
        assert_eq!(rows.entries.len(), 2);
        assert_eq!(rows.entries[1].0, path("weird\tname.txt"));
        assert_eq!(rows.entries[1].1.text, TextAttr::Disabled);
        assert_eq!(
            rows.entries[1].1.crlf,
            crate::domain::eol::CrlfAttr::Disabled
        );
        assert!(rows.incomplete.is_empty());
    }

    #[test]
    fn config_get_exit_table_matches_measured_probe() {
        // Probe `eol35` `q3_absent`: unset is rc=1 with both streams empty.
        assert_eq!(config_get_answer(&output(Some(1), b"", "")), Some(None));
        // `q3_true`: set is rc=0 with the raw value plus one LF.
        assert_eq!(
            config_get_answer(&output(Some(0), b"true\n", "")),
            Some(Some("true".to_string()))
        );
        // A value set to the empty string prints a bare LF (measured: stdout is
        // exactly one `0a` byte), so it must survive as `Some("")` — empty is a
        // stored value, not the unset shape above.
        assert_eq!(
            config_get_answer(&output(Some(0), b"\n", "")),
            Some(Some(String::new()))
        );
        // `q3_bogus`: even a value the typed reader rejects passes through raw
        // — the adapter classifies nothing.
        assert_eq!(
            config_get_answer(&output(Some(0), b"bogus\r\n", "")),
            Some(Some("bogus".to_string()))
        );
        // A value with meaningful trailing space keeps it.
        assert_eq!(
            config_get_answer(&output(Some(0), b"warn \n", "")),
            Some(Some("warn ".to_string()))
        );
        // `q3_bogus_bool`: any other status is the caller's error, so `None`.
        assert_eq!(
            config_get_answer(&output(
                Some(128),
                b"",
                "fatal: bad boolean config value 'bogus' for 'core.autocrlf'"
            )),
            None
        );
        // rc=1 with a payload is not the documented "unset" shape either.
        assert_eq!(config_get_answer(&output(Some(1), b"?", "")), None);
        // Signal death (code None) likewise.
        assert_eq!(config_get_answer(&output(None, b"", "")), None);
    }
}

/// Filter-attribution adapter framing tests: pure folds over byte streams
/// CAPTURED from `git check-attr --stdin -z filter` (git 2.56.0.windows.2) in
/// probe `.tmp/laneA-attr-1213` — `out2.bin` and `out3.bin` are reproduced
/// here verbatim, so these tests assert against what git actually said, not
/// against what this module expects git to say. The spawning behaviour the
/// folds plug into is the documented `eol_attributes` discipline (probes
/// `eol35`–`eol38`).
#[cfg(test)]
mod filter_attr_adapter_tests {
    use super::fold_filter_chunk;
    use crate::domain::ids::RepoPath;

    fn path(value: &str) -> RepoPath {
        RepoPath::new(value).expect("fixture path")
    }

    /// Probe `.tmp/laneA-attr-1213/out2.bin`, byte for byte. The repository's
    /// `.gitattributes` was `*.bin filter=lfs`, `*.neg -filter`,
    /// `*.bang !filter`, `*.macro attr-macro`, `*.raw filter`,
    /// `[attr]attr-macro -filter`, plus `sub/.gitattributes` with
    /// `*.bin -filter`; the request (in2.bin) also named a nonexistent path.
    /// The stream therefore pins, from git's own mouth: the `lfs` answer, a
    /// child file overriding a parent rule (`sub/deep.bin` → `unset`), an
    /// explicit exclusion (`c.neg` → `unset`), the reset `!filter` answering
    /// `unspecified`, macro folding (`e.macro` → `unset`), the bare-set marker
    /// (`f.raw` → `set`), no-rule and nonexistent paths answering
    /// `unspecified` at rc 0.
    const CAPTURED_STREAM: &[u8] = b"a.bin\0filter\0lfs\0sub/deep.bin\0filter\0unset\0c.neg\0filter\0unset\0d.bang\0filter\0unspecified\0e.macro\0filter\0unset\0f.raw\0filter\0set\0plain.no\0filter\0unspecified\0README.noexist\0filter\0unspecified\0";

    /// The in2.bin request order for [`CAPTURED_STREAM`].
    fn captured_request() -> Vec<RepoPath> {
        [
            "a.bin",
            "sub/deep.bin",
            "c.neg",
            "d.bang",
            "e.macro",
            "f.raw",
            "plain.no",
            "README.noexist",
        ]
        .into_iter()
        .map(path)
        .collect()
    }

    #[test]
    fn captured_stream_answers_every_path_with_gits_verbatim_value() {
        let answers = fold_filter_chunk(&captured_request(), CAPTURED_STREAM, true);
        assert_eq!(answers.len(), 8);
        assert_eq!(answers.get("a.bin").map(String::as_str), Some("lfs"));
        assert_eq!(
            answers.get("sub/deep.bin").map(String::as_str),
            Some("unset"),
            "the child .gitattributes override survives as git's own answer — \
             the fold never re-derives it"
        );
        assert_eq!(answers.get("c.neg").map(String::as_str), Some("unset"));
        assert_eq!(
            answers.get("d.bang").map(String::as_str),
            Some("unspecified"),
            "`!filter` is a reset: git's captured answer is the same word a \
             no-rule path gets, and the fold passes it through untouched"
        );
        assert_eq!(answers.get("e.macro").map(String::as_str), Some("unset"));
        assert_eq!(answers.get("f.raw").map(String::as_str), Some("set"));
        assert_eq!(
            answers.get("README.noexist").map(String::as_str),
            Some("unspecified"),
            "a nonexistent path is an answer at rc 0, not an error and not an absence"
        );
    }

    /// Probe `.tmp/laneA-attr-1213/out3.bin` measured git's raw-wire half: fed
    /// a space path, the non-ASCII path 中文.bin, a raw-backslash path and a
    /// deep space path, git echoed every one UN-normalised (probe
    /// `.tmp/r90-filtattr-probe.log` re-measured both halves the same way:
    /// `back\slash.bin` echoes `back\slash.bin`, `back/slash.bin` echoes
    /// `back/slash.bin`, byte for byte). The production lane, however, can
    /// only ever send the canonical half: every request path enters through
    /// [`RepoPath::new`], which rewrites every backslash to a forward slash
    /// before [`build_attr_request`] frames it (pinned by ids.rs
    /// `repo_path_normalizes_and_guards`), so the wire bytes for the awkward
    /// `back\slash.bin` request — and therefore git's byte-identical echo of
    /// them — are `back/slash.bin`. The stream below carries that measured
    /// echo, plus a raw-backslash echo first: the fold must drop the echo the
    /// request never sent instead of re-canonicalising it onto the real path,
    /// so the canonical slot must hold git's `lfs`, never the decoy.
    #[test]
    fn awkward_paths_echo_back_byte_identical_and_stay_answered() {
        let stream = b"my file.bin\0filter\0lfs\0\xe4\xb8\xad\xe6\x96\x87.bin\0filter\0lfs\0back\\slash.bin\0filter\0decoy\0back/slash.bin\0filter\0lfs\0sub/  deep file .bin\0filter\0unset\0";
        let request = [
            "my file.bin",
            "\u{4e2d}\u{6587}.bin",
            "back\\slash.bin",
            "sub/  deep file .bin",
        ]
        .into_iter()
        .map(path)
        .collect::<Vec<_>>();
        let answers = fold_filter_chunk(&request, stream, true);
        assert_eq!(
            answers.len(),
            4,
            "spaces, unicode and backslashes all match"
        );
        assert_eq!(answers.get("my file.bin").map(String::as_str), Some("lfs"));
        assert_eq!(
            answers.get("\u{4e2d}\u{6587}.bin").map(String::as_str),
            Some("lfs"),
            "the non-ASCII echo is keyed by the same UTF-8 text the request sent"
        );
        assert_eq!(
            answers.get("back/slash.bin").map(String::as_str),
            Some("lfs"),
            "`RepoPath` canonicalised the separator before framing, so the \
             byte-identical round-trip is measured on `back/slash.bin`; the \
             value is git's and not the raw-backslash decoy's (first-wins \
             would have made a re-canonicalising fold answer `decoy`) — the \
             unrequested echo stays dropped"
        );
        assert_eq!(
            answers.get("sub/  deep file .bin").map(String::as_str),
            Some("unset")
        );
    }

    #[test]
    fn refused_chunk_answers_nothing_not_unspecified() {
        // Probe `eol36` `B_mixed` shape: rc=128 with a complete-looking record
        // already flushed. Salvaging the flushed prefix would attribute an
        // answer to a file whose spawn died; answering `unspecified` instead
        // would claim "no rule covers it". Absence is the only honest output.
        let flushed = b"a.bin\0filter\0lfs\0";
        let request = vec![path("a.bin"), path("b.bin")];
        let answers = fold_filter_chunk(&request, flushed, false);
        assert!(answers.is_empty(), "a poisoned chunk answers nothing");
    }

    #[test]
    fn ragged_stream_degrades_to_absence_even_at_zero_rc() {
        // Frame we do not recognise (missing the final NUL → `Truncated`):
        // rc-0 provenance does not launder a stream this module cannot
        // attribute record by record.
        let request = vec![path("a.bin")];
        let answers = fold_filter_chunk(&request, b"a.bin\0filter\0lfs", true);
        assert!(answers.is_empty());
    }

    #[test]
    fn foreign_attribute_and_ruffled_order_survive_the_fold() {
        // The fold keys on the attribute NAME (same posture as
        // `fold_attr_records`): a stream that also carries `text` records —
        // or carries them first — must not slide a foreign value into the
        // filter slot, and out-of-request echo order must not reorder answers.
        let stream = b"b.bin\0text\0auto\0b.bin\0filter\0lfs\0a.bin\0filter\0unset\0";
        let request = vec![path("a.bin"), path("b.bin")];
        let answers = fold_filter_chunk(&request, stream, true);
        assert_eq!(answers.get("b.bin").map(String::as_str), Some("lfs"));
        assert_eq!(answers.get("a.bin").map(String::as_str), Some("unset"));
    }

    #[test]
    fn unanswered_and_foreign_echo_paths_stay_absent() {
        // A stream answering fewer paths than requested (a future git that
        // stops early at rc 0) must leave the un-answered ones absent — the
        // port's absence-is-unknown rule — and an echo that is not one of the
        // requested paths is dropped, never re-canonicalised onto one.
        let stream = b"a.bin\0filter\0lfs\0other/repo/file.bin\0filter\0lfs\0";
        let request = vec![path("a.bin"), path("b.bin")];
        let answers = fold_filter_chunk(&request, stream, true);
        assert_eq!(answers.len(), 1, "only the genuinely requested echo counts");
        assert_eq!(
            answers.get("b.bin"),
            None,
            "unanswered is absent, never unspecified"
        );
    }

    #[test]
    fn empty_stream_is_a_wellformed_empty_answer() {
        // Probe `eol35` `A_empty_stdin`: zero paths in, zero bytes out, rc 0.
        // With an accepted empty chunk the fold answers nothing and NOTHING is
        // honest — it is only the empty *request* that makes this shape fine.
        let answers = fold_filter_chunk(&[], b"", true);
        assert!(answers.is_empty());
    }
}

#[cfg(test)]
mod commit_graph_adapter_tests {
    //! The commit-graph read/write lane, against real repositories.
    //!
    //! Two of these tests exist because of a measurement, not a hunch. Probe 12
    //! (`.tmp/cg-probe12.log`) found that `rev-parse --absolute-git-dir` — the helper every other
    //! file-reading path on this lane uses — names the *per-worktree* directory, while
    //! `commit-graph write` puts its artefact in the **common** directory. The read and the write
    //! must agree, and they must agree on the shapes where they differ, so the fixtures here are the
    //! five shapes that probe enumerated rather than one convenient repository.

    use super::{chain_layer_count, commit_graph_disabled, read_graph_artefact, CliSync};
    use crate::domain::commitgraph::GraphState;
    use crate::ports::CommitGraphWrite;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("spawn git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn init_repo(dir: &Path) {
        run_git(dir, &["init", "-q", "-b", "main"]);
        run_git(dir, &["config", "user.name", "Ada Lovelace"]);
        run_git(dir, &["config", "user.email", "ada@example.com"]);
        run_git(dir, &["config", "core.autocrlf", "false"]);
    }

    fn commit(dir: &Path, message: &str) {
        std::fs::write(dir.join("f.txt"), format!("{message}\n")).expect("write fixture");
        run_git(dir, &["add", "-A"]);
        run_git(dir, &["commit", "-q", "-m", message]);
    }

    /// The directory git resolves as this repository's object store — the same common-dir rule
    /// `CliSync::graph_dir` implements, spelled out here so a test failure means the adapter and git
    /// disagree rather than that the fixture guessed a path.
    fn common_dir(root: &Path) -> PathBuf {
        let raw = run_git(root, &["rev-parse", "--git-common-dir"]);
        let common = PathBuf::from(&raw);
        if common.is_absolute() {
            common
        } else {
            root.join(common)
        }
    }

    /// The artefact path a *reader* would use for the repository rooted at `root`.
    fn graph_file(root: &Path) -> PathBuf {
        common_dir(root)
            .join("objects")
            .join("info")
            .join("commit-graph")
    }

    #[test]
    fn an_absent_artefact_reads_as_absent_rather_than_as_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        commit(dir.path(), "one");
        let artefact = CliSync::new(dir.path()).graph_artefact().expect("read");
        assert_eq!(artefact.single_bytes, None);
        assert_eq!(artefact.chain_layers, None);
        // And the classification that authorises a write is the honest one.
        assert_eq!(artefact.classify(), GraphState::Missing);
        assert!(artefact.classify().needs_write());
    }

    #[test]
    fn the_written_artefact_reports_its_size_and_the_coverage_that_falls_out_of_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        commit(dir.path(), "one");
        commit(dir.path(), "two");
        commit(dir.path(), "three");
        let sync = CliSync::new(dir.path());
        let written = sync.write_commit_graph().expect("write");
        // rc 0 is not the answer; the re-stat is. `Written` means the file is provably there.
        let CommitGraphWrite::Written { covered_commits } = written else {
            panic!("expected a write, got {written:?}");
        };
        let path = graph_file(dir.path());
        let bytes = std::fs::metadata(&path).expect("artefact exists").len();
        assert_eq!(bytes, 1_112 + 60 * 3, "the size law at three commits");
        assert_eq!(covered_commits, Some(3));
        // Reading again sees a usable graph, so the policy's fast path (one `stat`, no spawn) works.
        let after = sync.graph_artefact().expect("re-read");
        assert_eq!(after.classify(), GraphState::Present);
        assert!(!after.classify().needs_write());
    }

    #[test]
    fn a_second_write_reports_present_instead_of_claiming_a_write() {
        // The trace line must not claim the app wrote a file it did not write, and the policy must be
        // able to settle: a repository that answers "written" forever would re-enter this lane.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        commit(dir.path(), "one");
        let sync = CliSync::new(dir.path());
        assert!(matches!(
            sync.write_commit_graph().expect("first"),
            CommitGraphWrite::Written { .. }
        ));
        assert_eq!(
            sync.write_commit_graph().expect("second"),
            CommitGraphWrite::AlreadyPresent
        );
    }

    #[test]
    fn a_linked_worktree_reads_the_common_directory_the_write_actually_used() {
        // Probe 12's bug, pinned. `--absolute-git-dir` for a linked worktree names
        // `.git/worktrees/wt`, which has no `objects/` at all; the write lands in the common dir.
        // A read of the per-worktree path therefore reports Missing forever, and the policy would
        // rewrite the graph on every tick of a repository that already has one — every minute,
        // forever, with the write succeeding each time.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        commit(dir.path(), "one");
        run_git(dir.path(), &["commit-graph", "write", "--reachable"]);
        let worktree = dir.path().join("wt");
        run_git(
            dir.path(),
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "side",
                &worktree.to_string_lossy(),
            ],
        );
        let per_worktree = dir.path().join(".git").join("worktrees").join("wt");
        assert!(
            !per_worktree.join("objects").exists(),
            "fixture assumption: the per-worktree dir has no object store to stat"
        );
        let sync = CliSync::new(&worktree);
        let artefact = sync.graph_artefact().expect("worktree read");
        assert_eq!(
            artefact.classify(),
            GraphState::Present,
            "a graph written to the common dir must be visible from a linked worktree"
        );
        // And the write from the worktree settles too, rather than looping.
        assert_eq!(
            sync.write_commit_graph().expect("worktree write"),
            CommitGraphWrite::AlreadyPresent
        );
    }

    #[test]
    fn a_bare_repository_and_a_gitdir_pointer_checkout_are_both_readable() {
        // The other two shapes probe 12 enumerated: a bare clone answers `.` for the common dir
        // (a relative path that must be anchored at the repository, not at the process cwd) and a
        // submodule's `.git` is a pointer file whose target git resolves for us.
        let dir = tempfile::tempdir().expect("tempdir");
        let main = dir.path().join("main");
        std::fs::create_dir_all(&main).expect("create main");
        init_repo(&main);
        commit(&main, "one");

        let bare = dir.path().join("bare.git");
        let clone = Command::new("git")
            .args(["clone", "--quiet", "--bare"])
            .arg(&main)
            .arg(&bare)
            .output()
            .expect("spawn git clone");
        assert!(clone.status.success(), "bare clone: {clone:?}");
        assert_eq!(
            CliSync::new(&bare)
                .graph_artefact()
                .expect("bare read")
                .classify(),
            GraphState::Missing
        );
        assert!(matches!(
            CliSync::new(&bare)
                .write_commit_graph()
                .expect("bare write"),
            CommitGraphWrite::Written { .. }
        ));
        assert_eq!(
            CliSync::new(&bare)
                .graph_artefact()
                .expect("bare re-read")
                .classify(),
            GraphState::Present
        );

        // A second clone whose `.git` is a `gitdir:`-style indirection is exercised through git's own
        // resolution: `--git-common-dir` answers absolutely, and the artefact resolves under it.
        let child = dir.path().join("child");
        let clone = Command::new("git")
            .args(["clone", "--quiet"])
            .arg(&main)
            .arg(&child)
            .output()
            .expect("spawn git clone");
        assert!(clone.status.success(), "clone: {clone:?}");
        assert!(matches!(
            CliSync::new(&child)
                .write_commit_graph()
                .expect("clone write"),
            CommitGraphWrite::Written { .. }
        ));
        assert!(graph_file(&child).is_file());
    }

    #[test]
    fn a_chain_is_never_written_over_and_reports_itself_as_present() {
        // The ownership rule, tested against a chain git really wrote. Probe 11 C measured this argv
        // deleting a chain's layers (2 files before, 0 after), so the refusal is the one behaviour
        // that cannot damage a shared repository — and it has to hold in the adapter, not only in the
        // policy, because the adapter is the party that can see the files at the moment of writing.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        commit(dir.path(), "one");
        commit(dir.path(), "two");
        run_git(
            dir.path(),
            &["commit-graph", "write", "--reachable", "--split"],
        );
        let chain_dir = dir.path().join(".git").join("objects").join("info");
        assert!(
            chain_dir.join("commit-graphs").is_dir(),
            "fixture wrote a chain"
        );
        let sync = CliSync::new(dir.path());
        assert_eq!(
            sync.graph_artefact().expect("read").classify(),
            GraphState::Chain
        );
        assert_eq!(
            sync.write_commit_graph().expect("refused write"),
            CommitGraphWrite::AlreadyPresent
        );
        // Refusing must be observable as *unchanged*, not merely reported: the layers are still there
        // and no single-file artefact appeared beside them.
        assert!(chain_dir
            .join("commit-graphs")
            .join("commit-graph-chain")
            .is_file());
        assert!(
            !chain_dir.join("commit-graph").exists(),
            "a split write puts the layers under commit-graphs/, not in the single-file slot"
        );
    }

    #[test]
    fn a_repository_with_commit_graph_support_off_is_a_silent_refusal() {
        // Probe 7's fixture shape: git warns, writes nothing, and exits 0. The adapter must not read
        // that as success — and must not report it as a failure either, because the caller is a
        // background policy that has to stop trying rather than retry every tick.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        commit(dir.path(), "one");
        run_git(dir.path(), &["config", "core.commitGraph", "false"]);
        assert_eq!(
            CliSync::new(dir.path())
                .write_commit_graph()
                .expect("refusal is an answer, not an error"),
            CommitGraphWrite::Refused
        );
        assert!(!graph_file(dir.path()).exists());
    }

    #[test]
    fn the_disabled_fragment_is_matched_however_git_wraps_it() {
        // The exact measured line, and the realistic variants: git can print progress before it, and
        // the comparison is case-insensitive because the fragment is prose, not a token.
        let measured =
            "warning: attempting to write a commit-graph, but 'core.commitGraph' is disabled";
        assert!(commit_graph_disabled(measured));
        assert!(commit_graph_disabled(&format!("foo\n{measured}\n")));
        assert!(commit_graph_disabled(&measured.to_uppercase()));
        // A real failure keeps its failure.
        assert!(!commit_graph_disabled(
            "fatal: unable to write commit-graph file"
        ));
        assert!(!commit_graph_disabled(""));
    }

    #[test]
    fn chain_layers_count_only_lines_that_are_object_names() {
        // Junk must read as "no layers" (= Missing = repairable), never as a layer (= Chain =
        // permanently refused). Getting this backwards means a corrupt chain file silently disables
        // the feature for that repository forever, because refusing a chain is otherwise correct.
        let hex = "b".repeat(40);
        let other = "a".repeat(40);
        assert_eq!(chain_layer_count(format!("{hex}\n").as_bytes()), 1);
        assert_eq!(chain_layer_count(format!("{hex}\n{other}\n").as_bytes()), 2);
        // The trailing-newline-free form and CRLF (git on Windows writes LF, but a hand-edited or
        // line-ending-mangled file must not become a phantom layer).
        assert_eq!(chain_layer_count(hex.as_bytes()), 1);
        assert_eq!(chain_layer_count(format!("{hex}\r\n").as_bytes()), 1);
        // Uppercase is accepted: case is git's business, and rejecting it turns a format change into
        // a permanent refusal to help.
        assert_eq!(chain_layer_count(hex.to_uppercase().as_bytes()), 1);
        // Every junk shape is zero layers. The shapes are chosen per axis of the filter, because the
        // first version of this test asserted "39 a's then a 0" was junk — and it is not, that is a
        // perfectly good 40-character object name, which is exactly how a too-short length check hides.
        assert_eq!(chain_layer_count(b""), 0);
        assert_eq!(chain_layer_count(b"\n\n"), 0);
        assert_eq!(chain_layer_count(b"garbage\n"), 0);
        assert_eq!(chain_layer_count(format!("{hex}extra\n").as_bytes()), 0);
        assert_eq!(
            chain_layer_count(format!("{}\n", "a".repeat(39)).as_bytes()),
            0
        );
        assert_eq!(
            chain_layer_count(format!("{}\n", "a".repeat(41)).as_bytes()),
            0
        );
        // Right length, one character outside the alphabet.
        assert_eq!(
            chain_layer_count(format!("{}g\n", "a".repeat(39)).as_bytes()),
            0
        );
        // Not UTF-8 at all: lossy decoding must not invent a layer out of bytes.
        assert_eq!(chain_layer_count(&[0xb0u8, 0x9f, 0x80, 0x00]), 0);
    }

    #[test]
    fn a_truncated_artefact_is_corruption_not_absence() {
        // Probe 7: a 400-byte truncation and a text file both read at the no-graph speed with no
        // error from git. The `stat` is what sees them, and the distinction matters because absence
        // and damage both authorise a write while "usable" does not — a lane that called damage
        // "absent" would silently lose the fact that something went wrong previously.
        let dir = tempfile::tempdir().expect("tempdir");
        init_repo(dir.path());
        commit(dir.path(), "one");
        let path = graph_file(dir.path());
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create info dir");
        std::fs::write(&path, b"not a commit graph").expect("write junk");
        // `read_graph_artefact` takes the *git dir*, so the fixture resolves it through git rather
        // than joining `.git` — the same reason `graph_file` does.
        let artefact = read_graph_artefact(&common_dir(dir.path())).expect("read");
        assert_eq!(artefact.classify(), GraphState::Corrupt);
        assert!(artefact.classify().needs_write());
        assert_eq!(
            artefact.single_bytes,
            Some(b"not a commit graph".len() as u64)
        );
    }

    #[test]
    fn a_non_repository_root_is_reported_as_such_on_both_paths() {
        // `rev-parse --git-common-dir` fails outside a repository, and both entry points must say
        // 「不是仓库」 rather than inventing an artefact-shaped answer: `Ok(all-None)` means
        // "provably absent" and licenses creating files under a path that is not a repository.
        let dir = tempfile::tempdir().expect("tempdir");
        let sync = CliSync::new(dir.path());
        let read = sync
            .graph_artefact()
            .expect_err("a directory that is not a repository proves nothing");
        assert_eq!(read.code, "E_NOT_A_REPOSITORY");
        let write = sync
            .write_commit_graph()
            .expect_err("and it must not be written into");
        assert_eq!(write.code, "E_NOT_A_REPOSITORY");
    }
}

#[cfg(test)]
mod locale_tests {
    use super::decode_locale;

    #[test]
    fn decodes_utf8_gbk_and_utf16le() {
        assert_eq!(decode_locale("中文".as_bytes()), "中文");
        let (gbk, _, _) = encoding_rs::GBK.encode("中文输出");
        assert_eq!(decode_locale(&gbk), "中文输出");
        let utf16: Vec<u8> = "中文输出"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let mut with_bom = vec![0xFF, 0xFE];
        with_bom.extend_from_slice(&utf16);
        assert_eq!(decode_locale(&with_bom), "中文输出");
        // BOM-less UTF-16LE is detectable only when ASCII text contributes NUL
        // high bytes; mixed text is the realistic git case.
        let mixed: Vec<u8> = "中文输出 hello"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        assert_eq!(decode_locale(&mixed), "中文输出 hello");
    }
}
