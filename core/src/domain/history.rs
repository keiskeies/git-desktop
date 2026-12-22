//! Pure decision logic for the history-rewriting lanes (Drop Commit / Drop Selected
//! Changes / Reword, DESIGN.md 2.11.4).
//!
//! Std-only, like every module in this layer (4.12.2). The point of these types is that
//! the *refusal order* and the *scope decision* are made here, once, instead of being
//! re-derived inside every adapter method — the facts they encode are all measured on this
//! machine (`.tmp/probe92.log`, `.tmp/probe94.log`, `.tmp/probe95.log`,
//! `.tmp/probe97.log`) and each one looks harmless until it is ordered wrong: `rebase -i`
//! refuses a dirty work tree, a merge inside the replay range leaves `HEAD` detached with
//! a parked `.git/rebase-merge`, and `rebase --skip` at an `edit` stop quietly discards
//! staged work instead of dropping it.
//!
//! The chain handed to these functions is the replay chain: the commits the rebase will
//! actually replay, oldest first, target included (what
//! [`crate::adapters::git2::Git2Repo::ancestor_chain`] returns). A merge anywhere in
//! that chain is fatal, which is why the caller passes the chain and not the commit
//! count: a merge *below* the target (already an ancestor of the base) is replayed
//! neither by `rebase -i <parent>` nor by `--root`, so refusing it would block a drop
//! git performs fine.

use crate::domain::ids::RepoPath;

/// Parent-count facts for one commit of the replay chain, resolved by the caller.
///
/// The adapter reads this from libgit2 (`Commit::parent_count`) — the domain cannot open
/// an object, but it can decide what a parent count *means*, which is the part that was
/// ever wrong in practice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainEntry {
    /// `0` root, `1` ordinary, `>1` merge.
    pub parent_count: u8,
    /// Index of the target commit inside `chain`.
    pub is_target: bool,
}

/// Which rewrite the caller is asking about, because the two differ on one fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewriteKind {
    /// Drop Commit / Drop Selected Changes: a commit disappears.
    Drop,
    /// Reword: every commit survives, only a message changes.
    Reword,
}

/// Reason a history rewrite is refused before any process is spawned.
///
/// Kept as a data enum rather than a `GitError` so the same decision serves `drop_commit`,
/// `drop_commit_paths` and `reword` without inventing three copies of the same sentence —
/// and so the UI can, later, map one variant to one affordance instead of string-matching
/// an error card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewriteRefusal {
    /// HEAD does not exist yet; there is nothing to rewrite.
    Unborn,
    /// `chain` is empty, i.e. the target is not reachable from HEAD.
    ///
    /// Unreachable from the current lanes (`ancestor_chain` answers its own error first)
    /// but represented anyway: "which commit is missing" and "no commits at all" are
    /// different bugs, and collapsing them would hide a wrong-base bug inside a
    /// generic failure.
    EmptyChain,
    /// The target is the root commit *and* HEAD, i.e. the repository's only commit.
    ///
    /// Drop only ([`RewriteKind::Reword`] does not produce it): dropping it means an
    /// empty repository, which the lanes deliberately do not do — `git reset --hard HEAD^`
    /// cannot express it and `rebase -i --root` with the only line dropped leaves an unborn
    /// HEAD that then fails with a raw "does not have any commits yet". Rewording the same
    /// commit is a completely ordinary request and stays allowed. A user who wants the
    /// repository empty deletes the repository.
    OnlyCommit,
    /// A merge sits in the replay chain.
    ///
    /// Measured (probe94 CASE I): without `--rebase-merges`, `rebase -i` replays the
    /// merge as a flat `pick` and fails with rc=1, leaving `HEAD` detached at a partial
    /// sequence with `.git/rebase-merge` parked. `--rebase-merges` is not the fix either:
    /// with our hand-injected todo (no `label`/`reset`/`merge -C` lines) it *succeeded in
    /// destroying the merge* (probe94 CASE H: rc=1, `merges=0`, one commit left).
    MergeInChain,
    /// The index holds uncommitted changes.
    ///
    /// probe92 CASE 3: `rebase -i` refuses with
    /// `error: cannot rebase: Your index contains uncommitted changes.` and creates **no**
    /// `.git/rebase-merge`, so the staged content survives — but the user sees a raw git
    /// sentence inside a desktop app. Refusing up front with our own copy is the honest
    /// version of the same guarantee, and it is the *closer-to-losing* state (a staged
    /// file is one careless `reset --hard` away from gone), which is why it outranks
    /// [`Self::UnstagedChanges`].
    StagedChanges,
    /// The work tree differs from the index.
    ///
    /// probe92 CASE 2: `error: cannot rebase: You have unstaged changes.`, rc=1, no
    /// rebase directory. `rebase --autostash` is deliberately not used: silently stashing
    /// the user's work and popping it onto *rewritten* commits is exactly the surprise
    /// this refusal exists to avoid.
    UnstagedChanges,
    /// The index holds unmerged stages: a merge/cherry-pick/revert stopped on a conflict.
    ///
    /// Ranked above the two dirty variants because the advice is different. "Commit or
    /// stash first" is wrong for an unmerged path — there is nothing to commit until the
    /// conflicts are resolved, and the repository is inside an operation the banner is
    /// already holding. probe100 CASE F measured git's own refusal of `rebase -i` here as
    /// rc=1 with **both** dirty sentences ("You have unstaged changes." *and* "your index
    /// contains uncommitted changes.") and **no** `.git/rebase-merge`, i.e. git refuses
    /// cleanly; only our copy can name the real state.
    Conflicts,
    /// Another sequencer owns `HEAD` right now: an interactive rebase parked at a stop, or
    /// a cherry-pick/revert/merge that has not been committed or aborted.
    ///
    /// This is the one repository state that **no** diff can reveal, and the one where
    /// guessing wrong is silent rather than loud. Measured (probe102 CASE B): standing at an
    /// `edit` stop with a perfectly clean index, `git commit --amend --no-edit` exits **0**
    /// and rewrites *the stopped commit* — `[detached HEAD 959c651] c2`. Our `HeadAmend`
    /// route would therefore report success while having edited a commit the other
    /// operation is still replaying, and the `rebase --continue` that follows would build
    /// the branch on top of it. probe102 CASE A: a nested `rebase -i` is what git catches
    /// (rc 128 `fatal: It seems that there is already a rebase-merge directory`), so the
    /// rebase half of the lane fails honestly — but only after we chose the route, and the
    /// amend half never gets that far.
    ///
    /// A parked plain merge belongs here too (probe102 CASE C/D): `commit --amend` refuses
    /// both the conflicted and the clean `--no-commit` merge with
    /// `fatal: You are in the middle of a merge -- cannot amend.`, which is honest but raw,
    /// and CASE E shows the clean one also trips the staged-dirty check — so a merge that
    /// stops *without* conflicts would otherwise be reported as "you have uncommitted
    /// changes", advice the user cannot act on while `MERGE_HEAD` is set.
    OperationInProgress,
}

impl RewriteRefusal {
    /// Engine message key for this refusal.
    ///
    /// `drop.*` rather than the existing `worktree.dirty`: that key belongs to the
    /// worktree-removal classifier (its error code `E_WORKTREE_DIRTY` guards "you would
    /// lose the work of `git worktree remove`"), and reusing it here would point the user
    /// at a worktree they never mentioned.
    pub const fn message_key(self) -> &'static str {
        match self {
            Self::Unborn => "drop.unborn",
            Self::EmptyChain => "drop.not_in_history",
            Self::OnlyCommit => "drop.only_commit",
            Self::MergeInChain => "drop.merge_in_history",
            Self::StagedChanges => "drop.index_dirty",
            Self::UnstagedChanges => "drop.worktree_dirty",
            Self::Conflicts => "drop.conflicts",
            // Reused rather than duplicated: the state is the classifier's own
            // [`crate::domain::errorscan::Diagnosis::OperationInProgress`], and a second
            // sentence for it would drift the moment one of the two names a verb the other
            // forgets. The UI already routes this key's code to the in-progress notice.
            Self::OperationInProgress => "error.operation_in_progress",
        }
    }

    /// Wire error code for this refusal, same split as [`crate::domain::errorscan::Diagnosis`]
    /// (code = what the consumer may offer, message key = the sentence).
    ///
    /// The two dirty variants and the conflicted index deliberately reuse the codes the
    /// classifier already mints for those states — [`crate::ports::E_CHECKOUT_BLOCKED`]
    /// ("your own uncommitted changes blocked this operation", which is exactly how
    /// `cannot rebase:` is classified) and [`crate::ports::E_UNMERGED_FILES`] — rather than
    /// minting drop-specific ones. The consumer's behaviour is identical there (refresh
    /// status, point at the Changes view), and a code that exists only to repeat a
    /// difference already carried by the message key splits the taxonomy for nothing.
    /// A live sequencer reuses [`crate::ports::E_OPERATION_IN_PROGRESS`] for the same reason
    /// and with a stronger payoff: that code is the one the failure dialog already pairs with
    /// 「继续·中止」, which is the only correct action here, so routing our refusal to it makes
    /// the pre-flight offer the same buttons as git's own refusal would.
    /// The four history-shaped refusals have no existing code: nothing is dirty and no
    /// operation is in progress, so the drop lane's own code answers, and the copy is what
    /// distinguishes them.
    pub const fn error_code(self) -> &'static str {
        match self {
            Self::Unborn | Self::EmptyChain | Self::OnlyCommit | Self::MergeInChain => {
                crate::ports::E_DROP_FAILED
            }
            Self::StagedChanges | Self::UnstagedChanges => crate::ports::E_CHECKOUT_BLOCKED,
            Self::Conflicts => crate::ports::E_UNMERGED_FILES,
            Self::OperationInProgress => crate::ports::E_OPERATION_IN_PROGRESS,
        }
    }
}

/// Uncommitted state the user's repository is in, plus the two flags saying which of it
/// this lane can actually damage.
///
/// Booleans rather than a status snapshot because that is exactly the granularity of
/// the refusal: git distinguishes the two dirty cases ("Your index contains uncommitted
/// changes" vs "You have unstaged changes", probe92 CASE 2/3) and so does the advice we can
/// give — and an unmerged index needs a third answer because the user *cannot* commit yet.
/// The fourth is the one no diff can see ([`RewriteRefusal::OperationInProgress`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RewriteState {
    /// This lane may damage uncommitted work, so the three fields below are checked.
    /// `false` is the reword-HEAD exemption: that lane rebuilds the commit through libgit2
    /// and never touches the index or the work tree, so a half-finished edit there is
    /// nobody's business. Callers that *do* spawn `rebase -i`, `reset --hard` or
    /// `commit --amend` must set this `true` — a desktop app that loses uncommitted content
    /// silently is a support ticket, not a bug report.
    pub refuses_uncommitted: bool,
    pub has_staged: bool,
    pub has_unstaged: bool,
    /// The index holds unmerged stage entries (`index_conflict_count() > 0`).
    pub has_conflicts: bool,
    /// Another sequencer owns `HEAD`: a `.git/rebase-merge`/`rebase-apply` directory,
    /// `MERGE_HEAD`, `CHERRY_PICK_HEAD` or `REVERT_HEAD` exists. Checked even when
    /// [`Self::refuses_uncommitted`] is `false`, because a parked operation is not about
    /// uncommitted content — it is about who owns the ref being rewritten.
    pub operation_live: bool,
    /// This lane re-commits the target's descendants onto the target's parent, which is
    /// what makes a merge in the replay range dangerous (probe94 CASE I/H: the side branch
    /// the second parent carries falls out of the rebuilt history). `false` is the
    /// rewrite-in-place lane: rebuilding one commit keeps every parent, measured on git
    /// 2.56.0.windows.2 (`.tmp/probe110/probe110b.log` U3 — `git commit --amend -m` at a
    /// merge tip exits 0, `log -1 %P` still lists both parents, `side` stays reachable, and
    /// an untracked file is untouched). Refusing that lane for a merge tip denies the one
    /// operation git itself performs without complaint: fixing the message of a merge.
    pub replays_history: bool,
}

impl RewriteState {
    /// Every lane that replays commits on top of the target (`rebase -i`, `reset --hard`, or
    /// an amend that the following replay re-commits over): uncommitted work has to be out of
    /// the way and a merge in the range is a hazard, so every flag is read. Deliberately no
    /// defaults — a lane that "forgets" to measure a flag must fail to compile, not silently
    /// report a clean repository.
    pub const fn replay(
        has_staged: bool,
        has_unstaged: bool,
        has_conflicts: bool,
        operation_live: bool,
    ) -> Self {
        Self {
            refuses_uncommitted: true,
            has_staged,
            has_unstaged,
            has_conflicts,
            operation_live,
            replays_history: true,
        }
    }

    /// Rewording HEAD through libgit2: nothing in the work tree is read or written and no
    /// descendant is replayed, so only `operation_live` is read — see the exemption on
    /// [`Self::refuses_uncommitted`], [`Self::replays_history`] and
    /// [`RewriteRefusal::OperationInProgress`] for why that one still matters.
    pub const fn head_reword(operation_live: bool) -> Self {
        Self {
            refuses_uncommitted: false,
            has_staged: false,
            has_unstaged: false,
            has_conflicts: false,
            operation_live,
            replays_history: false,
        }
    }
}

/// Refuse the rebase-shaped history rewrites before the spawn.
///
/// `state` carries which uncommitted states this lane reads — every lane states its own
/// exemption instead of passing `None`, so a caller cannot accidentally skip the checks by
/// forgetting an argument ([`RewriteState::replay`] / [`RewriteState::head_reword`]).
///
/// Order matters, and the rule behind it is *trustworthiness of the inputs*: a refusal is
/// only as honest as the repository state it was computed from, so the states that corrupt
/// the other checks are answered first.
///
/// 1. `OperationInProgress` — while a sequencer is parked, `HEAD` is detached at a partial
///    replay (probe94 CASE I, probe102 CASE A), so the chain below is not the branch the user
///    was looking at and every history-shaped answer derived from it may be simply wrong.
///    "Finish or abort the rebase" is also the one answer that is both always true here and
///    one click away ([`crate::domain::errorscan::Recovery::OpenOperationStatus`]); the
///    history facts can be re-reported afterwards, a wrong fact cannot be un-reported.
/// 2. `Unborn`/`EmptyChain` — the facts the caller cannot have faked; checked next so a
///    later variant can assume a non-empty chain.
/// 3. `OnlyCommit` (drop only) — refused even though a dirty-tree check would also fire:
///    "you have unstaged changes" is the wrong copy for a clean repository whose commit
///    happens to be the only one.
/// 4. `MergeInChain` — before the dirty checks, because it is a property of the *history*
///    the user selected, which no amount of cleaning can fix; a user with both problems
///    should first learn the operation cannot work at all. Only for a lane that replays
///    ([`RewriteState::replays_history`]): a lane that rebuilds the target alone keeps both
///    parents, so a merge tip there is not a hazard (probe110b U3).
/// 5. `Conflicts`, then dirty index, then dirty work tree. Conflicts lead the three because
///    their advice is the opposite of the dirty pair's ("commit or stash first" is impossible
///    while a path is unmerged), and a conflicted index *also* trips both diff checks
///    (probe100 CASE F: git prints both sentences), so the specific state has to win. Staged
///    precedes unstaged in git's own refusal order.
pub fn rewrite_refusal(
    kind: RewriteKind,
    head_exists: bool,
    chain: &[ChainEntry],
    state: RewriteState,
) -> Option<RewriteRefusal> {
    if state.operation_live {
        return Some(RewriteRefusal::OperationInProgress);
    }
    if !head_exists {
        return Some(RewriteRefusal::Unborn);
    }
    if chain.is_empty() {
        return Some(RewriteRefusal::EmptyChain);
    }
    if kind == RewriteKind::Drop
        && chain.len() == 1
        && chain[0].is_target
        && chain[0].parent_count == 0
    {
        return Some(RewriteRefusal::OnlyCommit);
    }
    if chain.iter().any(|entry| entry.parent_count > 1) && state.replays_history {
        return Some(RewriteRefusal::MergeInChain);
    }
    if !state.refuses_uncommitted {
        return None;
    }
    if state.has_conflicts {
        return Some(RewriteRefusal::Conflicts);
    }
    if state.has_staged {
        return Some(RewriteRefusal::StagedChanges);
    }
    if state.has_unstaged {
        return Some(RewriteRefusal::UnstagedChanges);
    }
    None
}

/// How a path selection relates to the set of paths the target commit touched.
///
/// ## Why this is decided before the rebase instead of at the `edit` stop
///
/// The naive shape was: reverse the selection at the stop, then ask "did that empty the
/// commit?" and pick `--amend` or a drop. Measured, that branch has no good answer:
///
/// - `git commit --amend --no-edit` on a stopped commit whose diff is fully cancelled
///   exits **1** with `You asked to amend the most recent commit, but doing so would
///   make it empty. … or you can remove the commit entirely with "git reset HEAD^".`
///   (probe97 CASE A) — the amend lane cannot produce the result at all.
/// - `git rebase --skip` at that same stop exits **0** and throws the staged reversal
///   away, replaying the **original** commit (probe97 CASE A: `count=3`,
///   `c2[a.txt b.txt ]`). A silently no-op'd rewrite whose UI already reported success —
///   the worst failure mode this lane could have.
/// - `git reset --hard HEAD^` at the stop *does* work for an ordinary commit (probe92
///   CASE 1: `count=2 log=c3 c1`) but is fatal at a root stop: rc=128
///   `ambiguous argument 'HEAD^': unknown revision` (probe95 CASE C), and
///   `reset --hard <empty tree>` is no substitute — rc=128 `is a tree, not a commit`.
///
/// The branch is also unnecessary. Reversing *every* path a commit touched reproduces its
/// parent's content exactly, so the commit is empty **by construction**, and "remove
/// everything this commit did" is precisely Drop Commit. So [`SubsetScope::Complete`]
/// routes to the already-shipped drop lane and [`SubsetScope::Partial`] can prove its
/// amend is non-empty: at least one touched path keeps its change, so the rewritten tree
/// still differs from the parent's. No emptiness probe, no stop-time drop, no root-stop
/// special case, and no `--allow-empty` anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubsetScope {
    /// Some path the commit touched is *not* selected: amend at the stop.
    Partial,
    /// Every path the commit touched is selected: this is a drop, not an amend.
    Complete,
}

/// Classify one selection against one commit's touched paths.
///
/// `selection` is what [`crate::domain::revert::expand_selection`] returned (rename
/// partners included), `touched` is the same listing read through
/// [`crate::domain::revert::listing_paths`] — both sides of every rename on both lists,
/// which is what makes plain set containment the right test. An empty `touched` is
/// `Complete`: a commit that touched nothing selects nothing, and "drop it" is the only
/// honest answer (the callers refuse an empty listing earlier for the revert lane; the
/// drop lane simply drops).
///
/// Selection entries that are *not* in `touched` are ignored rather than rejected — the
/// adapter refuses those against the listing before calling this, so the only way to reach
/// them is a caller bug, and treating a superset selection as "complete" keeps that bug
/// from turning a drop into a partial rewrite.
pub fn subset_scope(selection: &[RepoPath], touched: &[RepoPath]) -> SubsetScope {
    let missing = touched
        .iter()
        .any(|path| !selection.iter().any(|chosen| chosen == path));
    if missing {
        SubsetScope::Partial
    } else {
        SubsetScope::Complete
    }
}

/// The commits a rewrite leaves *after* the target, i.e. the part of the chain the rebase
/// has to replay.
///
/// One number carries two different promises, and conflating them is the copy bug this
/// type exists to prevent:
///
/// - `above == 0` is the fast lane: HEAD *is* the target, so nothing is replayed and the
///   adapter may use `reset --hard <parent>` instead of a rebase (probe92 CASE 1).
/// - `above > 0` is where every scary-sounding consequence comes from: new oids for the
///   descendants, a branch head that moves, and — for [`RewriteKind::Drop`] only — a tip
///   whose *message* is now a different commit's. The amended commit keeps its own message
///   and author date through the stop (probe97 CASE D: `per-commit: … c3[c.txt ]` with
///   `A=t(2020-01-01)` on every row), so the confirmation can promise both before the
///   spawn rather than describing them after the fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayTail {
    /// Commits above the target that the rebase replays.
    pub above: usize,
}

impl ReplayTail {
    /// Read the tail off a replay chain. `None` when the chain does not name a target —
    /// the caller must not build a tail for a chain it has not resolved, because
    /// `above == chain.len()` would silently claim "everything replays" for a chain whose
    /// target was never found.
    pub fn from_chain(chain: &[ChainEntry]) -> Option<Self> {
        let index = chain.iter().position(|entry| entry.is_target)?;
        Some(Self {
            above: chain.len() - index - 1,
        })
    }

    /// Whether HEAD is the target itself, i.e. the lane may skip the rebase entirely.
    ///
    /// This is *not* "the chain has one entry": dropping HEAD of a three-commit repository
    /// is still a `reset --hard`, and its chain has three entries with the target last.
    /// The target's position is the fact; the chain length is not.
    pub fn head_is_target(&self) -> bool {
        self.above == 0
    }

    /// Whether the confirmation has to say anything about commits above the target.
    ///
    /// `false` means the operation touches one commit and nothing else. `true` means
    /// descendants are replayed — the case that needs the "history below is rewritten"
    /// sentence and, for a drop, the new tip.
    pub fn replays_descendants(&self) -> bool {
        self.above > 0
    }
}

/// Which mechanical procedure a Drop Selected Changes request resolves to.
///
/// Three routes because there are three genuinely different risk profiles, and letting the
/// adapter pick one at the call site is how the "HEAD is just another commit" bug would
/// arrive:
///
/// - [`Self::HeadAmend`] — HEAD *is* the target and the selection is partial. The reverse
///   patch lands on a clean index and one `commit --amend` rewrites HEAD. **No rebase, so
///   no conflict surface at all**: the conflicts this lane can otherwise hit all come from
///   replaying descendants (probe97 CASE C's `CONFLICT (modify/delete)` is a `--continue`
///   failure), and there are no descendants here. It is also not a new primitive —
///   amending HEAD is the existing amend lane.
/// - [`Self::RebaseAmend`] — the general case: `edit` stop, reverse patch, amend, continue.
///   Can conflict, and the conflict is recoverable through the in-progress-rebase banner
///   that already ships.
/// - [`Self::WholeCommit`] — the selection covers every path the commit touched, which by
///   [`SubsetScope`]'s argument *is* Drop Commit; routing there keeps the `--allow-empty`
///   and stop-time-drop branches out of the code base permanently.
///
/// Ordering is not arbitrary: scope is decided before position so that a complete
/// selection at HEAD becomes a plain drop rather than an amend that leaves an empty commit
/// — the one thing [`Self::HeadAmend`] must never do, because `commit --amend` refuses an
/// emptying edit with rc 1 (probe99 CASE A, verbatim: `You asked to amend the most recent
/// commit, but doing so would make it empty.`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropRoute {
    /// Rewrite HEAD in place: reverse patch on a clean index, then `commit --amend`.
    HeadAmend,
    /// Replay from the target: `edit` stop, reverse patch, amend, `--continue`.
    RebaseAmend,
    /// Not a subset at all — hand the request to the whole-commit drop lane.
    WholeCommit,
}

/// Route one Drop Selected Changes request, after [`rewrite_refusal`] said "go".
///
/// Takes the already-computed [`SubsetScope`] and [`ReplayTail`] rather than re-deriving
/// them: both come from reads the caller needs anyway (the unfiltered listing and the
/// ancestor chain), and a route function that re-reads state is a route function that can
/// disagree with the checks that already ran.
pub fn drop_route(scope: SubsetScope, tail: ReplayTail) -> DropRoute {
    if scope == SubsetScope::Complete {
        return DropRoute::WholeCommit;
    }
    if tail.head_is_target() {
        DropRoute::HeadAmend
    } else {
        DropRoute::RebaseAmend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(parents: u8, target: bool) -> ChainEntry {
        ChainEntry {
            parent_count: parents,
            is_target: target,
        }
    }

    /// Nothing measured dirty and no operation live: the shape every happy path uses, so a
    /// regression here would refuse every rewrite in the product.
    const CLEAN: RewriteState = RewriteState::replay(false, false, false, false);
    const STAGED: RewriteState = RewriteState::replay(true, false, false, false);
    const UNSTAGED: RewriteState = RewriteState::replay(false, true, false, false);
    const BOTH: RewriteState = RewriteState::replay(true, true, false, false);
    /// probe100 CASE F: an unmerged index also reports both diffs dirty, so this state is
    /// all three flags set — exactly what the adapter builds it from.
    const CONFLICTED: RewriteState = RewriteState::replay(true, true, true, false);
    /// probe102 CASE A/B: an interactive rebase parked at an `edit` stop. Its index is
    /// **clean** (probe102 CASE B measures a successful amend there), so this state has one
    /// flag set and nothing else — the case where a missing check is invisible.
    const LIVE_REBASE: RewriteState = RewriteState::replay(false, false, false, true);

    /// HEAD exists, chain is `[target(root), c2]`, nothing dirty: the shape every happy
    /// path uses, so a regression here would refuse every drop in the product.
    #[test]
    fn allows_a_normal_linear_replay() {
        let chain = [entry(0, true), entry(1, false)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, CLEAN),
            None
        );
    }

    #[test]
    fn refuses_an_unborn_head_before_anything_else() {
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, false, &[], BOTH),
            Some(RewriteRefusal::Unborn)
        );
    }

    #[test]
    fn refuses_an_empty_chain() {
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &[], CLEAN),
            Some(RewriteRefusal::EmptyChain)
        );
    }

    /// probe94 CASE D: `git rebase -i --root` with the only line turned into `edit`
    /// works, but the *product* refuses to drop a repository's only commit (see the
    /// variant doc).
    #[test]
    fn refuses_dropping_the_only_commit() {
        let chain = [entry(0, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, CLEAN),
            Some(RewriteRefusal::OnlyCommit)
        );
    }

    /// The same repository, the same commit: a reworded initial message is the single most
    /// common "oh no" fix in a fresh repository, so `OnlyCommit` must be drop-scoped.
    #[test]
    fn allows_rewording_the_only_commit() {
        let chain = [entry(0, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Reword, true, &chain, CLEAN),
            None
        );
    }

    /// A root target with descendants *is* droppable: probe94 CASE B measured the whole
    /// subset flow on exactly this shape (`count=1 root_touches=[a.txt ] clean=yes`).
    #[test]
    fn allows_a_root_target_that_is_not_head() {
        let chain = [entry(0, true), entry(1, false)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, CLEAN),
            None
        );
    }

    /// The HEAD target of a three-commit repository: chain is `[c1, c2, HEAD]`, and HEAD
    /// is dropped by `reset --hard` in the adapter, not here — the refusal table must not
    /// be what blocks it.
    #[test]
    fn allows_dropping_head_with_history_below() {
        let chain = [entry(0, false), entry(1, false), entry(1, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, CLEAN),
            None
        );
    }

    /// probe94 CASE I / CASE H: the merge is refused whatever else is true. Reword gets
    /// the same refusal: its non-HEAD path replays the identical todo shape.
    #[test]
    fn refuses_a_merge_anywhere_in_the_chain() {
        let merge_target = [entry(0, false), entry(2, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &merge_target, CLEAN),
            Some(RewriteRefusal::MergeInChain)
        );
        let merge_below_target = [entry(0, true), entry(2, false)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &merge_below_target, CLEAN),
            Some(RewriteRefusal::MergeInChain)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Reword, true, &merge_below_target, CLEAN),
            Some(RewriteRefusal::MergeInChain)
        );
    }

    /// probe92 CASE 2/3: git refuses both states itself; refusing here is what lets us
    /// abort nothing (no `.git/rebase-merge` is ever created) and tell the user which
    /// state they are in.
    #[test]
    fn refuses_a_dirty_index_before_a_dirty_work_tree() {
        let chain = [entry(0, false), entry(1, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, STAGED),
            Some(RewriteRefusal::StagedChanges)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, UNSTAGED),
            Some(RewriteRefusal::UnstagedChanges)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, BOTH),
            Some(RewriteRefusal::StagedChanges)
        );
    }

    /// probe100 CASE F: a conflicted index trips both diff checks, so without an explicit
    /// conflict step the user would be told to "commit or stash" while a path is unmerged
    /// and the banner is already holding the operation.
    #[test]
    fn refuses_a_conflicted_index_before_naming_either_dirty_state() {
        let chain = [entry(0, false), entry(1, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, CONFLICTED),
            Some(RewriteRefusal::Conflicts)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Reword, true, &chain, CONFLICTED),
            Some(RewriteRefusal::Conflicts)
        );
    }

    /// Rewording HEAD keeps the tree through libgit2, so an in-progress edit stays untouched
    /// — but a live sequencer still refuses, because there the lane's `commit --amend` exits 0
    /// and rewrites a commit the other operation owns (probe102 CASE B).
    #[test]
    fn the_head_reword_exemption_skips_state_but_not_a_live_operation() {
        let chain = [entry(0, false), entry(1, true)];
        assert_eq!(
            rewrite_refusal(
                RewriteKind::Reword,
                true,
                &chain,
                RewriteState::head_reword(false)
            ),
            None
        );
        assert_eq!(
            rewrite_refusal(
                RewriteKind::Reword,
                true,
                &chain,
                RewriteState::head_reword(true)
            ),
            Some(RewriteRefusal::OperationInProgress)
        );
        // The exemption belongs to the lane, not to the repository: the same dirty state
        // replayed below HEAD is refused.
        assert_eq!(
            rewrite_refusal(RewriteKind::Reword, true, &chain, BOTH),
            Some(RewriteRefusal::StagedChanges)
        );
    }

    /// probe110b U3: amending a merge tip keeps both parents, so the lane that rebuilds
    /// HEAD alone is not the hazard this refusal was written for. Before the field existed
    /// this case refused `drop.merge_in_history`, which told the user they cannot fix a
    /// merge commit's message — an operation git performs without complaint.
    #[test]
    fn rewording_a_merge_tip_is_allowed_because_nothing_replays() {
        assert_eq!(
            rewrite_refusal(
                RewriteKind::Reword,
                true,
                &[entry(2, true)],
                RewriteState::head_reword(false)
            ),
            None
        );
        // The same merge, reworded below HEAD, replays through `rebase -i`, which without
        // `--rebase-merges` flattens it (probe94 CASE H) — so that lane still refuses.
        assert_eq!(
            rewrite_refusal(RewriteKind::Reword, true, &[entry(2, true)], CLEAN),
            Some(RewriteRefusal::MergeInChain)
        );
        // A live operation outranks the exemption even at a merge tip.
        assert_eq!(
            rewrite_refusal(
                RewriteKind::Reword,
                true,
                &[entry(2, true)],
                RewriteState::head_reword(true)
            ),
            Some(RewriteRefusal::OperationInProgress)
        );
    }

    /// probe102 CASE A/B: nothing else about the repository looks wrong — the index at an
    /// `edit` stop is clean — and every other answer would be computed from the detached
    /// partial chain, so a live operation outranks both the state and the history facts.
    #[test]
    fn a_live_operation_outranks_every_other_answer() {
        let chain = [entry(0, false), entry(1, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, LIVE_REBASE),
            Some(RewriteRefusal::OperationInProgress)
        );
        assert_eq!(
            rewrite_refusal(
                RewriteKind::Drop,
                true,
                &chain,
                RewriteState::replay(true, true, true, true)
            ),
            Some(RewriteRefusal::OperationInProgress)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &[entry(0, true)], LIVE_REBASE),
            Some(RewriteRefusal::OperationInProgress)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &[entry(2, true)], LIVE_REBASE),
            Some(RewriteRefusal::OperationInProgress)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, false, &[], LIVE_REBASE),
            Some(RewriteRefusal::OperationInProgress)
        );
    }

    /// The history facts outrank the dirty-state facts: a merge is refused even in a dirty
    /// repository, because no amount of cleaning makes that drop possible.
    #[test]
    fn history_refusals_outrank_dirty_state() {
        let chain = [entry(0, false), entry(2, true)];
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, BOTH),
            Some(RewriteRefusal::MergeInChain)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &[entry(0, true)], BOTH),
            Some(RewriteRefusal::OnlyCommit)
        );
        assert_eq!(
            rewrite_refusal(RewriteKind::Drop, true, &chain, CONFLICTED),
            Some(RewriteRefusal::MergeInChain)
        );
    }

    /// Every refusal resolves to a key the UI can render: either this lane's own `drop.*`
    /// namespace, or a key already in the locale files because the *classifier* owns that
    /// state. The second case is asserted by name rather than allowed by any prefix, so a new
    /// shared key has to be looked up in `ui/src/i18n/engineMessages.ts` on purpose.
    #[test]
    fn every_refusal_names_a_key_the_ui_already_has() {
        for refusal in [
            RewriteRefusal::Unborn,
            RewriteRefusal::EmptyChain,
            RewriteRefusal::OnlyCommit,
            RewriteRefusal::MergeInChain,
            RewriteRefusal::StagedChanges,
            RewriteRefusal::UnstagedChanges,
            RewriteRefusal::Conflicts,
        ] {
            assert!(
                refusal.message_key().starts_with("drop."),
                "{} leaks into another lane's message namespace",
                refusal.message_key()
            );
        }
        assert_eq!(
            RewriteRefusal::OperationInProgress.message_key(),
            crate::domain::errorscan::Diagnosis::OperationInProgress.message_key()
        );
    }

    /// The code half of the contract: the three uncommitted-state refusals answer with the
    /// codes the classifier already mints for those states, the four history-shaped ones with
    /// the drop lane's own, and a live operation with the code the failure dialog already
    /// pairs with 「继续·中止」. `E_DROP_PARTIAL_FAILED` must stay out of this table — it
    /// means "a spawn failed after we started", and every refusal here happens before any
    /// spawn, so a refusal wearing that code would promise an abort that never ran.
    #[test]
    fn refusals_reuse_the_state_codes_and_mint_only_history_ones() {
        for refusal in [
            RewriteRefusal::Unborn,
            RewriteRefusal::EmptyChain,
            RewriteRefusal::OnlyCommit,
            RewriteRefusal::MergeInChain,
        ] {
            assert_eq!(refusal.error_code(), crate::ports::E_DROP_FAILED);
        }
        assert_eq!(
            RewriteRefusal::StagedChanges.error_code(),
            crate::ports::E_CHECKOUT_BLOCKED
        );
        assert_eq!(
            RewriteRefusal::UnstagedChanges.error_code(),
            crate::ports::E_CHECKOUT_BLOCKED
        );
        assert_eq!(
            RewriteRefusal::Conflicts.error_code(),
            crate::ports::E_UNMERGED_FILES
        );
        assert_eq!(
            RewriteRefusal::OperationInProgress.error_code(),
            crate::domain::errorscan::Diagnosis::OperationInProgress.error_code()
        );
        for refusal in [
            RewriteRefusal::Unborn,
            RewriteRefusal::EmptyChain,
            RewriteRefusal::OnlyCommit,
            RewriteRefusal::MergeInChain,
            RewriteRefusal::StagedChanges,
            RewriteRefusal::UnstagedChanges,
            RewriteRefusal::Conflicts,
            RewriteRefusal::OperationInProgress,
        ] {
            assert_ne!(refusal.error_code(), crate::ports::E_DROP_PARTIAL_FAILED);
        }
    }

    fn paths(items: &[&str]) -> Vec<RepoPath> {
        items
            .iter()
            .map(|item| RepoPath::new(*item).expect("test path"))
            .collect()
    }

    /// probe97 CASE D's real request: drop `b.txt` out of a commit that touched
    /// `a.txt` + `b.txt`. One touched path keeps its change, so the amend is provably
    /// non-empty and the lane never needs an emptiness probe.
    #[test]
    fn a_selection_that_spares_one_path_is_partial() {
        assert_eq!(
            subset_scope(&paths(&["b.txt"]), &paths(&["a.txt", "b.txt"])),
            SubsetScope::Partial
        );
    }

    /// probe97 CASE A: the selection is every path the commit touched, so an amend would
    /// be refused by git. This is the case that must route to the drop lane.
    #[test]
    fn a_selection_that_covers_every_path_is_complete() {
        assert_eq!(
            subset_scope(&paths(&["a.txt", "b.txt"]), &paths(&["a.txt", "b.txt"])),
            SubsetScope::Complete
        );
    }

    /// Both sides of a rename count. Dropping only `new.txt` of an `R100 b.txt→new.txt`
    /// row is *not* complete coverage, and treating it as complete would drop content the
    /// user did not select — the exact destruction probe98 CASE 4 measured (one-sided
    /// rename patch: `porcelain=[] new=MISSING b=important-content`, i.e. git refused the
    /// patch but a lane that "helpfully" widened it would not have).
    #[test]
    fn one_side_of_a_rename_is_partial() {
        assert_eq!(
            subset_scope(&paths(&["new.txt"]), &paths(&["b.txt", "new.txt"])),
            SubsetScope::Partial
        );
        assert_eq!(
            subset_scope(&paths(&["b.txt", "new.txt"]), &paths(&["b.txt", "new.txt"])),
            SubsetScope::Complete
        );
    }

    /// A commit that touched nothing selects nothing; "drop it" is the only honest answer,
    /// and `Complete` is what sends it there instead of an amend of an empty diff.
    #[test]
    fn a_commit_with_no_touched_paths_is_complete() {
        assert_eq!(
            subset_scope(&paths(&[]), &paths(&[])),
            SubsetScope::Complete
        );
    }

    /// A caller bug (selection bigger than the listing) must degrade to "drop the whole
    /// commit", never to "rewrite a subset": the wider the claimed selection, the less
    /// this lane is authorised to keep.
    #[test]
    fn an_over_large_selection_still_reads_as_complete() {
        assert_eq!(
            subset_scope(&paths(&["a.txt", "ghost.txt"]), &paths(&["a.txt"])),
            SubsetScope::Complete
        );
    }

    /// HEAD of a three-commit repository: chain is `[c1, c2, HEAD]`, target last, so the
    /// tail is empty even though the chain has three entries — the fact the `reset --hard`
    /// fast lane depends on.
    #[test]
    fn a_tail_is_measured_from_the_target_not_the_chain_length() {
        let chain = [entry(0, false), entry(1, false), entry(1, true)];
        let tail = ReplayTail::from_chain(&chain).expect("target present");
        assert_eq!(tail.above, 0);
        assert!(tail.head_is_target());
        assert!(!tail.replays_descendants());
    }

    /// The root target of the same repository: two commits replay, so the confirmation has
    /// to promise rewritten history and the lane cannot use the fast path.
    #[test]
    fn a_root_target_replays_every_descendant() {
        let chain = [entry(0, true), entry(1, false), entry(1, false)];
        let tail = ReplayTail::from_chain(&chain).expect("target present");
        assert_eq!(tail.above, 2);
        assert!(!tail.head_is_target());
        assert!(tail.replays_descendants());
    }

    #[test]
    fn a_chain_without_a_target_has_no_tail() {
        let chain = [entry(0, false), entry(1, false)];
        assert_eq!(ReplayTail::from_chain(&chain), None);
        assert_eq!(ReplayTail::from_chain(&[]), None);
    }

    /// The route table, in the shape the three probes force: scope first (a complete
    /// selection at HEAD must not become an empty amend), then position.
    #[test]
    fn complete_scope_beats_being_head() {
        assert_eq!(
            drop_route(SubsetScope::Complete, ReplayTail { above: 0 }),
            DropRoute::WholeCommit
        );
        assert_eq!(
            drop_route(SubsetScope::Complete, ReplayTail { above: 2 }),
            DropRoute::WholeCommit
        );
    }

    #[test]
    fn a_partial_selection_at_head_amends_without_a_rebase() {
        assert_eq!(
            drop_route(SubsetScope::Partial, ReplayTail { above: 0 }),
            DropRoute::HeadAmend
        );
    }

    #[test]
    fn a_partial_selection_below_head_replays() {
        assert_eq!(
            drop_route(SubsetScope::Partial, ReplayTail { above: 1 }),
            DropRoute::RebaseAmend
        );
        assert_eq!(
            drop_route(SubsetScope::Partial, ReplayTail { above: 40 }),
            DropRoute::RebaseAmend
        );
    }
}
