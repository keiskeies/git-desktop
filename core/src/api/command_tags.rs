//! Command identity for the diagnostic log (DESIGN.md 4.12.8 「每条命令一个
//! tracing span（repoId、command、duration、结果码）」).
//!
//! The `command` field of that span is this module's tag: the serde `type`
//! discriminant of [`RepoCommand`], which is what the webview actually sends
//! (`#[serde(tag = "type", rename_all = "camelCase")]` on the enum). A log line
//! whose command name is the wire name can be matched against a failed IPC call
//! without a translation table — a third naming scheme (Rust variant, TS type,
//! log label) is exactly the second-and-third truth this codebase refuses.
//!
//! The match is deliberately exhaustive with no wildcard arm. Renaming a
//! variant breaks the arm and therefore the build; adding one makes the match
//! non-exhaustive and breaks the build. The only drift the compiler cannot see
//! is a `#[serde(rename)]` added to a variant, which is why the test below
//! checks the table's shape and `api/mod.rs` keeps the enum's serde attributes
//! in one place, directly above the variants they govern.

use crate::api::lanes::Lane;
use crate::api::RepoCommand;

/// Wire tag for `command`: identical to the serde `type` discriminant.
pub fn command_tag(command: &RepoCommand) -> &'static str {
    match command {
        RepoCommand::Open { .. } => "open",
        RepoCommand::Close { .. } => "close",
        RepoCommand::ActivateTab { .. } => "activateTab",
        RepoCommand::TabsStatus => "tabsStatus",
        RepoCommand::RefreshStatus { .. } => "refreshStatus",
        RepoCommand::FetchSnapshot { .. } => "fetchSnapshot",
        RepoCommand::WatchStatus { .. } => "watchStatus",
        RepoCommand::Log { .. } => "log",
        RepoCommand::LogDetail { .. } => "logDetail",
        RepoCommand::BranchTree { .. } => "branchTree",
        RepoCommand::Diff { .. } => "diff",
        RepoCommand::Stage { .. } => "stage",
        RepoCommand::StageHunks { .. } => "stageHunks",
        RepoCommand::UnstageHunks { .. } => "unstageHunks",
        RepoCommand::RevertHunks { .. } => "revertHunks",
        RepoCommand::StageLines { .. } => "stageLines",
        RepoCommand::UnstageLines { .. } => "unstageLines",
        RepoCommand::StagedDiff { .. } => "stagedDiff",
        RepoCommand::ThreeWayRead { .. } => "threeWayRead",
        RepoCommand::ThreeWayStage { .. } => "threeWayStage",
        RepoCommand::ListIgnored { .. } => "listIgnored",
        RepoCommand::Ignore { .. } => "ignore",
        RepoCommand::ReadIgnore { .. } => "readIgnore",
        RepoCommand::SaveIgnore { .. } => "saveIgnore",
        RepoCommand::ReadFile { .. } => "readFile",
        RepoCommand::SaveFile { .. } => "saveFile",
        RepoCommand::DeleteUntracked { .. } => "deleteUntracked",
        RepoCommand::Reveal { .. } => "reveal",
        RepoCommand::Rollback { .. } => "rollback",
        RepoCommand::RestoreFromCommit { .. } => "restoreFromCommit",
        RepoCommand::Commit { .. } => "commit",
        RepoCommand::CommitAndPush { .. } => "commitAndPush",
        RepoCommand::RecentMessages { .. } => "recentMessages",
        RepoCommand::CommitTemplate { .. } => "commitTemplate",
        RepoCommand::CheckoutBranch { .. } => "checkoutBranch",
        RepoCommand::CheckoutBranchSmart { .. } => "checkoutBranchSmart",
        RepoCommand::CheckoutRenameBlockers { .. } => "checkoutRenameBlockers",
        RepoCommand::CheckoutRenameAndSwitch { .. } => "checkoutRenameAndSwitch",
        RepoCommand::CheckoutRevision { .. } => "checkoutRevision",
        RepoCommand::OperationState { .. } => "operationState",
        RepoCommand::StashList { .. } => "stashList",
        RepoCommand::Remotes { .. } => "remotes",
        RepoCommand::AddRemote { .. } => "addRemote",
        RepoCommand::RemoveRemote { .. } => "removeRemote",
        RepoCommand::RenameRemote { .. } => "renameRemote",
        RepoCommand::SetRemoteUrl { .. } => "setRemoteUrl",
        RepoCommand::CredentialTargets { .. } => "credentialTargets",
        RepoCommand::CredentialSave { .. } => "credentialSave",
        RepoCommand::CredentialForget { .. } => "credentialForget",
        RepoCommand::Worktrees { .. } => "worktrees",
        RepoCommand::WorktreeDirties { .. } => "worktreeDirties",
        RepoCommand::WorktreeAdd { .. } => "worktreeAdd",
        RepoCommand::WorktreeRemove { .. } => "worktreeRemove",
        RepoCommand::WorktreePrune { .. } => "worktreePrune",
        RepoCommand::Submodules { .. } => "submodules",
        RepoCommand::SubmoduleUpdate { .. } => "submoduleUpdate",
        RepoCommand::SubmoduleSync { .. } => "submoduleSync",
        RepoCommand::LfsStatus { .. } => "lfsStatus",
        RepoCommand::LfsInstallPreview { .. } => "lfsInstallPreview",
        RepoCommand::LfsInstall { .. } => "lfsInstall",
        RepoCommand::LfsPlanFetch { .. } => "lfsPlanFetch",
        RepoCommand::LfsPlanPull { .. } => "lfsPlanPull",
        RepoCommand::LfsPlanPush { .. } => "lfsPlanPush",
        RepoCommand::LfsRun { .. } => "lfsRun",
        RepoCommand::Fetch { .. } => "fetch",
        RepoCommand::FetchAll { .. } => "fetchAll",
        RepoCommand::FetchUnshallow { .. } => "fetchUnshallow",
        RepoCommand::Pull { .. } => "pull",
        RepoCommand::UpdatePreview { .. } => "updatePreview",
        RepoCommand::UpdateProject { .. } => "updateProject",
        RepoCommand::Push { .. } => "push",
        RepoCommand::CreateBranch { .. } => "createBranch",
        RepoCommand::RenameBranch { .. } => "renameBranch",
        RepoCommand::DeleteBranch { .. } => "deleteBranch",
        RepoCommand::SetUpstream { .. } => "setUpstream",
        RepoCommand::CreateTag { .. } => "createTag",
        RepoCommand::DeleteTag { .. } => "deleteTag",
        RepoCommand::PushTag { .. } => "pushTag",
        RepoCommand::DeleteRemoteBranch { .. } => "deleteRemoteBranch",
        RepoCommand::Compare { .. } => "compare",
        RepoCommand::CompareLocal { .. } => "compareLocal",
        RepoCommand::StashPush { .. } => "stashPush",
        RepoCommand::StashApply { .. } => "stashApply",
        RepoCommand::StashDrop { .. } => "stashDrop",
        RepoCommand::StashRenameBlockers { .. } => "stashRenameBlockers",
        RepoCommand::StashRenameAndApply { .. } => "stashRenameAndApply",
        RepoCommand::StashShow { .. } => "stashShow",
        RepoCommand::StashDiff { .. } => "stashDiff",
        RepoCommand::StashPatch { .. } => "stashPatch",
        RepoCommand::StashCreateBranch { .. } => "stashCreateBranch",
        RepoCommand::ResetTo { .. } => "resetTo",
        RepoCommand::UndoCommit { .. } => "undoCommit",
        RepoCommand::Revert { .. } => "revert",
        RepoCommand::CherryPick { .. } => "cherryPick",
        RepoCommand::DropCommit { .. } => "dropCommit",
        RepoCommand::DropCommitPaths { .. } => "dropCommitPaths",
        RepoCommand::Reword { .. } => "reword",
        RepoCommand::Merge { .. } => "merge",
        RepoCommand::RebaseState { .. } => "rebaseState",
        RepoCommand::StartRebase { .. } => "startRebase",
        RepoCommand::RebaseContinue { .. } => "rebaseContinue",
        RepoCommand::RebaseSkip { .. } => "rebaseSkip",
        RepoCommand::RebaseAbort { .. } => "rebaseAbort",
        RepoCommand::MarkResolved { .. } => "markResolved",
        RepoCommand::ResolveByRemoval { .. } => "resolveByRemoval",
        RepoCommand::ContinueOperation { .. } => "continueOperation",
        RepoCommand::AbortOperation { .. } => "abortOperation",
        RepoCommand::ConflictContent { .. } => "conflictContent",
        RepoCommand::ConflictDetail { .. } => "conflictDetail",
        RepoCommand::SaveResolution { .. } => "saveResolution",
        RepoCommand::EditConflicts { .. } => "editConflicts",
        RepoCommand::AutoApplyConflicts { .. } => "autoApplyConflicts",
        RepoCommand::ConflictScanBatch { .. } => "conflictScanBatch",
        RepoCommand::ApplyPatch { .. } => "applyPatch",
        RepoCommand::PreviewPatch { .. } => "previewPatch",
        RepoCommand::Blame { .. } => "blame",
        RepoCommand::FileHistory { .. } => "fileHistory",
        RepoCommand::Reflog { .. } => "reflog",
        RepoCommand::WorktreePatch { .. } => "worktreePatch",
        RepoCommand::StagedPatch { .. } => "stagedPatch",
        RepoCommand::CommitPatch { .. } => "commitPatch",
        RepoCommand::Identity { .. } => "identity",
        RepoCommand::SetIdentity { .. } => "setIdentity",
        RepoCommand::TrustReport { .. } => "trustReport",
        RepoCommand::AcceptTrust { .. } => "acceptTrust",
        RepoCommand::ApplyRepair { .. } => "applyRepair",
        RepoCommand::Fsck { .. } => "fsck",
        RepoCommand::ProbeHostKey { .. } => "probeHostKey",
        RepoCommand::RecordHostKey { .. } => "recordHostKey",
        RepoCommand::ProbeHostKeyUrl { .. } => "probeHostKeyUrl",
        RepoCommand::RecordHostKeyUrl { .. } => "recordHostKeyUrl",
        RepoCommand::UndoState { .. } => "undoState",
        RepoCommand::UndoLast { .. } => "undoLast",
        RepoCommand::UndoHistory { .. } => "undoHistory",
        RepoCommand::GitConsole { .. } => "gitConsole",
        RepoCommand::PushPreview { .. } => "pushPreview",
        RepoCommand::Init { .. } => "init",
        RepoCommand::Clone { .. } => "clone",
        RepoCommand::AssessEol { .. } => "assessEol",
        RepoCommand::AssessSpace { .. } => "assessSpace",
        RepoCommand::ApplyEolFix { .. } => "applyEolFix",
        RepoCommand::JobsList => "jobsList",
        RepoCommand::JobCancel { .. } => "jobCancel",
        RepoCommand::JobTrace { .. } => "jobTrace",
        RepoCommand::JobsCancelRepo { .. } => "jobsCancelRepo",
        RepoCommand::JobsCancelRepoReads { .. } => "jobsCancelRepoReads",
    }
}

/// The repository a command targets, when it targets one.
///
/// `None` for the commands that run before or beside a session — `open` and
/// `clone` (no id yet), `tabsStatus`, `init`, and the three job commands (a job
/// is addressed by its own id, not by a repo). The span records those without a
/// repo field rather than inventing one.
///
/// Like [`command_tag`], the match has no wildcard arm: a new variant with a
/// `repo_id` cannot silently lose its log field.
pub fn command_repo_id(command: &RepoCommand) -> Option<&str> {
    match command {
        RepoCommand::Open { .. } => None,
        RepoCommand::Close { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ActivateTab { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::TabsStatus => None,
        RepoCommand::RefreshStatus { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::FetchSnapshot { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::WatchStatus { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Log { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LogDetail { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::BranchTree { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Diff { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Stage { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StageHunks { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::UnstageHunks { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RevertHunks { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StageLines { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::UnstageLines { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StagedDiff { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ThreeWayRead { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ThreeWayStage { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ListIgnored { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Ignore { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ReadIgnore { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SaveIgnore { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ReadFile { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SaveFile { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::DeleteUntracked { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Reveal { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Rollback { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RestoreFromCommit { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Commit { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CommitAndPush { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RecentMessages { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CommitTemplate { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CheckoutBranch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CheckoutBranchSmart { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CheckoutRenameBlockers { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CheckoutRenameAndSwitch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CheckoutRevision { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::OperationState { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashList { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Remotes { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::AddRemote { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RemoveRemote { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RenameRemote { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SetRemoteUrl { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CredentialTargets { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CredentialSave { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CredentialForget { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Worktrees { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::WorktreeDirties { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::WorktreeAdd { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::WorktreeRemove { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::WorktreePrune { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Submodules { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SubmoduleUpdate { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SubmoduleSync { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LfsStatus { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LfsInstallPreview { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LfsInstall { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LfsPlanFetch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LfsPlanPull { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LfsPlanPush { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::LfsRun { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Fetch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::FetchAll { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::FetchUnshallow { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Pull { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::UpdatePreview { repo_id } => Some(repo_id.as_str()),
        RepoCommand::UpdateProject { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Push { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CreateBranch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RenameBranch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::DeleteBranch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SetUpstream { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CreateTag { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::DeleteTag { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::PushTag { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::DeleteRemoteBranch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Compare { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CompareLocal { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashPush { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashApply { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashDrop { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashRenameBlockers { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashRenameAndApply { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashShow { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashDiff { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashPatch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StashCreateBranch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ResetTo { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::UndoCommit { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Revert { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CherryPick { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::DropCommit { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::DropCommitPaths { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Reword { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Merge { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RebaseState { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StartRebase { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RebaseContinue { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RebaseSkip { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RebaseAbort { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::MarkResolved { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ResolveByRemoval { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ContinueOperation { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::AbortOperation { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ConflictContent { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ConflictDetail { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SaveResolution { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::EditConflicts { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::AutoApplyConflicts { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ConflictScanBatch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ApplyPatch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::PreviewPatch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Blame { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::FileHistory { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Reflog { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::WorktreePatch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::StagedPatch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::CommitPatch { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Identity { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::SetIdentity { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::TrustReport { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::AcceptTrust { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ApplyRepair { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Fsck { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ProbeHostKey { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::RecordHostKey { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::UndoState { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::UndoLast { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::UndoHistory { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::GitConsole { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::PushPreview { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::Init { .. } => None,
        RepoCommand::Clone { .. } => None,
        // The repository-less host-key pair. `None` here is load-bearing in two
        // directions: it keeps a `repo=` key out of the log line for a repository that
        // may never be created (4.12.8 reads that key to group a session's records), and
        // it keeps the probe out of `cancel_repo`'s reach, so a checkout of some other
        // repository cannot cancel a fingerprint probe the user is still reading.
        RepoCommand::ProbeHostKeyUrl { .. } => None,
        RepoCommand::RecordHostKeyUrl { .. } => None,
        RepoCommand::AssessEol { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::AssessSpace { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::ApplyEolFix { repo_id, .. } => Some(repo_id.as_str()),
        RepoCommand::JobsList => None,
        RepoCommand::JobCancel { .. } => None,
        RepoCommand::JobTrace { .. } => None,
        RepoCommand::JobsCancelRepo { repo_id } => Some(repo_id.as_str()),
        RepoCommand::JobsCancelRepoReads { repo_id } => Some(repo_id.as_str()),
    }
}

/// The executor a command runs on (DESIGN.md 4.12.3 「重活进专用阻塞执行器」).
///
/// Like the two tables above, the match has no wildcard arm: a variant added to
/// `RepoCommand` cannot inherit a lane by default. That is the point — a lane is a
/// latency promise to the user, and the compiler is the only thing standing between a
/// new command and the wrong one.
///
/// # The rule the arms follow
///
/// [`Lane::Read`] is **「non-destructive, no network, and bounded by this machine」**.
/// Everything else — a write, a remote, or a duration the machine does not control — is
/// [`Lane::Mutation`]. Three consequences are worth stating because each one looks wrong
/// from the port layer:
///
/// * **A read may call the write port.** The status repaint reaches
///   [`crate::ports::GitWrite::staged_changes`] through `RepoSession::merged_changes`, and
///   it is an index-vs-HEAD-tree diff that writes nothing. Routing by port *identity*
///   would put every change-tree repaint on the two mutation threads, shared with every
///   push and fetch — the frozen panel 4.12.3 exists to prevent. The discriminator is what
///   a command does to the world, not which trait object it holds.
/// * **A read-only command can be a mutation.** `updatePreview` prunes remote tracking
///   refs, `probeHostKey` opens a connection, `remotes` and `credentialTargets` shell out
///   to `git`. A read that took nine seconds is still nine seconds of a read thread
///   gone — and unlike a refusal, no error code forgives it.
/// * **A command that could grow is not a read.** `lfsStatus` answers from a probe today,
///   but a repository whose smudge filters are missing answers by fetching objects (4.8
///   「LFS 按需拉取」). One arm cannot be both, and the mistake is asymmetric: a read that
///   belongs on the write lane delays a background panel, while a fetch that belongs on the
///   read lane can occupy three of four read threads for minutes. Anything that can grow is
///   therefore on the mutation lane until it provably cannot.
///
/// # What this table does not claim
///
/// A lane is **where work runs, never whether it is allowed to run**. `Close` is a
/// mutation and still removes its session before the fetch it may have woken can observe
/// it (see `RepoRouter::close`, 「Only after the session is gone, so a network call still
/// holding the lane cannot be mid-`fill` against an already-forgotten entry」). Nothing
/// reading this file may be read as a lock, a priority, or a cancellation guarantee.
///
/// The table is *intent*, held honest for shape by the tests below and for content by the
/// call sites in `RepoRouter`. It is not derived from the ports: the six commands whose
/// doc comments and port fields disagree — `fsck` 「read-only integrity scan」 on the sync
/// lane, `previewPatch` 「Read-only preview」 on the write lane, `remotes` as a read-only
/// listing on the sync lane, `conflictScanBatch` 「writes nothing」 through the write port,
/// `updatePreview`, `worktrees` — are classified by measured behaviour, and each disagreement is recorded on
/// its arm rather than hidden by picking whichever source was convenient.
pub fn command_lane(command: &RepoCommand) -> Lane {
    match command {
        // ── Sessions, tabs, jobs ─────────────────────────────────────────────────
        // Opening builds the first snapshot (a status scan) *and* records the tab, and it
        // queues the stale-snapshot recompute below. The queue is the decider: submit the
        // whole command to the read pool and that recompute would wait behind the scan the
        // open itself is waiting on — a two-deep self-queue on the same repository, which
        // on a busy read lane is a 32-deep queue in front of the one repaint the user is
        // actually watching. Opening is rare (one click, one double-click); a few seconds
        // of startup network work is the right price for keeping the read pool a
        // guarantee rather than a guess.
        RepoCommand::Open { .. } => Lane::Mutation,
        // Tab lifecycle and job bookkeeping answer from the registry alone — no session
        // method, no adapter. They use the read pool only because it is the pool that
        // answers in milliseconds; three of them take the session mutex anyway
        // (`Close`'s release of the credential entry, `ActivateTab`'s restart of the file
        // watcher, `WatchStatus`' cached notice behind a registry lookup), and that
        // waiting is a property of the session lock, not of this choice.
        RepoCommand::Close { .. } => Lane::Mutation,
        RepoCommand::ActivateTab { .. } => Lane::Read,
        RepoCommand::TabsStatus => Lane::Read,
        RepoCommand::WatchStatus { .. } => Lane::Read,
        RepoCommand::JobsList => Lane::Read,
        RepoCommand::JobCancel { .. } => Lane::Read,
        RepoCommand::JobTrace { .. } => Lane::Read,
        // The two batch cancels mutate job state, and still run on the read executor: the
        // work they target is on the mutation executor (two threads, `blocking.rs`), and the
        // whole point of the clause is that the cancel must not queue behind the fetch it is
        // meant to end. `JobCancel` above already sets the precedent — the lane table answers
        // "which executor runs this", not "does this write".
        RepoCommand::JobsCancelRepo { .. } => Lane::Read,
        RepoCommand::JobsCancelRepoReads { .. } => Lane::Read,

        // ── Repaints ─────────────────────────────────────────────────────────────
        // Both call `RepoSession::snapshot`, which is the status scan plus the cache file
        // the snapshot cache exists to write. Bound by the repository's file count, no
        // network, and the UI cannot draw without them.
        RepoCommand::RefreshStatus { .. } => Lane::Read,
        RepoCommand::FetchSnapshot { .. } => Lane::Read,

        // ── History, diffs, exports ──────────────────────────────────────────────
        RepoCommand::Log { .. } => Lane::Read,
        RepoCommand::LogDetail { .. } => Lane::Read,
        RepoCommand::BranchTree { .. } => Lane::Read,
        RepoCommand::Diff { .. } => Lane::Read,
        RepoCommand::StagedDiff { .. } => Lane::Read,
        RepoCommand::Compare { .. } => Lane::Read,
        RepoCommand::CompareLocal { .. } => Lane::Read,
        RepoCommand::Blame { .. } => Lane::Read,
        RepoCommand::FileHistory { .. } => Lane::Read,
        RepoCommand::Reflog { .. } => Lane::Read,
        RepoCommand::WorktreePatch { .. } => Lane::Read,
        RepoCommand::StagedPatch { .. } => Lane::Read,
        RepoCommand::CommitPatch { .. } => Lane::Read,
        RepoCommand::RecentMessages { .. } => Lane::Read,
        RepoCommand::CommitTemplate { .. } => Lane::Read,
        RepoCommand::UndoState { .. } => Lane::Read,
        RepoCommand::UndoHistory { .. } => Lane::Read,
        RepoCommand::PushPreview { .. } => Lane::Read,

        // ── The change tree ──────────────────────────────────────────────────────
        RepoCommand::ListIgnored { .. } => Lane::Read,
        RepoCommand::ReadIgnore { .. } => Lane::Read,
        RepoCommand::ReadFile { .. } => Lane::Read,
        // The one pair in this table where the preview and its action disagree on
        // purpose, so both reasons are recorded. `previewPatch` is `git apply --check` —
        // bounded, non-destructive, no network, and its own doc comment calls it a
        // read-only preview. `applyPatch` is the same patch applied for real, so the pair
        // is Read/Mutation by the rule rather than by accident.
        RepoCommand::PreviewPatch { .. } => Lane::Read,
        RepoCommand::ApplyPatch { .. } => Lane::Mutation,

        // ── Staging, editing, discarding ─────────────────────────────────────────
        RepoCommand::Stage { .. } => Lane::Mutation,
        RepoCommand::StageHunks { .. } => Lane::Mutation,
        RepoCommand::UnstageHunks { .. } => Lane::Mutation,
        RepoCommand::RevertHunks { .. } => Lane::Mutation,
        RepoCommand::StageLines { .. } => Lane::Mutation,
        RepoCommand::UnstageLines { .. } => Lane::Mutation,
        // The merge-conflict editor's pair: read the three stages of one path, then stage
        // the text the user chose. Same shape as `previewPatch`/`applyPatch` above.
        RepoCommand::ThreeWayRead { .. } => Lane::Read,
        RepoCommand::ThreeWayStage { .. } => Lane::Mutation,
        RepoCommand::Ignore { .. } => Lane::Mutation,
        RepoCommand::SaveIgnore { .. } => Lane::Mutation,
        RepoCommand::SaveFile { .. } => Lane::Mutation,
        RepoCommand::DeleteUntracked { .. } => Lane::Mutation,
        RepoCommand::Rollback { .. } => Lane::Mutation,
        RepoCommand::RestoreFromCommit { .. } => Lane::Mutation,

        // A path join and an OS reveal call. Named explicitly rather than folded into the
        // reads above, because the file manager is the one thing in this table that is not
        // the app's own work: on a network share a reveal can sit for seconds, and on the
        // mutation lane that delay costs a push a queue slot instead of costing every
        // panel a read thread.
        RepoCommand::Reveal { .. } => Lane::Mutation,

        // ── Commits and branches ─────────────────────────────────────────────────
        RepoCommand::Commit { .. } => Lane::Mutation,
        RepoCommand::CommitAndPush { .. } => Lane::Mutation,
        RepoCommand::CheckoutBranch { .. } => Lane::Mutation,
        RepoCommand::CheckoutBranchSmart { .. } => Lane::Mutation,
        // The checkout 「改名」 pair, classified by the same rule as the stash pair below:
        // the blockers read is a status walk plus one `stat` per capped path, bounded by the
        // refusal's own list, and belongs on the read lane so a slow disk cannot also stall
        // the switch behind it. The verb itself renames on disk and moves HEAD.
        RepoCommand::CheckoutRenameBlockers { .. } => Lane::Read,
        RepoCommand::CheckoutRenameAndSwitch { .. } => Lane::Mutation,
        RepoCommand::CheckoutRevision { .. } => Lane::Mutation,
        RepoCommand::CreateBranch { .. } => Lane::Mutation,
        RepoCommand::RenameBranch { .. } => Lane::Mutation,
        RepoCommand::DeleteBranch { .. } => Lane::Mutation,
        RepoCommand::SetUpstream { .. } => Lane::Mutation,
        RepoCommand::CreateTag { .. } => Lane::Mutation,
        RepoCommand::DeleteTag { .. } => Lane::Mutation,
        RepoCommand::PushTag { .. } => Lane::Mutation,
        RepoCommand::DeleteRemoteBranch { .. } => Lane::Mutation,
        RepoCommand::ResetTo { .. } => Lane::Mutation,
        RepoCommand::UndoCommit { .. } => Lane::Mutation,
        RepoCommand::UndoLast { .. } => Lane::Mutation,
        RepoCommand::Revert { .. } => Lane::Mutation,
        RepoCommand::CherryPick { .. } => Lane::Mutation,
        RepoCommand::DropCommit { .. } => Lane::Mutation,
        RepoCommand::DropCommitPaths { .. } => Lane::Mutation,
        RepoCommand::Reword { .. } => Lane::Mutation,
        RepoCommand::Merge { .. } => Lane::Mutation,

        // ── Stash ────────────────────────────────────────────────────────────────
        RepoCommand::StashList { .. } => Lane::Read,
        RepoCommand::StashShow { .. } => Lane::Read,
        RepoCommand::StashDiff { .. } => Lane::Read,
        RepoCommand::StashPatch { .. } => Lane::Read,
        // Reads the stash's untracked commit and stats the worktree for the files that
        // would collide with it. Bounded by the entry's own file count.
        RepoCommand::StashRenameBlockers { .. } => Lane::Read,
        RepoCommand::StashPush { .. } => Lane::Mutation,
        RepoCommand::StashApply { .. } => Lane::Mutation,
        RepoCommand::StashDrop { .. } => Lane::Mutation,
        RepoCommand::StashRenameAndApply { .. } => Lane::Mutation,
        RepoCommand::StashCreateBranch { .. } => Lane::Mutation,

        // ── Rebase and conflict resolution ───────────────────────────────────────
        RepoCommand::OperationState { .. } => Lane::Read,
        RepoCommand::RebaseState { .. } => Lane::Read,
        RepoCommand::StartRebase { .. } => Lane::Mutation,
        RepoCommand::RebaseContinue { .. } => Lane::Mutation,
        RepoCommand::RebaseSkip { .. } => Lane::Mutation,
        RepoCommand::RebaseAbort { .. } => Lane::Mutation,
        RepoCommand::MarkResolved { .. } => Lane::Mutation,
        RepoCommand::ResolveByRemoval { .. } => Lane::Mutation,
        RepoCommand::ContinueOperation { .. } => Lane::Mutation,
        RepoCommand::AbortOperation { .. } => Lane::Mutation,
        RepoCommand::ConflictContent { .. } => Lane::Read,
        RepoCommand::ConflictDetail { .. } => Lane::Read,
        RepoCommand::SaveResolution { .. } => Lane::Mutation,
        // A string substitution over the text the UI already has — no adapter, no
        // filesystem. The mutation lane would make a keystroke wait behind a fetch.
        RepoCommand::EditConflicts { .. } => Lane::Read,
        RepoCommand::AutoApplyConflicts { .. } => Lane::Read,
        // The router's own comment says it 「writes nothing」, and it still reaches the
        // write port through `merged_changes` for the conflicted set — a port-layer
        // disagreement recorded on purpose, classified as the read it is: per-path scans,
        // capped by the batch the caller sends.
        RepoCommand::ConflictScanBatch { .. } => Lane::Read,

        // ── Remotes and credentials ──────────────────────────────────────────────
        // Read-only listings that shell out to `git`. Mutation because the thing being
        // bounded is time spent in a child process whose duration is not ours: `git remote
        // -v` reads config, and the credential inventory reads the system and user scope
        // plus a helper probe. A status scan and a diff of a large file are what the four
        // read threads are for.
        RepoCommand::Remotes { .. } => Lane::Mutation,
        RepoCommand::CredentialTargets { .. } => Lane::Mutation,
        RepoCommand::AddRemote { .. } => Lane::Mutation,
        RepoCommand::RemoveRemote { .. } => Lane::Mutation,
        RepoCommand::RenameRemote { .. } => Lane::Mutation,
        RepoCommand::SetRemoteUrl { .. } => Lane::Mutation,
        RepoCommand::CredentialSave { .. } => Lane::Mutation,
        RepoCommand::CredentialForget { .. } => Lane::Mutation,

        // ── Worktrees, submodules, LFS ───────────────────────────────────────────
        // `worktrees` is `git worktree list` — reads the admin directory only. Its
        // mutating siblings go below.
        RepoCommand::Worktrees { .. } => Lane::Read,
        RepoCommand::WorktreeDirties { .. } => Lane::Read,
        RepoCommand::Submodules { .. } => Lane::Read,
        RepoCommand::WorktreeAdd { .. } => Lane::Mutation,
        RepoCommand::WorktreeRemove { .. } => Lane::Mutation,
        RepoCommand::WorktreePrune { .. } => Lane::Mutation,
        RepoCommand::SubmoduleUpdate { .. } => Lane::Mutation,
        RepoCommand::SubmoduleSync { .. } => Lane::Mutation,
        // The LFS read-only surface: `lfsStatus` and the three plans answer from a probe
        // plus tracked-path config, `installPreview` from a version check. The fetch they
        // *describe* is `lfsRun` below. Held to the read lane with the growth caveat from
        // the module doc attached to the one command that could act on it unasked — if
        // 4.8's automatic fetch ever moves inside `lfsStatus`, this arm moves too, and the
        // test below is what makes that a decision rather than a drift.
        RepoCommand::LfsStatus { .. } => Lane::Read,
        RepoCommand::LfsInstallPreview { .. } => Lane::Read,
        RepoCommand::LfsPlanFetch { .. } => Lane::Read,
        RepoCommand::LfsPlanPull { .. } => Lane::Read,
        RepoCommand::LfsPlanPush { .. } => Lane::Read,
        RepoCommand::LfsInstall { .. } => Lane::Mutation,
        RepoCommand::LfsRun { .. } => Lane::Mutation,

        // ── Network ──────────────────────────────────────────────────────────────
        RepoCommand::Fetch { .. } => Lane::Mutation,
        RepoCommand::FetchAll { .. } => Lane::Mutation,
        RepoCommand::FetchUnshallow { .. } => Lane::Mutation,
        RepoCommand::Pull { .. } => Lane::Mutation,
        RepoCommand::UpdateProject { .. } => Lane::Mutation,
        RepoCommand::Push { .. } => Lane::Mutation,
        // Not the read it is named for: `session.update_preview` prunes remote tracking
        // refs and lists remote branch tracking, so the dialog that says 「可更新」 has
        // already spent a round trip per remote. `pushPreview`, its exact counterpart,
        // resolves refs locally and is a read — the pair is the clearest statement of
        // what this table is actually sorting.
        RepoCommand::UpdatePreview { .. } => Lane::Mutation,
        // The host-key family, both doors. The probe is a real `ssh-keyscan` connect, so
        // it is a network command by the rule above even though it writes nothing. The
        // Accept is not: it is two local `ssh-keygen` calls and one append. It sits here
        // anyway because the lane is also the *long-running* pool, and these four share
        // one property that decides it — every one of them can outlive a Read lane's
        // latency promise, the probe on a filtered port waiting out its `-T` deadline,
        // the Accept behind a filesystem that is slow or locked. Putting a write to the
        // user's `~/.ssh` on the read pool would also let it queue behind a hundred
        // directory listings while a dialog sits open waiting for it.
        RepoCommand::ProbeHostKey { .. } => Lane::Mutation,
        RepoCommand::RecordHostKey { .. } => Lane::Mutation,
        RepoCommand::ProbeHostKeyUrl { .. } => Lane::Mutation,
        RepoCommand::RecordHostKeyUrl { .. } => Lane::Mutation,

        // ── Repository-level maintenance ─────────────────────────────────────────
        RepoCommand::Init { .. } => Lane::Mutation,
        RepoCommand::Clone { .. } => Lane::Mutation,
        RepoCommand::GitConsole { .. } => Lane::Mutation,
        // A whole-object-store walk. Read-only in the sense that it changes nothing, and
        // on the mutation lane anyway: 4.12.3's own failure case is a minutes-long
        // operation occupying a read thread, and this is that operation.
        RepoCommand::Fsck { .. } => Lane::Mutation,
        RepoCommand::AssessEol { .. } => Lane::Read,
        RepoCommand::ApplyEolFix { .. } => Lane::Mutation,
        RepoCommand::AssessSpace { .. } => Lane::Read,
        // A config read per layer, cached; the trust report it feeds repaints a banner.
        RepoCommand::Identity { .. } => Lane::Read,
        RepoCommand::SetIdentity { .. } => Lane::Mutation,
        RepoCommand::TrustReport { .. } => Lane::Read,
        RepoCommand::AcceptTrust { .. } => Lane::Mutation,
        RepoCommand::ApplyRepair { .. } => Lane::Mutation,
    }
}

/// `RepoCommand` as declared: every variant name, whether it carries fields and
/// whether one of them is `repo_id`, read out of `api/mod.rs` itself.
///
/// This is not a second source of truth — it is the opposite. Both tables above
/// are hand-written copies of the enum, and the only way to prove a copy is to
/// read the thing it copies. The declarations are also the only place the
/// invariants this module relies on (no `#[serde(rename)]`, no acronym-bearing
/// names, no tuple variants) can be seen at all.
#[cfg(test)]
struct Declaration {
    name: String,
    has_repo_id: bool,
}

/// The body of `RepoCommand`, sliced out of `api/mod.rs` by brace depth.
///
/// Deliberately line-shaped rather than a Rust parser: variant declarations sit
/// at one indent level, their fields at the next, and everything else in the
/// body is a comment or an attribute. A layout this walker cannot classify
/// panics instead of being skipped, so a refactor cannot quietly shrink the
/// checks below to asserting nothing.
#[cfg(test)]
fn enum_body() -> &'static str {
    const SRC: &str = include_str!("mod.rs");
    let head = SRC
        .find("pub enum RepoCommand")
        .expect("RepoCommand no longer declared in api/mod.rs");
    let open = head + SRC[head..].find('{').expect("RepoCommand has no body");
    let mut depth = 0;
    for (offset, ch) in SRC[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &SRC[open + 1..open + offset];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces in RepoCommand");
}

/// Read the variant declarations out of `api/mod.rs`.
#[cfg(test)]
fn declared_variants() -> Vec<Declaration> {
    let mut variants: Vec<Declaration> = Vec::new();
    let mut current: Option<usize> = None;
    for raw in enum_body().lines() {
        let line = raw.trim_start();
        let indent = raw.len() - line.len();
        if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        // The line closing a struct variant's field list.
        if line.starts_with('}') {
            current = None;
            continue;
        }
        if indent == 4 {
            let name_end = line
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(line.len());
            let name = &line[..name_end];
            let rest = line[name_end..].trim_start();
            if rest.starts_with('(') {
                panic!("tuple variant {name}: command_tag has no shape for it");
            } else if !rest.starts_with('{') && !rest.starts_with(',') {
                panic!("cannot classify the declaration line `{raw}`");
            }
            if !name.starts_with(char::is_uppercase) {
                panic!("variant name `{name}` does not start uppercase");
            }
            // A short field list is rustfmt's choice, not the author's: it folds
            // `Name { repo_id: String },` onto the declaration line whenever the
            // line fits. Reading that as "no fields" is the one silent miss this
            // walker can still make, and it already shipped once (`UpdatePreview`
            // logged without a repoId while its declaration carried one), so the
            // folded shape is scanned here instead of being assumed empty.
            let mut has_repo_id = false;
            let mut fields_follow = false;
            if rest.starts_with('{') {
                match (line.find('{'), line.rfind('}')) {
                    (Some(open), Some(close)) if close > open => {
                        has_repo_id = line[open + 1..close]
                            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                            .any(|word| word == "repo_id");
                    }
                    _ => fields_follow = true,
                }
            }
            variants.push(Declaration {
                name: name.to_string(),
                has_repo_id,
            });
            current = if fields_follow {
                Some(variants.len() - 1)
            } else {
                None
            };
        } else if indent > 4 {
            if let Some(index) = current {
                if line.starts_with("repo_id") {
                    variants[index].has_repo_id = true;
                }
            }
        } else {
            panic!("unexpected indent in the RepoCommand body: `{raw}`");
        }
    }
    variants
}

/// What [`declared_arms`] read off this file's three tables, one field per table.
///
/// A struct rather than a three-way tuple because the tuple was hard enough to read
/// at the call sites that a caller had to count positions to know which table it was
/// ignoring — and the three tables are read differently on purpose (the tag test
/// indexes by position, the lane test looks up by name), so a positional mistake is
/// exactly the failure this file exists to catch.
#[cfg(test)]
struct DeclaredTables {
    /// `command_tag`'s arms, in declaration order.
    tags: Vec<String>,
    /// `command_repo_id`'s arms with whether each returns `Some`.
    repos: Vec<(String, bool)>,
    /// `command_lane`'s arms with their lane, in the file's grouped order.
    lanes: Vec<(String, Lane)>,
}

/// The tags, the repo exposure and the lanes this file actually returns, read back off
/// its own arms: `=> "tag"` for the first table, `=> Some(…)` / `=> None` for the
/// second, `=> Lane::Read` / `=> Lane::Mutation` for the third. All three pair
/// `RepoCommand::Name` with their answer on one line.
///
/// Each arm is attributed to the function whose body it sits in rather than collected by
/// shape alone, because the lane table is grouped by scenario and therefore is *not* in
/// declaration order — the tag test indexes by position and the lane test looks up by
/// name, and either would silently mis-read a table it had merged with another.
#[cfg(test)]
fn declared_arms() -> DeclaredTables {
    const ME: &str = include_str!("command_tags.rs");
    let mut tags: Vec<String> = Vec::new();
    let mut repos: Vec<(String, bool)> = Vec::new();
    let mut lanes: Vec<(String, Lane)> = Vec::new();
    let mut table = Table::None;
    for line in ME.lines() {
        let trimmed = line.trim_start();
        if let Some(name) = trimmed
            .strip_prefix("pub fn ")
            .and_then(|rest| rest.split('(').next())
        {
            table = match name {
                "command_tag" => Table::Tags,
                "command_repo_id" => Table::Repos,
                "command_lane" => Table::Lanes,
                _ => Table::None,
            };
        } else if trimmed == "}" {
            table = Table::None;
        }
        let Some(rest) = trimmed.strip_prefix("RepoCommand::") else {
            continue;
        };
        let name_end = rest
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_string();
        if let Some(at) = trimmed.find("=> \"") {
            assert_eq!(
                table,
                Table::Tags,
                "a quoted arm outside command_tag: {trimmed}"
            );
            let tag = trimmed[at + 4..].trim();
            let tag = tag.trim_end_matches(',').trim_matches('"');
            tags.push(tag.to_string());
        } else if let Some(at) = trimmed.find("=> Lane::") {
            assert_eq!(
                table,
                Table::Lanes,
                "a lane arm outside command_lane: {trimmed}"
            );
            let answer = trimmed[at + 3..].trim().trim_end_matches(',');
            let lane = match answer {
                "Lane::Read" => Lane::Read,
                "Lane::Mutation" => Lane::Mutation,
                other => panic!("unrecognised lane arm `{other}`"),
            };
            lanes.push((name, lane));
        } else if let Some(at) = trimmed.find("=> ") {
            assert_eq!(
                table,
                Table::Repos,
                "a bare arm outside command_repo_id: {trimmed}"
            );
            repos.push((name, trimmed[at + 3..].trim_start().starts_with("Some(")));
        }
    }
    DeclaredTables { tags, repos, lanes }
}

/// Which of this file's three tables the walker is inside.
#[cfg(test)]
#[derive(Debug, PartialEq)]
enum Table {
    Tags,
    Repos,
    Lanes,
    None,
}

/// serde's `rename_all = "camelCase"` for every name shape `RepoCommand` uses.
/// Acronyms are deliberately unimplemented: the `is_uppercase` assertion in the
/// test that calls this fails the build the day a variant like `SshKey` is
/// added, so the gap becomes a task instead of a silently wrong log label.
#[cfg(test)]
fn wire_tag(variant: &str) -> String {
    let mut chars = variant.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The claim of this whole module, checked against the enum: one tag per
    /// variant, all distinct, each equal to the name the webview sends. A
    /// hand-written table that drifts from `RepoCommand` is worse than none,
    /// because the log would then name a command that no IPC call can match.
    #[test]
    fn tags_are_the_wire_names_of_exactly_the_declared_variants() {
        let DeclaredTables { tags, repos, lanes } = declared_arms();
        let variants = declared_variants();
        assert!(
            variants.len() > 1,
            "the declaration walker found nothing in api/mod.rs"
        );
        assert_eq!(
            tags.len(),
            variants.len(),
            "command_tag and RepoCommand do not have one arm per variant"
        );
        assert_eq!(
            repos.len(),
            variants.len(),
            "command_repo_id and RepoCommand do not have one arm per variant"
        );
        assert_eq!(
            lanes.len(),
            variants.len(),
            "command_lane and RepoCommand do not have one arm per variant"
        );
        let unique: HashSet<&str> = tags.iter().map(String::as_str).collect();
        assert_eq!(
            tags.len(),
            unique.len(),
            "two commands would log the same tag, so a log line stops identifying them"
        );
        for (variant, name) in variants.iter().map(|d| d.name.as_str()).enumerate() {
            let want = wire_tag(name);
            // `wire_tag` lowercases only the first letter, which is serde's
            // `camelCase` rule as long as no name starts with an acronym run
            // (`LfsStatus` is fine, `LFSStatus` would not be). `rename_all` is
            // fixed on the enum, so an acronym variant would silently disagree
            // with the tag serde produces; the assertion turns that into a
            // build failure on the day one appears.
            let chars: Vec<char> = name.chars().collect();
            assert!(
                chars.len() < 2 || !(chars[0].is_uppercase() && chars[1].is_uppercase()),
                "variant {name} starts with an acronym run: wire_tag would not match serde's camelCase"
            );
            assert!(
                unique.contains(want.as_str()),
                "variant {name} must log as {want}, the tag serde puts on the wire"
            );
            let tag = &tags[variant];
            assert!(
                !tag.is_empty() && !tag.contains('_') && !tag.contains(' '),
                "tag {tag} is not a wire tag"
            );
        }
    }

    /// The second thing the compiler cannot see: a command that grows a
    /// `repo_id` field keeps compiling while its log line silently loses the
    /// repository the user was looking at.
    #[test]
    fn repo_exposure_follows_the_declaration() {
        let DeclaredTables { repos, .. } = declared_arms();
        let by_name: HashSet<&str> = repos
            .iter()
            .filter(|(_, some)| *some)
            .map(|(name, _)| name.as_str())
            .collect();
        for declaration in declared_variants() {
            let exposes = by_name.contains(declaration.name.as_str());
            assert_eq!(
                exposes, declaration.has_repo_id,
                "{} carries repo_id in the enum but command_repo_id says otherwise",
                declaration.name
            );
        }
    }

    /// The lane table held to its own rule, by name rather than by position (it is
    /// grouped by scenario, so position would test the grouping rather than the rule).
    ///
    /// The pinned pairs are the interesting part. Each is two commands a reader would
    /// classify the same way and that the rule pulls apart, so a row that silently
    /// contradicts the module doc — the kind of edit that keeps the shape assertion green
    /// — has to break one of these first. They are not a survey of the table; they are the
    /// table's load-bearing distinctions, each verified against the session method it
    /// names.
    #[test]
    fn lanes_follow_the_duration_and_mutability_rule() {
        let DeclaredTables { lanes, .. } = declared_arms();
        let lane_of = |name: &str| {
            lanes
                .iter()
                .find(|(variant, _)| variant == name)
                .unwrap_or_else(|| panic!("command_lane has no arm for {name}"))
                .1
        };

        // A "preview" is not a lane. `updatePreview` prunes remote tracking refs over the
        // network; `pushPreview` resolves refs locally.
        assert_eq!(lane_of("UpdatePreview"), Lane::Mutation);
        assert_eq!(lane_of("PushPreview"), Lane::Read);
        // A preview that is `git apply --check` really is a read, and its action is not.
        assert_eq!(lane_of("PreviewPatch"), Lane::Read);
        assert_eq!(lane_of("ApplyPatch"), Lane::Mutation);
        // Listing a worktree reads the admin directory; changing one does not.
        assert_eq!(lane_of("Worktrees"), Lane::Read);
        assert_eq!(lane_of("WorktreeAdd"), Lane::Mutation);
        // Read-only does not mean short: a whole-object-store walk is the minutes-long
        // operation 4.12.3 keeps off the read threads.
        assert_eq!(lane_of("Fsck"), Lane::Mutation);
        // Every LFS step that describes work is a read; the one that performs it is not.
        for plan in ["LfsPlanFetch", "LfsPlanPull", "LfsPlanPush"] {
            assert_eq!(lane_of(plan), Lane::Read, "{plan} decides, it does not run");
        }
        assert_eq!(lane_of("LfsRun"), Lane::Mutation);
        // A keystroke must not queue behind a fetch.
        assert_eq!(lane_of("EditConflicts"), Lane::Read);
        assert_eq!(lane_of("AutoApplyConflicts"), Lane::Read);
        // The two commands that reach the write port while repainting the change tree.
        assert_eq!(lane_of("RefreshStatus"), Lane::Read);
        assert_eq!(lane_of("ConflictScanBatch"), Lane::Read);

        let reads = lanes.iter().filter(|(_, lane)| *lane == Lane::Read).count();
        assert!(
            reads > 1 && reads < lanes.len(),
            "one lane unused would make the table a constant: {reads} of {}",
            lanes.len()
        );
    }

    /// The one drift no arm can catch: a rename changes the wire name without
    /// touching either table. Field-level `default` and `skip_serializing_if`
    /// are everywhere in this enum and do not affect the tag, so the rule is
    /// specifically "no serde option inside the body renames anything".
    #[test]
    fn no_variant_renames_itself_away_from_its_tag() {
        let body = enum_body();
        // Byte indices throughout: the attribute punctuation this walks over is
        // ASCII, and `mod.rs` is full of multi-byte prose, so char indices and
        // byte offsets are not interchangeable here.
        let bytes = body.as_bytes();
        let mut from = 0;
        while let Some(found) = body[from..].find("#[serde(") {
            let start = from + found + "#[serde(".len();
            // Scan to the matching paren, stepping over string literals: their
            // contents are values (`"Option::is_none"`), not options.
            let mut depth = 1;
            let mut at = start;
            let mut escaped = false;
            let mut in_string = false;
            while at < bytes.len() {
                let ch = bytes[at];
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if ch == b'\\' {
                        escaped = true;
                    } else if ch == b'"' {
                        in_string = false;
                    }
                } else if ch == b'"' {
                    in_string = true;
                } else if ch == b'(' {
                    depth += 1;
                } else if ch == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                at += 1;
            }
            assert_eq!(depth, 0, "unbalanced serde attribute in RepoCommand");
            let options = &body[start..at];
            for option in options.split(',') {
                let key = option.split('=').next().unwrap_or("").trim();
                assert!(
                    key.is_empty() || key == "default" || key == "skip_serializing_if",
                    "RepoCommand carries `{key}`, which changes or renames a wire field command_tag does not know about: {options}"
                );
            }
            from = at + 1;
        }
    }

    /// Cross-check the source walker against two real calls, so a walker bug
    /// cannot pass the tests above by reading the enum wrong in both directions.
    #[test]
    fn walker_agrees_with_the_functions() {
        assert_eq!(command_tag(&RepoCommand::TabsStatus), "tabsStatus");
        assert_eq!(command_tag(&RepoCommand::JobTrace { id: 7 }), "jobTrace");
        assert_eq!(command_repo_id(&RepoCommand::TabsStatus), None);
        assert_eq!(
            command_repo_id(&RepoCommand::Close {
                repo_id: "D:/x/y".into()
            }),
            Some("D:/x/y")
        );
    }
}
