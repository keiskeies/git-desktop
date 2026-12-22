//! Pure policy behind Update Project (DESIGN.md 2.9.7 「是否 stash 本地变更 / 是否
//! 清理已删除分支」, 2.11.3) and the Update Info panel (2.11.3 「Update Info 页签」).
//!
//! Everything that decides *what the update will do* lives here so it can be
//! unit-tested without a repository: the stash message (the only handle the
//! session has on the entry it parks), the failure split between "the pull
//! failed" and "the pull succeeded but your work is still parked", the cleanup
//! candidate rule, and the skip reasons a per-branch delete can come back with.
//! The session composes these; nothing here spawns or touches state.

use serde::{Deserialize, Serialize};
/// Prefix of the stash entry Update Project parks (DESIGN.md 2.11.4 「先 stash」).
///
/// Same reasoning as [`crate::domain::checkout::SMART_STASH_PREFIX`], which this
/// mirrors deliberately: git gives stash entries no operation id, so the message
/// is the only way to tell our own entry apart from one the user (or a tool)
/// pushed seconds earlier — and a measured `git stash push` on a clean tree
/// creates no entry at all (git exits 0 printing `No local changes to save`), so
/// a blind `stash pop` would consume an unrelated entry. The session therefore
/// pops only an entry whose message ends with the marker it built here.
///
/// Distinct from Smart Checkout's prefix rather than shared: the two parks answer
/// different questions ("work parked so the *branch* could move" vs "work parked
/// so the branch could *update*"), and an entry from one flow must never be
/// restored by the other. Kept ASCII for the same reason: stash messages travel
/// through a shell on the system-git lane.
pub const UPDATE_STASH_PREFIX: &str = "ai-git: update project (from ";
/// Closes the branch name opened by [`UPDATE_STASH_PREFIX`].
pub const UPDATE_STASH_CLOSE: &str = ")";

/// Message for the Update Project stash entry: prefix + branch it was parked from.
pub fn update_stash_message(origin: &str) -> String {
    format!("{UPDATE_STASH_PREFIX}{origin}{UPDATE_STASH_CLOSE}")
}

/// Does this stash entry belong to an Update Project run?
///
/// Suffix match, for the reason documented on
/// [`crate::domain::checkout::is_smart_stash_message`]: git decorates the message
/// it is handed (`On <branch>: <message>`), so an equality test against our own
/// string can never match and the parked work would silently stay in the stash.
pub fn is_update_stash_message(message: &str, marker: &str) -> bool {
    message.ends_with(marker)
}

/// Which leg of a stash-first update failed.
///
/// The split exists because the two failures leave the repository in different
/// shapes and the user's next action differs: a failed *pull* means the work was
/// never taken anywhere visible (or is parked and about to be reported as such),
/// while a failed *restore* means the update succeeded and the work sits in the
/// stash — the two sentences must not share one key, or the second one sends the
/// user looking for changes that are in the stash panel, not in the worktree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateFailure {
    /// The fetch/merge/rebase/reset itself failed with the work parked.
    Pull,
    /// The update landed but the parked work could not be restored (or landed
    /// with conflicts the user must resolve).
    Restore,
}

impl UpdateFailure {
    /// The sentence for a leg that failed with the work parked.
    ///
    /// The *pull* half keeps its own key because the two failures need different
    /// first sentences: after a failed pull the user's question is "why did it not
    /// update" (the engine's raw reason rides in `ApiError.context`, per the
    /// project-wide split between translated key and raw detail), while after a
    /// failed restore the update *landed* and the question is "where are my
    /// changes". Neither sentence can substitute for the other, which is why this
    /// is one method over two variants rather than a generic "update failed".
    ///
    /// The restore key deliberately mirrors [`crate::domain::checkout`]'s
    /// `checkout.stash_kept` rather than reusing it: that copy opens with
    /// "Switched", and telling a user who stayed on their branch that it switched
    /// is the kind of wrong-but-plausible sentence a shared key invites.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Pull => "sync.update.pull_failed",
            Self::Restore => "sync.update.stash_kept",
        }
    }
}

/// Copy for "the park itself failed, so nothing moved".
///
/// A module-level key rather than an enum arm: there is exactly one refusal of
/// this shape and it is consumed by two layers (the session raises it, the test
/// table asserts it), so an enum would only add a type nobody matches on.
/// Distinct from the plain `stash.push_failed` sentence because nothing was
/// parked — the update simply did not start.
pub const PARK_FAILED: &str = "sync.update.park_failed";

/// Copy for "the prune half could not answer", carried by
/// [`UpdatePreviewDto::prune_error`] and [`UpdateCleanupDto::prune_error`].
///
/// One key for both halves on purpose: the two fields mean the same thing (git
/// could not be reached or refused to look), and the summary line that consumes
/// them renders the same sentence before "the cleanup report is incomplete".
/// It is a key and not an error code because a refused prune is never the
/// command's failure — the preview survives it and the update has already
/// landed by the time the executing half runs.
pub const PRUNE_UNAVAILABLE: &str = "sync.update.prune_unavailable";

/// Why the cleanup half skipped one branch.
///
/// Per-branch, never batch: the whole point of the IDEA option is to clear the
/// branches the remote already deleted, and a refusal list that names nothing is
/// indistinguishable from "nothing to do". `DeleteFailed` keeps git's own message
/// key rather than collapsing into one generic failure — "not fully merged" and
/// "used by another worktree" have different fixes (merge/force vs. close the
/// worktree).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum UpdateCleanupSkipDto {
    /// On the repository's (or the per-repo override's) protected list (2.10.4).
    Protected,
    /// Checked out in this worktree, so `branch -d` refuses outright.
    Current,
    /// The delete refused; `reason` is the engine message key of *that* refusal.
    DeleteFailed { reason: String },
}

impl UpdateCleanupSkipDto {
    pub fn message_key(&self) -> &str {
        match self {
            Self::Protected => "sync.update.skip_protected",
            Self::Current => "sync.update.skip_current",
            Self::DeleteFailed { .. } => "sync.update.skip_delete_failed",
        }
    }
}

/// One branch the cleanup half touched, either way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCleanupEntryDto {
    pub branch: String,
    /// The stale remote-tracking reference it tracked, when the branch had an
    /// upstream at planning time. A `null` here is a real answer — the row came
    /// from a ref the user hand-picked in Update Info whose upstream was already
    /// unconfigured by the time the delete ran — not a missing value.
    pub upstream: Option<String>,
    /// `None` when the branch was deleted; otherwise why it was skipped.
    pub skip: Option<UpdateCleanupSkipDto>,
}

/// What the cleanup half did (DESIGN.md 2.9.7 「清理已删除分支」). Attached to the update result only when
/// the user asked for cleanup; an update without cleanup reports nothing rather
/// than an empty list, so the summary sentence and the payload agree.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCleanupDto {
    pub deleted: Vec<String>,
    pub skipped: Vec<UpdateCleanupEntryDto>,
    /// Remote-tracking references the prune removed (DESIGN.md 2.9.7 「清理已删除分支」count).
    pub pruned: Vec<String>,
    /// Branches whose upstream was removed by *this* run's prune rather than by an
    /// earlier fetch — i.e. branches that were not yet eligible when the preview ran.
    ///
    /// This is the honest half of "the preview may have been short". The preview's
    /// dry-run prune predicts the same set when it succeeds, so the field is a
    /// statement about *when the branch became eligible*, not an accusation about
    /// the preview: a branch listed here became eligible during this command, and
    /// the dialog — which still holds its own preview — is the only party that can
    /// say whether the user actually saw the row. That is precisely the case the
    /// field exists for, because the preview and the update are two dispatches and
    /// anything that prunes in between (an auto-fetch tick, a fetch from another
    /// window, a preview that ran offline and reported
    /// [`UpdatePreviewDto::prune_error`]) moves the set under the user's feet.
    /// Without it the summary would read "deleted 3 branches" after a dialog that
    /// offered 2, which is the one thing a confirmation preview must never do.
    pub newly_gone: Vec<String>,
    /// Why the prune half could not answer, as an engine message key.
    ///
    /// The executing twin of [`UpdatePreviewDto::prune_error`], and it exists for
    /// the same reason plus one: the update itself already succeeded by the time
    /// this runs, so a prune that fails on the network must not turn the whole
    /// command into an error — the user would get a red toast for an update that
    /// landed. The refusal therefore travels *inside* the result, where the
    /// summary line can say "updated, but the stale remote refs could not be
    /// checked" instead of either lying about the cleanup or denying the update.
    ///
    /// It also keeps the delete half honest: a branch is only ever offered as a
    /// candidate when git itself says its upstream is gone, and a partial prune
    /// (one of several remotes unreachable) simply means fewer branches qualify —
    /// a short list, never a wrong delete.
    pub prune_error: Option<String>,
}

impl UpdateCleanupDto {
    /// True when nothing was cleaned and nothing was refused — the case the
    /// result omits the whole section for, so the summary sentence and the
    /// payload agree about whether cleanup happened.
    ///
    /// A refused prune is *not* a no-op: "the tool could not look" is something
    /// the user has to be told, whereas "there was nothing to do" is not.
    pub fn is_noop(&self) -> bool {
        self.deleted.is_empty()
            && self.skipped.is_empty()
            && self.pruned.is_empty()
            && self.prune_error.is_none()
    }
}

/// One cleanup candidate: a local branch whose remote-tracking branch is gone.
///
/// This is the IDEA 「已删除分支」rule, and it is stricter than "the remote ref is
/// missing": the *branch must have had an upstream* and git itself must report
/// that upstream as gone (`%(upstream:track)` == `[gone]`). A branch that never
/// had an upstream (a purely local branch) is not "deleted upstream" — it was
/// never published — and deleting it because a fetch didn't mention it would
/// remove work the remote never knew about.
///
/// **Ordering is load-bearing.** Measured on git 2.56.0.windows.2
/// (`.tmp/updateprobe-1210b/logs/q1a3.log`, `q3b.log`): while the *stale*
/// `refs/remotes/origin/feature` still exists, the track field is **empty**, and
/// it becomes `[gone]` only once that ref is removed — i.e. the prune *causes*
/// the gone state rather than reporting it. A caller that lists candidates before
/// pruning therefore sees nothing to clean and reports success. The session runs
/// prune → detect → delete, in that order, whenever cleanup is requested.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCandidateDto {
    pub branch: String,
    pub upstream: String,
    /// Set by the session, not by the row: whether the protected list refuses a
    /// delete *right now* (2.10.4). Pre-computing it lets the dialog disable the
    /// checkbox with a reason instead of letting the user tick it and read a
    /// refusal afterwards — but it is advisory, and the delete lane re-checks,
    /// because settings can change between the preview and the update.
    pub protected_refused: bool,
    /// The checked-out branch. Also rendered disabled rather than hidden: the
    /// delete would refuse (`cannot delete branch 'x' used by worktree at ...`),
    /// and a row that simply vanished reads as "the tool missed it".
    pub is_current: bool,
}

/// The preview the Update Project dialog and the Update Info panel render
/// (the Update Project 「是否清理已删除分支」contract at DESIGN.md 2.9.7; DESIGN.md never
/// specifies the preview itself, only the dialog checkbox it feeds).
///
/// An owned transformation like every other plan/preview type in the domain
/// (D34): the dialog consumes exactly these fields and cannot re-derive them
/// cheaper, which is what keeps the checkbox state, the `(origin/feature)`
/// hints, and the eventual deletes from drifting into three different answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreviewDto {
    /// Whether parking the local work is on the table: false when the worktree
    /// has no changes at all, in which case no entry would ever be created.
    pub will_stash: bool,
    /// Changes the stash would park, capped: untracked files are NOT parked
    /// (`stash push -u` off — same decision as Smart Checkout, whose comment
    /// records why parking untracked collisions is wrong). Carried so the dialog
    /// can tell the user "2 untracked files will stay where they are" instead of
    /// implying the stash covers everything.
    pub local_changes: u32,
    pub untracked: u32,
    pub candidates: Vec<UpdateCandidateDto>,
    /// Remote-tracking refs a prune *would* remove (dry-run half of the prune
    /// lane). The dialog shows this count next to the cleanup checkbox so
    /// "cleanup" is never a blind click.
    pub would_prune: Vec<String>,
    /// Why the prune half has no answer, as an engine message key. The distinction
    /// is the whole reason this field exists: an offline or refused dry-run prune
    /// returns *no lines at all* — the same bytes as "nothing is stale" (measured,
    /// `.tmp/updateprobe-1210b/logs/q2c.log`: 0 bytes on both streams, exit 0) —
    /// so [`Self::would_prune`] being empty means two opposite things unless this
    /// says which one happened. A preview that folded the refusal into an empty
    /// list would tell an offline user "cleanup would remove nothing" and then the
    /// update itself would delete branches they never saw coming.
    pub prune_error: Option<String>,
    /// [`Self::candidates`] before [`Self::with_candidate_cap`] shortened it, so a
    /// shortened list can never be presented as the whole story (D34).
    ///
    /// `u32` like the two counts above it, not `usize`: the wire forbids the
    /// BigInt-shaped integers (specta refuses to export them rather than emit a
    /// `number` that silently loses precision past 2^53), and a count the dialog
    /// renders as `and {{count}} more` is the same kind of number as
    /// [`Self::local_changes`] — so it is the same width.
    pub candidate_total: u32,
    pub truncated: bool,
}

/// Ceiling on how many cleanup candidates travel to the UI in one preview.
///
/// Basis: same derivation as
/// [`crate::domain::checkout::MAX_BLOCKED_PATHS`] — a change row is 28 px
/// (DESIGN.md 5.2) and the update dialog is ~460 px wide and scroll-bounded
/// (DESIGN.md 5.3), so far more than a screenful of checkboxes is unreadable
/// anyway; 100 is already the point where "select all" is the only sane action.
/// Truncation stays honest: the dialog shows `and {{count}} more` from
/// [`Self::candidate_total`]. A cap that silently shortened the list would be
/// worse than no cap, because the user would tick "all listed" believing it was
/// all of them.
pub const MAX_CLEANUP_CANDIDATES: usize = 100;

impl UpdatePreviewDto {
    /// Caps `candidates` and moves the pre-cap count into `candidate_total`.
    pub fn with_candidate_cap(mut self) -> Self {
        // Saturating, not `as u32`: a wrapping cast could report a total smaller than
        // the truncated list this field exists to contradict.
        self.candidate_total = u32::try_from(self.candidates.len()).unwrap_or(u32::MAX);
        if self.candidates.len() > MAX_CLEANUP_CANDIDATES {
            self.candidates.truncate(MAX_CLEANUP_CANDIDATES);
            self.truncated = true;
        }
        self
    }

    /// Whether the preview offers anything beyond the plain pull — drives the
    /// dialog's disabled state for the two IDEA options.
    ///
    /// A refused prune counts as "something to show": the checkbox has to stay
    /// visible with its reason, because hiding it on a network failure would let
    /// the user believe the repository has nothing to clean.
    pub fn has_options(&self) -> bool {
        self.will_stash
            || !self.candidates.is_empty()
            || !self.would_prune.is_empty()
            || self.prune_error.is_some()
    }
}

/* ------------------------------------------------------------------------- *
 * Git's own words, parsed once
 * ------------------------------------------------------------------------- */

/// Literal git puts in `%(upstream:track)` when the upstream ref no longer exists
/// locally.
///
/// Measured on git 2.56.0.windows.2 (`.tmp/updateprobe-1210b/logs/q3b.log`): the
/// field is exactly `[gone]`. Ahead/behind arrive in the same brackets only while
/// the ref exists (`[ahead 2]`, `[behind 1]`), so the three states are mutually
/// exclusive and matching the whole trimmed value — rather than a substring — is
/// what keeps an unrelated future state out of the candidate list.
pub const UPSTREAM_TRACK_GONE: &str = "[gone]";

/// One row of
/// `git for-each-ref --format='%(refname:short)%09%(upstream:short)%09%(upstream:track)' refs/heads`.
///
/// TAB-separated rather than `|` because a branch name can contain nearly any
/// printable separator, and `%09` is not expanded by for-each-ref, so the literal
/// tab in the argument is the delimiter — the same reason the CLI adapter's
/// `read_upstream` helper uses `%x09`. Measured with this exact format
/// (`.tmp/updateprobe-1210b/logs/q1d.log`, exit 0): a gone upstream prints
/// `feature<TAB>origin/feature<TAB>[gone]` and a never-pushed branch prints
/// `never-pushed<TAB><TAB>`, both trailing fields empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchTrackRow {
    pub branch: String,
    /// `None` when the branch has no upstream configured — the empty second field,
    /// a real answer rather than a missing one.
    pub upstream: Option<String>,
    /// git's own tracking state string, verbatim (`[gone]`, `[ahead 1]`, ``).
    pub track: String,
}

impl BranchTrackRow {
    /// Does git say this branch's upstream is gone?
    pub fn upstream_gone(&self) -> bool {
        self.upstream.is_some() && self.track.trim() == UPSTREAM_TRACK_GONE
    }
}

/// Parses the rows of the tracking-state listing above.
///
/// Split on the *first two* tabs only and any further field ignored, so a future
/// format extension (appending `%(*upstream:track)`, say) cannot shift the meaning
/// of the fields this reads. Blank lines are dropped: git's trailing newline is
/// not a row.
pub fn parse_branch_track_rows(text: &str) -> Vec<BranchTrackRow> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let branch = fields.next()?.trim().to_string();
            if branch.is_empty() {
                return None;
            }
            let upstream = fields.next().unwrap_or_default().trim().to_string();
            let track = fields.next().unwrap_or_default().trim().to_string();
            Some(BranchTrackRow {
                branch,
                upstream: (!upstream.is_empty()).then_some(upstream),
                track,
            })
        })
        .collect()
}

/// Which `git remote prune` output is being read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PruneMode {
    /// `--dry-run`: git prints ` * [would prune] <ref>`.
    DryRun,
    /// The real prune: git prints ` * [pruned] <ref>`.
    Execute,
}

impl PruneMode {
    /// The tag git prints for this mode, measured verbatim in
    /// `.tmp/updateprobe-1210b/logs/q2a2.log` (dry run; stderr was 0 bytes) and
    /// `q2b.log` (real run). `--verbose` is *not* a flag of this subcommand
    /// (measured: `error: unknown option 'verbose'`, exit 129), so these tags are
    /// the only machine-readable lines the command will ever produce.
    pub fn marker(self) -> &'static str {
        match self {
            Self::DryRun => "[would prune]",
            Self::Execute => "[pruned]",
        }
    }
}

/// Extracts the remote-tracking refs from a prune report.
///
/// Lines without the tag are skipped: measured, the report is headed by
/// `Pruning origin` and `URL: <url>`, and a repository with nothing stale prints
/// *nothing at all* on either stream with exit 0 (`od -c` on both streams shows 0
/// bytes, `q2c.log`). An empty return therefore means "nothing was stale", not
/// "parsing failed".
///
/// The tag is matched as the line's first token rather than after git's literal
/// ` * ` bullet because the bullet's spacing is presentation and undocumented,
/// while the bracketed tag is the report's content. Requiring a prefix — not a
/// substring — keeps a URL that happens to contain the tag out of the list.
pub fn parse_prune_report(text: &str, mode: PruneMode) -> Vec<String> {
    let marker = mode.marker();
    text.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix(marker)?;
            let rest = rest.trim();
            (!rest.is_empty()).then(|| rest.to_string())
        })
        .collect()
}

/// Selects the branches the cleanup half may delete.
///
/// `current` is the checked-out branch — its delete refuses with
/// `cannot delete branch 'x' used by worktree at ...`, so the dialog pre-disables
/// that row instead of leaving the user to discover it — and `protected` answers
/// 2.10.4 per name. Both land on the row rather than being filtered out, because
/// a candidate the user cannot tick still has to be *explained* (a silently
/// missing branch reads as "the tool missed it"). Order follows git's own listing
/// order (alphabetical by refname, for-each-ref's documented default), the same
/// order the branch tree uses.
///
/// `would_prune` is the dry-run prune report — the remote-tracking refs the
/// cleanup step is about to remove — and it is what makes a *preview* able to
/// answer at all. Per the ordering note on [`UpdateCandidateDto`], a branch whose
/// stale ref still exists reports an empty track field rather than `[gone]`, so a
/// listing taken before the prune (which is every preview) sees only the branches
/// an earlier fetch had already pruned. Predicting the rest from the dry-run list
/// is exact, not a guess: the prune removes precisely those refs, and once
/// removed, `%(upstream:track)` for a branch tracking one is `[gone]`. A preview
/// without this would show a short list the update then exceeded, which is the
/// one thing a confirmation preview must never do.
pub fn select_cleanup_candidates(
    rows: &[BranchTrackRow],
    would_prune: &[String],
    current: Option<&str>,
    protected: impl Fn(&str) -> bool,
) -> Vec<UpdateCandidateDto> {
    rows.iter()
        .filter(|row| row.upstream.is_some())
        .filter(|row| {
            row.upstream_gone()
                || would_prune
                    .iter()
                    .any(|refname| Some(refname.as_str()) == row.upstream.as_deref())
        })
        .map(|row| UpdateCandidateDto {
            branch: row.branch.clone(),
            upstream: row.upstream.clone().unwrap_or_default(),
            protected_refused: protected(&row.branch),
            is_current: current == Some(row.branch.as_str()),
        })
        .collect()
}

/// What the cleanup half decided to do with the candidates it was given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanupPlan {
    /// Rows whose local branch is to be deleted, in the order the candidate list
    /// arrived in (git's own refname order — the order the branch tree uses).
    pub deletes: Vec<UpdateCandidateDto>,
    /// Rows refused before the delete lane ran, already carrying their skip reason.
    /// These are reported to the user; a branch held back by
    /// [`UpdateCleanModeDto::AllGone::except`] is in neither list, because the user
    /// named it and a refusal list that re-explains their own choice is noise. The
    /// dialog can still mark that row — it holds both the candidate it displayed and
    /// the except list it sent, so "listed but neither deleted nor skipped" is a
    /// derivable state, and adding a `kept` arm to the wire enum would only create a
    /// second answer to a question the UI can already answer.
    pub skipped: Vec<UpdateCleanupEntryDto>,
}

/// Turns the candidate list into "delete these / report those".
///
/// The candidate list is re-derived from [`UpdateCandidateDto`]'s own two flags
/// rather than trusted from the preview: the flags were computed before the prune,
/// the settings and the checked-out branch can both have changed in between (the
/// preview and the update are separate dispatches), and the delete lane must not act
/// on stale advice. Callers re-compute the flags at execution time and pass them
/// in; this function only applies the rule.
///
/// **Refusal priority is current, then protected, then except.** The checked-out
/// branch comes first because its delete is refused by git itself, so naming that
/// reason is the truth rather than a policy choice. A protected branch outranks the
/// exception list: [`UpdateCleanModeDto::AllGone::except`] exists so the user can
/// *narrow* what the tool may delete, and an option that could widen it — naming
/// `main` in "except" would otherwise mean "yes, delete it" if protection had been
/// consulted first — is the reverse of the only direction this dialog allows
/// (2.10.4: the protected list is a floor, not a suggestion).
pub fn plan_cleanup(candidates: &[UpdateCandidateDto], except: &[String]) -> CleanupPlan {
    let mut plan = CleanupPlan::default();
    for candidate in candidates {
        if candidate.is_current {
            plan.skipped.push(UpdateCleanupEntryDto {
                branch: candidate.branch.clone(),
                upstream: (!candidate.upstream.is_empty()).then(|| candidate.upstream.clone()),
                skip: Some(UpdateCleanupSkipDto::Current),
            });
            continue;
        }
        if candidate.protected_refused {
            plan.skipped.push(UpdateCleanupEntryDto {
                branch: candidate.branch.clone(),
                upstream: (!candidate.upstream.is_empty()).then(|| candidate.upstream.clone()),
                skip: Some(UpdateCleanupSkipDto::Protected),
            });
            continue;
        }
        if except.iter().any(|name| name == &candidate.branch) {
            continue;
        }
        plan.deletes.push(candidate.clone());
    }
    plan
}

/// Which eligible branches became eligible during *this* run rather than before it.
///
/// `pruned` are the remote-tracking refs the prune this command performed removed,
/// i.e. precisely the upstreams that were still present when the preview listed the
/// branches. A candidate tracking one of them was not reportable as "deleted
/// upstream" at preview time — see the ordering note on [`UpdateCandidateDto`] —
/// while a candidate whose upstream is absent from `pruned` was already `[gone]`
/// then. Splitting the two lets the result say "2 of these became stale during the
/// update" instead of leaving a summary that is silently larger than the preview the
/// user confirmed.
///
/// Matched on the full `remote/name` the candidate carries rather than on the branch
/// name: `origin/feature` and `upstream/feature` are different upstreams, and only
/// the ref that was pruned makes a branch eligible.
pub fn split_newly_gone(candidates: &[UpdateCandidateDto], pruned: &[String]) -> Vec<String> {
    candidates
        .iter()
        .filter(|candidate| {
            !candidate.upstream.is_empty()
                && pruned.iter().any(|refname| refname == &candidate.upstream)
        })
        .map(|candidate| candidate.branch.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_stash_message_is_a_stable_contract() {
        // Exact shape, because the session restores by matching this whole string:
        // the format is a contract, not a pretty label.
        assert_eq!(
            update_stash_message("feature/login"),
            "ai-git: update project (from feature/login)"
        );
    }

    #[test]
    fn one_flows_park_is_never_restored_by_the_other() {
        // Smart Checkout and Update Project park into the same stash. If either
        // matcher could match the other's marker, an interrupted update could pop
        // a checkout's parked work (and vice versa) — work loss through
        // confusion, not through git.
        let update = update_stash_message("main");
        let smart = crate::domain::checkout::smart_stash_message("main", "dev");
        assert!(!is_update_stash_message(&smart, &update));
        assert!(!crate::domain::checkout::is_smart_stash_message(
            &update, &smart
        ));
        // Real git defaults and hand-written messages never collide either.
        for message in [
            "WIP on main: 1a2b3c4 subject line",
            "On main: hand written message",
            "ai-git: hand written message",
            // Same shape, different branch: still not this entry.
            "ai-git: update project (from dev)",
        ] {
            assert!(!is_update_stash_message(message, &update), "{message}");
        }
    }

    #[test]
    fn git_decorated_messages_still_match_by_suffix() {
        // Measured (checkout.rs docs): `stash push -m X` stores `On <branch>: X`.
        let marker = update_stash_message("main");
        assert!(is_update_stash_message(
            &format!("On main: {marker}"),
            &marker
        ));
    }

    #[test]
    fn failure_stages_have_distinct_keys() {
        // One key for both failures would send a user whose *restore* failed to
        // look at the worktree instead of the stash panel.
        assert_ne!(
            UpdateFailure::Pull.message_key(),
            UpdateFailure::Restore.message_key()
        );
        // The restore key is Update's own, not Smart Checkout's: the checkout copy
        // opens with "Switched", which is false for an update that stayed on the
        // branch. Pinned because a future "deduplication" of these two keys would
        // ship a wrong sentence to users rather than break a test elsewhere.
        assert_eq!(
            UpdateFailure::Restore.message_key(),
            "sync.update.stash_kept"
        );
        assert_eq!(UpdateFailure::Pull.message_key(), "sync.update.pull_failed");
    }

    #[test]
    fn refusal_copy_keys_are_stable_contracts() {
        // The session raises these literal keys and the UI catalog defines them;
        // a rename that only touches one side silently degrades to a raw key on
        // screen, so the values are asserted here as well as used.
        assert_eq!(PARK_FAILED, "sync.update.park_failed");
        assert_eq!(PRUNE_UNAVAILABLE, "sync.update.prune_unavailable");
        assert_eq!(
            UpdateCleanupSkipDto::Protected.message_key(),
            "sync.update.skip_protected"
        );
        assert_eq!(
            UpdateCleanupSkipDto::Current.message_key(),
            "sync.update.skip_current"
        );
        assert_eq!(
            UpdateCleanupSkipDto::DeleteFailed {
                reason: "branch.not_merged".to_string()
            }
            .message_key(),
            "sync.update.skip_delete_failed"
        );
    }

    fn candidate(branch: &str) -> UpdateCandidateDto {
        UpdateCandidateDto {
            branch: branch.to_string(),
            upstream: format!("origin/{branch}"),
            protected_refused: false,
            is_current: false,
        }
    }

    fn preview(candidates: Vec<UpdateCandidateDto>) -> UpdatePreviewDto {
        UpdatePreviewDto {
            will_stash: false,
            local_changes: 0,
            untracked: 0,
            candidates,
            would_prune: Vec::new(),
            prune_error: None,
            candidate_total: 0,
            truncated: false,
        }
    }

    fn row(branch: &str, upstream: Option<&str>, track: &str) -> BranchTrackRow {
        BranchTrackRow {
            branch: branch.to_string(),
            upstream: upstream.map(str::to_string),
            track: track.to_string(),
        }
    }

    #[test]
    fn a_preview_predicts_the_gone_state_a_prune_is_about_to_cause() {
        // The load-bearing case: before the prune the stale ref still exists, so git
        // reports an empty track field (measured, q1a3.log) and a naive
        // `upstream_gone()` filter returns nothing — the preview would promise an
        // empty cleanup and the update would then delete a branch the user never
        // saw listed.
        let rows = [
            row("feature", Some("origin/feature"), ""),
            row("already-gone", Some("origin/already-gone"), "[gone]"),
            row("local-only", None, ""),
            row("ahead", Some("origin/ahead"), "[ahead 2]"),
        ];
        let picked =
            select_cleanup_candidates(&rows, &["origin/feature".to_string()], None, |_| false);
        assert_eq!(
            picked.iter().map(|c| c.branch.as_str()).collect::<Vec<_>>(),
            vec!["feature", "already-gone"]
        );
        // The predicted row still names the upstream it will be deleted for.
        assert_eq!(picked[0].upstream, "origin/feature");
    }

    #[test]
    fn a_branch_that_never_had_an_upstream_is_never_a_candidate() {
        // A hand-pruned-style entry must not turn an unpublished local branch into
        // collateral: only rows git itself ties to an upstream can be picked.
        let rows = [row("mine", None, "")];
        let picked = select_cleanup_candidates(
            &rows,
            &["origin/mine".to_string(), "mine".to_string()],
            None,
            |_| false,
        );
        assert!(picked.is_empty());
    }

    #[test]
    fn current_and_protected_rows_are_marked_not_dropped() {
        let rows = [
            row("main", Some("origin/main"), "[gone]"),
            row("release", Some("origin/release"), ""),
        ];
        let picked = select_cleanup_candidates(
            &rows,
            &["origin/release".to_string()],
            Some("main"),
            |name| name == "release",
        );
        assert_eq!(picked.len(), 2);
        assert!(picked[0].is_current);
        assert!(!picked[0].protected_refused);
        assert!(picked[1].protected_refused);
        assert!(!picked[1].is_current);
    }

    #[test]
    fn a_refused_prune_still_counts_as_something_to_show() {
        // An offline preview has an empty would_prune; without prune_error the
        // dialog would render "cleanup removes nothing" from the same bytes that
        // mean "cleanup was refused".
        let offline = UpdatePreviewDto {
            prune_error: Some("sync.update.prune_unavailable".to_string()),
            ..preview(Vec::new())
        };
        assert!(offline.has_options());
        assert!(!preview(Vec::new()).has_options());
    }

    #[test]
    fn cap_keeps_the_total_honest() {
        let many: Vec<UpdateCandidateDto> = (0..MAX_CLEANUP_CANDIDATES + 7)
            .map(|n| candidate(&format!("b{n}")))
            .collect();
        let capped = preview(many).with_candidate_cap();
        assert_eq!(capped.candidates.len(), MAX_CLEANUP_CANDIDATES);
        assert_eq!(capped.candidate_total, (MAX_CLEANUP_CANDIDATES + 7) as u32);
        assert!(capped.truncated);
    }

    #[test]
    fn uncapped_preview_stays_untruncated() {
        let capped = preview(vec![candidate("a"), candidate("b")]).with_candidate_cap();
        assert_eq!(capped.candidates.len(), 2);
        assert_eq!(capped.candidate_total, 2);
        assert!(!capped.truncated);
    }

    #[test]
    fn noop_cleanup_is_one_question_with_one_answer() {
        assert!(UpdateCleanupDto::default().is_noop());
        assert!(!UpdateCleanupDto {
            deleted: vec!["a".to_string()],
            ..Default::default()
        }
        .is_noop());
        // A refusal is not a noop: the user must see it even though nothing was
        // deleted.
        assert!(!UpdateCleanupDto {
            skipped: vec![UpdateCleanupEntryDto {
                branch: "b".to_string(),
                upstream: None,
                skip: Some(UpdateCleanupSkipDto::Protected),
            }],
            ..Default::default()
        }
        .is_noop());
        // A pruned ref is not a noop either: the remote-tracking refs went away,
        // which is what the DESIGN.md 2.9.7 cleanup count reports, even if no local branch qualified.
        assert!(!UpdateCleanupDto {
            pruned: vec!["origin/feature".to_string()],
            ..Default::default()
        }
        .is_noop());
        // And neither is "we could not look".
        assert!(!UpdateCleanupDto {
            prune_error: Some(PRUNE_UNAVAILABLE.to_string()),
            ..Default::default()
        }
        .is_noop());
    }

    #[test]
    fn refusal_beats_the_exception_list() {
        // The exception list narrows what the tool may delete; it must never widen
        // it. If `except` were consulted first, naming a protected branch there
        // would read as consent to delete it.
        let rows = vec![
            UpdateCandidateDto {
                branch: "main".to_string(),
                upstream: "origin/main".to_string(),
                protected_refused: true,
                is_current: false,
            },
            UpdateCandidateDto {
                branch: "current".to_string(),
                upstream: "origin/current".to_string(),
                protected_refused: true,
                is_current: true,
            },
            UpdateCandidateDto {
                branch: "spare".to_string(),
                upstream: "origin/spare".to_string(),
                protected_refused: false,
                is_current: false,
            },
        ];
        let plan = plan_cleanup(
            &rows,
            &[
                "main".to_string(),
                "current".to_string(),
                "spare".to_string(),
            ],
        );
        assert!(plan.deletes.is_empty());
        // The checked-out branch reports its own reason even though protection also
        // matches: git's refusal is the truth the user can act on.
        assert_eq!(plan.skipped.len(), 2);
        assert_eq!(plan.skipped[0].branch, "main");
        assert_eq!(plan.skipped[0].skip, Some(UpdateCleanupSkipDto::Protected));
        assert_eq!(plan.skipped[1].branch, "current");
        assert_eq!(plan.skipped[1].skip, Some(UpdateCleanupSkipDto::Current));
    }

    #[test]
    fn an_excepted_candidate_is_neither_deleted_nor_skipped() {
        let rows = vec![
            UpdateCandidateDto {
                branch: "keep".to_string(),
                upstream: "origin/keep".to_string(),
                protected_refused: false,
                is_current: false,
            },
            UpdateCandidateDto {
                branch: "go".to_string(),
                upstream: "origin/go".to_string(),
                protected_refused: false,
                is_current: false,
            },
        ];
        let plan = plan_cleanup(&rows, &["keep".to_string()]);
        assert_eq!(plan.deletes.len(), 1);
        assert_eq!(plan.deletes[0].branch, "go");
        assert!(plan.skipped.is_empty());
    }

    #[test]
    fn a_candidate_becoming_newly_gone_is_attributed_to_its_pruned_upstream() {
        let candidates = vec![
            UpdateCandidateDto {
                branch: "already".to_string(),
                upstream: "origin/already".to_string(),
                protected_refused: false,
                is_current: false,
            },
            UpdateCandidateDto {
                branch: "fresh".to_string(),
                upstream: "origin/fresh".to_string(),
                protected_refused: false,
                is_current: false,
            },
        ];
        let pruned = vec!["origin/fresh".to_string()];
        assert_eq!(split_newly_gone(&candidates, &pruned), vec!["fresh"]);
        // Nothing pruned means nothing became eligible now.
        assert!(split_newly_gone(&candidates, &[]).is_empty());
        // A candidate carrying an empty upstream (the upstream was unconfigured
        // between listing and planning) cannot be attributed to any ref.
        let naked = vec![UpdateCandidateDto {
            branch: "naked".to_string(),
            upstream: String::new(),
            protected_refused: false,
            is_current: false,
        }];
        assert!(split_newly_gone(&naked, &["origin/naked".to_string()]).is_empty());
    }
}
