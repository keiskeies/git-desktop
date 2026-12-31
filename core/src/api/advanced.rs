//! Wire types for M4/M5 capabilities (sync, branches, stash, conflicts, blame,
//! redo history, jobs). Mirrors the port/domain models with camelCase fields.

use crate::api::{ApiError, OpenRepositoryResultDto, Snapshot};
use crate::domain::clone::{CloneOutcome, CloneRepairRoute, FailedSubmoduleClone};
use crate::domain::conflict::{
    AutoApplyScope, AutoDecision, ConflictBlock, ConflictClass, ConflictEdit, ConflictEditOutcome,
    ConflictRegion, ConflictStyle, Resolution, Side,
};
use crate::domain::patch::{PatchChangeKind, PatchFilePreview, PatchFileStatus, PatchVerdict};
use crate::domain::rebase::RebasePause;
use crate::domain::stash::StashEntry;
use crate::domain::state::GitOpFlags;
use crate::domain::sync::{MergeTally, PullOptions, PullStrategy};
use crate::domain::update::{UpdateCleanupDto, UpdatePreviewDto};
use crate::domain::worktree::WorktreeDirtiness;
use crate::ports::{BlameLine, MergeOutcome, ReflogEntry, ResetMode, TagPushMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PullStrategyDto {
    Merge,
    Rebase,
    Reset,
}

impl From<PullStrategyDto> for PullStrategy {
    fn from(value: PullStrategyDto) -> Self {
        match value {
            PullStrategyDto::Merge => Self::Merge,
            PullStrategyDto::Rebase => Self::Rebase,
            PullStrategyDto::Reset => Self::Reset,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PullOptionsDto {
    pub strategy: PullStrategyDto,
    pub ff_only: bool,
    pub no_ff: bool,
    pub squash: bool,
    /// 「提交前先看一眼」: stop after the merge instead of committing it
    /// (DESIGN.md 2.10.5 「--no-commit」, 采纳范围为「后两项放高级选项」). Off by default
    /// because the default must be the outcome a user who never opened the advanced
    /// section expects: an update that updates.
    pub no_commit: bool,
    /// `None`/absent follows the global `git.runHooks` setting, which the router resolves;
    /// `Some(false)` is 「本次跳过 hooks」 for this one run and `Some(true)` the opposite
    /// opt-in. Optional and skipped when absent for the same reason as
    /// [`crate::api::CommitOptionsDto::run_hooks`]: a plain `bool` would make every UI
    /// caller an authority over a setting the settings page owns, and would default to
    /// "skip" for every caller that omitted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_hooks: Option<bool>,
}

impl Default for PullOptionsDto {
    fn default() -> Self {
        Self {
            strategy: PullStrategyDto::Merge,
            ff_only: false,
            no_ff: false,
            squash: false,
            no_commit: false,
            run_hooks: None,
        }
    }
}

impl From<PullOptionsDto> for PullOptions {
    fn from(value: PullOptionsDto) -> Self {
        Self {
            strategy: value.strategy.into(),
            ff_only: value.ff_only,
            no_ff: value.no_ff,
            squash: value.squash,
            no_commit: value.no_commit,
            run_hooks: value.run_hooks,
        }
    }
}

/// What the merge half of a pull/update merged, as the summary line reads it
/// (DESIGN.md 2.10.1 「Toast 「已自动合并 N 个文件」+ [查看]」, 其中「统计「自动合并 3，
/// 冲突 2」」).
///
/// Sent alongside [`PullResultDto::conflicts`] / [`UpdateResultDto::conflicts`] rather
/// than replacing it: DESIGN.md 2.10.1 states the two numbers as a partition, and they come from
/// different reads — the conflict count is the *whole repository's* unmerged rows after
/// the run (which includes conflicts that were already there when the update started, and
/// conflicts the parked-work restore left behind), while `count` is strictly the work this
/// run's merge engine did. Merging them into one number would make 「自动合并 3，冲突 2」
/// unsayable.
///
/// Mirrors [`crate::domain::sync::MergeTally`]; the paths are already capped there
/// ([`crate::domain::sync::MAX_AUTO_MERGED_PATHS`]) because they are what the 「查看」
/// affordance lists, which is why `count` must be read here rather than `paths.len()`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AutoMergeDto {
    /// Files the merge engine resolved on its own, conflicts excluded. `0` for the Reset
    /// strategy, which merges nothing.
    pub count: u32,
    /// Paths behind the count, capped and sorted; the 「查看」 list.
    pub paths: Vec<String>,
    /// `true` when `paths` was shortened, so the affordance can say it is listing a
    /// prefix rather than everything (D34).
    pub truncated: bool,
}

impl From<&MergeTally> for AutoMergeDto {
    fn from(tally: &MergeTally) -> Self {
        Self {
            count: tally.auto_merged as u32,
            paths: tally
                .auto_merged_paths
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
            truncated: tally.truncated,
        }
    }
}

/// The commits one inbound run brought in, for the summary line above the Log
/// (DESIGN.md 2.10.1 「更新后在 Log 顶部显示 incoming 摘要」, under the O4 ruling that the
/// incoming information lives in the Log rather than in a separate Update Info tab).
///
/// Carried as the two endpoints of a commit range plus the count, not as a list of ids —
/// see [`crate::domain::sync::IncomingRange`] for the measurement and the constants that
/// were considered and rejected. `base`/`tip` are hex because
/// [`crate::domain::ids::Oid`] deliberately has no wire representation, and they are the
/// two revisions 「查看」 hands to the compare dialog in its two-dot mode, which is also
/// what makes the strip's number and the dialog's list the same answer: both are the
/// reachability of one range, measured once here (`count`) and paged there.
///
/// `None` at the call site renders **nothing** — no strip, no zero — for the three
/// situations [`crate::domain::sync::IncomingRange::new`] enumerates (unborn base, a sync
/// lane that could not name what it integrated, an empty range). The middle one is the
/// one that matters commercially: `--squash` leaves HEAD where it was and `--rebase`
/// rewrites it, so no post-hoc reading of HEAD can reconstruct the range, and the sync
/// lane is the only place that knows which ref it integrated
/// ([`crate::ports::GitSync::pull`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IncomingRangeDto {
    /// HEAD before the run, hex.
    pub base: String,
    /// The commit the run integrated, hex.
    pub tip: String,
    /// Commits reachable from `tip` and not from `base` — the two-dot inbound count, with
    /// merge commits included because the Log lists them and 「查看」 pages them
    /// (measured against `git rev-list --count` and `git log --topo-order` in
    /// `.tmp/incprobe-1212`: the two agree exactly on a range containing merges).
    ///
    /// **Always at least 1.** A range with two distinct endpoints can still have an
    /// inbound count of 0 — `tip` an ancestor of `base` is exactly what a reset to an
    /// older remote tip produces — and the session withholds the whole summary in that
    /// case (see [`crate::app::session::RepoSession::incoming_range`]). That is why the
    /// strip may print this number without a zero of its own to explain: the sentence
    /// 「已并入 0 个提交」 is the confident zero D34 forbids, and it would be the only
    /// sentence the UI could write for a run that discarded commits rather than
    /// received them.
    pub count: u32,
    /// The ref the run integrated, full name (e.g. `refs/remotes/origin/main`), when the
    /// sync lane named one. This is the same string that resolved to [`Self::tip`], so
    /// the strip's 「已从 `origin/main` 并入 …」 names the ref the update actually read,
    /// not a guess from the branch's configured upstream — which can disagree after
    /// `git pull origin topic` on a branch whose upstream is `origin/main`
    /// (`.tmp/inctip-1212/named.log`).
    ///
    /// `None` renders a source-less sentence (「已并入 3 个提交」) rather than a name: the
    /// update really happened, only its origin is unknown. `tip` stays hex for 「查看」
    /// because a ref name is not durable — the cleanup half of Update Project prunes
    /// and deletes refs after this DTO was built.
    pub source_ref: Option<String>,
}

impl IncomingRangeDto {
    /// The wire form of a range whose endpoints are known to differ.
    ///
    /// The count is a parameter rather than a field of [`crate::domain::sync::IncomingRange`]
    /// because counting is a *read*: it walks the parent graph through
    /// [`crate::ports::GitRead::divergence_of`], and `domain/` is the one layer that must not
    /// reach an engine. Keeping the constructor here means the pair and its number still
    /// travel together, so no caller can ship a range without saying how big it is.
    pub fn new(
        range: &crate::domain::sync::IncomingRange,
        count: usize,
        source_ref: Option<String>,
    ) -> Self {
        Self {
            base: range.base.to_hex(),
            tip: range.tip.to_hex(),
            count: count as u32,
            source_ref,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PullResultDto {
    pub snapshot: Snapshot,
    pub conflicts: u32,
    /// What the pull merged, measured against the state the pull started from. `None`
    /// means the engine could not answer — never "merged nothing" — under the same rule as
    /// [`crate::api::ChangeDto::additions`], where an absent number must render nothing
    /// rather than a confident 0.
    pub auto_merge: Option<AutoMergeDto>,
    /// The commits the run brought in, for the strip above the Log
    /// (DESIGN.md 2.10.1 「更新后在 Log 顶部显示 incoming 摘要」). `None` renders no strip at
    /// all — see [`IncomingRangeDto`].
    pub incoming: Option<IncomingRangeDto>,
    /// The run left a merge waiting for its commit. Read from the same operation flags the
    /// conflict banner is built from, *after* the command ran, because nothing else can tell
    /// the two legs apart: with `PullOptions::no_commit` the merge resolved every file and
    /// stopped short of the commit, and every other reading of the repository — a moved
    /// HEAD? staged files? — is also true of a merge that committed. Without this flag the
    /// summary of a run the user deliberately paused says 「更新完成」 while the banner
    /// three pixels away says a merge is in progress.
    ///
    /// `true` covers both uncommitted outcomes — the withheld commit (`conflicts == 0`) and
    /// a conflicted stop (`conflicts > 0`, where the conflict sentence outranks and surfaces
    /// render this second) — because both are the same fact seen from the flags. A failed
    /// read collapses to `false`, the rule [`Self::auto_merge`] gives for a number that
    /// cannot be counted: "done" is the sentence this payload carried before the flag
    /// existed, and a guessed `true` would claim an operation state the read denied.
    pub merge_pending: bool,
}

/// How the 「是否清理已删除分支」half of Update Project was answered
/// (DESIGN.md 2.9.7, 2.9.7). A mode rather than a bare bool because the dialog
/// shows the candidate list and lets rows be unticked, and the engine has to know
/// whether an unticked row means "not this one" or "I could not see them all".
///
/// There is deliberately no per-branch *allow-list* arm. With more candidates than
/// [`crate::domain::update::MAX_CLEANUP_CANDIDATES`] travel to the dialog, an
/// allow-list cannot express "all of them", so the UI would have to send 100 names
/// and quietly delete 150 — a cap deciding what gets destroyed. `AllGone` keeps the
/// engine's rule (upstream gone, not protected, not checked out) authoritative and
/// lets the user only ever *narrow* it, which is the direction a mistake cannot
/// become data loss in: an excluded branch survives, and every branch this deletes
/// is one the remote already deleted and the preview named the count of.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UpdateCleanModeDto {
    /// Leave every branch alone. The default, like [`UpdateOptionsDto::stash_changes`]:
    /// D48's rule that the destructive tier always needs a visible click.
    #[default]
    Off,
    /// Delete every local branch the engine finds whose remote-tracking branch is
    /// gone, except the names in `except` (rows the user unticked). Names are local
    /// branch names, not refs — the same strings
    /// [`crate::domain::update::UpdateCandidateDto::branch`] carried to the dialog.
    AllGone { except: Vec<String> },
}

/// One Update Project run, as the dialog answered it (DESIGN.md 2.9.7).
///
/// The pull half is the existing [`PullOptionsDto`] rather than a copy: Update
/// Project *is* a pull plus two questions, and D48 already converged the three
/// places that used to map the strategy separately. Nesting keeps the wire shape
/// telling the user which questions the update is asking.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOptionsDto {
    /// Strategy and merge flags for the inbound half.
    pub pull: PullOptionsDto,
    /// Park tracked local changes before the pull and bring them back after
    /// (2.10.4 的 Smart Checkout 同族行为, 见 2.11.3). Default off: parking moves
    /// the user's uncommitted work somewhere they cannot see.
    pub stash_changes: bool,
    /// What to do about branches whose remote half is gone.
    pub clean: UpdateCleanModeDto,
}

/// What an Update Project run did.
///
/// The *update* failing is not modelled here: both failure legs of the update
/// itself leave the repository in a state the user has to act on, so they are
/// `ApiError`s carrying the stash selector in `context` — exactly how Smart
/// Checkout reports the same two cases
/// ([`crate::domain::update::UpdateFailure`] names them). A success arm and an
/// error arm for "the update did not happen" would let the shell render a green
/// toast for a repository whose work is sitting in the stash.
///
/// A failed *restore after a landed update* is the mirror image, and it is a
/// success arm: the refs really did move, the cleanup report is real, and the work
/// is safe in a named stash entry. Reporting that as an error would hide all three
/// and skip the undo record for a ref move that happened. So it is two flags on a
/// returned payload — [`Self::stash_failed`] to make the summary say so in words and
/// [`Self::stash_error`] to carry the same code/key/recovery the error leg would
/// have carried, so one renderer covers both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateResultDto {
    pub snapshot: Snapshot,
    /// Conflicts present after the update: from the inbound merge/rebase, from the
    /// restore, or already there before either. Same meaning as
    /// [`PullResultDto::conflicts`], so the banner behaves identically for both
    /// entries into the same merge engine.
    pub conflicts: u32,
    /// What the inbound half merged, counted before the parked work was restored — see
    /// [`PullResultDto::auto_merge`] for the meaning and for why `None` is not zero.
    ///
    /// Restoring first would fold the user's own parked files into the merge's tally: the
    /// index leg cannot tell a restaged file from a merged one, and the park/pop pair is
    /// exactly the sequence that puts both in the same index.
    pub auto_merge: Option<AutoMergeDto>,
    /// The commits the inbound half brought in, for the Log strip — see [`IncomingRangeDto`]
    /// for what the two endpoints are and [`PullResultDto::incoming`] for why `None` renders
    /// nothing. Same value a plain pull of the same options would have carried: the strip
    /// describes the *inbound* half, and Update Project's other two halves (the park and the
    /// cleanup) are not incoming commits.
    ///
    /// Counted before the restore and before the cleanup, for the reason
    /// [`Self::auto_merge`] gives for the tally: the reads describe the run, and both of
    /// those steps change the repository afterwards (the cleanup prunes and deletes refs).
    pub incoming: Option<IncomingRangeDto>,
    /// Whether local work was parked for this run. `false` when the worktree was
    /// clean, when the user did not ask, and when a stash was asked for but git
    /// created no entry — all three mean "nothing was moved anywhere".
    pub stashed: bool,
    /// `true` when the park succeeded but the pop did not, so the user's work is
    /// still in the stash list. Sent as a flag rather than left to be inferred from
    /// [`Self::stashed`] plus a non-empty [`Self::restoreConflicts`]: git can refuse
    /// to pop for a reason that is not a merge conflict, and a UI that infers "the
    /// entry is gone" from an empty conflict list would tell the user their work was
    /// applied when it was not.
    pub stash_failed: bool,
    /// Why the restore failed, when it did: the code, message key, selector in
    /// `context` and recovery action the command layer would have surfaced. `None`
    /// whenever [`Self::stash_failed`] is `false`. This is the only place in the
    /// wire layer where an [`ApiError`] is nested in a success payload, and the
    /// reason it is acceptable is that the alternative — a parallel `{code,
    /// message_key, context, recovery}` quadruple — is the same four fields with a
    /// second renderer to keep honest.
    pub stash_error: Option<ApiError>,
    /// Paths the *restore* turned conflicted, never paths that were already
    /// conflicted on arrival (same diffing rule as
    /// [`super::CheckoutOutcomeDto::Switched::restore_conflicts`], so one rule
    /// covers both parks). Non-empty means the entry is still in the stash list.
    pub restore_conflicts: Vec<String>,
    /// What the cleanup half did. `None` when it was not asked for *or* when it had
    /// nothing to do — [`crate::domain::update::UpdateCleanupDto::is_noop`] — so the
    /// summary sentence only ever has a number to read when there is one.
    pub cleanup: Option<UpdateCleanupDto>,
    /// Whether the *inbound* half left a merge waiting for its commit, read before the
    /// parked work was restored and before the cleanup ran — the same rule
    /// [`Self::auto_merge`] gives for the tally: the reads describe the run, and both later
    /// steps change the repository. Same meaning as [`PullResultDto::merge_pending`], and
    /// the same `false` on a failed read.
    ///
    /// Read for the inbound half rather than sampled at the end because the two halves can
    /// disagree: a restore that failed leaves the user's work in the stash *and* the merge
    /// still uncommitted, and the stash headline is the sentence the user acts on — the
    /// banner underneath is what carries the second fact.
    pub merge_pending: bool,
}

/// The Update Project dialog preview payload (DESIGN.md 2.9.7, 2.9.7).
///
/// Wraps the domain preview with the snapshot the counts were read from: the dialog
/// shows `localChanges` next to the checkbox, and those numbers have to be the ones
/// the change tree is showing, so they must come from one read rather than from a
/// status the shell happens to already hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreviewResultDto {
    pub snapshot: Snapshot,
    pub preview: UpdatePreviewDto,
}

/// One remote that a "fetch every remote" run could not update.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FailedRemoteDto {
    pub remote: String,
    /// Catalog key for *why* (auth vs. transport), never git's own text: git's message is
    /// localized, and the two failure classes need different follow-up actions from the
    /// user (enter a credential vs. check the network).
    pub message_key: String,
}

/// What a fetch actually did, alongside the refreshed snapshot.
///
/// The names are the payload, not counts: the three shapes of
/// [`crate::domain::sync::FetchOutcome`] differ only in which remotes need attention, and a
/// bare number would need new copy in both locales plus a total the caller has to supply.
/// A UI that wants "3 of 5" already has the repository's remote list to divide by, and the
/// summary key tells it which sentence to hang the numbers on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FetchResultDto {
    pub snapshot: Snapshot,
    /// `fetch.complete` / `fetch.partial` / `fetch.cancelled`, or the `fetch.one_*`
    /// variants when only one remote was requested — see
    /// [`crate::domain::sync::FetchOutcome::summary_key`]. Chosen in Rust so a translation
    /// cannot turn a partial fetch into an unqualified success.
    pub summary_key: String,
    pub failed: Vec<FailedRemoteDto>,
    /// Remotes not fetched because the operation stopped before reaching them, including
    /// the one interrupted mid-flight. Deliberately separate from `failed`: nothing about
    /// these remotes is known to be wrong, and telling the user to fix an account that was
    /// never contacted is the mistake this split exists to prevent.
    pub remaining: Vec<String>,
}

impl FetchResultDto {
    /// `true` when every remote the operation was asked to fetch was updated — the only
    /// case the UI may render as an unqualified success.
    pub fn is_complete(&self) -> bool {
        self.failed.is_empty() && self.remaining.is_empty()
    }

    /// Pairs the port's outcome with the snapshot refreshed after it. Lives here so the
    /// summary key, the failed list and the remaining list are read off the outcome in one
    /// place; a caller that built the DTO field by field could pair a `fetch.partial` key
    /// with an empty `failed` and show a success with a warning label.
    ///
    /// `all_remotes` is the requested scope (the caller passes `remote.is_none()`), which
    /// the outcome cannot recover: a succeeded fetch of one remote looks identical to a
    /// succeeded fetch of every remote.
    pub fn new(
        snapshot: Snapshot,
        outcome: crate::domain::sync::FetchOutcome,
        all_remotes: bool,
    ) -> Self {
        let summary_key = outcome.summary_key(all_remotes).to_string();
        let failed = outcome
            .failed()
            .iter()
            .map(|failure| FailedRemoteDto {
                remote: failure.remote.clone(),
                message_key: failure.message_key.clone(),
            })
            .collect();
        let remaining = outcome.remaining().to_vec();
        Self {
            snapshot,
            summary_key,
            failed,
            remaining,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PushResultDto {
    pub push: crate::api::PushStatusDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_hint: Option<crate::api::PushHintDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_error: Option<ApiError>,
}

/// A username/password pair handed over by the user for one target.
///
/// Grouped rather than flattened into two command fields because half of it is never
/// meaningful: git's credential protocol needs both lines to be able to answer, and an
/// `Option<password>` beside a required username would let a caller build a request that
/// can only fail.
///
/// Plain `String` fields, like every other command payload crossing the Tauri boundary:
/// serde must deserialize the secret into a `String` either way, so zeroizing the
/// server-side copy would need a different transport, not a different field type. What
/// the engine *keeps* is a [`crate::domain::credentials::SecretString`], which is
/// redacted in `Debug`, compared in constant time and zeroed on drop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CredentialInputDto {
    pub username: String,
    pub password: String,
}

impl CredentialInputDto {
    /// Converts at the only point a wire credential becomes an engine credential.
    /// Returns `None` for a blank username or password: an empty password is what git
    /// sends when a helper *declines* to answer, so accepting one here would store a
    /// credential guaranteed to fail the next push.
    pub fn into_session(self) -> Option<crate::domain::credentials::SessionCredential> {
        let username = self.username.trim();
        if username.is_empty() || self.password.is_empty() {
            return None;
        }
        Some(crate::domain::credentials::SessionCredential::new(
            username.to_string(),
            self.password,
        ))
    }
}

/// One remote's credential situation, for the credentials panel and the login
/// dialog (DESIGN.md 2.10.4 "HTTPS 认证失败 → 登录对话框", 2.11 "凭据策略").
///
/// Deliberately *not* a list of stored secrets: git's credential protocol has no
/// enumerate operation, so a `fill` probe would return the password itself rather
/// than a list. The only honest per-remote facts are which host the credential
/// protocol would be asked about, whether anything answered for it, and whether the
/// app is holding one in memory for this session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCredentialDto {
    pub name: String,
    /// Masked through [`crate::domain::urlmask::mask_remote_url`] — the same rule the
    /// remote list uses, so a password typed into a remote URL cannot leak through the
    /// credential panel.
    pub url: String,
    /// `protocol://host` as git's credential protocol would key it, or `None` when the
    /// remote is not http(s) and therefore cannot hold a credential entered here
    /// (`credential.protocol_unsupported`). Shown as read-only text so the user can
    /// confirm *which* host a save will touch — with several https remotes on different
    /// hosts, saving by the remote the user happened to click is exactly the
    /// wrong-host mistake the host gate in D36⑦ exists to prevent.
    pub target: Option<String>,
    /// A helper answered the existence probe. `None` when the probe could not run or
    /// the remote has no credential target: three states because "no" and "unknown"
    /// need different copy, and a false "no" makes users re-enter a working password.
    pub stored: Option<bool>,
    /// The app holds a credential for this target in memory for the current session.
    pub session: bool,
    /// The remote URL carries `user:password@`, which beats any helper. Surfaced here
    /// because the credential panel would otherwise report "no credential stored" for a
    /// remote that authenticates from its URL.
    pub credentials_embedded: bool,
}

/// Per-remote credential listing: the session-scoped host names on the side so the
/// panel can say "kept for this session only" without a second round trip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CredentialTargetsDto {
    pub remotes: Vec<RemoteCredentialDto>,
    /// Host names the in-memory store holds, independent of whether the remote still
    /// exists. A remote can be renamed or deleted while its session credential lives on,
    /// and the user needs one place to drop it.
    pub session_targets: Vec<String>,
    /// `settings.credential_mode` as the engine currently applies it: `true` = session
    /// only. The panel shows this next to the per-remote state because a `Session`
    /// policy means a save to the helper store is not what will be used on the next
    /// push, which is otherwise invisible and looks like a broken save button.
    pub session_mode: bool,
    /// Some helper in the user's or system's own config could persist a credential.
    ///
    /// `false` means the "keep this credential" checkbox has to be disabled *with an
    /// explanation*, because `credential approve` exits 0 while storing nothing when the
    /// helper list is empty (measured, D36) — without this flag the UI can only offer an
    /// option that produces "Git accepted it, but nothing saved it" every single time.
    pub helper_available: bool,
}

/// Result of an explicit save or removal.
///
/// `message_key` is resolved in Rust (see
/// [`crate::domain::credentials::CredentialOutcome::save_message_key`]) rather than
/// left as a status enum for the UI to phrase: the difference between "a helper saved
/// it", "git accepted it and nothing saved it" and "we could not check" is the whole
/// value of the operation, and a translation file must not be able to collapse it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CredentialActionDto {
    pub message_key: String,
    /// `protocol://host` the action actually targeted, resolved from the remote *after*
    /// `insteadOf` rewrites. Returned so the notice can name the host the user is
    /// trusting, and so a mis-set rewrite is visible instead of silent.
    pub target: String,
    /// State as read back through the existence probe, for callers that want to refresh
    /// their own badge without re-listing.
    pub stored: bool,
}

/// One row of the worktree panel (DESIGN.md 2.9.2 "Worktree").
///
/// The shape is exactly what one `git worktree list --porcelain` answers, and that
/// limit is the design (see [`crate::domain::worktree`]). The 2.9.2 mock's third column
/// — the dirty badge — is deliberately *not* a field here: it would tax every
/// [`WorktreeMutationDto`] (which embeds this list) with N status scans the user never
/// asked for, and would break this DTO's contract of "one listing, no scanning". Dirt
/// arrives beside it through [`WorktreeDirtiesDto`], joined on [`Self::path`], so the
/// scan stays an explicit, opt-in, capped call. What is *not* offered either way is a
/// guessed badge: an earlier draft of this comment argued a stale badge was worse than
/// none, and the measurement that closed the question is on
/// [`crate::domain::worktree::WorktreeDirtiness`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDto {
    /// Absolute path as git printed it (forward slashes on Windows), so the panel can
    /// reveal or open it without joining anything.
    pub path: String,
    /// Full commit id, or `None` for a bare repository. The panel shortens it with the
    /// same rule the log uses; the full id is sent so "Copy hash" needs no second call.
    #[serde(default)]
    pub head: Option<String>,
    /// Branch name with the `refs/heads/` prefix removed, or `None` when detached,
    /// bare, or mid-operation. Never a raw sha: git reuses its `branch` line during a
    /// rebase or bisect to carry a commit, and offering that as a branch would produce
    /// a checkout against a sha.
    #[serde(default)]
    pub branch: Option<String>,
    /// HEAD is not on a branch, so commits made here belong to none. Rendered as a
    /// badge rather than as an empty branch cell, because an empty cell reads as "the
    /// data did not load".
    pub detached: bool,
    /// Bare repository: no working copy, so nothing can be staged or opened here.
    pub bare: bool,
    /// Locked. The reason, when git recorded one, is repository-controlled free text
    /// and is rendered as data, never as markup (DESIGN.md 4.10).
    pub locked: bool,
    #[serde(default)]
    pub lock_reason: Option<String>,
    /// git considers the registration stale (broken gitdir link, or the directory was
    /// moved). `git worktree prune` is the only fix, which is why the panel offers
    /// Prune rather than a per-row delete for this case.
    pub prunable: bool,
    /// The main working copy. Remove is disabled on this row: git refuses
    /// (`fatal: '<p>' is a main working tree`), and a control that explains itself
    /// beats a dialog that quotes git.
    pub main: bool,
    /// This row is the directory the current tab is showing.
    ///
    /// Computed by comparing with the session root, so it is false for *every* row when
    /// the tab was opened on a linked worktree whose path git spells differently —
    /// which is why it is a separate flag from `main` rather than a derived one.
    pub current: bool,
}

impl WorktreeDto {
    /// Projects one parsed entry onto the wire, given the session root used for the
    /// `current` flag.
    pub fn from_entry(entry: &crate::domain::worktree::WorktreeEntry, current_root: &str) -> Self {
        let scrub = |reason: &str| {
            // Reasons come from `git worktree lock --reason`, i.e. anything a
            // repository author wrote. They pass through the same credential scrub as
            // command output, because a lock reason is a plausible place to hide a
            // token and the panel would print it verbatim.
            crate::domain::urlmask::scrub_credentials(reason)
                .trim()
                .to_string()
        };
        Self {
            path: entry.path.clone(),
            head: entry.head.clone(),
            branch: entry.checked_out_branch().map(str::to_string),
            detached: entry.detached,
            bare: entry.bare,
            locked: entry.is_locked(),
            lock_reason: entry
                .locked
                .as_ref()
                .and_then(|inner| inner.as_ref())
                .map(|reason| scrub(reason.as_str()))
                .filter(|text| !text.is_empty()),
            prunable: entry.is_prunable(),
            main: entry.main,
            current: crate::domain::worktree::same_worktree_path(&entry.path, current_root),
        }
    }
}

/// The worktree list plus the two counts the panel needs for its header.
///
/// `prunable` is repeated as a count on purpose: the Prune button has to be disabled
/// with a reason when there is nothing to prune, and making the UI count the rows
/// itself invites a filter (a search box, a "hide bare" toggle) to silently change
/// what the button thinks it will do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeListDto {
    pub worktrees: Vec<WorktreeDto>,
    pub prunable: u32,
    /// Number of *linked* worktrees, i.e. excluding the main working copy. This is the
    /// number a "Remove" confirmation has to talk about, and it is not `len - 1` in the
    /// UI because a repository whose main copy is missing from the listing (a bare
    /// repository opened from its `--git-dir`) has no main row to subtract.
    pub linked: u32,
}

/// What the new working copy should check out — the three things 2.9.2 "Add" offers.
///
/// The mode carries its own payload rather than sharing one `revision` slot with a mode
/// discriminator, because the shared slot is what made a *feature* impossible: with one
/// string meaning both "the branch to create" and "the revision to start from", a new
/// branch could only ever be cut from HEAD, even though git honours a start point
/// (measured, and the reason [`WorktreeAddTargetDto::NewBranch`] has two fields). It is
/// also what makes an illegal request unrepresentable on the wire instead of something
/// the engine has to diagnose:
///
/// * There is no variant for "`-b" and `--detach` at once, which git rejects outright
///   (measured: `options '-b', '-B', and '--detach' cannot be used together`, rc 128).
///   The old shape had a mode flag plus a detach flag and had to refuse the pair at runtime.
/// * `checkout` with no revision is not expressible as a *mode*: that case is a different
///   operation (`detached`), and the old shape let the dialog's blank field silently become
///   one or the other.
/// * `detached` *may* omit its revision, because there the omission is the intent: detach
///   at HEAD.
///
/// A variant can still arrive with a blank payload (an unfilled dialog), so
/// [`Self::to_shape`] refuses that per slot; the type removes the impossible *combinations*,
/// not the empty fields.
///
/// Field names stay per-variant (`name` / `revision` / `startPoint`) rather than one
/// generic `value`, because the dialog's error text has to say which box is wrong, and a
/// generic field name pushes that distinction into a switch over the tag anyway.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum WorktreeAddTargetDto {
    /// Create `name` and check it out, cut from `start_point` (any revision, e.g. a
    /// branch, a tag, `HEAD~2`) or from HEAD when absent.
    NewBranch {
        name: String,
        #[serde(default)]
        start_point: Option<String>,
    },
    /// Check out an existing revision in the new working copy.
    Checkout { revision: String },
    /// Detached HEAD at `revision`, or at HEAD when it is absent.
    Detached {
        #[serde(default)]
        revision: Option<String>,
    },
}

/// A form slot that carries no text after trimming is an unfilled box, not a request.
fn blank(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

impl WorktreeAddTargetDto {
    /// Projects the wire target onto the domain shape, refusing a target whose payload is
    /// blank in the one slot that cannot be blank.
    ///
    /// This lives on the DTO rather than inline in the session because it is the boundary
    /// where a form submission becomes an operation: a space-only field is an unfilled
    /// dialog, not a request, and only this layer knows which slot the dialog marks.
    /// Trimming happens here too, so the value that is validated, spawned and echoed back
    /// to the panel is the same string.
    pub fn to_shape(&self) -> Result<crate::domain::worktree::WorktreeAddShape<'_>, ApiError> {
        use crate::domain::worktree::WorktreeAddShape as Shape;
        // Blank-on-purpose vs blank-by-accident: a detached tree with no revision means
        // "detach at HEAD" and is the user's request, so that slot is cleared to `None`.
        // For the other two shapes an empty field is an unfilled dialog, and letting it
        // through would change which operation runs — hence a named error per slot rather
        // than a default. The keys are the ones the panel marks inline.
        match self {
            Self::NewBranch { name, start_point } => {
                let name = blank(name).ok_or_else(|| {
                    ApiError::new(crate::ports::E_INVALID_REF, "worktree.branch_name_required")
                })?;
                Ok(Shape::NewBranch {
                    name,
                    start_point: start_point.as_deref().and_then(blank),
                })
            }
            Self::Checkout { revision } => {
                // Checking out "nothing" is not a thing: without a revision git would use
                // this worktree's HEAD, which is what `Detached` says explicitly. Keeping
                // the two shapes disjoint is what stops the dialog's default from silently
                // becoming a different operation.
                let revision = blank(revision).ok_or_else(|| {
                    ApiError::new(
                        crate::ports::E_WORKTREE_REQUEST_INVALID,
                        "worktree.origin_required",
                    )
                })?;
                Ok(Shape::Checkout { revision })
            }
            Self::Detached { revision } => Ok(Shape::Detached {
                revision: revision.as_deref().and_then(blank),
            }),
        }
    }
}

/// `worktreeAdd`: creates a linked working copy (2.9.2 "Add").
///
/// The request is `path` plus one explicit [`WorktreeAddTargetDto`] rather than a path and
/// a bag of optional fields, because inferring the operation from which field happens to be
/// filled is exactly what git does when it guesses and gets it wrong (plain
/// `git worktree add <path>` silently creates a branch named after the directory). Keeping
/// "which of the three did the user pick, and with what" in one value on the wire means a UI
/// refactor cannot send a request whose meaning the engine has to reconstruct.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeAddRequestDto {
    /// Where to create it. May be relative to the repository root; the panel sends
    /// what the user confirmed in the directory picker, and validation happens in the
    /// engine before anything spawns (see
    /// [`crate::domain::worktree::worktree_add_args`]).
    pub path: String,
    /// Kept flat beside `path` rather than duplicated into every target variant: every
    /// variant needs both, and a caller that has to switch on the target to read the
    /// destination would do it in three places that can disagree.
    pub target: WorktreeAddTargetDto,
    /// Whether the repository's `post-checkout` hook may run.
    ///
    /// `None` follows the global `git.runHooks` setting, `Some(false)` skips the hook for
    /// this one creation — the same two-state shape as
    /// [`crate::api::CommitOptionsDto::run_hooks`]
    /// (DESIGN.md 2.11.2, 2.11.2), so the settings page needs no new control to affect this lane. The
    /// panel does not expose the explicit form yet; the field exists because the setting
    /// is a global intent that has to reach the spawn, and a `bool` here would silently
    /// override the user's setting with whatever the UI happened to send.
    ///
    /// `true` does not mean "safe": a checkout also applies `.gitattributes` smudge
    /// filters, so the trust audit stays in front of this operation either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_hooks: Option<bool>,
}

/// Result of a worktree write.
///
/// Returns the refreshed list rather than an `OkDto`: creating or removing a worktree
/// changes the row set, and a second round trip from the UI to re-list would show a
/// panel that is briefly wrong (and, for Prune, would lose the list of what was
/// actually removed — `git worktree prune` has no machine-readable output).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMutationDto {
    pub worktrees: WorktreeListDto,
    /// Paths the operation actually affected. For `worktreeRemove` this is the one path
    /// or nothing; for `worktreePrune` it is what git forgot, which can be fewer than
    /// the dry run promised (a lock, or a race with another window).
    pub affected: Vec<String>,
}

/// Which badge the worktree panel draws for one row, and why it may draw none.
///
/// Six states rather than a boolean because "clean" is a claim with consequences: it is what
/// makes the Remove control on the same row safe to press. A row that was never scanned,
/// could not be scanned, or has no working copy at all must say so instead of falling into the
/// optimistic arm — and the panel renders `not_scanned` as *no badge*, never as the
/// optimistic one, until [`crate::api::RepoCommand::WorktreeDirties`] answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeDirtyStateDto {
    /// Scanned: matches HEAD and the index, nothing untracked.
    Clean,
    /// Scanned: at least one staged, unstaged or untracked path.
    Dirty,
    /// The scan ran and could not answer (directory vanished, git refused).
    Unknown,
    /// A bare repository: nothing can be uncommitted where no working copy exists.
    NoWorkingCopy,
    /// A prunable registration: the working copy is not at the recorded path.
    Unavailable,
    /// No answer was produced for this row, either because the scan is still ahead of
    /// it or because [`crate::domain::worktree::WORKTREE_DIRTY_SCAN_CAP`] dropped it.
    #[serde(rename = "not_scanned")]
    NotScanned,
}

/// The 2.9.2 panel's third column for a row whose scan did run.
///
/// A total map, not a fallible conversion: the domain tri-state and three of the six wire
/// states are the same three words, and the three the domain cannot express (`not_scanned`,
/// `no_working_copy`, `unavailable`) are exactly the rows the planner routes away from a scan
/// — so there is no input here that has no answer.
impl From<WorktreeDirtiness> for WorktreeDirtyStateDto {
    fn from(dirt: WorktreeDirtiness) -> Self {
        match dirt {
            WorktreeDirtiness::Clean => Self::Clean,
            WorktreeDirtiness::Dirty => Self::Dirty,
            WorktreeDirtiness::Unknown => Self::Unknown,
        }
    }
}

/// The badge for a row that was never scanned because it has no working copy to scan.
///
/// The two arms exist because they need different copy and different caution. A **bare**
/// repository is a deliberate thing a user may well keep on purpose, and "nothing can be
/// uncommitted where no checkout exists" is a fact. A **prunable** registration is broken:
/// git has a record whose directory is gone, so the panel must not imply the working copy
/// is merely clean — it says the working copy is missing, which is also what makes Prune the
/// right control rather than Remove.
///
/// This is the tail of a *safety* rule, not styling: a badge that reads "clean" is what makes
/// the Remove control next to it safe to press, which is why the domain planner routes these
/// rows here **before** anything is scanned
/// ([`crate::domain::worktree::DirtyRowDecision::NoWorkingCopy`]) rather than letting a scan
/// answer be overruled afterwards.
pub fn no_working_copy_state(bare: bool) -> WorktreeDirtyStateDto {
    if bare {
        WorktreeDirtyStateDto::NoWorkingCopy
    } else {
        WorktreeDirtyStateDto::Unavailable
    }
}

/// One row of the dirty-scan answer (2.9.2 "路径 + 分支 + dirty 标记").
///
/// `path` is the join key onto [`WorktreeDto::path`], spelled by git (forward slashes
/// on Windows). Joining by path rather than carrying a `dirty` field on the row itself
/// is deliberate: [`WorktreeMutationDto`] embeds a whole [`WorktreeListDto`], so a
/// field there would tax every Add/Remove/Prune reply with N status scans the user never
/// asked for, and would break the list DTO's contract of "exactly one
/// `worktree list --porcelain`".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDirtyDto {
    pub path: String,
    pub state: WorktreeDirtyStateDto,
}

/// Everything the panel needs to paint its dirty column.
///
/// Deliberately small: one state per listed row plus the one number the rows cannot express.
/// An earlier draft also carried `current_path`, `current_state` and `skipped`, and all three
/// were dropped once every row started answering — each was a summary of information the
/// `dirties` list already contains, which makes it a second source that can drift. Only
/// `unscanned` survives, because "the budget ran out" and "this tab has no snapshot yet" are
/// the same row state (`not_scanned`) and the footer must not blame the budget for a row that
/// was simply never looked at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDirtiesDto {
    /// One entry per listed row, in git's listing order (main worktree first), so badges
    /// fill top-down. Rows are addressed by `path` rather than by index: the panel holds its
    /// own listing, and the two replies are independent commands that need not have been
    /// planned against the same generation of it.
    pub dirties: Vec<WorktreeDirtyDto>,
    /// Readable rows dropped by the cost cap. The panel must disclose a non-zero count — a
    /// silently missing badge reads as "clean". See
    /// [`crate::domain::worktree::WORKTREE_DIRTY_SCAN_CAP`].
    pub unscanned: u32,
}

/// The one action a submodule row offers, mirroring
/// [`crate::domain::submodule::SubmoduleAction`].
///
/// An enum on the wire rather than the `canUpdate` / `canInit` booleans this lane
/// previously carried, because both labels sit on **one** command
/// ([`crate::ports::GitSubmodule::submodule_update`], which always passes
/// `--init`): two independent booleans for one call invite a UI to render "if
/// either" or to pick the label that matches only some states. A `Populated` row
/// whose checkout trails the recording and an `Uninitialized` row need the same
/// command with different words, and `null` — "no action" — is a third answer
/// neither boolean could express without lying. See the domain method for the
/// state table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SubmoduleActionDto {
    /// Registered, no checkout: this click clones, so it may reach the network.
    Init,
    /// Existing checkout moves onto the commit the superproject records.
    Update,
}

impl From<crate::domain::submodule::SubmoduleAction> for SubmoduleActionDto {
    fn from(value: crate::domain::submodule::SubmoduleAction) -> Self {
        use crate::domain::submodule::SubmoduleAction as A;
        match value {
            A::Init => Self::Init,
            A::Update => Self::Update,
        }
    }
}

/// Whether a row's manifest URL and its local registration can be compared, and
/// whether they agree — the wire form of
/// [`crate::domain::submodule::UrlSyncState`].
///
/// Four states where a UI would happily accept a boolean; see
/// [`SubmoduleRowDto::url_sync`] for the two "draw nothing" states that make the
/// difference load-bearing. `snake_case` like the sibling submodule enums so the
/// panel's badge copy keys off the same naming as `state` and `deviationClass`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SubmoduleUrlSyncDto {
    /// No comparison possible; **render no badge**. The `Default` is deliberate:
    /// a payload from an older engine, or a lane that never read config, lands
    /// here rather than panicking or claiming `matching`.
    #[default]
    Unknown,
    /// The manifest URL is relative, so what git registers is its *resolution*,
    /// not its text — the two strings are not comparable and no badge may be
    /// drawn.
    ///
    /// Not a corner case: `.tmp/probe47.log` D2 set `url = ../child`, ran Sync
    /// and got rc 0 with `Synchronizing submodule url for 'sub'` while the
    /// registration held the absolute local path, i.e. a textual check calls a
    /// healthy repository out-of-date forever. So this state draws no badge and
    /// names no fix — Sync stays available as its own command, but this row gives
    /// the panel no reason to suggest it.
    Relative,
    /// Both known, byte-identical.
    Matching,
    /// Both known, different: the manifest moved and Sync has not run. This is
    /// the only state that may say "out of date", and the only one where Sync is
    /// worth offering.
    OutOfSync,
}

impl From<crate::domain::submodule::UrlSyncState> for SubmoduleUrlSyncDto {
    fn from(value: crate::domain::submodule::UrlSyncState) -> Self {
        use crate::domain::submodule::UrlSyncState as S;
        match value {
            S::Unknown => Self::Unknown,
            S::Relative => Self::Relative,
            S::Matching => Self::Matching,
            S::OutOfSync => Self::OutOfSync,
        }
    }
}

/// `repo_dispatch { type: "submoduleUpdate" }` body (2.9.2 "Update / Init").
///
/// `paths` is required and non-empty, and the emptiness check is a product
/// decision, not validation theatre: with no pathspec git applies the command to
/// *every* submodule, so a UI bug that sent `[]` would silently clone and check
/// out children the user never selected — the same unbounded-fan-out reason that
/// keeps `--recursive` off the port. "Update all" is sent as the explicit full
/// list the listing produced, which also lets the confirmation dialog name every
/// repository it is about to touch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SubmoduleUpdateRequestDto {
    /// Selected submodule paths, repo-relative with forward slashes — exactly the
    /// strings the rows carry, so the panel cannot address a path the listing
    /// never produced. Each is path-framed as a literal pathspec by the domain
    /// builder, which is also what stops a name beginning with `-` from becoming
    /// an option.
    pub paths: Vec<String>,
    /// Discard the child's uncommitted work and force the recorded checkout.
    ///
    /// No default, here or anywhere in the pipeline, and the reason is measured:
    /// `.tmp/probe36.log` F_force_dirty shows a forced update replaced a tracked
    /// edit at rc 0, and `.tmp/probe37.log` U2 shows the same for a file that was
    /// **untracked** — content with no git object anywhere, unrecoverable. So the
    /// UI must show which files are at stake before offering it, and a `bool` with
    /// a serde default would let a caller forget that. `false` is what git's own
    /// refusal does anyway (E_SUBMODULE_CHILD_DIRTY / _CHILD_UNTRACKED).
    pub force: bool,
    /// Whether the child's `post-checkout` hook may run.
    ///
    /// Same two-state shape as [`WorktreeAddRequestDto::run_hooks`] and for the
    /// same reason: `None` follows the global `git.runHooks` setting (resolved by
    /// the router, the only layer holding settings), `Some(false)` skips the hook
    /// for this one call. Not theatre — `.tmp/probe36.log` H_child_hook measured
    /// the child's hook firing during `submodule update --init --checkout`, and
    /// H_hook_override measured the `-c core.hooksPath=` override suppressing it
    /// while the checkout still succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_hooks: Option<bool>,
    /// Allow the `file://` transport for this one call.
    ///
    /// A per-request, user-confirmed opt-in, never applied automatically by the
    /// engine: git blocks local-path submodule clones by default (CVE-2022-39253),
    /// and a repository-local `protocol.file.allow=always` is on the trust
    /// module's list of keys that make a repository report as dangerous. Without
    /// this field a local-filesystem child is simply unusable
    /// (`.tmp/probe35.log` U_init_noallow: rc 1, `fatal: transport 'file' not
    /// allowed`, nothing written), so the alternative to exposing it is a refusal
    /// the user cannot get past — which is why it is exposed and why the copy that
    /// sets it has to say that it widens what this click may read.
    #[serde(default)]
    pub local_transport: bool,
}

/// `repo_dispatch { type: "submoduleSync" }` body (2.9.2 "Sync").
///
/// Non-empty for the same reason as [`SubmoduleUpdateRequestDto::paths`], and it
/// is the only field: sync neither moves a checkout nor runs a hook, so it has no
/// `force`, no `run_hooks` and no transport concern — it copies the manifest URL
/// into the two config places git remembers (`.tmp/probe40.log` P1b). Keeping the
/// variants separate rather than one request with ignored fields is what stops a
/// "Sync" click from appearing to have options that do nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SubmoduleSyncRequestDto {
    pub paths: Vec<String>,
}

/// The refreshed listing after a submodule write, plus the rows it touched.
///
/// Same shape and reasoning as [`WorktreeMutationDto`]: the panel never renders a
/// state the engine invented, and a submodule write in particular can leave the
/// rows in a combination no caller could predict (one stale child URL blocks every
/// child in the call — `.tmp/probe36.log` R_partial_clone), so the answer is
/// whatever git reports now, not an optimistic patch of the previous list.
///
/// `affected` comes from the caller's own selection rather than from git's output,
/// because output is not a reliable signal here: a sync prints one line per
/// *registered* child whether or not its URL changed (`.tmp/probe40.log` P2), and
/// an update that had nothing to do prints nothing at all (probe36 K). The panel
/// uses it to highlight rows, never to claim success — success is the states in
/// `submodules`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SubmoduleMutationDto {
    pub submodules: SubmoduleListDto,
    pub affected: Vec<String>,
}

/// The submodule lifecycle state, as the panel renders it (2.9.2 "Submodule").
///
/// A mirror of [`crate::domain::submodule::SubmoduleState`] rather than a wire
/// invention: the five states are exactly the shapes the domain derives from
/// manifest × status × gitlink presence, and the panel's per-row action set keys
/// off them. The action itself travels on the row as
/// [`SubmoduleRowDto::action`] rather than being re-derived from this tag in
/// TypeScript, so the Rust state table stays the single authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SubmoduleStateDto {
    Missing,
    Unconfigured,
    Uninitialized,
    MergeConflicted,
    Populated,
}

impl From<crate::domain::submodule::SubmoduleState> for SubmoduleStateDto {
    fn from(value: crate::domain::submodule::SubmoduleState) -> Self {
        use crate::domain::submodule::SubmoduleState as S;
        match value {
            S::Missing => Self::Missing,
            S::Unconfigured => Self::Unconfigured,
            S::Uninitialized => Self::Uninitialized,
            S::MergeConflicted => Self::MergeConflicted,
            S::Populated => Self::Populated,
        }
    }
}

/// The ↑/↓ badge class (2.9.2). Mirrors [`crate::domain::submodule::DeviationClass`];
/// `unknown` is a rendered state ("not counted yet / not countable"), not an
/// absence — the domain says `deviation: None` for the absence and the class
/// says what the row must draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DeviationClassDto {
    Ahead,
    Behind,
    Diverged,
    Matching,
    Unknown,
}

impl From<crate::domain::submodule::DeviationClass> for DeviationClassDto {
    fn from(value: crate::domain::submodule::DeviationClass) -> Self {
        use crate::domain::submodule::DeviationClass as C;
        match value {
            C::Ahead => Self::Ahead,
            C::Behind => Self::Behind,
            C::Diverged => Self::Diverged,
            C::Matching => Self::Matching,
            C::Unknown => Self::Unknown,
        }
    }
}

/// Raw ↑/↓ counts beside the class, so the row can say "2 ahead, 1 behind"
/// rather than only "diverged" (2.9.2 draws both).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitDeviationDto {
    pub ahead: u32,
    pub behind: u32,
}

/// One submodule row (2.9.2 "Submodule": "列表显示 commit 偏差（↑/↓）与 dirty").
///
/// `action` is the row's write affordance and is `None` for the states where no
/// command is safe; the command itself is
/// [`SubmoduleUpdateRequestDto`](crate::api::advanced::SubmoduleUpdateRequestDto)
/// dispatched through `repo_dispatch { type: "submoduleUpdate" }`. The predicate
/// travels on the row instead of being re-derived from `state` in TypeScript so
/// the Rust state table stays the single authority.
///
/// Credential posture (DESIGN.md 4.10): `url` is manifest content and people
/// write `https://user:token@host/…` into it, so it ships masked plus a flag
/// (the same `RemoteEntryDto` shape, so the panel's warning copy is shared),
/// and `describe` is repository-controlled free text run through
/// [`crate::domain::urlmask::scrub_credentials`] like the worktree lock reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SubmoduleRowDto {
    /// Repo-relative path, forward slashes (the [`crate::domain::ids::RepoPath`]
    /// the join keyed on), so the panel can reveal it without joining anything.
    pub path: String,
    /// The `[submodule "<name>"]` section name — `git submodule sync`'s
    /// addressing unit and not always derivable from `path` (2.9.2). `None`
    /// exactly when `state` is `unconfigured`: no manifest, no name.
    #[serde(default)]
    pub name: Option<String>,
    /// Masked manifest URL; `None` when the manifest omits `url` (then the row
    /// explains why Sync is the named fix) or the row has no manifest at all.
    #[serde(default)]
    pub url: Option<String>,
    /// The *unmasked* URL carried userinfo (4.10 warning flag, same posture as
    /// [`crate::api::advanced::RemoteEntryDto`]).
    pub credentials_embedded: bool,
    /// Configured branch from the manifest, for the detail line.
    #[serde(default)]
    pub branch: Option<String>,
    pub state: SubmoduleStateDto,
    /// `'+'`: checked out at a commit other than the gitlink the *index*
    /// records. Separate from `deviation` (which compares against the recorded
    /// commit after the manifest join), because the two disagree daily in real
    /// repositories and the panel draws both (domain `SubmoduleView` doc).
    pub head_differs_from_index: bool,
    /// Child worktree holds unrecorded work (`M`/`U` S-flags).
    pub dirty: bool,
    /// `None` until the adapter's probe pass counted this row — and `None`
    /// forever for states with no checkout, or rows past the probe cap (see
    /// [`SubmoduleListDto::deviation_truncated`]).
    #[serde(default)]
    pub deviation: Option<CommitDeviationDto>,
    /// What to draw for `deviation`, including the honest `unknown`.
    pub deviation_class: DeviationClassDto,
    /// `git describe` suffix from the status line, credential-scrubbed.
    #[serde(default)]
    pub describe: Option<String>,
    /// The row's write affordance: which verb to label the action button, or
    /// `None` when no submodule command is safe for this state.
    #[serde(default)]
    pub action: Option<SubmoduleActionDto>,
    /// The URL the *child* is actually registered with, masked like [`Self::url`],
    /// or `None` when there is no child to ask (never initialized) or the probe
    /// pass did not reach this row.
    ///
    /// This is what makes Sync explainable instead of superstitious. `.tmp/probe40.log`
    /// P1a measured that after a `.gitmodules` URL edit, `update` alone leaves the
    /// child on the old remote and the user's next fetch inside it dies with
    /// `fatal: '<old url>' does not appear to be a git repository` — a message that
    /// never mentions the manifest two directories up. With both URLs on the row the
    /// panel can say "the submodule still points at the old address" *before* that
    /// fetch, and name Sync as the fix. Masked for the same 4.10 reason as `url`, and
    /// absent rather than empty when unknown, so "not measured" can never render as
    /// "differs".
    #[serde(default)]
    pub registered_url: Option<String>,
    /// Whether the two URLs agree — or whether they *can* be compared at all.
    ///
    /// An enum rather than the `out_of_sync: bool` this field started as, for the
    /// same reason [`SubmoduleRowDto::action`] replaced `can_update`/`can_init`: a
    /// boolean cannot distinguish "checked and differs" from "could not check", and
    /// the difference is the whole product question here. Two of the four states
    /// mean "draw nothing" and mean it for opposite reasons — an uninitialized
    /// child has no registration to compare (`.tmp/probe39.log` C3: Sync writes
    /// nothing until `--init` runs), while a *relative* manifest URL is resolved by
    /// git into an absolute registration and can never match textually
    /// (`.tmp/probe47.log` D2: Sync reports `Synchronizing submodule url for 'sub'`
    /// at rc 0 and the two strings still differ). A bool forces one of those two
    /// into a false badge, and a false "out of date, run Sync" on a healthy
    /// monorepo is the kind of wrongness that teaches users to ignore the panel.
    ///
    /// Computed engine-side because the two URLs arrive masked, and two *different*
    /// tokens can mask to the same display text (`https://***@host/a` vs
    /// `https://***@host/b`): the only meaningful comparison is the one made on the
    /// pre-masking strings, which is [`crate::domain::submodule::compare_registration_url`].
    pub url_sync: SubmoduleUrlSyncDto,
}

impl SubmoduleRowDto {
    /// Projects a domain row. Masking happens here, at the wire boundary, and
    /// nowhere earlier: the engine needs the real URL for future write lanes,
    /// the display must never see one.
    pub fn from_view(view: &crate::domain::submodule::SubmoduleView) -> Self {
        let url = view
            .config
            .as_ref()
            .and_then(|c| c.url.as_deref())
            .map(crate::domain::urlmask::mask_remote_url);
        let credentials_embedded = view
            .config
            .as_ref()
            .and_then(|c| c.url.as_deref())
            .is_some_and(crate::domain::urlmask::has_embedded_credentials);
        Self {
            path: view.path.as_str().to_string(),
            name: view.config.as_ref().map(|c| c.name.clone()),
            url,
            credentials_embedded,
            branch: view.config.as_ref().and_then(|c| c.branch.clone()),
            state: view.state.into(),
            head_differs_from_index: view.head_differs_from_index,
            dirty: view.dirty,
            deviation: view.deviation.map(|d| CommitDeviationDto {
                ahead: d.ahead,
                behind: d.behind,
            }),
            deviation_class: view.deviation_class().into(),
            describe: view
                .describe
                .as_deref()
                .map(crate::domain::urlmask::scrub_credentials),
            action: view.action().map(Into::into),
            // Masked on the way out; `url_sync` was already computed on the real
            // strings, so masking here cannot corrupt the comparison.
            registered_url: view
                .registered_url
                .as_deref()
                .map(crate::domain::urlmask::mask_remote_url),
            url_sync: view.url_sync.into(),
        }
    }
}

/// `repo_dispatch { type: "submodules" }` answer (2.9.2).
///
/// No row cap and no `truncated` flag on the list itself: unlike ignored paths,
/// the input is the index's gitlink set plus the manifest, so there is no
/// `node_modules`-shaped flood to cap — but the *deviation pass* is spawn-bound
/// (two child-repo spawns per populated row), so honesty travels as this one
/// flag: `true` means at least one populated row carries no deviation because
/// it was never counted, and the panel must render those rows as unknown, not
/// as in-sync (D32).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SubmoduleListDto {
    pub submodules: Vec<SubmoduleRowDto>,
    pub deviation_truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum TagPushModeDto {
    None,
    All,
    CurrentBranch,
}

impl From<TagPushModeDto> for TagPushMode {
    fn from(value: TagPushModeDto) -> Self {
        match value {
            TagPushModeDto::None => Self::None,
            TagPushModeDto::All => Self::All,
            TagPushModeDto::CurrentBranch => Self::CurrentBranch,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PushOptionsDto {
    pub remote: Option<String>,
    pub branch: String,
    pub set_upstream: bool,
    pub force_with_lease: bool,
    pub tags: TagPushModeDto,
    /// Push All up to Here: use this commit as the branch tip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_to_here: Option<String>,
    /// Push to this remote branch instead of the upstream's branch name.
    /// `None` keeps the pre-existing `push <remote> <branch>` behaviour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PushPreviewDto {
    pub commits: Vec<crate::api::CommitDto>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StashDto {
    pub selector: String,
    pub index: u32,
    /// Stable identity of the entry (see `domain::stash::StashEntry::oid`); the
    /// selector is only valid inside this list response.
    pub oid: String,
    /// Creation time in unix seconds (`domain::stash::StashEntry::time`), named
    /// `time` as in every other read model that carries a commit instant.
    ///
    /// `f64` on the wire for the same reason as `CommitDto::time`: specta refuses
    /// `i64` because JavaScript numbers cannot hold one, and the TypeScript
    /// mirror must describe what actually crosses the boundary rather than what
    /// the Rust field is.
    #[specta(type = f64)]
    pub time: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl From<&StashEntry> for StashDto {
    fn from(entry: &StashEntry) -> Self {
        Self {
            selector: entry.selector.clone(),
            index: entry.index as u32,
            oid: entry.oid.to_hex(),
            time: entry.time,
            message: entry.message.clone(),
            branch: entry.branch.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StashListDto {
    pub entries: Vec<StashDto>,
}

/// Request shape for *Manage Remotes* write operations (2.11.1 `addRemote`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDto {
    pub name: String,
    pub url: String,
}

/// One row of the Remotes list (2.11.1).
///
/// Deliberately a different type from [`RemoteDto`]: an answer must not be
/// mistaken for a request, because the answer is *not* the stored value.
/// `url` is the credential-masked form (DESIGN.md 4.10 — a remote may
/// legitimately be `https://user:token@host/…`, and the list is a display
/// surface), so this struct carries the flag that lets the dialog explain the
/// difference instead of silently showing a shorter URL than the one git uses.
/// Editing therefore always starts from an empty URL field, never from here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntryDto {
    pub name: String,
    pub url: String,
    pub credentials_embedded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteListDto {
    pub remotes: Vec<RemoteEntryDto>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ResetModeDto {
    Soft,
    Mixed,
    Hard,
    Keep,
}

impl From<ResetModeDto> for ResetMode {
    fn from(value: ResetModeDto) -> Self {
        match value {
            ResetModeDto::Soft => Self::Soft,
            ResetModeDto::Mixed => Self::Mixed,
            ResetModeDto::Hard => Self::Hard,
            ResetModeDto::Keep => Self::Keep,
        }
    }
}

/// How a merge attempt ended (2.9.1): the wire form of the `MergeOutcome`
/// shape tag; the payload stays flat so the UI reads one object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum MergeOutcomeKindDto {
    FastForward,
    Merged,
    Conflicts,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MergeOutcomeDto {
    pub kind: MergeOutcomeKindDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub conflicts: u32,
}

impl From<MergeOutcome> for MergeOutcomeDto {
    fn from(outcome: MergeOutcome) -> Self {
        match outcome {
            MergeOutcome::FastForward { head } => Self {
                kind: MergeOutcomeKindDto::FastForward,
                head: Some(head.to_hex()),
                commit: None,
                conflicts: 0,
            },
            MergeOutcome::Merged { commit } => Self {
                kind: MergeOutcomeKindDto::Merged,
                head: None,
                commit: Some(commit.to_hex()),
                conflicts: 0,
            },
            MergeOutcome::Conflicts { count } => Self {
                kind: MergeOutcomeKindDto::Conflicts,
                head: None,
                commit: None,
                conflicts: count as u32,
            },
        }
    }
}

/// What a path-scoped drop did (DESIGN.md 2.11.4 「Drop Selected Changes」).
///
/// The wire mirror of [`crate::ports::DropChanges`], kept here because `domain` stays
/// std-only (D20): the route is a domain decision, the DTO is what the toast renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DropRouteDto {
    /// HEAD was the target: one amended commit, nothing replayed.
    HeadAmend,
    /// The target was below HEAD, so the commits above it were re-created.
    RebaseAmend,
    /// The selection covered every path the commit touched, so this became a full drop.
    WholeCommit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DropChangesDto {
    pub route: DropRouteDto,
    /// Expanded path set the reverse patch actually covered, rename partners included.
    pub paths: Vec<String>,
    /// Commits re-created with new ids. Non-zero means branch tips and local tags moved,
    /// which is the consequence the summary has to state out loud.
    pub replayed: u32,
    /// `true` when the replay stopped on a conflict and the sequence is still parked —
    /// the conflict banner owns what happens next (2.10.2), so the toast must not claim
    /// the rewrite finished.
    pub conflict_pending: bool,
}

impl DropChangesDto {
    /// `replay_parked` is passed in rather than carried by the engine's answer on purpose:
    /// "a sequence is still live" already has one source of truth (the operation flags the
    /// banner is built from, [`crate::ports::GitWrite::operation_state`]), and a second
    /// boolean inside [`crate::ports::DropChanges`] could only ever agree with it or lie.
    pub fn new(changes: crate::ports::DropChanges, replay_parked: bool) -> Self {
        use crate::domain::history::DropRoute;
        Self {
            route: match changes.route {
                DropRoute::HeadAmend => DropRouteDto::HeadAmend,
                DropRoute::RebaseAmend => DropRouteDto::RebaseAmend,
                DropRoute::WholeCommit => DropRouteDto::WholeCommit,
            },
            paths: changes
                .paths
                .iter()
                .map(|path| path.as_str().to_string())
                .collect(),
            // `usize` on the wire would make specta emit a type it refuses; the count is
            // bounded by the number of commits in a repository, far below `u32::MAX`.
            replayed: changes.replayed as u32,
            conflict_pending: replay_parked,
        }
    }
}

/// Wire form of [`crate::domain::rebase::RebasePause`]: which arm the sequencer is in,
/// plus the two facts the conflict banner cannot derive from `rebase: true`.
///
/// `kind` is a separate enum rather than a tag on a tagged enum because
/// [`GitOpStateDto`] is embedded flat into command results and its generated TS type is
/// read field-by-field; a `{ type: ... }` union there would push a discriminated-union
/// narrowing step into every call site for no gain. `MergeOutcomeKindDto` is the same
/// shape for the same reason.
///
/// `label_key` is the state's own sentence key, owned here rather than restated in the
/// UI, following `UndoEligibilityDto` (`oplog::UndoKind::label_key`): a UI that
/// re-derived the wording would need the same marker measurements this type documents,
/// and drift would show up as a banner that describes the wrong state — the one failure
/// mode this whole type exists to remove. The keys live in `ui/src/i18n/engineMessages.ts`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RebasePauseDto {
    pub kind: RebasePauseKindDto,
    /// Only true for a stopped rebase whose sequencer left an `edit` marker. This is the
    /// flag a destructive-action guard must key on: at an `edit` stop the user has
    /// usually staged exactly what they meant to keep, and `git rebase --skip` destroys
    /// it while exiting 0 with a success message (measured — see `RebasePause`).
    pub editing: bool,
    /// Full oid the sequencer stopped on, when the markers name one. Full rather than
    /// abbreviated on purpose: this string appears in a confirmation the user may act on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Entries already replayed, 1-based. `None` whenever the pair is missing or
    /// contradicts itself, so the UI never renders a progress figure the engine could
    /// not stand behind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<u32>,
    /// Entries the sequencer was given. Paired with `done`; both arrive together or
    /// neither does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_key: Option<String>,
}

/// Which arm [`crate::domain::rebase::RebasePause`] is in. `running` covers "no rebase"
/// and "rebase replaying" together, because the pause classifier can tell those apart
/// from nothing the markers expose (a `break` stop looks exactly like a replay) and the
/// banner must not narrate either one as a stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum RebasePauseKindDto {
    #[default]
    Running,
    Applying,
    Stopped,
}

impl From<RebasePause> for RebasePauseDto {
    fn from(pause: RebasePause) -> Self {
        let (kind, progress) = match pause {
            RebasePause::Running => (RebasePauseKindDto::Running, None),
            RebasePause::Applying { progress } => (RebasePauseKindDto::Applying, progress),
            RebasePause::Stopped { progress, .. } => (RebasePauseKindDto::Stopped, progress),
        };
        // `label_key()` is `None` for exactly the arm the UI must stay quiet about
        // (a replaying rebase is not a pause and has nothing to offer besides
        // waiting), so `None` here means "render no notice", not "key missing".
        let label_key = pause.label_key().map(str::to_string);
        Self {
            kind,
            editing: pause.is_edit_stop(),
            commit: pause.commit().map(|oid| oid.to_hex()),
            done: progress.map(|p| p.done),
            total: progress.map(|p| p.total),
            label_key,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitOpStateDto {
    pub merge: bool,
    pub rebase: bool,
    pub cherry_pick: bool,
    pub revert: bool,
    pub conflicts: bool,
    pub blocked: bool,
    /// Present only for a rebase: which kind of pause, and what it costs to leave it.
    pub rebase_pause: RebasePauseDto,
}

impl From<GitOpFlags> for GitOpStateDto {
    fn from(flags: GitOpFlags) -> Self {
        let conflicts = flags.unmerged_paths;
        Self {
            merge: flags.merge_head,
            rebase: flags.rebase_merge || flags.rebase_apply,
            cherry_pick: flags.cherry_pick_head,
            revert: flags.revert_head,
            conflicts,
            blocked: conflicts
                || flags.merge_head
                || flags.rebase_merge
                || flags.rebase_apply
                || flags.cherry_pick_head
                || flags.revert_head,
            rebase_pause: flags.rebase_pause.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictContentDto {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ours: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theirs: Option<String>,
    /// Current worktree content (may still contain conflict markers).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged: Option<String>,
    pub binary: bool,
}

/// Which side of a block a mechanical decision takes. Unit enum mirrored as a
/// TS string union (house rule for judgement vocabulary: plain `snake_case`,
/// no payload — see `EolDirectionDto` in `api/mod.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictSideDto {
    Ours,
    Theirs,
}

impl From<Side> for ConflictSideDto {
    fn from(value: Side) -> Self {
        match value {
            Side::Ours => Self::Ours,
            Side::Theirs => Self::Theirs,
        }
    }
}

/// What the file's bytes prove about its marker style (engine
/// `ConflictStyle`). The UI needs this to explain a zero-decision batch pass:
/// on a git-default `merge`-style file an empty "apply all non-conflicting"
/// result is correct behavior, not a broken button, and only the style makes
/// that sentence honest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStyleDto {
    Merge,
    WithBase,
}

impl From<ConflictStyle> for ConflictStyleDto {
    fn from(value: ConflictStyle) -> Self {
        match value {
            ConflictStyle::Merge => Self::Merge,
            ConflictStyle::WithBase => Self::WithBase,
        }
    }
}

/// One block's resolution choice, both directions on the wire: the UI sends it
/// as the edit it wants applied ([`ConflictEditDto`]) and receives it back as
/// the one-click action the engine authorises
/// ([`ConflictBlockDto::simple`]). Carrying the resolution rather than a
/// boolean keeps the decision on the engine — widening the one-click rule later
/// needs no wire change, only a different value in that field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolutionDto {
    Left,
    Right,
    Both,
    /// Keep the conflict markers (not resolved).
    Unresolved,
}

impl From<Resolution> for ConflictResolutionDto {
    fn from(value: Resolution) -> Self {
        match value {
            Resolution::Left => Self::Left,
            Resolution::Right => Self::Right,
            Resolution::Both => Self::Both,
            Resolution::Unresolved => Self::Unresolved,
        }
    }
}

impl From<ConflictResolutionDto> for Resolution {
    fn from(value: ConflictResolutionDto) -> Self {
        match value {
            ConflictResolutionDto::Left => Self::Left,
            ConflictResolutionDto::Right => Self::Right,
            ConflictResolutionDto::Both => Self::Both,
            ConflictResolutionDto::Unresolved => Self::Unresolved,
        }
    }
}

/// How far a batch pass may reach (engine `AutoApplyScope`; DESIGN 2.10.3
/// 「可仅左/右」).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictScopeDto {
    Both,
    OursOnly,
    TheirsOnly,
}

impl From<ConflictScopeDto> for AutoApplyScope {
    fn from(value: ConflictScopeDto) -> Self {
        match value {
            ConflictScopeDto::Both => Self::Both,
            ConflictScopeDto::OursOnly => Self::OursOnly,
            ConflictScopeDto::TheirsOnly => Self::TheirsOnly,
        }
    }
}

/// The engine's per-block judgement (`ConflictBlock::classify`). Structural
/// vocabulary, not i18n keys: the UI owns the label table, the engine owns
/// the truth, and a rename on either side breaks `check-bindings` rather than
/// a string match. Tagged-union form follows `EolAssessmentDto`
/// (`api/mod.rs`): internal tag + snake_case tags + camelCase fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ConflictClassDto {
    /// One side provably did not change; `take` is the side to adopt.
    NonConflicting { take: ConflictSideDto },
    /// Both sides changed, no ancestor line lost — one-click "Both" is safe.
    SimpleBothSides,
    /// Both sides changed and ancestor content vanished — human decision.
    Conflicting,
    /// No `|||||||` ancestor section: unknowable from the file, refused.
    /// Default so a default-constructed block reads "needs a human", never
    /// "safe to take a side".
    #[default]
    IndeterminateWithoutBase,
}

impl From<ConflictClass> for ConflictClassDto {
    fn from(value: ConflictClass) -> Self {
        match value {
            ConflictClass::NonConflicting { take } => Self::NonConflicting { take: take.into() },
            ConflictClass::SimpleBothSides => Self::SimpleBothSides,
            ConflictClass::Conflicting => Self::Conflicting,
            ConflictClass::IndeterminateWithoutBase => Self::IndeterminateWithoutBase,
        }
    }
}

/// Where a block sits in the text it was parsed from, as `[start, end)` line
/// indices. Carried per block rather than as a parallel vector so an
/// editor's row and its highlight can never disagree about which block they
/// describe.
///
/// Width basis: line indices are `u32` everywhere in this codebase
/// (`BlameLineDto.line`, patch hunks); `usize` has no JSON width. A file whose
/// line count exceeds `u32::MAX` is ~4 TB of newlines and cannot be opened by
/// this editor in the first place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictRegionDto {
    pub block: u32,
    pub start: u32,
    pub end: u32,
}

impl From<ConflictRegion> for ConflictRegionDto {
    fn from(value: ConflictRegion) -> Self {
        Self {
            block: value.block as u32,
            start: value.start as u32,
            end: value.end as u32,
        }
    }
}

/// One requested change to one block of the text being edited. `block`
/// addresses the parse of the `text` sent alongside it, never a baseline the
/// caller keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictEditDto {
    pub block: u32,
    pub resolution: ConflictResolutionDto,
}

impl From<ConflictEditDto> for ConflictEdit {
    fn from(value: ConflictEditDto) -> Self {
        Self {
            block: value.block as usize,
            resolution: value.resolution.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictBlockDto {
    pub ours: Vec<String>,
    pub base: Vec<String>,
    pub theirs: Vec<String>,
    /// What the engine's bytes-only analysis proves about this block
    /// (2.10.3). The UI never re-derives classification locally — that is how
    /// the deleted duplicate parser used to drift from the engine.
    pub class: ConflictClassDto,
    /// The engine's one-click action for this block (2.10.3 「简单冲突一键合并」),
    /// or `null` when a human has to choose. Carrying the *resolution* rather
    /// than a boolean keeps the merge logic on the engine: the button sends this
    /// value back as the edit, so it cannot invent an acceptance the engine would
    /// not have chosen, and widening the gate later (a second one-click class, a
    /// different acceptance per class) needs no wire change.
    pub simple: Option<ConflictResolutionDto>,
    /// Free text after `<<<<<<<` (git writes `HEAD` or a ref name). Display
    /// metadata only — classification never reads it — but the block's labels
    /// identify what the user is being asked to adopt ("Accept `HEAD`"), and a
    /// resolution dialog that shows two columns both labelled "current" is
    /// unusable.
    pub ours_label: String,
    /// Free text after `|||||||`; empty unless the block carries an ancestor
    /// section (`class != indeterminate_without_base`).
    pub base_label: String,
    /// Free text after `>>>>>>>` (ref, commit summary, or free text).
    pub theirs_label: String,
    /// Where this block sits in the text it was parsed from. The rows in the
    /// editor and the highlights in the text area are therefore the same answer
    /// from the same parse, which the UI's deleted local parser used to have to
    /// agree with by luck.
    pub region: ConflictRegionDto,
}

impl ConflictBlockDto {
    /// Projects one engine block onto the wire. Lives here rather than at each
    /// call site so a block's content, its judgement and its offsets cannot be
    /// assembled inconsistently by two code paths — the detail read and the edit
    /// result must describe a block the same way, or the same row would light up
    /// one-click before the user scrolls and not after.
    ///
    /// `simple` comes from [`ConflictFile::simple_resolution`](crate::domain::conflict::ConflictFile::simple_resolution)
    /// because that function *is* the gate the one-click action will be honored
    /// against; an equality test on `class` here would be a second, independent
    /// answer to the same question.
    pub fn from_block(
        block: &ConflictBlock,
        region: ConflictRegion,
        simple: Option<Resolution>,
    ) -> Self {
        Self {
            ours: block.ours.clone(),
            base: block.base.clone(),
            theirs: block.theirs.clone(),
            class: block.classify().into(),
            simple: simple.map(Into::into),
            ours_label: block.ours_label.clone(),
            base_label: block.base_label.clone(),
            theirs_label: block.theirs_label.clone(),
            region: region.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDetailDto {
    pub path: String,
    pub blocks: Vec<ConflictBlockDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged: Option<String>,
    pub binary: bool,
    /// File-level marker-style evidence; absent when nothing could be parsed
    /// (binary, empty, or malformed) — no blocks, no evidence. The UI uses it
    /// to explain why a batch pass legitimately decides nothing on a
    /// `merge`-style file (2.10.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<ConflictStyleDto>,
    /// Blocks the engine parsed — the counter's denominator (DESIGN 2.9.2
    /// 「2/5」). Every later response reports the *open* blocks of the text it
    /// was asked about, so the numerator is `conflict_count - open_blocks`: the
    /// denominator is fixed at load and the numerator is read off the text,
    /// which is the only way a resolved-and-edited file can count correctly.
    /// A resolved block no longer carries markers, so it is no longer a block
    /// and the engine keeps no cross-call tally.
    pub conflict_count: u32,
    /// `ConflictParseError::message_key()` when the worktree text carries
    /// damaged markers. Surfaced instead of the old silent-empty-blocks
    /// behavior, which made a malformed file look like a fully-resolved one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<String>,
}

/// One audited decision of the batch pass (engine `AutoDecision`): which
/// block, what the bytes proved, which side was taken. The audit ships to
/// the UI so "apply all" is explainable after the fact, not magic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictAutoDecisionDto {
    /// Ordinal among the detail DTO's blocks (same indexing).
    /// Basis: u32 is this codebase's wire width for indices and counts
    /// (`BlameLineDto.line`, `conflict_count`); usize has no JSON width.
    pub block: u32,
    pub class: ConflictClassDto,
    pub resolution: ConflictResolutionDto,
}

impl From<AutoDecision> for ConflictAutoDecisionDto {
    fn from(value: AutoDecision) -> Self {
        Self {
            block: value.block as u32,
            class: value.class.into(),
            resolution: value.resolution.into(),
        }
    }
}

/// Result of [`ConflictFile::edit`](crate::domain::conflict::ConflictFile::edit):
/// the rewritten text plus everything needed to repaint from it, so the editor
/// holds no derived state that could disagree with the bytes on screen. Nothing
/// is written and no snapshot is emitted — the dialog owns the text until the
/// user saves (via [`Command::SaveResolution`](crate::api::Command::SaveResolution))
/// or reverts to a text it already has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictEditOutcomeDto {
    /// The rewritten text, newline-terminated when non-empty — the shape every
    /// write path in this project guarantees, so the save button needs no
    /// second thought about trailing newlines.
    pub text: String,
    /// The blocks still open in [`Self::text`], renumbered from zero with
    /// offsets into that text. Because rows and offsets come from one parse of
    /// one text, the row the user clicks is provably the block that gets
    /// edited — the failure mode the UI's deleted local parser lived with.
    pub blocks: Vec<ConflictBlockDto>,
    /// Open blocks in the result, so the header counter reads
    /// `conflict_count - openBlocks.len()` without the UI counting markers.
    pub open_count: u32,
    /// Requested indices the parse of the request `text` did not contain, in
    /// request order. The only realistic source is a stale row, and a button
    /// that silently does nothing is worse than one that says the file moved.
    pub unknown_blocks: Vec<u32>,
    /// [`ConflictParseError::message_key`](crate::domain::conflict::ConflictParseError::message_key)
    /// when the *result* no longer reads. The common cause is an adopted
    /// section that contains marker-shaped lines — normal in a repository whose
    /// files document conflicts — and the surface must refuse to save with that
    /// reason rather than let a "resolved" file through. Carried as a key, not
    /// a sentence, so the UI owns the wording. When set, [`Self::blocks`] and
    /// [`Self::open_count`] are empty/zero because nothing is knowable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub damaged: Option<String>,
}

impl ConflictEditOutcomeDto {
    /// Projects an engine outcome. Two numbers are deliberately absent:
    /// `conflict_count`, whose denominator belongs to the load that opened the
    /// file and whose echo here would be a second weaker source of the same
    /// figure, and the marker `style`, which describes the file the user opened
    /// — the [`ConflictDetailDto`](Self::style) value stays true even when a
    /// result stops being readable, whereas recomputing it from a failed parse
    /// would silently claim "merge".
    pub fn from_outcome(outcome: ConflictEditOutcome) -> Self {
        // Borrowed views first: `text` and `unknown_blocks` are moved out below.
        let blocks = outcome
            .blocks_with_regions()
            .into_iter()
            .map(|(block, region)| {
                ConflictBlockDto::from_block(block, region, block.simple_resolution())
            })
            .collect();
        let open_count = outcome.open_count() as u32;
        let damaged = outcome
            .damaged()
            .map(|error| error.message_key().to_string());
        Self {
            text: outcome.text,
            blocks,
            open_count,
            unknown_blocks: outcome
                .unknown_blocks
                .into_iter()
                .map(|v| v as u32)
                .collect(),
            damaged,
        }
    }
}

/// Result of `AutoApplyConflicts`: the same repaint payload as an explicit
/// edit, plus the audit trail of what the pass chose and why — "apply all"
/// has to be explainable after the fact, not magic. Revert is UI-side data:
/// the dialog restores the text it held before the click, which is why the
/// response carries no "before" vector and never mutates repository state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictAutoApplyDto {
    pub outcome: ConflictEditOutcomeDto,
    pub decisions: Vec<ConflictAutoDecisionDto>,
    /// Blocks the pass decided, for the confirmation copy ("3 of 5 resolved").
    pub applied_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BlameLineDto {
    pub line: u32,
    pub id: String,
    pub author_name: String,
    pub author_email: String,
    #[specta(type = f64)]
    pub time: i64,
    pub summary: String,
    // Blame is not disk-cached: `session.blame` calls the adapter fresh on every
    // request (no snapshot_cache on this path, verified in core/src/app/), so the
    // Snapshot.shallow posture of *rejecting* a payload without the field — which
    // exists to stop a stale cached snapshot from reading "absent" as "not
    // shallow" — does not apply here. `#[serde(default)]` only ever absorbs a
    // hand-built or older in-flight payload, which can no more be stale than the
    // response it came with, and it keeps old frontends parsing new engines and
    // new frontends parsing an old engine's response (missing = "not boundary").
    #[serde(default)]
    pub boundary: bool,
    /// Previous revision of this line *and the path it had there*; `None` means
    /// the engine gave no traceback target, which the UI must show as a stop,
    /// not as a button.
    #[serde(default)]
    pub previous: Option<BlamePreviousDto>,
    /// Parent of `id` when the engine reports it; measured absent from git 2.56
    /// porcelain, so `None` is the normal value, not an error.
    #[serde(default)]
    pub parent: Option<String>,
}

/// Wire mirror of `ports::BlamePrevious`: the pair (commit, path-at-that-time).
/// Kept as a nested object rather than two flat optional fields so the UI can
/// never act on an id without its path (renames make that pair wrong).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BlamePreviousDto {
    pub id: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BlameDto {
    pub lines: Vec<BlameLineDto>,
}

impl From<BlameLine> for BlameLineDto {
    fn from(line: BlameLine) -> Self {
        Self {
            line: line.line,
            id: line.id.to_hex(),
            author_name: line.author_name,
            author_email: line.author_email,
            time: line.time,
            summary: line.summary,
            boundary: line.boundary,
            previous: line.previous.map(|previous| BlamePreviousDto {
                id: previous.id.to_hex(),
                path: previous.path,
            }),
            parent: line.parent.map(|parent| parent.to_hex()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ReflogEntryDto {
    pub selector: String,
    pub id: String,
    pub action: String,
    pub summary: String,
    #[specta(type = f64)]
    pub time: i64,
}

impl From<ReflogEntry> for ReflogEntryDto {
    fn from(entry: ReflogEntry) -> Self {
        Self {
            selector: entry.selector,
            id: entry.id.to_hex(),
            action: entry.action,
            summary: entry.summary,
            time: entry.time,
        }
    }
}

/// One page of the reflog (2.9.8).
///
/// `has_more` is load-bearing, not decoration: this is a bounded answer, and the
/// number of rows in it cannot prove it is complete. The CLI adapter asks git for
/// `--max-count={limit}` (a full page would then be exactly `limit` rows, which is
/// indistinguishable from a cut one), and the gix adapter filters *after* its own
/// break (zero-oid rows are dropped), so a short page can mean "that is all of it"
/// or "I filtered one out". Only the app layer can tell, by asking for one more
/// than it will show — see [`crate::app::session::RepoSession::reflog`], and
/// [`PushPreviewDto::has_more`] for the lane that established the rule.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ReflogDto {
    pub entries: Vec<ReflogEntryDto>,
    pub has_more: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum RebaseActionDto {
    Pick,
    Reword,
    Edit,
    Squash,
    Fixup,
    Drop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RebaseEntryDto {
    pub action: RebaseActionDto,
    pub id: String,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RebaseTodoDto {
    pub entries: Vec<RebaseEntryDto>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RebaseStateDto {
    pub in_progress: bool,
    pub conflicts: bool,
}

/// One page of one path's history (2.9.11 「文件历史」).
///
/// `has_more` for the same reason as [`ReflogDto::has_more`], and the gix lane has
/// a second reason of its own: it skips unchanged-tree commits *after* reaching its
/// limit, so a page of fewer than `limit` rows is not evidence of a complete answer
/// even on that engine. The producer asks for `limit + 1` and shows `limit`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommitListDto {
    pub commits: Vec<crate::api::CommitDto>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RefSnapshotDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_ref: Option<String>,
    pub branches: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UndoRecordDto {
    pub id: String,
    pub kind: String,
    pub repo_id: String,
    #[specta(type = f64)]
    pub timestamp_ms: i64,
    pub before: RefSnapshotDto,
    pub after: RefSnapshotDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum UndoEligibilityDto {
    Allowed,
    StaleRefs,
    NoChange,
    NotUndoable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UndoStateDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<UndoRecordDto>,
    pub eligibility: UndoEligibilityDto,
}

/// One page of the operation log (2.9.4 「操作历史」).
///
/// `has_more` is exact here in a way it cannot be for [`ReflogDto`]: the store is
/// fully in memory once loaded (`crate::app::oplog::OpLog::for_repo` filters and
/// takes over a `Vec`), so the producer counts the records it did not send instead
/// of probing for one more. The distinction matters to whoever changes the store
/// later — a paged or lazily loaded log turns this back into a probe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UndoHistoryDto {
    pub records: Vec<UndoRecordDto>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CloneRequestDto {
    pub url: String,
    pub destination: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// Credential for this one clone. Needed because a clone cannot recover from an auth
    /// failure any other way: there is no repository yet, so there is no session to hold
    /// a credential and no remote to attach one to. Without this field the login dialog
    /// would open on `clone.auth_failed` with nothing it could do.
    ///
    /// Scoped to the clone's own host and never stored — see
    /// [`crate::domain::credentials::FixedCredentialSource`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<CredentialInputDto>,
    /// Also clone the submodules the recorded commits point at (`--recurse-submodules`).
    ///
    /// A plain `#[serde(default)]` rather than a required field: absent means "the user did
    /// not ask for children", which is the answer for every caller written before this option
    /// existed, and recursion is the option that *adds* network work and failure surface, so a
    /// caller that forgets it degrades to the safer behaviour. Contrast with
    /// [`SubmoduleUpdateRequestDto::force`], where a forgetting caller would be destructive.
    ///
    /// Paired with [`Self::depth`]: recursion without a depth clones every child at full
    /// history, and `shallow_submodules` is dropped by the engine unless a depth is present
    /// (`.tmp/probe53.log` `N4`), so there is no separate "shallow the children" switch on the
    /// wire — turning it into one would let the dialog promise a child depth the user never
    /// entered.
    #[serde(default)]
    pub submodules: bool,
}

/// One submodule a recursive clone could not fetch, as the UI is allowed to show it.
///
/// Mirrors [`crate::domain::clone::FailedSubmoduleClone`], and keeps the same separation of
/// "what to say" from "what may be done": the display string is chosen in Rust by
/// [`crate::domain::clone::FailedSubmoduleClone::label`] rather than by the UI, because git's own
/// summary names a nested child by a segment relative to its container (probe60 `A1`: `deep` for
/// `child/deep`), and the one-line `a ?? b` the UI would otherwise write is exactly the rule a
/// later caller gets backwards. Nothing here is a [`RepoPath`]: the strip is a string operation
/// on a path git re-spelled, so a proven path is still only a string plus a flag.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FailedSubmoduleDto {
    /// What to show: the path inside the repository the user is about to open when that strip
    /// could be proven, otherwise git's own word for the child. `None` only when git named
    /// neither — then the row is its URL and nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether [`FailedSubmoduleDto::label`] addresses a folder in *this* repository, i.e.
    /// whether a per-path repair may be built from it. `false` for a nested child that git named
    /// only by its last segment: the label still reads correctly, but an argv built from it
    /// would target a path that does not exist.
    pub actionable: bool,
    /// git's own quoted path, kept for the job log and for a user who reproduces the command by
    /// hand inside the containing repository. Not a path to display or to act on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The source git tried, when git named one. Shown because the common cause is a moved or
    /// renamed upstream, and the URL is what the user needs to fix `.gitmodules`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Where the missing children can be fetched from, as decided by
/// [`CloneOutcome::repair_route`].
///
/// Shipped as one already-decided word rather than as the panel's path list because the decision is
/// the part that must not be re-implemented: the obvious UI version (test the label for a `/`) is
/// wrong for `vendor/a`, a direct submodule that *is* a panel row and *is* repairable by path
/// (probe61 `F2`/`C`/`R`), and right for nothing else either. The UI maps this to a sentence and
/// adds nothing to it.
///
/// `snake_case` follows [`JobStatusDto`], and the field is skipped when `None` so an absent value
/// keeps the TS type `repairRoute?: …` — absent is exactly the meaning ("no sentence is safe"), so
/// the wire needs no fourth spelling of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum CloneRepairRouteDto {
    /// Every named child is a row of the Submodules panel of the repository being opened.
    Panel,
    /// None of them is: they live inside another submodule.
    Nested,
    /// Some are panel rows, some are nested.
    Mixed,
}

/// What a clone actually delivered, next to the repository it opened.
///
/// A clone that arrived incomplete still opens the repository — that is the whole point of
/// D53④ — so this travels with the open result rather than replacing it. Follows the
/// [`FetchResultDto`] precedent: the summary key is chosen in Rust so a translation cannot
/// upgrade a partial clone into an unqualified success, and the UI shows a green toast only
/// when [`CloneResultDto::is_complete`] holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CloneResultDto {
    pub open: OpenRepositoryResultDto,
    /// `clone.done` / `clone.partial` — see [`crate::domain::clone::CloneOutcome::summary_key`].
    pub summary_key: String,
    /// Children git said it could not clone. Empty exactly when `summary_key` is `clone.done`,
    /// and the UI must not need to re-derive that (see `summary_key`).
    pub failed_submodules: Vec<FailedSubmoduleDto>,
    /// The 「接下来怎么办」 line to show, or absent when no such line may be claimed — either a
    /// child could not be placed inside the destination, or the destination's index could not be
    /// read to check panel membership. See [`CloneOutcome::repair_route`] for the two cases and
    /// why silence beats a guess.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair_route: Option<CloneRepairRouteDto>,
}

impl CloneResultDto {
    /// Pair the opened repository with what the clone lane actually saw.
    ///
    /// The single constructor exists so the summary key and the list can never disagree: both
    /// come from the same [`CloneOutcome`], so a future caller cannot attach a "done" sentence
    /// to a non-empty failure list.
    pub fn new(open: OpenRepositoryResultDto, outcome: &CloneOutcome) -> Self {
        Self {
            open,
            summary_key: outcome.summary_key().to_string(),
            failed_submodules: outcome
                .failed_submodules
                .iter()
                .map(FailedSubmoduleDto::from)
                .collect(),
            repair_route: outcome.repair_route().map(CloneRepairRouteDto::from),
        }
    }

    /// `true` when nothing is missing — the only case the UI may render as an unqualified
    /// success (D44③).
    pub fn is_complete(&self) -> bool {
        self.failed_submodules.is_empty()
    }
}

impl From<CloneRepairRoute> for CloneRepairRouteDto {
    fn from(value: CloneRepairRoute) -> Self {
        match value {
            CloneRepairRoute::Panel => Self::Panel,
            CloneRepairRoute::Nested => Self::Nested,
            CloneRepairRoute::Mixed => Self::Mixed,
        }
    }
}

impl From<&FailedSubmoduleClone> for FailedSubmoduleDto {
    fn from(value: &FailedSubmoduleClone) -> Self {
        Self {
            label: value.label().map(str::to_string),
            actionable: value.is_actionable(),
            path: value.path.clone(),
            url: value.url.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum JobStatusDto {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct JobDto {
    #[specta(type = f64)]
    pub id: u64,
    pub repo_id: Option<String>,
    pub kind: String,
    pub title_key: String,
    pub status: JobStatusDto,
    pub progress: Option<f32>,
    pub message_key: Option<String>,
    #[specta(type = f64)]
    pub started_at_ms: i64,
    #[specta(type = Option<f64>)]
    pub finished_at_ms: Option<i64>,
    pub cancellable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleResultDto {
    pub code: i32,
    pub command: String,
    pub stdout: String,
    pub stderr: String,
    /// Wall-clock milliseconds git took (4.12.8 「耗时」). Comes from the spawn funnel, not
    /// from a clock started in the app layer, so the console's number and the job trace's
    /// number for the same child process cannot disagree. `u64` → `f64` is lossless to
    /// 2^53 ms, so no command this engine can run rounds.
    #[specta(type = f64)]
    pub duration_ms: u64,
}

/// One config repair the engine is allowed to perform by itself (DESIGN.md 2.10.4
/// 「可一键修复」), as reported *after* the write.
///
/// The command layer never accepts a repair description beyond the `setting`/`value`
/// pair that came from the failure's own [`super::RecoveryDto`]: the pair is looked up
/// in [`crate::domain::repair::repair_for`] and anything off that allowlist is refused
/// with `E_CONFIG_UNSAFE` before an adapter is involved. These fields therefore describe
/// what was actually written rather than echoing the request, which is what lets the
/// dialog's confirmation line be an engine fact:
/// - `value` is the text git now holds, and for `safe.directory` the one the engine
///   normalised — the user is told which path entered their global config.
/// - `scope` is sent because the two allowlisted repairs differ in blast radius (one
///   repository's `.git/config` versus the user's `~/.gitconfig`), and a confirmation
///   that hides that difference is not a confirmation.
/// - `already_effective` distinguishes "I changed something" from "it was already set",
///   so a retry after a second failure never claims a write that did not happen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConfigRepairResultDto {
    pub setting: String,
    pub value: String,
    pub scope: ConfigScopeDto,
    pub message_key: String,
    pub already_effective: bool,
}

/// Where one repair was written, mirroring
/// [`crate::domain::repair::ConfigScope`]. Tag vocabulary is the engine's, as for every
/// other DTO enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConfigScopeDto {
    /// Written to this repository's `.git/config`.
    Repository,
    /// Appended to the user's global `~/.gitconfig` as a multi-valued entry.
    GlobalAppend,
}

impl From<crate::domain::repair::ConfigScope> for ConfigScopeDto {
    fn from(scope: crate::domain::repair::ConfigScope) -> Self {
        match scope {
            crate::domain::repair::ConfigScope::Repository => Self::Repository,
            crate::domain::repair::ConfigScope::GlobalAppend => Self::GlobalAppend,
        }
    }
}

/// The verdict of an integrity scan behind 「对象损坏 → 运行 fsck」 (DESIGN.md 2.10.4),
/// mirroring [`crate::domain::repair::FsckVerdict`].
///
/// `message_key` is pre-resolved rather than left for the UI to derive from
/// `damaged`, because the four sentences are not a boolean: "no damage", "unreachable
/// objects, which is normal", "history is incomplete" and "an answer we cannot read"
/// need different advice, and a UI-side classification would be a second classifier to
/// keep in step with the measured markers in `domain::repair`.
///
/// `report` is already clipped by the engine (same ceiling as every other failure
/// detail) and is meant for a 「显示详细信息」 disclosure, not for the headline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FsckResultDto {
    pub code: i32,
    pub message_key: String,
    /// Only `true` for real damage; an unrecognised answer is deliberately not an
    /// all-clear (see [`crate::domain::repair::FsckVerdict::is_damaged`]).
    pub damaged: bool,
    /// A reachable object is missing outright, rather than merely unreadable —
    /// "history is incomplete" versus "an object won't inflate".
    pub missing_reachable: bool,
    pub report: String,
    /// The repository has a promisor remote, so absent objects are expected. Sent so
    /// the UI can say so instead of showing a scary list of `missing …` lines.
    pub partial_clone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PatchRequestDto {
    pub patch: String,
    pub cached: bool,
    pub three_way: bool,
}

/// Per-file verdict of a patch preview (DESIGN.md 2.14.3 「预览」), mirroring
/// [`crate::domain::patch::PatchFileStatus`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PatchFileStatusDto {
    Applies,
    AlreadyApplied,
    Conflict,
    Rejected,
    Unknown,
}

impl From<PatchFileStatus> for PatchFileStatusDto {
    fn from(value: PatchFileStatus) -> Self {
        match value {
            PatchFileStatus::Applies => Self::Applies,
            PatchFileStatus::AlreadyApplied => Self::AlreadyApplied,
            PatchFileStatus::Conflict => Self::Conflict,
            PatchFileStatus::Rejected => Self::Rejected,
            PatchFileStatus::Unknown => Self::Unknown,
        }
    }
}

/// Change kind one patch section performs, mirroring
/// [`crate::domain::patch::PatchChangeKind`]. Deliberately its own enum rather
/// than [`crate::api::ChangeKindDto`]: the worktree-only states (untracked,
/// conflict) cannot be produced by patch text, so offering them on the wire
/// would ask the UI to render a case that never arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PatchChangeKindDto {
    Added,
    Modified,
    Deleted,
    Renamed,
}

impl From<PatchChangeKind> for PatchChangeKindDto {
    fn from(value: PatchChangeKind) -> Self {
        match value {
            PatchChangeKind::Added => Self::Added,
            PatchChangeKind::Modified => Self::Modified,
            PatchChangeKind::Deleted => Self::Deleted,
            PatchChangeKind::Renamed => Self::Renamed,
        }
    }
}

/// Whole-patch verdict (DESIGN.md 2.14.3), mirroring
/// [`crate::domain::patch::PatchVerdict`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum PatchVerdictDto {
    Clean,
    Conflict,
    Rejected,
    NeedsThreeWay,
    Empty,
}

impl From<PatchVerdict> for PatchVerdictDto {
    fn from(value: PatchVerdict) -> Self {
        match value {
            PatchVerdict::Clean => Self::Clean,
            PatchVerdict::Conflict => Self::Conflict,
            PatchVerdict::Rejected => Self::Rejected,
            PatchVerdict::NeedsThreeWay => Self::NeedsThreeWay,
            PatchVerdict::Empty => Self::Empty,
        }
    }
}

/// One targeted file of a preview (DESIGN.md 2.14.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PatchFilePreviewDto {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub kind: PatchChangeKindDto,
    pub status: PatchFileStatusDto,
    /// `git apply --numstat` additions; `None` is git's `-`, i.e. a binary file
    /// whose line count git refuses to guess. The UI must render that as
    /// 「二进制文件」 rather than as `0`, which would read as "no change".
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub additions: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub deletions: Option<u64>,
}

impl From<PatchFilePreview> for PatchFilePreviewDto {
    fn from(value: PatchFilePreview) -> Self {
        Self {
            path: value.path,
            old_path: value.old_path,
            kind: value.kind.into(),
            status: value.status.into(),
            additions: value.additions,
            deletions: value.deletions,
        }
    }
}

/// The preview result (DESIGN.md 2.14.3). Carries the request's `cached` and
/// `threeWay` back verbatim: the UI gates the Apply button on a preview that
/// describes *exactly* the request it is about to send, and those two flags are
/// part of that identity (a `Clean` verdict for the index says nothing about
/// the worktree).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PatchPreviewDto {
    pub verdict: PatchVerdictDto,
    pub files: Vec<PatchFilePreviewDto>,
    pub cached: bool,
    pub three_way: bool,
    pub summary: Vec<String>,
}

impl PatchPreviewDto {
    pub fn new(preview: crate::domain::patch::PatchPreview, three_way: bool) -> Self {
        Self {
            verdict: preview.verdict.into(),
            files: preview.files.into_iter().map(Into::into).collect(),
            cached: preview.cached,
            three_way,
            summary: preview.summary,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum StageLineSideDto {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StageLineDto {
    pub side: StageLineSideDto,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PatchDto {
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrustReportDto {
    pub executable_keys: Vec<String>,
    pub hooks_present: bool,
    pub unsafe_ownership: bool,
    pub restricted: bool,
    pub trusted: bool,
    /// The audit could not be read, so `restricted` describes a missing check rather
    /// than a finding. The UI must say 「无法检查」 and not 「可执行配置」 in that case: a
    /// banner naming an empty key list reads as a broken repository when the truth is
    /// that this session could not ask.
    pub audit_unavailable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum IdentityScopeDto {
    Repository,
    Global,
}

impl From<IdentityScopeDto> for crate::ports::IdentityScope {
    fn from(value: IdentityScopeDto) -> Self {
        match value {
            IdentityScopeDto::Repository => Self::Repository,
            IdentityScopeDto::Global => Self::Global,
        }
    }
}

/// The config layer an identity value is attributed to. The variant names are
/// deliberately the literal labels git prints for `config --list --show-scope`
/// (`domain::identity::IdentitySource`), so the wire form, the engine and a
/// `git config` transcript all name a layer the same way — a user comparing the
/// settings page with the command line sees one vocabulary, not two.
///
/// `command` is the layer git reports for a value injected by `-c key=value` or
/// `GIT_CONFIG_PARAMETERS` (measured, `.tmp/ct-p4.log`). It was missing until the
/// commit-template read forced the measurement, and its absence was user-visible:
/// an identity defined only by such an override rendered with its value and no
/// provenance at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum IdentitySourceDto {
    Local,
    Global,
    System,
    Worktree,
    Command,
}

impl From<crate::domain::identity::IdentitySource> for IdentitySourceDto {
    fn from(value: crate::domain::identity::IdentitySource) -> Self {
        use crate::domain::identity::IdentitySource as Source;
        match value {
            Source::Local => Self::Local,
            Source::Global => Self::Global,
            Source::System => Self::System,
            Source::Worktree => Self::Worktree,
            Source::Command => Self::Command,
        }
    }
}

/// One identity value plus its provenance. `source: None` means the layer could
/// not be attributed (a scope label this build does not know): the value is
/// still real and still used, only the "configured where?" hint is withheld
/// rather than guessed (DESIGN.md 2.11.1 shows the layer, so guessing it would
/// point the user at the wrong file to edit).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IdentityFieldDto {
    /// Already trimmed; a blank configured value arrives as the field being
    /// absent, because git refuses to commit with a blank identity and the write
    /// lane rejects it too (`adapters/git2.rs::identity`). A consumer therefore
    /// never has to re-derive "is this blank?".
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<IdentitySourceDto>,
}

/// One of the two identity readings (see [`IdentityDto`]) in wire form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IdentityHalfDto {
    pub name: Option<IdentityFieldDto>,
    pub email: Option<IdentityFieldDto>,
    /// Mirrors `domain::identity::EffectiveIdentity::is_complete`: the state in
    /// which committing needs no wizard. Sent rather than recomposed in the shell
    /// so "usable identity" stays one definition (D31) as the rule grows (for
    /// instance if a signing key ever becomes part of it).
    pub complete: bool,
    /// The value to put in `LogFilterDto.user` for "my commits" (email when one is
    /// usable, name otherwise — `EffectiveIdentity::filter_needle`). Shipped
    /// pre-computed because choosing between name and email *is* the matching
    /// policy; a second copy in the shell would drift from
    /// `domain::logwalk`'s `@`-switch rule the first time either side changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_needle: Option<String>,
    /// Which commit field `filter_needle` is compared against. Sent with it
    /// because the shell dims *my* rows locally while the engine filters them: if
    /// the shell guessed the field, a "me" filter could highlight rows the filter
    /// itself excluded (or none at all) and the Log would contradict itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_field: Option<AuthorFieldDto>,
}

/// Mirrors `domain::identity::AuthorField`; wire names are the commit field names
/// the shell already uses on `CommitDto` (`authorName` / `authorEmail`), so the
/// shell selects the property by name instead of by a positional convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum AuthorFieldDto {
    Name,
    Email,
}

impl From<crate::domain::identity::AuthorField> for AuthorFieldDto {
    fn from(value: crate::domain::identity::AuthorField) -> Self {
        match value {
            crate::domain::identity::AuthorField::Name => Self::Name,
            crate::domain::identity::AuthorField::Email => Self::Email,
        }
    }
}

impl IdentityHalfDto {
    pub fn from_effective(identity: &crate::domain::identity::EffectiveIdentity) -> Self {
        let field = |value: Option<&crate::domain::identity::IdentityValue>| {
            let value = value?;
            let trimmed = value.value.trim();
            (!trimmed.is_empty()).then(|| IdentityFieldDto {
                value: trimmed.to_string(),
                source: value.source.map(IdentitySourceDto::from),
            })
        };
        let (filter_needle, filter_field) = match identity.filter_match() {
            Some((needle, field)) => (Some(needle.to_string()), Some(AuthorFieldDto::from(field))),
            None => (None, None),
        };
        Self {
            name: field(identity.name.as_ref()),
            email: field(identity.email.as_ref()),
            complete: identity.is_complete(),
            filter_needle,
            filter_field,
        }
    }
}

/// Answer to `Identity` (DESIGN.md 2.10.3 身份引导 / 2.11.1 身份配置 / 5.5 `User
/// ▸ me`). Two readings of the same layers, because two surfaces need different
/// answers and showing the wrong one is a trust defect rather than a cosmetic
/// one:
///
/// * `effective` — what commits *in this repository* would be signed with, all
///   layers in git's precedence. The Log's `User ▸ me` must use this: it is the
///   only identity that can be checked against the rows on screen, so it is the
///   only one for which "me" is verifiable instead of a guess (the defect this
///   replaced derived "me" from the top commit's author).
/// * `user` — what the person configured on this machine (system + global, so
///   repository data is excluded). The settings page and the wizard's prefill
///   must use this: prefilling with `effective` would copy a repository's value
///   into the repository (or offer a borrowed repository's identity as the
///   person's own), which is how a shared machine ends up with a cloned repo's
///   `user.name` written into six other repos.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IdentityDto {
    pub effective: IdentityHalfDto,
    pub user: IdentityHalfDto,
}

/// Answer to `CommitTemplate` (DESIGN.md 2.2 ✎ 提交模板, wireframe DESIGN.md 5.3
/// `[模板]`): what `commit.template` would prefill into the commit box.
///
/// A tagged union rather than `{ text, error }` because the four states need four
/// different sentences, and three of them must *not* be an error:
///
/// * `not_configured` — the ordinary state of most repositories. The button hides
///   itself (DESIGN 2.13.1: no control without an effect; today
///   `commit.templatesHint` honestly says 「暂不支持提交模板」 and is replaced by
///   this lane).
/// * `ready` — insert. `text` is verbatim what git would have put in the editor,
///   so an empty string is a real answer, not a failure.
/// * `broken` — the setting exists and is unusable; say so and name the reason
///   rather than leaving an empty box (D32).
/// * `not_trusted` — repository config chose the file and the repository is
///   restricted (2.13.2), so nothing was read; naming the path is how the user
///   decides whether to trust it.
///
/// `path`/`scope` ride on all three answered arms for the same reason identity
/// ships its layer: the question the user asks is not "is this broken" but "whose
/// setting is this".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum CommitTemplateDto {
    NotConfigured,
    Ready {
        /// Text to insert at the caret. Never truncated: an over-budget template is
        /// `broken`/`too_large` instead, because a silently shortened commit
        /// message is content corruption that ends up in an immutable object.
        text: String,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<IdentitySourceDto>,
    },
    Broken {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<IdentitySourceDto>,
        problem: CommitTemplateProblemDto,
    },
    NotTrusted {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<IdentitySourceDto>,
    },
}

/// Why a configured template could not be prefilled. Mirrors
/// `domain::config::CommitTemplateProblem`; the byte count travels with
/// `too_large` so the sentence can name both the size it found and the budget
/// (whose basis is documented at `domain::config::MAX_TEMPLATE_BYTES`) instead of
/// "too big".
///
/// `max_bytes` is carried rather than re-declared in TypeScript because the copy
/// has to quote the number the engine actually refused against. A second constant
/// on the UI side is one edit to `MAX_TEMPLATE_BYTES` away from promising a budget
/// that no longer exists (D31: the engine states a fact once and consumers read it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum CommitTemplateProblemDto {
    Unreadable,
    TooLarge {
        /// Both counts are `f64` on the wire because specta refuses `u64`: a
        /// JavaScript number cannot hold every 64-bit integer. Nothing is lost
        /// here — a template is refused before 2^53 bytes could be reached,
        /// since the cap is applied while reading (see `CommitTemplateDto`).
        #[specta(type = f64)]
        bytes: u64,
        #[specta(type = f64)]
        max_bytes: u64,
    },
    NotText,
}

impl CommitTemplateProblemDto {
    fn from_problem(value: crate::domain::config::CommitTemplateProblem) -> Self {
        use crate::domain::config::CommitTemplateProblem as Problem;
        match value {
            Problem::Unreadable => Self::Unreadable,
            Problem::TooLarge { bytes } => Self::TooLarge {
                bytes,
                max_bytes: crate::domain::config::MAX_TEMPLATE_BYTES,
            },
            Problem::NotText => Self::NotText,
        }
    }
}

impl From<crate::domain::config::CommitTemplate> for CommitTemplateDto {
    fn from(value: crate::domain::config::CommitTemplate) -> Self {
        use crate::domain::config::CommitTemplate as Template;
        match value {
            Template::NotConfigured => Self::NotConfigured,
            Template::Ready { origin, text } => Self::Ready {
                text,
                path: origin.path,
                scope: origin.scope.map(IdentitySourceDto::from),
            },
            Template::Broken { origin, problem } => Self::Broken {
                path: origin.path,
                scope: origin.scope.map(IdentitySourceDto::from),
                problem: CommitTemplateProblemDto::from_problem(problem),
            },
            Template::NotTrusted(origin) => Self::NotTrusted {
                path: origin.path,
                scope: origin.scope.map(IdentitySourceDto::from),
            },
        }
    }
}

/// Result of an external-tool request (2.14.4). `command` is the full command
/// line: the preview command returns it so the UI can show it before anything
/// runs, and the launch command returns the line it actually started (4.10
/// "模板命令执行前展示完整命令").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolLaunchDto {
    pub command: String,
}

/// Which external-tool setting a detected program belongs to (2.14.4). A wire
/// enum rather than a string so the UI cannot invent a fifth tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ToolKindDto {
    Editor,
    Diff,
    Merge,
    Terminal,
}

/// One installed tool the auto-detection found (2.14.4 自动检测常见工具).
/// `template` is the value the settings page writes when the user picks the row:
/// a quoted program plus the vendor argument suffix, i.e. the same editable form
/// the user would have typed by hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolCandidateDto {
    pub name: String,
    pub kind: ToolKindDto,
    /// Absolute path the probe resolved, shown next to the row.
    pub program: String,
    pub template: String,
}

/// Result of the settings-page test action (2.14.4). `command` is always the full
/// line the template would run; `program_found` separates the two failures a user
/// can otherwise only guess at: "the template is wrong" and "the program is gone".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolCheckDto {
    pub command: String,
    pub program_found: bool,
}
/// For command results that are just "done".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OkDto {
    pub ok: bool,
}

impl OkDto {
    pub fn new() -> Self {
        Self { ok: true }
    }
}

impl Default for OkDto {
    fn default() -> Self {
        Self::new()
    }
}

pub fn internal_error(error: impl std::fmt::Display) -> ApiError {
    ApiError::new("internal.serialization", "error.internal").with_context(error.to_string())
}

/// Local directories the application writes to. The privacy statement
/// promises that logs and caches never leave the machine (DESIGN.md 2.13.1
/// 隐私 "不做遥测；日志仅本地"); exposing the real paths is what turns
/// that promise into something the user can actually check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum AppDirKind {
    /// Settings file and operation log.
    Config,
    /// Diff and status cache.
    Cache,
    /// Diagnostic log files written by `src-tauri/src/logging.rs`.
    Logs,
}

impl AppDirKind {
    /// Message key of the label shown next to the path.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Config => "settings.config_dir",
            Self::Cache => "settings.cache_dir",
            Self::Logs => "settings.logs_dir",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AppDirDto {
    pub kind: AppDirKind,
    /// Resolved absolute path, for display only: revealing a folder takes the
    /// kind rather than a path, so the UI can never ask the backend to open
    /// some directory it did not choose itself.
    pub path: String,
    /// Message key of this directory’s label, carried on the wire so the
    /// panel never has to guess a key out of an enum value.
    pub label_key: String,
}

/// One aligned region of the 3-way staging view (DESIGN.md 2.11.2 「Compare HEAD,
/// Staged and Local Versions」, the row-level advance over 2.9.1 line staging).
///
/// Ships the three panes' **line texts** rather than byte offsets into a
/// combined payload because that is the contract every other diff read in this
/// project already honours ([`crate::api::FileDiffDto`] carries hunk line text
/// the same way), and because an offset contract would force the UI to own a
/// second copy of this side's line-framing rules — the exact drift this
/// codebase keeps having to repair (D32: a control that reimplements the
/// engine's answer).
///
/// Lines are framed by `domain::diff::split_lines` and therefore **exclude**
/// their terminator. Per-line terminators are deliberately **not** shipped: the
/// middle pane is a text buffer, a text buffer has one newline mode, and the
/// engine already answers which mode a re-typed region inherits
/// (`ThreeWayAlignment::edit_style`). Handing the UI the raw per-line list would
/// make it re-derive that answer to build a rejoin string — D32, a control
/// reimplementing the engine. The one terminator fact the text genuinely cannot
/// carry is whether each side ends with a newline, so that is what ships
/// ([`ThreeWayAlignmentDto::endings`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThreeWayRegionDto {
    /// Position in the partition. The user's choices are keyed by this value,
    /// and `null` in the write lane means "this region, unchanged" — so the id
    /// is a stable address, not a display ordinal.
    pub index: u32,
    pub kind: ThreeWayRegionKindDto,
    /// The index-side lines the middle pane is initialised from and the write
    /// splices — the answer a whole-file `git add` would *not* have produced.
    pub staged: Vec<String>,
    /// Always shipped, even for a `Stable` region: the three panes are read
    /// side by side, so a region that withholds one column's text renders as an
    /// empty column, which reads as "this side is empty" — a different claim
    /// from "not sent". The savings of withholding are one row of a partition;
    /// the cost is a lie on screen.
    pub base: Vec<String>,
    pub local: Vec<String>,
    /// What the middle column shows before the user decides (engine policy, see
    /// `ThreeWayAlignment::initial_middle`). `keep_staged` ships no text so a
    /// per-region reset cannot rewrite bytes that never changed.
    pub initial_middle: ThreeWayInitialMiddleDto,
}

/// Region relation, named by *change* rather than lifecycle (see
/// `domain::threeway::RegionKind`: added/deleted is not observable on content —
/// an "added file" is exactly "empty base, both sides changed").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ThreeWayRegionKindDto {
    Stable,
    ChangedStaged,
    ChangedLocal,
    BothSame,
    BothChanged,
}

/// Whether each side ends with a newline — the 「\ No newline at end of file」
/// fact, per pane, for the whole file rather than per region.
///
/// Whole-file because that is what the fact *is*: only a side's final line can
/// lack a terminator, so a per-region flag would repeat the same answer on every
/// region but the last. `null` means the side has no lines at all (an unstaged
/// new file's index side, a staged deletion's worktree side), where the question
/// has no answer; rendering that as "ends with a newline" would claim a line the
/// side does not have.
///
/// Shipped because two panes can differ in exactly this one respect while their
/// line text looks identical — the user otherwise stages a trailing-newline
/// change they cannot see. It is *not* an input to the write: `assemble` keeps
/// unedited regions byte-for-byte, so nothing here has to come back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThreeWayEndingsDto {
    pub base: Option<bool>,
    pub staged: Option<bool>,
    pub local: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ThreeWayVersionDto {
    Base,
    Staged,
    Local,
}

/// Tagged so `keep_staged` cannot smuggle a payload that would read as content:
/// a plain struct with two `Option`s would let `{keepStaged, text}` deserialise
/// and leave the UI choosing which field wins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ThreeWayInitialMiddleDto {
    KeepStaged,
    TakeLocal,
    Provide {
        version: ThreeWayVersionDto,
        lines: Vec<String>,
    },
}

/// Why the read refused to produce a partition. Each arm is a fact about the
/// file that the 3-pane view cannot render as a row — as opposed to
/// `too_large_to_align`, which is not an error at all and rides on
/// [`ThreeWayReadDto::alignment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ThreeWayUnavailableDto {
    /// HEAD does not exist yet (fresh repository). The view's left column is
    /// HEAD, so with no HEAD there is no base to align against; the ordinary
    /// worktree-vs-index staging view answers that case.
    NoHead,
    /// The path is unmerged (index stages 1/2/3). Its content carries conflict
    /// markers and its "staged" side does not exist as a stage-0 entry — that is
    /// the three-pane *merge* tool (2.9.2), a different product job with a
    /// different column contract (DESIGN.md 2.10.5 puts local left / base middle /
    /// remote right there, and DESIGN.md 2.11.2 puts the editable middle in the centre).
    Unmerged,
    /// Submodule gitlink. The "file" is a commit pointer; line staging on it has
    /// no meaning, and both stage-0 content reads fail for it (measured
    /// `.tmp/lu-probe/probe.log` §Q4/§Q6).
    Gitlink,
    /// One side is binary. There are no lines to align.
    Binary,
    /// One side is over the size a text surface renders
    /// (`domain::diff::LARGE_FILE_BYTES`, the same 1 MiB budget DESIGN.md 5.4 gives
    /// the diff viewer). Distinct from [`ThreeWayReadDto::too_large_to_align`],
    /// which is an alignment failure whose fallback is the coarse two-pane diff:
    /// that fallback does not exist here, because the two-pane viewer refuses
    /// oversized content too. The honest answer is this view's own notice, which is
    /// why it is its own arm rather than a reuse of the size-shaped one.
    Oversized,
}

/// Read answer for the 3-way staging view. `path` echoes the request so a tab
/// that re-targets while a read is in flight can tell an answer from a stale
/// one instead of rendering it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThreeWayReadDto {
    pub path: String,
    /// The partition, or `null` when [`Self::unavailable`] explains why there is
    /// none. Two fields rather than one enum because the UI renders the same
    /// three panes in every case and only changes the banner between them.
    pub alignment: Option<ThreeWayAlignmentDto>,
    pub unavailable: Option<ThreeWayUnavailableDto>,
    /// `true` when the alignment was deliberately **not** computed: a pairwise
    /// diff outgrew the Myers guards, and a plausible-looking wrong three-way
    /// alignment would silently corrupt what the user stages, so
    /// `domain::threeway` refuses to approximate instead. The UI's fallback is
    /// the ordinary two-pane view, which `diff.rs` can still serve from its
    /// coarse path. Distinct from an alignment with zero changed regions
    /// ("nothing differs"), which is `alignment: Some(..), too_large_to_align: false`.
    pub too_large_to_align: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThreeWayAlignmentDto {
    /// Ascending, gapless and lossless: concatenating each region's side ranges
    /// reproduces each source exactly (engine-side invariant
    /// `ThreeWayAlignment::assert_partition`).
    pub regions: Vec<ThreeWayRegionDto>,
    /// Trailing-newline state per pane, for the whole file.
    pub endings: ThreeWayEndingsDto,
    /// Regions the user still has to look at, i.e. every non-`stable` region.
    /// Carried because the banner has to say "3 regions to review" without the
    /// UI re-deriving the definition of "needs a decision" from a kind enum the
    /// engine owns.
    pub actionable: u32,
}

/// One region's decision in a 3-way stage write.
///
/// `Edit` carries text **without** line terminators (one entry per line,
/// exactly as [`ThreeWayRegionDto::staged`] carries them). The engine re-attaches
/// them from the region's own newline style
/// (`ThreeWayAlignment::edit_style`), which is what keeps a one-line edit in a
/// CRLF file from converting the region — and it is why a `text: Vec<String>`
/// beats the raw `&str` that `domain::threeway::RegionChoice::Edit` takes: the
/// latter silently loses a final line the user did not end with a newline, which
/// is precisely the shape of "I deleted the last line". The engine decides that
/// framing on the write, so nothing terminator-shaped is expected back.
///
/// **Position is the region index**: entry *i* decides the [`ThreeWayRegionDto`]
/// with `index: i`, and a vector shorter than the partition leaves every remaining
/// region staged. That is the shape `assemble` already takes, and it is why there
/// is no `index` field to keep in agreement with a position — a write cannot
/// address the wrong region by construction, only run out of decisions.
///
/// `keep_staged` and `take_local` are **side references resolved against the bytes
/// read at write time**, not content captured at read time. Deliberate: the read is
/// only a preview, and this project has no index-blob-id accessor to build a
/// staleness token from (`GitRead::index_blob` answers content only), so an
/// optimistic-concurrency check would mean inventing a hash. Instead the write
/// re-reads and `take_local` means what the user meant — "stage what the worktree
/// holds *now*" — so a file edited between opening the view and clicking Stage
/// stages the current text rather than failing on a token the user cannot
/// influence. What the write does refuse, loudly, is a decision vector that no
/// longer matches the partition (`staging.threeway.stale`): that is a choice
/// addressed to a region that no longer exists, and guessing which region the user
/// meant is how a staging tool silently stages the wrong lines.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ThreeWayChoiceDto {
    KeepStaged,
    TakeLocal,
    Edit { text: Vec<String> },
}

/// Write answer: a 3-way stage either changed the index or said why it did not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThreeWayStageResultDto {
    pub snapshot: Snapshot,
    /// Regions whose assembled bytes differ from what the index already held.
    /// Zero with `changed: false` is the honest "nothing to stage", reported as a
    /// fact rather than as an error or as a silently-empty success.
    pub regions_applied: u32,
    pub changed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::StatusDto;
    use crate::api::SCHEMA_VERSION;
    // Only the blame DTO tests build a domain `BlamePrevious`; the production
    // conversions receive it via `BlameLine`, so the import lives here.
    use crate::ports::BlamePrevious;

    #[test]
    fn pull_options_map_and_defaults() {
        let dto = PullOptionsDto {
            strategy: PullStrategyDto::Rebase,
            ..Default::default()
        };
        let options: PullOptions = dto.into();
        assert_eq!(options.strategy, PullStrategy::Rebase);
        assert!(!options.ff_only);
        // Both new fields default to "the user asked for nothing": an update that withholds
        // its merge commit, or one that overrides the hook setting, must be a decision
        // somebody made (D48 keeps the visible outcome of a routine update untouched).
        assert!(!options.no_commit);
        assert_eq!(options.run_hooks, None);

        let dto = PullOptionsDto {
            no_commit: true,
            run_hooks: Some(false),
            ..Default::default()
        };
        let options: PullOptions = dto.into();
        assert!(options.no_commit);
        assert_eq!(options.run_hooks, Some(false));
    }

    #[test]
    fn pull_options_dto_omits_an_absent_hook_answer() {
        // `skip_serializing_if` is what lets an older caller send no opinion at all instead
        // of sending `runHooks: null` for every pull it builds; and the `default` is what
        // makes such a payload still deserialize.
        let json = serde_json::to_string(&PullOptionsDto::default()).unwrap();
        assert!(!json.contains("runHooks"), "{json}");
        let round: PullOptionsDto = serde_json::from_str(
            r#"{"strategy":"merge","ffOnly":false,"noFf":false,"squash":false,"noCommit":false}"#,
        )
        .unwrap();
        assert_eq!(round, PullOptionsDto::default());
    }

    #[test]
    fn blame_line_dto_carries_traceback_fields() {
        let line = BlameLine {
            line: 1,
            id: crate::domain::ids::Oid::from_hex("2222222222222222222222222222222222222222")
                .unwrap(),
            author_name: "Ada".into(),
            author_email: "ada@example.com".into(),
            time: 1_577_934_245,
            summary: "edit".into(),
            boundary: true,
            previous: Some(BlamePrevious {
                id: crate::domain::ids::Oid::from_hex("1111111111111111111111111111111111111111")
                    .unwrap(),
                path: "old dir/a.txt".into(),
            }),
            parent: Some(
                crate::domain::ids::Oid::from_hex("3333333333333333333333333333333333333333")
                    .unwrap(),
            ),
        };
        let json = serde_json::to_value(BlameLineDto::from(line)).unwrap();
        assert_eq!(json["boundary"], true);
        assert_eq!(
            json["previous"]["id"],
            "1111111111111111111111111111111111111111"
        );
        assert_eq!(json["previous"]["path"], "old dir/a.txt");
        assert_eq!(json["parent"], "3333333333333333333333333333333333333333");
    }

    #[test]
    fn blame_line_dto_old_payload_still_deserializes() {
        // A payload from an engine without the traceback fields must keep
        // parsing: absent fields mean "not a boundary, nothing traceable",
        // never a parse failure (blame is uncached, see field comments).
        let old = serde_json::json!({
            "line": 2, "id": "aa", "authorName": "A", "authorEmail": "a@e",
            "time": 5, "summary": "s"
        });
        let dto: BlameLineDto = serde_json::from_value(old).unwrap();
        assert!(!dto.boundary);
        assert_eq!(dto.previous, None);
        assert_eq!(dto.parent, None);
    }

    #[test]
    fn stash_dto_is_camel_case() {
        let entry = StashEntry {
            selector: "stash@{0}".into(),
            index: 0,
            oid: crate::domain::ids::Oid::from_hex("1111111111111111111111111111111111111111")
                .unwrap(),
            time: 1_577_934_245,
            message: "WIP on main".into(),
            branch: Some("main".into()),
        };
        let json = serde_json::to_value(StashDto::from(&entry)).unwrap();
        assert_eq!(json["selector"], "stash@{0}");
        assert_eq!(json["branch"], "main");
        assert_eq!(json["oid"], "1111111111111111111111111111111111111111");
        assert_eq!(json["time"], 1_577_934_245);
    }

    #[test]
    fn merge_outcome_kinds_are_stable() {
        let ff = MergeOutcomeDto::from(MergeOutcome::FastForward {
            head: crate::domain::ids::Oid::from_bytes([1; 20]),
        });
        assert_eq!(ff.kind, MergeOutcomeKindDto::FastForward);
        let merged = MergeOutcomeDto::from(MergeOutcome::Merged {
            commit: crate::domain::ids::Oid::from_bytes([2; 20]),
        });
        assert_eq!(merged.kind, MergeOutcomeKindDto::Merged);
        let conflicts = MergeOutcomeDto::from(MergeOutcome::Conflicts { count: 2 });
        assert_eq!(conflicts.kind, MergeOutcomeKindDto::Conflicts);
        assert_eq!(conflicts.conflicts, 2);
    }

    #[test]
    fn git_op_state_flags_block_actions() {
        let state = GitOpStateDto::from(GitOpFlags {
            merge_head: true,
            unmerged_paths: true,
            ..Default::default()
        });
        assert!(state.merge);
        assert!(state.conflicts);
        assert!(state.blocked);
        assert!(!GitOpStateDto::from(GitOpFlags::default()).blocked);
    }

    /// A full oid whose spelling cannot be mistyped: `digit` repeated to exactly the
    /// width `Oid` requires. The DTO carries oids as 40-char hex and the UI shows the
    /// string in a confirmation, so a fixture must not depend on someone counting.
    fn oid_repeating(digit: char) -> crate::domain::ids::Oid {
        let hex: String = (0..crate::domain::ids::OID_LEN * 2)
            .map(|_| digit)
            .collect();
        crate::domain::ids::Oid::from_hex(&hex).expect("a repeated hex digit is an oid")
    }

    #[test]
    fn an_edit_stop_is_the_one_state_the_ui_guards_on() {
        // The whole reason `rebase_pause` crosses the wire: at an `edit` stop Skip
        // destroys staged work while exiting 0 (measured, see `RebasePause`), so the UI
        // must be able to tell that state from a plain conflict stop. If this mapping
        // ever flattens `editing`, the guard silently goes back to parity.
        let stop = RebasePause::Stopped {
            commit: Some(oid_repeating('7')),
            editing: Some(oid_repeating('7')),
            progress: Some(crate::domain::rebase::RebaseProgress { done: 2, total: 3 }),
            unmerged: false,
        };
        let dto = GitOpStateDto::from(GitOpFlags {
            rebase_merge: true,
            rebase_pause: stop,
            ..Default::default()
        });
        assert!(dto.rebase);
        assert_eq!(dto.rebase_pause.kind, RebasePauseKindDto::Stopped);
        assert!(dto.rebase_pause.editing);
        assert_eq!(
            dto.rebase_pause.commit.as_deref(),
            Some(oid_repeating('7').to_hex().as_str())
        );
        assert_eq!(dto.rebase_pause.done, Some(2));
        assert_eq!(dto.rebase_pause.total, Some(3));
        assert_eq!(
            dto.rebase_pause.label_key.as_deref(),
            Some("rebase.pause.editing")
        );
    }

    #[test]
    fn a_replaying_rebase_carries_no_label_key() {
        // `Running` covers "no rebase" and "replaying", and the banner must say nothing
        // in either. The absent `label_key` is the contract that keeps it silent; the
        // other three arms each carry exactly the one key their arm owns, so a UI
        // table-driven off the enum cannot render the wrong sentence.
        let idle = GitOpStateDto::from(GitOpFlags::default());
        assert_eq!(idle.rebase_pause.kind, RebasePauseKindDto::Running);
        assert!(!idle.rebase_pause.editing);
        assert_eq!(idle.rebase_pause.label_key, None);
        assert_eq!(idle.rebase_pause.commit, None);
        // The optional fields are skipped rather than sent as nulls, so the TS mirror
        // can keep `?:` instead of `| null` noise on every snapshot read.
        let json = serde_json::to_value(&idle.rebase_pause).expect("serialize");
        assert!(json.get("commit").is_none());
        assert!(json.get("done").is_none());
        assert!(json.get("labelKey").is_none());

        let cases = [
            (
                RebasePause::Applying {
                    progress: Some(crate::domain::rebase::RebaseProgress { done: 1, total: 4 }),
                },
                "rebase.pause.applying",
            ),
            (
                RebasePause::Stopped {
                    commit: Some(oid_repeating('3')),
                    editing: None,
                    progress: None,
                    unmerged: true,
                },
                "rebase.pause.conflicts",
            ),
            (
                RebasePause::Stopped {
                    commit: Some(oid_repeating('3')),
                    editing: None,
                    progress: None,
                    unmerged: false,
                },
                "rebase.pause.awaiting",
            ),
        ];
        for (pause, key) in cases {
            let dto = GitOpStateDto::from(GitOpFlags {
                rebase_pause: pause,
                ..Default::default()
            });
            assert_eq!(dto.rebase_pause.label_key.as_deref(), Some(key));
        }
    }

    #[test]
    fn default_pause_wire_form_is_running_and_wire_named() {
        // `Default` must mean "no pause", the same thing `RebasePause::Running` means —
        // otherwise an engine that reports no markers would default into a claimed stop.
        let dto = RebasePauseDto::default();
        assert_eq!(dto.kind, RebasePauseKindDto::Running);
        let json = serde_json::to_string(&dto).expect("serialize");
        assert!(json.contains("\"kind\":\"running\""), "{json}");
        let back: RebasePauseDto = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, dto);
    }

    #[test]
    fn job_dto_roundtrip() {
        let job = JobDto {
            id: 1,
            repo_id: Some("r".into()),
            kind: "fetch".into(),
            title_key: "job.fetch".into(),
            status: JobStatusDto::Running,
            progress: Some(0.5),
            message_key: None,
            started_at_ms: 10,
            finished_at_ms: None,
            cancellable: true,
        };
        let json = serde_json::to_string(&job).unwrap();
        let back: JobDto = serde_json::from_str(&json).unwrap();
        assert_eq!(back, job);
        assert!(json.contains("\"startedAtMs\""));
    }

    #[test]
    fn push_options_up_to_here_is_camel_case_and_optional() {
        let dto = PushOptionsDto {
            remote: None,
            branch: "main".into(),
            set_upstream: false,
            force_with_lease: false,
            tags: TagPushModeDto::None,
            up_to_here: Some("abc123".into()),
            remote_branch: None,
        };
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["upToHere"], "abc123");
        assert!(json.get("remoteBranch").is_none());
        let without = serde_json::from_value::<PushOptionsDto>(serde_json::json!({
            "remote": null,
            "branch": "main",
            "setUpstream": false,
            "forceWithLease": false,
            "tags": "none"
        }))
        .unwrap();
        assert!(without.up_to_here.is_none());
        assert!(without.remote_branch.is_none());

        let targeted = PushOptionsDto {
            remote_branch: Some("release".into()),
            ..without
        };
        let json = serde_json::to_value(&targeted).unwrap();
        assert_eq!(json["remoteBranch"], "release");
        let back: PushOptionsDto = serde_json::from_value(json).unwrap();
        assert_eq!(back.remote_branch.as_deref(), Some("release"));
    }

    #[test]
    fn snapshot_dto_not_needed_here() {
        // Keeps the import surface meaningful for future command DTOs.
        let _ = Snapshot {
            schema_version: SCHEMA_VERSION,
            repo_id: "r".into(),
            repo_root: "C:/r".into(),
            head: None,
            head_branch: None,
            detached: false,
            generation: 1,
            status: StatusDto::default(),
            changes: vec![],
            module_roots: vec![],
            shallow: false,
        };
    }
}
#[cfg(test)]
mod app_dir_tests {
    use super::{AppDirDto, AppDirKind};

    #[test]
    fn app_dir_kind_is_snake_case_and_labels_have_keys() {
        assert_eq!(serde_json::to_value(AppDirKind::Config).unwrap(), "config");
        assert_eq!(serde_json::to_value(AppDirKind::Logs).unwrap(), "logs");
        for kind in [AppDirKind::Config, AppDirKind::Logs, AppDirKind::Cache] {
            let key = kind.message_key();
            assert!(key.starts_with("settings."), "{}", key);
            assert!(key.contains("_dir"), "{}", key);
        }
    }

    #[test]
    fn app_dir_dto_is_camel_case() {
        let dto = AppDirDto {
            kind: AppDirKind::Logs,
            path: "C:/logs".into(),
            label_key: AppDirKind::Logs.message_key().to_string(),
        };
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["kind"], "logs");
        assert_eq!(json["path"], "C:/logs");
        assert_eq!(json["labelKey"], "settings.logs_dir");
        assert_eq!(serde_json::from_value::<AppDirDto>(json).unwrap(), dto);
    }
}

#[cfg(test)]
mod worktree_target_tests {
    use super::WorktreeAddTargetDto;
    use crate::domain::worktree::WorktreeAddShape;

    #[test]
    fn a_target_projects_onto_the_shape_that_carries_its_role() {
        let target = WorktreeAddTargetDto::NewBranch {
            name: " feat-x ".into(),
            start_point: Some(" v1.2 ".into()),
        };
        assert_eq!(
            target.to_shape().unwrap(),
            WorktreeAddShape::NewBranch {
                name: "feat-x",
                start_point: Some("v1.2"),
            },
            "the value that is validated, spawned and echoed back must be the trimmed one"
        );

        let target = WorktreeAddTargetDto::NewBranch {
            name: "feat-x".into(),
            start_point: Some("   ".into()),
        };
        assert_eq!(
            target.to_shape().unwrap(),
            WorktreeAddShape::NewBranch {
                name: "feat-x",
                start_point: None,
            },
            "a blank start point is an unfilled optional box, so it means HEAD"
        );

        let target = WorktreeAddTargetDto::Checkout {
            revision: "  origin/main ".into(),
        };
        assert_eq!(
            target.to_shape().unwrap(),
            WorktreeAddShape::Checkout {
                revision: "origin/main"
            }
        );

        // `detached` is the one shape where the empty slot is the intent, so it must NOT be
        // refused: `git worktree add --detach -- <path>` at HEAD is a real request.
        let target = WorktreeAddTargetDto::Detached {
            revision: Some("".into()),
        };
        assert_eq!(
            target.to_shape().unwrap(),
            WorktreeAddShape::Detached { revision: None }
        );
    }

    #[test]
    fn an_unfilled_required_slot_names_the_box_the_dialog_marks() {
        for (target, code, key) in [
            (
                WorktreeAddTargetDto::NewBranch {
                    name: "".into(),
                    start_point: None,
                },
                "E_INVALID_REF",
                "worktree.branch_name_required",
            ),
            (
                // Not "the same request with an empty field" but a different operation:
                // answering `Detached` here would let the dialog's default silently change
                // what gets created.
                WorktreeAddTargetDto::Checkout {
                    revision: "   ".into(),
                },
                "E_WORKTREE_REQUEST_INVALID",
                "worktree.origin_required",
            ),
        ] {
            let error = target
                .to_shape()
                .expect_err("blank slot is an unfilled dialog");
            assert_eq!(error.code, code, "{key}");
            assert_eq!(error.message_key, key);
        }
    }

    #[test]
    fn the_target_wire_shape_is_internally_tagged_camel_case() {
        // The UI keys its radio group off `type` and reads the payload fields by their
        // camelCase names; a rename would silently send a target the engine rejects.
        let json = serde_json::to_value(WorktreeAddTargetDto::NewBranch {
            name: "feat".into(),
            start_point: Some("HEAD~2".into()),
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "type": "new_branch", "name": "feat", "startPoint": "HEAD~2" })
        );
        // Inbound tolerance, which is what matters for a request the UI composes: a form
        // that never rendered the optional box omits the key, and a form that renders it
        // cleared may send `null`. Both mean "detach at HEAD", so both must deserialize.
        for wire in [
            serde_json::json!({ "type": "detached" }),
            serde_json::json!({ "type": "detached", "revision": null }),
        ] {
            assert_eq!(
                serde_json::from_value::<WorktreeAddTargetDto>(wire.clone()).unwrap(),
                WorktreeAddTargetDto::Detached { revision: None },
                "wire {wire}"
            );
        }
        let back: WorktreeAddTargetDto =
            serde_json::from_value(serde_json::json!({ "type": "checkout", "revision": "main" }))
                .unwrap();
        assert_eq!(
            back,
            WorktreeAddTargetDto::Checkout {
                revision: "main".into()
            }
        );
    }
}

#[cfg(test)]
mod patch_preview_tests {
    use super::{PatchPreviewDto, PatchVerdictDto};
    use crate::domain::patch::{
        PatchChangeKind, PatchFilePreview, PatchFileStatus, PatchPreview, PatchVerdict,
    };

    #[test]
    fn patch_preview_dto_names_binary_counts_as_absent() {
        // `git apply --numstat` prints `-` for a binary file; the wire must say
        // "no count" rather than 0, because the UI renders 0/0 as "no change"
        // while git actually swapped the file's whole content.
        let preview = PatchPreview {
            verdict: PatchVerdict::Clean,
            files: vec![
                PatchFilePreview {
                    path: "assets/logo.png".into(),
                    old_path: None,
                    kind: PatchChangeKind::Modified,
                    status: PatchFileStatus::Applies,
                    additions: None,
                    deletions: None,
                },
                PatchFilePreview {
                    path: "src/new.rs".into(),
                    old_path: Some("src/old.rs".into()),
                    kind: PatchChangeKind::Renamed,
                    status: PatchFileStatus::Conflict,
                    additions: Some(3),
                    deletions: Some(1),
                },
            ],
            cached: true,
            summary: vec![" assets/logo.png | Bin".into()],
        };
        let json = serde_json::to_value(PatchPreviewDto::new(preview, false)).unwrap();
        assert_eq!(json["verdict"], "clean");
        assert_eq!(json["cached"], true);
        assert_eq!(json["threeWay"], false);
        assert_eq!(json["files"][0]["path"], "assets/logo.png");
        assert_eq!(json["files"][0]["status"], "applies");
        assert!(
            json["files"][0].get("additions").is_none(),
            "a binary file must not carry a zero count"
        );
        assert!(json["files"][0].get("oldPath").is_none());
        assert_eq!(json["files"][1]["kind"], "renamed");
        assert_eq!(json["files"][1]["status"], "conflict");
        assert_eq!(json["files"][1]["oldPath"], "src/old.rs");
        assert_eq!(json["files"][1]["additions"], 3);
        assert_eq!(json["summary"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn every_verdict_lands_on_its_own_wire_string() {
        // The dialog maps each verdict to different copy and a different Apply
        // state, so two verdicts collapsing onto one string would silently merge
        // "would apply" with "needs 3-way".
        let cases = [
            (PatchVerdict::Clean, "clean"),
            (PatchVerdict::Conflict, "conflict"),
            (PatchVerdict::Rejected, "rejected"),
            (PatchVerdict::NeedsThreeWay, "needs_three_way"),
            (PatchVerdict::Empty, "empty"),
        ];
        let mut seen: Vec<&str> = Vec::new();
        for (verdict, wire) in cases {
            let dto: PatchVerdictDto = verdict.into();
            assert_eq!(serde_json::to_value(dto).unwrap(), wire, "{verdict:?}");
            seen.push(wire);
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), cases.len());
    }
}
