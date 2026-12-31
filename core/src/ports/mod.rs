use crate::domain::change::{Change, ChangeCountRow, ChangeKind, Stage};
use crate::domain::commit::{CommitRequest, Signature};
use crate::domain::divergence::Divergence;
use crate::domain::eol::EolAttributes;
use crate::domain::errorscan::Recovery;
use crate::domain::history_order::HistoryWalk;
use crate::domain::ids::{Oid, RepoPath};
use crate::domain::ignore::{IgnoreAddress, IgnoreFileContent, IgnoreTarget, RulePattern};
use crate::domain::ignored::IgnoredListing;
use crate::domain::logwalk::{CommitMeta, PathTouchReport};
use crate::domain::patch::{IndexMode, PatchPreview};
use crate::domain::remote::RemoteConfig;
use crate::domain::repair::ConfigRepair;
use crate::domain::restore::RestoreRequest;
use crate::domain::rollback::RollbackRequest;
use crate::domain::stash::{StashEntry, StashPushRequest};
use crate::domain::state::GitOpFlags;
use crate::domain::submodule::SubmoduleView;
use crate::domain::sync::{FetchOutcome, PullOptions};
use crate::domain::update::BranchTrackRow;
use crate::domain::worktree::{WorktreeDirtiness, WorktreeEntry};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Stable error code + i18n key (DESIGN.md 2.10.4). Raw git stderr is never the
/// primary message; it goes into `context` for the "show details" affordance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitError {
    pub code: &'static str,
    pub message_key: &'static str,
    pub context: Option<String>,
    /// Remote a network failure came from, when the failing spawn targeted one.
    ///
    /// Carried as a separate field rather than folded into `context` because the
    /// login dialog has to name the account it is asking about (2.10.4 "重新输入
    /// 凭据"), and "fetch every remote" now runs one spawn per remote — a message
    /// key plus free-form stderr would make the UI re-parse a remote name out of a
    /// localized string. Never a URL: the URL may embed a token (4.10).
    pub remote: Option<String>,
    /// The button the failure dialog may offer (DESIGN.md 2.10.4 「可执行动作」).
    ///
    /// Three states, and the difference between the last two is the whole point:
    /// - `None` — nothing in the failure was *recognised*, so the dialog shows the
    ///   localized "unexpected failure" line plus the raw detail and invents no
    ///   action ([`crate::domain::errorscan::Diagnosis::Unknown`]);
    /// - `Some(Recovery::NoSafeAction)` — recognised, and the honest answer is that
    ///   no single click fixes it (a held `index.lock`, a read-only `.git/objects`);
    /// - `Some(_)` — recognised *with* an action.
    ///
    /// Carried as the domain enum rather than a serialised shape: `ports` is below
    /// `api`, so the wire mirror lives in [`crate::api::RecoveryDto`] and every lane
    /// that builds a [`GitError`] — including the gix/git2 lanes, which have no
    /// stderr to classify — can leave this `None` without naming a DTO.
    pub recovery: Option<Recovery>,
    /// The obstacle git named when it refused to restore a stash entry's untracked half.
    ///
    /// A structured field rather than text in [`Self::context`] because the refusal this
    /// describes is **partial**, and the remedy differs per shape: `.tmp/r82b-mixed.log`
    /// H1/J1/I1 measured that an entry carrying a tracked half leaves that half applied
    /// while the untracked half is refused, and `.tmp/r82d-sequence.log` R/S measured that
    /// the 「改名」 exit unblocks the retry only when the landed half is cleared first.
    /// A caller cannot compose that sentence out of git's stderr without re-parsing it,
    /// which is the thing 2.10.4 forbids (raw stderr is the "show details" half, never the
    /// primary message). Only a failed `stash apply`/`pop` sets it, so every other failure
    /// keeps `None` and no lane has to clear it.
    ///
    /// Carried as the domain enum rather than a wire shape: `ports` is below `api`, and the
    /// `recovery` field above set that precedent for the same reason.
    pub restore_collision: Option<crate::domain::stash::StashRestoreCollision>,
}

/// This type is named in `clippy.toml`'s `large-error-ignored`, and that exemption is
/// only defensible while the type really is over the threshold the lint applies — an
/// exemption for a type that has since fit in a register pair is dead weight that would
/// also hide any future regrowth. Pinned against clippy's *documented default* (128,
/// see the comment in `clippy.toml`) instead of a hand-measured size, so the check
/// stays true across platforms and field edits; it fails the build at the moment the
/// exemption goes stale. `ApiError` carries the same pin for the same reason.
const _: () = assert!(
    core::mem::size_of::<GitError>() > 128,
    "GitError now fits clippy's default large-error-threshold; remove it from \
     large-error-ignored in clippy.toml"
);

impl GitError {
    pub const fn new(code: &'static str, message_key: &'static str) -> Self {
        Self {
            code,
            message_key,
            context: None,
            remote: None,
            recovery: None,
            restore_collision: None,
        }
    }

    pub fn with_context(mut self, context: impl Into<String>) -> Self {
        self.context = Some(context.into());
        self
    }

    /// Attaches the recovery descriptor of a recognised diagnosis.
    pub fn with_recovery(mut self, recovery: Recovery) -> Self {
        self.recovery = Some(recovery);
        self
    }

    /// Pins a network error to the remote it failed against.
    pub fn with_remote(mut self, remote: impl Into<String>) -> Self {
        self.remote = Some(remote.into());
        self
    }

    /// Attaches the obstacle git named for a refused stash-restore of the untracked half.
    pub fn with_restore_collision(
        mut self,
        collision: crate::domain::stash::StashRestoreCollision,
    ) -> Self {
        self.restore_collision = Some(collision);
        self
    }

    pub fn not_a_repository(path: &Path) -> Self {
        Self::new(E_NOT_A_REPOSITORY, "error.not_a_repository")
            .with_context(path.display().to_string())
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(E_NOT_FOUND, "error.not_found").with_context(message)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new(E_IO, "error.io").with_context(message)
    }

    pub fn invalid_path(message: impl Into<String>) -> Self {
        Self::new(E_INVALID_PATH, "error.invalid_path").with_context(message)
    }

    pub fn not_implemented(what: &'static str) -> Self {
        Self::new(E_NOT_IMPLEMENTED, "error.not_implemented").with_context(what)
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message_key, self.code)?;
        if let Some(remote) = &self.remote {
            // Remote *name*, never its URL: a name is what the user configured and
            // a URL may carry a token (4.10).
            write!(f, " [{remote}]")?;
        }
        if let Some(context) = &self.context {
            write!(f, ": {context}")?;
        }
        Ok(())
    }
}

impl std::error::Error for GitError {}

// ---- System-git diagnosis codes (domain/errorscan.rs, DESIGN.md 2.10.4) ----
//
// One constant per code `Diagnosis::error_code` can return: value byte-identical
// to the string the classifier emits, doc comment naming the `Diagnosis` variant
// that produces it, so the trace from a code back to the classifier rule is one
// grep long and no new code ever re-mints the literal. Codes an adapter also
// produces (the sync lane's per-command `E_*_AUTH`/`E_*_NETWORK` lane and the
// git2 lane) are marked as shared: the classifier complements that lane rather
// than re-deciding it (see the `errorscan` module docs), so both producers are
// legitimate and the const is the declaration of record.

/// `Diagnosis::Success`: not an error — the stable sentinel so callers can map
/// every diagnosis to a code without a special case.
pub const E_OK: &str = "E_OK";

/// `Diagnosis::NotARepository` (measured: corpus `not_a_repo`). Shared with
/// [`GitError::not_a_repository`] above, which has minted this code since M1.
pub const E_NOT_A_REPOSITORY: &str = "E_NOT_A_REPOSITORY";

/// `Diagnosis::IdentityMissing` (measured: corpus `identity_unknown`). The git2
/// lane (`adapters/git2.rs`) mints this code for the same meaning.
pub const E_AUTHOR_IDENTITY: &str = "E_AUTHOR_IDENTITY";

/// `Diagnosis::IndexLock` (measured: corpus `index_lock`, `index_lock_commit`).
/// Shared with the git2 lane's `index_error` mapping (`adapters/git2.rs`).
pub const E_INDEX_LOCK: &str = "E_INDEX_LOCK";

/// `Diagnosis::RefLock` (measured: corpus `ref_lock`). Distinct from
/// [`E_INDEX_LOCK`]: a held `*.lock` ref file, not the index.
pub const E_REF_LOCK: &str = "E_REF_LOCK";

/// `Diagnosis::UnmergedFiles` (measured: corpus `merge_head_exists`,
/// `merge_in_progress_add`, `checkout_blocked_local`).
pub const E_UNMERGED_FILES: &str = "E_UNMERGED_FILES";

/// `Diagnosis::MergeStoppedOnConflict` (measured: corpus `merge_conflict`,
/// `s3_merge_conflict`) — the conflict stop reported through the exit code plus
/// the stdout report, with empty stderr.
pub const E_MERGE_CONFLICT: &str = "E_MERGE_CONFLICT";

/// `Diagnosis::RebaseStoppedOnConflict` (measured: corpus
/// `rebase_start_conflict`, `s3_rebase_stop`; corpus5 `s2_cpick_stop` — a
/// cherry-pick stop prints the same `could not apply <sha>…` opener, so the two
/// verbs share this code and git's own sentence, while the differing
/// `--continue` hints ride in the dialog's raw context). Distinct from
/// [`E_MERGE_CONFLICT`] because the follow-up instructions differ
/// (`rebase --continue` versus commit-the-merge), even though both open the same
/// conflict view.
pub const E_REBASE_CONFLICT: &str = "E_REBASE_CONFLICT";

/// `Diagnosis::RevertStoppedOnConflict` (measured: corpus5 `s2_revert_stop`) —
/// `error: could not revert <sha>…`, git's own different opener, which is why
/// revert does not share [`E_REBASE_CONFLICT`] the way cherry-pick does: the
/// corpus forces the split, and a revert stop needs the revert sequencer's
/// continue/abort. Opens the same conflict view.
pub const E_REVERT_CONFLICT: &str = "E_REVERT_CONFLICT";

/// `Diagnosis::OperationInProgress` (measured: corpus `rebase_prog_rebase_again`,
/// `rebase_clean_rebase_again`, `rebase_prog_switch`; corpus5
/// `s2_cpick_switch_main`, `s2_revert_switch_side` — all three sequencer verbs
/// measured) — a sequencer is mid-flight
/// and refuses the new command. DESIGN.md 2.10.4 「操作进行中 → 继续·中止」.
pub const E_OPERATION_IN_PROGRESS: &str = "E_OPERATION_IN_PROGRESS";

/// `Diagnosis::DetachedHead` (measured: corpus `merge_prog_pull`,
/// `rebase_clean_pull`, `s4_detach_pull`). A normal repository state
/// (DESIGN.md 2.10.1), not a fault: the code marks "this command needs a branch
/// name", so the UI never renders it as a failure.
pub const E_DETACHED_HEAD: &str = "E_DETACHED_HEAD";

/// `Diagnosis::NothingToCommit` (measured: corpus `s3_nothing_to_commit`,
/// `s4_commit_unstaged`). Also a normal outcome, not a fault — the commit button
/// pressed with nothing staged.
pub const E_NOTHING_TO_COMMIT: &str = "E_NOTHING_TO_COMMIT";

/// `Diagnosis::NothingToAmend` (measured: corpus5 `s5_amend_unborn` —
/// `fatal: You have nothing to amend.` on an unborn HEAD; the two sibling amend
/// scenarios `s5_amend_nothing_staged`/`s5_amend_clean` exit 0). Shared with the
/// git2 lane, which mints this code from its pre-flight check
/// (`adapters/git2.rs`): one meaning — there is no commit to amend — so the CLI
/// net reuses the code instead of minting a second one.
pub const E_AMEND_NO_HEAD: &str = "E_AMEND_NO_HEAD";

/// `Diagnosis::CheckoutBlocked` (measured: corpus `checkout_overwrite`,
/// `s4_pull_local_blocked`, `s4_rebase_unstaged`, `s4_rebase_index_dirty`,
/// `merge_prog_rebase`) — the user's own uncommitted changes block the operation,
/// under the checkout, merge or rebase verb. The race the checkout pre-check
/// (`domain::checkout`) could not see.
pub const E_CHECKOUT_BLOCKED: &str = "E_CHECKOUT_BLOCKED";

/// `Diagnosis::UntrackedBlocked` (measured: corpus `s3_untracked_checkout` rc 1,
/// `s3_untracked_merge` rc 2). Separate from [`E_CHECKOUT_BLOCKED`] because the
/// only honest recovery deletes a file that exists nowhere else, which the dialog
/// must confirm before acting.
pub const E_UNTRACKED_BLOCKED: &str = "E_UNTRACKED_BLOCKED";

/// `Diagnosis::BranchCheckedOut` (measured: corpus5 `s5_worktree_checkout`,
/// `s5_worktree_switch` — `fatal: '…' is already used by worktree at '…'`).
/// Shared with the git2 lane (`adapters/git2.rs` mints it for
/// "branch in use" from its own checks) — the state is identical whatever lane
/// proved it. Distinct from [`E_CHECKOUT_BLOCKED`] (nothing is dirty to stash)
/// and from the worktree lane's [`E_WORKTREE_BRANCH_IN_USE`], which names the same
/// fact inside `git worktree …` output before this classifier runs.
pub const E_BRANCH_CHECKED_OUT: &str = "E_BRANCH_CHECKED_OUT";

// --------------------------------------------------------------------------------
// Worktree-lane codes (`domain/worktree.rs::classify_worktree_error`)
//
// These are *not* `Diagnosis` arms, and that is deliberate: the classifier reads
// the stderr of one specific child process (`git worktree …`), so its states are
// narrower than the command-neutral taxonomy — "a locked worktree cannot be
// removed" has no meaning outside that command. They are declared here anyway,
// beside the diagnosis codes, because the wire taxonomy must have exactly one
// home: a code that exists only as a literal in the module that mints it cannot be
// checked against the locales, the task centre's grouping, or the UI's switches.
//
// Marker text for each was measured on git 2.56 in this workspace (see the
// classifier's doc and its `classify_matches_measured_markers` test); the codes are
// stable API, so a git reword changes a marker, never a code.
// --------------------------------------------------------------------------------

/// `worktree.dirty` — removal refused because the worktree holds work. Its own
/// code because the fix is "commit, stash or force", which no other worktree
/// refusal asks for.
pub const E_WORKTREE_DIRTY: &str = "E_WORKTREE_DIRTY";

/// `worktree.locked` / `worktree.already_locked` — a locked worktree cannot be
/// removed, and re-locking an already-locked one is a separate refusal. One code
/// because both are answered by `git worktree unlock`; the message keys differ
/// because the sentences do.
pub const E_WORKTREE_LOCKED: &str = "E_WORKTREE_LOCKED";

/// `worktree.not_locked` — unlock/prune requested on an unlocked worktree.
pub const E_WORKTREE_NOT_LOCKED: &str = "E_WORKTREE_NOT_LOCKED";

/// `worktree.branch_in_use` — the branch is checked out in another worktree. Same
/// fact as [`E_BRANCH_CHECKED_OUT`], seen inside `git worktree …` output.
pub const E_WORKTREE_BRANCH_IN_USE: &str = "E_WORKTREE_BRANCH_IN_USE";

/// `worktree.already_registered` — the path is already a registered worktree.
pub const E_WORKTREE_EXISTS: &str = "E_WORKTREE_EXISTS";

/// `worktree.not_a_worktree` — the path is not a working tree (`remove`/`lock` on
/// an unknown path). Not [`E_NOT_A_REPOSITORY`]: the repository is fine, the
/// argument passed to `git worktree …` is not one of its worktrees.
pub const E_WORKTREE_MISSING: &str = "E_WORKTREE_MISSING";

/// `worktree.branch_exists` — the new branch name is taken, including the nested
/// directory/file ref collision. Its own code rather than a share of
/// [`E_WORKTREE_PATH_EXISTS`] because the dialog answers a branch collision by
/// offering the existing branch, not the existing folder.
pub const E_WORKTREE_BRANCH_EXISTS: &str = "E_WORKTREE_BRANCH_EXISTS";

/// `worktree.path_exists` — the target directory already exists and is not
/// registered.
pub const E_WORKTREE_PATH_EXISTS: &str = "E_WORKTREE_PATH_EXISTS";

/// `worktree.path_rejected` — git refused the path as an option (`unknown switch`).
/// [`validate_worktree_path`] is meant to close this hole; the arm stays as defence
/// in depth so an unpredicted marker still yields an actionable message.
pub const E_WORKTREE_PATH_REJECTED: &str = "E_WORKTREE_PATH_REJECTED";

/// The worktree path was rejected before a child process ran
/// (`WorktreeRequestError::Location`, `session.rs`). Client-side validation, so no
/// stderr was involved — which is why it is not the same code as
/// [`E_WORKTREE_PATH_REJECTED`].
pub const E_WORKTREE_PATH_INVALID: &str = "E_WORKTREE_PATH_INVALID";

/// A ref name could not be parsed or created. The command-neutral ref-state answer,
/// minted by both lanes (`adapters/cli.rs`, `adapters/git2.rs`) and by the
/// worktree request validator.
pub const E_INVALID_REF: &str = "E_INVALID_REF";

/// `Diagnosis::HostKeyUnverified` (measured: corpus `ssh_unknown_host_strict`,
/// `ssh_changed_host_key`) — the fingerprint must be shown, never auto-accepted.
pub const E_HOST_KEY_UNVERIFIED: &str = "E_HOST_KEY_UNVERIFIED";

/// `Diagnosis::SshKeyRejected` (measured: corpus
/// `ssh_accept_new_publickey_denied`) — `Permission denied (publickey)`.
/// Deliberately its own code rather than a share of [`E_TRANSPORT_FAILED`] or
/// [`E_WRITE_BLOCKED`]: the text contains the filesystem-permission wording, and
/// telling a user to fix their ACLs when their key is wrong wastes their whole
/// debugging session.
pub const E_SSH_KEY_REJECTED: &str = "E_SSH_KEY_REJECTED";

/// `Diagnosis::CredentialRejected` (measured: corpus5 `s1_https401_authfail`,
/// `s1_http401_authfail`, `s1_fetch401_authfail`, `s1_https401_noprompt`,
/// `s1_https401_notty`) — the HTTPS exchange reached the server and died at the
/// credential step (`Authentication failed for '…'` / `could not read Username
/// for '…'`). The sync lane's per-command auth codes stay shared territory: the
/// adapter's `AUTH_MARKERS` still mint `E_PUSH_AUTH`/`E_FETCH_AUTH`/… for
/// push/fetch/pull/clone before this classifier runs; this code is the
/// command-neutral state answer for every other command (see the `errorscan`
/// module docs). Distinct from [`E_SSH_KEY_REJECTED`] (different credential
/// surface) and from [`E_TRANSPORT_FAILED`] — measured contrast corpus5
/// `s1_https403_authfail`, where an HTTP-level refusal never prints the
/// credential wording.
pub const E_CREDENTIAL_REJECTED: &str = "E_CREDENTIAL_REJECTED";

/// `Diagnosis::CredentialHelperFailed` (measured: `.tmp/helperprobe169`, git
/// 2.56.0.windows.2, `LC_ALL=C`, `GIT_TERMINAL_PROMPT=0`) — Git could not run the
/// configured credential helper, so no credential was sent. The blocks close
/// with `fatal: could not read Username for '…': terminal prompts disabled`,
/// which is also the refused-credential wording, but the lines above name the
/// helper: `git: 'credential-…' is not a git command`, a shell-slice
/// `get: line 1: … command not found`, `warning: invalid credential line: …`, or
/// the MSYS runtime dying before the helper starts (`*** fatal error -
/// NtCreateDirectoryObject(…)`). The credential-step wording is also required:
/// at low integrity (this repo directory once carried a Low label) MSYS's sh.exe
/// dies the same way for any spawn, including git's own `sh.exe` starting a
/// local `git-receive-pack`, and that block (`Could not read from remote
/// repository`) stays `E_PUSH_FAILED`. Distinct from [`E_CREDENTIAL_REJECTED`]: the
/// login dialog that code opens saves through the same helper chain, so it can
/// neither explain nor fix a helper that will not run. Shared with
/// `adapters/cli.rs`, which mints this code from the four sync classifiers
/// ahead of `AUTH_MARKERS`.
pub const E_CREDENTIAL_HELPER_FAILED: &str = "E_CREDENTIAL_HELPER_FAILED";

/// `Diagnosis::ObjectCorrupt` (measured: corpus `corrupt_loose_*`,
/// `corrupt_pack_*`, across rc 1/3/19/128). Distinct from [`E_INVALID_OBJECT`]:
/// there the name was wrong, here the object store is damaged.
pub const E_OBJECT_CORRUPT: &str = "E_OBJECT_CORRUPT";

/// `Diagnosis::WriteBlocked` (measured: corpus `perm_ro_dir_create_denied`
/// rc 255, `perm_objects_add`, `perm_objects_commit`, `perm_init_chdir_denied`,
/// `writefail_enoent_drive`; corpus5 `s4_busy_index_add`/`s4_busy_index_commit`/
/// `s4_busy_index_status` rc 128 and `s4_busy_file_restore` rc 255 — the
/// file-busy sibling 「文件被占用」 is measured now: a held index prints
/// `index file open failed: Permission denied` and a held file blocks unlink with
/// `unable to unlink old '…': Invalid argument`; the platform never prints
/// `device or resource busy` for it, so that strerror is a documented negative,
/// not a marker). DESIGN.md 2.10.4 「文件被占用·无权限」.
pub const E_WRITE_BLOCKED: &str = "E_WRITE_BLOCKED";

/// `Diagnosis::DiskFull` — marker **and** scenario both measured: the string is
/// `strerror(ENOSPC)` relayed by git (an ABI constant, not git wording), and a
/// real full volume reproduces it in every write lane tried
/// (`.tmp/diskspace-agent/out.log` B2). Kept because running out of space
/// mid-write is the one failure that silently leaves a half-written repository.
pub const E_DISK_FULL: &str = "E_DISK_FULL";

/// `Diagnosis::UnsafeOwnership` (measured: corpus `dubious_ownership`) —
/// DESIGN.md 2.10.4 「仓库属主不安全 → 信任此仓库」.
pub const E_UNSAFE_OWNERSHIP: &str = "E_UNSAFE_OWNERSHIP";

/// `Diagnosis::LfsUnavailable` (measured: corpus `lfs_missing_binary_add2`,
/// `lfs_missing_binary_checkout`, `lfs_filter_spawn_fail`,
/// `lfs_smudge_download_fail`, `lfs_pull_fail` rc 2, `lfs_unknown_command` rc
/// 127). DESIGN.md 2.10.4 「LFS 不可用 → 安装 LFS·以指针展示」.
pub const E_LFS_UNAVAILABLE: &str = "E_LFS_UNAVAILABLE";

/// `Diagnosis::LongPathsWarning` and `Diagnosis::LongPathsBlocked` (measured:
/// corpus `longpaths_status`, `longpaths_add`). One code, two message keys: the
/// arms share the `core.longpaths` fix but the partial-listing warning and the
/// hard abort are different sentences.
pub const E_LONG_PATHS: &str = "E_LONG_PATHS";

/// `Diagnosis::PathspecNoMatch` (measured: corpus `permission_denied`, which
/// captured a pathspec miss — see the variant doc for the mismatch).
pub const E_PATHSPEC_NO_MATCH: &str = "E_PATHSPEC_NO_MATCH";

/// `Diagnosis::UnknownRevision` (measured: corpus `unknown_revision`,
/// `bad_revision_log`).
pub const E_UNKNOWN_REVISION: &str = "E_UNKNOWN_REVISION";

/// `Diagnosis::UpstreamInvalid` (measured: corpus `rebase_in_progress`, which
/// captured an invalid-upstream refusal — see the variant doc).
pub const E_INVALID_UPSTREAM: &str = "E_INVALID_UPSTREAM";

/// `Diagnosis::InvalidObject` (measured: corpus `corrupt_object_cat`, which
/// captured name-resolution failure, not corruption — see the variant doc).
pub const E_INVALID_OBJECT: &str = "E_INVALID_OBJECT";

/// `Diagnosis::UnshallowRedundant` (measured: corpus `shallow_fetch_deepen`).
pub const E_UNSHALLOW_REDUNDANT: &str = "E_UNSHALLOW_REDUNDANT";

/// `Diagnosis::GpgSignFailed` (measured: corpus `gpg_missing`).
pub const E_GPG_FAILED: &str = "E_GPG_FAILED";

/// `Diagnosis::PorcelainUnsupported` (measured: corpus `am_bogus`): the output
/// format floor the adapter pre-checks (`MIN_GIT_MAJOR`/`MIN_GIT_MINOR`) slipped.
pub const E_UNSUPPORTED_PORCELAIN: &str = "E_UNSUPPORTED_PORCELAIN";

/// `Diagnosis::PushNonFastForward` (measured: corpus `non_fast_forward`,
/// `push_rejected_fetch_first`). Shared with the sync lane's rejection mapping
/// (`adapters/cli.rs`).
pub const E_PUSH_REJECTED: &str = "E_PUSH_REJECTED";

/// `Diagnosis::PushHookDeclined` (measured: corpus `remote_hook_declined`): a
/// server-side rule, which no local retry can change.
pub const E_PUSH_HOOK_DECLINED: &str = "E_PUSH_HOOK_DECLINED";

/// `Diagnosis::PushShallowRejected` (measured: `.tmp/shallowprobe3.sh`): the
/// remote refused a shallow clone's history. The one failure whose remedy is a
/// fetch that completes the history, hence
/// [`crate::domain::errorscan::Recovery::FetchUnshallow`].
pub const E_PUSH_SHALLOW_REJECTED: &str = "E_PUSH_SHALLOW_REJECTED";

/// `Diagnosis::PushRemoteCheckedOut` (measured: `.tmp/shallowprobe4.sh` setup):
/// the push target is a non-bare repository sitting on the branch being pushed,
/// so its `receive.denyCurrentBranch` default refused. Distinct from
/// [`E_PUSH_HOOK_DECLINED`] because the fix is local knowledge ("that folder is
/// the remote, and it is checked out"), not a server rule.
pub const E_PUSH_REMOTE_CHECKED_OUT: &str = "E_PUSH_REMOTE_CHECKED_OUT";

/// `Diagnosis::NoPushDestination` (measured: corpus `no_upstream`).
pub const E_NO_PUSH_DESTINATION: &str = "E_NO_PUSH_DESTINATION";

/// `Diagnosis::TransportFailure` (measured: corpus `auth_no_prompt`,
/// `ssh_strict`; corpus5 `s1_tls_selfsigned`, `s1_fetch_invalid`, and
/// `s1_https403_authfail` — an HTTP 403 reaches this arm through
/// `unable to access`, and the corpus shows a 403 never prints the credential
/// wording that would make it [`E_CREDENTIAL_REJECTED`]). Deliberately not split
/// into auth/network: the adapter's
/// sync-lane markers own that decision (see the `errorscan` module docs).
pub const E_TRANSPORT_FAILED: &str = "E_TRANSPORT_FAILED";

/// `Diagnosis::Crashed` (measured: corpus `lfs_missing`): the child died on a
/// signal (rc 139, empty stderr), not a git diagnosis.
pub const E_GIT_CRASHED: &str = "E_GIT_CRASHED";

/// `Diagnosis::Unknown { .. }`: the honest default, carrying the clipped raw
/// stderr. Shared with `adapters/cli.rs`, which returns it as the generic
/// git-failure code.
pub const E_GIT_FAILED: &str = "E_GIT_FAILED";

/// [`GitRead::read_blob_at`] refused a blob that exists: it exceeds
/// [`BLOB_READ_LIMIT`]. Minted by the session, not by a git diagnosis — the lane
/// answered `BlobBytes::TooLarge` successfully, and only the caller knows whether
/// the refusal is fatal (diff view: tell the user) or ignorable (patch export: the
/// file simply is not in the patch). Distinct from [`E_GIT_FAILED`] because that
/// code means "the question could not be asked"; here the question was asked and
/// the honest answer was "too big", which the UI renders with its own sentence.
pub const E_BLOB_TOO_LARGE: &str = "E_BLOB_TOO_LARGE";

/// Any failure of the config *files* themselves: unreadable, unwritable, lock
/// contention, or no resolvable HOME for a global write.
///
/// Published here rather than left as the literal that `adapters/git2.rs` used to
/// repeat at eight call sites, because the recovery lane now writes config too and
/// both lanes must fail with one code — otherwise the UI learns two spellings for
/// the same user-facing problem ("this program could not touch your git config")
/// and the mirror tests stop being able to prove the code list is complete.
/// Deliberately *not* a `Diagnosis` arm: no git stderr produces it, the adapter
/// mints it from an `std::io`/libgit2 error it observed directly.
pub const E_CONFIG_FAILED: &str = "E_CONFIG_FAILED";

/// The recovery lane refused a config write *by design*: the pair is not on the
/// allowlist in [`crate::domain::repair`], or the value it would have written was
/// rejected (see [`crate::domain::repair::safe_directory_entry`]).
///
/// A separate code from [`E_CONFIG_FAILED`] because the two need different
/// sentences: here nothing broke — the request itself was outside what this
/// program will do to a user's config, and the honest answer is the manual steps
/// (DESIGN.md 2.10.4). Folding them together would tell a user their git config is
/// broken when a renderer asked for a setting we refuse to write.
pub const E_CONFIG_UNSAFE: &str = "E_CONFIG_UNSAFE";

/// The session's sync lane cannot perform a repair, so no repair is possible at all.
///
/// Every session is built with a sync lane — the router requires the factory — so this
/// is not "a repository we chose not to operate on". It is the [`GitError::not_implemented`]
/// that a lane answers these three methods with when it does not implement them, which
/// today means the libgit2 lane: the repair writes and `fsck` are deliberately CLI-only,
/// because the config write has to reproduce git's own `--null`/`--get-all` semantics
/// (see [`crate::adapters::cli`]) and the scan has to be killable mid-run. Minting a
/// dedicated code instead of leaking `not_implemented` is what lets the dialog name the
/// missing capability rather than show a generic internal-error string (DESIGN.md 2.10.4).
pub const E_REPAIR_UNAVAILABLE: &str = "E_REPAIR_UNAVAILABLE";

/// The host-key dialog was opened for a remote whose resolved URL is not ssh.
///
/// Minted by [`crate::adapters::cli::CliSync::probe_host_key`] when
/// `resolve_remote_url` hands `domain::hostkey::parse_ssh_remote` a URL that
/// parses to no ssh endpoint (plain `https://`, `file://`, …). The diagnosis
/// that opens the dialog only fires on ssh refusals, so this arm is the
/// remote-changed-between-failure-and-dialog race: the honest answer is a
/// named error, never the empty dialog an unchecked parse would produce
/// (DESIGN.md 2.11).
pub const E_HOSTKEY_NOT_SSH: &str = "E_HOSTKEY_NOT_SSH";

/// The known_hosts line the user accepted failed the pure shape validator.
///
/// Minted by `CliSync::record_host_key` from
/// [`crate::domain::hostkey::validate_known_hosts_line`] before anything reads
/// or writes disk; the message key is the validator's own reason
/// (`hostkey.line_*`), so a truncated paste says which part failed rather than
/// one sentence for five different mistakes. (DESIGN.md 2.11 「粘贴的 key 行」.)
pub const E_HOSTKEY_LINE: &str = "E_HOSTKEY_LINE";

/// The host token of the ssh URL looked like a `~/.ssh/config` alias and the
/// probe could not resolve it.
///
/// Minted by `probe_host_key` when `ssh-keyscan` returns no well-formed key
/// line *and* `parse_ssh_remote` had flagged `possibly_alias`: the token is
/// only meaningful to the user's own ssh (measured S10/S27 — we never guess
/// alias semantics), so DNS-level probing cannot succeed here and the user has
/// to run the fetch themselves once. The keyscan stderr rides along as
/// context, with "returned no key" synthesized when it is empty (measured S9b:
/// a refused port prints nothing). (DESIGN.md 2.11.)
pub const E_HOSTKEY_ALIAS: &str = "E_HOSTKEY_ALIAS";

/// The ssh host-key probe ran but the server offered nothing to show.
///
/// The non-alias twin of [`E_HOSTKEY_ALIAS`]: `ssh-keyscan` exited without a
/// single line that passes `validate_known_hosts_line` for a host token that
/// *is* directly resolvable — down host, filtered port, dead firewall. Same
/// empty-stderr context rule as the alias arm. (DESIGN.md 2.11 探测失败行.)
pub const E_HOSTKEY_PROBE: &str = "E_HOSTKEY_PROBE";

/// No resolvable HOME, so there is no known_hosts path to read or write.
///
/// Minted by both host-key adapter methods when `ssh_known_hosts_path()`
/// returns `None` — the probe needs the file for `ssh-keygen -F`, the record
/// needs it as the append target. Matches the shape of [`E_CONFIG_FAILED`]'s
/// "no HOME for a global write" case: environmental, not the user's mistake.
/// (DESIGN.md 2.11.)
pub const E_HOSTKEY_NO_HOME: &str = "E_HOSTKEY_NO_HOME";

/// The host key was validated but the write lane could not commit it.
///
/// Two measured write-side shapes, one code: `ssh-keygen -R <pattern>` refusing
/// to evict the changed key (rc ≠ 0 — file locked, read-only HOME), or the
/// append `write_all` on the opened known_hosts failing mid-write. Both leave
/// the dialog open with the tool's context so the user can fix the file and
/// press Accept again; nothing here rolls back, because `ssh-keygen -R` keeps
/// its own `.old` backup. (DESIGN.md 2.11 写入失败.)
pub const E_HOSTKEY_WRITE: &str = "E_HOSTKEY_WRITE";

// ---------------------------------------------------------------------------
// Registry closure (task REG): every `"E_*"` string the engine mints outside
// this file is published here, grouped by domain. The values are external
// contracts (DESIGN.md 2.10.4) — one const per code, value identical to its
// name, so a code seen in a log greps straight to its const. The gate test
// `every_error_code_is_mirrored_in_ports` (domain/errorscan.rs) fails on any
// bare literal these constants do not cover.
// ---------------------------------------------------------------------------

// ---- Repository-open and system codes ----

/// `git2`/`cli` could not open the working directory as a repository at all;
/// the consumer shows the open-failure dialog and offers to pick another path.
pub const E_OPEN_FAILED: &str = "E_OPEN_FAILED";

/// The directory opened but is a bare repository, so no worktree commands can
/// run; the consumer routes to the bare-repo notice instead of the workbench.
pub const E_BARE_REPOSITORY: &str = "E_BARE_REPOSITORY";

/// The repository's trust audit could not be read, so a trust-gated write cannot be
/// checked. Environmental in the same family as [`E_GIT_UNAVAILABLE`]: the sentence is
/// about this session's ability to check, never about what the repository contains —
/// `repo.restricted` stays reserved for a repository the audit actually found executable
/// config or hooks in, because that refusal comes with 「信任此仓库」 as the *cure*.
pub const E_REPO_AUDIT_UNAVAILABLE: &str = "E_REPO_AUDIT_UNAVAILABLE";

/// No `git` executable was found on PATH or in settings; environmental — the
/// consumer opens the git-not-installed guidance, not a retry.
pub const E_GIT_UNAVAILABLE: &str = "E_GIT_UNAVAILABLE";

/// The discovered `git` is older than the minimum supported version; the
/// consumer shows the upgrade guidance and blocks the CLI lane.
pub const E_GIT_TOO_OLD: &str = "E_GIT_TOO_OLD";

/// An I/O failure outside git (file read/write, temp dir); the consumer shows
/// the generic error toast with the captured context.
pub const E_IO: &str = "E_IO";

/// A looked-up object (remote, entry) does not exist; the consumer reports
/// "not found" with the searched name, no retry offered.
pub const E_NOT_FOUND: &str = "E_NOT_FOUND";

/// A user-supplied path failed validation before any git call; the consumer
/// re-highlights the path input with the validation context.
pub const E_INVALID_PATH: &str = "E_INVALID_PATH";

/// The active lane cannot serve this command; session catches it on the
/// `code == E_NOT_IMPLEMENTED` guard and falls back to the other lane.
pub const E_NOT_IMPLEMENTED: &str = "E_NOT_IMPLEMENTED";

/// The user pressed Stop while a job was running; the consumer drops the
/// result quietly — this is an expected outcome, not an error toast.
pub const E_CANCELLED: &str = "E_CANCELLED";

/// The CLI lane rejected its own arguments before spawning (invalid pull
/// options, no current branch); the consumer surfaces the options dialog.
pub const E_INVALID_ARGS: &str = "E_INVALID_ARGS";

/// `ssh`/`ssh-keyscan` is not available for host-key work; the consumer shows
/// the tool-unavailable guidance instead of the key dialog.
pub const E_SSH_UNAVAILABLE: &str = "E_SSH_UNAVAILABLE";

/// The ssh tool ran but produced output we could not parse as key material;
/// the consumer keeps the host-key dialog open with the raw context.
pub const E_SSH_OUTPUT: &str = "E_SSH_OUTPUT";

// ---- Branch and tag codes ----

/// `git2`/`cli` failed to create a branch (bad name, existing ref); the
/// consumer re-opens the create dialog with the git context.
pub const E_BRANCH_CREATE_FAILED: &str = "E_BRANCH_CREATE_FAILED";

/// Branch deletion failed (locked ref, worktree refusal); the consumer keeps
/// the branch list open and shows why the delete was refused.
pub const E_BRANCH_DELETE_FAILED: &str = "E_BRANCH_DELETE_FAILED";

/// A branch with the requested name already exists; the consumer highlights
/// the name field in the create dialog instead of retrying.
pub const E_BRANCH_EXISTS: &str = "E_BRANCH_EXISTS";

/// Looking the branch up failed for a reason other than "missing"; the
/// consumer treats it as a read failure, not a rename hint.
pub const E_BRANCH_LOOKUP_FAILED: &str = "E_BRANCH_LOOKUP_FAILED";

/// The named branch does not exist; the consumer marks the branch picker
/// entry stale and offers a refresh.
pub const E_BRANCH_NOT_FOUND: &str = "E_BRANCH_NOT_FOUND";

/// Force-delete was refused because the branch is unmerged and the user did
/// not confirm; the consumer re-asks with the unmerged warning.
pub const E_BRANCH_NOT_MERGED: &str = "E_BRANCH_NOT_MERGED";

/// Renaming a branch failed (destination taken, checked-out source); the
/// consumer keeps the rename dialog open with the reason.
pub const E_BRANCH_RENAME_FAILED: &str = "E_BRANCH_RENAME_FAILED";

/// Reading HEAD failed (unborn HEAD or corrupt ref); the consumer shows the
/// unborn-head guidance where relevant before retrying.
pub const E_HEAD_FAILED: &str = "E_HEAD_FAILED";

/// Tag creation failed (bad name, existing object); the consumer reopens the
/// tag dialog with the git context.
pub const E_TAG_CREATE_FAILED: &str = "E_TAG_CREATE_FAILED";

/// Tag deletion failed (locked ref); the consumer reports the refusal inline
/// in the tag list.
pub const E_TAG_DELETE_FAILED: &str = "E_TAG_DELETE_FAILED";

/// A tag with the requested name already exists; the consumer highlights the
/// name field, no retry offered.
pub const E_TAG_EXISTS: &str = "E_TAG_EXISTS";

/// The named tag does not exist; the consumer refreshes the tag list rather
/// than retrying the delete/push.
pub const E_TAG_NOT_FOUND: &str = "E_TAG_NOT_FOUND";

/// The remote name/URL failed validation before spawning; the consumer
/// re-highlights the remote editor fields.
pub const E_INVALID_REMOTE: &str = "E_INVALID_REMOTE";

/// The remote-name argument failed validation (empty, illegal characters);
/// the consumer re-highlights the name input.
pub const E_INVALID_REMOTE_NAME: &str = "E_INVALID_REMOTE_NAME";

// ---- Commit and history-editing codes ----

/// The commit call failed for a cause the classifier did not name; the
/// consumer shows the commit dialog with the captured context.
pub const E_COMMIT_FAILED: &str = "E_COMMIT_FAILED";

/// The message was empty after trimming; the consumer focuses the message
/// box — user-supplied, not a retry case.
pub const E_COMMIT_EMPTY_MESSAGE: &str = "E_COMMIT_EMPTY_MESSAGE";

/// A commit hook rejected the commit; the consumer opens the hook-output view
/// so the user can read the hook's own stderr.
pub const E_HOOK_FAILED: &str = "E_HOOK_FAILED";

/// A commit hook ran past the deadline DESIGN.md 4.10 fixes for it (「捕获
/// stdout/stderr、5 分钟超时」) and was stopped; the child's tree was killed so
/// it could not keep the repository's `index.lock`. Split from
/// [`E_HOOK_FAILED`] because the two need opposite advice: a refusal means the
/// hook ran and objected (read its output, fix the work), while a timeout means
/// it never finished — the honest options are to wait longer or skip hooks for
/// this commit, not to act on output that may be empty. Precedent for a
/// standalone timeout code is [`E_GPG_TIMEOUT`], the same "the child we started
/// outlived its bound" split on the signing lane.
pub const E_HOOK_TIMEOUT: &str = "E_HOOK_TIMEOUT";

/// Rewording a commit via the rebase machinery failed; the consumer keeps the
/// reword dialog open with the sequencer context.
pub const E_REWORD_FAILED: &str = "E_REWORD_FAILED";

/// Dropping a commit via the rebase machinery failed; the consumer keeps the
/// history view open and offers to abort the stopped sequence.
pub const E_DROP_FAILED: &str = "E_DROP_FAILED";

/// A *partial* drop (「Drop Selected Changes」, DESIGN.md 2.11.4) could not be
/// staged and the sequence was **aborted**, restoring the history and leaving the
/// user's uncommitted files exactly where they were.
///
/// Split from [`E_DROP_FAILED`] by what the consumer may safely offer. The two
/// failures look identical in the dialog ("nothing was rewritten") and are opposite
/// in their follow-up: a whole-commit drop that stops mid-sequence leaves
/// `.git/rebase-merge` parked and the banner's Continue/Skip/Abort in charge
/// (2.10.2), whereas a refusal *here* guarantees there is no sequence to conclude —
/// the lane ran `rebase --abort` itself, measured restorative (`.tmp/probe99.log`
/// CASE B3: a hook refusing at the `edit` stop, then `abort rc=0` and
/// `log=[c3 c2 c1 ]`). Offering Abort on a finished operation is a button that
/// cannot be right, so this code is the lane's way of saying "the dialog owns this
/// one, not the banner".
pub const E_DROP_PARTIAL_FAILED: &str = "E_DROP_PARTIAL_FAILED";

// ---- Diff, staging and status codes ----

/// Building the requested diff failed; the consumer shows the diff pane error
/// placeholder with the context.
pub const E_DIFF_FAILED: &str = "E_DIFF_FAILED";

/// Staging or unstaging paths failed; the consumer refreshes status and shows
/// the refused paths.
pub const E_STAGE_FAILED: &str = "E_STAGE_FAILED";

/// An index read/write failed outside the lock case already coded; the
/// consumer prompts a status refresh before any retry.
pub const E_INDEX_FAILED: &str = "E_INDEX_FAILED";

/// Reading or computing patch data failed; the consumer keeps the patch
/// dialog open and reports which side failed.
pub const E_PATCH_FAILED: &str = "E_PATCH_FAILED";

/// A patch operation targeted a path outside the repository boundary; the
/// consumer rejects the selection — a policy refusal, not a retry.
pub const E_PATCH_OUTSIDE_REPOSITORY: &str = "E_PATCH_OUTSIDE_REPOSITORY";

/// `git status` failed; the consumer marks the workbench unreadable and
/// offers refresh rather than acting on stale rows.
pub const E_STATUS_FAILED: &str = "E_STATUS_FAILED";

/// Computing blame for the requested range failed; the consumer shows the
/// blame-pane error placeholder instead of per-line authorship.
pub const E_BLAME_FAILED: &str = "E_BLAME_FAILED";

// ---- Stash codes ----

/// Creating or applying a stash failed; the consumer keeps the stash dialog
/// open with the failure context.
pub const E_STASH_FAILED: &str = "E_STASH_FAILED";

/// There was nothing to stash (clean tree); the consumer toasts
/// "nothing to stash" — expected outcome, no retry.
pub const E_STASH_EMPTY: &str = "E_STASH_EMPTY";

/// The selected paths produced an empty stash scope; the consumer asks the
/// user to select at least one path.
pub const E_STASH_EMPTY_SCOPE: &str = "E_STASH_EMPTY_SCOPE";

/// The stash selector (e.g. `stash@{9}`) does not exist or does not parse;
/// the consumer refreshes the stash list.
pub const E_STASH_INVALID_SELECTOR: &str = "E_STASH_INVALID_SELECTOR";

/// A stash operation was refused because another stash is in progress; the
/// consumer waits/refreshes instead of re-running.
pub const E_STASH_IN_PROGRESS: &str = "E_STASH_IN_PROGRESS";

/// `--keep-index` would conflict with the working tree; the consumer asks the
/// user to choose between keeping the index and stashing.
pub const E_STASH_KEEP_INDEX_CONFLICT: &str = "E_STASH_KEEP_INDEX_CONFLICT";

/// A stash entry referenced by selector vanished between list and act; the
/// consumer refreshes the stash list.
pub const E_STASH_NOT_FOUND: &str = "E_STASH_NOT_FOUND";

/// The 「改名」 plan no longer describes the disk: a blocker was already moved or
/// deleted, a free slot got taken, or a source turned out to be tracked. Nothing
/// moved, so the consumer re-reads the blockade and shows the new list rather than
/// asking the same confirmation twice — the files it named are not the files still
/// in the way.
pub const E_STASH_RENAME_CONFLICT: &str = "E_STASH_RENAME_CONFLICT";

/// A 「改名」 press found no blocker it could move: every blocker's suffixed sibling
/// name — and all of its numbered fallbacks — is already taken in the user's own
/// folder ([`crate::domain::stash::free_rename_slot`] answered `None` for each).
///
/// Deliberately not [`E_STASH_RENAME_CONFLICT`]: that one says the disk changed under
/// a plan that was valid when it was made, and its fix is a fresh look at the tree —
/// which here changes nothing, because nothing on disk moved and nothing will. The
/// fix is a name the user has to free in the folder the repository lives in, so it is
/// a third cause with a third sentence. The consumer shows the names rather than
/// telling the user to retry.
pub const E_STASH_RENAME_NO_ROOM: &str = "E_STASH_RENAME_NO_ROOM";

/// The operating system refused a rename (occupied or read-only file, `EPERM` on
/// a directory another process holds open). Any moves that did run were reversed,
/// so the refusal still means nothing moved; the context names the path that
/// resisted, which is the file the user has to close.
pub const E_STASH_RENAME_FAILED: &str = "E_STASH_RENAME_FAILED";

/// git restored an entry's tracked half and then refused its untracked half, so the
/// entry is still in the list **and** part of it is already in the worktree.
///
/// A distinct code from [`E_STASH_FAILED`] because the state is not "nothing happened"
/// and the exit is not the one the 「改名」 dialog sells. Measured on a two-halved entry
/// (`.tmp/r82b-mixed.log` H1/J1/I1): rc 128, entry kept, the user's own bytes
/// untouched, and the tracked half applied *unstaged*. Clearing only the obstacle and
/// retrying does not finish it either (H2: the half that landed now blocks its own
/// entry — "Your local changes to the following files would be overwritten by
/// merge"), and no one-step exit works (`.tmp/r82c-remedy.log` L/M/N/O: commit the
/// landed half, re-stash it, discard it, or use `apply` instead of `pop` — every one
/// still rc 128). The measured sequence is two steps (`.tmp/r82d-sequence.log` S: rc 0
/// with both halves restored and the entry dropped), which is why this is an error
/// with a two-sentence remedy rather than a dialog button: a button would promise what
/// a single click cannot deliver, and the 「改名」 exit already on screen promises
/// exactly the one step that is not enough.
///
/// The context names the obstacle paths when git named them; the consumer shows the
/// sentence plus that list, and the stash list must be refreshed because the entry is
/// still there.
pub const E_STASH_RESTORE_PARTIAL: &str = "E_STASH_RESTORE_PARTIAL";

// ---- Checkout, restore and reset codes ----

/// Checking a tree out was refused (local modifications, path conflicts); the
/// consumer offers the stash-then-switch recovery.
pub const E_CHECKOUT_FAILED: &str = "E_CHECKOUT_FAILED";

/// Discarding local changes during a checkout-restore flow failed; the
/// consumer keeps the file rows checked and reports the refused paths.
pub const E_CHECKOUT_DISCARD_FAILED: &str = "E_CHECKOUT_DISCARD_FAILED";

/// A stash-pop during the checkout flow left conflicts (stash was kept); the
/// consumer opens the conflict-resolution flow citing the retained stash.
pub const E_CHECKOUT_RESTORE_CONFLICT: &str = "E_CHECKOUT_RESTORE_CONFLICT";

/// The automatic stash before a checkout failed, so the switch was not
/// attempted; the consumer offers a manual stash and retry.
pub const E_CHECKOUT_STASH_FAILED: &str = "E_CHECKOUT_STASH_FAILED";

/// Unstaging the removals that blocked a checkout failed, so the switch was not
/// attempted; the consumer keeps the refusal on screen with the reason.
///
/// Deliberately its own code rather than [`E_RESET_FAILED`]: the reset lane's copy
/// describes a commit-level undo ("the commit is still there"), and a user who pressed
/// 「取消暂存并切换」 on a refusal dialog needs to be told the *switch* did not happen. It is
/// also not [`E_CHECKOUT_DISCARD_FAILED`], because nothing was discarded — the worktree and
/// the staged intent are untouched, only the index write failed.
pub const E_CHECKOUT_UNSTAGE_FAILED: &str = "E_CHECKOUT_UNSTAGE_FAILED";

// ---- Update Project codes ----
//
// Separate from the checkout codes on purpose, even though the two lanes park and
// restore through the same stash. `ui/src/lib/stashOps.ts` routes
// `E_CHECKOUT_RESTORE_CONFLICT` to a toast whose copy names a branch switch, and
// `ui/src/__tests__/keycapture.test.ts` pins that pairing; reusing the code here
// would tell a user who pressed Update that a switch had kept their stash. The
// codes are cheap, a mistranslated failure cause is not.

/// Update Project could not park local work, so the inbound update never ran; the
/// consumer keeps the dialog open with the reason. Distinct from [`E_STASH_EMPTY`]:
/// an empty worktree is a success here, never a refusal.
pub const E_UPDATE_PARK_FAILED: &str = "E_UPDATE_PARK_FAILED";

/// The inbound update landed but the parked work could not be restored, so the
/// work is still in the stash; the consumer cites the selector and opens conflict
/// resolution when the cause is a merge conflict. Reported inside the success
/// payload rather than as a command failure — the refs really did move.
pub const E_UPDATE_RESTORE_CONFLICT: &str = "E_UPDATE_RESTORE_CONFLICT";

/// A restore was requested with an empty selection; the consumer asks for at
/// least one path — user-supplied, no retry.
pub const E_RESTORE_EMPTY_SCOPE: &str = "E_RESTORE_EMPTY_SCOPE";

/// Only part of a multi-path restore succeeded; the consumer refreshes status
/// and shows the paths that stayed dirty.
pub const E_RESTORE_INCOMPLETE: &str = "E_RESTORE_INCOMPLETE";

/// A reset (mixed/soft/hard) failed; the consumer refreshes status before any
/// retry and shows which stage refused.
pub const E_RESET_FAILED: &str = "E_RESET_FAILED";

// ---- Network sync codes ----

/// Push failed for a cause beyond the classified rejections; the consumer
/// shows the push output with the remote attached.
pub const E_PUSH_FAILED: &str = "E_PUSH_FAILED";

/// Push was rejected on authentication; the consumer opens the credential
/// prompt for that remote's host.
pub const E_PUSH_AUTH: &str = "E_PUSH_AUTH";

/// Fetch failed for a cause beyond auth; the consumer shows fetch output and
/// offers retry.
pub const E_FETCH_FAILED: &str = "E_FETCH_FAILED";

/// Fetch was rejected on authentication; the consumer opens the credential
/// prompt for that remote's host.
pub const E_FETCH_AUTH: &str = "E_FETCH_AUTH";

/// Pull failed for a cause beyond auth (divergent branches, dirty tree); the
/// consumer surfaces pull output with a recovery hint.
pub const E_PULL_FAILED: &str = "E_PULL_FAILED";

/// Pull was rejected on authentication; the consumer opens the credential
/// prompt for that remote's host.
pub const E_PULL_AUTH: &str = "E_PULL_AUTH";

/// Clone failed for a cause beyond auth/network; the consumer keeps the clone
/// dialog open with the sanitized output.
pub const E_CLONE_FAILED: &str = "E_CLONE_FAILED";

/// Clone was rejected on authentication; the consumer opens the credential
/// prompt for the clone URL's host.
pub const E_CLONE_AUTH: &str = "E_CLONE_AUTH";

/// Clone failed at the network layer (DNS, refused, reset); the consumer
/// prompts to check connectivity and retry.
pub const E_CLONE_NETWORK: &str = "E_CLONE_NETWORK";

/// The remote or path a command named is not a repository.
///
/// Kept apart from [`E_CLONE_NETWORK`] because nothing went wrong on the way to
/// the source: the transport worked, the source answered, and the answer was
/// "there is no repository here". Measured across three wordings, all rc 128, in
/// `.tmp/r97-cloneprobe/work` and `.tmp/r97-http404`: an absolute path that does
/// not exist (git answers `fatal: '/nonexistent/deep/path.git' does not appear to
/// be a git repository` followed by `fatal: Could not read from remote
/// repository.`), an existing directory that is not a repository (byte-identical
/// text), a relative path with no such entry and an existing empty directory
/// (`fatal: repository './plain' does not exist`), and a smart-HTTP 404 whose host
/// answers but whose path is unknown (`fatal: repository '<url>' not found`,
/// measured against a local server standing in for the same git-side handling of a
/// `404`/`410` reply — GitHub is unreachable from this box).
///
/// The distinction is the whole reason this code exists: git prints
/// `Could not read from remote repository` for the first two shapes, and that
/// sentence is why the network family must not claim them — DESIGN.md 2.10.4's
/// 「网络 / 代理 / 证书」 row sends the user to check a proxy, which is advice for
/// a problem the user does not have. The action here is to fix the path.
///
/// State-shaped rather than `E_CLONE_*` because the same bytes come back from
/// `git ls-remote ./plain`, from `git fetch` in a clone whose source directory was
/// deleted, and from `git ls-remote` against the 404 server (all measured): the
/// fact is about the remote, not about clone.
pub const E_SOURCE_NOT_A_REPOSITORY: &str = "E_SOURCE_NOT_A_REPOSITORY";

/// The directory chosen as a destination cannot receive anything.
///
/// Measured (rc 128, `.tmp/r97-cloneprobe/work`): a directory that holds anything
/// (`fatal: destination path 'dst' already exists and is not an empty
/// directory.`), including a directory that holds only an empty subdirectory, a
/// plain file, and a *complete repository from an earlier clone of the same URL*
/// — git refuses the second clone with the same sentence, which is why the copy
/// must not say "a repository is already here".
///
/// Distinct from [`E_CLONE_FAILED`] because that code tells the user the clone
/// broke, and this one tells them it never started: nothing was written, and the
/// fix is a different path rather than a retry of the same one. It is also the
/// reason 「重试」 must not be offered — re-running the identical command onto the
/// identical occupied path is guaranteed to fail again, which DESIGN.md 2.10.4's
/// no-auto-retry rule forbids even as a button.
pub const E_DESTINATION_OCCUPIED: &str = "E_DESTINATION_OCCUPIED";

/// Starting or completing a merge failed outside the classified conflict
/// cases; the consumer opens the merge dialog with the context.
pub const E_MERGE_FAILED: &str = "E_MERGE_FAILED";

/// Starting a rebase failed outside the classified conflict cases; the
/// consumer opens the rebase-status dialog.
pub const E_REBASE_FAILED: &str = "E_REBASE_FAILED";

/// A revert failed outside the classified conflict case; the consumer shows
/// the revert output and offers to continue or abort.
pub const E_REVERT_FAILED: &str = "E_REVERT_FAILED";

/// A cherry-pick failed outside the classified conflict case; the consumer
/// shows the sequencer output and offers continue/abort.
pub const E_CHERRY_PICK_FAILED: &str = "E_CHERRY_PICK_FAILED";

/// A cherry-pick or revert of a **merge commit** was planned without a mainline, or with
/// one this commit does not have ([`crate::domain::merge_pick::Refusal`]).
///
/// Its own code rather than a flag on [`E_CHERRY_PICK_FAILED`] / [`E_REVERT_FAILED`]
/// because the consumer's next move is different in kind, not in detail: those two mean
/// "git ran and refused", so their dialog offers continue/abort for a sequencer that was
/// never created. Here **nothing was spawned** — no sequencer, no conflict, nothing to
/// abort — and the honest next move is to ask which parent and re-run. Folding the two
/// together would offer a button that cannot do anything.
///
/// `context` is the parent count as a decimal string (see
/// [`crate::domain::merge_pick::Refusal::refusal_codes`]), which is how the caller builds
/// one dialog row per parent without a second round trip.
pub const E_MERGE_PICK_NEEDS_MAINLINE: &str = "E_MERGE_PICK_NEEDS_MAINLINE";

/// A mainline was supplied for something that cannot use one — not a merge, an index
/// outside the parent list, or a non-positive number ([`crate::domain::merge_pick::Refusal`]).
///
/// Separate from [`E_MERGE_PICK_NEEDS_MAINLINE`] because that one is the *recoverable*
/// case (the UI asks a question and re-sends) while these are request defects: a stale
/// dialog after a re-merge, or a hand-built request. Retrying them unchanged would loop.
pub const E_MERGE_PICK_REFUSED: &str = "E_MERGE_PICK_REFUSED";

/// The engine could not prove a safe application order because the selected
/// commits sit further apart in history than the ordering walk will walk
/// (`crate::domain::history_order::ORDER_WALK_ROW_BUDGET`); the consumer asks the
/// user to narrow the selection or act on one commit at a time, which needs no
/// order proof at all (D54).
pub const E_HISTORY_ORDER_TOO_FAR: &str = "E_HISTORY_ORDER_TOO_FAR";

/// A selected commit no longer resolves to a commit the ordering walk reached
/// (rebased away, pruned by a gc, or the id belongs to a non-commit object); the
/// consumer refreshes the log instead of applying half of a stale selection.
pub const E_HISTORY_ORDER_STALE_SELECTION: &str = "E_HISTORY_ORDER_STALE_SELECTION";

// ---- In-progress sequencer control codes ----

/// Continue/abort was asked but no sequenced operation is in progress; the
/// consumer refreshes the operation banner.
pub const E_NO_OPERATION: &str = "E_NO_OPERATION";

/// Continuing a stopped merge/rebase/cherry-pick failed (unresolved paths,
/// spawn error); the consumer re-renders the conflict state.
pub const E_CONTINUE_FAILED: &str = "E_CONTINUE_FAILED";

/// Aborting a stopped operation failed; the consumer shows the abort output
/// and keeps the operation banner (state is still mid-flight).
pub const E_ABORT_FAILED: &str = "E_ABORT_FAILED";

/// Continue was refused because conflicts remain unresolved; the consumer
/// stays in the conflict-resolution flow listing the paths.
pub const E_CONFLICTS_REMAIN: &str = "E_CONFLICTS_REMAIN";

// ---- Credential codes ----

/// A credential helper ran and failed; the consumer shows the helper output
/// and offers the manual-auth fallback.
pub const E_CREDENTIAL_FAILED: &str = "E_CREDENTIAL_FAILED";

/// The stored credential lacks a user or password component; the consumer
/// re-opens the credential editor for that host.
pub const E_CREDENTIAL_INCOMPLETE: &str = "E_CREDENTIAL_INCOMPLETE";

/// The credential mode (Session vs system helper) cannot serve this protocol
/// (e.g. http under Session); the consumer shows the mode-mismatch guidance.
pub const E_CREDENTIAL_PROTOCOL: &str = "E_CREDENTIAL_PROTOCOL";

/// No credential store is reachable in the current mode; the consumer opens
/// the credential-settings guidance, not a retry.
pub const E_CREDENTIAL_UNAVAILABLE: &str = "E_CREDENTIAL_UNAVAILABLE";

// ---- GPG codes ----

/// `gpg` did not answer within the signing timeout; the consumer tells the
/// user to check for a hidden pinentry window and retry.
pub const E_GPG_TIMEOUT: &str = "E_GPG_TIMEOUT";

/// No secret key matched the configured signing key; the consumer opens the
/// signing settings with the key id.
pub const E_GPG_NO_SECRET_KEY: &str = "E_GPG_NO_SECRET_KEY";

/// The signing key could not be exported for verification/armor reasons; the
/// consumer points at the key id in signing settings.
pub const E_GPG_NO_PUBLIC_KEY: &str = "E_GPG_NO_PUBLIC_KEY";

/// The signing key is expired or revoked; the consumer shows the key status
/// and offers to pick another key.
pub const E_GPG_KEY_EXPIRED_OR_REVOKED: &str = "E_GPG_KEY_EXPIRED_OR_REVOKED";

/// The user cancelled the pinentry prompt; expected outcome — the consumer
/// aborts the commit quietly, message preserved.
pub const E_GPG_CANCELLED: &str = "E_GPG_CANCELLED";

/// Pinentry rejected the passphrase; the consumer re-prompts (git's own
/// pinentry usually handles this first).
pub const E_GPG_BAD_PASSPHRASE: &str = "E_GPG_BAD_PASSPHRASE";

/// gpg produced a signature format we cannot verify; the consumer shows the
/// format-unsupported notice with the gpg version context.
pub const E_GPG_FORMAT_UNSUPPORTED: &str = "E_GPG_FORMAT_UNSUPPORTED";

// ---- Submodule codes ----

/// The submodule config lists no URL for the path; the consumer opens
/// `.gitmodules` guidance for that path.
pub const E_SUBMODULE_UNCONFIGURED: &str = "E_SUBMODULE_UNCONFIGURED";

/// The recorded submodule commit is missing from its repository; the consumer
/// offers fetch-in-submodule recovery.
pub const E_SUBMODULE_COMMIT_MISSING: &str = "E_SUBMODULE_COMMIT_MISSING";

/// The submodule transport (protocol) is blocked by policy or settings; the
/// consumer shows the blocked-transport explanation for that URL.
pub const E_SUBMODULE_TRANSPORT_BLOCKED: &str = "E_SUBMODULE_TRANSPORT_BLOCKED";

/// The submodule path does not exist on disk; the consumer refreshes the
/// submodule list.
pub const E_SUBMODULE_PATH_NOT_FOUND: &str = "E_SUBMODULE_PATH_NOT_FOUND";

/// The submodule is registered but not initialized; the consumer offers the
/// init+update action for that path.
pub const E_SUBMODULE_NOT_INITIALIZED: &str = "E_SUBMODULE_NOT_INITIALIZED";

/// A submodule was requested for a path that already hosts one; the consumer
/// reports the existing registration.
pub const E_SUBMODULE_EXISTS: &str = "E_SUBMODULE_EXISTS";

/// `.gitmodules` or submodule config failed to parse; the consumer shows the
/// offending source line instead of retrying.
pub const E_SUBMODULE_PARSE_FAILED: &str = "E_SUBMODULE_PARSE_FAILED";

/// A submodule path was rejected as invalid (absolute, escaping the repo);
/// the consumer re-highlights the add-path input.
pub const E_SUBMODULE_PATH_INVALID: &str = "E_SUBMODULE_PATH_INVALID";

/// A submodule update was refused because the child working tree holds
/// uncommitted changes that the recorded checkout would overwrite, and the
/// request did not carry `force`.
///
/// This is git's own refusal, not an engine-side pre-check: measured on git 2.56
/// (`.tmp/probe36.log` V_pending_dirty_worktree) a pending checkout into a child
/// with a modified tracked file exits 1 with
/// `error: Your local changes to the following files would be overwritten by
/// checkout:` … `fatal: Unable to checkout '<oid>' in submodule path '<path>'`,
/// and the child stays exactly where it was with the edit intact. The consumer
/// offers "commit or stash inside the submodule" next to a confirmed force,
/// because force genuinely discards (same file: F_force_dirty replaced the edit
/// with the recorded content at rc 0).
///
/// Separate from [`E_SUBMODULE_COMMIT_MISSING`] (the recorded commit exists
/// nowhere, so no amount of force helps) and from [`E_PATCH_FAILED`] (a patch
/// lane's work-tree mismatch) — the three have different next actions.
pub const E_SUBMODULE_CHILD_DIRTY: &str = "E_SUBMODULE_CHILD_DIRTY";

/// A submodule update was refused because the child holds **untracked** files
/// where the recorded checkout wants to write, and the request did not carry
/// `force`.
///
/// Its own code rather than an arm of [`E_SUBMODULE_CHILD_DIRTY`] because the
/// user's next step is a different verb — move or delete a file that was never
/// committed, not commit or stash one that was — and because force is the more
/// dangerous offer here: measured on git 2.56 (`.tmp/probe37.log` shape U2) a
/// forced update replaces an untracked file's content with the recorded one at
/// rc 0, and nothing about that file is recoverable from the child afterwards.
/// The consumer therefore names the file and offers "move it out" as the primary
/// action, with force only as a confirmed secondary.
pub const E_SUBMODULE_CHILD_UNTRACKED: &str = "E_SUBMODULE_CHILD_UNTRACKED";

/// A submodule could not be cloned into its path because a **non-empty plain
/// directory** already sits there.
///
/// Distinct from [`E_SUBMODULE_CHILD_DIRTY`] and [`E_SUBMODULE_CHILD_UNTRACKED`]:
/// those refuse inside an existing child repository and preserve it, while this
/// one means there is no child to preserve — the path holds content that was
/// never part of any repository, so there is nothing to commit, stash, or force
/// past. Measured on git 2.56 (`.tmp/probe38.log` N6): `submodule update --init
/// --checkout` on a populated clone whose `sub/` was replaced by a directory
/// containing `junk.txt` exits 1 over seven lines
/// (`fatal: destination path '<abs>' already exists and is not an empty
/// directory.` / `fatal: clone of '<url>' into submodule path '<abs>' failed` /
/// `Failed to clone 'sub'. Retry scheduled`, the pair repeated), and the
/// untracked `junk.txt` is still there afterwards — git does not clear the
/// directory to make room. `force` is therefore not an offer here at all: probe36
/// F_force_dirty shows force only affects the checkout step, which this failure
/// never reaches. The consumer names the directory and offers "open it in the
/// file manager" plus a delete-and-retry that states plainly that the directory's
/// contents are not recoverable from git.
pub const E_SUBMODULE_CHILD_BLOCKED: &str = "E_SUBMODULE_CHILD_BLOCKED";

/// A submodule clone failed for a reason the engine cannot attribute to a single
/// cause: the URL is unreachable, is not a repository, or needs credentials the
/// engine will not prompt for.
///
/// This is the catch-all for the clone stage, deliberately positioned after every
/// more specific clone-stage arm (transport policy, missing recorded commit,
/// blocked directory) so those keep their sharper messages. Measured on git 2.56
/// (`.tmp/probe36.log` R_partial_clone): with two children where one URL is
/// stale, the call exits 1 with 8 lines including
/// `fatal: '<url>' does not appear to be a git repository`,
/// `fatal: clone of ... into submodule path ... failed` and
/// `Failed to clone 'bad'. Retry scheduled`, and — the part that shapes the
/// product decision — **the other, healthy child is left unpopulated too**,
/// while the parent working tree stays usable. The message key is kept generic
/// because the honest statement is "git refused to clone this child", not a
/// guessed reason, and the raw git lines ride along in the error context so the
/// consumer can show them verbatim; that is the only way an authentication
/// failure, a renamed repository, and an offline network become distinguishable
/// to the user without the engine probing the network itself.
pub const E_SUBMODULE_CLONE_FAILED: &str = "E_SUBMODULE_CLONE_FAILED";

/// This tab has no submodule write lane, so Update / Init / Sync cannot run here.
///
/// Its own code rather than a reuse of [`E_WORKTREE_UNAVAILABLE`] because the two
/// lanes fail independently in a real build — both forward to system git, but a
/// build may expose one panel and not the other — and because the consumer's next
/// action differs: the submodule panel keeps its read-only actions (reveal, copy
/// path, open child) and disables only the write controls, which requires knowing
/// that it was *this* lane that is missing. The message is deliberately not
/// "this repository has no submodules": the listing on the read lane is the only
/// authority for that claim, and a missing write lane says nothing about it.
pub const E_SUBMODULE_UNAVAILABLE: &str = "E_SUBMODULE_UNAVAILABLE";

/// A submodule write was asked for with an empty path selection.
///
/// The wire rejects this rather than passing it down as git's "apply to all"
/// behaviour, and the reason is the same one that keeps recursion off the port:
/// the panel acts on rows the user selected, so an empty array reaching the spawn
/// would mean a UI bug silently initialised and checked out *every* child —
/// including ones whose URLs clone over the network — in a single click that was
/// addressed at none of them. The domain builder still accepts an empty selection
/// (a future CLI lane legitimately wants plain `git submodule update`), and
/// "Update all" is expressed as the explicit full list the listing produced,
/// which costs nothing and keeps the confirmation dialog able to name every
/// repository it is about to touch. The consumer's next action is to require a
/// selection, so this is not [`E_SUBMODULE_PATH_INVALID`].
pub const E_SUBMODULE_SELECTION_EMPTY: &str = "E_SUBMODULE_SELECTION_EMPTY";

// ---- Worktree management codes ----

/// The operation targets the main working tree through the worktree lane; the
/// consumer routes the user back to the normal workbench.
pub const E_WORKTREE_IS_MAIN: &str = "E_WORKTREE_IS_MAIN";

/// A worktree request failed validation before any git call (missing branch
/// name or origin); the consumer re-highlights the missing field.
pub const E_WORKTREE_REQUEST_INVALID: &str = "E_WORKTREE_REQUEST_INVALID";

/// The worktree list could not be read (git too old, corrupt metadata); the
/// consumer marks the worktree panel unavailable with the reason.
pub const E_WORKTREE_UNAVAILABLE: &str = "E_WORKTREE_UNAVAILABLE";

// ---- Undo/redo codes ----

/// Undoing the last recorded operation failed; the consumer refreshes status
/// and reports what could not be reversed.
pub const E_UNDO_FAILED: &str = "E_UNDO_FAILED";

/// Rolling back a partially applied operation failed; the consumer warns that
/// the tree may be mixed and forces a status refresh.
pub const E_ROLLBACK_FAILED: &str = "E_ROLLBACK_FAILED";

// ---- Ignore body edit codes (DESIGN.md gap ④) ----

/// The addressed ignore file changed on disk between the editor's read and its
/// save (content drift, or existence flipped). The write lane re-mints the blob
/// token from the current bytes and refuses here rather than clobbering the
/// concurrent edit; the consumer re-reads the body and offers to re-apply.
/// Deliberately not [`E_ROLLBACK_FAILED`]: nothing half-applied happened —
/// nothing was written at all.
pub const E_IGNORE_STALE: &str = "E_IGNORE_STALE";

/// The addressed ignore file is too large to show or replace safely; the
/// consumer says "too large to edit here" without naming the limit (the size
/// rides in the error context, mirroring `E_BLOB_TOO_LARGE`). Reuses the
/// read-lane `WORKTREE_READ_LIMIT` as the ceiling rather than inventing a
/// second number an operator would have to reconcile with the first.
pub const E_IGNORE_TOO_LARGE: &str = "E_IGNORE_TOO_LARGE";

/// The address does not name an editable in-repo ignore file — including the
/// global `core.excludesFile`, which lives outside the repository and is out of
/// edit scope by design. A client-sent address the domain parser rejects is a
/// programming error at the call site, not something the user can fix, so the
/// consumer surfaces this as a plain error, not a form highlight.
pub const E_IGNORE_ADDRESS_UNSUPPORTED: &str = "E_IGNORE_ADDRESS_UNSUPPORTED";

// ---- Inline file edit codes (DESIGN.md 2.3 「✎ 编辑」) ----

/// The addressed file changed on disk between the editor's read and its save
/// (content drift, or existence flipped). Same gate as [`E_IGNORE_STALE`] and
/// the same reason for it: the write lane re-mints the blob token from the
/// current bytes and refuses rather than renaming away a concurrent edit. It is
/// a separate code because the next step differs — the ignore dialog re-reads
/// one body, while an editor must keep the user's text and let them choose
/// between discarding it and re-applying it onto the new bytes.
/// Deliberately not [`E_ROLLBACK_FAILED`]: nothing half-applied happened.
pub const E_EDIT_STALE: &str = "E_EDIT_STALE";

/// The bytes the client submitted exceed [`WORKTREE_READ_LIMIT`], so the same
/// ceiling that bounded the read bounds the write: a lane that accepted what it
/// would refuse to display could produce a file the product can never show
/// again. Not reachable through the UI (the editor only opens within the read
/// ceiling); it exists so the lane's promise is about the file, not about the
/// client.
pub const E_EDIT_TOO_LARGE: &str = "E_EDIT_TOO_LARGE";

/// The path names something that is not an editable regular file — a symbolic
/// link, a directory, or a special file. Refused on both lanes: reading it
/// would show the wrong bytes (a symlink's content is its target string, not
/// its target's file), and writing it would either break the link or replace a
/// directory entry the user never selected. The next step is outside this
/// product's edit lane, so the consumer offers reveal/external editor rather
/// than a retry.
pub const E_EDIT_NOT_FILE: &str = "E_EDIT_NOT_FILE";

// ---- LFS transfer guard codes (DESIGN.md 2.10.4, D88) ----

/// The rows the [`crate::domain::lfs_fetch`] plan was computed from no longer
/// match what the repository reports, so running the plan would move bytes for
/// files the user did not select; the consumer re-reads the status and rebuilds
/// the plan before offering the transfer again. A push is the dangerous case:
/// an LFS push counts an unrecognised path as "not LFS tracked", so a partial
/// row set silently widens the blast radius into a remote-visible action that
/// cannot be undone — the refusal therefore fires on fetch and push alike.
/// Deliberately not [`E_LFS_UNAVAILABLE`]: the lane is healthy here, it is the
/// evidence underneath the plan that went stale, and the LFS-unavailable copy
/// would send the user to fix an installation that works.
pub const E_LFS_STALE_PLAN: &str = "E_LFS_STALE_PLAN";

/// An LFS push was asked for and the repository has no remote to push objects
/// to, so there is no destination the object store could reach; the consumer
/// offers the remote manager, naming the object store as the missing half.
/// Deliberately not [`E_NO_PUSH_DESTINATION`]: that copy says the *branch* has
/// no remote repository to push to, which is false here — the branch may have a
/// perfectly good upstream while only the object destination is missing — and
/// DESIGN 2.10.4 refuses an action button whose sentence the user can falsify
/// by looking at the branch panel.
pub const E_LFS_NO_REMOTE: &str = "E_LFS_NO_REMOTE";

// ---- read lane backpressure code (DESIGN.md 4.12.3) ----

/// The dedicated blocking read executor (DESIGN.md 4.12.3 「mailbox 与事件通道有界」)
/// already holds its documented inbox, so this read was refused rather than queued
/// behind work that the machine cannot serve. The consumer offers a plain retry:
/// unlike [`E_IO`] nothing went wrong, and unlike [`E_GIT_UNAVAILABLE`] there is
/// nothing to install or reconfigure — the correct next action is to ask again a
/// moment later, once the operations ahead of it finish. Deliberately not
/// [`E_CANCELLED`]: the user did not stop anything, and treating a refusal as a
/// cancellation would make the UI drop the result quietly, which is the one outcome
/// that leaves a panel blank with no explanation.
pub const E_READ_LANE_BUSY: &str = "E_READ_LANE_BUSY";

/// The dedicated blocking mutation executor (DESIGN.md 4.12.3 「写并发：同一仓库 1，
/// 跨仓库可并行」) already holds its documented inbox, so this write was refused
/// rather than queued. Distinct from [`E_READ_LANE_BUSY`] because the wait and the
/// next step differ: a refused read is usually invisible a moment later (the next
/// refresh answers it), while a refused write is a button the user pressed and is
/// still holding. Deliberately not [`E_EDIT_STALE`] or [`E_IGNORE_STALE`]: those say
/// the *evidence* underneath the operation went stale and the consumer must re-read
/// before offering it again, which is a different refusal with a different recovery —
/// nothing here needs re-reading, only a free slot.
pub const E_WRITE_LANE_BUSY: &str = "E_WRITE_LANE_BUSY";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefCategory {
    LocalBranch,
    RemoteBranch,
    Tag,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefInfo {
    pub name: String,
    pub target: Oid,
    pub category: RefCategory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadInfo {
    pub id: Oid,
    pub branch: Option<String>,
    pub detached: bool,
}

/// The two content sides one per-file diff read compares, as [`BlobBytes`].
///
/// Both columns carry the full three answers — bytes, absent, too large — because
/// the diff read path must be able to *refuse* a side without lying about it.
/// With `Option<Vec<u8>>` the process either materialised the bytes or said
/// "nothing there": opening a 2 GiB worktree file killed the process, and a
/// hypothetical pre-read cap would have had only `None` to answer with, which
/// every consumer here already renders as "added file / deleted file" — the D65
/// folding of a refusal into an absence. `BlobBytes::TooLarge` is the third
/// answer the waterfall in `app::diff::compute_pair_dto` needs to render
/// `Oversized` *before* ever looking at content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileContentPair {
    /// The baseline side (the commit, or the index, per [`DiffScope`]).
    /// `Absent` means "no baseline" (untracked/added file).
    pub base: BlobBytes,
    /// The current side (the worktree, or the index, per [`DiffScope`]).
    /// `Absent` means the file no longer exists there.
    pub worktree: BlobBytes,
}

/// Both sides absent — the shape of the port's "no content on either side is a
/// fact" answer (gitlink, unmerged stage-0). Deliberately *not* two empty
/// `Bytes`: an empty file is a file, and default-constructing a pair must not
/// manufacture two files the repository does not have.
impl Default for FileContentPair {
    fn default() -> Self {
        Self {
            base: BlobBytes::Absent,
            worktree: BlobBytes::Absent,
        }
    }
}

/// Which two of the three git content locations a per-file read compares
/// (TASK-line-unstage §3.2).
///
/// An enum rather than a third `Option` on [`GitRead::diff_content`]: "compare
/// against the index" is not an `Oid`, and squeezing it into `None` would
/// collide with "compare against HEAD" — both sides of that port already read
/// `(None, None)` as HEAD→worktree. Naming `HeadToWorktree` here is the
/// migration target for that semantic debt: once every caller moves to
/// `diff_scope`, `diff_content`'s positional `Option<Oid>` pair can be reduced
/// to exactly the commit-vs-commit read it is still needed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffScope {
    /// HEAD blob vs worktree file — the existing `(None, None)` semantics.
    HeadToWorktree,
    /// HEAD blob vs index (stage 0) blob — the staged-scope view (2.9.1), and
    /// the content pair the line-level unstage projects against.
    HeadToIndex,
    /// Index blob vs worktree file — the unstaged side of the split, reserved
    /// for the 3-way staging view (DESIGN.md 2.11.2); implemented now so adding
    /// that view does not change this port again.
    IndexToWorktree,
}

/// Which of git's three locations an [`IndexMode`] answer is read from —
/// the mode twin of [`DiffScope`]'s content locations.
///
/// `Commit` mode answers "what mode does that revision's tree record" (the
/// only meaningful source for an old-side deletion), while `Index` answers
/// the stage-0 entry question. `Worktree` is the add-side source: tracked
/// paths report their index mode and untracked paths get git's own `add`
/// heuristic (see [`IndexMode::from_worktree_file`]) — exactly what a
/// whole-file `git add` would record, which is what a patch-driven
/// `git apply --cached` of the same content must agree with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeSource {
    /// The path's entry mode in the given commit's tree.
    Commit(Oid),
    /// The path's stage-0 index entry mode.
    Index,
    /// What `git add` would record for the worktree state (index mode when
    /// tracked; the filesystem heuristic when untracked).
    Worktree,
}

/// Batched mode answers keyed by repo-relative path; a path git does not know
/// at the requested source is simply absent from the map.
pub type EntryModesResult = Result<BTreeMap<String, IndexMode>, GitError>;

/// Ignored-path listing: bounded domain rows, not DTOs (DESIGN.md 4.12.2). The
/// adapter applies `IgnoredListing::cap` so the ceiling and the `truncated` flag
/// travel together to the session.
pub type IgnoredFilesResult = Result<IgnoredListing, GitError>;

/// Raw bytes + existence of one addressed ignore file (DESIGN.md gap ④). No
/// token in the port type: content is lane-independent, so whichever lane
/// answers can produce it; the blob token is minted once in the session from
/// these bytes (see `RepoSession::read_ignore_body`).
pub type IgnoreBodyResult = Result<IgnoreFileContent, GitError>;

/// What one worktree path holds for the inline editor (DESIGN.md 2.3 「✎ 编辑」).
///
/// Four answers, and the fourth is the reason this is not
/// [`GitRead::worktree_bytes`] or [`crate::adapters::fsread::read_one_gated`]
/// with a cast: that pair reports a symbolic link as "no single-file content",
/// which is the right answer for a byte-consuming lane and the wrong one for an
/// editor. The editor's next question after "absent" is *may I create it*, and a
/// symlink is precisely a path where creating would replace the link with a
/// regular file — destroying something the user never selected. So "nothing
/// there" splits into the two states whose consequences differ, and the two
/// refusals each keep their own next step.
///
/// [`GitRead::worktree_bytes`]: GitRead::worktree_bytes
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeFileBody {
    /// A regular file holding exactly these bytes. An empty file is
    /// `Present(Vec::new())`, which the editor renders as an empty document —
    /// not as "no file".
    Present(Vec<u8>),
    /// No file at this path and no directory, link or special file either. The
    /// editor's create-on-save case: writing produces the file, and the
    /// staleness token is `None` on both sides of the gate.
    Absent,
    /// A symbolic link, a directory, or a special file. Never editable and never
    /// creatable through this lane — see [`E_EDIT_NOT_FILE`].
    NotFile,
    /// A regular file larger than [`WORKTREE_READ_LIMIT`], with its length
    /// measured *before* the content was read (so the refusal costs one `stat`).
    TooLarge { size: u64 },
}

pub type WorktreeFileBodyResult = Result<WorktreeFileBody, GitError>;

pub type FileContentPairResult = Result<FileContentPair, GitError>;

/// Submodule-panel rows: domain rows, not DTOs (DESIGN.md 4.12.2). Unlike the
/// ignored-path listing these rows need no row cap of their own — the input is
/// the index's gitlink set plus the manifest, so one repository cannot flood
/// the panel the way `node_modules` floods `--ignored` — but they DO need the
/// deviation pass's own honesty channel: probing a populated row costs two
/// child-repo spawns, so the adapter stops after its documented probe cap and
/// the panel must be able to tell "in sync" from "not counted" (D32: an
/// unanswered question is never rendered as an answer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmoduleRows {
    pub entries: Vec<SubmoduleView>,
    /// At least one populated row sits past the probe cap with no deviation.
    pub deviation_truncated: bool,
}

pub type SubmoduleListResult = Result<SubmoduleRows, GitError>;

/// The three git config keys [`GitRead::eol_config`] is defined to read, one per
/// field of [`EolConfigRaw`].
///
/// Named here rather than in the caller that *explains* them because they are part of
/// this port's contract, not of the gate's vocabulary: an adapter is wrong if it
/// answers `autocrlf` from any other key, and an adapter must not import from
/// `crate::app` to find out (4.12.2 — adapters depend on ports, never on the
/// application layer). A typo in one of these strings would not fail either; it would
/// silently report "unset" for a key that is set, which is why no consumer is allowed
/// to retype it.
pub const KEY_AUTOCRLF: &str = "core.autocrlf";
pub const KEY_EOL: &str = "core.eol";
pub const KEY_SAFE_CRLF: &str = "core.safecrlf";

/// The config key [`crate::domain::config::CommitTemplate`] is read from
/// (DESIGN.md 2.2 ✎ 提交模板, the capability row in 2.11.2, wireframe
/// DESIGN.md 5.3 「[模板]」).
///
/// Same reason for living here as the three keys above: it is this port's contract,
/// and a typo in the consumer would silently report "no template" for a repository
/// that has one.
pub const KEY_COMMIT_TEMPLATE: &str = "commit.template";

/// Raw `core.autocrlf` / `core.eol` / `core.safecrlf` text as git reports it
/// (DESIGN.md 2.10.4 「CRLF 警告」). `None` means the key is unset; a present but
/// unusable value stays `Some` so the UI can say "git would reject this" instead
/// of silently falling back to a default we invented.
///
/// Carrying raw strings rather than an enum is deliberate: the classification
/// (`AutoCrlf::parse`, `parse_boolean`) belongs to the pure domain layer where it
/// is unit-tested against git's own accepted spellings, and the same text has to be
/// quotable verbatim in the explanation row. An adapter that pre-classified would
/// either duplicate that table or lose the typo it is supposed to report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EolConfigRaw {
    pub autocrlf: Option<String>,
    pub eol: Option<String>,
    pub safecrlf: Option<String>,
}

pub type EolConfigResult = Result<EolConfigRaw, GitError>;

/// Attribute answers for one batch of paths. Kept as a struct rather than a plain
/// `Vec` so the "some paths went unanswered" case has somewhere to live: the
/// adapter splits an oversized batch and a chunk that fatals must degrade to
/// "unknown" for its own paths without discarding the chunks that answered.
///
/// The invariant callers may rely on: every path they asked about appears exactly
/// once in `entries`, even when its answer is [`EolAttributes::NONE`] and
/// `incomplete` names it. A missing entry is a bug, not a "no attribute" answer —
/// treating absence as absence-of-attribute is exactly how a gate silently turns
/// itself off for the largest commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolAttrRows {
    pub entries: Vec<(RepoPath, EolAttributes)>,
    /// Paths the adapter could not get an answer for, in request order.
    pub incomplete: Vec<RepoPath>,
}

pub type EolAttrResult = Result<EolAttrRows, GitError>;

/// One numstat row, owned by the domain that parses it
/// ([`crate::domain::change::ChangeCountRow`]) and reused here so the port, the
/// parse and the DTO attach the same two `Option<u64>`s in the same order.
pub type ChangeCountsResult = Result<Vec<ChangeCountRow>, GitError>;

/// The progress reporter itself: `f(index, total, remote_name)`. Spelled twice
/// because the two layers are passed around separately — an adapter that is
/// mid-loop holds the function, a caller that has nowhere to show progress holds
/// `None` — and a single alias for the `Option` would leave the cast at the
/// boundary (`report as &dyn Fn(…)`) as the one place the shape is still written
/// out. See [`RemoteProgress`] for why the port needs the callback at all.
pub type RemoteProgressFn<'a> = &'a dyn Fn(usize, usize, &str);

/// Progress reporter for the operations that contact several remotes:
/// [`Some(f)`][RemoteProgressFn], called before each remote is contacted as
/// `f(index, total, remote_name)` (see [`GitSync::fetch_all`] for why the port
/// needs it). One name for the places that otherwise spell the same
/// `Option<&dyn Fn(usize, usize, &str)>` across the port, the adapters and the
/// session — so a change to the callback's shape (a phase, a byte count) is a
/// signature edit in one place instead of a grep with several chances to leave the
/// implementations disagreeing. `None` means the caller has nowhere to show it.
/// Every spelling of this shape resolves to these two names: a local alias here or
/// in an adapter duplicates the type and lets the two drift.
pub type RemoteProgress<'a> = Option<RemoteProgressFn<'a>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub remote: String,
    pub branch: String,
    pub remote_ref: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: RepoPath,
    pub kind: ChangeKind,
    /// Rename/copy source: `Some` exactly when git printed an `R` or `C` status
    /// for this row. The commit-diff pane renders 「重命名自」 from the SAME
    /// `commit_detail` read the details pane renders its rows from — one read, two
    /// surfaces, so the two can never disagree about whether this commit renamed
    /// the file (DESIGN.md D106 ⑤'s correction named the missing half:
    /// `ChangeDto::old_path` carries this fact for working-tree changes while the
    /// commit lane parsed `R<score>\0old\0new` and dropped `old`).
    ///
    /// A `C` (copy) row carries its source here too, because the byte stream has
    /// it and discarding it would lose the only place it exists. **Consumers must
    /// gate on `kind` before labelling it**: a copy keeps its source on disk, so
    /// rendering 「重命名自」 under `Added` would claim a deletion that never
    /// happened — the model has no `Copied` kind to carry it honestly yet.
    pub old_path: Option<RepoPath>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetail {
    pub id: Oid,
    pub parents: Vec<Oid>,
    pub tree: Option<Oid>,
    pub author_name: String,
    pub author_email: String,
    pub author_time: i64,
    pub committer_name: String,
    pub committer_email: String,
    pub committer_time: i64,
    pub message: String,
    pub changed_files: Vec<ChangedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameLine {
    pub line: u32,
    /// Commit that last touched this line.
    pub id: Oid,
    pub author_name: String,
    pub author_email: String,
    pub time: i64,
    pub summary: String,
    /// The engine marks this commit as a blame boundary: the walk stopped here
    /// by design (root commit without `--root`, shallow history, pathspec edge),
    /// so "no older version" is unknown rather than proven.
    pub boundary: bool,
    /// Commit the line came from before `id` touched it, under the path it had
    /// *there* — after a rename that is the old path, so traceback must never
    /// reuse the current path.
    pub previous: Option<BlamePrevious>,
    /// Parent of `id` as reported by the engine. Measured never emitted by
    /// git 2.56 `--line-porcelain`/`--incremental`; captured defensively
    /// because `--incremental` documents it and other engines may fill it.
    pub parent: Option<Oid>,
}

/// The `previous <sha> <path>` record of a blame block: a revision *and* the
/// path it held there. A named struct instead of two flat `Option<String>`
/// fields because the pair is one fact — an oid without its path is a traceback
/// trap across renames, and a shape change here (e.g. a "working tree" previous)
/// extends this type instead of every caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlamePrevious {
    pub id: Oid,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReflogEntry {
    /// `HEAD@{0}` style selector.
    pub selector: String,
    pub id: Oid,
    pub action: String,
    pub summary: String,
    pub time: i64,
}

/// Stage 1/2/3 blobs of an unmerged path (2.9.2 three-way editor).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictStages {
    pub base: Option<Vec<u8>>,
    pub ours: Option<Vec<u8>>,
    pub theirs: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
    /// Reset refs but preserve local changes (`git reset --keep`).
    Keep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    FastForward {
        head: Oid,
    },
    Merged {
        commit: Oid,
    },
    /// Merge stopped on conflicts; the worktree/index are in the conflict state.
    Conflicts {
        count: usize,
    },
}

/// What a path-scoped revert left behind (DESIGN.md 2.11.4).
///
/// The adapter stops at the index — it has no commit message, no identity, no hook
/// policy and no scope validation, all of which belong to the commit lane — so it
/// hands the caller the two facts only it can know:
///
/// - `paths` is the **expanded** path set, not the caller's selection. A rename's
///   partner is added unconditionally (see [`crate::domain::revert::expand_selection`]):
///   a one-sided rename patch passes `apply --check` and then deletes content, so the
///   partner must also be in the commit scope or the commit would not contain the
///   rename. A caller that committed only what it asked for would silently produce a
///   half-revert.
/// - `subject` is the reverted commit's first line, read from git rather than from a
///   cached listing, so the new message quotes what git would quote (the user may
///   have amended the commit since the log was read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertStaged {
    pub paths: Vec<RepoPath>,
    pub subject: String,
}

/// What a path-scoped drop of one commit did (DESIGN.md 2.11.4
/// 「Drop Selected Changes」).
///
/// Unlike [`RevertStaged`] this lane does **not** leave anything staged: it rewrites
/// history in place and the index is clean again by the time the call returns. So the
/// payload is not "what to commit next" but the facts the UI needs to describe a
/// rewrite the user cannot see in the status list:
///
/// - `route` — whether the request turned out to be a whole-commit drop. A selection
///   that covers every path the commit touched is *definitionally* Drop Commit
///   (see [`crate::domain::history::SubsetScope`]), and the confirm dialog promised
///   "remove these files' changes from this commit"; saying that while removing the
///   commit itself would understate what happened.
/// - `paths` — the **expanded** path set the patch actually covered, rename partners
///   included ([`crate::domain::revert::expand_selection`] is the same rule for the
///   same reason: a one-sided rename patch applies and then destroys content).
/// - `replayed` — how many commits after the target were re-created with new ids.
///   Non-zero means branch tips, local tags and other people's bases moved, which is
///   the one consequence of history rewriting that has to be stated out loud rather
///   than left to the user's memory of the warning dialog. `0` for
///   [`crate::domain::history::DropRoute::HeadAmend`], where nothing was replayed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropChanges {
    pub route: crate::domain::history::DropRoute,
    pub paths: Vec<RepoPath>,
    pub replayed: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagPushMode {
    None,
    All,
    CurrentBranch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Wall-clock milliseconds the child ran, measured by the spawn funnel.
    ///
    /// DESIGN.md 4.12.8 asks for 耗时 on every shell call; the console is one of the two
    /// surfaces that show a shell call, so the number has to reach it through the return
    /// value rather than only through the job trace (a console run is not a job).
    pub duration_ms: u64,
}

/// What a config-repair write actually did.
///
/// Two arms, and the difference is what the user is told: [`Self::Applied`]
/// confirms a change was made (the dialog's success line names the setting),
/// [`Self::AlreadyEffective`] means the failure came from something else and the
/// retry is the useful half of the action. Both carry the value git reports *after*
/// the action, because the adapter reads back what it wrote — a write that
/// silently did not land must not be reported as fixed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigRepairOutcome {
    Applied { value: String },
    AlreadyEffective { value: String },
}

impl ConfigRepairOutcome {
    /// The effective value after the action, for the confirmation line.
    pub fn value(&self) -> &str {
        match self {
            Self::Applied { value } | Self::AlreadyEffective { value } => value,
        }
    }
}

/// The raw result of a connectivity/integrity scan ([`GitSync::fsck`]).
///
/// Deliberately the same raw shape as [`ConsoleOutput`] and *not* a verdict:
/// deciding whether a repository is corrupt is a classification job over measured
/// stderr, and that belongs to `domain` next to the rest of the taxonomy
/// (see [`crate::domain::repair::FsckVerdict`]). An adapter that returned a
/// verdict would let each lane invent its own definition of "corrupt" — and
/// measured behaviour differs per command: the same corrupt loose object makes
/// `git fsck` exit 128 while `git status` and `git log` print the unpack errors
/// and still exit 0, so exit codes alone are not the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsckOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Whether the repository has a promisor remote
    /// (`extensions.partialClone` is set), i.e. whether absent objects are
    /// *expected*.
    ///
    /// Carried here rather than passed in by the caller for two reasons: it is a
    /// fact about the repository the adapter is already sitting in, and a renderer
    /// that decided this flag could turn a genuinely damaged repository into a
    /// "nothing to see here" one. The adapter reads it with the same spawn lane it
    /// uses for the scan; there is deliberately no generic config *read* on this
    /// port to expose (see [`GitSync::repair_values`]).
    pub partial_clone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityScope {
    Repository,
    Global,
}

/// What the two commit-graph artefacts look like on disk ([`GitSync::graph_artefact`]).
///
/// Raw file facts and nothing else, in the same spirit as [`FsckOutput`]: which artefacts exist
/// decides whether the app may write one, and that classification belongs to
/// [`crate::domain::commitgraph::classify_graph_state`] so the CLI, gix and test lanes cannot each
/// invent their own definition of "usable". [`Self::classify`] is the one-step form for callers.
///
/// `single_bytes` is the length of `.git/objects/info/commit-graph`, or `None` when it is absent;
/// `chain_layers` is the number of layer names listed by
/// `.git/objects/info/commit-graphs/commit-graph-chain`, or `None` when that file is absent. An
/// artefact that *exists and cannot be read or parsed* is an `Err` from the port, not a `None` —
/// `None` is what licenses a write, so it must mean "provably not there" and never "could not
/// look". `Some(0)` is a real third answer: the chain file exists and lists nothing, which git's own
/// writers produce (probe 10) and which [`crate::domain::commitgraph`] treats as "no chain" — kept
/// distinct from `None` because it is a distinct fact on disk, and because a trace line that can say
/// 「提交图链目录存在但没有层」 is how a `git gc` interaction gets diagnosed without reproducing it.
///
/// Deliberately *not* included, each because the query costs more than it tells:
/// - any git invocation. There is no cheap integrity query: `commit-graph verify` measured
///   1 487-2 218 ms on a 498 000-commit repository and `commit-graph read` is not a subcommand at
///   all (rc 129), while this read runs on the app's 60-second scheduler tick.
/// - a repository commit count. A graph legitimately covers a reachable subset, so file size
///   against repository size proves nothing (see the module doc of
///   [`crate::domain::commitgraph`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphArtefact {
    pub single_bytes: Option<u64>,
    pub chain_layers: Option<u64>,
}

impl GraphArtefact {
    /// The policy's verdict on these files. Delegates so there is exactly one classifier in the
    /// app, and keeps the adapters honest: an adapter that returned a `GraphState` directly would
    /// be free to define its own.
    pub fn classify(&self) -> crate::domain::commitgraph::GraphState {
        crate::domain::commitgraph::classify_graph_state(self.single_bytes, self.chain_layers)
    }

    /// The commits covered by the single-file artefact, from its size alone
    /// (see [`crate::domain::commitgraph::coverage_of`]). Only meaningful together with a write
    /// this call performed: a chain layer's size is not the repository's size, and a graph may
    /// legitimately cover a subset.
    pub fn covered_commits(&self) -> Option<u64> {
        crate::domain::commitgraph::coverage_of(self.single_bytes)
    }
}

/// What an attempt to write the commit-graph actually did ([`GitSync::write_commit_graph`]).
///
/// The three outcomes exist because the exit code proves nothing. Measured on git
/// 2.56.0.windows.2: with `core.commitGraph=false` set in the repository, `commit-graph write
/// --reachable` prints a warning, writes **nothing** and exits 0; and the same argv over a
/// repository that already has a usable single file is a silent no-op that also exits 0. So the
/// adapter re-stats the artefacts and reports what changed — rc is not evidence, and a caller that
/// treated rc 0 as "graph now present" would mark a broken repository healthy forever.
///
/// There is deliberately no "it failed" variant. An attempt that could not run — the spawn refused,
/// the common dir unresolvable, the artefact unreadable — has no answer to give about the artefacts,
/// and that is what `Err(GitError)` is for. A variant for it would mean a second error channel whose
/// only content would be "see the other error channel".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitGraphWrite {
    /// The artefacts are there now and did not cover anything usable before. `covered_commits`
    /// comes from the size law, not from git.
    Written { covered_commits: Option<u64> },
    /// A usable artefact was already in place, so nothing was attempted. Reported rather than
    /// collapsed into [`Self::Written`] because the caller records "this repository is done" only
    /// when the file is provably there — and because the trace line should not claim the app wrote
    /// a file it did not write.
    AlreadyPresent,
    /// Git declined because commit-graph support is switched off in the repository's own config.
    /// A *refusal*, not a failure: the repository owner turned it off (clone template, a policy
    /// script, a shared bare repository), the app never writes that key, and retrying cannot change
    /// the answer. The caller stops trying for this repository and says nothing to the user —
    /// "edit your repository's git config" is not an action anyone wants to take because a Git GUI
    /// asked.
    Refused,
}

/// Read lane. Implementations: gix (primary), system git (fallback). Every
/// method that is optional for a given engine has a default so adapters and test
/// fakes only implement what they serve.
///
/// **Every `limit` on this trait is a hard cap on the returned rows, never a hint.** A
/// caller that needs to know whether more exists asks for
/// [`crate::domain::bounded::overfetch`] and splits with
/// [`crate::domain::bounded::Page`] — see that module for why the split lives above the
/// adapters rather than in each of them. An adapter that quietly fetched one extra row
/// would answer the boundary question from a file that cannot see the DTO being filled,
/// and an adapter that truncated *below* the limit would make the caller's boolean a lie
/// in the other direction.
pub trait GitRead: Send {
    /// Installs the execution-trace sink for the reads about to run
    /// ([`GitSync::set_trace_sink`] states the contract). This lane is the one
    /// where the per-operation convention has a real cost: most read calls
    /// belong to *no* job at all — snapshot polling and the status bar run on a
    /// timer, and a sink left installed after the job that installed it is gone
    /// would attribute their spawns to that dead job's trace. So a caller that
    /// installs here must also clear, with the same setter and
    /// [`crate::domain::trace::TraceSink::empty()`], when the operation ends.
    /// The default ignores the sink: the libgit2/gix lanes do not spawn.
    fn set_trace_sink(&self, _sink: crate::domain::trace::TraceSink) {}

    fn head(&self) -> Result<Option<HeadInfo>, GitError>;

    fn refs(&self) -> Result<Vec<RefInfo>, GitError>;

    fn status(&self) -> Result<Vec<Change>, GitError>;

    /// Installs the 「Git 文件监听」 policy ([`crate::domain::watchlane::WatchPolicy`]) on this
    /// read lane (DESIGN.md 4.4 「结合 git 自身的 `core.fsmonitor` … 把 status 从「扫描」变
    /// 「核对」'). Default no-op, like [`GitWrite::attach_hook_policy`]: only the lane that
    /// *spawns* system git can act on it, because the mechanism is a configuration value handed
    /// to a child process. The native lanes (gix, libgit2) have no watcher to enable and no
    /// repository-supplied watcher to neutralise — they never execute a hook — so an override
    /// there would be a promise with nothing behind it.
    ///
    /// A lane that is never attached injects nothing, which is exactly the behaviour this app had
    /// before the setting existed; that is the safe reading of "nobody told this lane otherwise"
    /// and it is why the default is empty rather than an error.
    fn attach_watch_policy(&mut self, _policy: crate::domain::watchlane::WatchPolicy) {}

    /// Stops the file-system watcher this lane started, if any
    /// ([`crate::domain::watchlane::FSMONITOR_STOP_ARGV`]). Default no-op for the same reason as
    /// [`Self::attach_watch_policy`]'s: a lane that never started a daemon has nothing to stop.
    ///
    /// This is on the port rather than left to the adapter's `Drop` because the call spawns, and
    /// a spawn inside `Drop` cannot report its failure — the honest place for a best-effort
    /// cleanup that may fail is a method whose `Result` the caller may ignore *visibly*.
    fn stop_watch_lane(&self) {}

    /// Per-file added/deleted line counts for one side of the worktree, from
    /// `git diff [--cached] --numstat -z`. Callers run this once per stage
    /// (two calls maximum per snapshot, never once per file). `.tmp/probe89.log`
    /// measures the pair at best 54.0 ms (staged, 580 rows) + 79.8 ms (worktree,
    /// 580 rows) on a 580-file repository and 31.6 ms + 28.8 ms on the same one
    /// once clean (`.tmp/probe90.log`), against a `git --version` process floor
    /// of 5.9 ms — a per-file loop would cost seconds, so the session attaches
    /// counts eagerly by stage instead.
    ///
    /// The third/fourth tuple items are `None` when git refuses to guess: a
    /// binary file prints its two `-` fields separated by a TAB and an
    /// untracked path appears in no numstat
    /// variant at all (`.tmp/probe72.log` §Q2/§Q3). A lane that cannot supply
    /// counts must return `E_NOT_IMPLEMENTED` — never an empty `Ok` — so the
    /// session keeps `None` rows visibly rather than rendering a repo whose
    /// staged section suddenly has no numbers next to every line. This is why
    /// the gix primary lane defers: computing stats natively means diffing
    /// every blob's content, a redesign of `status_with_patterns`, and paying
    /// that cost to save one CLI call inverts the lane's purpose.
    ///
    /// Two kinds of row are *omitted from the vector* rather than answered with
    /// git's own numbers, because git's number is about a different diff than
    /// the user is looking at:
    /// * submodule gitlinks print `1 1 <path>` for a pointer move and for dirty
    ///   contents alike — the count of the one-line gitlink record, not of the
    ///   child commits it skips (`.tmp/probe78.log` §A/§A2, `.tmp/probe80.log`);
    /// * unmerged paths print two same-path rows on the worktree side (`0 0`
    ///   then the stage2→worktree delta) and a single `0 0` on the staged side
    ///   (`.tmp/probe81.log` §A, `.tmp/probe84.log`).
    ///   Callers therefore cannot infer "the engine returned nothing for this
    ///   path" from absence alone — the status row and its badge stay authoritative.
    fn change_counts(&self, _stage: Stage) -> ChangeCountsResult {
        Err(GitError::not_implemented("GitRead::change_counts"))
    }

    /// Whether the repository is shallow — cloned or fetched with `--depth N`
    /// or a `--filter`, so the object store deliberately holds only a slice of
    /// the history (DESIGN.md 4.12). The answer gates honesty surfaces: a
    /// history-asserting view (log, blame) must disclose the truncation instead
    /// of letting a missing ancestry read as an all-clear.
    ///
    /// Defaulted to `E_NOT_IMPLEMENTED` like the other optional read
    /// capabilities: a lane that cannot answer must say so loudly so
    /// `RepoSession::read_with_fallback` retries on the fallback lane, rather
    /// than silently reporting `false` — a wrong "not shallow" is exactly the
    /// false all-clear this predicate exists to prevent. Adapters answer from
    /// their native object (the presence of a non-empty `.git/shallow`), never
    /// by spawning system git; a read port that shells out for one flag file
    /// would contradict the lane's whole reason to exist.
    fn is_shallow(&self) -> Result<bool, GitError> {
        Err(GitError::not_implemented("GitRead::is_shallow"))
    }

    /// Incremental status limited to `paths` (and their descendants). The
    /// default filters a full status so adapters without a native pathspec
    /// implementation stay correct; the watcher calls this on dirty paths so a
    /// save does not rescan the whole worktree (DESIGN.md 4.4 / 5.7).
    fn status_scoped(&self, paths: &[RepoPath]) -> Result<Vec<Change>, GitError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let all = self.status()?;
        Ok(all
            .into_iter()
            .filter(|change| {
                paths.iter().any(|path| {
                    change.path == *path
                        || change
                            .path
                            .as_str()
                            .starts_with(&format!("{}/", path.as_str()))
                })
            })
            .collect())
    }

    /// Paths hidden by ignore rules, with the rule that hid them (DESIGN.md
    /// 2.11.1 "Ignored Files"). No default implementation is possible: deriving
    /// this requires walking the worktree with the ignore semantics applied, and
    /// the status lane deliberately drops those entries. An adapter that has no
    /// native answer returns `E_NOT_IMPLEMENTED` so the session retries on the
    /// fallback lane (`RepoSession::read_with_fallback`), which is how the gix
    /// primary lane defers this one query to system git for free.
    fn ignored_files(&self) -> IgnoredFilesResult {
        Err(GitError::not_implemented("GitRead::ignored_files"))
    }

    /// Raw bytes of one addressed ignore file (DESIGN.md gap ④). No default is
    /// possible: the answer is the on-disk file, and only an adapter that knows
    /// where this repository's git directory actually is (common dir for
    /// exclude, worktree root for `.gitignore`) can locate it. An adapter that
    /// cannot answer returns `E_NOT_IMPLEMENTED` so the session retries on the
    /// fallback lane (`RepoSession::read_with_fallback`).
    ///
    /// Implementations stat the file before reading it and return
    /// [`E_IGNORE_TOO_LARGE`] past `WORKTREE_READ_LIMIT` — the body feeds a text
    /// editor, not a pipeline, and a multi-gigabyte file is a mistake to read
    /// twice over. The missing file is `Ok(IgnoreFileContent::missing())`, not
    /// an error: an address the user is allowed to edit is editable before the
    /// file exists.
    fn read_ignore_body(&self, _address: &IgnoreAddress) -> IgnoreBodyResult {
        Err(GitError::not_implemented("GitRead::read_ignore_body"))
    }

    /// Exact bytes of one worktree file, aimed at the inline editor (DESIGN.md
    /// 2.3 「✎ 编辑」).
    ///
    /// Separate from [`GitRead::worktree_bytes`] because that batch read answers a
    /// different question — "is there content here to measure?" — and folds the
    /// three non-content states (absent, directory, symlink) into one `None`,
    /// which is exactly the fold this lane cannot make; see
    /// [`WorktreeFileBody`]. Separate from [`GitRead::diff_content`] because the
    /// diff read is allowed to be lossy about line endings and about invalid
    /// UTF-8 (`split_lines` runs `from_utf8_lossy`), and an edit lane that reused
    /// a lossy read would put replaced characters on disk on an unchanged save.
    ///
    /// Every lane can answer this in-process — the bytes are on the filesystem, so
    /// no engine call and no read fallback is involved — but the port exposes no
    /// worktree root, so no default is possible: each adapter resolves the path
    /// with the same helper the other file-reading lanes already use
    /// ([`crate::adapters::fsread::worktree_path`]), which keeps the traversal
    /// guard and the stat-before-read size gate shared instead of re-derived.
    ///
    /// [`GitRead::worktree_bytes`]: GitRead::worktree_bytes
    fn worktree_file_body(&self, _path: &RepoPath) -> WorktreeFileBodyResult {
        Err(GitError::not_implemented("GitRead::worktree_file_body"))
    }

    /// First-parent/time ordered commit metadata used by the log walker.
    fn log(&self, start: Option<Oid>, limit: usize) -> Result<Vec<CommitMeta>, GitError>;

    fn diff_content(
        &self,
        _path: &RepoPath,
        _from: Option<Oid>,
        _to: Option<Oid>,
    ) -> FileContentPairResult {
        Err(GitError::not_implemented("GitRead::diff_content"))
    }

    /// Per-file content pair for one [`DiffScope`] (TASK-line-unstage §3.2).
    /// An adapter with no native answer returns `E_NOT_IMPLEMENTED` so the
    /// session retries on the fallback lane
    /// (`RepoSession::read_with_fallback`), which is how the gix primary lane
    /// defers this one query to system git for free — the same contract
    /// [`GitRead::ignored_files`] documents above. A scope whose two sides are
    /// both absent answers `Ok` with [`BlobBytes::Absent`] on both sides: "no
    /// content on either side" is a fact about the file (gitlink, unmerged
    /// stage-0 — probe `.tmp/lu-probe/probe.log` §Q4/§Q6), not an engine failure,
    /// and the adapters must not invent error codes the session cannot classify.
    /// A side that EXISTS but exceeds its layer's read ceiling answers
    /// [`BlobBytes::TooLarge`] — never `Absent`: the pair's consumer renders that
    /// arm as `Oversized` before inspecting content, and folding a refusal into
    /// an absence is the D65 bug class [`FileContentPair`] documents. Both read
    /// lanes therefore size-gate both columns before materialising them
    /// ([`BLOB_READ_LIMIT`] repo side via the header probe, [`WORKTREE_READ_LIMIT`]
    /// worktree side via `stat`).
    fn diff_scope(&self, _path: &RepoPath, _scope: DiffScope) -> FileContentPairResult {
        Err(GitError::not_implemented("GitRead::diff_scope"))
    }

    /// The bytes one commit stores at `path`, as [`BlobBytes`].
    ///
    /// Contract an implementation must keep:
    /// - **Three answers, never two.** [`BlobBytes::Absent`] means the commit holds no
    ///   blob at that path; [`BlobBytes::TooLarge`] means it holds one the reader
    ///   deliberately did not hand over because it exceeds
    ///   [`BLOB_READ_LIMIT`]. Collapsing the second into the first is the bug this
    ///   return type exists to prevent: `Absent` is what callers render as "added file /
    ///   no baseline", so a folded refusal shows the user an empty pane for content that
    ///   exists and tells them nothing about it.
    /// - **A failed lookup is `Err`, not `Absent`** — unresolvable object, unreadable
    ///   repository, killed process. Same rule as [`GitRead::tree_entries`].
    /// - **Size discipline is measured before the content is fetched.** Both lanes can
    ///   price a blob without materialising it — gix peels the tree entry to its id and
    ///   reads the object *header* (`Header::size`, which the odb answers "without it
    ///   being fully decoded"), and system git answers kind and size for a
    ///   `<rev>:<path>` spec from one `cat-file --batch-check -Z` probe (measured on git
    ///   2.56.0.windows.2, `.tmp/blobcap-probe/batchcheck.log` + `probe3.out`). An
    ///   over-limit blob is refused from the size alone; the bytes are never read.
    ///   [`BlobBytes::from_read`] stays as the after-the-fact classifier, but neither
    ///   read lane depends on it for the cap any more.
    /// - **Both read lanes answer identically.** This is a read-lane query, so a gix
    ///   primary and its system-git fallback must agree arm for arm;
    ///   `RepoSession::read_with_fallback` retries on `E_NOT_IMPLEMENTED` only, so a lane
    ///   that answers a question differently cannot be detected at the hop.
    ///
    /// Default `E_NOT_IMPLEMENTED`: the write lane has no reason to answer it and a
    /// session whose primary lane cannot ask still gets the system-git answer (4.12.1).
    fn read_blob_at(&self, _path: &RepoPath, _commit: Oid) -> Result<BlobBytes, GitError> {
        Err(GitError::not_implemented("GitRead::read_blob_at"))
    }

    /// Index entry modes for a batch of paths at one [`ModeSource`] (the
    /// correctness half of partial staging: `git apply --cached` takes the
    /// file mode from the patch's `new file mode` line, so the engine must
    /// know the real mode before generating it — a hard-coded 100644 silently
    /// drops the exec bit of an executable new file).
    ///
    /// Batch by design: one staging action must not turn into one spawn per
    /// side per file. Paths git does not know at that source are absent from
    /// the answer — "no entry" is a fact about the file (untracked, deleted),
    /// not an engine failure, mirroring [`GitRead::diff_scope`]'s two-`None`
    /// rule. An adapter with no native answer returns `E_NOT_IMPLEMENTED` so
    /// the session retries on the fallback lane
    /// (`RepoSession::read_with_fallback`).
    fn entry_modes(&self, _paths: &[&RepoPath], _source: ModeSource) -> EntryModesResult {
        Err(GitError::not_implemented("GitRead::entry_modes"))
    }

    /// Recent distinct commit messages for the history dropdown (5.3).
    fn recent_messages(&self, limit: usize) -> Result<Vec<String>, GitError> {
        let Some(head) = self.head()? else {
            return Ok(Vec::new());
        };
        // Fetch wider than the answer, then de-duplicate: repeats and empty subjects
        // are the two things between a window of commits and `limit` usable messages.
        //
        // 4x is margin, not measured need. `.tmp/r78-msgdup.py` walked the newest 200
        // subjects of six public repositories (1200 commits): 0 empty subjects, 2.7%
        // duplicate subjects, and the worst repository needed exactly `limit` commits
        // scanned to yield `limit` distinct ones — a ratio of 1.00 against a 4.0
        // budget. That corpus is ordinary feature-branch history; a repository whose
        // newest commits are cherry-picks and merge-forwards repeats subjects far more
        // often, and nothing here can see which shape it is facing. The window's cost
        // is bounded metadata work (`log` reads commit objects, never blobs), so the
        // margin buys the unknown shape for less than one extra page of commits.
        //
        // Under-delivering is therefore possible in principle and accepted: an
        // over-repeat repository yields a shorter menu. It stays honest because the
        // menu claims no depth — the caller asks for the engine's own
        // `RECENT_MESSAGES_LIMIT`, so this read is the one bounded answer of
        // DESIGN.md 4.5 without a `has_more` (D143): there is no page below a clamp
        // whose withheld remainder a sentence could point at.
        let fetch = limit.saturating_mul(4).max(limit);
        let commits = self.log(Some(head.id), fetch)?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for commit in commits {
            let summary = commit.summary.trim();
            if summary.is_empty() {
                continue;
            }
            if seen.insert(summary.to_string()) {
                out.push(summary.to_string());
                if out.len() == limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn upstream_of_branch(&self, _branch: &str) -> Result<Option<Upstream>, GitError> {
        Err(GitError::not_implemented("GitRead::upstream_of_branch"))
    }

    fn divergence_of(&self, _ours: Oid, _theirs: Oid) -> Result<Divergence, GitError> {
        Err(GitError::not_implemented("GitRead::divergence_of"))
    }

    fn commit_detail(&self, _id: Oid) -> Result<CommitDetail, GitError> {
        Err(GitError::not_implemented("GitRead::commit_detail"))
    }

    /// Point read of commit metadata for the DAG log walker. Returns `None` for
    /// an unreadable/absent object so one corrupt commit cannot fail a page.
    fn commit_meta(&self, _id: Oid) -> Result<Option<CommitMeta>, GitError> {
        Err(GitError::not_implemented("GitRead::commit_meta"))
    }

    /// Batched path filter probe for the Log window's `>` filter (2.4.2): did
    /// each commit change anything at or below one of `paths`, measured against
    /// its **first parent** — the same definition [`GitRead::commit_detail`] uses
    /// for the changed-files pane, so a row the list claims touched a path always
    /// shows that path in its details.
    ///
    /// Batched because a page asks about up to a thousand commits and one CLI
    /// spawn measures ~15ms, which is two orders of magnitude
    /// past the Log window's frame budget. Ids with no entry in the report answer
    /// [`PathTouch::Unknown`]: an engine that cannot compare trees says so instead
    /// of reporting a confident `No`, which would silently drop commits (D32).
    /// An engine that cannot answer *at all* returns
    /// [`GitError::not_implemented`] so the session can retry on the fallback
    /// engine before degrading.
    fn commits_touch_paths(
        &self,
        ids: &[Oid],
        paths: &[RepoPath],
    ) -> Result<PathTouchReport, GitError> {
        let _ = (ids, paths);
        Err(GitError::not_implemented("GitRead::commits_touch_paths"))
    }

    /// Topological rank of everything reachable from `tips`, descendant-first, as
    /// the [`Walk`] the multi-commit application-order pass
    /// ([`crate::domain::history_order`]) needs to stop revert and cherry-pick of an
    /// ancestor chain from mis-applying patches (D54).
    ///
    /// `max_rows` is the ceiling the caller is willing to pay for, and the reason
    /// the answer is a [`Walk`] rather than a list: only the engine can tell whether
    /// the walk stopped because it was *cut* at the ceiling or because the history
    /// *ended*, and a caller that compared row counts itself could forget that the
    /// two cases need a probe row apart and then order commits from an incomplete
    /// picture. The engine asks git for one row beyond the ceiling and answers
    /// [`Walk::Truncated`] only when that extra row actually appears — a repository
    /// with exactly `max_rows` reachable commits answers with exactly `max_rows` and
    /// is therefore complete, not cut (measured, probe33: asking 250 001 rows of a
    /// 200 000-commit repository yields 200 000).
    ///
    /// A selected id that no longer resolves is an error, not a gap — git refuses the
    /// whole call with `fatal: bad object` and no partial output (measured, probe33) —
    /// while an id that resolves to a non-commit simply contributes no rows, which the
    /// caller detects as a commit missing from [`Walk::Complete`].
    ///
    /// A topological walk needs the commit DAG, so engines whose public traversal
    /// exposes no topological ordering return [`GitError::not_implemented`] and let
    /// the session retry on the fallback engine (gix 0.66's
    /// `traverse::commit::simple::Sorting` documents its `BreadthFirst` as *not*
    /// equivalent to `--topo-order`, so it cannot answer here).
    fn history_order_rank(&self, _tips: &[Oid], _max_rows: usize) -> Result<HistoryWalk, GitError> {
        Err(GitError::not_implemented("GitRead::history_order_rank"))
    }

    // ---- M4/M5 read capabilities (2.9.2 / 2.10.2 / 2.9.8) ----

    fn operation_flags(&self) -> Result<GitOpFlags, GitError> {
        Err(GitError::not_implemented("GitRead::operation_flags"))
    }

    fn blame(&self, _path: &RepoPath, _rev: Option<Oid>) -> Result<Vec<BlameLine>, GitError> {
        Err(GitError::not_implemented("GitRead::blame"))
    }

    fn file_history(
        &self,
        _path: &RepoPath,
        _rev: Option<Oid>,
        _limit: usize,
    ) -> Result<Vec<CommitMeta>, GitError> {
        Err(GitError::not_implemented("GitRead::file_history"))
    }

    fn reflog(&self, _limit: usize) -> Result<Vec<ReflogEntry>, GitError> {
        Err(GitError::not_implemented("GitRead::reflog"))
    }

    /// Index (stage 0) blob for 3-way staging: local vs staged comparison.
    fn index_blob(&self, _path: &RepoPath) -> Result<Option<Vec<u8>>, GitError> {
        Err(GitError::not_implemented("GitRead::index_blob"))
    }

    /// What the index holds for one path, size-capped like [`Self::read_blob_at`].
    ///
    /// Same question as [`Self::index_blob`], answered under
    /// [`BLOB_READ_LIMIT`]. The ungated form stays for the lanes that must have the
    /// bytes or fail (3-way staging writes them back out, so a truncated answer
    /// would corrupt the file); this one is for *display*, where "this side is N
    /// bytes" is a better answer than materialising a staged 2 GB asset into the
    /// diff pane. A repository can stage anything, which is exactly why the cap
    /// cannot be optional on a read the UI triggers with one click.
    ///
    /// It exists as a port method rather than as a session-side combination of the
    /// [`Self::diff_scope`] scopes because a **rename** needs the two sides of a
    /// comparison from *different paths* — HEAD's copy of the source against the
    /// index's copy of the destination — and every `DiffScope` variant is "one path,
    /// two sides". Reaching the index half through `IndexToWorktree` would also read
    /// the worktree file for no reason, on the lane where the user has just renamed
    /// it.
    fn staged_bytes(&self, _path: &RepoPath) -> Result<BlobBytes, GitError> {
        Err(GitError::not_implemented("GitRead::staged_bytes"))
    }

    fn conflict_stages(&self, _path: &RepoPath) -> Result<ConflictStages, GitError> {
        Err(GitError::not_implemented("GitRead::conflict_stages"))
    }

    fn stash_list(&self) -> Result<Vec<StashEntry>, GitError> {
        Err(GitError::not_implemented("GitRead::stash_list"))
    }

    /// Audit of executable git config and hooks (DESIGN.md 2.13.2 / D11).
    fn trust_report(&self) -> Result<crate::domain::trust::TrustReport, GitError> {
        Err(GitError::not_implemented("GitRead::trust_report"))
    }

    /// Commits reachable from `tip` but not from `upstream`, newest first
    /// (Push dialog preview, 2.11.3).
    fn ahead_commits(
        &self,
        _tip: Oid,
        _upstream: Oid,
        _limit: usize,
    ) -> Result<Vec<CommitMeta>, GitError> {
        Err(GitError::not_implemented("GitRead::ahead_commits"))
    }

    /// Merge base of two revisions; `None` when the histories are unrelated
    /// (compare three-dot, 2.14.2).
    fn merge_base(&self, _left: Oid, _right: Oid) -> Result<Option<Oid>, GitError> {
        Err(GitError::not_implemented("GitRead::merge_base"))
    }

    /// Commits reachable from `right` but not from `base`, newest first, skipping
    /// `skip` entries (compare paging, 2.14.2). Returns **at most `limit`** rows, per the
    /// trait-level rule that says where the boundary decision lives.
    ///
    /// **Merge commits are included**, which is what keeps this list and a count of the
    /// same range the same answer. The CLI implementation emits `log --topo-order` with no
    /// `--no-merges`, and measured on a range whose tip *is* a merge
    /// (`.tmp/incprobe-1212/probe6.sh`: `log --topo-order` rows 2, `rev-list --count` 2,
    /// `log --no-merges` 1) the rows agree with `rev-list --count` exactly. That agreement
    /// is load-bearing rather than incidental: [`crate::domain::divergence::Divergence`]
    /// counts every parent-walk-reachable commit, and the incoming summary of DESIGN.md
    /// 2.10.1 prints that count next to a 「查看」 that pages *this* method — excluding
    /// merges on one side only would make the dialog list fewer commits than the strip
    /// promised.
    fn range_commits(
        &self,
        _base: Oid,
        _right: Oid,
        _skip: usize,
        _limit: usize,
    ) -> Result<Vec<CommitMeta>, GitError> {
        Err(GitError::not_implemented("GitRead::range_commits"))
    }

    /// Resolves a user-supplied revision (branch, tag, remote branch, hex or
    /// `A..B`) to a commit id (compare entries, 2.14.2).
    fn rev_parse(&self, _rev: &str) -> Result<Option<Oid>, GitError> {
        Err(GitError::not_implemented("GitRead::rev_parse"))
    }

    /// Files changed between two commits (`git diff --name-status -z`).
    fn changed_files_between(
        &self,
        _from: Oid,
        _to: Oid,
    ) -> Result<Vec<crate::ports::ChangedFile>, GitError> {
        Err(GitError::not_implemented("GitRead::changed_files_between"))
    }

    /// Files changed between a commit and the **local checkout**
    /// (`git diff --name-status -z -M <commit>`, DESIGN.md 2.14.2 「Compare with
    /// Local」). The diff covers the staged *and* the unstaged half at once —
    /// which is exactly what the feature asks for: the user wants to know what
    /// the whole checkout moved away from, not what the index happens to hold.
    ///
    /// Untracked files are **not** part of this answer and must not be smuggled
    /// in here: they come from the status lane, which is the only place that
    /// resolves ignore rules, `status.showUntrackedFiles` and the
    /// `.git/info/exclude` layer. An adapter that added them from its own
    /// `ls-files` would produce a second, narrower definition of "untracked"
    /// than the change list shows.
    ///
    /// Default `E_NOT_IMPLEMENTED`, like [`GitRead::changed_files_between`]
    /// beside it: the system-git lane is the oracle for `--name-status` output
    /// and the session falls back to it, so a gix/git2 gap degrades to one
    /// spawn rather than to a partial tree walk.
    fn changed_files_vs_worktree(
        &self,
        _from: Oid,
    ) -> Result<Vec<crate::ports::ChangedFile>, GitError> {
        Err(GitError::not_implemented(
            "GitRead::changed_files_vs_worktree",
        ))
    }

    /// The untracked files captured by one stash entry (2.14.1 stash viewer).
    ///
    /// Measured on git 2.56: a `stash push -u` entry is a merge-shaped commit
    /// whose third parent is a parentless commit holding ONLY the untracked
    /// files, so this walks that tree directly. A plain `diff base..p3` must
    /// never be used here — it fabricates deletions for every tracked file the
    /// entry leaves untouched. Entries without an untracked parent yield an
    /// empty list, not an error.
    ///
    /// `stash` is the **entry's** oid — the merge-shaped commit, not its third
    /// parent. The lane does the parent lookup itself, which is why a caller that
    /// already resolved parent 3 must not pass it here: `^3` of a parentless
    /// commit resolves to nothing and the entry then reads as "no untracked
    /// files". Every caller passes the entry for that reason; the parameter type
    /// cannot say it, so the contract lives here.
    fn stash_untracked_files(&self, _stash: Oid) -> Result<Vec<RepoPath>, GitError> {
        Err(GitError::not_implemented("GitRead::stash_untracked_files"))
    }

    /// The commit-identity config entries in git's own resolution order, for the
    /// identity surfaces (DESIGN.md 2.10.3 身份引导, 2.11.1 身份配置, 5.5
    /// `User ▸ me`). The adapter reports git's listing verbatim and resolves no
    /// policy into it: the settings page needs the per-layer values that a
    /// resolved answer would drop, and layer filtering must not be spread across
    /// three adapters. Writing is a different lane entirely
    /// ([`GitWrite::set_identity`], repository-local or global per 4.10), so this
    /// read answer is never a write target.
    ///
    /// `Ok` with no entries is a real answer (nothing configured: the exact state
    /// the first-commit wizard exists for), not an error. The only errors mean git
    /// could not be asked at all.
    ///
    /// Deliberately a read-lane capability with no primary-engine
    /// implementation: `user.name` / `user.email` are plain strings and asking
    /// system git reproduces git's own precedence (including `include.path`)
    /// instead of re-deriving it, which is what keeps the answer equal to what the
    /// command line would use.
    fn identity_layers(&self) -> Result<crate::domain::identity::IdentityLayers, GitError> {
        Err(GitError::not_implemented("GitRead::identity_layers"))
    }

    /// One path-valued config key, answered the way `git config --path` answers it:
    /// git's own layer precedence *and* git's own expansion of `~/…` into an
    /// absolute path, plus the layer that won. Used for `commit.template`
    /// ([`KEY_COMMIT_TEMPLATE`]) and any later path-valued key whose value the UI
    /// has to open or quote.
    ///
    /// # Why the shell cannot do this with [`GitRead::eol_config`]-style plain reads
    /// Two separate reasons, both measured against git 2.56.0.windows.2 in
    /// `.tmp/ct-p7.log` … `.tmp/ct-p10.log`:
    ///
    /// - Expansion is git's, not ours. `--path` expands `~/m.txt` using git's home
    ///   resolution — the *same* resolution `git commit` uses, including the same
    ///   failure when no home is available (`fatal: failed to expand user dir in:
    ///   '~/m.txt'`, `.tmp/ct-p8.log` Q24c). Re-implementing it would need our own
    ///   HOME/USERPROFILE/HOMEDRIVE+HOMEPATH ladder, and any disagreement means we
    ///   open a different file than the one git would have prefilled.
    /// - Provenance comes back in the same answer. `--show-scope` is what lets the
    ///   UI say "this template comes from *this repository*", the fact that matters
    ///   when a borrowed repository silently changes what the commit box contains.
    ///
    /// `--path` deliberately does **not** resolve a *relative* value (Q21a/b/e
    /// print `tpl.txt` and `./gone.txt` unchanged), so a relative answer stays
    /// relative here and the caller resolves it — see
    /// [`crate::domain::config::resolve_relative_path`] for the directory git
    /// actually uses (repository/worktree top level, never the process cwd).
    ///
    /// `Ok(None)` is the unset state: the key is set in no readable layer, git
    /// exits 1 with empty stdout and empty stderr (Q24a/Q30 — one spawn, no
    /// second probe). A key set to the empty string is **not** unset: it answers
    /// `Some("")` and the caller reports a broken template, because `git commit`
    /// fails on it (`fatal: could not read ''`, Q23g).
    ///
    /// Errors are only for "git could not be asked" (not a repository, invalid
    /// config file, unexpanded home). A key that is merely unset or merely points
    /// somewhere missing is an answer, never an error — the difference between a
    /// dead feature and a toast nobody can act on.
    ///
    /// Read-lane capability with no primary-engine implementation, exactly like
    /// [`GitRead::identity_layers`]: the value of a config key is only interesting
    /// in the form git would consume it, so resolving it in-process is the one
    /// thing this must not do.
    fn scoped_path_value(
        &self,
        _key: &str,
    ) -> Result<Option<crate::domain::config::ScopedValue>, GitError> {
        Err(GitError::not_implemented("GitRead::scoped_path_value"))
    }

    /// Submodule-panel rows (DESIGN.md 2.9.2 采纳 3 "Submodule"): the manifest
    /// (`.gitmodules`), the index gitlinks, `git submodule status`, and the
    /// porcelain S-fields joined into one [`SubmoduleView`] per submodule, with
    /// the ahead/behind deviation filled in for populated rows.
    ///
    /// Read-only and untrusted-safe by construction: every spawn is a listing
    /// command that runs no hooks, the manifest is read as file *content* through
    /// the same gated path-check as `.gitignore` (2.13.2 — the parser is the only
    /// consumer of its bytes), and no URL from the manifest is ever handed to
    /// something that executes or connects: sync/fetch/update are write lanes
    /// this port does not expose.
    ///
    /// Deliberately a read-lane capability with no primary-engine implementation,
    /// exactly like [`GitRead::identity_layers`]: the authoritative state lives in
    /// the child repositories' working trees (dirtiness, HEAD drift), which only
    /// the system git lane can ask for; the gix lane answers
    /// `E_NOT_IMPLEMENTED` and the session falls back to the CLI lane.
    fn submodule_listing(&self) -> Result<SubmoduleRows, GitError> {
        Err(GitError::not_implemented("GitRead::submodule_listing"))
    }

    /// Line-ending policy currently in force for this repository (DESIGN.md 2.10.4
    /// 「CRLF 警告」): the three config keys the engine's plan function needs.
    ///
    /// Deliberately a read-lane capability with no primary-engine implementation,
    /// exactly like [`GitRead::identity_layers`]: the answer must equal what the
    /// command line would use, which means git's own precedence — including
    /// `include.path`, environment overrides and the platform builtin defaults —
    /// must be what resolves it. Re-deriving that from config files in a Rust lane
    /// would silently disagree with the very conversions we are about to warn about.
    ///
    /// An *unset* key is `None`, not an error, and an unusable value is `Some` with
    /// the raw text so the caller can tell the user git would reject it: see
    /// [`crate::domain::eol::AutoCrlf::parse`] and
    /// [`crate::domain::eol::parse_boolean`] for the two classifications. This port
    /// therefore never interprets, only reports.
    fn eol_config(&self) -> Result<EolConfigRaw, GitError> {
        Err(GitError::not_implemented("GitRead::eol_config"))
    }

    /// Per-path line-ending attributes for the staged paths about to be committed.
    ///
    /// Attribute *resolution* is delegated to git rather than reimplemented, which
    /// is what makes the panel agree with `.gitattributes` files in subdirectories,
    /// `[attr]macro` definitions (including ones from `core.attributesFile`) and
    /// `.git/info/attributes` without a third parser. The measured contract the
    /// implementation is written against (probes `.tmp/eol35`, `.tmp/eol36`,
    /// `.tmp/eol37` against git 2.56):
    ///
    /// - One `git check-attr -z text eol crlf --stdin` spawn answers the whole
    ///   batch; 2000 paths × 3 attributes resolved in 26 ms, so the per-path
    ///   alternative would be two orders of magnitude slower for a large commit.
    /// - Output is `path\0attr\0value\0` repeated, attribute order equal to the
    ///   command line, path echoed byte-for-byte — including names containing tabs,
    ///   CR and non-UTF-8-unsafe characters, which is why `-z` is mandatory.
    /// - Only canonical repo-relative paths may be written: an absolute path or one
    ///   escaping the worktree aborts the whole batch with rc=128, and it does so
    ///   *after* writing a partial record, so any non-zero status means the stdout
    ///   must be discarded rather than salvaged.
    /// - `check-attr` reads the *working-tree* `.gitattributes`, not the index copy,
    ///   so an uncommitted edit to that file is honoured immediately — the same
    ///   thing git itself will do when the commit runs.
    ///
    /// Paths git reports as `unspecified` are returned that way; the caller decides
    /// what the default is, because the default depends on settings the port must
    /// not know about.
    fn eol_attributes(&self, _paths: &[RepoPath]) -> Result<EolAttrRows, GitError> {
        Err(GitError::not_implemented("GitRead::eol_attributes"))
    }

    /// Working-tree bytes for a batch of paths, as the file sits on disk right now.
    ///
    /// Separate from [`GitRead::read_blob_at`] and [`GitRead::index_blob`] because it
    /// answers a different question — "what would the user's editor show and what
    /// will check-in read" — and the two disagree in exactly the cases the CRLF gate
    /// exists for. Batched rather than per-path so a caller that must inspect every
    /// staged path costs one call, and so the cap below applies once instead of
    /// being re-derived per file.
    ///
    /// A path with no readable single-file content (absent, a directory, a symlink,
    /// a special file) yields `None` for that entry — "no bytes to convert" — while a
    /// path the reader could not reach for a *reason it cannot name* is reported in
    /// [`WorktreeBytes::unreadable`]. Not a read-lane capability: the bytes are on the
    /// filesystem, so every lane answers it in-process and no fallback is involved.
    ///
    /// [`GitRead::read_blob_at`]'s size discipline applies here too and for the same
    /// reason: a repository can hold a staged 2 GB asset, so the read stops at
    /// [`WORKTREE_READ_LIMIT`] and says so rather than exhausting memory. Its
    /// commit-side twin [`BLOB_READ_LIMIT`] exists for exactly that shared reason and
    /// carries the same number; its doc explains why the two must move together.
    fn worktree_bytes(&self, _paths: &[RepoPath]) -> Result<WorktreeBytes, GitError> {
        Err(GitError::not_implemented("GitRead::worktree_bytes"))
    }

    /// Working-tree file **sizes** for a batch of paths, reading no content.
    ///
    /// The disk-space pre-flight asks "how many bytes is this commit about to write",
    /// and the answer is a sum of lengths plus a per-file allocation term — neither of
    /// which needs a byte of content. Splitting it out of [`Self::worktree_bytes`] is
    /// therefore not a micro-optimisation: the content version allocates up to
    /// [`WORKTREE_READ_LIMIT`] per path, and a pre-flight that can cost a gigabyte is
    /// one the user is right to cancel.
    ///
    /// The cost of the split is that no content means no hash, so a caller cannot tell
    /// whether two selected paths hold the same blob. [`crate::domain::space`] accepts
    /// one object per path for exactly that reason and documents why over-counting is
    /// the safe direction for a warning.
    ///
    /// Same in-process-lane rule as [`Self::worktree_bytes`]: the sizes are on the
    /// filesystem, so every read lane answers this itself and no fallback is involved.
    fn worktree_sizes(&self, _paths: &[RepoPath]) -> Result<WorktreeSizes, GitError> {
        Err(GitError::not_implemented("GitRead::worktree_sizes"))
    }

    /// What one commit stores at each of these **exact** paths, in request order.
    ///
    /// This is the pre-flight half of 「取得此版本」 (DESIGN.md 2.11.4), and the reason it
    /// is a port method rather than something the session builds out of [`GitRead::log`]
    /// or a tree walk is that the question is narrower than either can answer: "is this
    /// name a blob in this commit" has to distinguish four states (file / directory /
    /// gitlink / absent) because two of them must be *refused* rather than reported as
    /// missing — see
    /// [`TreeEntry`](crate::domain::restore::TreeEntry).
    ///
    /// Contract an implementation must keep:
    /// - **Exact paths only.** No directory expansion and no globbing. A pathspec-shaped
    ///   name (`a[1].txt`) is answered as the name the user selected; widening it would
    ///   hand the following write a file nobody clicked. The domain encodes the queries
    ///   as `<oid>:<path>` precisely because that rev syntax has no pathspec layer
    ///   (measured on git 2.56.0.windows.2, `.tmp/verget/probe15.log` C5).
    /// - **A failed lookup is an error, not an absence.** If the engine cannot ask the
    ///   question — unresolvable commit, unreadable repository, process killed — it
    ///   returns `Err`. Answering `Absent` would tell the user "that file was never in
    ///   this commit", which is the one sentence they act on.
    /// - **Order and count.** One entry per requested path, same order, so the caller can
    ///   index by position; a duplicate request path may appear twice with the same
    ///   answer.
    ///
    /// Default `E_NOT_IMPLEMENTED`: the write lane (libgit2) has no reason to answer it,
    /// and a session whose primary lane cannot ask still gets the system-git answer
    /// through the read fallback (4.12.1).
    fn tree_entries(&self, _commit: Oid, _paths: &[RepoPath]) -> Result<TreeEntries, GitError> {
        Err(GitError::not_implemented("GitRead::tree_entries"))
    }

    /// Every path the worktree leaves dirty against HEAD, each paired with whether
    /// the name is **still present on disk** — the "与本地比较" (compare-with-local)
    /// row list, and deliberately one call rather than a status pass plus a
    /// per-path stat loop: the viewer polls this as a unit and the two halves must
    /// describe the same instant.
    ///
    /// Reuses [`Change`] (with its [`Stage`](crate::domain::change::Stage) axis and
    /// [`RepoPath`]) rather than a new vocabulary: a dirty row *is* a change row,
    /// and one `(path, stage)` pair per changed half is exactly what
    /// [`GitRead::status`] already emits.
    ///
    /// Contract an implementation must keep:
    /// - **Whole tree, both halves.** Staged (X-column), unstaged (Y-column),
    ///   untracked and unmerged rows all belong; an unborn HEAD is a normal
    ///   answer, not an error (measured on git 2.56.0.windows.2:
    ///   `.tmp/cmp-probe/probe4.log`). The call is read-only: HEAD, index and
    ///   worktree bytes are untouched, index mtime included
    ///   (`.tmp/cmp-probe/probe1.log`).
    /// - **The existence flag is load-bearing, not convenience.** The UI feeds
    ///   these paths straight into the blob/worktree readers, and those readers
    ///   answer a missing file with "no bytes" (fsread's `read_one` maps
    ///   `NotFound` to `None`) — so a path that HEAD still lists but the worktree
    ///   deleted (` D`, and the staged-add-then-delete `AD` row measured in
    ///   `.tmp/cmp-probe/probe9.log`) would render as a silently blank pane
    ///   instead of "deleted" unless this method says so. `false` means
    ///   `symlink_metadata` said `NotFound` and nothing else: an unreadable path
    ///   (permissions) must stay `true`, because
    ///   [fsread's batch reader](crate::adapters::fsread) exists precisely to
    ///   keep "cannot ask" from being reported as "not there" — and the
    ///   `symlink_metadata` (never `metadata`) choice keeps a symlink from being
    ///   resolved out of the repository, same reasoning as fsread's `read_one`.
    ///   Untracked and staged rows are git-reported-from-disk, so they are
    ///   present by construction; only worktree-side deletions flip the flag.
    /// - **Rename/copy rows key on the new path.** Porcelain v1 `-z` puts the
    ///   original path in the *next* NUL slot (`R  new\0orig\0`); implementations
    ///   consume that slot and report `path` = new name — matching
    ///   [`ChangeKind::Renamed`] use elsewhere in the read lane. The pairing only
    ///   ever comes from the staged side: a worktree-only `mv` prints ` D`+`??`
    ///   even under `-c status.renames=true`, and a scoped pathspec collapses
    ///   `R`/`C` rows to plain adds (`.tmp/cmp-probe/probe8.log`,
    ///   `.tmp/cmp-probe/probe6.log`) — which is why a whole-tree probe must keep
    ///   pairing identical to the unscoped run (`.tmp/cmp-probe/probe7b.log`
    ///   measures the two byte-for-byte equal).
    ///
    /// Default `E_NOT_IMPLEMENTED`: the write lane has no worktree to probe, and
    /// a session whose primary lane cannot answer still gets the system-git
    /// answer through the read fallback (4.12.1, `RepoSession::read_with_fallback`).
    fn dirty_files(&self) -> Result<Vec<(Change, bool)>, GitError> {
        Err(GitError::not_implemented("GitRead::dirty_files"))
    }
}

/// One batch of per-path answers for one commit ([`GitRead::tree_entries`]).
///
/// A newtype rather than a bare `Vec` for the reason [`EolAttrRows`] has one: an adapter
/// that can only answer part of a large batch needs somewhere to say so without changing
/// every signature, and the callers of this port decide what a gap means. Today every
/// adapter answers every requested path or returns `Err`, and that is the contract — a
/// silently short batch is a [`TreeEntry::Absent`](crate::domain::restore::TreeEntry) the
/// user never earned.
///
/// The pairs are `(path, what the commit holds there)` in **request order**, which is the
/// exact shape [`RestoreTargets::classify_from_entries`](crate::domain::restore::RestoreTargets::classify_from_entries)
/// consumes; carrying the path rather than relying on position is what makes a duplicate
/// selection and a short answer visible instead of shifting the whole batch by one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeEntries {
    pub entries: Vec<(RepoPath, crate::domain::restore::TreeEntry)>,
}

/// Largest single working-tree file the CRLF gate will read into memory.
///
/// Basis: the gate's cost is one `Vec<u8>` per flagged-or-assessed path, and it runs
/// against *every* staged path before a commit, so the bound has to hold for the
/// whole batch being large, not just for one file. A normal source file is under
/// 1 MB; the largest thing a real commit normally stages is a generated bundle or a
/// vendored asset in the tens of megabytes. 1 GiB per file is therefore two orders
/// of magnitude above any plausible text file — so high that a legitimate file is
/// never skipped — while still bounding a batch of a few dozen such paths to
/// something a desktop process survives. Exceeding it is reported, never guessed
/// about: a skipped path shows as unreadable rather than as "no conversion needed".
pub const WORKTREE_READ_LIMIT: u64 = 1 << 30;

/// One batch of working-tree reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeBytes {
    /// `Some(bytes)` for a readable file (including the empty file), `None` for a
    /// path that has no single-file content.
    pub entries: Vec<(RepoPath, Option<Vec<u8>>)>,
    /// Paths deliberately not read, with the reason. Kept out of
    /// [`Self::entries`] so a caller cannot mistake "too big to look" for "looked and
    /// found nothing".
    pub unreadable: Vec<(RepoPath, WorktreeUnreadable)>,
}

/// Why a working-tree path was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeUnreadable {
    /// Larger than [`WORKTREE_READ_LIMIT`].
    TooLarge,
    /// Reached but failed to open or read (permissions, sharing violation, I/O
    /// error). The gate treats this the same as "no answer": it cannot predict a
    /// conversion it cannot see.
    Io,
}

/// Sizes of a batch of working-tree paths, without their content.
///
/// [`WorktreeBytes`] answers "what are these files"; this answers "how big are they",
/// which is the only question the disk-space pre-flight asks. Reading content to
/// answer it would allocate a `Vec<u8>` per selected path — up to
/// [`WORKTREE_READ_LIMIT`] each — for an advisory that must never be expensive enough
/// to be worth cancelling. The trade is explicit: without bytes there is no hash, so
/// the count cannot dedupe two selected paths that share content. That is accepted
/// because a warning may overestimate (see [`crate::domain::space::SpaceCost::ObjectWrite`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeSizes {
    /// `(path, bytes on disk)`. A path with no single-file content — absent, a
    /// directory, a symlink, a special file — is **omitted** rather than listed with
    /// `Some(0)`: it contributes no bytes, and listing it would let a caller count an
    /// object git will never write.
    pub sizes: Vec<(RepoPath, u64)>,
    /// Paths that could not be looked at. Kept separate for the same reason
    /// [`WorktreeBytes::unreadable`] is: the pre-flight must be able to tell "measured
    /// nothing here" from "could not look", because the second case withdraws the
    /// advisory while the first only lowers the estimate.
    pub unreadable: Vec<RepoPath>,
}

/// Largest single commit blob [`GitRead::read_blob_at`] will hand to a caller.
///
/// This asks the same question as [`WORKTREE_READ_LIMIT`] — "may one file's bytes
/// enter this process?" — at the other storage layer, and it has to be answered
/// with the same number, because that is the only value the two lanes cannot
/// disagree about. A HEAD blob is strictly *cheaper* to reach than a working-tree
/// file: no path traversal to validate, no filesystem syscall, no sharing
/// violation, no `stat` race. So any number *below* [`WORKTREE_READ_LIMIT`] would
/// refuse a file the worktree path serves without hesitation, and symmetry is the
/// derivation rather than a coincidence: the per-file basis is already established
/// on the worktree side, the cost here is lower, therefore equal is the defensible
/// choice.
///
/// Who can observe a difference is the test that fixes it. The same 900 MB asset is
/// reachable from 「取得此版本」 (whose pre-flight reads the commit), from the commit
/// diff view, and from the worktree gate that measures the file on disk — one file,
/// three surfaces. Refuse it on two of them and the user is left with a feature that
/// works from one menu and not from another, in the same repository, with nothing on
/// screen explaining why. Only a difference the user can attribute to something real
/// (a lower cost, a different guarantee) is defensible, and there is none here.
///
/// The cap is applied *before* the bytes are read, in both lanes, and that is
/// measured fact rather than intent: gix asks the object database for the entry's
/// header — [`gix_odb::find::Header`] documents that it reports the size "without
/// it being fully decoded" — and system git reports `<oid> <kind> <size>` per spec
/// on one `cat-file --batch-check -Z` invocation whose stdin carries only the spec
/// (measured on git 2.56.0.windows.2 with isolated config,
/// `.tmp/blobcap-probe/batchcheck.log` and `probe3.out`: rc 0, empty stderr, and a
/// `missing` record for an absent path, an unknown oid *and* an unknown rev name —
/// exactly the three inputs the old `is_missing_blob` stderr sniffing folded to
/// absence). The asymmetry that remains is cost, not guarantee: a small blob costs
/// the CLI lane two spawns (probe, then `git show`) where gix costs one in-process
/// peel, and the probe additionally lets the CLI lane see what `git show` hides — a
/// directory asked as `<rev>:<dir>` prints a tree listing (61 bytes measured,
/// `.tmp/blobcap-probe/probe2.log`) instead of refusing, which the probe's `tree`
/// record now rejects as [`BlobBytes::Absent`], matching what gix already answered.
/// Before this, an oversized blob was materialised with no bound and handed on
/// without a word, so the process died or the caller silently received a file
/// nobody chose to load; after it, an over-limit blob is refused from its size
/// alone and peak memory never scales with it.
pub const BLOB_READ_LIMIT: u64 = 1 << 30;

/// The limit has to stay far above the files the feature exists to show, or the
/// refusal becomes the ordinary answer. Pinned at compile time rather than asserted
/// in a test: the condition is constant, so a test could only ever prove it once per
/// run, while a pin makes the regression itself fail to build. The budget the
/// `1 << 30` buys is documented on the constant; this only guards against someone
/// lowering it past the size of a source file.
const _: () = assert!(
    BLOB_READ_LIMIT > 1 << 20,
    "the limit must sit far above ordinary source files"
);

/// Whether `size` bytes of blob content may be handed to a caller.
///
/// Split out from [`BlobBytes::from_read`] so the boundary — `BLOB_READ_LIMIT`
/// itself passes, one byte more does not — is a testable proposition rather than
/// something only a gigabyte-sized fixture could assert. The comparison is `<=` for
/// the same reason the worktree lane's is `>`: a file of exactly the limit is served.
pub fn blob_size_allowed(size: u64) -> bool {
    size <= BLOB_READ_LIMIT
}

/// What one content read found at one path in one location — a commit, the
/// index, or the working tree.
///
/// Three arms rather than `Option<Vec<u8>>` because the old shape could say only two
/// things about three states, and the state it could not say was the dangerous one: a
/// blob too large to load read as `None`, which every caller in this codebase already
/// means by "this commit does not hold this path" — an added file, an empty left pane,
/// a patch that skips a line. That is a refusal wearing the costume of a success
/// (D60 ④), and here it is a *quiet* one: the diff renders an empty side, the export
/// omits a file, and the user has no way to tell "empty" from "never shown".
///
/// The name grew out of [`GitRead::read_blob_at`], but the type is the generic
/// three-answer shape for *any* single-file content read: [`FileContentPair`] carries
/// one per side, and the worktree lane reaches the same arms through
/// `fsread::read_one_gated` (a file past [`WORKTREE_READ_LIMIT`] is `TooLarge`; the
/// derivations on the two ceiling constants explain why one number covers both
/// storage layers).
///
/// Shaped after [`WorktreeBytes`], which made the same split for the same reason: the
/// "did not look" answer lives beside the entries rather than inside them, so a caller
/// cannot mistake it for one. `TooLarge` carries the measured size rather than just
/// the limit, because the actionable sentence is "this file is 3.2 GB", not "our
/// ceiling is 1 GiB" — the ceiling is a constant that would rot in a UI string the
/// moment it moves (see the note on `eol.refuse.too_large` in `engineMessages.ts`),
/// while the file's own size is what the user can act on (D49 ① / D57 ④).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlobBytes {
    /// The location holds exactly these bytes at the path. An empty file is
    /// `Bytes(Vec::new())`, which is not the same answer as [`Self::Absent`].
    Bytes(Vec<u8>),
    /// Nothing readable is stored there: no such commit, no such path, or a tree or
    /// submodule entry where a blob was asked for. A *failed* lookup is an `Err`, not
    /// this arm — same rule as [`GitRead::tree_entries`].
    Absent,
    /// Larger than the read ceiling of its layer ([`BLOB_READ_LIMIT`] for a stored
    /// blob, [`WORKTREE_READ_LIMIT`] for a file on disk — equal numbers by the
    /// derivations on those constants); `size` is its length in bytes as measured
    /// *before* the content was read.
    TooLarge { size: u64 },
}

impl BlobBytes {
    /// The bytes, if this answer *is* bytes.
    ///
    /// The only honest way to pull content out of the three answers: `TooLarge`
    /// becomes `None` here exactly like `Absent` does, so a caller that takes this
    /// accessor must have already handled `TooLarge` on its own path — which is why
    /// the byte-needing lanes (staging writes, patch generation) use
    /// [`Self::take_bytes_or_refuse`] instead of this. Folding the two `None`
    /// sources together is safe only where the caller treats them identically by
    /// contract, and never where the result is *rendered*.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            Self::Absent | Self::TooLarge { .. } => None,
        }
    }

    /// Move the bytes out, if this answer *is* bytes; see [`Self::as_bytes`] for
    /// the fold this performs and when it is legitimate.
    pub fn into_bytes(self) -> Option<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            Self::Absent | Self::TooLarge { .. } => None,
        }
    }

    /// The measured size of a refusal, `None` for the two non-refusal arms. Lets a
    /// renderer quote "N bytes" from the answer that refused it, not from a
    /// re-read it can no longer perform.
    pub fn too_large_size(&self) -> Option<u64> {
        match self {
            Self::TooLarge { size } => Some(*size),
            _ => None,
        }
    }

    /// Present bytes, or the layer's honest refusal error.
    ///
    /// For the lanes that must *have* the bytes to do their job (staging writes,
    /// patch generation): a `TooLarge` side is not "no old content" and not a
    /// panic — it is the same `E_BLOB_TOO_LARGE` answer [`crate::app::session`]
    /// already returns from `take_blob`, carrying the size in its context so the
    /// message can quote the file the user actually clicked.
    pub fn take_bytes_or_refuse(self, path: &str) -> Result<Option<Vec<u8>>, GitError> {
        match self {
            Self::Bytes(bytes) => Ok(Some(bytes)),
            Self::Absent => Ok(None),
            Self::TooLarge { size } => Err(GitError::new(E_BLOB_TOO_LARGE, "blob.too_large")
                .with_context(format!("{path}: {size} bytes"))),
        }
    }
}

impl BlobBytes {
    /// Judge bytes an adapter already read.
    ///
    /// The one place the decision is applied, so both read lanes classify the same
    /// input the same way by construction — read-lane parity is what
    /// `RepoSession::read_with_fallback` silently relies on.
    pub fn from_read(bytes: Vec<u8>) -> Self {
        // `usize` never exceeds `u64` on any target this crate is built for, so the
        // length maps without loss; the comparison itself lives in
        // [`blob_size_allowed`] so it can be tested at ordinary sizes.
        let size = bytes.len() as u64;
        if blob_size_allowed(size) {
            Self::Bytes(bytes)
        } else {
            Self::TooLarge { size }
        }
    }
}

/// Write lane (libgit2). Reads of the index (staged half) live here because the
/// read lane reports unstaged/untracked/conflict only (M1 Step 5).
pub trait GitWrite: Send {
    /// Hands this lane the 「运行 Git 提交钩子」 policy it consults before every spawn that
    /// can run a repository hook.
    ///
    /// A setter rather than an argument per method, for the reason
    /// [`GitSync::attach_credentials`] records: a constructor argument or an extra
    /// parameter would put a policy type in every write method's signature and make each
    /// test fake carry something it never exercises. Unlike that one it is *not*
    /// once-per-lane-only in effect — the policy is a live cell, so a settings save reaches
    /// an already-open session; what happens once per lane is only the wiring.
    ///
    /// The default ignores it, which means "always follow the app's baseline". That is
    /// correct for a fake: a fake does not spawn git, so there is no hook surface to
    /// police, and a fake that *does* spawn decides for itself (the commit lane asks its
    /// request instead of this cell).
    ///
    /// Takes the policy by value, but a [`crate::domain::hooks::HookPolicy`] is only a pair
    /// of shared handles, so the lane and the router end up reading and writing the *same*
    /// cells — that aliasing, not ownership transfer, is the point of passing it at all, and
    /// it is why the parameter is a policy rather than a resolved `bool`.
    /// See [`crate::domain::hooks`] for the resolution rules the lane applies to it.
    fn attach_hook_policy(&mut self, _policy: crate::domain::hooks::HookPolicy) {}

    fn staged_changes(&self) -> Result<Vec<Change>, GitError>;

    /// Repository-local identity only (never environment/global config), so
    /// opening an untrusted repository cannot import host identity (4.10).
    fn identity(&self) -> Result<Signature, GitError>;

    fn head_message(&self) -> Result<Option<String>, GitError>;

    fn commit_paths(
        &mut self,
        request: &CommitRequest,
        author: &Signature,
        committer: &Signature,
    ) -> Result<Oid, GitError>;

    fn stage_worktree(&mut self, paths: &[RepoPath]) -> Result<(), GitError>;

    /// `git reset -- <paths>`: restores index entries to HEAD.
    fn reset_paths(&mut self, paths: &[RepoPath]) -> Result<(), GitError>;

    /// Detached checkout of a commit.
    fn checkout(&mut self, target: Oid) -> Result<(), GitError>;

    /// Symbolic HEAD checkout of a local branch (2.4.1 double-click).
    fn checkout_branch(&mut self, name: &str) -> Result<(), GitError>;

    fn rollback_paths(&mut self, request: &RollbackRequest) -> Result<(), GitError>;

    fn add_to_ignore(
        &mut self,
        patterns: &[RulePattern],
        target: IgnoreTarget,
    ) -> Result<(), GitError>;

    /// Replace one addressed ignore file's entire body with `body` verbatim
    /// (DESIGN.md gap ④). No default: a write lane that cannot locate and
    /// atomically replace the file must not pretend otherwise, exactly like
    /// [`GitWrite::add_to_ignore`] above.
    ///
    /// Contract, because a whole-file replace is where a careless lane would
    /// silently destroy someone's rules:
    ///
    /// - **Byte-for-byte.** `body` goes to disk as given. No re-serialisation,
    ///   no trailing-newline normalization, no comment stripping — the read
    ///   lane handed the editor the file's bytes and this lane must be able to
    ///   hand them back unchanged.
    /// - **Refuse on drift.** `expected_token` is the blob token the editor was
    ///   handed at read time (`None` ⇔ the file was absent then). The *lane*
    ///   re-mints a token from the on-disk bytes immediately before its atomic
    ///   replace (`None` ⇔ absent now), compares via
    ///   [`crate::domain::ignore::save_gate`], and returns [`E_IGNORE_STALE`]
    ///   without writing on mismatch. The check lives in the lane because the
    ///   lane is the only party that can mint from disk and rename without a
    ///   gap; the token is a content hash, not a lock — the guarantee is "what
    ///   you saw is what you replaced", checked at the last moment before the
    ///   rename.
    /// - **Only the addressed file.** A directory-scoped `.gitignore` write must
    ///   never create or touch the repository root's file; the write lane
    ///   validates the resolved path against the address it was given.
    fn save_ignore_body(
        &mut self,
        address: &IgnoreAddress,
        body: &[u8],
        expected_token: Option<&str>,
    ) -> Result<(), GitError>;

    /// Replace one worktree file's entire content with `body` verbatim
    /// (DESIGN.md 2.3 「✎ 编辑」). The inline editor's write half; the byte
    /// assembly (terminators, BOM, trailing break) is domain work already done
    /// by [`crate::domain::editable::SubmitDocument::assemble`] before this call,
    /// so this lane keeps the same promise [`GitWrite::save_ignore_body`] does:
    /// what it is handed is what lands.
    ///
    /// Contract, in the same three parts, because the failure modes are the same:
    ///
    /// - **Byte-for-byte, and worktree-only.** `body` goes to disk as given, with
    ///   no re-encoding and no line-ending conversion. The worktree is the place
    ///   where a repository's *stored* convention and the user's checkout
    ///   convention legitimately differ (`core.autocrlf`, `text` attributes), and
    ///   normalizing here would apply a check-in rule at edit time — writing
    ///   bytes the user never saw into a file they were looking at. The EOL gate
    ///   stays the only place that talks about normalization, and it re-measures
    ///   the worktree after this write.
    /// - **Refuse on drift.** Identical rule and identical reason to
    ///   [`save_ignore_body`](GitWrite::save_ignore_body): re-mint the blob token
    ///   from the on-disk bytes immediately before the atomic replace, compare via
    ///   [`crate::domain::ignore::save_gate`], and return [`E_EDIT_STALE`] without
    ///   writing on mismatch. Reusing that decision function is deliberate, not
    ///   convenience: two staleness gates with two implementations is two chances
    ///   for one of them to be subtly wrong about the absent/created flip, and the
    ///   editor's promise ("what you saw is what you replaced") has no second
    ///   version.
    /// - **Refuse what the read lane refused.** Past [`WORKTREE_READ_LIMIT`] is
    ///   [`E_EDIT_TOO_LARGE`] (the ceiling that bounded the display bounds the
    ///   write), and a symbolic link, directory or special file is
    ///   [`E_EDIT_NOT_FILE`] — including when it appeared *after* the read, which
    ///   the token gate alone would catch only if the link's bytes differ from the
    ///   body. Checking the kind at write time keeps the refusal true even for the
    ///   race the token cannot see.
    ///
    /// A missing parent directory is created (the shared `write_atomic` already
    /// does this). Unlike an ignore-file address, whose directory-scoped spelling
    /// must not grow a tree to satisfy itself, this path names a file the change
    /// list already showed the user; recreating the directory that file needs is
    /// how a rolled-back-then-recreated path comes back, and no second path is
    /// touched either way.
    fn save_worktree_file_body(
        &mut self,
        _path: &RepoPath,
        _body: &[u8],
        _expected_token: Option<&str>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented(
            "GitWrite::save_worktree_file_body",
        ))
    }

    fn delete_untracked(&mut self, paths: &[RepoPath]) -> Result<(), GitError>;

    /// 「改名」 out of the way: move each pair's source aside before a refused
    /// stash restore is retried (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」).
    ///
    /// The pairs come from [`crate::domain::stash::occupier_of`] and
    /// [`crate::domain::stash::free_rename_slot`], which is why the *caller* picks
    /// the names and this method only performs them: the destination has to be
    /// reported to the user before the write (a moved-aside file becomes visible
    /// untracked work, measured in `.tmp/stashprobe-1212/out12.log`), and one
    /// function that both chose and applied the name could show a name it did not
    /// use. Sources are the *blockers* the predicate found, never the entry paths
    /// the refusal names — for a file at `sub` blocking `sub/deep.txt`, the entry
    /// path does not exist and renaming it is impossible
    /// (`.tmp/stashprobe-1212/out12c.log`).
    ///
    /// Contract, in the order the implementation checks it:
    ///
    /// - **Every move is validated before the first one runs.** A source that
    ///   vanished or a destination that got taken between the probe and this call
    ///   refuses the whole batch with [`E_STASH_RENAME_CONFLICT`] and touches
    ///   nothing, which is the same all-or-nothing shape a pathspec mismatch has in
    ///   [`GitWrite::restore_from_commit`]. The probe cannot see that race, so
    ///   the write has to.
    /// - **A source the index knows is refused, not renamed.** Moving a tracked
    ///   file away leaves a deletion in the change list, and the dialog's 「改名」
    ///   promises only to move something that was in the way without git noticing.
    ///   The refusal names the path; the tracked-work lane is the place that can
    ///   offer something honest about it.
    /// - **No directories are created, no parents are made.** Every destination is
    ///   a sibling of its source by construction, so a missing parent means the
    ///   batch is stale rather than that it needs a tree grown for it.
    /// - **A rename the OS refuses is undone.** Completed moves are reversed in
    ///   reverse order, so the refusal can still claim nothing moved. If the undo
    ///   itself fails the context names what stayed renamed: the work is not lost
    ///   (it is on disk under the new name and shows as an untracked row), and the
    ///   stash entry is still parked, so the user has both facts to act on.
    ///
    /// Nothing here touches the index, HEAD or any ref, so — exactly as for
    /// [`GitWrite::restore_from_commit`] — the ref-snapshot undo lane (2.9.4)
    /// cannot undo this write, and the write is designed not to need it.
    fn rename_worktree_paths(&mut self, moves: &[(RepoPath, RepoPath)]) -> Result<(), GitError>;

    /// 「取得此版本」: write one commit's version of each exact path into the worktree
    /// and **nothing else** (DESIGN.md 2.11.4).
    ///
    /// The shape of this method is the whole safety argument, so it is spelled out in the
    /// contract rather than left to the implementation:
    ///
    /// - **Worktree only.** The index is not touched. `git checkout <commit> -- <path>` is
    ///   the obvious command and is wrong: measured on git 2.56.0.windows.2
    ///   (`.tmp/verget/probe8.log` W1/W2) `restore --worktree --source=` leaves a staged
    ///   half intact (`index=[staged-mine]`, status ` M`), while `checkout -- <path>`
    ///   stages what it writes (probe1 case1: `M  a.txt`) — silently promoting the user's
    ///   selection into the commit they were about to make.
    /// - **No ref moves, ever.** This is the structural reason the lane gets its own
    ///   write instead of reusing [`GitWrite::reset_to`]: with no ref movement there is no
    ///   reflog entry, so the ref-snapshot undo lane (2.9.4) cannot undo this write, and
    ///   the *engine* (not the UI) is what has to refuse, confirm, and optionally park the
    ///   work it replaces. See [`crate::domain::restore::assess`].
    /// - **A *pathspec* mismatch is all-or-nothing; an object failure is not.** One call
    ///   naming a present and an absent path exits non-zero and writes nothing
    ///   (`.tmp/verget/probe23.log` X1: rc 1, `a.txt` still `mine-a`; probe24 Y3 repeats it
    ///   with 2 000 present paths and one absent). An implementation must not split a
    ///   rejected batch into per-path retries — a partial restore is the outcome the
    ///   pre-flight exists to prevent.
    ///   But that guarantee is git's argument-position validation, not a transaction. When a
    ///   blob disappears from the object store *mid-batch*, git exits 255 having already
    ///   rewritten the neighbours: probe35 P1 (rc 255,
    ///   `error: unable to read sha1 file of b.txt (<oid>)`) left `a.txt` and `c.txt`
    ///   carrying the source commit's bytes while `b.txt` stayed absent. So `Err` here does
    ///   **not** mean "nothing moved", and an implementation must not promise that in its
    ///   message. It means "the batch is not what the plan said"; the caller may re-run the
    ///   read lane to name the paths that no longer resolve.
    /// - **Empty is refused, not "everything".** An empty payload exits 128 with
    ///   `fatal: you must specify path(s) to restore` (probe23 X2) and a payload of bare
    ///   separators exits 128 with `fatal: empty string is not a valid pathspec` (probe24
    ///   Y4b). Both are safe, but both are crash messages; the session checks
    ///   [`RestoreDecision::EmptySelection`](crate::domain::restore::RestoreDecision::EmptySelection)
    ///   before it ever calls here.
    ///
    /// `Err` must distinguish the classes the failure dialog branches on: an unresolvable
    /// commit (`fatal: could not resolve 'deadbeef'`, probe23 X3) is not a path mismatch
    /// (`error: pathspec '…' did not match any file(s) known to git`, probe23 X1) and
    /// neither is an I/O or repository failure. The two refusals above are *not* reachable
    /// from a correct caller, so mapping them to a specific code is a diagnostic aid, not
    /// the user's path.
    ///
    /// A refusal from the index layer is reachable and is a different story: git exits 128
    /// with `fatal: Unable to create '<repo>/.git/index.lock': File exists.` (probe34 Z4)
    /// because *another* process holds the index. That is the one failure where the cached
    /// in-memory index is provably stale, so an implementation reloads it before returning.
    /// On success it does not: probe36 measured `.git/index` byte-identical and untouched
    /// mtime-wise across a successful `restore --worktree`, which is why the metadata
    /// mismatch that shows up afterwards is a refresh problem, not a corruption one.
    ///
    /// Default `E_NOT_IMPLEMENTED`: the lane is system-git-only, like
    /// [`Self::stash_push_scoped`] — libgit2's checkout has no equivalent of
    /// `--source` + NUL pathspec-from-file, and gix has no write lane (4.12.1).
    fn restore_from_commit(&mut self, _request: &RestoreRequest) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::restore_from_commit"))
    }

    // ---- M4/M5 write capabilities. Implementations use git2 for index work
    // and system git for history-rewriting/materializing operations (4.12.1). ----

    fn create_branch(&mut self, _name: &str, _at: Oid, _checkout: bool) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::create_branch"))
    }

    fn rename_branch(&mut self, _old: &str, _new: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::rename_branch"))
    }

    fn delete_branch(&mut self, _name: &str, _force: bool) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::delete_branch"))
    }

    fn set_upstream(&mut self, _branch: &str, _upstream: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::set_upstream"))
    }

    fn create_tag(
        &mut self,
        _name: &str,
        _at: Oid,
        _message: Option<&str>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::create_tag"))
    }

    fn delete_tag(&mut self, _name: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::delete_tag"))
    }

    fn stash_push(&mut self, _message: &str, _include_untracked: bool) -> Result<Oid, GitError> {
        Err(GitError::not_implemented("GitWrite::stash_push"))
    }

    /// 2.14.1 进阶: scoped push (selected paths) and/or `--keep-index`. A
    /// separate method rather than a wider `stash_push`: libgit2's
    /// `stash_save` has no pathspec parameter at all and gix has no write
    /// lane, so this capability can only be served by the system-git
    /// fallback inside `Git2Repo` (4.12.1, same lane as `reset --keep`).
    /// The plain `stash_push` above stays on libgit2 because it works and
    /// because replacing it would re-validate M1 behaviour for no user
    /// benefit. Default `E_NOT_IMPLEMENTED` keeps every other write
    /// implementation honest.
    ///
    /// Contract: `Ok(oid)` means an entry exists — not merely that git exited 0.
    /// Measured (git 2.56.0.windows.2), a scope that covers only already-committed
    /// paths exits 0 and writes nothing, so an implementation must confirm that an
    /// entry was created (the adapter compares the entry count around the spawn)
    /// and otherwise report `stash.empty_scope`. Returning `Ok` without an entry
    /// would let the UI announce a stash the user cannot find in the list.
    fn stash_push_scoped(&mut self, _request: &StashPushRequest) -> Result<Oid, GitError> {
        Err(GitError::not_implemented("GitWrite::stash_push_scoped"))
    }

    /// Apply (`pop == false`) or pop (`pop == true`) one entry, 2.14.1 操作.
    ///
    /// `Ok(())` covers both a clean apply and a *conflicted* one: a conflict is a
    /// state the caller shows in the banner (2.10.2), and only the status can tell
    /// the two apart, so callers sample the conflict paths around this call (see
    /// `RepoSession::stash_apply`). An implementation must therefore write real
    /// unmerged index stages when it reports a conflict — a lane that reports a
    /// conflict without stages (libgit2's marker merge of a stashed untracked file)
    /// hides a state the user has to resolve.
    ///
    /// Two hard requirements, both measured against git 2.56.0.windows.2:
    /// - **The entry survives every refusal.** git keeps the entry unless it
    ///   exited 0, which is 2.14.1's "pop/apply 冲突 → 不自动丢弃". An
    ///   implementation must not drop the entry on a guess; libgit2 does exactly
    ///   that when a stashed untracked file collides with a tracked one, which
    ///   destroys the only copy of the user's work, and it also refuses an apply
    ///   onto a staged change that git performs (`--keep-index` round trip). The
    ///   adapter is on the system-git lane for these reasons.
    /// - **The exit code is not the answer.** Exit 1 means conflict, but a
    ///   non-zero exit *while* conflicts already exist is a refusal (measured:
    ///   re-running pop against an unmerged index exits 128 with "path … is
    ///   unmerged" and changes nothing). "Conflicts present ⇒ success" would turn
    ///   that refusal into a false success, so an implementation needs the conflict
    ///   paths from *before* the call to decide.
    ///
    /// A selector that names no entry is `stash.not_found`; a selector that is not
    /// `stash@{N}` is `stash.invalid_selector` (the session rejects that shape
    /// before calling).
    fn stash_apply(&mut self, _selector: &str, _pop: bool) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::stash_apply"))
    }

    /// Remove one entry (2.14.1 操作: Drop). A ref/reflog write with no worktree
    /// side effect, so unlike `stash_apply` it has no conflict state: either the
    /// entry is gone or the call fails with `stash.not_found`. Deleting an entry
    /// is the one stash operation that can lose work, so the UI confirms it
    /// (2.10.3) and the engine must never report success without the entry being
    /// removed.
    fn stash_drop(&mut self, _selector: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::stash_drop"))
    }

    fn reset_to(&mut self, _target: Oid, _mode: ResetMode) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::reset_to"))
    }

    /// Reverse one whole commit (2.11.4 `:535`).
    ///
    /// `mainline` is the answer to "which parent is this measured against", and the three
    /// cases have three different answers, measured on git 2.56.0.windows.2
    /// (`crate::domain::merge_pick` module header): a **non-merge** needs no mainline at
    /// all (and git silently ignores one it is given), a **merge without one** is refused
    /// by git with rc 128 *after* the command starts, and a **merge with one** applies the
    /// diff against that parent — `-m 1` and `-m 2` both exit 0 and keep different halves
    /// of the merge, which is exactly why the engine never fills this in itself.
    ///
    /// The parameter is the *request* (`Option<usize>`, 1-based), not a validated
    /// [`crate::domain::merge_pick::Mainline`], and that is forced rather than lazy:
    /// `Mainline::new` validates an index against the commit's parent count, and the parent
    /// count is a repository fact only an implementor can read. A port taking
    /// `Option<Mainline>` would have no way to build its own argument. Validation therefore
    /// lives in the one place holding both numbers — `Plan::decide` inside the adapter.
    ///
    /// Passing `Some` for a commit with fewer than two parents, or an index beyond its
    /// parents, is a caller defect and returns [`E_MERGE_PICK_REFUSED`] without spawning;
    /// `None` on a merge returns [`E_MERGE_PICK_NEEDS_MAINLINE`] the same way. Both
    /// refusals happen **before** the spawn so the caller is never left holding a sequencer
    /// it did not ask for.
    fn revert_commit(
        &mut self,
        _id: Oid,
        _no_commit: bool,
        _mainline: Option<usize>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::revert_commit"))
    }

    /// Reverse **one commit, only `paths`** (DESIGN.md 2.11.4 「可取消勾选
    /// 文件」「Revert Selected Changes」) and leave the result staged.
    ///
    /// Not a variant flag on [`Self::revert_commit`] because `git revert` has no
    /// pathspec at all — measured: `git revert --no-commit --no-edit HEAD~1 -- a.txt`
    /// exits 128 with `fatal: bad revision 'a.txt'`, and `git revert -h` offers no
    /// `--pathspec-from-file`. The subset is a different mechanism (reverse patch,
    /// see [`crate::domain::revert`]), and pretending otherwise turns a hard git error
    /// into a message that blames the user's file list.
    ///
    /// **No sequencer state exists afterwards.** `revert_commit` parks `REVERT_HEAD`,
    /// so `--continue`/`--abort` can pick the operation up; a rejected subset must
    /// therefore be refused *before* the index is touched, because there is nothing to
    /// continue and nothing to abort. This is why the adapter pre-flights with
    /// `apply --reverse --index --check` and why that pre-flight must never gain
    /// `--3way` (measured rc=0 with `Applied patch to '…' with conflicts.` — a gate
    /// that approves the very thing it is supposed to refuse).
    ///
    /// Error contract:
    /// - `E_PATHSPEC_NO_MATCH` / `revert.no_file_changes` — the commit changes none of
    ///   these paths. `pathspec.no_match` is the wrong copy here (D49 ②): the files
    ///   exist, only this commit never touched them.
    /// - `E_REVERT_FAILED` / `revert.failed` — the commit *did* touch them but the
    ///   reversal will not apply cleanly (a later commit edited the content, or the
    ///   work tree has uncommitted edits on a touched file). Distinct on purpose:
    ///   "nothing to do" and "would need a merge" are different answers to the user,
    ///   and one of them is actionable by committing or stashing first.
    /// - `E_PATCH_FAILED` / `patch.failed` — the reversal applied cleanly but produced
    ///   no change at all (e.g. the commit's version of these paths already equals the
    ///   current one). Nothing was staged, so nothing may be committed.
    ///
    /// The returned [`RevertStaged::paths`] can be **wider** than the request; pass it
    /// to the commit lane as the scope.
    fn revert_paths(&mut self, _id: Oid, _paths: &[RepoPath]) -> Result<RevertStaged, GitError> {
        Err(GitError::not_implemented("GitWrite::revert_paths"))
    }

    /// Apply one commit's changes on top of HEAD (2.11.4 `:534`).
    ///
    /// Same mainline contract, and the same refusal codes, as [`Self::revert_commit`] —
    /// including the reason they are refusals rather than git failures: cherry-picking a
    /// merge without `-m` is git's rc 128 `is a merge but no -m option was given`, and
    /// before this parameter existed that text reached the user as a generic
    /// `cherry_pick.failed` with an "already applied / continue / abort" affordance that
    /// had nothing to act on.
    fn cherry_pick(
        &mut self,
        _id: Oid,
        _no_commit: bool,
        _mainline: Option<usize>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::cherry_pick"))
    }

    fn merge(
        &mut self,
        _target: Oid,
        _no_ff: bool,
        _message: Option<&str>,
    ) -> Result<MergeOutcome, GitError> {
        Err(GitError::not_implemented("GitWrite::merge"))
    }

    /// Starts a rebase (interactive when `todo` is supplied). Stops on conflicts.
    fn rebase_onto(
        &mut self,
        _upstream: Oid,
        _new_base: Option<Oid>,
        _todo: Option<&str>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::rebase_onto"))
    }

    fn rebase_continue(&mut self) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::rebase_continue"))
    }

    fn rebase_skip(&mut self) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::rebase_skip"))
    }

    fn rebase_abort(&mut self) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::rebase_abort"))
    }

    fn mark_resolved(&mut self, _paths: &[RepoPath]) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::mark_resolved"))
    }

    /// Resolve conflicts by **removal**: the answer to "how should this conflict be
    /// settled" is "this file is gone", for a path in a delete-side unmerged state.
    ///
    /// This is a separate verb from [`Self::mark_resolved`] because the two cannot
    /// share a command. `mark_resolved` answers "the content in the worktree is the
    /// resolution" and is built from `git add -A`, which on a delete-side conflict
    /// clears the stages and *stages the surviving version*: measured rc 0, stages
    /// empty, and the index row `100644 <surviving blob> 0 <path>` with the file
    /// still on disk (`.tmp/rmlane-1212/out4.log`, both the `UD` and the `DU` arm,
    /// real merges). The operation reports success and commits the opposite of what
    /// the user chose, which is why the removal obligation is a method and not a
    /// flag on the existing one — see
    /// [`RemoveAction::RemovesWithWorktreeDelete`](crate::domain::change::RemoveAction::RemovesWithWorktreeDelete).
    ///
    /// Implementations must refuse a path that is not in a state the domain
    /// resolves by removal ([`ConflictState::removal_policy`](crate::domain::change::ConflictState::removal_policy)),
    /// and must check that against the **index stages**, not a caller's word: the
    /// two states the policy allows (`DU`/`UD`) and the ones it refuses (`UU`/`AA`)
    /// are indistinguishable to anything that only answers "is this path
    /// unmerged", and a guard built on that would delete a file whose conflict was
    /// about content.
    ///
    /// Which of the four candidates an implementation uses is a measured decision,
    /// recorded on the write adapter. The one that is *not* acceptable is
    /// `git rm -f`: identical to the plain form on the two allowed states
    /// (`.tmp/rmlane-1212/out7.log`: rc 0, stages empty, worktree file gone,
    /// `MERGE_HEAD` retained so the merge still needs a continue) but on a path
    /// that is merely dirty and *not* conflicted it destroys the user's edits —
    /// `rc=0`, worktree `gone` — where the plain form refuses with `rc=1`
    /// ("the following file has local modifications") and leaves the file
    /// present (`.tmp/rmlane-1212/out6.log` D2). A guard that ever leaks a
    /// non-conflicted path should fail closed.
    fn resolve_by_removal(&mut self, _paths: &[RepoPath]) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::resolve_by_removal"))
    }

    fn apply_patch(
        &mut self,
        _patch: &str,
        _cached: bool,
        _three_way: bool,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::apply_patch"))
    }

    /// Read-only preview of `apply_patch` (DESIGN.md 2.14.3 "预览"): per-file and
    /// whole-patch verdicts without touching worktree or index.
    ///
    /// It lives on `GitWrite` next to `apply_patch` on purpose: the verdict is
    /// only honest when the *same* engine that will apply the patch computes it,
    /// and the session routes patch traffic through `write` without a read-lane
    /// fallback. Implementations must never mutate; that is a hard requirement,
    /// not a convention (the UI shows this verdict right before asking to write).
    fn preview_patch(
        &mut self,
        _patch: &str,
        _cached: bool,
        _three_way: bool,
    ) -> Result<PatchPreview, GitError> {
        Err(GitError::not_implemented("GitWrite::preview_patch"))
    }

    fn reword(&mut self, _id: Oid, _message: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::reword"))
    }

    /// Rewrites history by dropping `id` and its subtree below it.
    fn drop_commit(&mut self, _id: Oid) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::drop_commit"))
    }

    /// Remove **one commit's changes to `paths` only**, leaving the commit (and the
    /// rest of its content) in place — DESIGN.md 2.11.4
    /// 「Drop Selected Changes … 采纳（随 Drop）」.
    ///
    /// ## Why this is not `git <something>`
    ///
    /// There is no git command for it. `git rebase -i` offers `edit`, and a stop
    /// leaves the commit's own content checked out — so the shape is: stop at the
    /// commit, reverse-apply the subset (the same gate + patch primitive the revert
    /// lane uses, [`crate::domain::revert`]), amend, continue. Everything hard about
    /// this operation is in the details that git leaves to the caller, which is why
    /// the decision lives in [`crate::domain::history`] and the probes
    /// (`.tmp/probe92/94/95/97/99/100*.log`) are cited there rather than re-derived
    /// at the call site. The three that decide the shape:
    ///
    /// - A selection covering **every** path the commit touched empties it, and an
    ///   emptying `commit --amend` is refused outright (rc 1, probe97 CASE A) while
    ///   `rebase --skip` at that stop silently replays the *original* commit and
    ///   exits 0 (probe97: `count=3`). So [`SubsetScope::Complete`] is routed to
    ///   [`Self::drop_commit`] — "remove everything this commit did to these files"
    ///   *is* a drop — and only a [`SubsetScope::Partial`] selection reaches the
    ///   amend, where the amended tree provably still differs from the parent's.
    /// - `rebase -i` refuses a dirty index or work tree (rc 1, probe92 CASE 2/3) and
    ///   destroys merges inside the replay range unless `--rebase-merges` is used,
    ///   which with a hand-injected todo destroys them anyway (probe94 CASE H).
    ///   Hence the [`crate::domain::history::rewrite_refusal`] pre-flight, which is
    ///   also wired into [`Self::drop_commit`] and [`Self::reword`].
    /// - Untracked files must **not** refuse the operation: probe100 CASE B measured
    ///   `rebase -i` succeeding with `?? junk.txt` present, so
    ///   [`crate::domain::history::RewriteState`] is built from `git diff --cached
    ///   --quiet` / `git diff --quiet` and never from a status listing. probe101 CASE A/B
    ///   measured both oracles on an *unborn* HEAD (rc 0 when nothing is staged, rc 1 with
    ///   `A  a.txt` staged), so no unborn special case is needed to read them — while
    ///   `git diff --name-only HEAD` there dies with rc 128, which is why the state read
    ///   uses the `--quiet` forms and never names HEAD.
    /// - A **live sequencer** refuses on its own, because it is the one state no diff can
    ///   see: at an `edit` stop the index is clean, yet `git commit --amend --no-edit`
    ///   exits **0** and rewrites the stopped commit another operation owns (probe102 CASE
    ///   B: `[detached HEAD 959c651] c2`). A parked merge is included — `commit --amend`
    ///   refuses it with a raw `fatal: You are in the middle of a merge -- cannot amend.`
    ///   whether or not it conflicted (probe102 CASE C/D). Read from `.git/rebase-merge`,
    ///   `.git/rebase-apply`, `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, the same
    ///   five probes [`Self::continue_operation`] dispatches on.
    ///
    /// ## Conflicts and failure states
    ///
    /// Replaying the commits above the target can conflict. That is a supported
    /// product state (2.10.2): the sequence stays parked, the snapshot carries
    /// `GitOpStateDto.rebase` and the conflict banner offers Continue/Skip/Abort —
    /// the same contract [`Self::drop_commit`] already has, so this method returns
    /// `Ok` for it too. Every *other* refusal runs `rebase --abort` first, measured
    /// restorative in both places it was reachable (probe99 CASE A: gpg refusal at
    /// `--continue`, then `abort rc=0` and `log=[c3 c2 c1 ]`; CASE B3: hook refusal
    /// at the stop, same result). Aborting is safe here and only here because the
    /// pre-flight guarantees the only content at the stop is our own reversal — the
    /// user had nothing uncommitted.
    ///
    /// Signing is **honoured, never overridden**: no spawn of this lane passes
    /// `-c commit.gpgsign=false` or `-S`. `git rebase` has no `--gpg-sign` flag at all
    /// (probe99: `rebase gpg flags: []`), a `--continue` re-reads config in its own
    /// process, and our own commit lane signs when the user asks for it — a rewrite
    /// that quietly produced unsigned descendants of signed commits would be the more
    /// expensive bug. A repository whose signing setup is broken therefore fails at
    /// the first rewritten commit; that failure aborts, and its diagnosis
    /// ([`E_GPG_FAILED`] → open the signing settings) is the actionable half.
    ///
    /// Hooks are **not** bypassed either, because the product's commit policy says a
    /// commit runs the project's hooks (D60). This inherits one asymmetry from the
    /// sequencer, measured in probe99 CASE B: the amend at the `edit` stop runs
    /// `pre-commit` and `commit-msg`, while the replayed `pick`s of the descendants
    /// run none. A hook refusal at the stop aborts and restores.
    ///
    /// Error contract:
    /// - `drop.unborn` / `drop.not_in_history` / `drop.only_commit` /
    ///   `drop.merge_in_history` / `drop.index_dirty` / `drop.worktree_dirty` /
    ///   `drop.conflicts` — the pre-flight ([`crate::domain::history::RewriteRefusal`]);
    ///   nothing spawned. A live sequencer also refuses before any spawn, but reuses the
    ///   classifier's own key `error.operation_in_progress` / [`E_OPERATION_IN_PROGRESS`]
    ///   because that code is the one the failure dialog already pairs with the
    ///   continue/abort notice — see [`crate::domain::history::RewriteRefusal::error_code`].
    /// - `E_PATHSPEC_NO_MATCH` / `revert.no_file_changes` — this commit changes none of
    ///   these paths (empty listing, or a selected path it never touched). Same answer
    ///   as the revert lane for the same reason (D49 ②): the files exist, the commit
    ///   simply did not touch them.
    /// - `E_DROP_PARTIAL_FAILED` — the sequence was aborted and the repository
    ///   restored; the message key carries the reason (hook output, signing, identity).
    /// - `E_REBASE_CONFLICT` / `rebase.stopped_on_conflict` is *not* an error here: a
    ///   replay conflict is returned as `Ok` with the banner taking over.
    fn drop_commit_paths(
        &mut self,
        _id: Oid,
        _paths: &[RepoPath],
    ) -> Result<DropChanges, GitError> {
        Err(GitError::not_implemented("GitWrite::drop_commit_paths"))
    }

    /// Writes `user.name`/`user.email` to the repository or global config.
    fn set_identity(
        &mut self,
        _name: &str,
        _email: &str,
        _scope: IdentityScope,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::set_identity"))
    }

    /// Moves a local branch ref without checking it out (safe undo restores the
    /// recorded ref snapshot; 2.9.4).
    fn set_branch_target(&mut self, _name: &str, _target: Oid) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::set_branch_target"))
    }

    /// Concludes the current merge / cherry-pick / revert (conflicts resolved).
    /// Returns the resulting commit id when one is created.
    fn continue_operation(&mut self, _message: Option<&str>) -> Result<Oid, GitError> {
        Err(GitError::not_implemented("GitWrite::continue_operation"))
    }

    /// Aborts the current merge / rebase / cherry-pick / revert, restoring the
    /// pre-operation worktree.
    fn abort_operation(&mut self) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWrite::abort_operation"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushOutcome {
    Pushed,
    NoUpstream {
        remote: Option<String>,
        branch: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushReport {
    pub outcome: PushOutcome,
    pub upstream: Option<Upstream>,
}

/// Network sync lane: system git (credentials/ssh-agent/proxy), never libgit2
/// (DESIGN.md D3, 4.12.3). Error codes: push.auth_failed / push.rejected /
/// push.failed.
pub trait GitSync: Send {
    /// Points this lane at the repository's credential handle. Called exactly once,
    /// while the session is being opened, before the lane can serve any operation.
    ///
    /// This is deliberately *not* the setter
    /// [`crate::domain::credentials::CredentialSource`]'s docs warn against. That
    /// warning is about a *secret* being set and then read by whichever operation
    /// happens to spawn next; what is installed here is behaviour plus a keyed store
    /// that belongs to this repository for the lane's whole life, so there is no
    /// window in which a second tab's push could pick up a first tab's credential —
    /// the lookup happens inside the spawn, against the URL that spawn is about to
    /// contact.
    ///
    /// Takes `&mut self`: a lane is owned by exactly one session, so a shared
    /// reference is enough to *read* the handle during a spawn while replacing it
    /// requires the ownership the session already has.
    fn attach_credentials(&mut self, _handle: Arc<crate::domain::credentials::CredentialHandle>) {}

    /// Hands this lane the 「运行 Git hooks」 policy it consults before a spawn that can run
    /// the repository's hooks — today the `pull` / Update merge arm.
    ///
    /// The same setter as [`GitWrite::attach_hook_policy`], repeated on this trait rather
    /// than shared through a base trait because the two lanes are constructed and attached
    /// independently (a tooling lane can have a writer and no network, or the reverse) while a
    /// session either has the policy for both or for neither.
    ///
    /// It exists because the network lane's answer and the write lane's answer must be the
    /// *same mechanism*. Measured on git 2.56.0.windows.2 (`.tmp/pullhooks-1212/EVIDENCE.md`):
    /// the flag this lane used before it existed, `--no-verify`, leaves `post-merge` firing on
    /// a divergent pull and silences nothing at all on a fast-forward or a `--squash` — so with
    /// the global switch off, the merge button stopped the repository's code while the Update
    /// button still ran it. One cell is what lets one switch mean one thing on both lanes.
    ///
    /// Default no-op for the same reason [`GitWrite::attach_hook_policy`]'s is: a fake does
    /// not spawn git, so there is no hook surface to police, and an unattached lane resolves
    /// through [`crate::domain::hooks::HookPolicy::resolve`] with `None` — the documented
    /// baseline rather than a guess.
    fn attach_hook_policy(&mut self, _policy: crate::domain::hooks::HookPolicy) {}

    /// Installs the cancellation token for the operation about to run, replacing
    /// whatever was installed before.
    ///
    /// Per operation, unlike [`Self::attach_credentials`]: a Stop press must affect the
    /// fetch the user pressed Stop *on*, not the next one to reach this lane. The
    /// session mutex serialises the two calls, so the token a spawn reads is always its
    /// own operation's. A lane that never gets a token keeps a fresh, unset one —
    /// "nobody pressed Stop", which is the only safe default.
    ///
    /// A raw flag rather than [`crate::app::jobs::Cancellation`]: `ports` sits below
    /// `app`, and the token type is an app-layer convenience with the same contents.
    fn set_cancellation(&mut self, _cancelled: Arc<std::sync::atomic::AtomicBool>) {}

    /// Installs the execution-trace sink for the operation about to run, replacing
    /// whatever was installed before — the same per-operation convention as
    /// [`Self::set_cancellation`], for the same reason: a sink installed once per session
    /// would attribute the *next* operation's output to the job whose detail pane the user
    /// is reading (DESIGN.md 4.12.8 「记录所有 shell 调用」).
    ///
    /// The default ignores the sink, i.e. that adapter records nothing. That is honest for
    /// the libgit2/gix lanes, which do not spawn a shell at all — there is no command line
    /// to report. An adapter that *does* spawn must accept a sink, because the alternative
    /// (each spawn call site reaching for a store) is exactly the "each site remembers"
    /// failure this port exists to remove.
    ///
    /// [`crate::domain::trace::TraceSink`] rather than a store handle: the disabled state
    /// must be representable, since most spawns in a running app belong to no job.
    fn set_trace_sink(&mut self, _sink: crate::domain::trace::TraceSink) {}

    fn push(
        &mut self,
        branch: &str,
        remote: Option<&str>,
        set_upstream: bool,
    ) -> Result<PushReport, GitError>;

    fn upstream_of(&self, branch: &str) -> Result<Option<Upstream>, GitError> {
        let _ = branch;
        Err(GitError::not_implemented("GitSync::upstream_of"))
    }

    // ---- M4 network/admin capabilities ----

    /// Fetches one remote, or every remote when `remote` is `None`.
    ///
    /// Returns the same [`FetchOutcome`] as [`Self::fetch_all`] because a single-remote
    /// fetch can be interrupted too — the honest answer to "fetch origin, then Stop" is
    /// `Cancelled`, not an error and not success.
    fn fetch(&mut self, _remote: Option<&str>) -> Result<FetchOutcome, GitError> {
        Err(GitError::not_implemented("GitSync::fetch"))
    }

    /// Removes remote-tracking refs that no longer exist on the remote
    /// (`git remote prune`), or reports what that removal would touch when
    /// `dry_run` is set — DESIGN.md 2.9.7 「是否清理已删除分支」.
    ///
    /// Deliberately separate from [`Self::fetch`] even though `fetch --prune` does the
    /// same removal as a side effect: the Update Project dialog needs a *report* of
    /// exactly which refs went away before and after the user consents, and a prune
    /// folded into a fetch cannot answer "what would go?" at all. The lane also must
    /// not download, which a fetch cannot promise.
    ///
    /// `None` means every configured remote (the [`Self::fetch`] convention); the
    /// adapter loops per remote rather than asking git for a batch, for the credential
    /// and option-injection reasons documented on [`Self::fetch_all`].
    ///
    /// Returns the remote-tracking ref names git itself printed (`origin/feature`
    /// style). An empty vec is a real answer, not a parse failure: measured on git
    /// 2.56.0.windows.2 (`.tmp/updateprobe-1210b/logs/q2c.log`), a repo with nothing
    /// stale prints 0 bytes on both streams and exits 0. In the `None` form the first
    /// remote that fails aborts the whole call with that remote's error: a `Vec`
    /// cannot carry a partial-failure shape, and returning the refs that *were*
    /// pruned as though the run were complete is the lying-success shape this project
    /// forbids. A repo with no configured remotes returns empty without spawning —
    /// `git remote prune` requires a name (the usage banner in
    /// `.tmp/updateprobe-1210b/logs/q2a.log` shows the positional as required;
    /// measured: no positional exits 129), so the empty-config case cannot be
    /// delegated.
    fn remote_prune(
        &mut self,
        _remote: Option<&str>,
        _dry_run: bool,
    ) -> Result<Vec<String>, GitError> {
        Err(GitError::not_implemented("GitSync::remote_prune"))
    }

    /// Every local branch with its configured upstream and git's tracking bracket,
    /// verbatim. The `track` field is exactly what `git branch -vv` prints in its
    /// bracket, and it needs a prior [`Self::fetch`] to mean what the dialog claims:
    /// after a remote deletes a branch, the listing still shows the *empty* bracket
    /// while the stale tracking ref exists locally (measured,
    /// `.tmp/updateprobe-1210b/logs/q1d.log`) and only prints `[gone]` once a prune
    /// or fetch has dropped that ref (`q3b.log`). The Update Project order — prune,
    /// then this listing — is therefore load-bearing; deriving "gone" from a
    /// ref-presence probe here would be this tool's definition instead of git's.
    fn list_branch_tracking(&mut self) -> Result<Vec<BranchTrackRow>, GitError> {
        Err(GitError::not_implemented("GitSync::list_branch_tracking"))
    }

    /// Completes a shallow clone: `git fetch --unshallow`, downloading the
    /// history that `--depth` originally withheld (DESIGN.md 2.10.4
    /// 「浅克隆缺对象 → Fetch --unshallow」).
    ///
    /// A method of its own rather than an options struct on [`Self::fetch`],
    /// because the two are not the same operation with a flag: an ordinary fetch
    /// is incremental, repeatable and cheap, while an unshallow is a
    /// one-time, potentially multi-gigabyte download that git *refuses* to run
    /// twice (`fatal: --unshallow on a complete repository does not make
    /// sense`, measured rc 128 in `.tmp/shallowprobe4.sh`). Folding that into
    /// `fetch` would hide a state change behind a boolean and make the refusal
    /// look like a fetch bug.
    ///
    /// `remote` names the remote to unshallow from; `None` lets git use the
    /// branch's default, which is the shape measured to work (`fetch --prune
    /// --unshallow` with no positional, rc 0). Callers reaching this from
    /// [`crate::domain::errorscan::Recovery::FetchUnshallow`] pass the remote
    /// that refused the push — that remote is the one whose history the push
    /// needed.
    fn unshallow(&mut self, _remote: Option<&str>) -> Result<FetchOutcome, GitError> {
        Err(GitError::not_implemented("GitSync::unshallow"))
    }

    /// Fetches every configured remote (2.11.1) and reports what actually happened.
    ///
    /// One method with an honest return, rather than a plain variant plus a
    /// "reporting" variant: the two would be the same spawn answering the same question
    /// in two shapes, and the shape a caller happens to pick would decide whether the
    /// user is told that half of their remotes failed. Every caller gets the breakdown
    /// and ignores it if it does not need it — including the auto-fetch tick, whose
    /// partial result belongs in the log.
    ///
    /// `progress` is called before each remote is contacted as `(index, total,
    /// remote_name)`. The callback exists because "fetch every remote" is one spawn per
    /// remote (see [`crate::domain::credentials`]'s host gate): with several remotes the
    /// user needs to know which one stalled, and without a callback the task center
    /// cannot drive a progress bar from a single port call.
    fn fetch_all(&mut self, _progress: RemoteProgress<'_>) -> Result<FetchOutcome, GitError> {
        Err(GitError::not_implemented("GitSync::fetch_all"))
    }

    /// A remote's effective URL as git itself resolves it (`git remote get-url`), so
    /// `insteadOf` rewrites are applied. The credential layer needs this form: a
    /// credential keyed on the *configured* URL would be looked up for a host git
    /// never contacts.
    ///
    /// Return it to the UI only through [`crate::domain::urlmask`]: a URL may
    /// legitimately contain `user:token@` (4.10).
    fn remote_url(&self, _remote: &str) -> Result<String, GitError> {
        Err(GitError::not_implemented("GitSync::remote_url"))
    }

    /// Hands a credential to (or retracts one from) git's own helper chain, which is
    /// what "存 keyring" in 2.10.4 means: the OS credential store belongs to the
    /// user's helper (GCM, osxkeychain, …), and going through git is the only way to
    /// write it without inventing a second, incompatible store.
    ///
    /// `payload` is a record from [`crate::domain::credentials::credential_input`] and
    /// `verb` is a [`crate::domain::credentials::CredentialOperation::git_verb`]. The
    /// name says payload, not credential, because the adapter must never have to know a
    /// secret's shape: it pipes these bytes to git's stdin and drops them.
    ///
    /// `scope` decides which of git's helper chains the record is delivered to. It is a
    /// parameter rather than an adapter decision because only the caller knows the
    /// product setting: the repository's own config is never one of the choices
    /// ([`crate::domain::credentials::CredentialHelperScope`]).
    ///
    /// Success means git accepted the record — **not** that anything was persisted, so
    /// pair it with [`GitSync::credential_present`] before claiming a save.
    fn run_credential_protocol(
        &self,
        _verb: &str,
        _payload: &[u8],
        _scope: crate::domain::credentials::CredentialHelperScope,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented(
            "GitSync::run_credential_protocol",
        ))
    }

    /// Asks the same helper chain whether it holds an entry for a target, using a
    /// record from [`crate::domain::credentials::credential_query`].
    ///
    /// The point is honesty about a save: `credential approve` exits 0 whether or not a
    /// helper stored anything (measured on git 2.56), so "已保存" cannot be derived from
    /// the write's own status. The query carries no username and no secret, and only the
    /// presence of a `username=` answer is inspected — never the secret half — so this
    /// call is safe to make against a helper whose entries this process must not read
    /// (4.10).
    ///
    /// Returns `Ok(false)` for "no helper, or none answered". An `Err` means the probe
    /// could not run at all, which the caller must not report as "not stored".
    fn credential_present(
        &self,
        _query: &[u8],
        _scope: crate::domain::credentials::CredentialHelperScope,
    ) -> Result<bool, GitError> {
        Err(GitError::not_implemented("GitSync::credential_present"))
    }

    /// Reads `credential.helper` from git's own config *files*, system and user kept
    /// apart, so the caller can decide which chain a save should target.
    ///
    /// Needed because the answer cannot come from a merged read: the effective list also
    /// contains the repository's own entry, and aiming a save at that is what
    /// [`crate::domain::credentials::CredentialHelperScope`] exists to prevent. It also
    /// cannot be assumed: a machine whose only helper lives in the system config needs
    /// `WithSystem`, and guessing wrong produces a save that silently persists nothing.
    fn credential_helper_inventory(
        &self,
    ) -> Result<crate::domain::credentials::HelperInventory, GitError> {
        Err(GitError::not_implemented(
            "GitSync::credential_helper_inventory",
        ))
    }

    /// Runs one inbound update and names what it integrated.
    ///
    /// The `Ok` payload is the remote-tracking ref the run was told to integrate —
    /// `refs/remotes/<remote>/<branch>` — which is what the 「更新后在 Log 顶部显示
    /// incoming 摘要」 strip of DESIGN.md 2.10.1 resolves to the far end of its commit
    /// range. It can only come from this lane: the ref is whichever one git was actually
    /// asked to merge, rebase onto or reset to, and by the time the command layer looks,
    /// HEAD has moved, so re-deriving it would be a second answer to a question this
    /// method already settled. `FETCH_HEAD` is not a substitute, for three measured
    /// reasons (`.tmp/inctip-1212/tip.log`, `stale.log`, `sq2.log`): a whole-remote fetch
    /// writes several entries there, an ad-hoc branch whose fetch refspec does not cover
    /// it writes *nothing* but `FETCH_HEAD` (`refs/remotes/origin/side` stayed
    /// unresolvable after a rc-0 `git pull origin side`), and the tracking ref *is* what
    /// `reset --hard` targeted, so the two endpoints cannot disagree. It is also the
    /// stable name — `--squash` leaves HEAD where it was and `--rebase` rewrites it, yet
    /// both leave the tracking ref equal to the integrated tip (measured, all four
    /// shapes `tracking == FETCH_HEAD` with `behind(tracking)` equal to the true inbound
    /// count).
    ///
    /// `None` means the lane ran and cannot name a ref: no upstream and no explicit
    /// target. The caller resolves the name through the read lane and treats "does not
    /// resolve" as the same absence — which is the honest answer rather than "zero
    /// commits arrived" (D34).
    fn pull(
        &mut self,
        _options: PullOptions,
        _remote: Option<&str>,
        _branch: Option<&str>,
    ) -> Result<Option<String>, GitError> {
        Err(GitError::not_implemented("GitSync::pull"))
    }

    /// Push with the dialog's options (2.11.3): force-with-lease, tags and an
    /// optional target remote branch.
    ///
    /// `remote_branch` is the name on the remote side. `None` keeps the historical
    /// behaviour (the local branch's name, or the configured upstream branch).
    /// `Some(target)` with `target != branch` pushes
    /// `refs/heads/<branch>:refs/heads/<target>`; with `target == branch` the
    /// ordinary single-name refspec is used. An explicit target is pushed even
    /// when the local branch has no upstream (`set_upstream` still decides
    /// whether tracking is written). Implementations must not silently ignore
    /// the target — the default returns `not_implemented` rather than pushing
    /// somewhere else.
    fn push_with(
        &mut self,
        branch: &str,
        remote: Option<&str>,
        set_upstream: bool,
        force_with_lease: bool,
        tags: TagPushMode,
        remote_branch: Option<&str>,
    ) -> Result<PushReport, GitError> {
        if force_with_lease || !matches!(tags, TagPushMode::None) || remote_branch.is_some() {
            return Err(GitError::not_implemented("GitSync::push_with"));
        }
        self.push(branch, remote, set_upstream)
    }

    fn remotes(&self) -> Result<Vec<RemoteConfig>, GitError> {
        Err(GitError::not_implemented("GitSync::remotes"))
    }

    fn add_remote(&mut self, _remote: &RemoteConfig) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSync::add_remote"))
    }

    fn remove_remote(&mut self, _name: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSync::remove_remote"))
    }

    fn rename_remote(&mut self, _old: &str, _new: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSync::rename_remote"))
    }

    fn set_remote_url(&mut self, _name: &str, _url: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSync::set_remote_url"))
    }

    /// Push All up to Here (2.11.3): pushes a specific commit as the branch tip.
    ///
    /// `remote_branch` is the remote-side name; `None` targets `<branch>`, and
    /// `Some(target)` with `target != branch` pushes
    /// `<commit>:refs/heads/<target>`. With force-with-lease the lease is taken
    /// against that target's live remote tip (`ls-remote`), never the local
    /// tracking ref: an explicit target need not have one.
    fn push_commit(
        &mut self,
        _remote: Option<&str>,
        _commit: Oid,
        _branch: &str,
        _force_with_lease: bool,
        _remote_branch: Option<&str>,
    ) -> Result<PushReport, GitError> {
        Err(GitError::not_implemented("GitSync::push_commit"))
    }

    /// Pushes one tag to the default remote (2.4.1 tag context menu). Tags are
    /// annotations of history, so this never moves a branch or the upstream.
    fn push_tag(&mut self, _remote: Option<&str>, _tag: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSync::push_tag"))
    }

    /// Deletes one branch on a remote (2.4.1 remote branch context menu).
    ///
    /// This is a *push*, not a separate transport: git has no "delete" protocol
    /// operation -- `git push <remote> :refs/heads/<branch>` (empty source
    /// refspec) is how a remote ref is removed -- so the port keeps the same
    /// push vocabulary (`PushReport`) as `push_tag` and the sync lane reports
    /// auth/network/rejection failures identically.
    ///
    /// The port exposes the *intent* (which remote, which branch) rather than a
    /// caller-built refspec string: the ref layout (`refs/heads/`) is a git
    /// implementation detail the adapter owns, and an intent API lets every
    /// adapter validate the name and choose safe argument forms instead of
    /// trusting a pre-concatenated spec.
    fn delete_remote_branch(
        &mut self,
        _remote: Option<&str>,
        _branch: &str,
    ) -> Result<PushReport, GitError> {
        Err(GitError::not_implemented("GitSync::delete_remote_branch"))
    }

    /// Git console (2.9.8): runs a user-typed git command with an argument
    /// array (never a shell), capturing stdout/stderr. The app enforces the
    /// repository trust gate before calling this.
    fn console(&self, _args: &[String]) -> Result<ConsoleOutput, GitError> {
        Err(GitError::not_implemented("GitSync::console"))
    }

    /// One-click repair (DESIGN.md 2.10.4 「可一键修复」): writes one allowlisted
    /// setting and reports what is then in effect.
    ///
    /// The parameter is a [`crate::domain::repair::ConfigRepair`] rather than a
    /// `(setting, value)` pair, and that is the whole safety property: the struct's
    /// value field is private, so the only instances in the process come from the
    /// allowlist in `domain::repair`. A renderer cannot reach this method with an
    /// arbitrary key even through a hand-written IPC payload — the command layer
    /// re-derives the repair from the diagnosis and refuses anything off the list
    /// with [`E_CONFIG_UNSAFE`] before an adapter is involved.
    ///
    /// The repository the *adapter* is bound to is the one written, and for
    /// `safe.directory` it is the adapter's own root that is written (see
    /// [`crate::domain::repair::RepairValue::SessionRoot`]) — never a path from the
    /// request, which would let a crafted repository decide what lands in the
    /// user's global config.
    fn apply_config_repair(
        &mut self,
        _repair: ConfigRepair,
    ) -> Result<ConfigRepairOutcome, GitError> {
        Err(GitError::not_implemented("GitSync::apply_config_repair"))
    }

    /// Reads back the values of the key one repair writes, in the scope that repair
    /// uses (single effective value for a repository scope, every entry of the list
    /// for [`crate::domain::repair::ConfigScope::GlobalAppend`]).
    ///
    /// Exposed as a *read* because the write lane has to decide whether the write
    /// would change anything before performing it: measured, a duplicate
    /// `safe.directory` entry makes the value undeletable with the obvious command
    /// (rc 5 `has multiple values`), so "just add it again" is a destructive
    /// default. An empty `Vec` means unset, which is the common case.
    ///
    /// Takes the [`ConfigRepair`] rather than a key/scope pair so the read lane is
    /// as narrow as the write lane: there is no generic config *read* on this port
    /// for a caller (or a future IPC surface) to widen into "dump the user's
    /// configuration". Settings the panels legitimately display go through their own
    /// typed view (see [`crate::domain::eol::EolConfig`]).
    fn repair_values(&self, _repair: ConfigRepair) -> Result<Vec<String>, GitError> {
        Err(GitError::not_implemented("GitSync::repair_values"))
    }

    /// Object-database integrity scan behind the `recovery.run_fsck` action
    /// (DESIGN.md 2.10.4 「对象损坏 → 运行 fsck / 重新克隆」).
    ///
    /// Connectivity-only, and the reasoning for that flag is measured rather than
    /// stylistic: the corrupted-object probe (2026-12, git 2.56.0.windows.2) showed
    /// `git fsck --connectivity-only` printing the same four error lines and the
    /// same rc 128 as the unqualified `git fsck`, while the full scan additionally
    /// walks every tree and blob — minutes on a real repository, for a dialog where
    /// the user wants to know "is my object database usable". `--connect-only` (the
    /// plausible-looking abbreviation) is not a flag: measured rc 129 with a usage
    /// dump.
    fn fsck(&self) -> Result<FsckOutput, GitError> {
        Err(GitError::not_implemented("GitSync::fsck"))
    }

    /// Two `stat`s on the commit-graph artefacts ([`GraphArtefact`]) — DESIGN.md 4.5
    /// 「依赖仓库内的 `commit-graph` 文件（缺失时后台生成）」.
    ///
    /// Filesystem only, by decision rather than convenience: the two queries that would answer
    /// "is the graph good" *inside* git measured 1 487-2 218 ms (`verify`) and rc 129 (`read` does
    /// not exist), and this runs on the shell's 60-second maintenance tick where the whole feature
    /// must stay free when there is nothing to do.
    ///
    /// The error rule is the one that keeps a write honest: `Ok` is reserved for a listing the lane
    /// actually produced, and a lane that cannot look — no permission on `objects/info`, a
    /// repository that is mid-`gc`, an engine with no filesystem view — answers
    /// [`Err(GitError::not_implemented)`](GitError::not_implemented) or the real IO error. The policy
    /// treats either as "no evidence" and writes nothing, which is why a lane must never report an
    /// unreadable artefact as [`GraphArtefact`]'s all-`None`: that shape means "provably absent" and
    /// authorises creating a file in somebody's `.git` on a guess.
    fn graph_artefact(&self) -> Result<GraphArtefact, GitError> {
        Err(GitError::not_implemented("GitSync::graph_artefact"))
    }

    /// Write the repository's commit-graph so history walks stop costing O(仓库)
    /// (DESIGN.md 4.5; measured 621 ms → 19 ms for a 1 000-row walk over 244 000 commits).
    ///
    /// CLI-only, like [`GitSync::fsck`] and [`GitSync::probe_host_key`]: the argv
    /// `commit-graph write --reachable` is the measured behaviour of this feature (artefact size
    /// law, write cost model, and the `--split`/non-split interaction that decides the mode), and
    /// the policy's *decision* is not here at all — it is
    /// [`crate::domain::commitgraph::WalkEvidence::wants_write`]. An adapter answers this only when
    /// the domain has already justified the cost.
    ///
    /// ## Why non-split, and why the chain is left alone
    ///
    /// `--split` was measured writing a chain over a single-file graph as a 17-32 ms no-op that
    /// exits 0, and the reverse (plain `write --reachable` over a repository with a chain
    /// directory) **destroys that chain**: 498 806 commits, `write --reachable --split` leaves
    /// `commit-graphs/` with 2 files and one chain line, the following plain write leaves
    /// `commit-graphs/` **empty** and puts all 29 929 472 bytes in `objects/info/commit-graph`
    /// (probe 11 C, git 2.56.0.windows.2). That is a repository-level data event, not a cache miss:
    /// chain layers are what `git gc`, a bare shared repository, or a server-side pipeline may own.
    /// So this method must refuse whenever [`GraphState::Chain`] is present, and the mode is never
    /// chosen at runtime to match what it finds — a policy that adopted "whatever is there" is what
    /// deleted the chain in the measurement.
    ///
    /// What the same probe rules *out* as damage: an empty `commit-graphs/` directory, or a
    /// `commit-graph-chain` listing no layers, beside a valid single file. Both read at the graphed
    /// rate (221 ms and 225 ms for `rev-list --count HEAD` over 498 806 commits, against 1 185-1 259
    /// ms ungraphed), so git falls through to the single file and the state is healthy. Re-running
    /// the write on that state converges rather than churns (probe 11 D: same shape, still graphed).
    ///
    /// ## What success means
    ///
    /// Never the exit code. Measured, `core.commitGraph=false` makes this argv warn, write nothing
    /// and exit 0, and a no-op over an existing graph exits 0 too. The adapter re-stats after the
    /// spawn and reports [`CommitGraphWrite`] accordingly; a caller must treat only
    /// [`CommitGraphWrite::Written`] as "the file is there now".
    ///
    /// Takes `&self` because the artefact is a cache: no ref, index or work-tree state changes, so
    /// a maintenance write must not have to be the owner of the session's write lane to happen.
    ///
    /// [`GraphState::Chain`]: crate::domain::commitgraph::GraphState::Chain
    fn write_commit_graph(&self) -> Result<CommitGraphWrite, GitError> {
        Err(GitError::not_implemented("GitSync::write_commit_graph"))
    }

    /// Ask an ssh remote what host key it offers *today*, for the host-key
    /// decision dialog behind the `recovery.review_host_key` action
    /// (DESIGN.md 2.11).
    ///
    /// CLI-only like the repair trio and [`GitSync::fsck`]: the probe is
    /// `ssh-keygen -F` + `ssh-keyscan` + `ssh-keygen -l`, i.e. the user's own
    /// OpenSSH tooling, which the libgit2/gix lanes neither ship nor could
    /// reproduce — and a wrong implementation here is a security failure, not
    /// a cosmetic one. The default therefore is `not_implemented`, and the
    /// session translates that like [`E_REPAIR_UNAVAILABLE`] does for repairs.
    ///
    /// The one network step consults the port's cancellation flag (see the
    /// inherent `CliSync::probe_host_key`), which is why the router runs it as
    /// a cancellable job like `fetch`.
    fn probe_host_key(
        &self,
        _remote: &str,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, GitError> {
        Err(GitError::not_implemented("GitSync::probe_host_key"))
    }

    /// Append one user-accepted known_hosts line, evicting a changed key for
    /// the same pattern first (DESIGN.md 2.11).
    ///
    /// Not a read: this is the only lane in the whole app that writes to a
    /// file under the user's `~/.ssh`, which is exactly why the UI cannot call
    /// it speculatively — only from the dialog that shows the fingerprint.
    /// Local and fast (two keygen calls plus one append), so it runs inline
    /// like the repair writes rather than as a job.
    fn record_host_key(&self, _line: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSync::record_host_key"))
    }
}

/// Clone is repository-less (2.11.1), so it is a separate port.
///
/// The repository-less host-key pair lives here too for the same structural reason:
/// they are the only two operations the app must be able to perform *before* a
/// repository exists, and putting them anywhere else would make the clone dialog
/// depend on a session it cannot have.
pub trait GitClone: Send {
    /// Points this clone at the process-wide credential policy (2.10.4). Called once
    /// by the router right after the factory runs, with a handle whose `repo_id` is
    /// `None` — there is no repository to key a session store against yet.
    ///
    /// Same shape as [`GitSync::attach_credentials`] and the same reason: the
    /// alternative, a constructor argument, would put the policy cell in
    /// [`crate::app::CloneFactory`]'s signature and make every test fake carry a
    /// credential type it never exercises. A lane with no handle clones with git's own
    /// chain, which is the pre-feature behaviour and the honest tooling default.
    fn attach_credentials(&mut self, _handle: Arc<crate::domain::credentials::CredentialHandle>) {}

    /// Installs the cancellation flag for the clone about to run, replacing whatever was
    /// installed before — same contract as [`GitSync::set_cancellation`], with one
    /// difference: this port is `&self` (the clone methods are `&self`), so an adapter
    /// needs interior mutability rather than the ownership `GitSync` has.
    ///
    /// The default ignores the flag, i.e. an adapter that cannot interrupt a child clones
    /// to completion. That is honest only for adapters that really cannot — a lane built
    /// from [`crate::adapters::cli`] always accepts one, because clone is the longest
    /// network operation in the app (2.11.1 "进度可取消").
    fn set_cancellation(&self, _cancelled: Arc<std::sync::atomic::AtomicBool>) {}

    /// Installs the execution-trace sink for the clone about to run
    /// ([`GitSync::set_trace_sink`] states the contract). `&self` for the same reason as
    /// [`Self::set_cancellation`]: the clone methods are `&self`, so an adapter needs
    /// interior mutability — and the same `CliSync` is both lanes, so both ports must arm
    /// one cell rather than keep two opinions about what to record.
    fn set_trace_sink(&self, _sink: crate::domain::trace::TraceSink) {}

    /// Clones `url`. A credential entered for this clone lives in
    /// [`Self::clone_repo_with_credential`], not here: the default forwards with no
    /// credential, so an adapter only has to implement the credential-carrying path
    /// once, and an adapter that never sees one stays correct.
    /// Clones `url` with the dialog's options (depth, submodule recursion, submodule
    /// shallow).
    ///
    /// Takes [`CloneOptions`] rather than a bare `depth` because the two submodule flags
    /// change *which source string* is safe to hand git and whether a per-call transport
    /// override is justified — see [`crate::domain::clone::clone_source`] and
    /// [`crate::domain::clone::allow_local_transport`]. A `depth`-only signature would force
    /// the adapter to invent a policy for them, and the policy is a domain decision measured
    /// in probe52 `U1`/`U4` and D53③.
    ///
    /// An adapter that cannot clone returns [`GitError::not_implemented`], which is how the
    /// read-only lanes stay honest instead of pretending.
    fn clone_repo(
        &self,
        url: &str,
        destination: &Path,
        options: &crate::domain::clone::CloneOptions,
    ) -> Result<crate::domain::clone::CloneOutcome, GitError> {
        self.clone_repo_with_credential(url, destination, options, None)
    }

    /// Clones with a credential the user just typed for `url` (2.10.4 login dialog
    /// reached from a failed clone, and the clone dialog's Session-mode fields).
    ///
    /// The credential is scoped to the host of `url` and to nothing else — a clone that
    /// follows `submodule.recurse` to another host must not be handed this token.
    /// `None` means "let git's own chain answer", i.e. exactly terminal behaviour.
    ///
    /// The [`CloneOutcome`] is not a courtesy: a recursive clone whose child is unreachable
    /// exits 1 with a *fully usable* parent on disk (D53②/D53④), so the caller cannot derive
    /// "what arrived" from the exit code and must be told which children git gave up on.
    fn clone_repo_with_credential(
        &self,
        url: &str,
        destination: &Path,
        options: &crate::domain::clone::CloneOptions,
        credential: Option<&crate::domain::credentials::SessionCredential>,
    ) -> Result<crate::domain::clone::CloneOutcome, GitError>;

    /// Init / Create Git Repository (2.11.1 P2).
    fn init_repository(&self, _path: &Path) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitClone::init_repository"))
    }

    /// Probe the ssh host of `url` for the host-key dialog, from a lane that has no
    /// repository (DESIGN.md 2.10.4 error table 「SSH host key」 row, 2.11).
    ///
    /// On [`GitClone`] rather than a port of its own because the requirement is
    /// identical to clone's and the *reason* it exists is clone's: DESIGN.md 2.10.4
    /// promises the fingerprint dialog for `Host key verification failed` without
    /// qualification, and a clone of a first-contact ssh host is the most common way
    /// a user ever meets that error — there is no repository yet, so the
    /// repository-scoped [`GitSync::probe_host_key`] cannot answer it and the clone
    /// dialog would fall back to 「检查代理与证书 / 重试」, a dead end.
    ///
    /// `label` is the remote *name* when the caller has one; the repository-less lane
    /// has only the URL, so it passes `None` and the DTO reports
    /// [`crate::domain::hostkey::HostKeyProbeDto::target`] instead. The adapter decides
    /// what is safe to name in an error for each mode — see the in-crate core, which is
    /// the single implementation both lanes share.
    ///
    /// Defaults to `not_implemented`, like [`GitSync::probe_host_key`] and for the same
    /// reason: the probe is the user's own OpenSSH tooling, a wrong answer here is a
    /// security failure rather than a cosmetic one, and a read-only fake must not be
    /// able to invent a fingerprint.
    fn probe_host_key_for_url(
        &self,
        _url: &str,
        _label: Option<&str>,
    ) -> Result<crate::domain::hostkey::HostKeyProbeDto, GitError> {
        Err(GitError::not_implemented(
            "GitClone::probe_host_key_for_url",
        ))
    }

    /// The Accept press of the host-key dialog while no repository is open: append one
    /// validated known_hosts line.
    ///
    /// Same write as [`GitSync::record_host_key`] and the same two-stage validation —
    /// one implementation, two doors, because two implementations of "accept this
    /// fingerprint" is how the clone dialog and the push dialog end up writing
    /// different things to the same file.
    ///
    /// The gate is unchanged by the missing repository: this is called only from the
    /// dialog that has just shown the fingerprint. It is *not* gated on repository
    /// trust (4.10) because there is no repository — the thing being trusted here is an
    /// ssh host key, and the dialog is the authorisation.
    fn record_host_key_line(&self, _line: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitClone::record_host_key_line"))
    }
}

/// Worktree lane (DESIGN.md 2.9.2 "采纳 3", P2 / M5+): the sidebar lists the
/// linked working copies of this repository and offers Add / Remove / Prune.
///
/// It is a separate trait rather than extra methods on [`GitWrite`] because the
/// lane's unit of work is a *directory*, not the staged state of one: every
/// method here is valid while another worktree is mid-rebase, and the UI panel
/// (2.9.2) is always readable even when the write lane is disabled by an
/// in-progress operation. Like the other lanes it is `Send` so the router can
/// hold it beside the read/write handles.
///
/// What this port deliberately does *not* expose:
///
/// * **Dirt inside [`GitWorktree::list`].** The 2.9.2 mock's "dirty 标记" column is
///   served by [`GitWorktree::dirtiness`] as its own call, and the reason it is not a
///   field on the listing is cost, not caution: `list` is one spawn whose answer is free
///   to poll, while a badge is one status scan *per row* — and a scan is neither free nor
///   passive (see that method's trust contract). A `dirty` field would make the cheap read
///   silently multiply by a count the user controls, and would tax every
///   [`crate::api::advanced::WorktreeMutationDto`] (which embeds the list) with scans
///   nobody asked for. A wrong or lazy badge is worse than none, so `list` still answers
///   only what one `worktree list --porcelain` knows.
/// * **Lock / unlock.** `WorktreeEntry::is_locked` reports locks, and removing
///   a locked tree fails even with `force` (measured on git 2.56: single
///   `--force` is refused, only a second one overrides). Exposing a double
///   force would silently defeat the lock's whole purpose — a lock says
///   "another machine/CI session owns this tree". The UI must offer unlock as
///   its own confirmed action, which is outside this lane's scope; the error
///   surfaces as `E_WORKTREE_LOCKED` and the panel explains.
/// * **Moving or repairing** (`move`, `repair`) — not in the 2.9.2 panel, and
///   `move` rewrites user paths in a way that wants its own confirmation flow.
pub trait GitWorktree: Send {
    /// Installs the execution-trace sink for the worktree commands about to run
    /// ([`GitSync::set_trace_sink`] states the contract). Every method here is
    /// `&self`, so a spawning adapter arms the same interior-mutable cell the
    /// read lane uses; the clear-after-use obligation
    /// [`GitRead::set_trace_sink`] describes applies to this lane identically,
    /// because a `list` poll may run on the same adapter between user-triggered
    /// calls.
    fn set_trace_sink(&self, _sink: crate::domain::trace::TraceSink) {}

    /// `git worktree list --porcelain`, main worktree first (git's own order;
    /// the parser keeps it). Porcelain is the only machine-stable interface for
    /// this — `gitworktree(5)` documents the on-disk layout but not as an API —
    /// and the parser tolerates markers git adds without a version bump.
    ///
    /// Read-only, safe on an untrusted repository: the listing prints paths and
    /// ref names, and the locked/prunable reasons are repository-controlled
    /// free text, so a caller displaying them renders them as data
    /// (DESIGN.md 4.10), never as markup or as a clickable command.
    fn list(&self) -> Result<Vec<WorktreeEntry>, GitError> {
        Err(GitError::not_implemented("GitWorktree::list"))
    }

    /// Is this one working copy dirty? One status spawn, one answer, no caching.
    ///
    /// The caller — [`crate::app::session::RepoSession::worktree_dirties`] — decides
    /// *which* rows get scanned and how many, through
    /// [`crate::domain::worktree::plan_dirty_scan`]; this port answers for exactly one
    /// path per call. The split exists because the policy is pure (and therefore unit
    /// -testable against a synthetic listing) while the cost is not.
    ///
    /// * **Trust-gated by the caller, and the reason is measured.** `git status` is not a
    ///   passive read: with a `filter.*` driver in the repository config, a status run on
    ///   a stat-dirty tree spawned that driver and rewrote `.git/index`
    ///   (`.tmp/m50-wtdirty/probe6.log` A2: 1 invocation, index rewritten; A4: 4).
    ///   `--no-optional-locks` suppresses the rewrite but *not* the filters (A5: 3
    ///   invocations with the flag on). So the badge reaches repository-authored code and
    ///   belongs behind the same gate as `add`.
    /// * **Serial.** Nothing here parallelises the scans. `CliGit` shares one
    ///   `Mutex<TraceSink>` cell across every lane it implements, the workspace has no
    ///   `thread::scope` precedent to follow, and the measured win is small: ten cold
    ///   scans serially cost 585 ms of CPU but the four-thread pool finished them in 30 ms
    ///   of wall only for ten worktrees that had just been created — a shape the panel
    ///   does not see. A cap of
    ///   [`crate::domain::worktree::WORKTREE_DIRTY_SCAN_CAP`] rows is the honest
    ///   answer; a thread pool would be a second failure mode bought for milliseconds.
    /// * **Failure is an answer, not an error.** A vanished directory or a bare
    ///   repository exits 128 (measured, `.tmp/m50-wtdirty/probe3.log`), which
    ///   [`crate::domain::worktree::dirty_state_from_status`] turns into
    ///   [`crate::domain::worktree::WorktreeDirtiness::Unknown`]. Returning `Err` instead
    ///   would make one broken registration fail the whole panel's badges. `Err` is
    ///   reserved for "this adapter cannot scan at all" ([`GitError::not_implemented`])
    ///   and for a spawn that could not even start.
    fn dirtiness(&self, _worktree_path: &Path) -> Result<WorktreeDirtiness, GitError> {
        Err(GitError::not_implemented("GitWorktree::dirtiness"))
    }

    /// Creates a new working copy (2.9.2 "Add"), from a [`WorktreeAdd`] whose variant
    /// names which of the three git shapes it is.
    ///
    /// The request is a type rather than `(path, branch, create, detach)` because the raw
    /// git flag surface has shapes that destroy work or leave half-done state, and a
    /// boolean pair made those shapes *representable*:
    ///
    /// * Plain `git worktree add <path>` silently **creates a branch named after the
    ///   directory basename** (measured on git 2.56), so a typo'd path silently creates a
    ///   branch the user never asked for. No variant has that meaning: each one says what
    ///   it checks out.
    /// * `-b` with no name consumes the path as the branch name, so the name is not
    ///   optional in [`WorktreeAddShape::NewBranch`].
    /// * `-b` + `--detach` creates the branch and then checks the start point out
    ///   detached, leaving a branch pointing nowhere the user can see. Measured: git
    ///   agrees (`options '-b', '-B', and '--detach' cannot be used together`, rc 128) --
    ///   and the type agrees before the spawn, so the message stays a dialog-level one
    ///   rather than scraped git stderr.
    /// * Checking out a branch that another worktree already holds fails
    ///   `E_WORKTREE_BRANCH_IN_USE`, which is the 2.9.2 "Open Worktree" signal, not an
    ///   error to toast blindly. A branch name that appeared meanwhile (another window)
    ///   surfaces as `E_WORKTREE_BRANCH_EXISTS`; the Create-branch dialog pre-checks the
    ///   common path and the code covers the race.
    ///
    /// A new branch may start at a revision that is not HEAD
    /// ([`WorktreeAddShape::NewBranch`]), which git honours (measured) — the shape's whole
    /// reason for existing. The checked-out revision and the detach target keep the strict
    /// ref-name check, which is stricter than git's rev grammar but keeps one field-level
    /// error for the dialog. Measured fallback if a bad rev reaches git anyway:
    /// `fatal: invalid reference: -evil`, rc 128, no directory created — the start point
    /// is resolved before anything is written.
    ///
    /// Safety contract, which every adapter must honour (the CLI adapter
    /// documents the git-specific measurements):
    ///
    /// * `path` goes through [`crate::domain::worktree::validate_worktree_path`] and the
    ///   branch name through `validate_worktree_branch` *before any spawn*: `--` is
    ///   measurably insufficient for `worktree add` (the branch is created before the
    ///   positional is re-parsed), so an unchecked leading dash performs a partial
    ///   mutation — this is the injection channel the up-front check closes, and it closes
    ///   the basename-guessing channel too. A start point is the one slot that is not
    ///   ref-validated, because it is a revision rather than a ref to create; an
    ///   unresolvable one is refused by git before it writes anything (measured: rc 128,
    ///   no branch, no directory, no registry entry), so it cannot perform that partial
    ///   mutation either.
    /// * `path` is never deleted by this lane, and `path` may be a path the user
    ///   typed. The adapter only ever asks git (`git worktree remove`), which
    ///   refuses a dirty tree on its own; same stance as the clone lane's
    ///   "never deletes the destination" (2.13.1: destructive cleanup is always
    ///   user-confirmed).
    /// * **This method can run repository-authored code.** `git worktree add`
    ///   fires `post-checkout`: measured on git 2.56 with a `post-checkout` in
    ///   `.git/hooks`, `worktree add --detach -- <path> HEAD` returned 0 *and*
    ///   executed the hook. So the trust gate (2.13.2 / D11) belongs in front of
    ///   every call to this method — the session layer owns that check, and no
    ///   adapter may expose an ungated path to it. `list`, `remove` and `prune`
    ///   fire no hook, which is why they stay usable on an untrusted repository.
    /// * `run_hooks = false` (a field of the request, not a separate argument, because it
    ///   changes argv *position* and a caller passing it separately can get that position
    ///   wrong) must keep that hook from running, via the global `-c core.hooksPath=`
    ///   override (measured: worktree created, rc 0, hook silent). Callers map the user's
    ///   "Run Git hooks" setting onto it. This is a user-preference lever, not a sandbox —
    ///   see the trust note above.
    fn add(&self, _request: &crate::domain::worktree::WorktreeAdd<'_>) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWorktree::add"))
    }

    /// Deletes the working copy at `path` *through git* — the adapter never
    /// touches the filesystem itself, so an untracked/dirty tree is git's
    /// decision, not a recursive delete of a path the user typed (2.13.1).
    ///
    /// `force` maps to `git worktree remove --force` and there is no other
    /// meaning for it. This is **destructive**: it discards uncommitted work in
    /// that tree, so callers must confirm it in the UI (2.13.1), and no
    /// parameter default anywhere in the pipeline is allowed to be `true`.
    /// A locked worktree is refused even with `force` (single `--force` does
    /// not override a lock, measured; see [`Self::list`]'s notes on why no
    /// double-force exists here). A missing or non-worktree path fails with
    /// `E_WORKTREE_MISSING` rather than silently succeeding.
    fn remove(&self, _path: &str, _force: bool) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitWorktree::remove"))
    }

    /// Forgets registrations whose working copy is gone (2.9.2 "Prune").
    /// Returns the absolute paths of the pruned (or, with `dry_run`,
    /// would-be-pruned) worktrees.
    ///
    /// Parsing basis, measured on git 2.56: `prune --porcelain` does not exist
    /// (rc 129), `--dry-run` prints its `Removing worktrees/<name>: <reason>`
    /// lines on **stderr** (stdout stays empty) and is non-consuming — running
    /// it twice reports the same entry — and the real prune is silent on both
    /// streams even with `-v` when it removes something. So an adapter cannot
    /// build the return list from a real prune's output; the honest way is
    /// [`Self::list`] with `is_prunable` for the dry run, and a before/after
    /// list diff for the real one. The `<name>` in git's line is the admin
    /// directory's basename, which is *not* the worktree path, so adapters
    /// treat it as diagnostic text only.
    ///
    /// Version floor: `worktree prune` predates this project's enforced floor of
    /// 2.30 (it exists since the porcelain era of 2.7+), so no lane-local gate is
    /// needed: [`Self::list`] — which computes the answer — runs through the
    /// adapter's version-checked spawn path, and the prune spawn itself is only
    /// reached after that list succeeded.
    ///
    /// Prune deletes only *registrations* whose working tree is already gone —
    /// no user data is ever removed, which is why it needs no force flag and
    /// why the panel may offer it without the confirmation ceremony `remove`
    /// requires (2.13.1 protects user data, not stale records). A *locked*
    /// entry is never pruned by git unless `--expire` is passed, which this
    /// port deliberately does not expose — same reason as the double-force
    /// decision on [`Self::remove`].
    fn prune(&self, _dry_run: bool) -> Result<Vec<String>, GitError> {
        Err(GitError::not_implemented("GitWorktree::prune"))
    }
}

/// Submodule lane (DESIGN.md 2.9.2 "采纳 3", P1 per Q10/D50): Update / Init / Sync
/// for the child repositories a superproject records.
///
/// A separate trait, for the same structural reason as [`GitWorktree`]: the unit
/// of work is a *child repository*, not the staged state of this one, and every
/// method here is meaningful while the parent is mid-merge or mid-rebase. Keeping
/// it off [`GitWrite`] also keeps the read side honest — the listing lives on
/// [`GitRead::submodule_listing`] and is reachable on an untrusted repository,
/// while these methods spawn network and local-transport work the trust gate
/// (2.13.2) must clear first — with [`Self::submodule_sync`] the one exception,
/// because it neither runs a hook nor moves a checkout (see its docs).
///
/// There is **no `init` method**, even though the panel shows an Init action:
/// `git submodule init` alone only copies manifest URLs into `.git/config`, and
/// the state the user actually calls "not initialized" is the pair of init *and*
/// the first clone. Splitting them would produce a button that changes nothing
/// the listing can observe. So Init and Update are the same call —
/// [`Self::submodule_update`] always passes `--init` — and the panel's two labels
/// describe the row's state, not two different commands.
///
/// Why only the CLI adapter implements it: this is the "git 兜底" lane DESIGN §6
/// names for rebase/submodule/hooks, and the alternatives are worse. libgit2 has
/// `submodule_update`, but it performs the clone through libgit2's own transport
/// stack, which does not honour `protocol.*` policy, `url.<base>.insteadOf`, or a
/// credential helper the user configured for command-line git — so it would
/// either reach a remote the user's policy blocks or fail on authentication the
/// CLI would have handled. git2's fetch-in-submodule surface is a second way to
/// reach the same network path, and D15 keeps every network operation on one
/// lane. `GixRepo` leaves these unimplemented, so a build without the CLI
/// fallback reports [`E_NOT_IMPLEMENTED`] — a property of the build, not of the
/// user's selection (same posture as [`GitRead::history_order_rank`]).
///
/// What this port deliberately does *not* expose:
///
/// * **`add` / `deinit` / `absorb-git-dirs`** — not in the 2.9.2 panel. `add` in
///   particular takes a URL and writes both `.gitmodules` and the index, i.e. it
///   is a commit-shaped edit with its own confirmation design, not a panel button.
/// * **Recursion.** Neither method takes a `--recursive` switch. A recursive
///   update is the one shape where one click fans out to an unbounded number of
///   clones, and the row list the panel acts on is built one level deep
///   ([`GitRead::submodule_listing`]), so a recursion the UI cannot enumerate
///   would act on rows the user never saw. Nested children are reached by
///   selecting them once their own level is listed.
/// * **A `--remote` / tracking-branch update.** Moving a child to a *branch tip*
///   rather than to the commit the superproject recorded rewrites what the
///   superproject's next commit will record. That is a different product promise
///   than "make the child match the parent", and DESIGN 2.9.2's 取舍 line keeps
///   those complex scenarios on plain user-invoked git.
pub trait GitSubmodule: Send {
    /// Installs the execution-trace sink for the submodule commands about to run
    /// ([`GitSync::set_trace_sink`] states the contract). Same `&self` shape and
    /// same clear-after-use obligation as [`GitRead::set_trace_sink`]; a
    /// `submodule status`-style classification poll runs on this lane outside
    /// any job, so an installed sink must not outlive the operation that
    /// installed it.
    fn set_trace_sink(&self, _sink: crate::domain::trace::TraceSink) {}

    /// `git submodule update --init --checkout [--force] -- <literal paths>`,
    /// built by [`crate::domain::submodule::submodule_update_args`] — see that
    /// builder for why `--init` and `--checkout` are unconditional and what each
    /// request field costs.
    ///
    /// **This method can run the child's `post-checkout` hook**, so it is
    /// trust-gated (2.13.2) like [`GitWorktree::add`]. Measured rather than
    /// assumed (`.tmp/probe36.log` H_child_hook): with a `post-checkout` in the
    /// child's hook directory — which is the *parent's*
    /// `.git/modules/<name>/hooks`, the path a cloned child actually uses — the
    /// marker file was written by `submodule update --init --checkout` at rc 0.
    /// `run_hooks = false` suppresses it through the `-c core.hooksPath=`
    /// override and the checkout still succeeds (H_hook_override: no marker,
    /// recorded content on disk), which is the point of carrying that field here
    /// rather than only on the commit lane.
    ///
    /// Failure contract. The refusal the user hits most often is git's own
    /// protection of the child's work, and the adapter must not soften it:
    ///
    /// * Pending checkout + modified tracked file → [`E_SUBMODULE_CHILD_DIRTY`]
    ///   with the child's HEAD *and* its edit intact (probe36
    ///   V_pending_dirty_worktree, probe37 shape A). `force` discards the edit
    ///   (probe36 F_force_dirty).
    /// * Pending checkout + an untracked file in the way →
    ///   [`E_SUBMODULE_CHILD_UNTRACKED`], file untouched (probe37 shape U);
    ///   `force` overwrites that untracked file's content (probe37 shape U2),
    ///   which is why the message must name force as destroying something the
    ///   user never committed.
    /// * A *deleted* tracked file is **not** a refusal: git restores it and
    ///   reports success (probe37 shape X, rc 0, `f.txt` present again). An
    ///   engine-side "the child is dirty, refuse first" pre-check built from
    ///   `git status` would therefore refuse an operation git performs safely and
    ///   losslessly — which is why there is no pre-check and the caller maps the
    ///   refusal after the fact.
    /// * Nothing pending → no work and no output, even with a dirty child
    ///   (probe36 K_dirty_noop: rc 0, the edit survives). Silence here means
    ///   "already matching the parent", not "failed quietly"; the caller reports
    ///   the refreshed listing rather than inferring from stdout.
    /// * A local-path child URL under git's default policy →
    ///   [`E_SUBMODULE_TRANSPORT_BLOCKED`] (probe35 U_init_noallow: rc 1, two
    ///   `fatal: transport 'file' not allowed` lines, nothing written). The
    ///   adapter never injects the override itself; see
    ///   [`crate::domain::submodule::SubmoduleUpdate::local_transport`].
    /// * A child that must be cloned but whose path holds a non-empty plain
    ///   directory → [`E_SUBMODULE_CHILD_BLOCKED`], with the user's directory
    ///   left in place (probe38 N6: rc 1, `junk.txt` still there). Force cannot
    ///   help: the failure is before the checkout step force governs.
    /// * Any other clone-stage refusal → [`E_SUBMODULE_CLONE_FAILED`] with git's
    ///   lines in the context. Probe36 R_partial_clone shows the blast radius the
    ///   UI has to describe: one stale URL among two children leaves *both*
    ///   unpopulated while the parent stays usable, so the panel must not report
    ///   per-child success from a partial run — it re-reads
    ///   [`GitRead::submodule_listing`] and reports the states it actually sees.
    ///
    /// There is deliberately **no engine-side skip list** for rows the panel
    /// should not send. Probe38 measured that every addressable-but-wrong path is
    /// already refused by git with the same machine-readable anchor, so a
    /// pre-filter would only add a way to be wrong:
    /// a manifest entry with no recorded gitlink → rc 1
    /// `error: pathspec ':(literal)ghost' did not match any file(s) known to git`
    /// (N2); a non-submodule path → same text (N5, both for a tracked file and
    /// for a path that does not exist); a gitlink with no manifest entry → rc 0
    /// and no output (N3, matching N2's implicit-all rc 0 — nothing to do, not a
    /// hidden failure). So the caller sends the selection and maps
    /// [`E_SUBMODULE_PATH_NOT_FOUND`] afterwards, which keeps one source of truth
    /// for "is this path a submodule" — the index — instead of a second
    /// implementation in this crate.
    fn submodule_update(
        &self,
        _request: &crate::domain::submodule::SubmoduleUpdate<'_>,
    ) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSubmodule::submodule_update"))
    }

    /// `git submodule sync -- <literal paths>`: copy the manifest's URL into the
    /// two places git remembers a child's remote.
    ///
    /// Not destructive and not trust-gated, which is measured rather than assumed:
    /// sync fires **no** hook. With a live `post-checkout` in the module hook
    /// directory, `submodule sync` left the marker unwritten while the very next
    /// `submodule update --checkout` on the same fixture wrote it
    /// (`.tmp/probe39.log` H1_sync marker=0 vs H1_control_update marker=1, and
    /// H1_sync_pending marker=0 with a checkout genuinely pending). Sync rewrites
    /// config and transfers no repository content, so making it wait for a trust
    /// decision would strand the recovery step it *is* (see below).
    ///
    /// Which config it rewrites matters more than the docs usually say. Measured
    /// (`.tmp/probe40.log` P1b): after the manifest is edited and the child is
    /// already populated, one `sync` updates the parent's `submodule.sub.url`
    /// *and* the child's `remote.origin.url` — both from
    /// `<childB>` to `<childB>-moved`. Without it, `submodule update --init
    /// --checkout` is a no-op (P1a_update_only: rc 0, zero lines, both URLs still
    /// stale) and the user's next fetch inside the child dies with
    /// `fatal: '<old url>' does not appear to be a git repository` at rc 128
    /// (P1a_child_fetch) — pointing at a path that no longer exists, with nothing
    /// in the message connecting it to the `.gitmodules` edit two directories up.
    /// So **sync is not a nicety and update is not a substitute**: they are two
    /// different promises, "make the remote match the manifest" versus "make the
    /// checkout match the recorded commit", and the panel offers them as two
    /// verbs. A *fresh* clone is the exception where sync is unnecessary, because
    /// registration derives from the manifest (P1c_clean_clone: rc 0 with the new
    /// URL in both configs, no sync run at all).
    ///
    /// Output is one `Synchronizing submodule url for '<name>'` line per child it
    /// actually processes, **not** per child whose URL changed: with one of two
    /// children initialized and nothing edited at all, a bare `sync` printed one
    /// line naming the initialized one and stayed silent about the other
    /// (`.tmp/probe40.log` P2_one_registered_nothing_edited, P2_both_explicit),
    /// and with none initialized it printed nothing (P2_none_registered). Silence
    /// therefore means "no *registered* child in scope", never "the URLs were
    /// already correct" — which is why the caller must not derive a user-visible
    /// result from stdout at all, and re-reads [`GitRead::submodule_listing`]
    /// instead.
    ///
    /// A path that is not a submodule is refused by git itself, with the same
    /// `error: pathspec ':(literal)<path>' did not match any file(s) known to git`
    /// anchor the update lane maps to [`E_SUBMODULE_PATH_NOT_FOUND`] — measured on
    /// both a tracked non-submodule file and a path that does not exist at all
    /// (probe38 N5). Sync therefore shares the update method's "no engine-side
    /// skip list" posture.
    fn submodule_sync(&self, _paths: &[&str]) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitSubmodule::submodule_sync"))
    }
}

/// Raw readings [`GitLfs::probe`] collects for [`crate::domain::lfs_probe`].
///
/// A struct rather than six return values because the point of the type is that
/// *each field is independently optional*: a repository where `git lfs env`
/// cannot run still answers `git lfs version`, and a repository whose config is
/// unreadable still has a hooks directory. A tuple would force the adapter to
/// invent a value for whatever failed, which is exactly how "unknown" turns into
/// a confident "not installed" — the failure mode
/// [`crate::domain::lfs_probe::availability_of`] and
/// [`crate::domain::lfs_probe::Initialised::Unknown`] exist to prevent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LfsProbeReadings {
    /// stdout of `git lfs version`, only when the spawn succeeded at rc 0.
    /// `None` is git's own answer to a missing extension
    /// (`git: 'lfs' is not a git command.`, rc 1 — the rule
    /// [`crate::adapters::cli::capabilities`] already applies).
    pub version_output: Option<String>,
    /// stdout of `git lfs env`, or `None` when it did not run.
    pub env_output: Option<String>,
    /// The four [`crate::domain::lfs_probe::FILTER_KEYS`] as
    /// `git config --list --local` spells them, values verbatim (an empty value
    /// is passed through unfabricated: "cleared by hand" is a state we report).
    pub local_filter_entries: Vec<(String, String)>,
    /// Every file in the effective hooks directory (bare name + content), with
    /// one exception the adapter enforces: **the `*.sample` templates are not
    /// read**. A fresh clone ships ~14 of them and their contents are git's
    /// fixed templates, so reading them costs ~25 KB of I/O per repository open
    /// to produce data [`crate::domain::lfs_probe::HooksInventory`] discards by
    /// name anyway. Names are kept as git reports them so ordering stays
    /// reproducible.
    pub hooks: Vec<(String, String)>,
    /// The directory `hooks` was read from, resolved through git's own
    /// precedence (`core.hooksPath`, else the repository's `hooks`).
    pub hooks_dir: String,
    /// `core.hooksPath` is set, so `hooks_dir` is shared with other worktrees
    /// and possibly with hooks the user maintains for other tools.
    pub hooks_path_override: bool,
}

/// One row of `git lfs ls-files -l`: the tracked path and the oid git-lfs
/// believes the committed blob points at.
///
/// The oid is the **full** 64 hex characters because the flag was measured to be
/// the difference: plain `git lfs ls-files` prints a 10-character prefix
/// (`<short10> * <path>`), which cannot address `.git/lfs/objects/<aa>/<bb>/<64>`
/// and therefore cannot answer "is the object cached?". `-l` prints the full oid
/// in the same column. The type carries no "cached" flag on purpose — measured
/// 2026-12-10 (`.tmp/m33-lfsprobe/logs`), the `*`/`-` marker git-lfs prints in
/// that column is *not* object presence: moving `.git/lfs/objects` away left the
/// output byte-identical. Object location comes from
/// [`GitLfs::cache_object_paths`], never from this column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LfsTrackedEntry {
    pub path: RepoPath,
    /// Raw `-l` column, unvalidated: [`crate::domain::lfs_fetch::is_hex_oid`]
    /// decides whether it can address the cache, so an unexpected shape degrades
    /// to `ObjectLocation::Unknown` instead of poisoning a lookup.
    pub oid: String,
}

/// The Git LFS lane (DESIGN.md D88).
///
/// Optional lane, attached the same way [`GitWorktree`] and [`GitSubmodule`]
/// are: a session without it reports "Git LFS unavailable" in the panel rather
/// than an empty list, because an empty list is a claim about the repository
/// this lane cannot make when it is not installed at all.
///
/// Division of labour, which is the whole design of this trait:
/// * **decisions live in [`crate::domain::lfs_fetch`]** — what to run, whether
///   to run it, what a run's output means. Nothing here returns a verdict.
/// * **the adapter reads and runs** — spawn, list, walk a directory. It returns
///   *readings*, never classifications.
///
/// `run` and `install_local` take `&mut self` for the same reason
/// [`GitSync::fetch`] does: the cancellation token
/// ([`GitSync::set_cancellation`]'s convention) is installed per operation, and
/// two transfers must not share one token.
pub trait GitLfs: Send {
    /// Points this lane at the repository's credential handle, once, at session
    /// open — [`GitSync::attach_credentials`] states the reasoning and the
    /// distinction from the setter that domain docs warn about. A transfer is a
    /// network operation, so git-lfs needs the same handle git itself uses;
    /// without it an LFS fetch against a private remote prompts on a terminal
    /// that does not exist and hangs.
    fn attach_credentials(&mut self, _handle: Arc<crate::domain::credentials::CredentialHandle>) {}

    /// Installs the cancellation token for the transfer about to run
    /// ([`GitSync::set_cancellation`] convention: per operation, unset = "nobody
    /// pressed Stop").
    fn set_cancellation(&mut self, _cancelled: Arc<std::sync::atomic::AtomicBool>) {}

    /// Installs the execution-trace sink for the transfer about to run
    /// ([`GitSync::set_trace_sink`] states the contract), `&mut self` like
    /// [`Self::set_cancellation`] because the lane's operations are `&mut self`.
    /// The per-operation rule matters here in its strongest form: an LFS pull
    /// and an LFS push are separate jobs' work, and two transfers must not
    /// share one sink any more than they share one token.
    fn set_trace_sink(&mut self, _sink: crate::domain::trace::TraceSink) {}

    /// Read the state of the world. Never fails for an LFS-specific reason: a
    /// repository with no git-lfs at all is a *reading*
    /// (`version_output: None`), not an error, because the panel still has to
    /// explain the degrade. The `Err` arm is reserved for "the repository itself
    /// could not be read" (deleted under us, unreadable config), which is the
    /// only case where showing nothing is more honest than showing a partial
    /// state.
    fn probe(&self) -> Result<LfsProbeReadings, GitError> {
        Err(GitError::not_implemented("GitLfs::probe"))
    }

    /// `git lfs ls-files -l` — the LFS set of the **index**, not of HEAD.
    ///
    /// Measured 2026-12-10 (`.tmp/m41-staged/p3.log`, git-lfs 3.8.0): a file that
    /// was just `git add`-ed and never committed appears in the listing with its
    /// staged oid, and the `*`/`-` marker column reports whether the object is in
    /// the local cache. An earlier revision of this doc said "HEAD's tracked set"
    /// and the session layer repeated that claim as a *known limitation*; both were
    /// wrong in the direction that matters — they described a gap for staged files
    /// that the reading does not have. `-l` alone is what is read: the marker column
    /// is discarded by the parser, because cache membership is answered by scanning
    /// the object directory ([`Self::cache_object_paths`]) rather than by trusting a
    /// glyph whose documented meaning overlaps with, but is not, "the bytes are here".
    ///
    /// Empty is a real answer (a repository with no LFS content) but indistinguishable
    /// from "uninitialised" by output alone — measured, an uninitialised repo prints
    /// 0 bytes at rc 0 — so the caller pairs this with [`Self::probe`] rather than
    /// inferring from emptiness.
    fn tracked(&self) -> Result<Vec<LfsTrackedEntry>, GitError> {
        Err(GitError::not_implemented("GitLfs::tracked"))
    }

    /// Absolute paths of the object files in git-lfs's own object directory, as
    /// reported by `git lfs env`'s `LocalMediaDir` line (measured 2026-12-10:
    /// `LocalMediaDir=D:\…\repo\.git\lfs\objects`, and a cached object sits at
    /// `<dir>/<oid[..2]>/<oid[2..4]>/<oid>`). Consumed by
    /// [`crate::domain::lfs_fetch::LocalCache::from_object_paths`], which takes
    /// the final component, lowercases it and keeps only
    /// [`crate::domain::lfs_fetch::is_hex_oid`] names — so the adapter must
    /// **not** filter: temp files and `tmp/` leftovers reaching the domain layer
    /// is what lets that function's "skip non-oid names" rule do its job.
    ///
    /// `Err` folds into `cache: None` upstream, which yields
    /// [`crate::domain::lfs_fetch::ObjectLocation::Unknown`] rather than
    /// "not cached": an unreadable cache must not talk the UI into offering a
    /// re-download of bytes that are already on disk.
    ///
    /// Bounded by a caller-supplied cap so a pathological storage directory
    /// cannot grow one IPC payload past the 1 MB message budget (DESIGN 4.12.4).
    /// `truncated` reports honestly that the listing is incomplete — an uncapped
    /// silent cut would make "not cached" a lie for every object past the cut.
    fn cache_object_paths(&self, _max_entries: usize) -> Result<(Vec<String>, bool), GitError> {
        Err(GitError::not_implemented("GitLfs::cache_object_paths"))
    }

    /// Read the first [`crate::domain::lfs::POINTER_SCAN_CUTOFF`] bytes of each
    /// path — the cutoff is git-lfs's own pointer-size ceiling, so a pointer is
    /// always fully read and a non-pointer is never read past the point where it
    /// can still be one. `Ok(None)` means absent from the worktree; that is a
    /// classification input ([`crate::domain::lfs_fetch::WorktreeKind::Absent`]),
    /// not a failure.
    ///
    /// One entry per requested path in request order, for **any** number of
    /// paths: this default chunks the request into pieces of at most
    /// [`crate::domain::lfs_fetch::LFS_HEAD_READ_CHUNK_MAX_PATHS`] and
    /// concatenates the answers, so callers never size anything. The chunking
    /// lives here because the budget it enforces — the one bounded buffer of
    /// head bytes the derivation behind
    /// [`crate::domain::lfs_fetch::LFS_HEAD_READ_CHUNK_MAX_PATHS`] prices —
    /// belongs to whoever reads, and a port that asked each caller to re-derive
    /// it is a port where the second caller (the router's selection preview,
    /// after the session lane) gets it subtly wrong.
    ///
    /// A chunk that errors aborts the whole call, for the reason
    /// [`GitRead::tree_entries`] states for a failed lookup: the head bytes are
    /// a classification input, and a caller handed *fewer* entries than it asked
    /// for would classify the un-answered tail as
    /// [`crate::domain::lfs_fetch::WorktreeKind::Absent`] — which tells the user
    /// a file they selected is not an LFS file, the one sentence they act on.
    /// Absence must be an answer the reader obtained, never an artefact of the
    /// loop that asked.
    ///
    /// Unlike [`GitRead::worktree_bytes`] there is no size cap: the caller stops
    /// after the cutoff, so the amount read does not depend on the file's size
    /// and a 4 GB LFS object costs the same 1 KB as a text file.
    fn worktree_heads(&self, paths: &[RepoPath]) -> Result<Vec<Option<Vec<u8>>>, GitError> {
        let mut heads = Vec::with_capacity(paths.len());
        for chunk in paths.chunks(crate::domain::lfs_fetch::LFS_HEAD_READ_CHUNK_MAX_PATHS) {
            heads.extend(self.worktree_head_chunk(chunk)?);
        }
        Ok(heads)
    }

    /// The single-chunk half of [`Self::worktree_heads`]: implementors
    /// implement this, callers call the chunking default above. The default
    /// reports the same "no lane can answer" `not_implemented` as every other
    /// unimplemented reading here — an implementor that skips this hook is a
    /// lane that cannot read, and must not be allowed to fold that into the
    /// partial-list states [`Self::probe`] documents.
    fn worktree_head_chunk(&self, _paths: &[RepoPath]) -> Result<Vec<Option<Vec<u8>>>, GitError> {
        Err(GitError::not_implemented("GitLfs::worktree_head_chunk"))
    }

    /// Resolve the `filter` attribute for a batch of paths — the repository's
    /// own answer to "why (or why not) does git run git-lfs on this path",
    /// obtained from `git check-attr -z filter --stdin` and **never** by
    /// re-implementing `.gitattributes` matching in Rust (DESIGN.md 5.2 note
    /// (a): the batch spawn is the recorded 补口, measured there at 56 ms for
    /// one path and 55 ms for 5000 — spawn-bound, so a whole page must be one
    /// spawn, and the adapter chunks at its own cap).
    ///
    /// Returns git's **raw answer value** per path (`lfs`, `unset`,
    /// `unspecified`, `set`, or a literal driver value) keyed by the path's
    /// canonical string; classifying the value is the pure layer's job
    /// ([`crate::domain::lfs_fetch::classify_filter_value`]), so a future git
    /// answer reaches the domain untouched and lands in
    /// [`crate::domain::lfs_fetch::FilterAttribution::Unknown`] rather than
    /// being silently re-spelled by whoever spawns.
    ///
    /// **Absence is unknown, never `unspecified`.** A path the adapter could
    /// not answer (chunk-level spawn failure poisons exactly its chunk — the
    /// `eol_attributes` discipline, probe `eol36` `B_mixed`) is simply
    /// not in the map. An implementation must not answer every path with
    /// `unspecified` to look complete: that would tell the user "no rule
    /// covers your file" when the truth is "we could not ask", and the split
    /// exists precisely because those two sentences have different fixes.
    /// (The chunk-poison shape is measured: probe `eol36` `B_mixed` fed a
    /// repo-escaping path after a good one and got rc 128 with flushed bytes —
    /// see `adapters/cli.rs`.)
    ///
    /// A whole-call `Err` folds upstream into "no path answered" (all rows
    /// `Unknown`), never into a failed snapshot — the same posture as
    /// [`Self::cache_object_paths`]'s `cache: None`, one notch below
    /// [`Self::probe`]'s "the repository could not be read" bar.
    fn filter_attribution(
        &self,
        _paths: &[RepoPath],
    ) -> Result<BTreeMap<String, String>, GitError> {
        Err(GitError::not_implemented("GitLfs::filter_attribution"))
    }

    /// Execute a plan the domain already produced. The adapter spawns
    /// [`crate::domain::lfs_fetch::lfs_argv`] and adds nothing: `LfsPlan` is the
    /// audit record of what ran, so an adapter that "helpfully" added a flag —
    /// or rebuilt argv by hand and drifted from the measured shape — makes the
    /// record wrong.
    ///
    /// `dry_run` maps to the subcommand's own dry-run flag where one exists.
    /// Measured on git-lfs/3.8.0 (`.tmp/m33-lfsprobe/logs`): `fetch --dry-run`
    /// **exists** (rc 0, stdout `3 objects found, done.`) as does
    /// `push --dry-run`; `pull --dry-run` and `install --dry-run` exit **127**
    /// (`Error: unknown flag: --dry-run`). That asymmetry is not the adapter's
    /// problem to solve — `lfs_argv` answers [`crate::domain::lfs_fetch::SpawnError::NoDryRun`]
    /// before argv exists, which is also why install previews are readings
    /// rather than this method.
    ///
    /// The returned [`crate::domain::lfs_fetch::LfsRunOutcome`] is produced by
    /// [`crate::domain::lfs_fetch::classify_run`] from `(verb, rc, stdout,
    /// stderr)`. The adapter passes the raw capture in and keeps its own verdict
    /// to itself: rc 0 without moved bytes is measured reality for
    /// `git lfs fetch`, and only the classifier may turn that into a user-visible
    /// claim.
    fn run(
        &mut self,
        _plan: &crate::domain::lfs_fetch::LfsPlan,
        _dry_run: bool,
    ) -> Result<crate::domain::lfs_fetch::LfsRunOutcome, GitError> {
        Err(GitError::not_implemented("GitLfs::run"))
    }

    /// `git lfs install --local`, the repository-scoped initialisation that
    /// writes the four `filter.lfs.*` keys and the hooks
    /// ([`crate::domain::lfs_probe::FILTER_KEYS`]).
    ///
    /// **`--local` and nothing else.** A global `git lfs install` writes into the
    /// user's global config and every repository they open afterwards; this
    /// product never reaches outside the repository the user pointed it at
    /// (DESIGN.md 2.13 posture). D88 registers the same decision as a non-goal.
    ///
    /// `force` maps to `--force`, which **overwrites** a hook file that git-lfs
    /// does not own. It must therefore only be offered when
    /// [`crate::domain::lfs_probe::HooksInventory::foreign`] is non-empty — the
    /// UI has to name the file it is about to replace, because silently deleting
    /// a user's `pre-push` is data loss that surfaces months later as "CI never
    /// ran".
    ///
    /// This method is trust-gated like [`GitWorktree::add`]: it writes files and
    /// changes filter behaviour for subsequent `git add` in this repository.
    fn install_local(&mut self, _force: bool) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitLfs::install_local"))
    }

    /// The remote names git-lfs would accept for a push, validated before argv.
    ///
    /// The validation is not ceremony. Measured 2026-12-10
    /// (`.tmp/m33-lfsprobe/logs`): `git lfs push --dry-run origin HEAD` in a
    /// repository with no `origin` exits **2** with
    /// `Invalid remote name "origin": invalid remote name: "D:\…\repo\origin"` —
    /// git-lfs resolves the positional as a **filesystem path**, not as a git
    /// remote. An unvalidated name is therefore an argument-injection and
    /// path-disclosure surface, and the refusal must come from us
    /// ([`E_INVALID_REMOTE_NAME`], same check as
    /// [`crate::domain::refname::validate_ref_name`]) rather than from a
    /// message that leaks a working-directory path.
    fn validate_remote(&self, _remote: &str) -> Result<(), GitError> {
        Err(GitError::not_implemented("GitLfs::validate_remote"))
    }
}

/// Detects Maven/Gradle module roots for the Module grouping (2.2 Group By).
pub trait ModuleRootDetector: Send {
    fn detect(&self, root: &Path) -> Result<Vec<RepoPath>, GitError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoLocation {
    pub root: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The house limit-test pattern (copied from the worktree lane in
    /// `adapters/git2.rs`): assert the *decision* at the boundary and assert the
    /// limit sits far above ordinary files — never materialise a gigabyte. The
    /// second half of that pattern moved to the `const _` pin beside
    /// [`BLOB_READ_LIMIT`], so what is left here is only what a constant cannot
    /// decide on its own.
    ///
    /// The two constants are one decision, not two (D65): the doc derives the
    /// equality, and this makes a future edit to only one of them a test failure
    /// instead of a silent divergence between two surfaces over the same file.
    #[test]
    fn blob_limit_equals_worktree_limit() {
        assert_eq!(BLOB_READ_LIMIT, WORKTREE_READ_LIMIT);
    }

    #[test]
    fn blob_size_allowed_is_inclusive_at_the_limit() {
        assert!(blob_size_allowed(0));
        assert!(blob_size_allowed(1));
        // A file of exactly the limit is served — same inclusive semantics the
        // worktree lane's `>` comparison gives.
        assert!(blob_size_allowed(BLOB_READ_LIMIT));
        assert!(!blob_size_allowed(BLOB_READ_LIMIT + 1));
        assert!(!blob_size_allowed(BLOB_READ_LIMIT * 3));
    }

    #[test]
    fn from_read_classifies_at_the_same_boundary() {
        // Ordinary fixtures: content, the empty file, and absence are three
        // different answers (the empty-vs-absent fold is the D60 ④ bug class).
        assert_eq!(
            BlobBytes::from_read(b"hello".to_vec()),
            BlobBytes::Bytes(b"hello".to_vec())
        );
        assert_eq!(
            BlobBytes::from_read(Vec::new()),
            BlobBytes::Bytes(Vec::new())
        );
        assert_ne!(BlobBytes::Bytes(Vec::new()), BlobBytes::Absent);
    }

    #[test]
    fn refusal_is_distinguishable_from_absence_and_carries_the_size() {
        // The property D65 exists for: `TooLarge` must never collapse into the
        // "no such path" answer callers already fold into an empty pane. A
        // 1 GiB+1 Vec would violate this module's own test budget, so the arm is
        // built from the size directly — `from_read` reaches the same value by
        // construction (its `else` branch is exactly this arm).
        let size = BLOB_READ_LIMIT + 1;
        assert!(!blob_size_allowed(size));
        let refused = BlobBytes::TooLarge { size };
        assert_ne!(refused, BlobBytes::Absent);
        match refused {
            BlobBytes::TooLarge { size: s } => assert_eq!(s, size),
            other => panic!("refusal must stay its own arm, got {other:?}"),
        }
    }
}
