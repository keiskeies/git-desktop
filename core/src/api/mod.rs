//! Wire types shared by the Tauri shell and the React UI. Every DTO is
//! camelCase so the TS side consumes the Rust definitions directly
//! (DESIGN.md 4.10 / 4.12.4).

pub mod advanced;
pub mod command_tags;
pub mod conflictscan;
pub mod frames;
pub mod hunk_revert;
/// Which blocking executor a command runs on; see the module doc for why the type
/// lives at this layer instead of beside the pools.
pub mod lanes;
pub mod lfs;
pub mod trace;

use crate::domain::change::{Change, ChangeKind, ConflictState, Stage, StatusSummary};
use crate::domain::checkout::{BlockReason, BlockedPath, CheckoutPlan};
use crate::domain::commit::AmendOptions;
use crate::domain::diff::{ContentStatus, FileDiff, LineStatus, WhitespaceStrategy};
use crate::domain::divergence::Divergence;
use crate::domain::eol::{EolConfig, EolDirection, Platform, WorktreeEol};
use crate::domain::grouping::GroupMode;
use crate::domain::ids::RepoPath;
use crate::domain::ignore::IgnoreTarget;
use crate::domain::ignored::{IgnoreRule, IgnoredFile};
use crate::domain::imagediff::{ImageFormat, ImageVerdict};
use crate::domain::logwalk::{CommitMeta, LogFilter, LogSort, PathFilterState, RefBadge, RefKind};
use crate::ports::{CommitDetail, GitError, Upstream};
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

/// Support verdict for the system git (DESIGN.md 4.10 "Git 环境"). One enum
/// instead of booleans so the UI never re-implements the version comparison
/// and cannot drift from the engine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type, Default)]
#[serde(rename_all = "snake_case", rename_all_fields = "snake_case")]
pub enum GitSupportDto {
    /// Below the minimum: the command line lane is refused.
    #[default]
    Unsupported,
    /// Meets the minimum but predates the recommended version.
    Supported,
    /// Meets or exceeds the recommended version.
    Recommended,
}

/// Capabilities of the configured git, read from git itself so the settings page
/// can show what actually works (DESIGN.md 4.10 "能力探测 ... 在设置页可见").
/// Deliberately derived from git subcommands and effective config only: the probe
/// never executes a binary it read out of the user configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitCapabilitiesDto {
    /// Output of `git lfs version` when the LFS extension is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lfs_version: Option<String>,
    /// `core.sshCommand` when overridden; None means git builds the ssh command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_command: Option<String>,
    /// `gpg.format` (openpgp, x509 or ssh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpg_format: Option<String>,
    /// `gpg.program` when overridden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpg_program: Option<String>,
    /// `user.signingkey`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_key: Option<String>,
    /// `credential.helper` entries; empty means git falls back to its builtin
    /// prompt, which the engine disables (GIT_TERMINAL_PROMPT=0).
    pub credential_helpers: Vec<String>,
    /// First installed WSL distribution, if any (DESIGN.md 4.10 "探测 WSL 中的
    /// git"). Informational only: a git inside a distribution is not an
    /// executable this client can shell out to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wsl_distro: Option<String>,
}

/// Result of the startup git probe (DESIGN.md 4.10 "启动探测 ... 缓存路径与版本").
/// Produced by the CLI adapter, surfaced on the settings page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitProbeDto {
    /// Executable actually used: the configured path or `git` from PATH.
    pub program: String,
    /// Parsed `major.minor`, absent when the executable could not be run or
    /// did not answer with a version we understand. Absent means "unknown",
    /// so the UI treats it like null instead of matching the absent case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub verdict: GitSupportDto,
    /// Version the CLI lane refuses to run below.
    pub minimum: String,
    /// Version beyond which no known limitation applies.
    pub recommended: String,
    /// Translation key explaining why the probe failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_key: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: String,
    pub message_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// The remote the failing operation targeted, when the operation had one.
    ///
    /// Carried through from [`GitError::remote`] rather than left there, because the two
    /// places the UI actually needs it are both error paths: the login dialog has to know
    /// which host to ask a credential for (a repository commonly has more than one https
    /// remote, and saving to the wrong one looks like a credential that does not work),
    /// and a partial fetch has to point at the remote it could not reach. Absent for
    /// operations with no remote — clone, local writes, and anything that failed before a
    /// remote was resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// The one action the failure dialog may offer (DESIGN.md 2.10.4 「可执行动作」).
    ///
    /// Absent when the failure was not recognised: the dialog then shows the
    /// generic line plus 「显示详情」 and no button, which is the designed answer
    /// rather than a degraded one. A *recognised* failure with no safe fix still
    /// sends a descriptor — `type: "no_safe_action"` — because the message and the
    /// honest "nothing here can be automated" line are different content from the
    /// generic fallback. See [`RecoveryDto`] for the shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<RecoveryDto>,
}

/// Mirror of the pin in [`crate::ports::GitError`]: this type is the second entry in
/// `clippy.toml`'s `large-error-ignored`, and the exemption is only worth keeping
/// while the type is actually over clippy's default threshold. See that comment.
const _: () = assert!(
    core::mem::size_of::<ApiError>() > 128,
    "ApiError now fits clippy's default large-error-threshold; remove it from \
     large-error-ignored in clippy.toml"
);

impl ApiError {
    pub fn new(code: impl Into<String>, message_key: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message_key: message_key.into(),
            context: None,
            remote: None,
            recovery: None,
        }
    }

    pub fn with_context(mut self, context: impl Into<String>) -> Self {
        self.context = Some(context.into());
        self
    }

    pub fn with_remote(mut self, remote: impl Into<String>) -> Self {
        self.remote = Some(remote.into());
        self
    }

    /// Attach the one action the dialog may offer.
    ///
    /// [`From<GitError>`] fills the same field for failures an adapter produced, so
    /// this exists for the refusals the *application* decides — cases with no adapter
    /// call behind them, where there is no `GitError` to convert. The trust gate is
    /// the archetype: an untrusted repository never reaches an adapter, so the engine's
    /// scan of git's output cannot be what notices that a `safe.directory` write fixes
    /// it (DESIGN.md 2.10.4 「信任此仓库（写入 safe.directory）/ 取消」).
    ///
    /// Overwrites rather than merges on purpose: [`RecoveryDto`] is one action by
    /// contract (2.10.4 「可执行动作」), and a second refusal in the same chain means an
    /// earlier diagnosis was wrong, not that there are two fixes to offer.
    pub fn with_recovery(mut self, recovery: RecoveryDto) -> Self {
        self.recovery = Some(recovery);
        self
    }

    pub fn repo_not_found(repo_id: impl Into<String>) -> Self {
        Self::new("repo.not_found", "error.repo_not_found").with_context(repo_id)
    }

    pub fn invalid_path(path: impl Into<String>) -> Self {
        Self::new("router.invalid_path", "error.invalid_path").with_context(path)
    }

    pub fn invalid_oid(value: impl Into<String>) -> Self {
        Self::new("router.invalid_oid", "error.invalid_oid").with_context(value)
    }

    pub fn not_a_repository(path: impl Into<String>) -> Self {
        Self::new(crate::ports::E_NOT_A_REPOSITORY, "error.not_a_repository").with_context(path)
    }
}

impl From<GitError> for ApiError {
    fn from(error: GitError) -> Self {
        Self {
            code: error.code.to_string(),
            message_key: error.message_key.to_string(),
            context: error.context,
            remote: error.remote,
            recovery: error.recovery.map(RecoveryDto::from),
        }
    }
}

/// The one action a failure dialog may offer (DESIGN.md 2.10.4 「可执行动作」).
///
/// Mirrors [`crate::domain::errorscan::Recovery`] one-to-one. Two fields exist so
/// the UI cannot re-derive — and therefore cannot get wrong — the two things the
/// engine already decided:
/// - `action_key`: the label of the button. The key ships rather than a UI-side
///   type→label table because the engine's mapping is already pinned by
///   `errorscan`'s coverage test, and a second copy in TS would be a second
///   thing to keep in step for no benefit; `check-i18n` scans Rust literals, so
///   these keys are gated like every other engine message.
/// - `destructive`: whether performing the action can lose uncommitted bytes. The
///   dialog must put a confirmation naming the affected paths in front of a
///   destructive arm (2.12.5 asks the same of every irreversible row action).
///   Sent rather than recomputed because the property belongs to the *action*, not
///   to the screen showing it — a caller that renders a new failure surface must
///   not have to remember the rule.
///
/// The tag carries the payload the command layer needs; only
/// [`RecoveryActionDto::SetConfigAndRetry`] has any, because it is the only arm
/// git's own message parameterises (see the [`crate::domain::errorscan::Recovery`]
/// docs for why the other arms carry none).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryDto {
    pub action_key: String,
    pub destructive: bool,
    pub action: RecoveryActionDto,
}

/// Which action [`RecoveryDto`] describes. Tag vocabulary is the engine's, not
/// i18n: renaming an arm breaks `check-bindings` instead of a string match
/// (same posture as [`crate::api::advanced::ConflictClassDto`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum RecoveryActionDto {
    NoSafeAction,
    RetryWithAuthentication,
    // Multi-line on purpose: `check-bindings` reads a struct variant's fields
    // one per line, so a second field written on the same line is read as part
    // of the first field's type and the variant stops being verified.
    SetConfigAndRetry { setting: String, value: String },
    PullThenRetry,
    StashThenRetry,
    SetIdentity,
    OpenRemoteSetup,
    OpenConflictResolution,
    TrustRepository,
    OpenOperationStatus,
    DiscardUntrackedAndRetry,
    RunFsck,
    // Second exit of 「对象损坏」 (DESIGN.md 2.10.4), documented here rather than with
    // `///` for the same reason as `OpenSigningSettings` below: a doc comment on one arm
    // makes the binding generator splice it into the middle of the one-line union. The
    // UI reaches this arm after `RunFsck` reports damage, never from the engine's
    // single-valued `recovery()` — fsck first, re-clone after. The engine guarantees only
    // what the contract needs: the label key and `destructive: false` (see
    // [`crate::domain::errorscan::Recovery::CloneFromOrigin`] for the three reasons the
    // damaged directory is never deleted, and why a multi-remote repository must not get
    // its first remote guessed as the clone URL).
    CloneFromOrigin,
    ReviewHostKey,
    InstallLfs,
    RetrySameCommand,
    FetchUnshallow,
    // Navigation arm, documented here rather than with `///` on purpose: every other
    // arm in this enum is undocumented so the generated `RecoveryActionDto` stays one
    // readable union line, and a `///` on one arm makes the generator splice the comment
    // into the middle of that expression. Like `InstallLfs` this dispatches no engine
    // command — nothing signing-related is safe to write on the user's behalf (see
    // [`crate::domain::errorscan::Recovery::OpenSigningSettings`] for why choosing a
    // signing key is exactly the guess this lane refuses). The arm exists anyway so the
    // contract stays uniform: the dialog still gets its label key and destructiveness
    // flag from the engine, which is the whole point of `RecoveryDto`.
    OpenSigningSettings,
}

impl From<crate::domain::errorscan::Recovery> for RecoveryDto {
    fn from(recovery: crate::domain::errorscan::Recovery) -> Self {
        use crate::domain::errorscan::Recovery as R;
        let action = match recovery {
            R::NoSafeAction => RecoveryActionDto::NoSafeAction,
            R::RetryWithAuthentication => RecoveryActionDto::RetryWithAuthentication,
            R::SetConfigAndRetry { setting, value } => RecoveryActionDto::SetConfigAndRetry {
                setting: setting.to_string(),
                value: value.to_string(),
            },
            R::PullThenRetry => RecoveryActionDto::PullThenRetry,
            R::StashThenRetry => RecoveryActionDto::StashThenRetry,
            R::SetIdentity => RecoveryActionDto::SetIdentity,
            R::OpenRemoteSetup => RecoveryActionDto::OpenRemoteSetup,
            R::OpenConflictResolution => RecoveryActionDto::OpenConflictResolution,
            R::TrustRepository => RecoveryActionDto::TrustRepository,
            R::OpenOperationStatus => RecoveryActionDto::OpenOperationStatus,
            R::DiscardUntrackedAndRetry => RecoveryActionDto::DiscardUntrackedAndRetry,
            R::RunFsck => RecoveryActionDto::RunFsck,
            R::CloneFromOrigin => RecoveryActionDto::CloneFromOrigin,
            R::ReviewHostKey => RecoveryActionDto::ReviewHostKey,
            R::InstallLfs => RecoveryActionDto::InstallLfs,
            R::RetrySameCommand => RecoveryActionDto::RetrySameCommand,
            R::FetchUnshallow => RecoveryActionDto::FetchUnshallow,
            R::OpenSigningSettings => RecoveryActionDto::OpenSigningSettings,
        };
        Self {
            action_key: recovery.action_key().to_string(),
            destructive: recovery.is_destructive(),
            action,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKindDto {
    Added,
    Modified,
    Deleted,
    Renamed,
    TypeChanged,
    Untracked,
    Conflict,
}

impl From<ChangeKind> for ChangeKindDto {
    fn from(kind: ChangeKind) -> Self {
        match kind {
            ChangeKind::Added => Self::Added,
            ChangeKind::Modified => Self::Modified,
            ChangeKind::Deleted => Self::Deleted,
            ChangeKind::Renamed => Self::Renamed,
            ChangeKind::TypeChanged => Self::TypeChanged,
            ChangeKind::Untracked => Self::Untracked,
            ChangeKind::Conflict => Self::Conflict,
        }
    }
}

impl From<ChangeKindDto> for ChangeKind {
    fn from(kind: ChangeKindDto) -> Self {
        match kind {
            ChangeKindDto::Added => Self::Added,
            ChangeKindDto::Modified => Self::Modified,
            ChangeKindDto::Deleted => Self::Deleted,
            ChangeKindDto::Renamed => Self::Renamed,
            ChangeKindDto::TypeChanged => Self::TypeChanged,
            ChangeKindDto::Untracked => Self::Untracked,
            ChangeKindDto::Conflict => Self::Conflict,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum StageDto {
    Staged,
    Unstaged,
}

impl From<Stage> for StageDto {
    fn from(stage: Stage) -> Self {
        match stage {
            Stage::Staged => Self::Staged,
            Stage::Unstaged => Self::Unstaged,
        }
    }
}

/// The unmerged state of a conflicted path, mirrored as a TS string union (house
/// rule for judgement vocabulary: plain `snake_case`, no payload).
///
/// Mirrored rather than re-derived in TypeScript because the seven states are
/// git's, measured and enumerated in [`ConflictState`]; a union written by hand in
/// the UI would be a second table to keep in step, and the two would drift in the
/// direction of whichever side forgot the third deletion state. The letters
/// (`UU`/`AA`/…) are deliberately not on the wire — see [`ConflictState::code`] for
/// why a user must not be asked to read them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStateDto {
    BothDeleted,
    AddedByUs,
    AddedByThem,
    DeletedByThem,
    DeletedByUs,
    BothAdded,
    BothModified,
}

impl From<ConflictState> for ConflictStateDto {
    fn from(state: ConflictState) -> Self {
        match state {
            ConflictState::BothDeleted => Self::BothDeleted,
            ConflictState::AddedByUs => Self::AddedByUs,
            ConflictState::AddedByThem => Self::AddedByThem,
            ConflictState::DeletedByThem => Self::DeletedByThem,
            ConflictState::DeletedByUs => Self::DeletedByUs,
            ConflictState::BothAdded => Self::BothAdded,
            ConflictState::BothModified => Self::BothModified,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangeDto {
    pub path: String,
    pub kind: ChangeKindDto,
    pub stage: StageDto,
    /// Absent means git printed `-` in numstat (a binary file) or the read
    /// lane cannot supply counts. Render nothing in that case — `0` would read
    /// as "this file does not change", the same lying posture
    /// `PatchFilePreviewDto::additions` documents for the patch dialog.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub additions: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub deletions: Option<u64>,
    /// Rename source, present only for a staged `renamed` row.
    ///
    /// The panel shows `old → new` with this, and — more importantly — the engine
    /// commits both sides when the single row is selected. Absent means the lane
    /// genuinely has no source: a worktree-side rename is reported as a deletion
    /// plus an untracked file, and an unstaged edit of an already-renamed file is a
    /// plain modification of the new path (`.tmp/r41-rnprobe/probe.sh` §C3/C2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// Which of the seven unmerged states a `conflict` row is in; absent for every
    /// other row and for a conflict the producing lane could not name.
    ///
    /// Naming is the whole job of this field: the resolve lane already acts on stage
    /// *presence* (`ConflictFileDto::ours`/`theirs` in `api::advanced`), and the
    /// status column is where a developer learns *before* opening the editor that
    /// this file is "deleted by them" rather than "both modified" — two rows that
    /// look identical today and whose correct resolution is the opposite action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict: Option<ConflictStateDto>,
    /// Whether this row's path can be resolved by **removal** — the engine's answer
    /// to "should the menu offer 'mark resolved by deleting' for this file", not a
    /// second copy of the rule.
    ///
    /// Computed by [`ConflictState::removal_policy`] on the state named above, in
    /// the same `From` impl that fills it, which is the only way this field can
    /// keep meaning one thing: the states that allow removal are a measured pair
    /// (`DU`/`UD`) and the states that forbid it (`UU`/`AA`) look identical in the
    /// tree. A UI table would be free to drift on the first day the pair changes,
    /// and the failure it enables is deleting a file whose conflict was about
    /// content. Same reasoning as
    /// [`RemoveAction`](crate::domain::change::RemoveAction) not being `Serialize`.
    ///
    /// `false` covers three different situations — a non-conflict row, a conflict
    /// whose state the producer could not name, and a state the policy refuses —
    /// and they are deliberately not distinguished here: this field gates a menu
    /// item, and all three mean "no". The refusals a user can actually reach are
    /// reported by [`crate::app::session::RepoSession::resolve_by_removal`], which
    /// says which of them happened.
    ///
    /// Note it does **not** promise the write will succeed. It is computed from the
    /// rows of this read; the write re-checks against the index it is about to
    /// modify, so a row that drifted since this snapshot is refused rather than
    /// acted on.
    pub removal_allowed: bool,
}

impl From<&Change> for ChangeDto {
    fn from(change: &Change) -> Self {
        Self {
            path: change.path.as_str().to_string(),
            kind: change.kind.into(),
            stage: change.stage.into(),
            additions: change.additions,
            deletions: change.deletions,
            old_path: change
                .old_path
                .as_ref()
                .map(|path| path.as_str().to_string()),
            conflict: change.conflict.map(ConflictStateDto::from),
            removal_allowed: change
                .conflict
                .map(|state| {
                    state.removal_policy()
                        == crate::domain::change::RemoveAction::RemovesWithWorktreeDelete
                })
                .unwrap_or(false),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StatusDto {
    pub added: u32,
    pub modified: u32,
    pub deleted: u32,
    pub renamed: u32,
    pub untracked: u32,
    pub conflicted: u32,
    pub total: u32,
}

impl From<StatusSummary> for StatusDto {
    fn from(summary: StatusSummary) -> Self {
        Self {
            added: summary.added as u32,
            modified: summary.modified as u32,
            deleted: summary.deleted as u32,
            renamed: summary.renamed as u32,
            untracked: summary.untracked as u32,
            conflicted: summary.conflicted as u32,
            total: summary.total as u32,
        }
    }
}

/// One repository, complete: head, counters, and the whole change list.
///
/// This is the *pull* shape — what `open` / `refresh` answer with, framed through the
/// chunk lane when it exceeds one message (DESIGN.md 4.10 「单条消息上限 1MB，超出分块」).
/// It deliberately stays one struct rather than growing a "head only" twin: the disk
/// cache, the open answer and the refresh answer all want the complete form, and a
/// second shape would be a second truth about what "the state of a repository" means.
/// What a *pushed* event carries instead is [`ShellEvent::Snapshot`]'s
/// [`SnapshotNotice`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub schema_version: u32,
    pub repo_id: String,
    pub repo_root: String,
    pub head: Option<String>,
    pub head_branch: Option<String>,
    pub detached: bool,
    #[specta(type = f64)]
    pub generation: u64,
    pub status: StatusDto,
    pub changes: Vec<ChangeDto>,
    pub module_roots: Vec<String>,
    /// The repository is shallow (`--depth N` / `--filter` clone): history is
    /// truncated on purpose, so every history-asserting surface must say so
    /// (DESIGN.md 4.12 honesty rule). Deliberately *not* `#[serde(default)]`:
    /// a disk-cache entry written before this field existed must fail to
    /// deserialize and be discarded, because "absent" must never be read as
    /// "not shallow" — a missing answer is not an all-clear.
    pub shallow: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ShellEvent {
    /// A repository's content moved. Carries the *notice*, never the change list
    /// (DESIGN.md 4.10 「大对象（diff、文件内容）不随事件推：事件只带 oid / 路径，UI 按需
    /// 拉取」); see [`SnapshotNotice`] for what that costs and what it buys.
    ///
    /// This is the *only* content-change arm, and that is a contract rather than an
    /// omission. The two narrower arms this enum used to carry — one naming a new HEAD, one
    /// naming new counters — had no producer, and none can be written honestly: each one's
    /// payload is a strict subset of [`SnapshotNotice`], so emitting it claims the rest of
    /// the snapshot is unchanged, and the only moment that claim is provable (HEAD moved
    /// while the status scan failed) is the one moment the stale counters must *not* be
    /// kept. The generation gate in the UI's store is shared by every generation-bearing
    /// event, so such an arm would also raise the watermark and suppress the very refetch
    /// that repairs the view. See DESIGN.md 第 69 轮 / D134.
    Snapshot(SnapshotNotice),
    JobProgress(crate::api::advanced::JobDto),
    WatchChanged(WatchStatusEvent),
    /// A repository's place in the single-Active model changed (DESIGN.md 4.7).
    ///
    /// Kept apart from `WatchChanged` on purpose: the watch notice reports how
    /// healthy the file watcher is, which the user treats as a fault indicator,
    /// while a tab being parked is a lifecycle fact the user caused by clicking
    /// another tab. Folding the two together would put a warning colour on normal
    /// navigation.
    TabChanged(TabStateDto),
}

/// Everything a shell needs to learn that a repository changed, minus the change list.
///
/// The push half of DESIGN.md 4.10 「大对象（diff、文件内容）不随事件推：事件只带 oid /
/// 路径，UI 按需拉取」. A full [`Snapshot`] in the event arm was the one unbounded payload
/// on the event channel: [`crate::domain::change::ChangeSet::merged_changes`] has no cap, so
/// a working tree with tens of thousands of rows put tens of megabytes of JSON through
/// *every* subscribe-and-drop cycle of the webview — and unlike a command reply, an event
/// has no request to retry and nothing on the other end willing to page for the rest.
///
/// # Why a notice plus a pull, rather than framing the event
///
/// The frame lane (DESIGN.md 4.12.4, `core/src/app/frames.rs`) could carry this payload
/// intact, and it was the first candidate. It is the wrong tool here for one reason:
/// the vault reclaims *oldest* first, which is right for command replies the user is still
/// waiting on and wrong for a notification stream, where a watcher burst would evict the
/// newest event — the one the user actually needs — to keep a stale one somebody stopped
/// caring about. A notice cannot expire, needs no token, no release and no second
/// handshake on a channel whose contract is "ordered delivery", and stays correct when the
/// window is closed.
///
/// # What it can prove, and what it must not claim
///
/// Every field here is either an identity or a number derived from the same change set the
/// rows would describe: [`StatusDto::total`] is literally `changes.len()`
/// ([`crate::domain::change::StatusSummary::from_changes`]), so the notice already names the
/// exact number of rows the pull must return — which is what makes the pull checkable rather
/// than hopeful, and why the count is not repeated as its own field. A field that restates
/// another is one more pair that can drift, and a reader comparing the two would have no way
/// to tell which one the engine believed. That is also why a notice must never be built from
/// a *stale* change set.
/// `head`/`head_branch`/`detached` ride along so the tab strip and the Log's head badge can
/// settle from the notice alone, without waiting on the pull that carries the rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotNotice {
    pub repo_id: String,
    #[specta(type = f64)]
    pub generation: u64,
    pub head: Option<String>,
    pub head_branch: Option<String>,
    pub detached: bool,
    pub status: StatusDto,
    /// Whether the repository is shallow, repeated from the snapshot it came from.
    ///
    /// The status strip's 「浅克隆」 badge is driven by the *latest* known state, and the
    /// notice may well be the newest thing the shell has: without this flag a commit or a
    /// stage in a shallow repository would paint the disclosure off until the pull landed —
    /// a badge that lies for the duration of a filesystem read, which 4.12's honesty rule
    /// refuses.
    pub shallow: bool,
}

impl From<&Snapshot> for SnapshotNotice {
    fn from(snapshot: &Snapshot) -> Self {
        Self {
            repo_id: snapshot.repo_id.clone(),
            generation: snapshot.generation,
            head: snapshot.head.clone(),
            head_branch: snapshot.head_branch.clone(),
            detached: snapshot.detached,
            status: snapshot.status,
            shallow: snapshot.shallow,
        }
    }
}

/// Wire form of [`crate::app::watcher::WatchMode`]: how a repository's changes
/// are currently being detected (DESIGN.md 4.4 / 4.11 / §7).
///
/// A status concern rather than a snapshot field on purpose. The change list is
/// still correct in every mode — in `polling` it is merely up to one scan
/// interval behind, and in `disabled` it is whatever the last refresh saw — so
/// folding this into `Snapshot` would imply the snapshot itself is suspect, while
/// the status strip needs a message the snapshot cannot carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum WatchModeDto {
    /// The platform watcher is delivering events.
    Native,
    /// The OS refused the watch because a limit was reached, so the tree is
    /// scanned on a timer (DESIGN.md 4.11 「降级轮询并提示」).
    Polling,
    /// Nothing is watching; only an explicit refresh updates the view.
    Disabled,
    /// The watcher is alive but the OS discarded buffered notifications, so
    /// whatever happened in the gap is unknown.
    Overflow,
    /// Watching is off because the repository is parked while another tab is
    /// active (DESIGN.md 4.7 / 5.6). Ends as soon as the tab is activated.
    Parked,
}

/// Wire form of [`crate::app::watcher::WatchNotice`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WatchNoticeDto {
    pub mode: WatchModeDto,
    /// What the OS or the engine reported, for a tooltip and the log. Never
    /// interpolated into the message: engine copy renders no variables (the UI
    /// resolves `messageKey` and shows this separately), so a localised sentence
    /// stays localised whatever the OS said.
    pub detail: Option<String>,
}

impl From<crate::app::watcher::WatchMode> for WatchModeDto {
    fn from(mode: crate::app::watcher::WatchMode) -> Self {
        use crate::app::watcher::WatchMode;
        match mode {
            WatchMode::Native => Self::Native,
            WatchMode::Polling => Self::Polling,
            WatchMode::Disabled => Self::Disabled,
            WatchMode::Overflow => Self::Overflow,
            WatchMode::Parked => Self::Parked,
        }
    }
}

impl From<&crate::app::watcher::WatchNotice> for WatchNoticeDto {
    fn from(notice: &crate::app::watcher::WatchNotice) -> Self {
        Self {
            mode: notice.mode.into(),
            detail: notice.detail.clone(),
        }
    }
}

/// Where a repository's live update signal stands (DESIGN.md 4.4 / 5.7).
///
/// Emitted on open and whenever the mode *changes*, which is the only moment the
/// status strip can act on: a degraded watcher must be visible while it is
/// degrading, not only after the user notices a stale change list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WatchStatusEvent {
    pub repo_id: String,
    pub notice: WatchNoticeDto,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LogFrontierDto {
    #[specta(type = f64)]
    pub time: i64,
    pub id: String,
}

impl From<&crate::domain::logwalk::LogFrontierEntry> for LogFrontierDto {
    fn from(entry: &crate::domain::logwalk::LogFrontierEntry) -> Self {
        Self {
            time: entry.time,
            id: entry.id.to_hex(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LogFilterDto {
    pub user: Option<String>,
    pub text: Option<String>,
    pub hash: Option<String>,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub match_case: bool,
    /// `>` panel: inclusive lower bound on committer time, epoch seconds.
    /// `f64` mirrors [`LogFrontierDto::time`]: JS has no i64, and epoch seconds
    /// are far below 2^53.
    #[serde(default)]
    #[specta(type = Option<f64>)]
    pub since: Option<i64>,
    /// `>` panel: inclusive upper bound on committer time, epoch seconds. The UI
    /// sends the final second of the picked day so an end date includes that day.
    #[serde(default)]
    #[specta(type = Option<f64>)]
    pub until: Option<i64>,
    /// `>` panel: repository-relative paths, each matching the path and anything
    /// below it. Validated by the domain, which rejects pathspec magic and
    /// parent escapes rather than guessing at them.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Sort ▸（台账④）：显示序档位，缺省 = `committer_time`，与 ④ 落地前的行为
    /// 逐字节一致。随筛选条件一起出现在**每一页**请求上——游标只描述堆内容，换序
    /// 必须逐页同序，否则页间重叠/漏行。
    #[serde(default)]
    pub sort: LogSortDto,
    /// Graph Options「Show first parent」: walk the first-parent chain only.
    /// A row filter, not a sort, so it counts as active.
    #[serde(default)]
    pub first_parent: bool,
    /// Graph Options「No merges」: hide commits with more than one parent while
    /// keeping every parent reachable for the walk.
    #[serde(default)]
    pub no_merges: bool,
}

/// Wire form of [`crate::domain::logwalk::LogSort`]（Sort ▸，台账④）。域内枚举
/// 的中文设计注释（D54 兼容性、被否决档位）在 `domain/logwalk.rs`；这里是其镜像。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum LogSortDto {
    AuthorTime,
    Topo,
    /// Default arm: pure committer-time merged walk, byte-identical to pre-④
    /// behavior. `#[serde(other)]` also makes it the forward-compatible landing
    /// spot: a UI built against a *newer* binding that sends an arm this engine
    /// does not know degrades to today's behavior instead of failing the page.
    ///
    /// Last rather than first purely because serde rejects `#[serde(other)]`
    /// anywhere but on the final variant; the wire spelling is a name, so the
    /// declaration order carries no meaning the UI can depend on.
    #[serde(other)]
    #[default]
    CommitterTime,
}

impl From<LogSortDto> for LogSort {
    fn from(sort: LogSortDto) -> Self {
        match sort {
            LogSortDto::CommitterTime => LogSort::CommitterTime,
            LogSortDto::AuthorTime => LogSort::AuthorTime,
            LogSortDto::Topo => LogSort::Topo,
        }
    }
}

impl From<&LogFilterDto> for LogFilter {
    fn from(dto: &LogFilterDto) -> Self {
        Self {
            user: dto.user.clone().filter(|value| !value.trim().is_empty()),
            text: dto.text.clone().filter(|value| !value.trim().is_empty()),
            hash: dto.hash.clone().filter(|value| !value.trim().is_empty()),
            regex: dto.regex,
            match_case: dto.match_case,
            since: dto.since,
            until: dto.until,
            paths: dto.paths.clone(),
            sort: LogSort::from(dto.sort),
            first_parent: dto.first_parent,
            no_merges: dto.no_merges,
        }
    }
}

/// Wire form of [`crate::domain::logwalk::RefKind`]: the display class of one
/// ref chip. Kept as an enum rather than a `String` so the UI can `switch` on it
/// exhaustively (chip color, compact drop, left placement).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum RefKindDto {
    LocalBranch,
    CurrentBranch,
    Tag,
    RemoteBranch,
}

impl From<RefKind> for RefKindDto {
    fn from(kind: RefKind) -> Self {
        match kind {
            RefKind::LocalBranch => Self::LocalBranch,
            RefKind::CurrentBranch => Self::CurrentBranch,
            RefKind::Tag => Self::Tag,
            RefKind::RemoteBranch => Self::RemoteBranch,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RefBadgeDto {
    pub name: String,
    pub kind: RefKindDto,
}

impl From<&RefBadge> for RefBadgeDto {
    fn from(badge: &RefBadge) -> Self {
        Self {
            name: badge.name.clone(),
            kind: badge.kind.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitDto {
    pub id: String,
    pub parents: Vec<String>,
    pub refs: Vec<RefBadgeDto>,
    pub summary: String,
    pub author_name: String,
    pub author_email: String,
    #[specta(type = f64)]
    pub author_time: i64,
    pub committer_name: String,
    pub committer_email: String,
    #[specta(type = f64)]
    pub committer_time: i64,
    #[specta(type = f64)]
    pub time: i64,
    pub on_current: bool,
}

impl CommitDto {
    pub fn from_meta(meta: &CommitMeta, refs: &[RefBadge], current_ref: Option<&str>) -> Self {
        let on_current =
            current_ref.is_some_and(|current| refs.iter().any(|badge| badge.name == current));
        Self {
            id: meta.id.to_hex(),
            parents: meta.parents.iter().map(|oid| oid.to_hex()).collect(),
            refs: refs.iter().map(RefBadgeDto::from).collect(),
            summary: meta.summary.clone(),
            author_name: meta.author_name.clone(),
            author_email: meta.author_email.clone(),
            author_time: meta.author_time,
            committer_name: meta.committer_name.clone(),
            committer_email: meta.committer_email.clone(),
            committer_time: meta.committer_time,
            time: meta.time,
            on_current,
        }
    }
}

/// Wire form of [`crate::domain::logwalk::PathFilterState`]: whether the path
/// half of the `>` filter (2.4.2) actually constrained this page. The UI needs
/// the difference between "no commit touched that path" and "we could not tell":
/// rendering the second as the first is the failure class D32 rejects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PathFilterDto {
    /// No path was selected, so nothing was filtered.
    #[default]
    Off,
    /// Every candidate commit got a definite answer; the list is exact.
    Applied,
    /// The engine could not answer for every candidate. Confirmed matches are
    /// still listed, so the list may be shorter than the truth.
    Unavailable,
}

impl From<PathFilterState> for PathFilterDto {
    fn from(state: PathFilterState) -> Self {
        match state {
            PathFilterState::Off => Self::Off,
            PathFilterState::Applied => Self::Applied,
            PathFilterState::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LogPageDto {
    pub commits: Vec<CommitDto>,
    pub frontier: Vec<LogFrontierDto>,
    pub has_more: bool,
    /// State of the path filter for exactly this page.
    pub path_filter: PathFilterDto,
    /// `true` when the scan stopped at the engine's scan bound instead of at the
    /// frontier, so more matches may sit behind `frontier` even though the cheap
    /// filters kept rejecting everything. Only reachable with a path filter; the
    /// UI offers a continuation rather than claiming the list is finished.
    pub scan_truncated: bool,
}

/// Compare mode (2.14.2): three-dot uses the merge base, two-dot the left tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CompareModeDto {
    ThreeDots,
    TwoDots,
}

impl CompareModeDto {
    /// True when the base is the merge base (merge-base…right).
    pub fn is_three_dots(&self) -> bool {
        matches!(self, Self::ThreeDots)
    }
}

/// Default compare mode is three-dot (2.14.2 "默认三点").
impl Default for CompareModeDto {
    fn default() -> Self {
        Self::ThreeDots
    }
}

/// One changed path inside a comparison — the row both compare surfaces list
/// ([`CompareDto::files`] for branch/branch, [`CompareLocalDto::files`] for a
/// commit against the local checkout).
///
/// One type for both because the row is the same question in each: "what happened
/// to this path between the two sides". The local comparison does answer with two
/// kinds the commit-to-commit one cannot produce — `untracked` (a path no commit
/// holds) and `conflict` (an unresolved merge entry, which `--name-status` reports
/// as an ordinary modification, so it comes from the status lane) — but those are
/// values [`ChangeKindDto`] already has, and the badge, colour and label the user
/// learned in the Commit panel carry over unchanged. That is also why the local
/// row has no second "why" field: it would hold exactly the value `kind` holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ComparedFileDto {
    pub path: String,
    pub kind: ChangeKindDto,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CompareDto {
    /// Concrete commit ids the user entered (resolved from branches/tags).
    pub left: String,
    pub right: String,
    /// Resolved base: merge base for three dots, `left` for two dots.
    pub base: String,
    pub mode: CompareModeDto,
    pub commits: Vec<CommitDto>,
    pub files: Vec<ComparedFileDto>,
    pub has_more: bool,
    /// Cursor for the next page: number of commits already returned.
    #[specta(type = f64)]
    pub next: i64,
}

/// A commit compared against the **local checkout** (DESIGN.md 2.14.2 「Compare
/// with Local」; IDEA's "Compare with Local Version").
///
/// Deliberately a DTO of its own next to [`CompareDto`] rather than extra
/// optional fields on it. Compare-with-branch is a relation between two
/// commits: it has a resolvable base, a commit list to page through, and one
/// diff (base…right) behind every row. Compare-with-local has none of those —
/// there is nothing between a commit and the working tree to enumerate, the
/// base is the commit the user clicked, and the "right side" is state, not an
/// object with an id. Sharing one struct would mean `left: Option<String>` and
/// `commits: Vec<never>`: fields that exist only to be empty, and a UI that has
/// to guess which half is populated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CompareLocalDto {
    /// `rev` resolved to — the left side, and what every row's diff is
    /// against. Kept even though the caller passed `rev`: an abbreviation, a
    /// tag, or `HEAD~2` all resolve, and the header has to name what was
    /// actually compared (the gap ⑦ rule: the answer reports the comparison,
    /// never the request).
    pub commit: String,
    /// Subject line of [`Self::commit`], empty when the object has no readable
    /// metadata. A header that shows a bare hash next to a branch name is a
    /// worse answer than one that shows a hash alone, so this degrades to empty
    /// rather than failing the whole comparison.
    pub commit_subject: String,
    /// `true` when HEAD is detached, so the local checkout is not any branch's
    /// tip. The header says 「工作区」 instead of a branch name because naming a
    /// branch here would misdescribe which files the list came from.
    pub detached: bool,
    /// Branch whose tip HEAD sits on; `None` when [`Self::detached`] or when HEAD
    /// is unborn (an unborn HEAD names a branch that has no commits, so there is
    /// no tip to name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// `true` for a repository whose HEAD has no commit yet (fresh `git init`).
    /// The local side is then "the worktree and nothing else": every tracked and
    /// untracked file differs from a chosen commit, and there is no branch to
    /// name. Kept separate from `detached` because an unborn HEAD *names* a
    /// branch that happens to have no commits — collapsing the two would tell the
    /// user they are detached when they are not.
    pub unborn_head: bool,
    /// Every path the local checkout moved away from [`Self::commit`], sorted.
    ///
    /// Deliberately uncapped, like [`CompareDto::files`] and the status list on
    /// [`Snapshot`]: a row is a path plus a kind, so a repository with a huge
    /// working-tree delta already sends that shape on every refresh. Capping only
    /// this list would make it the one surface in the app where a long change set
    /// silently shortens, and the user would read a short list as "the commit is
    /// close to my checkout". There is no paging cursor either — the rows come
    /// from one diff plus one status read, so a "next page" button would re-read
    /// the whole repository to hand out rows the first response already had.
    pub files: Vec<ComparedFileDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DivergenceDto {
    pub ahead: u32,
    pub behind: u32,
}

impl From<Divergence> for DivergenceDto {
    fn from(divergence: Divergence) -> Self {
        Self {
            ahead: divergence.ahead.min(u32::MAX as usize) as u32,
            behind: divergence.behind.min(u32::MAX as usize) as u32,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamDto {
    pub remote: String,
    pub branch: String,
}

impl From<&Upstream> for UpstreamDto {
    fn from(upstream: &Upstream) -> Self {
        Self {
            remote: upstream.remote.clone(),
            branch: upstream.branch.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchDto {
    pub name: String,
    pub id: String,
    pub is_head: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<UpstreamDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divergence: Option<DivergenceDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteGroupDto {
    pub remote: String,
    pub branches: Vec<BranchDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TagDto {
    pub name: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchTreeDto {
    pub head: Option<String>,
    pub local: Vec<BranchDto>,
    pub remotes: Vec<RemoteGroupDto>,
    pub tags: Vec<TagDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFileDto {
    pub path: String,
    pub kind: ChangeKindDto,
    /// Rename source, `Some` only for a `renamed` row — see
    /// [`crate::ports::ChangedFile::old_path`] for why the commit lane carries it
    /// (one `commit_detail` read feeds both the details list and the diff header,
    /// so the two cannot disagree) and why a copy row's source must NOT be
    /// labelled 「重命名自」 by a consumer.
    ///
    /// `skip_serializing_if` keeps this off the wire for every non-rename row
    /// rather than sending `null` per changed file across a 1000-file commit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitDetailDto {
    pub id: String,
    pub parents: Vec<String>,
    pub tree: Option<String>,
    pub author_name: String,
    pub author_email: String,
    #[specta(type = f64)]
    pub author_time: i64,
    pub committer_name: String,
    pub committer_email: String,
    #[specta(type = f64)]
    pub committer_time: i64,
    pub message: String,
    /// Every ref pointing at this commit, in chip display order.
    ///
    /// The Log row shows a capped subset (5.5), so the details pane is the place
    /// that must show the full list; deriving it from already-loaded log rows
    /// would silently omit a ref whose commit has not been paged in yet.
    pub refs: Vec<RefBadgeDto>,
    pub changed_files: Vec<ChangedFileDto>,
}

impl CommitDetailDto {
    /// `refs` comes from the session ref map, not from the read adapter: only the
    /// session knows which local branch is checked out, and therefore which chip
    /// is the current one (2.4.2). The caller passes badges already sorted for
    /// display, like `CommitDto::from_meta` receives.
    pub fn new(detail: CommitDetail, refs: &[RefBadge]) -> Self {
        Self {
            id: detail.id.to_hex(),
            parents: detail.parents.iter().map(|oid| oid.to_hex()).collect(),
            tree: detail.tree.map(|oid| oid.to_hex()),
            author_name: detail.author_name,
            author_email: detail.author_email,
            author_time: detail.author_time,
            committer_name: detail.committer_name,
            committer_email: detail.committer_email,
            committer_time: detail.committer_time,
            message: detail.message,
            refs: refs.iter().map(RefBadgeDto::from).collect(),
            changed_files: detail
                .changed_files
                .into_iter()
                .map(|file| ChangedFileDto {
                    path: file.path.as_str().to_string(),
                    kind: file.kind.into(),
                    old_path: file.old_path.map(|path| path.as_str().to_string()),
                })
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DiffStatusDto {
    Text,
    Binary,
    /// Both sides of the pair are renderable bitmaps within the caps
    /// (`domain::imagediff`); the viewer fetches the raw bytes separately.
    Image,
    Oversized,
    Absent,
}

/// Kind of a rendered diff row: the wire form of `LineStatus` so the UI
/// pattern-matches instead of comparing string literals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum LineStatusDto {
    Context,
    Removed,
    Added,
}

impl From<LineStatus> for LineStatusDto {
    fn from(status: LineStatus) -> Self {
        match status {
            LineStatus::Context => Self::Context,
            LineStatus::Removed => Self::Removed,
            LineStatus::Added => Self::Added,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffLineDto {
    pub left_line: Option<u32>,
    pub right_line: Option<u32>,
    pub status: LineStatusDto,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffHunkDto {
    pub left_start: u32,
    pub left_count: u32,
    pub right_start: u32,
    pub right_count: u32,
    pub lines: Vec<FileDiffLineDto>,
}

/// The wire form of [`crate::domain::imagediff::ImageFormat`] — the format a
/// side's own header declared. The viewer needs it to build the Blob it hands
/// `<img>`: a Blob without a MIME type makes the decoder guess from the payload,
/// which is a second, weaker header parse in a layer that cannot refuse a lying
/// one. Totality is the point of the enum: a new domain format has to be added
/// here, and the `IMAGE_MIME` map on the UI side then fails to compile until it
/// answers the new arm.
///
/// `Webp` is spelled for serde: snake_case of it is `webp`, which is the MIME
/// subtype the viewer puts in the Blob. The domain's `WebP` spelling would
/// serialise to `web_p`, a subtype no decoder has ever been handed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormatDto {
    Png,
    Gif,
    Jpeg,
    Webp,
}

impl From<ImageFormat> for ImageFormatDto {
    fn from(format: ImageFormat) -> Self {
        match format {
            ImageFormat::Png => Self::Png,
            ImageFormat::Gif => Self::Gif,
            ImageFormat::Jpeg => Self::Jpeg,
            ImageFormat::WebP => Self::Webp,
        }
    }
}

/// One side of an image pair, as its header declared it (Rust mirror of the
/// `ImageInfoDto` the viewer already consumes).
///
/// `width`/`height` are deliberately the header's *claim*, not a decoded
/// measurement, and the difference decides exactly one thing: the wipe/fade
/// comparison is offered when the two pairs are equal, so that judgement must be
/// made from the same numbers the engine used to admit the file. Reading
/// `naturalWidth` off a live `<img>` instead would hand the decision to the
/// webview's decoder — a second authority that can disagree (EXIF orientation,
/// a decoder that resamples) with the one that gated the memory budget.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfoDto {
    pub format: ImageFormatDto,
    pub width: u32,
    pub height: u32,
    /// Compressed bytes on that side — the number the per-side byte cap is
    /// checked against, so the caption can state it before a single byte is
    /// fetched.
    #[specta(type = f64)]
    pub bytes: u64,
}

impl ImageInfoDto {
    /// Project the one verdict shape that carries a full header *and* has
    /// already passed both caps. Taking the whole verdict instead of
    /// `(format, width, height)` is the point: the over-cap arms also carry
    /// dimensions, and a caller that forgot to branch would otherwise put
    /// "the transport will refuse this" behind a caption that promises a render.
    /// Those arms yield `None`, which forces every caller to answer "what do I
    /// show instead?" — for the diff status that answer is `Oversized`.
    pub(crate) fn from_verdict(verdict: ImageVerdict, bytes: u64) -> Option<Self> {
        match verdict {
            ImageVerdict::Previewable {
                format,
                width,
                height,
            } => Some(Self {
                format: format.into(),
                width,
                height,
                bytes,
            }),
            _ => None,
        }
    }
}

/// Both sides' metadata, present only when `status === 'image'` (imagediff
/// decision doc §4: the pair, not the side, is the unit the viewer renders).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ImagePairInfoDto {
    pub base: ImageInfoDto,
    pub worktree: ImageInfoDto,
}

/// Which side of the pair the byte request is for. A wire type rather than a
/// bool because "base"/"worktree" is the vocabulary the viewer already shows in
/// its pane captions, and a `true`/`false` in the IPC log of a support request
/// would not identify anything.
///
/// The asymmetry the variants hide is deliberate: `Worktree` with no `rev`
/// means the file on disk, `Base` with no `rev` means HEAD. The caller that
/// needs anything else passes a revision explicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ImageSideDto {
    Base,
    Worktree,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffDto {
    pub status: DiffStatusDto,
    pub hunks: Vec<FileDiffHunkDto>,
    pub change_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub base_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub worktree_size: Option<u64>,
    /// Line endings of the two sides this answer was computed from (DESIGN.md 2.3).
    /// IDEA prints one over each number column — the baseline side's on the left,
    /// the worktree side's on the right — and the two can differ (a CRLF baseline
    /// against an LF worktree is exactly the whole-file diff this header explains).
    /// Both are measured from the same bytes the hunks were built from, so the
    /// header cannot name a line ending the rows do not have. `None` means there
    /// were no bytes for that side (an absent or refused side), never a platform
    /// guess.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_eol: Option<EolProfileDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_eol: Option<EolProfileDto>,
    /// Filled for `Image` only. `Option` rather than a default so the field
    /// cannot be read as data for a status the engine never promised a preview
    /// for — every other status answers `None`, and the UI's optional field is
    /// the same statement on its side of the boundary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<ImagePairInfoDto>,
    /// Which content the left column was compared against, stated by the engine
    /// rather than inferred from the request (gap ⑦, DESIGN.md 2.3).
    ///
    /// `Option` because the reads written before this field are honest without
    /// it — their baseline is fixed by which command was called — while every
    /// read that can be aimed at a chosen revision must fill it: a header that
    /// says `Current version` while the pane shows `v2.9.0` is the D40 class of
    /// wrong-claim bug this project already agreed to close at the boundary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<DiffBaseDto>,
    /// Content token of the worktree side this answer was computed from
    /// (DESIGN.md D101). It is what lets 「还原此 Hunk」 answer "is the file still the
    /// one you clicked in" instead of "does your hunk number happen to be in range":
    /// the caller sends this string back as `viewed_token` and the engine compares it
    /// against a hash of the bytes it re-reads at write time.
    ///
    /// A hash rather than the bytes or a timestamp: the bytes would put a whole file on
    /// IPC for a check the webview cannot perform, and an mtime cannot distinguish "an
    /// editor saved it" from "the editor touched it on focus" — the false refusal that
    /// makes a confirmation gate feel broken and gets switched off.
    ///
    /// `None` whenever there are no worktree bytes to vouch for (absent side, oversized
    /// side the read gate refused, or a read predating this field). That weakens the
    /// revert lane's staleness verdict to the range check, which is the documented
    /// degraded mode in [`crate::domain::hunk_revert`] — never a silent pass.
    ///
    /// Baseline-independent by nature: it hashes the *worktree* side, so it describes the
    /// right column of any of the three baselines, and every read that has those bytes
    /// fills it. Uniform filling is deliberate — a field present only for HEAD reads
    /// would make the UI's "remember what I drew" state depend on which tab was open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_token: Option<String>,
    /// The path this file had in the base, when the lane that produced this answer
    /// knows it (DESIGN.md D106 ⑤'s remaining half).
    ///
    /// It exists because a rename read as two blobs is invisible as a rename: the
    /// base is absent and the target is present, which the waterfall renders as
    /// `Added` — a header that says 「新增文件」 over a pane whose left column is a
    /// whole file of content the user can scroll through. The content is honest; the
    /// one-word status beside it is not. This field lets the header say 「重命名自
    /// &lt;old&gt;」 in a sentence of the same shape as the Changes list's
    /// `commit.renameFrom`.
    ///
    /// **This field states a provenance, and it re-aims the left column.** The
    /// revision pair is unchanged — HEAD-vs-index for the staged tab,
    /// commit-vs-first-parent for the commit tab — but the base *path* becomes the
    /// source, because the destination never existed in the base and reading it
    /// there answers `Absent`. That answer is not neutral: an absent base has no
    /// lines, so every line of the file renders as added — a pane of nothing but
    /// green next to a sentence saying 「由 … 改名而来」, describing a comparison the
    /// repository does not contain (a rename whose hunks claim all of the content
    /// is new). Only the two-sides-absent pair renders the `Absent` notice, so
    /// nothing else in the waterfall would flag the mismatch.
    ///
    /// Reading the source instead gives git's own answer under `-M`: a pure rename
    /// renders an empty diff plus this sentence (the bytes did not change), and a
    /// rename-with-edit renders only the lines that changed — which is the one
    /// question the pane is opened to answer.
    ///
    /// **Why this cannot move a user's click.** Re-aimed hunks are indexed against
    /// a different pair than the row-wise lanes assume, so the invariant is enforced
    /// at those lanes, not left to this field: every hunk- and line-grain write
    /// refuses a `ChangeKind::Renamed` row before it reads a pair —
    /// `unstage_lines`/`unstage_hunks` answer `unstage.rename` ("the whole file
    /// instead"), `revert_hunks` carries `renamed` into `hunk_revert::assess`, and
    /// `stage_hunks` reads the worktree pair, which git never reports as a rename
    /// (delete + untracked). A rename therefore has no hunk-grain click to misplace.
    /// Any future lane that accepts a rename at line or hunk grain must resolve its
    /// indices against the same source path this field names.
    ///
    /// Filled by exactly the two reads that can *prove* it and no others:
    /// - the staged tab, from the staged `ChangeKind::Renamed` row that already
    ///   gates this tab's `diff.not_changed` check;
    /// - the commit tab, from `commit_detail`'s row for this path — the same read
    ///   the details pane lists rows from, so header and list cannot disagree.
    ///
    /// Deliberately `None` for the worktree tabs and for a user-picked revision:
    /// git reports a worktree-side rename as delete + untracked (probe
    /// `.tmp/r41-rnprobe/probe.sh` §C2/C3), so there is no source to state, and a
    /// revspec baseline is an arbitrary pair that git never classified as a rename
    /// — guessing one from "both sides exist" would be a second, weaker rename
    /// detector (D60: an inferred answer where an absent one is the truth).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rename_from: Option<String>,
    /// Total lines on each side of the compared pair (DESIGN.md 5.4, D216).
    ///
    /// Present exactly when the answer is a text diff — the collapsed-fragment
    /// placeholder needs the head/tail gap sizes, and only a rendered text pair
    /// has line counts to state. A notice or image answer has no lines, so the
    /// fields stay absent rather than claiming `Some(0)` for a side that was
    /// never split.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_lines: Option<u32>,
    /// Right (current-side) counterpart of [`Self::left_lines`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_lines: Option<u32>,
}

impl FileDiffDto {
    pub fn text(diff: &FileDiff, base_size: Option<u64>, worktree_size: Option<u64>) -> Self {
        Self {
            status: DiffStatusDto::Text,
            hunks: diff
                .hunks
                .iter()
                .map(|hunk| FileDiffHunkDto {
                    left_start: hunk.left_start,
                    left_count: hunk.left_count,
                    right_start: hunk.right_start,
                    right_count: hunk.right_count,
                    lines: hunk
                        .lines
                        .iter()
                        .map(|line| FileDiffLineDto {
                            left_line: line.left_line,
                            right_line: line.right_line,
                            status: LineStatusDto::from(line.status),
                            text: line.text.clone(),
                        })
                        .collect(),
                })
                .collect(),
            change_count: diff.change_count as u32,
            base_size,
            worktree_size,
            image: None,
            base: None,
            base_eol: None,
            worktree_eol: None,
            worktree_token: None,
            rename_from: None,
            left_lines: Some(diff.left_lines as u32),
            right_lines: Some(diff.right_lines as u32),
        }
    }

    /// States the baseline this answer was produced against. A builder rather
    /// than a parameter on [`Self::text`]/[`Self::notice`] because most reads
    /// have one fixed baseline and must not be forced to invent a label for it;
    /// only the aimable reads (gap ⑦) call this.
    pub fn with_base(mut self, base: DiffBaseDto) -> Self {
        self.base = Some(base);
        self
    }

    pub fn notice(
        status: DiffStatusDto,
        base_size: Option<u64>,
        worktree_size: Option<u64>,
    ) -> Self {
        Self {
            status,
            hunks: Vec::new(),
            change_count: 0,
            base_size,
            worktree_size,
            image: None,
            base: None,
            base_eol: None,
            worktree_eol: None,
            worktree_token: None,
            rename_from: None,
            left_lines: None,
            right_lines: None,
        }
    }

    /// The one constructor that carries the pair metadata, so "the Image status
    /// always comes with its two headers" is a fact the type enforces at the call
    /// site rather than a convention `notice` could silently break.
    pub fn image(pair: ImagePairInfoDto, base_size: u64, worktree_size: u64) -> Self {
        Self {
            status: DiffStatusDto::Image,
            hunks: Vec::new(),
            change_count: 0,
            base_size: Some(base_size),
            worktree_size: Some(worktree_size),
            image: Some(pair),
            base: None,
            base_eol: None,
            worktree_eol: None,
            worktree_token: None,
            rename_from: None,
            left_lines: None,
            right_lines: None,
        }
    }

    /// States the content token of the worktree side this answer was computed
    /// from. A builder beside [`Self::with_base`] for the same reason: only the
    /// reads that hold those bytes can fill it, and a constructor parameter would
    /// make every notice-shaped answer invent one.
    pub fn with_worktree_token(mut self, token: String) -> Self {
        self.worktree_token = Some(token);
        self
    }

    /// States the measured line endings of the two columns. A builder for the
    /// same reason as [`Self::with_worktree_token`]: `notice` answers hold no
    /// text rows, so only the branch that actually read the bytes may name their
    /// endings. `None` on either side stays honest — an absent side has no bytes
    /// to measure — and the UI prints its neutral "EOL ?" for that column.
    pub fn with_eols(mut self, base: EolProfileDto, worktree: EolProfileDto) -> Self {
        self.base_eol = Some(base);
        self.worktree_eol = Some(worktree);
        self
    }

    /// States the base-side path when the calling read can prove one — see the
    /// field's doc for which two reads those are. A builder for the same reason
    /// [`Self::with_base`] is one: the renderer that computes the waterfall knows
    /// nothing about renames, and threading a fourth parameter through
    /// `compute_pair_dto` would put a fact it cannot verify into the signature of
    /// the function that must not guess.
    pub fn with_rename_from(mut self, old_path: &RepoPath) -> Self {
        self.rename_from = Some(old_path.as_str().to_string());
        self
    }
}

impl From<ContentStatus> for DiffStatusDto {
    fn from(status: ContentStatus) -> Self {
        match status {
            ContentStatus::Text(_) => Self::Text,
            ContentStatus::Binary => Self::Binary,
            ContentStatus::Oversized => Self::Oversized,
            ContentStatus::Absent => Self::Absent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum WhitespaceStrategyDto {
    DoNotIgnore,
    TrimWhitespaces,
    IgnoreWhitespaces,
    IgnoreWhitespacesAndEmptyLines,
    IgnoreFormatting,
}

impl From<WhitespaceStrategy> for WhitespaceStrategyDto {
    fn from(strategy: WhitespaceStrategy) -> Self {
        match strategy {
            WhitespaceStrategy::DoNotIgnore => Self::DoNotIgnore,
            WhitespaceStrategy::TrimWhitespaces => Self::TrimWhitespaces,
            WhitespaceStrategy::IgnoreWhitespaces => Self::IgnoreWhitespaces,
            WhitespaceStrategy::IgnoreWhitespacesAndEmptyLines => {
                Self::IgnoreWhitespacesAndEmptyLines
            }
            WhitespaceStrategy::IgnoreFormatting => Self::IgnoreFormatting,
        }
    }
}

impl From<WhitespaceStrategyDto> for WhitespaceStrategy {
    fn from(strategy: WhitespaceStrategyDto) -> Self {
        match strategy {
            WhitespaceStrategyDto::DoNotIgnore => Self::DoNotIgnore,
            WhitespaceStrategyDto::TrimWhitespaces => Self::TrimWhitespaces,
            WhitespaceStrategyDto::IgnoreWhitespaces => Self::IgnoreWhitespaces,
            WhitespaceStrategyDto::IgnoreWhitespacesAndEmptyLines => {
                Self::IgnoreWhitespacesAndEmptyLines
            }
            WhitespaceStrategyDto::IgnoreFormatting => Self::IgnoreFormatting,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum GroupModeDto {
    Directory,
    Module,
}

impl From<GroupModeDto> for GroupMode {
    fn from(mode: GroupModeDto) -> Self {
        match mode {
            GroupModeDto::Directory => Self::Directory,
            GroupModeDto::Module => Self::Module,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum IgnoreTargetDto {
    Gitignore,
    Exclude,
}

/// Which content the left column of a diff is compared against
/// (DESIGN.md 2.3 「右侧 `Current version` 决定对比基」, gap ⑦).
///
/// A tagged enum even though two of the three arms carry no data: the wire value
/// then says which baseline was asked for, so a renderer never has to guess
/// whether an absent `revspec` means "HEAD" or "the index" — the exact
/// `None` collision [`crate::ports::DiffScope`] documents for
/// [`crate::ports::GitRead::diff_content`]. Adding a fourth baseline (a build's
/// tree, a stash entry, a patch's pre-image) is one arm here, not a new field
/// that every arm has to explain.
///
/// Struct variant rather than a newtype: the surface is internally tagged
/// (`tag = "type"`, like [`RepoCommand`] itself), and serde cannot internally
/// tag a newtype over a plain string — it would fail at runtime, not at compile
/// time, which is the worst place to discover a wire-format decision.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum DiffBaselineDto {
    /// HEAD's blob — what the change list's rows are computed against, and
    /// therefore the default: a caller with no picker must not have to know the
    /// concept exists to keep the behaviour it already had.
    #[default]
    Head,
    /// The index (stage 0) blob. `Head` and `Index` stay separate arms rather
    /// than one "resolve this for me" arm because they answer differently under
    /// an unborn HEAD: `Head` has no baseline at all, `Index` still has the
    /// staged bytes (2.9.1).
    Index,
    /// One user-chosen revision.
    Revspec {
        /// The revspec text the user picked or typed.
        ///
        /// Carries the spec rather than a resolved oid on purpose: the label in
        /// the header has to be the name the user chose (`v2.9.0`, not its hash),
        /// the spec is what survives a refresh (re-pick, not re-resolve), and
        /// resolving it late means one resolution path for typed and picked
        /// revisions alike.
        spec: String,
    },
}

/// The baseline a diff answer was actually produced against (gap ⑦).
///
/// Reported back instead of echoed because the two can differ in the way that
/// matters: a spec resolves to a concrete commit, so a rebase or a branch move
/// between two refreshes shows up here as a different id — which is the fact the
/// header states and the reason a stale line selection cannot be trusted.
///
/// Carries the [`DiffBaselineDto`] rather than a display string, so the renderer
/// branches on the tag it already has a type for instead of comparing the
/// literal `"HEAD"` against a literal it invented. What a HEAD baseline is
/// *called* belongs to the locale catalog (DESIGN.md 2.3 shows `Current
/// version`), not to the engine: an engine-supplied label would be an
/// untranslated word in every language but one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffBaseDto {
    /// Which of the three locations the left column's content came from.
    pub baseline: DiffBaselineDto,
    /// Resolved commit id. `None` when the baseline is not a commit: the index
    /// holds no commit, and an unborn HEAD is a real state, not a failure.
    ///
    /// Stays a hex string like every other id on this boundary (`CommitDto::id`):
    /// a 40-character value has no honest `number` representation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_oid: Option<String>,
}

/// Which read one detached Diff window must open (DESIGN.md 缺口二 「在独立窗口中打
/// 开」, D75 缺口二 对盘更正 / D100 ⑥ / D109 ⑥).
///
/// This is the same four-way choice [`DiffTab`] models on the UI side, expressed as
/// a wire type because the request crosses a process boundary: the click happens in
/// one webview and the read happens in another, so "which comparison did the user
/// have on screen" has to be *said* rather than inferred from a store the new window
/// cannot see. One arm per [`crate::ports::DiffScope`]-sized read, mirroring the
/// tab union for the reason that union's doc gives: a flat bag of optional revisions
/// would let a caller build a `{ commit, stash }` request that no single read
/// answers, and the engine's `side` parameter is the same three words for all four.
///
/// `path` deliberately stays on the wrapper rather than inside each arm: every arm
/// reads one file, so a per-arm path would be four copies of one field that can
/// disagree with each other and with the wrapper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DiffTargetDto {
    /// Worktree bytes against a selectable baseline (2.6 变更区) — the scope where
    /// hunk/line *staging* applies.
    Worktree {
        /// The baseline the detached tab compares against.
        ///
        /// `None` means "a freshly opened tab", which is `DEFAULT_BASELINE` (HEAD)
        /// for the reason `DiffTab::worktree`'s doc gives: the row the user clicked
        /// counts the HEAD↔worktree pair, so inheriting some other tab's pick would
        /// put a different comparison under a number they just acted on. An arm
        /// rather than `DiffBaselineDto::default()` because the two spellings mean
        /// the same thing only by accident — `Index` is a real choice a caller must
        /// be able to distinguish from "no choice was made".
        #[serde(skip_serializing_if = "Option::is_none")]
        baseline: Option<DiffBaselineDto>,
        /// The ref the user actually picked (`v1.2`), display-only — same rule as
        /// [`DiffTab`]'s `baselineLabel`, and the reason it is not inside the
        /// `baseline` arm: a resolved tag cannot name itself.
        #[serde(skip_serializing_if = "Option::is_none")]
        baseline_label: Option<String>,
    },
    /// Index bytes against HEAD (2.9.1 暂存区 diff) — the scope where line *unstage*
    /// applies. Addressed by path alone: the index is per-repository state, so there
    /// is no revision to pin.
    Staged,
    /// One file of one commit against its first parent (2.9.5 变更文件).
    Commit {
        /// Full commit id, never an abbreviation (D45 ③: a write side must not let
        /// git re-interpret what the read side already resolved).
        commit_id: String,
    },
    /// One file of one stash entry (2.14.1).
    Stash {
        /// The entry's oid, not its `stash@{N}` label — a label is a reflog position
        /// that renumbers whenever the list changes.
        stash_id: String,
        /// The flag `stashShow` reported for this path: the untracked half lives in
        /// the entry's third parent and has no baseline, so it is a different read
        /// rather than a different label.
        untracked: bool,
        /// Display-only A/M/D badge; the content read cannot report it because a
        /// comparison does not carry the rename detection the listing performed.
        change_kind: ChangeKindDto,
    },
}

/// What 「在独立窗口中打开」 asks a *new* webview to show: which repository to open
/// and which comparison to seed (DESIGN.md 缺口二).
///
/// A struct with both halves rather than two parked payloads, because the two arrive
/// together or not at all: a detached window that opened the repository but lost the
/// target shows an empty pane (a window the user did not ask for), and a target with
/// no repository is unrenderable. [`crate::app::router`] resolves the repository from
/// the same path the main window already has open, so the two windows share one
/// engine session — `RepoId` is the canonical repo path, and DESIGN.md 4.7 prices a
/// second *session* as the expensive thing, not a second pane.
///
/// The type lives in `api` rather than in the shell crate even though the shell is
/// what transports it: it names engine concepts ([`DiffBaselineDto`],
/// [`ChangeKindDto`]) and its UI mirror is guarded by `ui/scripts/check-bindings.mjs`
/// against this file. A shell-local type would sit outside that gate — the exact hole
/// the `check-bindings` input list calls out for `HostKeyProbeDto`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DetachDto {
    /// Absolute repository path — the same string `Launch::OpenPath` carries, so the
    /// webview opens it through the one path-opening handler a folder drop uses.
    ///
    /// Named `repo_path` rather than `path` because this struct carries two paths and
    /// only one of them is the read target. The engine's naming rule for a bare
    /// `path` is "repository-relative file" (every listing and read DTO in this
    /// module), so claiming the short name for the repository would make the sibling
    /// field a lie about which of the two conventions it follows.
    pub repo_path: String,
    /// Repository-relative path of the ONE file this pane reads — the field
    /// [`DiffTargetDto`]'s doc says belongs on the wrapper. Without it the receiving
    /// webview has a repository and a scope but no subject: it would open the diff of
    /// the repo root as if that were a file, which is the one outcome worse than not
    /// opening the window, because the pane looks populated while answering a question
    /// nobody asked.
    pub path: String,
    /// The comparison to seed the detached pane with.
    pub target: DiffTargetDto,
}

impl From<IgnoreTargetDto> for IgnoreTarget {
    fn from(target: IgnoreTargetDto) -> Self {
        match target {
            IgnoreTargetDto::Gitignore => Self::Gitignore,
            IgnoreTargetDto::Exclude => Self::Exclude,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AmendOptionsDto {
    pub keep_message: bool,
    pub keep_author: bool,
    pub keep_committer: bool,
}

impl From<AmendOptionsDto> for AmendOptions {
    fn from(options: AmendOptionsDto) -> Self {
        Self {
            keep_message: options.keep_message,
            keep_author: options.keep_author,
            keep_committer: options.keep_committer,
        }
    }
}

impl From<AmendOptions> for AmendOptionsDto {
    fn from(options: AmendOptions) -> Self {
        Self {
            keep_message: options.keep_message,
            keep_author: options.keep_author,
            keep_committer: options.keep_committer,
        }
    }
}

/// Commit author override (2.11.2 "Author…"): this commit only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitAuthorDto {
    pub name: String,
    pub email: String,
}

/// Extra commit options behind the Commit button's ⚙ menu (2.11.2).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitOptionsDto {
    #[serde(default)]
    pub sign_off: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<CommitAuthorDto>,
    /// `None` follows the global `git.runHooks` setting; `Some(false)` is the
    /// per-commit "Do not run Git commit hooks".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_hooks: Option<bool>,
    /// `None` follows the global `git.signCommits` setting (2.13.1 「Git: 签名」);
    /// `Some(true)` / `Some(false)` decide this one commit.
    ///
    /// Three states rather than a `bool` for the same reason as `run_hooks` above:
    /// a panel that can only say yes-or-no would have to write the global setting to
    /// change its mind once, and 「这次不签」 is a decision about *this* commit — the
    /// user is allowed to skip a signature on a throwaway commit without changing
    /// what every later commit does. A plain `bool` cannot express "the panel has no
    /// opinion", so the settings page and the panel would both be authoritative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign: Option<bool>,
    /// Paths the caller selected through their STAGED row only (D1, the commit
    /// scope defect). The write lane must take the index entry as-is for these
    /// paths and never re-stage them from the working tree: a file with both a
    /// staged and an unstaged change (`MM a.txt`) is committed from the index,
    /// and the unstaged half stays in the work tree.
    ///
    /// Absent means the legacy path-list semantics (every selected path is
    /// staged from the work tree first), so a caller that has not adopted the
    /// stage-aware selection — including an older UI bundle — keeps behaving
    /// exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_only: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitResultDto {
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PushStatusDto {
    Pushed,
    SkippedNoUpstream,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PushHintDto {
    pub remote: Option<String>,
    pub branch: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitAndPushResultDto {
    pub commit: CommitResultDto,
    pub push: PushStatusDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_hint: Option<PushHintDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_error: Option<ApiError>,
}

/// Newest distinct commit subjects for the commit-panel history menu (5.3).
///
/// Unlike the bounded reads of DESIGN.md 4.5 that carry a `has_more` (D143), this
/// answer has none, and that is the design rather than an oversight: the depth the
/// menu asks for *is* the engine's clamp (see `RECENT_MESSAGES_LIMIT` in
/// `core/src/app/mod.rs`), so there is no withheld remainder to announce — every
/// subject the answer carries is in the menu, and the menu is scrollable. A sentence
/// naming a bound here would promise rows the clamp makes unreachable. The UI mirrors
/// that clamp in `ui/src/lib/recentMessages.ts`, pinned by a test reading this file.
///
/// The peer set is named by its field rather than counted: a count here would be a
/// second answer to a question this file already answers, and the first to go stale.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentMessagesDto {
    pub messages: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RollbackResultDto {
    pub tracked_count: u32,
    pub added_count: u32,
}

/// One ignored path as it crosses the IPC boundary (DESIGN.md 2.11.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IgnoredFileDto {
    pub path: String,
    /// Directory entry: git collapsed the whole subtree into this row.
    pub directory: bool,
    pub rule: IgnoreRuleDto,
}

/// The ignore rule that hid a path. Every field is optional because git only
/// reports provenance when `check-ignore` matches; the UI must degrade to a
/// plain greyed-out row instead of inventing a source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IgnoreRuleDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

/// Why a path stops a checkout (DESIGN.md 2.10.4). The variant decides which
/// recovery the shell offers, so it travels instead of a flat path list: work the
/// user wrote (local changes) can be stashed away, an untracked collision can only
/// be renamed, and a removal the index already recorded is cleared by unstaging it.
/// Mirrors domain::checkout::BlockReason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum BlockReasonDto {
    LocalChanges,
    Untracked,
    StagedRemoval,
}

/// One path a checkout would overwrite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BlockedPathDto {
    pub path: String,
    pub reason: BlockReasonDto,
}

impl From<BlockReason> for BlockReasonDto {
    fn from(reason: BlockReason) -> Self {
        match reason {
            BlockReason::LocalChanges => Self::LocalChanges,
            BlockReason::Untracked => Self::Untracked,
            BlockReason::StagedRemoval => Self::StagedRemoval,
        }
    }
}

impl From<BlockedPath> for BlockedPathDto {
    fn from(blocked: BlockedPath) -> Self {
        Self {
            path: blocked.path.as_str().to_string(),
            reason: BlockReasonDto::from(blocked.reason),
        }
    }
}

/// The per-reason totals of a refusal, as the shell receives them.
///
/// Carried beside [`CheckoutBlockedDto::blocked_count`] because that total cannot answer
/// the question the dialog's footer is built from: the rows are sorted across the mixed
/// reasons and cut at [`crate::domain::checkout::MAX_BLOCKED_PATHS`], so a window of a
/// hundred locally modified paths contains no untracked row while five untracked files are
/// still in the way. The dialog would then offer 「丢弃并切换」— a delete for work D123
/// forbids deleting from here — and withhold 「改名」, which is the exit those five files
/// have. The same three numbers are what
/// [`crate::app::session::RepoSession::checkout_branch_stashing`] refuses on, so the
/// button and the guard are answered by one reading rather than two.
///
/// Nested rather than three more `u32`s beside `blockedCount`: these are one partition of
/// one list, and four adjacent counts of the same type is a shape where swapping two of
/// them compiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BlockCountsDto {
    pub local_changes: u32,
    pub untracked: u32,
    pub staged_removal: u32,
}

impl From<crate::domain::checkout::BlockCounts> for BlockCountsDto {
    fn from(counts: crate::domain::checkout::BlockCounts) -> Self {
        Self {
            local_changes: counts.local_changes as u32,
            untracked: counts.untracked as u32,
            staged_removal: counts.staged_removal as u32,
        }
    }
}

/// The blocked list as it crosses IPC: capped rows plus the full count, the same
/// honesty pattern as IgnoredListDto (D34).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutBlockedDto {
    pub blocked: Vec<BlockedPathDto>,
    /// Total number of blocking paths, before the cap.
    pub blocked_count: u32,
    /// The same total split by reason, also before the cap — see [`BlockCountsDto`] for
    /// why the capped rows cannot stand in for it.
    pub by_reason: BlockCountsDto,
    pub truncated: bool,
}

impl From<CheckoutPlan> for CheckoutBlockedDto {
    fn from(plan: CheckoutPlan) -> Self {
        Self {
            blocked: plan.blocked.into_iter().map(BlockedPathDto::from).collect(),
            blocked_count: plan.blocked_count as u32,
            by_reason: plan.by_reason.into(),
            truncated: plan.truncated,
        }
    }
}

/// Outcome of a checkout request (DESIGN.md 2.10.4). A tagged union rather than
/// an error because the refusal is the expected answer when the worktree is dirty:
/// the pre-check and the switch run inside one session lock, so the shell gets the
/// file list and the chance to fix it in a single round trip, and a checkout
/// command is never sent after the pre-check failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum CheckoutOutcomeDto {
    /// HEAD moved; carries the snapshot so the shell does not re-read.
    Switched {
        snapshot: Snapshot,
        /// Paths whose parked work came back in conflict after a Smart Checkout,
        /// relative to the repository root and sorted. The switch itself succeeded,
        /// so this is a qualifier on a successful outcome rather than a failure.
        /// The worktree now carries conflict markers and the index the stages, and
        /// this list is what lets the shell say "restored, with conflicts" instead
        /// of claiming a clean restore. Empty in every other case, hence omitted
        /// from the JSON.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        restore_conflicts: Vec<String>,
    },
    /// Nothing was touched; blocked is capped and says so.
    Blocked { plan: CheckoutBlockedDto },
}

/// The blockers a checkout 「改名」 exit would move, re-read at the moment the dialog
/// asks (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」, action row 改名 / 取消).
///
/// Its own type rather than a reuse of [`StashBlockersDto`] for two reasons that both
/// outlast this command. First, the two lists are not the same list: a stash refusal is
/// blocked *only* by untracked files, so there the paths are the whole blockade, while a
/// checkout refusal mixes the two reasons of [`crate::domain::checkout::BlockReason`] and
/// 「改名」 can only ever move the [`Untracked`](crate::domain::checkout::BlockReason::Untracked)
/// half — a locally modified tracked file is the user's committed-version work, and
/// renaming it away would read as a deleted file in the changed list. This type therefore
/// promises the untracked subset, and a shared type would have to document two different
/// meanings for `paths` in one place.
///
/// Second, the name: the shell's checkout dialog would import a type called "Stash…" and
/// every later reader would have to work out whether the payload is coupled to the stash.
/// It is not — the field names and the partition rule below are all the wire carries.
///
/// `Default` is a *meaningful* value, not a placeholder: it is the empty blockade, which
/// is exactly what [`crate::app::session::RepoSession::checkout_rename_blockers`] answers
/// when nothing is in the way any more — the good news that turns the confirmation into a
/// plain retry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutRenameBlockersDto {
    /// The untracked blockers, repository-relative and sorted, capped at
    /// [`crate::domain::checkout::MAX_BLOCKED_PATHS`] under the same sort-then-cut rule as
    /// [`CheckoutPlan`](crate::domain::checkout::CheckoutPlan::cap) — which is what makes
    /// the visible prefix a function of the paths and not of the order the status was
    /// walked in.
    pub paths: Vec<String>,
    /// Untracked blockers before the cap, so a short list is never mistaken for a
    /// complete one (the `IgnoredListDto` honesty pattern, D34). Not
    /// [`CheckoutBlockedDto::blocked_count`]: that one counts both reasons, and the
    /// difference between the two numbers is exactly the work 「改名」 will not touch.
    pub path_count: u32,
    /// `true` when `paths` was cut down from `pathCount`.
    pub truncated: bool,
    /// The blockers 「改名」 can move right now — exactly the renames the write would
    /// perform if it ran at this instant.
    ///
    /// Not `paths`: a blocker whose every candidate destination is taken cannot be renamed
    /// at all ([`free_rename_slot`](crate::domain::stash::free_rename_slot) answers `None`)
    /// and the write lane skips those rows. And not derived from `path_count`: the slot
    /// scan covers `paths`, the capped window, so on a truncated refusal the unlisted
    /// blockers were never probed and are neither movable nor stuck. Both facts point the
    /// same way — the promise a confirmation may make is the length of *this* list.
    pub movable_paths: Vec<String>,
    /// The blockers in `paths` with no free destination name, same order as `paths` and so
    /// capped the same way.
    ///
    /// Names rather than a count because these are the files the user has to make room for
    /// in their own folder, and the list is not re-derivable in the shell — it depends on
    /// which suffixed siblings already exist on disk. Beside
    /// [`movable_paths`](Self::movable_paths) it lets the confirmation name what it is
    /// *not* touching, instead of moving two of three and letting the third reappear in
    /// the next refusal unexplained.
    ///
    /// Invariant, asserted in `app::session`'s checkout tests: `movable_paths` and
    /// `stuck_paths` partition `paths` (disjoint, same multiset, order preserved).
    pub stuck_paths: Vec<String>,
}

/// One file the checkout 「改名」 exit moved aside, under the name it now has.
///
/// Both halves travel because the user needs both: `from` is what the confirmation named,
/// `to` is what to look for in the folder and in the changed list afterwards. A moved-aside
/// file reads as untracked work — the same write helper
/// ([`rename_worktree_paths`](crate::ports::GitWrite::rename_worktree_paths)) is what
/// the stash 「改名」 exit measured in `.tmp/stashprobe-1212/out12.log`, where the original
/// and the moved-aside name appear as two `??` rows — so the new name is the evidence that
/// nothing was deleted, which is the whole reason 2.10.4 offers 改名 instead of a delete.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutRenamedDto {
    pub from: String,
    pub to: String,
}

/// Result of 「改名」 then the refused switch, as one command (DESIGN.md 2.10.4 / D123).
///
/// The rename and the switch are one command because they are one decision — the rename
/// alone is never what the user wanted, and a shell that called the two halves separately
/// could switch after a partial rename with no record of what moved.
///
/// `outcome` is carried whole rather than flattened so a second refusal (something new in
/// the way, a blocker the rename could not clear, or local changes the rename was never
/// about) arrives as the same [`CheckoutOutcomeDto::Blocked`] arm the plain switch produces,
/// with its own fresh list — one dialog renders both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutRenameSwitchDto {
    /// What actually moved, in rename order. Empty when the untracked blockers cleared
    /// themselves between the refusal and the confirmation — not an error, and `outcome`
    /// then says whether the switch went through.
    pub renamed: Vec<CheckoutRenamedDto>,
    pub outcome: CheckoutOutcomeDto,
}

/// Outcome of one 「取得此版本」 request (DESIGN.md 2.12 file history). A tagged
/// union that mirrors [`crate::domain::restore::RestoreDecision`] branch for branch,
/// losslessly: the dialog renders each branch differently (an empty selection is a
/// no-op notice, an unusable path list is per-path copy, a refusal is a hard stop, a
/// confirmation is the stash dialog, only `done` reports numbers), and a two-state
/// success/failure wire type would force the UI to guess which question the engine
/// actually asked. Key-only payloads throughout — the engine sends message keys, the
/// i18n catalogue owns the sentences, the same rule the `restore.*` engine keys exist
/// for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum RestoreOutcomeDto {
    /// Nothing was selected. The shell disables the action in this state, but the
    /// engine still answers rather than throwing: the same lane is reachable from a
    /// context menu, and a crash message is not an answer to a user who clicked a
    /// button. Carries nothing because there is nothing to say beyond the notice.
    EmptySelection,
    /// Some selected paths cannot come from this commit at all; nothing was written.
    /// Both groups ride along so one round trip shows every offending path — the same
    /// one-shot honesty as the checkout blocked list. Paths carry no per-row key:
    /// `RestoreTargets` already proved every `missing` path answers
    /// `restore.missing_in_commit` and every `not_files` path `restore.not_a_file`,
    /// so the group *is* the message key and a per-path copy would only let the two
    /// halves drift.
    Unusable {
        missing: Vec<String>,
        not_files: Vec<String>,
    },
    /// The write was refused before it started (unmerged path or untracked
    /// collision). One reason key rather than a per-path reason: `assess` short
    /// circuits on the first refusal class, so every listed path shares it.
    Refused {
        reason_key: String,
        paths: Vec<String>,
    },
    /// The write would replace local work and nothing is parked yet. Shape follows
    /// [`CheckoutBlockedDto`]'s honesty pattern (D34): capped `blocked` rows plus the
    /// true `blockedCount`, and `truncated` forces the 「等 N 个」 tail. `paths` and
    /// `creates` ride along because the confirmation has to name *what is coming*
    /// (N files from the commit, M of them new), not only what is at risk.
    NeedsConfirmation {
        paths: Vec<String>,
        blocked: Vec<BlockedPathDto>,
        blocked_count: u32,
        truncated: bool,
        creates: Vec<String>,
    },
    /// The write ran. `written` is the engine's plan count, not a re-verification
    /// read: the session lock covers the whole lane and a post-write status pass
    /// would only measure git again, adding a spawn and a second source of truth.
    /// `creates` distinguishes "brought back" from "appeared" so the result line can
    /// say both. `stashed` and `stashMessage` name the safety copy when one was
    /// parked, so the Stash panel and the toast quote the same entry.
    Done {
        written: u32,
        creates: Vec<String>,
        stashed: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        stash_message: Option<String>,
    },
}

impl RestoreOutcomeDto {
    /// The plan half of a confirm/execute decision as it crosses IPC. Kept as a
    /// constructor rather than a `From<RestorePlan>` because only the two
    /// plan-carrying branches map here, and the discriminator is the decision, not
    /// the plan. `pub(crate)` because the session lane builds the `done` answer
    /// *after* the write from the plan it already holds — re-deriving it from a
    /// second decision read would re-measure git and could disagree with what was
    /// actually executed.
    pub(crate) fn from_plan(plan: &crate::domain::restore::RestorePlan, done: bool) -> Self {
        let paths: Vec<String> = plan
            .paths
            .iter()
            .map(|path| path.as_str().to_string())
            .collect();
        let creates: Vec<String> = plan
            .creates
            .iter()
            .map(|path| path.as_str().to_string())
            .collect();
        if done {
            Self::Done {
                written: plan.paths.len() as u32,
                creates,
                stashed: plan.stashed,
                stash_message: plan.stash_message.clone(),
            }
        } else {
            Self::NeedsConfirmation {
                paths,
                blocked: plan
                    .blocked
                    .iter()
                    .map(|entry| BlockedPathDto {
                        path: entry.path.as_str().to_string(),
                        reason: BlockReasonDto::from(entry.reason),
                    })
                    .collect(),
                blocked_count: plan.blocked_count as u32,
                truncated: plan.truncated,
                creates,
            }
        }
    }
}

impl From<crate::domain::restore::RestoreDecision> for RestoreOutcomeDto {
    fn from(decision: crate::domain::restore::RestoreDecision) -> Self {
        use crate::domain::restore::RestoreDecision as D;
        match decision {
            D::EmptySelection => Self::EmptySelection,
            D::Unusable { missing, not_files } => Self::Unusable {
                missing: missing
                    .into_iter()
                    .map(|path| path.as_str().to_string())
                    .collect(),
                not_files: not_files
                    .into_iter()
                    .map(|path| path.as_str().to_string())
                    .collect(),
            },
            D::Refused { refusal, paths } => Self::Refused {
                reason_key: refusal.message_key().to_string(),
                paths: paths
                    .into_iter()
                    .map(|path| path.as_str().to_string())
                    .collect(),
            },
            D::NeedsConfirmation(plan) => Self::from_plan(&plan, false),
            D::Execute(plan) => Self::from_plan(&plan, true),
        }
    }
}

/// One file inside a stash entry (2.14.1 双击看 diff).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StashFileDto {
    pub path: String,
    pub kind: ChangeKindDto,
    /// The path comes from the entry's untracked commit (parent 3), not from
    /// the tracked diff. Content-wise these are added files, but the flag is
    /// what lets the viewer opt them out of the tracked-diff route, whose
    /// base-vs-stash blob pair cannot represent them honestly.
    pub untracked: bool,
}

/// File list of one stash entry (2.14.1 双击看 diff).
///
/// Carries no entry identity: the shell asked for one specific oid to get this
/// list, so echoing it back would add a second source of truth that can only
/// disagree with the first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StashShowDto {
    pub files: Vec<StashFileDto>,
}

/// Outcome of a stash apply/pop (2.14.1 冲突路由). A tagged union because a
/// refusal is the expected answer when the entry's untracked half cannot be
/// written, and a two-state success/failure wire type would force the shell to
/// guess which question the engine actually asked — the posture of
/// [`CheckoutOutcomeDto`] (2.10.4) and [`RestoreOutcomeDto`] (2.12) beside it.
///
/// The refusal arm closes a measured defect. `git stash apply`/`pop` applies the
/// tracked half and only *then* refuses the untracked half with rc 128
/// (`.tmp/stashprobe-1212/out4.log` A/C/B, `out6.log` O), which leaves the user
/// with half the entry loose in the worktree, the entry still in the list, and
/// no way to tell which half is still inside it — and, for `pop`, no way to
/// retry: the second attempt dies on the tracked file the first attempt already
/// wrote (`out5.log` J: "Your local changes to the following files would be
/// overwritten by merge"). The engine therefore pre-checks the untracked half
/// and refuses *before* spawning, so a refusal means nothing was touched.
///
/// That pre-check is a probe against the disk, so it can be wrong in exactly two
/// measured ways: something occupies the path between the probe and the spawn, and
/// the three lanes that skip the pre-check (Smart Checkout restore, the update
/// restore, stash create-branch pop). When git then half-applies, the answer is
/// [`crate::ports::E_STASH_RESTORE_PARTIAL`] — an error, deliberately not a third
/// arm of this union. An arm buys the shell a branch, and the only branch worth
/// offering here is a button; a button sells one click, and no single click
/// finishes this (`.tmp/r82c-remedy.log` L/M/N/O: commit-only, re-stash-only,
/// discard-only and `apply` instead of `pop` are each still refused). The 「改名」
/// button this dialog already has is the worst possible label for it, because
/// renaming the obstacle is the one step that is *not* enough
/// (`.tmp/r82b-mixed.log` H2). So the state travels as a code whose sentence names
/// both steps, measured in `.tmp/r82d-sequence.log` S and R.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum StashApplyOutcomeDto {
    /// The command ran. Conflicted stages are a qualified success, not an error:
    /// the work landed with markers, HEAD never moved, and the write lane kept
    /// the entry in the list, so the shell must be able to tell this apart from a
    /// clean apply without re-reading the changed list and guessing which
    /// conflicts pre-date the apply.
    Applied {
        snapshot: Snapshot,
        /// Paths this apply turned conflicted, relative and sorted; empty on a
        /// clean apply, hence omitted from the JSON.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        conflicts: Vec<String>,
        /// Whether the entry is still in the stash list after the request. True
        /// for apply, and for a conflicted pop (the drop is withheld — see the
        /// write-lane contract on `GitWrite::stash_apply`).
        kept: bool,
    },
    /// Nothing was touched and the entry is untouched: the engine refused before
    /// spawning because something occupies paths the entry's untracked half needs.
    Blocked {
        /// Occupied paths, repository-relative and sorted, capped at
        /// [`crate::domain::checkout::MAX_BLOCKED_PATHS`] the way
        /// [`CheckoutBlockedDto`] caps its rows.
        paths: Vec<String>,
        /// Occupied paths before the cap, so a short list can never be mistaken
        /// for a complete one (the `IgnoredListDto` honesty pattern, D34).
        path_count: u32,
        /// `true` when `paths` was cut down from `pathCount`.
        truncated: bool,
        /// The files that a 「改名」 exit would move out of the way, deduplicated
        /// and capped the same way `paths` is (D123). One blocker can hold many
        /// entries — a file at `sub` refuses both `sub/a.txt` and `sub/b.txt` — so
        /// this is a different (shorter) list than the blocked entry paths above,
        /// and the confirmation has to name the files it is about to rename. It is
        /// never empty when `paths` is: the predicate that refuses a path is the
        /// same one that finds its blocker.
        blockers: StashBlockersDto,
        /// The selector the entry had at request time (`stash@{N}`), so the
        /// message can name the entry the panel is still listing. Carried rather
        /// than re-derived because positions renumber under the shell — see
        /// [`crate::app::session::RepoSession::stash_target`].
        selector: String,
    },
}

/// The blocker half of a [`StashApplyOutcomeDto::Blocked`] refusal.
///
/// Its own type rather than three more fields on the refusal arm because it counts
/// a different thing: `paths` counts entries the user stashed, this counts the
/// on-disk files that stand in their way. A dialog that says "3 files will be
/// renamed" must be reading this list and not the other one.
///
/// `movable_paths` and `stuck_paths` answer the question the 「改名」 confirmation
/// actually has to answer, which is *not* "how many are in the way" but "which of
/// these will this click move" — see [`movable_paths`](Self::movable_paths).
///
/// `Default` is a *meaningful* value here, not a placeholder: it is the empty
/// blockade, which is exactly what `stash_rename_blockers` answers when nothing is
/// in the way any more (nothing movable, nothing stuck). The session test asserts the
/// invariant that ties the two lists to `paths`, so the partition cannot drift
/// silently.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StashBlockersDto {
    /// Repository-relative and sorted, capped at
    /// [`crate::domain::checkout::MAX_BLOCKED_PATHS`].
    pub paths: Vec<String>,
    /// Blockers before the cap, so a short list is never mistaken for a complete
    /// one (the `IgnoredListDto` honesty pattern, D34).
    pub path_count: u32,
    /// `true` when `paths` was cut down from `pathCount`.
    pub truncated: bool,
    /// The blockers the 「改名」 exit can move right now — exactly the renames the
    /// write command would perform if it ran at this instant.
    ///
    /// Not `paths`: a blocker whose every candidate destination is taken cannot be
    /// renamed at all ([`crate::domain::stash::free_rename_slot`] answers `None`), and
    /// the write lane skips those rows. And not derived from `path_count` either —
    /// the slot scan covers `paths`, the capped window, so on a truncated refusal the
    /// unlisted blockers are neither movable nor stuck: the engine never probed a name
    /// for them. Both facts point the same way: the promise a confirmation may make is
    /// the length of *this* list.
    ///
    /// A list rather than a count because the confirmation also names its targets up to
    /// its own row window, and naming them out of a *different* list than the one the
    /// count came from is how the two halves of one sentence start disagreeing —
    /// `sub` blocking `sub/a.txt` and `sub/b.txt` already makes the two lists differ.
    ///
    /// Invariant, asserted in `app::session`'s stash tests: `movable_paths` and
    /// `stuck_paths` partition `paths` (disjoint, same multiset, order preserved).
    pub movable_paths: Vec<String>,
    /// The blockers of `paths` that have no free destination name, same order as
    /// `paths` and therefore capped the same way.
    ///
    /// The names and not just a count, because these are the files the user has to
    /// make room for in their own folder and the list is not re-derivable in the
    /// shell: it is a property of what the suffixed sibling names collide with on
    /// disk. Sending them beside [`movable_paths`](Self::movable_paths) costs one
    /// string list and buys a confirmation that can say which file it is *not*
    /// touching, instead of moving two of three and leaving the third to reappear in
    /// the next refusal with no explanation.
    pub stuck_paths: Vec<String>,
}

/// One file the 「改名」 exit moved aside, under the name it now has.
///
/// Both halves are sent because the user needs both: `from` is what the dialog
/// named in its confirmation, `to` is what to look for in the folder and in the
/// changed list afterwards. A moved-aside file reads as untracked work
/// (`.tmp/stashprobe-1212/out12.log` shows the original and the moved-aside name as
/// two `??` rows), so the new name is not an implementation detail — it is the
/// evidence that nothing was deleted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StashRenamedDto {
    pub from: String,
    pub to: String,
}

/// Result of 「改名 + 重试」 (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」/ D123).
///
/// The rename and the retry are one command because they are one decision; the
/// rename alone is never what the user wanted. The retry's own answer is carried
/// whole rather than flattened, so a second refusal (something new in the way, or a
/// blocker the rename could not clear) arrives with its own fresh list — the same
/// arm the plain apply produces, which is what lets one dialog render both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StashRenameApplyDto {
    /// What actually moved, in rename order. Empty when the tree had cleared itself
    /// between the refusal and the confirmation — that is not an error, and `outcome`
    /// then says whether the verb the user pressed went through.
    pub renamed: Vec<StashRenamedDto>,
    pub outcome: StashApplyOutcomeDto,
}

/// Result of `listIgnored`: the listing plus the truncation flag.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IgnoredListDto {
    pub entries: Vec<IgnoredFileDto>,
    /// `true` when the engine dropped entries beyond `MAX_IGNORED_FILES`.
    pub truncated: bool,
}

impl From<IgnoredFile> for IgnoredFileDto {
    fn from(file: IgnoredFile) -> Self {
        Self {
            path: file.path.as_str().to_string(),
            directory: file.directory,
            rule: IgnoreRuleDto::from(file.rule),
        }
    }
}

impl From<IgnoreRule> for IgnoreRuleDto {
    fn from(rule: IgnoreRule) -> Self {
        // Moves instead of clones: the listing can be 500 rows and the session
        // drops its domain values right after converting.
        Self {
            file: rule.file,
            line: rule.line,
            pattern: rule.pattern,
        }
    }
}

/// Result of the "ignore these paths" write (DESIGN.md 2.11.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IgnoreResultDto {
    pub written: u32,
    pub target: String,
}

/// One addressable ignore file with its current body (DESIGN.md gap ④).
///
/// `body` is `String::from_utf8_lossy` of the file bytes: the editor edits
/// text, and a rule file whose bytes are not valid UTF-8 still needs to be
/// openable rather than locked out — but note the round trip is then *not*
/// byte-for-byte, which is why a save always re-checks the token: a lossy read
/// followed by an unchanged save sees disk bytes that hash differently from
/// anything the editor could hold, and the gate refuses instead of quietly
/// rewriting mangled rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IgnoreFileDto {
    /// Canonical address as parsed by the engine; the editor echoes it back on
    /// save so the UI cannot address a different file than the one it read.
    pub address: String,
    pub exists: bool,
    /// Body text (see the lossy note above); empty and `exists == false` when
    /// the address is editable but the file has not been created yet.
    pub body: String,
    /// Staleness token: git blob object id of the exact bytes behind `body`
    /// (`git hash-object` compatible), `null` when the file is absent. The
    /// editor passes it back on save unchanged.
    pub token: Option<String>,
}

/// How a save must treat the line breaks of the submitted text
/// (DESIGN.md 2.3 「✎ 编辑」). Mirrors [`crate::domain::editable::TerminatorPolicy`].
///
/// Deliberately no `message_key()`: these three values label an editor control,
/// not an engine verdict, so their copy is UI locale data like every other
/// select. What the engine owns is the *fact* the control is seeded from —
/// [`EolProfileDto`] (what the file actually uses) and the refusal keys on
/// [`EditRefuseDto`] (why it refused) — and those stay engine-side because a
/// refusal the user cannot read is a dead end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum EditTerminatorDto {
    Lf,
    Crlf,
    Preserve,
}

impl From<EditTerminatorDto> for crate::domain::editable::TerminatorPolicy {
    fn from(value: EditTerminatorDto) -> Self {
        use crate::domain::editable::TerminatorPolicy as Policy;
        match value {
            EditTerminatorDto::Lf => Policy::Lf,
            EditTerminatorDto::Crlf => Policy::Crlf,
            EditTerminatorDto::Preserve => Policy::Preserve,
        }
    }
}

impl From<crate::domain::editable::TerminatorPolicy> for EditTerminatorDto {
    fn from(value: crate::domain::editable::TerminatorPolicy) -> Self {
        use crate::domain::editable::TerminatorPolicy as Policy;
        match value {
            Policy::Lf => Self::Lf,
            Policy::Crlf => Self::Crlf,
            Policy::Preserve => Self::Preserve,
        }
    }
}

/// What a save must do about the byte after the last line. Mirrors
/// [`crate::domain::editable::FinalNewline`]; same no-copy note as
/// [`EditTerminatorDto`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum EditFinalNewlineDto {
    Preserve,
    Add,
    Remove,
}

impl From<EditFinalNewlineDto> for crate::domain::editable::FinalNewline {
    fn from(value: EditFinalNewlineDto) -> Self {
        use crate::domain::editable::FinalNewline as Mode;
        match value {
            EditFinalNewlineDto::Preserve => Mode::Preserve,
            EditFinalNewlineDto::Add => Mode::Add,
            EditFinalNewlineDto::Remove => Mode::Remove,
        }
    }
}

/// Reverse of [`EolProfileDto`], for the one save field that is an input: the
/// read lane's terminator profile, which a `Preserve` policy consults when the
/// submitted text carries no break at all
/// (see `domain::editable::SubmitDocument::invented_break`).
impl From<EolProfileDto> for WorktreeEol {
    fn from(value: EolProfileDto) -> Self {
        match value {
            EolProfileDto::Empty => Self::Empty,
            EolProfileDto::Crlf => Self::Crlf,
            EolProfileDto::Lf => Self::Lf,
            EolProfileDto::Mixed => Self::Mixed,
            EolProfileDto::LoneCr => Self::LoneCr,
        }
    }
}

/// Why the inline editor will not open or overwrite a path
/// (DESIGN.md 2.3 「不支持则回退外部编辑器」).
///
/// Answer-shaped rather than error-shaped because every one of these is an
/// expected outcome of an ordinary click on an ordinary file — the diff already
/// listed it — and the panel's job is to offer the fallback, not to report a
/// fault. `too_large` carries both numbers for the same reason
/// [`advanced::CommitTemplateProblemDto::TooLarge`] does: the sentence has to
/// quote the size it found *and* the budget, and a second constant on the UI
/// side is one edit away from promising a budget that no longer exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum EditRefuseDto {
    /// Contains a NUL, so a DOM text node cannot hold it without inventing a
    /// replacement character that a save would write back.
    NotText,
    /// Not valid UTF-8: readable to a text editor with the right encoding
    /// chosen, not readable through this lane's no-conversion promise.
    NotUtf8,
    /// Past the viewer's byte budget.
    TooLarge {
        #[specta(type = f64)]
        bytes: u64,
        #[specta(type = f64)]
        max_bytes: u64,
    },
    /// Uses a lone CR as a line break, which git does not treat as one, so every
    /// line number in the product would sit out of phase with the keystrokes.
    LoneCr,
    /// The path is a symbolic link, a directory or another non-regular file:
    /// there are no worktree bytes to edit, and writing would replace the link
    /// itself rather than what it points at.
    NotFile,
    /// Disk no longer holds the bytes the editor was given, so saving would
    /// discard someone else's change.
    Stale,
    /// `FinalNewline::Add` over an empty document: the result would be a file
    /// holding one blank line, which is not what an emptied textarea shows.
    ///
    /// The last two arms are about the *submission* rather than the file, and
    /// they ride in this enum anyway because the panel's problem is the same:
    /// something refused the save and the user needs a next step. Folding them
    /// into an `ApiError` instead would route a keystroke-level correction into
    /// the app's toast channel, where it vanishes in four seconds and offers
    /// nothing to click.
    NothingToWrite,
    /// A lone CR was submitted while the terminator policy is 「保持原样」, which
    /// would write it back verbatim — and a CR break is not a break to git, so
    /// every line number in the product would drift away from the user's
    /// keystrokes. The fix is to name a convention, so this is the one refusal
    /// whose next step is a different value of the same control.
    LoneBreak,
}

impl EditRefuseDto {
    /// Engine copy key, EN/ZH paired in `ui/src/i18n/engineMessages.ts`.
    ///
    /// One key per refusal, including the two submission-shaped arms: the panel
    /// renders whatever key comes back, so an arm without copy would render its
    /// own key name. The sizes and budgets a sentence has to quote travel as
    /// fields on that arm rather than inside the string, which is why only
    /// [`Self::TooLarge`] carries data.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::NotText => "edit.refuse.binary",
            Self::NotUtf8 => "edit.refuse.encoding",
            Self::TooLarge { .. } => "edit.refuse.large",
            Self::LoneCr => "edit.refuse.lone_cr",
            Self::NotFile => "edit.refuse.not_file",
            Self::Stale => "edit.refuse.stale",
            Self::NothingToWrite => "edit.refuse.nothing_to_write",
            Self::LoneBreak => "edit.refuse.lone_break",
        }
    }

    /// The refusal implied by a classification, `None` for the editable answer.
    /// A `From<&…> -> Option` rather than a fallible conversion because "not a
    /// refusal" is the common case, and the session must not have to invent an
    /// error to describe success.
    pub fn from_body(body: &crate::domain::editable::EditableBody) -> Option<Self> {
        use crate::domain::editable::EditableBody as Body;
        match body {
            Body::Editable(_) => None,
            Body::NotText => Some(Self::NotText),
            Body::NotUtf8 => Some(Self::NotUtf8),
            Body::LoneCr => Some(Self::LoneCr),
            Body::TooLarge { size } => Some(Self::too_large(*size as u64)),
        }
    }

    /// The refusal implied by a stat-and-read answer, `None` when there are
    /// bytes to classify. `Absent` is *not* a refusal: a path the change list
    /// showed as deleted or just-created is exactly what an editor is for.
    pub fn from_answer(answer: &crate::ports::WorktreeFileBody) -> Option<Self> {
        use crate::ports::WorktreeFileBody as Answer;
        match answer {
            Answer::Present(_) | Answer::Absent => None,
            Answer::NotFile => Some(Self::NotFile),
            Answer::TooLarge { size } => Some(Self::too_large(*size)),
        }
    }

    /// The over-budget refusal, quoting the budget the user can act on.
    ///
    /// Every `too_large` on this wire names [`crate::domain::diff::LARGE_FILE_BYTES`]
    /// even when the gate that fired was the larger
    /// [`crate::ports::WORKTREE_READ_LIMIT`], because the two ceilings answer
    /// different questions. The one the user is asking is "how big may a file be
    /// for me to edit it here", and the answer is the viewer's budget — a file
    /// over 1 MiB is not editable in this product on any lane, so naming 1 GiB
    /// would imply it is editable somewhere nearby. The byte lanes' ceiling
    /// decides only whether the bytes may enter the process at all, which is
    /// nobody's decision to make.
    ///
    /// The pair rather than one number, and carried instead of re-derived in
    /// TypeScript, for the reason [`advanced::CommitTemplateProblemDto`] gives: a
    /// budget restated on the UI side is one edit away from promising a limit that
    /// no longer exists.
    pub fn too_large(bytes: u64) -> Self {
        Self::TooLarge {
            bytes,
            max_bytes: crate::domain::diff::LARGE_FILE_BYTES as u64,
        }
    }

    /// The refusal implied by a save-lane error code, `None` for anything that is
    /// not a refusal this panel can act on (an io failure, a bad path, a lock).
    ///
    /// Matching on the code rather than reading the message is the same discipline
    /// the read fallback uses for `E_NOT_IMPLEMENTED`: a message is copy, and copy
    /// is allowed to be reworded without notice.
    ///
    /// `E_EDIT_TOO_LARGE` deliberately has no arm. The session applies the viewer's
    /// budget to the assembled bytes *before* the lane is reached, and that budget
    /// is the smaller of the two ceilings, so a lane that reports its own ceiling
    /// as exceeded is a caller that skipped the session — a defect, not a user
    /// situation. Letting it fall through to an `ApiError` keeps the lane's own
    /// 原因/下一步 wording intact; inventing a zero-filled refusal here would put a
    /// fabricated size in front of the user.
    pub fn from_error_code(error: &crate::ports::GitError) -> Option<Self> {
        match error.code {
            crate::ports::E_EDIT_STALE => Some(Self::Stale),
            crate::ports::E_EDIT_NOT_FILE => Some(Self::NotFile),
            _ => None,
        }
    }
}

/// Project [`crate::domain::editable::SubmitError`] onto a refusal.
///
/// A free function rather than another `From` because the two arms are not about
/// the file at all — they are about a contradiction in what was submitted — and
/// naming them separately keeps [`EditRefuseDto::from_body`] total over the
/// classification it mirrors.
pub fn edit_submit_refusal(error: crate::domain::editable::SubmitError) -> EditRefuseDto {
    use crate::domain::editable::SubmitError as Submit;
    match error {
        Submit::NothingToWrite => EditRefuseDto::NothingToWrite,
        Submit::LoneBreak => EditRefuseDto::LoneBreak,
    }
}

/// Line count on the wire: `u32`, which needs no derivation-free escape hatch
/// because the byte budget proves it. A line costs at least one byte (a bare
/// LF), so a body inside `LARGE_FILE_BYTES` has at most `LARGE_FILE_BYTES`
/// lines — 2^20 against `u32::MAX` of just under 2^32. The fallback therefore
/// cannot be reached while the read lane's ceiling holds; it exists so an
/// unreachable case cannot *panic* or silently truncate, which is the only
/// difference between it and `as u32`.
pub fn edit_line_count(lines: usize) -> u32 {
    u32::try_from(lines).unwrap_or(u32::MAX)
}

/// Answer to "open this file in the inline editor" (DESIGN.md 2.3).
///
/// Internally tagged like [`advanced::CommitTemplateDto`] because the UI's first
/// act is a `switch` on kind, and because a struct with `exists`/`body`/`token`
/// all optional invites the state this lane exists to prevent: an editor showing
/// an empty body for a path it never actually read.
///
/// `body` is a `String` on the wire — the D49② convention for big text
/// payloads — which is safe here rather than merely tolerated because
/// `domain::editable::EditableText::classify` proves the bytes are valid UTF-8
/// *before* this value exists. Unlike [`IgnoreFileDto::body`] there is no lossy
/// path to reason about: a file that is not UTF-8 arrives as
/// `refuse`/`not_utf8`, so what the editor holds is always byte-exactly
/// recoverable, which is the whole precondition for writing it back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum WorktreeFileReadDto {
    Ready {
        /// Engine-canonical path, echoed back on save so the write cannot address
        /// a different file than the one read — same role as
        /// [`IgnoreFileDto::address`].
        path: String,
        /// `false` means "no file yet, an unchanged save creates it". Distinct
        /// from an empty `body` on an existing file, which means clearing it.
        exists: bool,
        body: String,
        /// The file opened with a UTF-8 BOM, which the editor must re-attach on
        /// save because a textarea cannot carry it.
        bom: bool,
        /// Terminator profile observed on disk, for the badge and the menu.
        eol: EolProfileDto,
        /// Whether the file ends with a break — seeds the 「文件末尾换行」 control
        /// and the 「\ No newline at end of file」 warning.
        final_newline: bool,
        line_count: u32,
        /// The policy derived from `eol`, shipped rather than recomputed in
        /// TypeScript so the rule 「adopt the file's convention, except in a
        /// mixed file」 lives in one place (see
        /// `domain::editable::TerminatorPolicy::for_profile`).
        policy: EditTerminatorDto,
        /// Staleness token: git blob object id of the exact bytes behind `body`,
        /// `null` when the file is absent (create-on-save).
        token: Option<String>,
    },
    Refuse {
        path: String,
        reason: EditRefuseDto,
    },
}

/// Answer to "save this file" (DESIGN.md 2.3).
///
/// `saved` returns the facts of the bytes actually written rather than echoing
/// the request, so the editor reseeds its own controls from the engine's numbers
/// after a normalization pass: after 「全部转为 CRLF」 the profile the panel shows
/// must be the profile now on disk, not the one read before the edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum WorktreeFileSaveDto {
    Saved {
        path: String,
        /// Fresh token for the bytes just written, so a second save from the same
        /// editor session is a legal operation rather than an automatic stale.
        token: String,
        line_count: u32,
        final_newline: bool,
        eol: EolProfileDto,
        /// Bytes actually written. Carried because the UI cannot derive it from
        /// the textarea: BOM and the terminator policy both change the count, and
        /// a status line that promises "saved N characters" next to a file of a
        /// different length is the kind of detail that costs trust.
        #[specta(type = f64)]
        written_bytes: u64,
    },
    Refuse {
        path: String,
        reason: EditRefuseDto,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenRepositoryResultDto {
    pub repo_id: String,
    pub snapshot: Snapshot,
    /// How this repository's changes will be detected from now on (DESIGN.md
    /// 4.4 / 4.11). Carried on the open result rather than only as an event
    /// because the watcher decision is made *during* `open`, before any
    /// subscriber can be sure to have attached — a tab opened from the command
    /// palette on a machine with an exhausted inotify quota must show its
    /// polling notice on first paint, not after the next transition.
    pub watch: WatchNoticeDto,
}

/// Where one repository stands in the single-Active model (DESIGN.md 4.7 / 5.6).
///
/// Only the two facts that change what the user may expect are on the wire: a
/// background repository that is `suspended` has released its file watcher and
/// in-memory caches and is being served from the on-disk snapshot, and `closed`
/// means the tab no longer exists on the engine side at all. Everything else
/// about a tab — its title, whether it points at a valid repository — is UI-only,
/// because the shell can hold tabs the engine was never asked to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum TabLifecycleDto {
    /// The one tab the user is looking at: watcher running, status live.
    Active,
    /// Released but still open: 「挂起」 in DESIGN.md 4.7.
    Suspended,
    /// Released by the engine to make room for another repository, so the shell
    /// has to drop its tab too. Emitted only as an event — a closed tab is absent
    /// from [`TabsStateDto::tabs`] rather than listed as closed.
    Closed,
}

/// Lifecycle state for one repository, as the engine sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TabStateDto {
    pub repo_id: String,
    pub state: TabLifecycleDto,
}

/// Complete engine-side tab state, for a shell that attached after the events
/// describing it were emitted (a second window, or a session restore).
///
/// `active` names the tab the shell last asked to activate; the rest are
/// suspended *as far as the engine has managed to make them*. Those two views
/// can legitimately differ for one repository: the tab the user left behind keeps
/// its watcher while a fetch it started is still running (parking it would pull
/// the files out from under a running operation), so a list entry can be `active`
/// in `tabs` while `active` names a different repository. A single pointer could
/// not express that, and pretending otherwise would mark a still-live tab stale.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TabsStateDto {
    pub tabs: Vec<TabStateDto>,
    /// The tab the shell last activated, if any.
    pub active: Option<String>,
}

/// Pre-commit line-ending verdict for the paths about to be committed
/// (DESIGN.md 2.10.4 「CRLF 警告」, 2.10.5 「相同；设置可关闭」).
///
/// A tagged union because the two non-assessment answers are not failures and must
/// not be rendered as one: `suppressed` means the user switched the guard off, and
/// `unusable` means git itself rejects the repository's own configuration, so there
/// is no prediction to show. Folding either into `assessed` with an empty list would
/// claim "checked, nothing to warn about" in the two cases where nothing was checked
/// — the exact class of lie D32 forbids.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum EolAssessmentDto {
    /// `behavior.crlfGuard` is off: the engine skipped the content read entirely.
    Suppressed,
    /// One config key holds a value git refuses to parse, so no commit behaviour can
    /// be predicted. Only the first is reported, because that is what the command
    /// line would report and what the user has to fix first.
    Unusable {
        /// The config key to edit, e.g. `core.autocrlf`.
        key: String,
        /// The stored value, echoed verbatim so the user can find the typo.
        raw: String,
    },
    /// The gate ran over the paths the commit would stage.
    Assessed {
        /// What the gate resolved its prediction from, for the dialog's details row.
        policy: EolPolicyDto,
        /// Lossy paths, in the order of the changes panel.
        flagged: Vec<EolFlaggedDto>,
        /// Paths no conclusion was reached about; a note, never an all-clear.
        unreadable: Vec<EolUnreadableDto>,
        /// The repository's own `core.safecrlf=true` refuses an irreversible file
        /// while it is being staged, so a normal staging attempt fails and 「Commit
        /// As Is」 has nothing to fall back on. The dialog uses this to say why that
        /// button is unavailable and to name the key, rather than letting the commit
        /// fail with git's own sentence after the user clicked.
        blocks_commit: bool,
    },
}

/// What the disk-space pre-flight says about the write a commit is about to perform
/// (DESIGN.md 2.10.3 「磁盘空间 / 权限不足 | 写操作 | 预检提示，避免半途失败」, D119).
///
/// **Two arms, though three causes collapse into `silent`.** The line-ending gate beside
/// it ([`EolAssessmentDto`]) has three, because that dialog *displays a verdict* and
/// "checked, nothing to fix" is a sentence the user acts on — so "not checked" must not
/// fold into it (D32). This one displays nothing in the negative case, and the reader
/// cannot act on "could not read your volume": there is no fix for a disconnected share,
/// and a notice that fires on every such repository trains the user to dismiss the one
/// message that is worth reading. Negligible cost, unknowable cost and an unanswered
/// probe therefore all render as silence, and [`crate::domain::space`] keeps them
/// distinct at the policy layer for anyone who later needs the difference.
///
/// Bytes travel as raw numbers with the unit in the field name, never as formatted text:
/// `ui/src/lib/diffLayout.ts`'s `formatSize` is the app's only byte formatter, and a
/// second one in the engine rounds independently — which for *this* message is fatal,
/// because its entire value is a number the reader checks against their own disk tool.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SpaceAdviceDto {
    /// Nothing to warn about, or nothing that could be established.
    Silent,
    /// The estimate exceeds the free space the probe reported. Still proceeds: no
    /// measurement we have makes failure predictable (`.tmp/diskspace-agent/out.log` B2
    /// measured a commit that succeeded with 139 KB free), so this is a hint and never a
    /// blocked button.
    Tight {
        /// Estimated bytes the write consumes, estimate headroom included.
        needed_bytes: u64,
        /// Bytes free on the volume the write lands on, as reported by the OS for this
        /// process (quota- and reserved-pool-aware, see [`crate::adapters::volume`]).
        free_bytes: u64,
        /// **Which** volume `free_bytes` was read from. A warning that does not name the
        /// disk is not actionable on a machine with more than one — "clean up some space"
        /// sends the user to whichever drive they happen to have open, and the two
        /// candidates are two different folders. A discriminant rather than a path
        /// because the app already displays the repository root and the working folder,
        /// while a volume root spelled out here would be a third path format for the UI
        /// to render (and `C:\` means nothing to a user whose drive is mounted at a
        /// folder). See [`crate::domain::space::volume_for`] for the rule that picks one.
        volume: SpaceVolumeDto,
    },
}

/// The volume a disk-space estimate was priced against, named by which part of the
/// repository lives on it.
///
/// Two arms because those are the two things a user owns and can clean: a store may be
/// redirected elsewhere (`GIT_DIR`, worktrees), which is the only reason the choice needs
/// travelling at all — otherwise both numbers come from the drive the folder is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SpaceVolumeDto {
    /// The object store (`.git`) — where a commit's new blobs land.
    Store,
    /// The working tree — where a checkout's files land.
    Worktree,
}

/// The four inputs the line-ending plan was resolved from (2.10.4 「显示详情」).
///
/// Values travel as i18n keys rather than mirrored Rust enums or formatted text:
/// this is a read-only echo of configuration, the domain already owns the exact
/// vocabulary ([`AutoCrlf::message_key`] and friends), and a fourth mirror enum per
/// config key would be four more types that can drift from the model they describe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EolPolicyDto {
    pub auto_crlf_key: String,
    /// The check-in target implied by `core.eol` plus the host convention.
    pub core_eol_key: String,
    pub safecrlf_key: String,
    pub platform_key: String,
}

impl EolPolicyDto {
    /// Built only from a *live* policy. The gate's other two states carry no
    /// resolved inputs and are represented by [`EolAssessmentDto`] itself, so there
    /// is deliberately no `From<&EolPolicy>`: a conversion that had to invent an
    /// answer for `Suppressed`/`Unusable` would either panic across the IPC boundary
    /// or ship a policy summary the engine never resolved.
    pub fn from_live(config: &EolConfig) -> Self {
        Self {
            auto_crlf_key: config.auto_crlf.message_key().to_string(),
            core_eol_key: config.core_eol.message_key().to_string(),
            safecrlf_key: config.safecrlf.message_key().to_string(),
            platform_key: platform_key(config.platform).to_string(),
        }
    }
}

/// The one case where a policy's platform is displayable without the config that
/// resolved it, kept as a fn because [`Platform`] has no `message_key` of its own —
/// its two states are a fact about the host, not a configuration choice.
fn platform_key(platform: Platform) -> &'static str {
    match platform {
        Platform::Windows => "eol.platform.windows",
        Platform::Unix => "eol.platform.unix",
    }
}

/// One path whose content would be irreversibly changed by check-in.
///
/// Deliberately *without* the corrected bytes. 「修复并提交」 is executed by the
/// engine, which re-reads the file at click time — so a file saved by the user's
/// editor between dialog and click is fixed from its current content instead of
/// from a snapshot the dialog received earlier, and a large commit does not copy
/// every flagged file through IPC into the webview.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EolFlaggedDto {
    pub path: String,
    pub direction: EolDirectionDto,
    pub profile: EolProfileDto,
}

impl From<&crate::app::eol::EolFlagged> for EolFlaggedDto {
    fn from(flagged: &crate::app::eol::EolFlagged) -> Self {
        Self {
            path: flagged.path.as_str().to_string(),
            direction: flagged.direction.into(),
            profile: flagged.profile.into(),
        }
    }
}

/// Which way the irreversible change goes. Structural rather than a key because the
/// dialog branches on it: the icon, the colour and the explanation of the fix all
/// differ, and both directions share one sentence template otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum EolDirectionDto {
    /// `fatal: CRLF would be replaced by LF in <path>`.
    CrlfToLf,
    /// `fatal: LF would be replaced by CRLF in <path>`.
    LfToCrlf,
}

impl From<EolDirection> for EolDirectionDto {
    fn from(direction: EolDirection) -> Self {
        match direction {
            EolDirection::CrlfToLf => Self::CrlfToLf,
            EolDirection::LFToCrlf => Self::LfToCrlf,
        }
    }
}

impl EolDirectionDto {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::CrlfToLf => "eol.warning.crlf_to_lf",
            Self::LfToCrlf => "eol.warning.lf_to_crlf",
        }
    }
}

/// Line endings the file actually has, for the dialog's EOL badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum EolProfileDto {
    Empty,
    Crlf,
    Lf,
    Mixed,
    LoneCr,
}

impl From<WorktreeEol> for EolProfileDto {
    fn from(profile: WorktreeEol) -> Self {
        match profile {
            WorktreeEol::Empty => Self::Empty,
            WorktreeEol::Crlf => Self::Crlf,
            WorktreeEol::Lf => Self::Lf,
            WorktreeEol::Mixed => Self::Mixed,
            WorktreeEol::LoneCr => Self::LoneCr,
        }
    }
}

impl EolProfileDto {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Empty => "eol.profile.empty",
            Self::Crlf => "eol.profile.crlf",
            Self::Lf => "eol.profile.lf",
            Self::Mixed => "eol.profile.mixed",
            Self::LoneCr => "eol.profile.lone_cr",
        }
    }
}

/// A staged path the gate could not answer for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EolUnreadableDto {
    pub path: String,
    pub reason: EolUnreadableReasonDto,
}

impl From<&crate::app::eol::EolUnreadable> for EolUnreadableDto {
    fn from(unreadable: &crate::app::eol::EolUnreadable) -> Self {
        Self {
            path: unreadable.path.as_str().to_string(),
            reason: unreadable.reason.into(),
        }
    }
}

/// Why a path produced no answer. Structural because each cause needs a different
/// remedy — one points at `git check-attr`, one at a file that is not on disk, and two
/// at the file itself — and a single "unknown" string would leave the user with nothing
/// to act on. In particular, telling someone a file they can see in their editor has
/// vanished is worse than telling them nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum EolUnreadableReasonDto {
    /// `git check-attr` did not answer every attribute, so the conversion depends on
    /// an answer that never arrived.
    AttributesUnknown,
    /// No content to convert: the path is staged as a change but has no file on disk.
    Missing,
    /// The file is larger than the reader's ceiling, so its content was not loaded.
    TooLarge,
    /// The file exists but could not be read — a lock, a permission, or a device.
    Io,
}

impl From<crate::app::eol::EolUnreadableReason> for EolUnreadableReasonDto {
    fn from(reason: crate::app::eol::EolUnreadableReason) -> Self {
        use crate::app::eol::EolUnreadableReason;
        match reason {
            EolUnreadableReason::AttributesUnknown => Self::AttributesUnknown,
            EolUnreadableReason::Missing => Self::Missing,
            EolUnreadableReason::TooLarge => Self::TooLarge,
            EolUnreadableReason::Io => Self::Io,
        }
    }
}

/// Rewrites the flagged working-tree files to their target line endings
/// (DESIGN.md 2.10.4 「修复并提交」).
///
/// Answers the fixed paths rather than a verdict because the shell needs to know
/// which files it just touched: an editor tab showing one of them has to reload, and
/// a path the engine could not reach is a fact the user has to see rather than a
/// silently skipped row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EolFixDto {
    /// Paths whose bytes on disk were replaced, in request order.
    pub fixed: Vec<String>,
    /// Requested paths left untouched, each with the reason key already used by the
    /// assessment note, so the same row copy explains both screens.
    pub skipped: Vec<EolUnreadableDto>,
}

/// Typed command family. Tauri handlers call router helpers directly; this enum
/// is the single command registry used by menus/command palette and transport
/// tests (DESIGN.md 2.9.3 / 4.12.4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RepoCommand {
    Open {
        path: String,
    },
    Close {
        repo_id: String,
    },
    /// Make one repository the active one (DESIGN.md 4.7). Returns its new
    /// lifecycle state; the tab the user left is announced through
    /// [`ShellEvent::TabChanged`] because a single response cannot describe two
    /// tabs. Touches the LRU clock, which is why this is a command and not
    /// something the shell may infer from `open`.
    ActivateTab {
        repo_id: String,
    },
    /// Full engine-side tab state, for a shell that attached after the events
    /// describing it were emitted.
    TabsStatus,
    RefreshStatus {
        repo_id: String,
    },
    /// The pull half of DESIGN.md 4.10 「事件只带 oid / 路径，UI 按需拉取」: hand the shell
    /// the change list that the [`SnapshotNotice`] counted but did not carry.
    ///
    /// Distinct from [`Self::RefreshStatus`] in one load-bearing way: this command **must not
    /// rescan the working tree**. The notice it answers was produced by a scan the engine
    /// already did, so re-reading here would double the cost of every file-system change —
    /// measured at 54 ms + 80 ms of `git diff --numstat` on a 580-file tree for one
    /// [`crate::app::session::RepoSession::snapshot`], against a clean-tree floor of 6 ms
    /// (`.tmp/probe89.log`, `.tmp/probe90.log`). It answers from the session's change cache
    /// instead, and it emits no event: a pull that notifies would answer its own notice
    /// forever. `RefreshStatus` stays the opposite command — "I do not trust what you have" —
    /// used by the toolbar and after a write, which is why the two are separate variants
    /// rather than one with a flag.
    ///
    /// A parked tab whose cache [`crate::app::session::RepoSession::suspend`] released has nothing to
    /// answer from, and falls back to the real scan; that is the same scan its activation
    /// needs, not a duplicate of one.
    FetchSnapshot {
        repo_id: String,
    },
    /// Read the file-watch decision for an open repository. A window that attaches after
    /// `open` missed the one-shot `ShellEvent::WatchChanged`, so the notice has to be
    /// queryable as well as pushable (see `OpenRepositoryResultDto::watch`).
    WatchStatus {
        repo_id: String,
    },
    Log {
        repo_id: String,
        #[serde(default)]
        frontier: Vec<LogFrontierDto>,
        /// Walk roots, not a filter (D94 ②): the tips the user selected in
        /// `Branch ⌄`. Empty means HEAD. They belong here and not in
        /// [`LogFilterDto`] because they decide *reachability*, while every filter
        /// field is defined as a narrowing that cannot change which commits are
        /// reachable — mixing them would make `is_active()` and the "filter armed"
        /// affordances lie about what the user asked.
        #[serde(default)]
        starts: Vec<String>,
        limit: u32,
        #[serde(default)]
        filter: LogFilterDto,
    },
    LogDetail {
        repo_id: String,
        id: String,
    },
    BranchTree {
        repo_id: String,
    },
    Diff {
        repo_id: String,
        path: String,
        /// Which content the left column shows (gap ⑦, DESIGN.md 2.3 「右侧
        /// `Current version` 决定对比基」).
        ///
        /// A defaulted tag rather than `Option<DiffBaselineDto>` or a second
        /// command: an optional field would make "omitted" and "explicitly HEAD"
        /// two wire values for one meaning — the same `None` collision
        /// [`crate::ports::DiffScope`] exists to avoid — and a parallel command
        /// would put two code paths under one pane, where the HEAD one keeps the
        /// change-list guard and the other silently loses it the moment the picker
        /// is touched. One command means one guard story, applied per baseline and
        /// stated in [`crate::app::session::RepoSession::diff`].
        #[serde(default)]
        base: DiffBaselineDto,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
        /// Context lines from `settings.diff.contextLines` (2.13.1).
        #[serde(default)]
        context: Option<u8>,
    },
    Stage {
        repo_id: String,
        paths: Vec<String>,
        stage: bool,
    },
    /// Hunk-level stage (DESIGN.md 2.9.1 hunk tier).
    ///
    /// `context` is the **viewer's** context-line count, and it is load-bearing
    /// rather than cosmetic: `hunks` are *positions* in a diff, and the diff that
    /// produced those positions is the one the tab rendered at
    /// `settings.diff.contextLines`. Recomputing at the design default would
    /// re-partition the file — at `-U1` two nearby changes are two hunks, at `-U10`
    /// they are one — so the engine would then write the hunk sitting at that
    /// position in a *different* partition than the one the user clicked. The
    /// stale check cannot catch that: the index is in range either way, it simply
    /// names different content. `context_lines` clamps it to
    /// [`crate::settings::CONTEXT_LINES_MIN`]..=`CONTEXT_LINES_MAX`, and `None`
    /// (an older client, or a lane with no viewer) means the default — the same
    /// contract the read side's `Diff`/`StagedDiff` already carry.
    ///
    /// `strategy` is likewise the viewer's, and it is **not** the strategy the
    /// write uses. The projection stays on
    /// [`WhitespaceStrategy::DoNotIgnore`](crate::domain::diff::WhitespaceStrategy::DoNotIgnore)
    /// because a whitespace-tolerant diff moves content the user never selected
    /// (ground truth (d)), so lenient strategies are never offered on an index
    /// write. What the field buys is an honest refusal in the one case where it
    /// matters: a lenient render differs from a strict one only by folding
    /// whitespace-only changes into the surrounding context, and when that folding
    /// merges or splits a hunk, the positions on screen belong to a partition this
    /// write will not reproduce. The answer then is
    /// `stage.whitespace_display_mismatch` — a reason plus the one action that
    /// fixes it — instead of a plausible-looking wrong index. Where the two
    /// partitions agree, and for `do_not_ignore` or an omitted field, the positions
    /// are writable: refusing every lenient view would take hunk staging away from
    /// every user who ignores whitespace.
    StageHunks {
        repo_id: String,
        path: String,
        hunks: Vec<u32>,
        #[serde(default)]
        context: Option<u8>,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
    },
    /// Hunk-level unstage (DESIGN.md 2.9.1 hunk tier, reverse direction): the
    /// selected hunks of the HEAD-vs-index diff leave the index, the rest of the
    /// staged content stays staged. Worktree is never touched. `hunks` are
    /// positions in the staged diff the tab rendered, which is why this takes
    /// indices rather than the two-sided line keys `UnstageLines` needs.
    ///
    /// `context` / `strategy` carry the same viewer contract as
    /// [`RepoCommand::StageHunks`], for the same reason: the positions were read
    /// off `StagedDiff` rendered at `settings.diff.contextLines` with
    /// `settings.diff.whitespace`, and an unstage that recomputes at the design
    /// default would unstage a neighbouring hunk the user never pointed at.
    UnstageHunks {
        repo_id: String,
        path: String,
        hunks: Vec<u32>,
        #[serde(default)]
        context: Option<u8>,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
    },
    /// 「还原此 Hunk」 (DESIGN.md D101): selected hunks of the HEAD-vs-worktree diff
    /// are rebuilt from HEAD **into the worktree**; the index is never written, which
    /// is the whole difference from the two commands above and the reason this is not
    /// an arm of `Rollback` (that lane resets the index too, D95 ④).
    ///
    /// `context` / `strategy` carry the [`RepoCommand::StageHunks`] viewer contract
    /// unchanged — the indices are positions in the partition the panel rendered, and
    /// a write that recomputed at the design default would revert a neighbouring hunk
    /// the user never pointed at.
    ///
    /// `viewed_token` is new because this lane writes *the file* rather than the
    /// index, and the index write had a second gate the worktree write does not: a
    /// staged hunk that no longer matches is caught by re-reading the index, whereas a
    /// worktree hunk can be addressed at a perfectly in-range index while pointing at
    /// different text (an external editor saved the file since the panel diffed it).
    /// So the caller hands back the content token of the read its hunk list came from
    /// and the engine compares it with the token of the bytes it just re-read
    /// ([`crate::domain::hunk_revert::HunkRevertInput::viewed_token`]); a mismatch is
    /// `revert.stale_view`, whose only honest repair is a refresh. `None` is allowed
    /// and weakens the verdict to the range check — the same "say what you did not
    /// check" posture as an omitted `context`.
    ///
    /// `confirm` is the dialog's 「继续」 replaying the identical request with
    /// permission granted; the engine re-decides from live state either way, so a file
    /// that moved while the dialog was open can still answer stale on the second call.
    RevertHunks {
        repo_id: String,
        path: String,
        hunks: Vec<u32>,
        #[serde(default)]
        context: Option<u8>,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
        #[serde(default)]
        viewed_token: Option<String>,
        #[serde(default)]
        confirm: bool,
    },
    StageLines {
        repo_id: String,
        path: String,
        lines: Vec<advanced::StageLineDto>,
    },
    /// Line-level unstage (TASK-line-unstage §1): selected lines of the
    /// HEAD-vs-index diff leave the index; the worktree is never touched.
    UnstageLines {
        repo_id: String,
        path: String,
        lines: Vec<advanced::StageLineDto>,
    },
    /// Staged-scope diff read (HEAD vs index) for `kind: 'staged'` tabs — the
    /// viewer the unstage selection is made in. Mirrors `Diff`'s viewer options.
    StagedDiff {
        repo_id: String,
        path: String,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
        /// Context lines from `settings.diff.contextLines` (2.13.1).
        #[serde(default)]
        context: Option<u8>,
    },
    /// 3-way staging read (DESIGN.md 2.11.2 「Compare HEAD, Staged and Local
    /// Versions」): base = HEAD, staged = index, local = worktree, aligned into
    /// the region partition the editable middle column drives.
    ThreeWayRead {
        repo_id: String,
        path: String,
    },
    /// Apply per-region decisions to the **index only** — the worktree is never
    /// touched. Entry *i* of `choices` decides region *i*; a short vector leaves
    /// the remaining regions staged (see [`advanced::ThreeWayChoiceDto`]).
    ThreeWayStage {
        repo_id: String,
        path: String,
        choices: Vec<advanced::ThreeWayChoiceDto>,
    },
    /// Read-only ignored-path listing (DESIGN.md 2.11.1 "Ignored Files").
    ListIgnored {
        repo_id: String,
    },
    Ignore {
        repo_id: String,
        paths: Vec<String>,
        target: IgnoreTargetDto,
    },
    /// Read one ignore file's body for the editor (DESIGN.md gap ④). Read-only,
    /// so it rides the untrusted-session lane like `listIgnored`.
    ReadIgnore {
        repo_id: String,
        address: String,
    },
    /// Replace one ignore file's body, gated on the token the editor was given
    /// (DESIGN.md gap ④). Writes worktree files, hence the trusted-session
    /// gating of its router handler.
    SaveIgnore {
        repo_id: String,
        address: String,
        body: String,
        /// `null` when the editor read an absent file (create-on-save).
        token: Option<String>,
    },
    /// Read one worktree file for the inline editor (DESIGN.md 2.3 「✎ 编辑」).
    /// Read-only, so it rides the untrusted-session lane like `readIgnore`:
    /// opening a file is how a user decides whether a repository is worth
    /// trusting at all, and a restricted tab still shows its diff.
    ReadFile {
        repo_id: String,
        path: String,
    },
    /// Write one worktree file from the inline editor (DESIGN.md 2.3). Writes the
    /// worktree, hence the trusted-session gating of its router handler.
    ///
    /// `bom` and `eol` are echoed back from the read answer rather than chosen:
    /// they are facts about the file that a textarea structurally cannot carry,
    /// and a UI that could pick them could claim a convention the file never had.
    /// `terminator` and `finalNewline` *are* choices, because they are the two
    /// things an inline editor is asked to decide every time someone pastes a
    /// fragment from another file — and writing the worktree only, with no
    /// clean-filter pass, keeps DESIGN.md 7 「统一走 git 的 autocrlf 配置，
    /// 不做二次转换」 true: the check-in conversion stays git's, at commit time.
    SaveFile {
        repo_id: String,
        path: String,
        text: String,
        terminator: EditTerminatorDto,
        final_newline: EditFinalNewlineDto,
        bom: bool,
        eol: EolProfileDto,
        /// The token from the read answer, unchanged; `null` for create-on-save.
        token: Option<String>,
    },
    DeleteUntracked {
        repo_id: String,
        paths: Vec<String>,
    },
    Reveal {
        repo_id: String,
        path: String,
    },
    Rollback {
        repo_id: String,
        paths: Vec<String>,
        delete_added: bool,
    },
    /// 「取得此版本」 (DESIGN.md 2.12 file history): restore exact files out of one
    /// commit. `commit` is a hex oid, never a revision string — the caller resolved
    /// the row the user clicked, so a ref that moves (or an unborn HEAD) cannot
    /// change the answer between dialog and write. `confirm` is the dialog's second
    /// button replaying the identical request with permission granted; the engine
    /// re-decides from live state either way. No `runHooks` field: the setting
    /// (DESIGN.md 2.11.2, 2.11.2 「Git hooks 开关」) is the router's to read, same as checkout and
    /// worktree add — a UI-supplied flag would let a shell silently diverge from the
    /// user's configured hook policy on a destructive write.
    RestoreFromCommit {
        repo_id: String,
        commit: String,
        paths: Vec<String>,
        confirm: bool,
    },
    Commit {
        repo_id: String,
        message: String,
        paths: Vec<String>,
        amend: bool,
        #[serde(default)]
        amend_options: Option<AmendOptionsDto>,
        #[serde(default)]
        options: CommitOptionsDto,
    },
    CommitAndPush {
        repo_id: String,
        message: String,
        paths: Vec<String>,
        amend: bool,
        #[serde(default)]
        amend_options: Option<AmendOptionsDto>,
        #[serde(default)]
        options: CommitOptionsDto,
    },
    RecentMessages {
        repo_id: String,
        limit: u32,
    },
    /// What `commit.template` would prefill into the commit box (DESIGN.md 2.2
    /// ✎ 提交模板). Read-only, untrusted-safe and answered with four states — see
    /// [`advanced::CommitTemplateDto`]; the panel decides from the answer whether the
    /// affordance inserts, hides, or explains itself (2.13.1).
    CommitTemplate {
        repo_id: String,
    },
    CheckoutBranch {
        repo_id: String,
        name: String,
    },
    /// Pre-checked switch used by the shell (DESIGN.md 2.10.4): refuses and
    /// touches nothing when the switch would overwrite local work.
    CheckoutBranchSmart {
        repo_id: String,
        name: String,
    },
    /// Re-reads the untracked blockers a 「改名」 exit would move for one refused switch
    /// (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」, action row 改名 / 取消). Read-only and
    /// re-derived on purpose: the refusal arm was built when the request was made, and the
    /// confirmation has to quote what is in the way *now*. An empty list means the tree
    /// cleared itself and the dialog should just retry — the same contract
    /// [`RepoCommand::StashRenameBlockers`] gives the stash refusal, and for the same
    /// reason.
    CheckoutRenameBlockers {
        repo_id: String,
        name: String,
    },
    /// 「改名」 then the refused switch, as one command (DESIGN.md 2.10.4 / D123). The shell
    /// never supplies destination names: the engine picks each one at the moment it writes,
    /// because a name chosen when the dialog was built can be taken by the time it is
    /// confirmed. `name` is the branch the switch was refused for — the dialog knows it, and
    /// switching somewhere else after moving files aside would be a different decision than
    /// the one the user confirmed.
    CheckoutRenameAndSwitch {
        repo_id: String,
        name: String,
    },
    CheckoutRevision {
        repo_id: String,
        id: String,
    },
    OperationState {
        repo_id: String,
    },
    StashList {
        repo_id: String,
    },
    Remotes {
        repo_id: String,
    },
    AddRemote {
        repo_id: String,
        remote: advanced::RemoteDto,
    },
    RemoveRemote {
        repo_id: String,
        name: String,
    },
    RenameRemote {
        repo_id: String,
        old: String,
        new: String,
    },
    SetRemoteUrl {
        repo_id: String,
        name: String,
        url: String,
    },
    /// Per-remote credential listing that backs the credentials panel and decides
    /// whether the login dialog should offer "keep" at all (2.10.4 / 2.11).
    CredentialTargets {
        repo_id: String,
    },
    /// Hands a credential to git's credential protocol. `keep` chooses between the
    /// session store and the user's own helper chain, matching the two modes the
    /// policy setting exposes; there is no third "save to a file" path because git has
    /// no such helper of its own to address by name.
    CredentialSave {
        repo_id: String,
        remote: String,
        credential: advanced::CredentialInputDto,
        keep: bool,
    },
    /// Asks the helper chain to drop the entry for this remote's host and reports
    /// whether anything still answers for it.
    CredentialForget {
        repo_id: String,
        remote: String,
    },
    /// Linked working copies plus the counts the panel needs (DESIGN.md 2.9.2). Read-only.
    Worktrees {
        repo_id: String,
    },
    /// The dirty column of that panel: one status scan per working copy, capped and
    /// disclosed. Separate from [`RepoCommand::Worktrees`] because the listing is one
    /// free-to-poll spawn and this is N scans with a trust gate in front of them — see
    /// [`crate::app::session::RepoSession::worktree_dirties`] for the measurement that
    /// puts it behind that gate. The UI joins the answer onto the rows by path.
    WorktreeDirties {
        repo_id: String,
    },
    /// Creates a linked working copy. `request.target` names the operation explicitly
    /// rather than leaving it to be inferred from which field is filled, because plain
    /// `git worktree add <path>` silently invents a branch named after the directory — a
    /// dialog that leaves a field blank must not be able to reach that git behaviour.
    WorktreeAdd {
        repo_id: String,
        request: advanced::WorktreeAddRequestDto,
    },
    /// Removes one linked working copy *through git*. `force` discards uncommitted work in
    /// that tree, so no default exists for it anywhere in the pipeline: the UI sends it
    /// only after a confirmation that says what it costs.
    WorktreeRemove {
        repo_id: String,
        path: String,
        force: bool,
    },
    /// Forgets registrations whose working copy is already gone. `dry_run` answers "what
    /// would this remove" without removing it, which is how the panel shows a count before
    /// the user commits to the action.
    WorktreePrune {
        repo_id: String,
        dry_run: bool,
    },
    /// Submodule rows with deviation and dirty badges (DESIGN.md 2.9.2, 采纳 3).
    /// Read-only; the mutations are [`Self::SubmoduleUpdate`] and
    /// [`Self::SubmoduleSync`].
    Submodules {
        repo_id: String,
    },
    /// Initialises and/or updates the selected children (2.9.2 "Update / Init").
    ///
    /// One variant for both buttons because git runs one command for both: a bare
    /// `submodule update` on an uninitialized child is a *silent* no-op (D53①), so the
    /// engine always sends `--init`, and `--init` on an initialized child is idempotent.
    /// Carrying an `init` bool alongside would therefore add a second representation of
    /// something the rows already state — the panel's button label comes from the row's
    /// [`advanced::SubmoduleRowDto::action`], so the user-visible intent has exactly one
    /// source and cannot disagree with the command that runs.
    SubmoduleUpdate {
        repo_id: String,
        request: advanced::SubmoduleUpdateRequestDto,
    },
    /// Copies the manifest URL into this clone's config for the selected children
    /// (2.9.2 "Sync"). Separate from update because update cannot repair a moved remote
    /// URL (probe40 P1a), and separate in the wire rather than as a flag because a
    /// "Sync" entry point with a `force` and a `runHooks` field that do nothing is a
    /// dialog that lies about its own options.
    SubmoduleSync {
        repo_id: String,
        request: advanced::SubmoduleSyncRequestDto,
    },
    /// Git LFS panel read: gate plus one page of pointer rows (DESIGN.md 2.10.4,
    /// D88). Read-only and unauthenticated by trust for the reason on
    /// [`crate::app::router::RepoRouter::lfs_status`] — it is the evidence a restricted
    /// repository is judged by, and a gate answer of 「未安装 git-lfs」 has to be
    /// reachable without first accepting that repository. Separate from
    /// [`Self::LfsPlanFetch`] and the other plan commands because the panel renders the
    /// gate unconditionally but offers transfers only when the gate allows: one command
    /// returning both would make the panel re-request a plan it has not been allowed to
    /// ask for, and re-decide a transfer it did not intend to start.
    LfsStatus {
        repo_id: String,
    },
    /// Preview of `git lfs install --local` (2.10.4's 「安装 LFS」 advice). The answer is
    /// `Option` and the panel hides the action on `None`, so a 「初始化」 button can never
    /// be offered to a repository that is already initialised — the one thing a user can
    /// learn by pressing such a button is that the button lies.
    LfsInstallPreview {
        repo_id: String,
    },
    /// Runs `git lfs install --local` for this repository only. `force` replaces hooks
    /// git-lfs does not own; nothing defaults it anywhere in the pipeline, and
    /// [`crate::api::lfs::LfsInstallPreviewDto::force_available`] is the engine's own
    /// answer to whether the option may even be shown.
    LfsInstall {
        repo_id: String,
        force: bool,
    },
    /// Decide a download without materialising content (2.10.4: 「以指针展示」 stays
    /// available, this is the step that ends it). A decision is a read; see
    /// [`crate::app::router::RepoRouter::lfs_plan_fetch`].
    LfsPlanFetch {
        repo_id: String,
        scope: crate::api::lfs::LfsScopeDto,
    },
    /// Decide a download **plus** the checkout that overwrites working-tree files.
    /// Separate from fetch rather than a flag on it because the two map to different git
    /// commands with different capabilities (`fetch` accepts `--dry-run` and `--all`,
    /// `pull` accepts neither), and a `pull: bool` on a fetch command is a field that
    /// silently changes which flags are legal.
    LfsPlanPull {
        repo_id: String,
        scope: crate::api::lfs::LfsScopeDto,
    },
    /// Decide an upload. `remote: None` resolves the way the Push button resolves, so the
    /// two buttons in one panel cannot mean two different repositories; see
    /// [`crate::app::router::RepoRouter::lfs_plan_push`].
    LfsPlanPush {
        repo_id: String,
        scope: crate::api::lfs::LfsScopeDto,
        #[serde(default)]
        remote: Option<String>,
    },
    /// Run a plan one of the three commands above produced. Carries the plan verbatim
    /// rather than a verb plus a scope, so the wire cannot express "run something else
    /// than what was previewed": the session re-decides from fresh state and refuses with
    /// `lfs.plan.stale` when the two disagree. `dry_run` is a separate field rather than a
    /// plan arm because a preview is the same intent with a different side-effect level,
    /// and encoding it in the plan would let a stale-plan comparison silently match a
    /// real plan against a preview of it.
    LfsRun {
        repo_id: String,
        plan: crate::api::lfs::LfsPlanDto,
        dry_run: bool,
    },
    Fetch {
        repo_id: String,
        #[serde(default)]
        remote: Option<String>,
    },
    FetchAll {
        repo_id: String,
    },
    /// Downloads the history a shallow clone never fetched (DESIGN.md 2.10.4
    /// 「浅克隆缺对象 → Fetch --unshallow」). Separate from [`Self::Fetch`]
    /// because it is not a fetch with a flag: it is a one-time download that git
    /// refuses to repeat, and the failure dialog offers it as a named action
    /// ([`RecoveryActionDto::FetchUnshallow`]) rather than as "fetch again".
    ///
    /// `remote` is the remote that refused the push. `None` lets git use the
    /// branch's upstream, which is the fallback for the cases where the failing
    /// spawn never named one.
    FetchUnshallow {
        repo_id: String,
        #[serde(default)]
        remote: Option<String>,
    },
    Pull {
        repo_id: String,
        #[serde(default)]
        options: advanced::PullOptionsDto,
        #[serde(default)]
        remote: Option<String>,
        #[serde(default)]
        branch: Option<String>,
    },
    /// Read-only answer to the two Update Project questions (DESIGN.md 2.9.7): is
    /// there local work to park, and which branches would the cleanup remove?
    ///
    /// A separate command rather than a field on `UpdateProject` because the dialog
    /// opens *before* the user decides: it has to render the checkboxes with their
    /// counts and refuse-to-delete reasons, and a checkbox whose label is a guess is
    /// how a destructive default becomes a surprise. The prune half runs as a
    /// dry-run here, so nothing is written.
    ///
    /// Carries no `remote`/`branch` unlike every sibling here, and that is the point:
    /// the preview contacts *every* remote (the cleanup question is per-branch, not
    /// per-remote) and pulls nothing. A field the engine ignores is how a caller ends
    /// up believing it scoped the answer.
    UpdatePreview {
        repo_id: String,
    },
    /// Update Project proper (DESIGN.md 2.9.7 「merge / rebase / 是否 stash 本地变更 /
    /// 是否清理已删除分支」). A distinct command from `Pull` because it performs more
    /// than a pull — park, pull, prune, delete, restore — and the shell must not be
    /// able to reach those extra steps by setting a flag on the plain pull.
    UpdateProject {
        repo_id: String,
        #[serde(default)]
        options: advanced::UpdateOptionsDto,
        #[serde(default)]
        remote: Option<String>,
        #[serde(default)]
        branch: Option<String>,
    },
    Push {
        repo_id: String,
        options: advanced::PushOptionsDto,
    },
    CreateBranch {
        repo_id: String,
        name: String,
        #[serde(default)]
        at: Option<String>,
        checkout: bool,
    },
    RenameBranch {
        repo_id: String,
        old: String,
        new: String,
    },
    DeleteBranch {
        repo_id: String,
        name: String,
        force: bool,
    },
    SetUpstream {
        repo_id: String,
        branch: String,
        upstream: String,
    },
    CreateTag {
        repo_id: String,
        name: String,
        #[serde(default)]
        at: Option<String>,
        #[serde(default)]
        message: Option<String>,
    },
    DeleteTag {
        repo_id: String,
        name: String,
    },
    PushTag {
        repo_id: String,
        name: String,
    },
    /// Deletes the branch on the remote, not the local ref (2.4.1 remote branch
    /// context menu). `remote: None` means the default remote, the same
    /// convention `Fetch`/`Pull` use.
    DeleteRemoteBranch {
        repo_id: String,
        name: String,
        #[serde(default)]
        remote: Option<String>,
    },
    Compare {
        repo_id: String,
        left: String,
        right: String,
        #[serde(default)]
        mode: CompareModeDto,
        limit: u32,
        #[serde(default)]
        cursor: Option<u32>,
    },
    /// DESIGN.md 2.14.2 「提交右键 → Compare with Local」: which files the local
    /// checkout moved away from `rev`. One commit, no second revision — see
    /// [`CompareLocalDto`] for why this is its own command rather than
    /// `Compare` with a magic `right`.
    CompareLocal {
        repo_id: String,
        rev: String,
    },
    /// 2.14.1 进阶: `paths` selects the scope (empty = whole repository) and
    /// `keep_index` leaves the staged half in place. Both default so an old
    /// shell payload keeps meaning a plain stash; the session refuses the
    /// keep-index + untracked + paths combination (measured git 2.56 leaves a
    /// partial state — see `domain::stash::StashPushRequest::validate`).
    StashPush {
        repo_id: String,
        #[serde(default)]
        message: Option<String>,
        include_untracked: bool,
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        keep_index: bool,
    },
    /// Applies (or pops) an entry. The result is an outcome rather than a bare
    /// snapshot because a conflicted apply/pop is a *qualified success*
    /// (2.14.1 冲突路由): the work landed with markers, the entry was kept, and
    /// only the changed list inside `snapshot` would let the shell infer that.
    ///
    /// `id` is the entry's oid from `StashList`, never the `stash@{N}` label the
    /// panel shows. A selector is a reflog position, so a list that changed since
    /// the panel painted (another window, a CLI `git stash`, a Drop one row up)
    /// makes it point at a different entry — and consuming the wrong entry is
    /// unrecoverable. See `RepoSession::stash_target`.
    StashApply {
        repo_id: String,
        id: String,
        pop: bool,
    },
    StashDrop {
        repo_id: String,
        id: String,
    },
    /// Re-reads the 「未跟踪文件将被覆盖」 blockers for one entry (2.10.4 / D123),
    /// the files a 「改名」 exit would move. Read-only and re-derived on purpose: the
    /// refusal arm was built when the request was made, and the confirmation has to
    /// quote what is in the way *now*. An empty list means the tree cleared itself
    /// and the dialog should just retry.
    StashRenameBlockers {
        repo_id: String,
        id: String,
    },
    /// 「改名」 then the refused verb, as one command (2.10.4 / D123). The shell never
    /// supplies the names: the engine picks the destination at the moment it writes,
    /// because a name chosen when the dialog was built can be taken by the time it
    /// is confirmed. `pop` must be the verb that was refused — the refusal dialog
    /// knows it, and retrying an apply when the user pressed pop would silently
    /// leave the entry parked.
    StashRenameAndApply {
        repo_id: String,
        id: String,
        pop: bool,
    },
    /// File list of one entry for the stash viewer (2.14.1 双击看 diff): the
    /// tracked half diffed against the entry's base commit plus the entry's own
    /// untracked commit, never a union through it (measured: diffing base..p3
    /// fabricates deletions for tracked files p3 does not carry). `id` is the
    /// entry oid, as for every other stash command.
    StashShow {
        repo_id: String,
        id: String,
    },
    /// One file of one entry, rendered (2.14.1 双击看 diff). `untracked` must be
    /// the flag `StashShow` reported for this path: the untracked half lives in
    /// the entry's third parent and has no baseline, so it cannot share the
    /// tracked comparison — see `RepoSession::stash_diff`.
    StashDiff {
        repo_id: String,
        id: String,
        path: String,
        untracked: bool,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
        /// Context lines from `settings.diff.contextLines` (2.13.1).
        #[serde(default)]
        context: Option<u8>,
    },
    /// Export one entry as a `.patch` (2.14.3 create). Deliberately a separate
    /// command rather than `CommitPatch` on the entry's oid: the commit's own
    /// tree holds only the tracked half, so that route exports a patch missing
    /// every untracked file with nothing to indicate it (see
    /// `RepoSession::stash_patch`).
    StashPatch {
        repo_id: String,
        id: String,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
    },
    /// 2.14.1 操作: Create branch from stash. The branch starts at the entry's
    /// base commit and the entry is popped onto it; a refused switch cleans the
    /// created ref up so no partial state is left.
    StashCreateBranch {
        repo_id: String,
        id: String,
        name: String,
    },
    ResetTo {
        repo_id: String,
        id: String,
        mode: advanced::ResetModeDto,
        /// Acknowledgement that a **hard** reset destroys uncommitted tracked
        /// work. Required with no serde default, the `rebaseSkip`/`rebaseAbort`
        /// posture: a `bool` with a default lets a caller forget it exists, and a
        /// forgotten field here means an unconfirmed delete of the user's edits.
        /// Hard is the only gated mode — measured on git 2.56.0.windows.2 in
        /// `.tmp/r93-resetguard/probe.log`: A2 an unstaged edit reverted, A3 a
        /// staged new file gone with no ref naming its blob, A9 a merge in
        /// progress abandoned (`MERGE_HEAD` cleared, resolutions gone), each at
        /// rc 0 with git printing nothing; A4 an untracked file survives; A5–A8
        /// soft/mixed/keep lose no content (keep returns rc 0 while *preserving*
        /// the local edit, mixed carries the edit through, and R7's refusal for a
        /// colliding file is git's own). Refusal and predicate:
        /// [`crate::app::session::RepoSession::hard_reset_allows_dirty_work`].
        ack: bool,
    },
    UndoCommit {
        repo_id: String,
    },
    Revert {
        repo_id: String,
        ids: Vec<String>,
        no_commit: bool,
        /// 2.11.4 `:535`/`:536` 「可取消勾选文件」 / Revert Selected Changes: revert only
        /// these paths of each commit. `None` or a non-present key is the whole-commit
        /// revert (`git revert`, with its conflict state); a non-empty list takes the
        /// reverse-patch lane, which stages and then commits. The two are different write
        /// primitives, so an all-files list is deliberately *not* a spelling of "none" —
        /// see [`crate::app::session::RepoSession::revert`], which owns the contract.
        ///
        /// `Option` rather than `Vec` because "the file picker was never opened" and "every
        /// file was unchecked" are different user intents; and `skip_serializing_if` keeps
        /// an absent key and a `null` the same value, which is what the generated binding
        /// and `ui/src/api/types.ts` model as `paths?: string[] | null`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paths: Option<Vec<String>>,
        /// Which parent a **merge** is measured against, 1-based — git's `-m`.
        ///
        /// Optional because it is meaningless for the overwhelmingly common case: a commit
        /// with one parent. Measured on git 2.56.0.windows.2, a merge without it is refused
        /// with rc 128 *and* `-m` on a non-merge is accepted and ignored, so the parent
        /// count — not the flag — is the only signal, and `-m 1` and `-m 2` both exit 0 while
        /// keeping different halves of the merge. That is why nothing in the engine fills
        /// this in ([`crate::domain::merge_pick`] module header).
        ///
        /// One number for the whole `ids` batch, not a per-id map, and that is a product
        /// decision rather than a shortcut: every selected commit is already on the wire with
        /// its `parents` list, so the dialog can offer only the numbers that apply to *all*
        /// of them (`1..=` the smallest merge's parent count) and ask once. A number outside
        /// that range is a caller defect and is refused per commit by
        /// [`E_MERGE_PICK_REFUSED`](crate::ports::E_MERGE_PICK_REFUSED) — the engine does not
        /// trust the dialog, because the branch can be merged into between asking and
        /// applying.
        ///
        /// Mutually exclusive with `paths`: the file-subset lane diffs against the **first**
        /// parent by construction ([`crate::domain::revert`]'s `--first-parent`, D87), so a
        /// `mainline` of 2 there would be silently ignored. Refusing the pair is the only
        /// answer that does not record a decision the operation does not make.
        ///
        /// `u32` rather than `usize` because specta refuses to export a width-dependent
        /// integer to TypeScript at all (BigInt-style types are rejected to avoid precision
        /// loss), and a parent count that overflows `u32` is not a thing: git writes the
        /// parent list into one object header line. The engine still validates against the
        /// real parent count, which it reads as `usize`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mainline: Option<u32>,
    },
    CherryPick {
        repo_id: String,
        ids: Vec<String>,
        no_commit: bool,
        /// Cherry-pick's `-m`, with the whole contract of [`Self::Revert`]'s field of the
        /// same name — same measured refusals, same refusal-before-spawn, same reason the
        /// engine never guesses it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mainline: Option<u32>,
    },
    DropCommit {
        repo_id: String,
        id: String,
    },
    /// 2.11.4 `:536` Revert Selected Changes' sibling 「Drop Selected Changes」: remove one
    /// commit's changes to *these* paths only, via
    /// [`crate::ports::GitWrite::drop_commit_paths`].
    ///
    /// A separate command rather than an optional `paths` on [`Self::DropCommit`], because the
    /// two return different things: the whole-commit drop's answer is "the branch moved", which
    /// a [`Snapshot`] carries, while a partial drop additionally has to say *which route* ran
    /// — a selection that happens to cover every file the commit touched is answered by the
    /// whole-commit lane ([`crate::domain::history::SubsetScope::Complete`]), and the user is
    /// owed the difference between "the commit is now smaller" and "the commit is gone". One
    /// payload type would have to predict that answer before the engine computed it.
    ///
    /// `paths` is a plain `Vec`, not an `Option`: there is no "no files selected" spelling of
    /// this request, so an empty list is a caller bug refused with `drop.no_paths_selected`
    /// rather than a second meaning of the same field.
    DropCommitPaths {
        repo_id: String,
        id: String,
        paths: Vec<String>,
    },
    Reword {
        repo_id: String,
        id: String,
        message: String,
    },
    Merge {
        repo_id: String,
        id: String,
        no_ff: bool,
        #[serde(default)]
        message: Option<String>,
    },
    RebaseState {
        repo_id: String,
    },
    StartRebase {
        repo_id: String,
        upstream: String,
        #[serde(default)]
        new_base: Option<String>,
        #[serde(default)]
        todo: Option<advanced::RebaseTodoDto>,
    },
    RebaseContinue {
        repo_id: String,
    },
    /// `ack` acknowledges that skip discards work beyond the commit being dropped.
    ///
    /// Required and defaulting to `false` — no `#[serde(default)]` — because a `bool`
    /// that a caller can omit is a bool a caller will omit
    /// ([`advanced::SubmoduleUpdateRequestDto::force`] is the precedent, and the
    /// contrasting treatment of genuinely additive options is written at
    /// `advanced.rs:2295`). Measured reason it exists at all: with a rebase paused on a
    /// conflict, `git rebase --skip` reverts a dirty tracked file the dropped commit
    /// never touched and exits **0** printing
    /// `Successfully rebased and updated refs/heads/main.`
    /// (`.tmp/r85-skipfacts.log` S3/S5, round 84 B1/B2), so an unacknowledged call is
    /// the one case the engine can still refuse. See
    /// [`crate::app::session::RepoSession::rebase_step_allows_unrelated_work`] for the
    /// predicate and for the two row classes it exempts.
    RebaseSkip {
        repo_id: String,
        ack: bool,
    },
    /// Same acknowledgement as [`Self::RebaseSkip`], for the same reason: abort also
    /// reverts a tracked file staged during the pause (`.tmp/r85-skipfacts.log` S6).
    RebaseAbort {
        repo_id: String,
        ack: bool,
    },
    MarkResolved {
        repo_id: String,
        paths: Vec<String>,
    },
    /// Resolve conflicts by removing the path, for a delete-side conflict.
    ///
    /// Separate from [`Self::MarkResolved`] rather than a flag on it because the two
    /// verbs take opposite actions on the same file and only one of them is chosen
    /// by the state: marking resolved keeps the version git left in the worktree,
    /// this deletes it. A boolean on one command would let a caller that forgot the
    /// flag commit the wrong direction; see
    /// [`crate::app::session::RepoSession::resolve_by_removal`] for the measurement.
    ResolveByRemoval {
        repo_id: String,
        paths: Vec<String>,
    },
    ContinueOperation {
        repo_id: String,
        #[serde(default)]
        message: Option<String>,
    },
    AbortOperation {
        repo_id: String,
    },
    ConflictContent {
        repo_id: String,
        path: String,
    },
    ConflictDetail {
        repo_id: String,
        path: String,
    },
    SaveResolution {
        repo_id: String,
        path: String,
        content: String,
    },
    /// Applies per-block choices to the text the dialog is showing (2.9.2
    /// per-block Accept Left/Right/Both, 2.10.2 Apply Changes). `text` rather
    /// than the worktree file because the dialog holds state the repository has
    /// not been given yet — typed lines and unsaved choices. Pure computation:
    /// no file is written and no snapshot emitted, so no trust gate applies and
    /// the write the user means stays [`Self::SaveResolution`].
    EditConflicts {
        repo_id: String,
        path: String,
        text: String,
        edits: Vec<advanced::ConflictEditDto>,
    },
    /// The knowable half of 2.10.3 「自动应用非冲突更改」: run the engine's
    /// scoped non-conflicting pass over the text the dialog is showing and
    /// return the spliced result plus the audit trail. Same read-only contract
    /// and same `text` authority as [`Self::EditConflicts`]; revert is the
    /// dialog restoring the text it held before the click.
    AutoApplyConflicts {
        repo_id: String,
        path: String,
        text: String,
        scope: advanced::ConflictScopeDto,
    },
    /// 「Resolve All Simple Conflicts」 as a *scan* (DESIGN.md 2.11.4 登记项 ⑥): one
    /// repository-wide pass that lists the blocks the engine can resolve on its own,
    /// with a preview per block, and applies none of them. A separate command from
    /// [`Self::AutoApplyConflicts`] because the two answers are opposite shapes — that
    /// one edits the text of the one file the dialog already has open, this one reads
    /// every conflicted file in the repo and returns candidates the user still has to
    /// accept one by one (the product position settled in the ledger: 列出候选 + 逐个
    /// 预览 + 明确不自动应用). Collapsing them would make a repo-wide claim ride on a
    /// per-file write lane.
    ConflictScanBatch {
        repo_id: String,
        /// `None` scans every conflicted file; a selection intersects the conflicted
        /// set rather than extending it. Optional so the banner's one-click entry can
        /// omit it — and `skip_serializing_if` keeps an absent selection absent on the
        /// wire, matching the generated binding's `scopePaths?: string[] | null`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope_paths: Option<Vec<String>>,
    },
    ApplyPatch {
        repo_id: String,
        request: advanced::PatchRequestDto,
    },
    /// Read-only preview of [`Self::ApplyPatch`] (DESIGN.md 2.14.3 「预览」). Its
    /// own command rather than a flag on `ApplyPatch`: the two answers have
    /// different shapes (a verdict vs a snapshot) and the dialog calls this one
    /// repeatedly while the user types.
    PreviewPatch {
        repo_id: String,
        request: advanced::PatchRequestDto,
    },
    Blame {
        repo_id: String,
        path: String,
        #[serde(default)]
        rev: Option<String>,
    },
    FileHistory {
        repo_id: String,
        path: String,
        /// Single revision tip to walk from. Absent or null keeps the
        /// original HEAD-scoped history (DESIGN.md 5.5).
        #[serde(default)]
        rev: Option<String>,
        limit: u32,
    },
    Reflog {
        repo_id: String,
        limit: u32,
    },
    WorktreePatch {
        repo_id: String,
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
    },
    /// Patch of the index against HEAD (2.9.1 staged scope) — the patch a staged
    /// Diff tab is showing, and therefore the patch its Copy/Save Patch actions
    /// must produce.
    ///
    /// Its own command rather than a scope flag on [`Self::WorktreePatch`]: that
    /// command reads the *worktree* bytes (`GitRead::diff_content(None, None)`),
    /// so a flag would mean one command whose answer depends on which of two
    /// unrelated content pairs it reads — and every caller of the existing
    /// command would have to reason about a mode it never uses. A scope flag on a
    /// read whose name promises "worktree" is also the shape that lets a caller
    /// silently keep the old name after changing the meaning.
    ///
    /// `paths` is empty-by-default for the same reason `WorktreePatch::paths` is:
    /// empty means "every staged path", which is the commit's content, i.e. the
    /// one patch a user exporting from the Commit panel actually wants.
    StagedPatch {
        repo_id: String,
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
    },
    CommitPatch {
        repo_id: String,
        id: String,
        #[serde(default)]
        strategy: Option<WhitespaceStrategyDto>,
    },
    /// Reads the commit identity in both readings (effective and person-level)
    /// for the Log's `User ▸ me`, the settings page and the wizard's prefill
    /// (advanced::IdentityDto). Separate from `SetIdentity` because it is a read:
    /// untrusted repositories must still answer it (DESIGN.md 4.10 gates executing
    /// repository config, not reading two string keys), and a UI that has to write
    /// in order to display is a UI that writes by accident.
    Identity {
        repo_id: String,
    },
    SetIdentity {
        repo_id: String,
        name: String,
        email: String,
        scope: advanced::IdentityScopeDto,
    },
    TrustReport {
        repo_id: String,
    },
    AcceptTrust {
        repo_id: String,
    },
    /// Performs the config write one recovery action entitles the app to make
    /// (DESIGN.md 2.10.4 「可一键修复」).
    ///
    /// Carries the [`RecoveryActionDto`] the dialog was rendered from rather than a
    /// setting/value pair the renderer assembled: the engine re-derives the write from
    /// the allowlist in [`crate::domain::repair`], so a hand-edited IPC payload cannot
    /// name a key this program has not already decided to write (see
    /// [`crate::domain::repair::RepairRequest`]). Anything off that list comes back as
    /// [`crate::ports::E_CONFIG_UNSAFE`], which is a different sentence from
    /// "your git config is broken".
    ///
    /// `Box`ed because the arm would otherwise be the largest in the enum by a wide
    /// margin (`SetConfigAndRetry` carries two owned strings) and every other command
    /// would pay for it in every `Vec<RepoCommand>` the tests build.
    ApplyRepair {
        repo_id: String,
        action: Box<RecoveryActionDto>,
    },
    /// Read-only integrity scan behind 「对象损坏 → 检查仓库是否损坏」 (DESIGN.md 2.10.4).
    ///
    /// A command of its own rather than an arm of [`Self::GitConsole`] because the
    /// console is trust-gated and free-form: a user who cannot trust the repository yet
    /// is exactly the user whose ownership refusal needs diagnosing, and the answer has
    /// to be a verdict the engine classified rather than raw fsck text.
    Fsck {
        repo_id: String,
    },
    /// What does this remote's ssh server offer *today*, for the host-key
    /// decision dialog (DESIGN.md 2.11).
    ///
    /// `remote: None` is resolved engine-side to
    /// [`crate::domain::remote::DEFAULT_REMOTE`] — the same single source the
    /// fetch/push lanes use — so no renderer ever mints `"origin"` and the two
    /// definitions cannot drift. A remote that changed (or was deleted) between
    /// the ssh refusal and the dialog comes back as
    /// [`crate::ports::E_HOSTKEY_NOT_SSH`], never as an empty dialog.
    ///
    /// Runs as a cancellable job like [`Self::Fsck`]: the `ssh-keyscan` step is
    /// a real network call (measured to hang up to its `-T 5` deadline on a
    /// filtered port), and Stop has to reach it. It emits no snapshot — it
    /// changes nothing in the repository, so every `self.snapshot()` on the
    /// way would be churn the task center renders as a refresh.
    ProbeHostKey {
        repo_id: String,
        #[serde(default)]
        remote: Option<String>,
    },
    /// Append one fingerprint-confirmed known_hosts line (DESIGN.md 2.11 Accept).
    ///
    /// The dialog is the only caller: it shows `sha256`/`md5` first, so this is
    /// the UI surface's single path to a file under the user's `~/.ssh`. The
    /// line is re-validated engine-side twice (pure shape check, then the
    /// user's own `ssh-keygen -l`) before any write — the payload arrived over
    /// IPC and is treated as untrusted input. Inline like
    /// [`Self::ApplyRepair`]: two local keygen calls plus one append, no job
    /// worth cancelling.
    RecordHostKey {
        repo_id: String,
        line: String,
    },
    /// [`Self::ProbeHostKey`] for a repository that does not exist yet: the clone
    /// dialog's answer to `Host key verification failed` (DESIGN.md 2.10.4 error table
    /// 「SSH host key」 row, which promises the fingerprint dialog without
    /// qualification — including for a clone).
    ///
    /// A separate variant rather than `repo_id: Option<String>` on
    /// [`Self::ProbeHostKey`], for two independent reasons. The first is the shape of
    /// the answer: a repo-scoped probe resolves a remote **name** through that
    /// repository's config, while this one is handed the URL the failed clone was about
    /// to contact. Folding both into one variant produces a command whose field set
    /// admits `repo_id` *and* `url`, a combination the engine would have to reject at
    /// runtime; two variants make it unrepresentable. The second is the ledger:
    /// `command_repo_id` keys the log line, the busy-repository accounting and the
    /// per-repository cancel to one repository, and a clone has none — reporting one
    /// here would be a fabricated `repo=` for a repository that may never be created.
    ///
    /// `url` is what the user (or `git-desktop clone <url>`, 2.13.4) named, not what git will
    /// contact: the adapter applies the same `insteadOf` resolution a clone would
    /// (measured to work outside any repository — `.tmp/r98-hostkey`, T1/T2), so the
    /// dialog cannot offer a fingerprint for a host the clone will not connect to. The
    /// URL is never echoed back in an error unmasked; see
    /// [`crate::domain::urlmask::mask_remote_url`].
    ///
    /// Same job shape as [`Self::ProbeHostKey`]: `ssh-keyscan` is a real connect, so the
    /// probe is cancellable, and it changes no repository state because there is none.
    ProbeHostKeyUrl {
        url: String,
    },
    /// [`Self::RecordHostKey`] for the clone dialog: append one fingerprint-confirmed
    /// known_hosts line with no repository in sight.
    ///
    /// Carries the line and nothing else. There is deliberately no `repo_id` to scope
    /// it, no trust gate to pass (4.10 gates a *repository*, and the authorisation for
    /// this write is the dialog that just displayed the fingerprint), and no reuse of
    /// the clone's own credential — the write is two `ssh-keygen` calls and one append
    /// under `~/.ssh`, identical to the repo-scoped Accept and implemented once.
    RecordHostKeyUrl {
        line: String,
    },
    UndoState {
        repo_id: String,
    },
    UndoLast {
        repo_id: String,
    },
    UndoHistory {
        repo_id: String,
        limit: u32,
    },
    GitConsole {
        repo_id: String,
        args: Vec<String>,
    },
    PushPreview {
        repo_id: String,
        branch: String,
        limit: u32,
    },
    Init {
        path: String,
    },
    Clone {
        url: String,
        destination: String,
        #[serde(default)]
        depth: Option<u32>,
        /// Credential for this one clone, scoped to the clone's own host and never stored.
        ///
        /// A clone is the one flow that cannot recover from an auth failure any other way:
        /// there is no repository yet, so there is no session to hold a credential and no
        /// remote to attach one to. Absent means "let git's own chain answer"; present but
        /// blank is refused rather than downgraded to absent, because the dialog only sends
        /// this when the user deliberately asked to authenticate.
        #[serde(default)]
        credential: Option<advanced::CredentialInputDto>,
        /// Clone the recorded submodules too. See
        /// [`advanced::CloneRequestDto::submodules`] for why a missing field means "no".
        #[serde(default)]
        submodules: bool,
    },
    /// Ask the CRLF guard about the paths about to be committed
    /// (DESIGN.md 2.10.4). Read-only: the dialog opens from this answer and the
    /// commit itself is a separate command, so closing the dialog touches nothing.
    ///
    /// Carries the *same* `paths` the [`Self::Commit`] arm receives, not just the
    /// repository: the gate must answer about exactly what the commit will stage.
    /// Assessing every changed file instead would warn about paths the user
    /// deselected, and — worse — the dialog's 「修复并提交」 would rewrite files the
    /// commit never touches.
    AssessEol {
        repo_id: String,
        paths: Vec<String>,
    },
    /// Ask the disk-space advisory about the paths about to be committed
    /// (DESIGN.md 2.7, D119). Read-only and advisory-only: no arm of the answer blocks
    /// the commit, and the commit is a separate command, so dismissing the notice
    /// touches nothing.
    ///
    /// Carries the same `paths` as [`Self::Commit`] and [`Self::AssessEol`] for the same
    /// reason — the estimate has to be about exactly what the commit will stage. Sizing
    /// the whole working tree instead would warn about files the user deselected, and a
    /// deselected 5 GB asset is precisely the case that would produce a warning nobody
    /// can act on.
    AssessSpace {
        repo_id: String,
        paths: Vec<String>,
    },
    /// Rewrite the listed files to their target line endings (「修复并提交」). The
    /// engine re-reads each file, so the fix applies to what is on disk now.
    ApplyEolFix {
        repo_id: String,
        paths: Vec<String>,
    },
    JobsList,
    JobCancel {
        #[specta(type = f64)]
        id: u64,
    },
    /// Everything this job's child processes actually executed (DESIGN.md 4.12.8
    /// 「记录所有 shell 调用」, D90). Read-only and answered from memory.
    ///
    /// Keyed by job rather than by repository because the trace is per-operation: the
    /// question a user asks is "what did *that* run do", and answering it by repository
    /// would need a second ledger correlating jobs to repos for no user benefit.
    ///
    /// A job with no recorded spawn and a job whose trace was never collected answer
    /// differently — see [`trace::JobTraceDto::trace_available`] for why collapsing them
    /// would tell the user their operation ran no commands when the real answer is that
    /// this build was not watching.
    JobTrace {
        #[specta(type = f64)]
        id: u64,
    },
    /// DESIGN.md 4.10 「切换分支、关闭标签时批量取消」 — the closing-tab half.
    ///
    /// A repository with a running job is pinned in the suspension ledger for that job's whole
    /// life (`JobPin`), and the mutation executor is two threads, so without this the close
    /// would either queue behind the fetch it is meant to end or leave a `git` child running
    /// against a repository whose tab the user has already shut. Cancelling first is what makes
    /// the close mean "I do not want this result any more".
    ///
    /// Returns the ids flipped so the caller can tell a close that ended work from an idle
    /// close; the UI fires it and ignores the answer, because a close must not fail because the
    /// cancellation it requested went well.
    JobsCancelRepo {
        repo_id: String,
    },
    /// The branch-switch half of the same clause, deliberately narrower than
    /// [`Self::JobsCancelRepo`]: switching branches is a request for a different view of the
    /// same repository, not an abandonment of it, so it interrupts only the kinds whose
    /// interruption is idempotent — see [`crate::app::jobs::interruptible_on_checkout`] for the
    /// per-kind answer and why an unproven kind is left running.
    JobsCancelRepoReads {
        repo_id: String,
    },
}

/// Binds protocol/caches to a schema revision; mismatches discard caches instead
/// of failing (4.12.4).
pub fn schema_version() -> u32 {
    SCHEMA_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_dto_uses_camel_case_keys() {
        let change = Change::new(
            crate::domain::ids::RepoPath::new("a/b.txt").unwrap(),
            ChangeKind::Modified,
            Stage::Staged,
        );
        let dto = ChangeDto::from(&change);
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["kind"], "modified");
        assert_eq!(json["stage"], "staged");
        // `None` counts vanish from the wire entirely (skip_serializing_if),
        // so the UI can tell "no honest number" apart from a real 0/0.
        assert!(json.get("additions").is_none());
        assert!(json.get("deletions").is_none());

        let mut counted = Change::new(
            crate::domain::ids::RepoPath::new("a/b.txt").unwrap(),
            ChangeKind::Modified,
            Stage::Staged,
        );
        counted.additions = Some(0);
        counted.deletions = Some(0);
        let json = serde_json::to_value(ChangeDto::from(&counted)).unwrap();
        assert_eq!(json["additions"], 0);
        assert_eq!(json["deletions"], 0);
    }

    #[test]
    fn removal_allowed_mirrors_the_domain_policy_for_every_state() {
        // This flag is what enables a menu item that deletes a file. The states that
        // allow it are a measured pair and the states that forbid it look identical
        // in the tree, so the mirror is pinned against the *policy function* rather
        // than a hardcoded list — a list here could only ever agree with itself.
        for state in ConflictState::ALL {
            let change = Change::new(
                crate::domain::ids::RepoPath::new("t.txt").unwrap(),
                ChangeKind::Conflict,
                Stage::Unstaged,
            )
            .with_conflict(state);
            let dto = ChangeDto::from(&change);
            assert_eq!(
                dto.removal_allowed,
                state.removal_policy()
                    == crate::domain::change::RemoveAction::RemovesWithWorktreeDelete,
                "{}: the wire must not have its own opinion",
                state.code()
            );
        }
        // The two arms named explicitly, because the loop above could in principle
        // be satisfied by a policy that allows everything or nothing.
        assert!(
            ChangeDto::from(
                &Change::new(
                    crate::domain::ids::RepoPath::new("t.txt").unwrap(),
                    ChangeKind::Conflict,
                    Stage::Unstaged,
                )
                .with_conflict(ConflictState::DeletedByUs)
            )
            .removal_allowed
        );
        assert!(
            ChangeDto::from(
                &Change::new(
                    crate::domain::ids::RepoPath::new("t.txt").unwrap(),
                    ChangeKind::Conflict,
                    Stage::Unstaged,
                )
                .with_conflict(ConflictState::DeletedByThem)
            )
            .removal_allowed
        );
        assert!(
            !ChangeDto::from(
                &Change::new(
                    crate::domain::ids::RepoPath::new("t.txt").unwrap(),
                    ChangeKind::Conflict,
                    Stage::Unstaged,
                )
                .with_conflict(ConflictState::BothModified)
            )
            .removal_allowed
        );
    }

    #[test]
    fn a_row_without_a_named_state_is_never_removable() {
        // `conflict: None` is a real producer answer (a lane that reports conflicts
        // as a bare path set), not a placeholder, and an unnamed state has no policy
        // to consult. Deleting on that basis would act on an unknown.
        let plain_conflict = Change::new(
            crate::domain::ids::RepoPath::new("t.txt").unwrap(),
            ChangeKind::Conflict,
            Stage::Unstaged,
        );
        assert!(!ChangeDto::from(&plain_conflict).removal_allowed);

        let ordinary = Change::new(
            crate::domain::ids::RepoPath::new("t.txt").unwrap(),
            ChangeKind::Modified,
            Stage::Unstaged,
        );
        assert!(!ChangeDto::from(&ordinary).removal_allowed);
    }

    #[test]
    fn snapshot_round_trips() {
        let snapshot = Snapshot {
            schema_version: SCHEMA_VERSION,
            repo_id: "r1".into(),
            repo_root: "C:/repo".into(),
            head: None,
            head_branch: Some("main".into()),
            detached: false,
            generation: 3,
            status: StatusDto::default(),
            changes: Vec::new(),
            module_roots: vec!["mod".into()],
            shallow: false,
        };
        let json = serde_json::to_string(&snapshot).unwrap();
        let back: Snapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(snapshot, back);
        assert!(json.contains("\"schemaVersion\""));
        assert!(json.contains("\"shallow\""));
    }

    /// A disk-cache Snapshot written before `shallow` existed has no value to
    /// stand for "shallow": deserialization must *fail* (the cache layer then
    /// discards the entry and rebuilds) rather than default it to `false` —
    /// defaulting would let a stale entry whisper "not shallow" to the UI.
    #[test]
    fn snapshot_without_shallow_is_rejected_not_defaulted() {
        let legacy = serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "repoId": "r1",
            "repoRoot": "C:/repo",
            "head": null,
            "headBranch": "main",
            "detached": false,
            "generation": 3,
            "status": {
                "added": 0, "modified": 0, "deleted": 0, "renamed": 0,
                "untracked": 0, "conflicted": 0, "total": 0
            },
            "changes": [],
            "moduleRoots": []
        });
        assert!(serde_json::from_value::<Snapshot>(legacy).is_err());
    }

    #[test]
    fn shell_event_is_internally_tagged_camel_case() {
        let event = ShellEvent::Snapshot(SnapshotNotice {
            repo_id: "r".into(),
            generation: 1,
            head: None,
            head_branch: Some("main".into()),
            detached: false,
            status: StatusDto::default(),
            shallow: false,
        });
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["type"], "snapshot");
        assert!(json.get("snapshot").is_none());
        // The notice is a *notice*: the change list it deliberately omits is the one
        // field whose size the event channel cannot bound, so its absence here is the
        // clause, not an accident of this fixture.
        assert!(json.get("changes").is_none());
    }

    #[test]
    fn log_filter_drops_blank_fields() {
        let dto = LogFilterDto {
            user: Some("  ".into()),
            text: None,
            hash: Some("abc".into()),
            regex: true,
            match_case: true,
            since: None,
            until: None,
            paths: Vec::new(),
            sort: LogSortDto::Topo,
            first_parent: true,
            no_merges: false,
        };
        let filter: LogFilter = (&dto).into();
        assert!(filter.user.is_none());
        assert_eq!(filter.hash.as_deref(), Some("abc"));
        assert!(filter.paths.is_empty());
        assert_eq!(filter.sort, LogSort::Topo);
        assert!(filter.first_parent);
        assert!(!filter.no_merges);
    }

    #[test]
    fn log_filter_dto_passes_date_and_paths_through() {
        let dto = LogFilterDto {
            user: None,
            text: None,
            hash: None,
            regex: false,
            match_case: false,
            since: Some(1_700_000_000),
            until: Some(1_700_086_400),
            paths: vec!["src/app.rs".into(), "docs".into()],
            sort: LogSortDto::AuthorTime,
            first_parent: false,
            no_merges: true,
        };
        let filter: LogFilter = (&dto).into();
        assert_eq!(filter.since, Some(1_700_000_000));
        assert_eq!(filter.until, Some(1_700_086_400));
        assert_eq!(
            filter.paths,
            vec!["src/app.rs".to_string(), "docs".to_string()]
        );
        assert_eq!(filter.sort, LogSort::AuthorTime);
        assert!(!filter.first_parent);
        assert!(filter.no_merges);
    }

    /// Graph Options（§5.1）：旧 UI 不带两个字段时解析为 false；camelCase
    /// 线上名必须准确往返，并原样透传进 domain filter。
    #[test]
    fn log_filter_dto_graph_options_default_false_and_roundtrip() {
        let legacy: LogFilterDto = serde_json::from_str(r#"{"text":"a"}"#).unwrap();
        assert!(!legacy.first_parent);
        assert!(!legacy.no_merges);
        let legacy_domain: LogFilter = (&legacy).into();
        assert!(!legacy_domain.first_parent);
        assert!(!legacy_domain.no_merges);
        assert!(
            legacy_domain.is_active(),
            "the text field is the only active one"
        );
        let both: LogFilterDto =
            serde_json::from_str(r#"{"firstParent":true,"noMerges":true}"#).unwrap();
        assert!(both.first_parent);
        assert!(both.no_merges);
        let filter: LogFilter = (&both).into();
        assert!(filter.first_parent);
        assert!(filter.no_merges);
        assert!(filter.is_active());
        let wire = serde_json::to_value(&both).unwrap();
        assert_eq!(wire["firstParent"], true);
        assert_eq!(wire["noMerges"], true);
        assert!(wire.get("first_parent").is_none());
        assert!(wire.get("no_merges").is_none());
    }

    /// Sort ▸（台账④）的向后兼容合同：缺字段的旧 UI JSON 必须解析为默认档，
    /// 前向兼容合同：比本引擎更新的 UI 发来未知档位必须回落默认档而不是整页报错。
    #[test]
    fn log_sort_dto_defaults_and_absorbs_unknown_arms() {
        let legacy: LogFilterDto = serde_json::from_str(r#"{"text":"a"}"#).unwrap();
        assert_eq!(legacy.sort, LogSortDto::CommitterTime);
        let future: LogFilterDto = serde_json::from_str(r#"{"sort":"linear_history_v2"}"#).unwrap();
        assert_eq!(future.sort, LogSortDto::CommitterTime);
        let explicit: LogFilterDto = serde_json::from_str(r#"{"sort":"topo"}"#).unwrap();
        assert_eq!(explicit.sort, LogSortDto::Topo);
        let round = serde_json::to_value(LogSortDto::AuthorTime).unwrap();
        assert_eq!(round, "author_time");
    }

    #[test]
    fn commit_and_push_result_omits_empty_fields() {
        let dto = CommitAndPushResultDto {
            commit: CommitResultDto { id: "abc".into() },
            push: PushStatusDto::Pushed,
            push_hint: None,
            push_error: None,
        };
        let json = serde_json::to_value(&dto).unwrap();
        assert!(json.get("pushHint").is_none());
        assert!(json.get("pushError").is_none());
        assert_eq!(json["push"], "pushed");
    }

    #[test]
    fn branch_tree_dto_keeps_none_fields_off_the_wire() {
        let dto = BranchDto {
            name: "main".into(),
            id: "abc".into(),
            is_head: true,
            upstream: None,
            divergence: None,
        };
        let json = serde_json::to_value(&dto).unwrap();
        assert!(json.get("upstream").is_none());
        assert!(json["isHead"].as_bool().unwrap());
    }

    #[test]
    fn new_commands_serialize_with_camel_case_variants() {
        let console = RepoCommand::GitConsole {
            repo_id: "r".into(),
            args: vec!["status".into()],
        };
        let json = serde_json::to_value(&console).unwrap();
        assert_eq!(json["type"], "gitConsole");
        assert_eq!(json["args"][0], "status");
        let preview = RepoCommand::PushPreview {
            repo_id: "r".into(),
            branch: "main".into(),
            limit: 50,
        };
        assert_eq!(
            serde_json::to_value(preview).unwrap()["type"],
            "pushPreview"
        );
        let init = RepoCommand::Init {
            path: "C:/repo".into(),
        };
        assert_eq!(serde_json::to_value(init).unwrap()["type"], "init");
    }

    #[test]
    fn api_error_converts_from_git_error() {
        let error = GitError::new("E_IO", "error.io").with_context("disk");
        let api: ApiError = error.into();
        assert_eq!(api.code, "E_IO");
        assert_eq!(api.context.as_deref(), Some("disk"));
    }

    #[test]
    fn clone_command_keeps_the_credential_the_dialog_sent() {
        // Regression guard: the clone dialog's "this repository needs a credential"
        // fields used to be serialised into a variant that had no field for them, and
        // serde dropped the token in silence — a private clone then failed with no way
        // to recover. Deserialising the exact JSON the UI builds is the only place that
        // mistake can be caught without a network.
        let command: RepoCommand = serde_json::from_value(serde_json::json!({
            "type": "clone",
            "url": "https://git.example.com/acme/private.git",
            "destination": "C:/repos/private",
            "depth": 1,
            "credential": { "username": "ada", "password": "tok" },
        }))
        .expect("deserialize");
        match command {
            RepoCommand::Clone {
                url,
                destination,
                depth,
                credential,
                // The JSON above deliberately omits `submodules`: the UI shipped before this
                // option sends exactly this payload, and an absent field must mean "do not
                // recurse" rather than fail to deserialise or silently recurse.
                submodules,
            } => {
                assert_eq!(url, "https://git.example.com/acme/private.git");
                assert_eq!(destination, "C:/repos/private");
                assert_eq!(depth, Some(1));
                assert!(!submodules);
                assert_eq!(
                    credential.map(|input| (input.username, input.password)),
                    Some(("ada".to_string(), "tok".to_string()))
                );
            }
            other => panic!("unexpected command {other:?}"),
        }
    }

    #[test]
    fn clone_command_is_content_without_a_credential_or_depth() {
        // Public clone: both optional slots absent. `credential` absent must stay
        // distinct from a present-but-blank one, because only the latter is an error.
        let command: RepoCommand = serde_json::from_value(serde_json::json!({
            "type": "clone",
            "url": "https://git.example.com/acme/public.git",
            "destination": "C:/repos/public",
        }))
        .expect("deserialize");
        match command {
            RepoCommand::Clone {
                depth, credential, ..
            } => {
                assert_eq!(depth, None);
                assert!(credential.is_none());
            }
            other => panic!("unexpected command {other:?}"),
        }
    }

    #[test]
    fn restore_outcome_dto_is_key_only_and_camel_case() {
        // The 「取得此版本」 dialog switches on `type` and renders copy from message
        // keys only, so a tag or field rename here breaks the UI silently — the wire
        // is JSON and TypeScript cannot see the Rust enum. Pins every branch shape
        // the dialog distinguishes (fileHistory take flow), including the two honesty
        // rules: a refusal carries a `restore.*` key and never a sentence, and a Done
        // without a parked copy keeps `stashMessage` off the wire rather than null.
        let empty = serde_json::to_value(RestoreOutcomeDto::EmptySelection).expect("serialize");
        assert_eq!(empty["type"], "empty_selection");

        let refused = serde_json::to_value(RestoreOutcomeDto::from(
            crate::domain::restore::RestoreDecision::Refused {
                refusal: crate::domain::restore::RestoreRefusal::Unmerged,
                paths: vec![crate::domain::ids::RepoPath::new("a/b.txt").unwrap()],
            },
        ))
        .expect("serialize");
        assert_eq!(refused["type"], "refused");
        assert_eq!(refused["reasonKey"], "restore.blocked_unmerged");
        assert_eq!(refused["paths"][0], "a/b.txt");

        let confirm = serde_json::to_value(RestoreOutcomeDto::NeedsConfirmation {
            paths: vec!["a/b.txt".to_string()],
            blocked: vec![BlockedPathDto {
                path: "a/b.txt".to_string(),
                reason: BlockReasonDto::LocalChanges,
            }],
            blocked_count: 12,
            truncated: true,
            creates: vec!["new.txt".to_string()],
        })
        .expect("serialize");
        assert_eq!(confirm["type"], "needs_confirmation");
        assert_eq!(confirm["blockedCount"], 12);
        assert_eq!(confirm["truncated"], true);
        assert_eq!(confirm["blocked"][0]["reason"], "local_changes");

        let done = serde_json::to_value(RestoreOutcomeDto::Done {
            written: 3,
            creates: vec!["new.txt".to_string()],
            stashed: false,
            stash_message: None,
        })
        .expect("serialize");
        assert_eq!(done["type"], "done");
        assert_eq!(done["written"], 3);
        assert!(done.get("stashMessage").is_none());
    }

    #[test]
    fn restore_command_round_trips_from_ui_json() {
        // FileHistoryDialog.tsx builds this arm by hand through the generic dispatch;
        // a rename on either side must fail here rather than at runtime (the same
        // guard the listIgnored and clone arms above exist for).
        let command: RepoCommand = serde_json::from_value(serde_json::json!({
            "type": "restoreFromCommit",
            "repoId": "r",
            "commit": "0123456789abcdef0123456789abcdef01234567",
            "paths": ["a/b.txt"],
            "confirm": true,
        }))
        .expect("deserialize");
        match command {
            RepoCommand::RestoreFromCommit {
                repo_id,
                commit,
                paths,
                confirm,
            } => {
                assert_eq!(repo_id, "r");
                assert_eq!(commit, "0123456789abcdef0123456789abcdef01234567");
                assert_eq!(paths, vec!["a/b.txt".to_string()]);
                assert!(confirm);
            }
            other => panic!("unexpected command {other:?}"),
        }
    }
}

#[test]
fn ignored_file_dto_uses_camel_case_keys() {
    let dto = IgnoredFileDto {
        path: "build/out.jar".to_string(),
        directory: true,
        rule: IgnoreRuleDto {
            file: Some(".gitignore".to_string()),
            line: Some(1),
            pattern: Some("build/".to_string()),
        },
    };
    let json = serde_json::to_value(&dto).expect("serialize");
    assert_eq!(json["path"], "build/out.jar");
    assert_eq!(json["directory"], true);
    assert_eq!(json["rule"]["file"], ".gitignore");
    assert_eq!(json["rule"]["line"], 1);
    assert_eq!(json["rule"]["pattern"], "build/");
}

#[test]
fn ignore_rule_dto_omits_absent_provenance() {
    // The UI distinguishes "no rule" by the absence of both fields; serialising
    // nulls would make `rule.file === undefined` checks unreliable.
    let json = serde_json::to_value(IgnoreRuleDto::default()).expect("serialize");
    assert_eq!(json, serde_json::json!({}));
}

#[test]
fn ignored_list_dto_reports_truncation() {
    let json = serde_json::to_value(IgnoredListDto {
        entries: Vec::new(),
        truncated: true,
    })
    .expect("serialize");
    assert_eq!(json["truncated"], true);
    assert_eq!(json["entries"].as_array().map(Vec::len), Some(0));
}

#[test]
fn file_history_command_accepts_an_optional_rev_and_defaults_it_absent() {
    let legacy: RepoCommand = serde_json::from_value(serde_json::json!({
        "type": "fileHistory", "repoId": "r", "path": "a.txt", "limit": 10
    }))
    .expect("legacy fileHistory without rev");
    assert!(matches!(
        legacy,
        RepoCommand::FileHistory {
            rev: None,
            limit: 10,
            ..
        }
    ));

    let scoped: RepoCommand = serde_json::from_value(serde_json::json!({
        "type": "fileHistory",
        "repoId": "r",
        "path": "a.txt",
        "rev": "refs/heads/feature",
        "limit": 10
    }))
    .expect("fileHistory with rev");
    match scoped {
        RepoCommand::FileHistory { rev, .. } => {
            assert_eq!(rev.as_deref(), Some("refs/heads/feature"));
        }
        other => panic!("unexpected command {other:?}"),
    }

    let explicit_null: RepoCommand = serde_json::from_value(serde_json::json!({
        "type": "fileHistory", "repoId": "r", "path": "a.txt", "rev": null, "limit": 10
    }))
    .expect("fileHistory with null rev");
    assert!(matches!(
        explicit_null,
        RepoCommand::FileHistory { rev: None, .. }
    ));
}

#[test]
fn ignored_list_command_is_unit_tagged_with_repo_id() {
    let json = serde_json::to_value(RepoCommand::ListIgnored {
        repo_id: "repo".to_string(),
    })
    .expect("serialize");
    assert_eq!(json["type"], "listIgnored");
    assert_eq!(json["repoId"], "repo");
}

#[test]
fn ignored_list_command_round_trips_from_ui_json() {
    // The UI builds this command by hand in commands.ts; a rename on either
    // side must fail here rather than at runtime.
    let command: RepoCommand =
        serde_json::from_value(serde_json::json!({ "type": "listIgnored", "repoId": "r" }))
            .expect("deserialize");
    match command {
        RepoCommand::ListIgnored { repo_id } => assert_eq!(repo_id, "r"),
        other => panic!("unexpected command {other:?}"),
    }
}

#[test]
fn read_ignore_command_is_tagged_with_repo_id_and_address() {
    let json = serde_json::to_value(RepoCommand::ReadIgnore {
        repo_id: "repo".to_string(),
        address: "sub/.gitignore".to_string(),
    })
    .expect("serialize");
    assert_eq!(json["type"], "readIgnore");
    assert_eq!(json["repoId"], "repo");
    assert_eq!(json["address"], "sub/.gitignore");
}

#[test]
fn save_ignore_command_round_trips_from_ui_json() {
    // The UI builds this command by hand in commands.ts and sends the token it
    // got from readIgnore back unchanged — including `null` for a file that did
    // not exist when it was opened (create-on-save). A rename on either side
    // must fail here rather than at runtime.
    let command: RepoCommand = serde_json::from_value(serde_json::json!({
        "type": "saveIgnore",
        "repoId": "r",
        "address": ".git/info/exclude",
        "body": "secrets/\n",
        "token": null,
    }))
    .expect("deserialize");
    match command {
        RepoCommand::SaveIgnore {
            repo_id,
            address,
            body,
            token,
        } => {
            assert_eq!(repo_id, "r");
            assert_eq!(address, ".git/info/exclude");
            assert_eq!(body, "secrets/\n");
            assert_eq!(token, None);
        }
        other => panic!("unexpected command {other:?}"),
    }
}

#[test]
fn ignore_file_dto_serializes_token_as_explicit_null() {
    // The generated TS type is `token: string | null`; that only holds while
    // `None` serializes to JSON `null` rather than being skipped, because the
    // editor's "create-on-save" state is exactly the null case.
    let json = serde_json::to_value(IgnoreFileDto {
        address: ".gitignore".to_string(),
        exists: false,
        body: String::new(),
        token: None,
    })
    .expect("serialize");
    assert_eq!(json["address"], ".gitignore");
    assert_eq!(json["exists"], false);
    assert_eq!(json["body"], "");
    assert_eq!(json["token"], serde_json::Value::Null);
}
