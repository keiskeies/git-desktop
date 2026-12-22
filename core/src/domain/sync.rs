/// Pull/update options (DESIGN.md 2.10.1 / 2.11.3). The dialog exposes the same
/// flags as IDEA's Update Project and Magit's transient menu.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullStrategy {
    Merge,
    Rebase,
    /// `fetch` + `reset --hard`, which moves the branch pointer onto the remote and
    /// discards local commits. Relevant beyond the command it runs: the commit diff such
    /// a run leaves behind lists the *discarded* local file among the changed paths
    /// (`.tmp/pullprobe-1212/probe10.log` Z8: `M c.txt | A inbound-1 | A inbound-2`,
    /// where `c.txt` was our own commit), so nothing computed from that diff may be
    /// reported as merged — see [`MergeInputs::strategy`].
    Reset,
}

impl PullStrategy {
    /// Whether a run of this strategy can leave files the merge engine resolved on its
    /// own.
    ///
    /// [`Self::Reset`] is `fetch` + `reset --hard` (adapters/cli.rs `pull_reset`): it
    /// points the branch at the remote and throws the local commits away, so the set of
    /// files "the merge merged" is empty by construction. The rule lives here rather than
    /// at each caller because two parties need it for different reasons —
    /// [`merge_tally`] to answer 0, and the session to skip a commit→commit diff that it
    /// already knows must not be reported — and a second copy of the answer is how one of
    /// them drifts.
    pub const fn merges_files(self) -> bool {
        !matches!(self, Self::Reset)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PullOptions {
    pub strategy: PullStrategy,
    pub ff_only: bool,
    pub no_ff: bool,
    pub squash: bool,
    /// Stop after the merge instead of committing it (DESIGN.md 2.10.5 「--no-commit」).
    ///
    /// The run leaves the repository in the state git itself calls "you are still
    /// merging": `MERGE_HEAD` present, the merged content staged, HEAD unmoved. The
    /// engine already names that state ([`crate::domain::state::GitOpFlags::merge_head`]
    /// → [`crate::domain::state::GitOpState::Merging`]) and both conflict surfaces
    /// already offer Continue/Abort for it (2.10.2), which is what makes the flag safe
    /// to offer at all — see the applicability rules in [`PullOptions::validate`] and
    /// the reporting consequences in [`merge_tally`].
    pub no_commit: bool,
    /// Whether the hooks this run fires are allowed to run (DESIGN.md 2.10.4 「（显式）跳过
    /// hooks」, and DESIGN.md 2.10.5's pull option row, which the mechanism behind this field replaced).
    ///
    /// Three states, because that is the shape the product already uses for this exact
    /// question ([`crate::api::CommitOptionsDto::run_hooks`], D27): `None` follows the
    /// global `git.runHooks` setting and is what a caller that has no opinion sends,
    /// `Some(false)` is 「本次跳过 hooks」 for this one run, and `Some(true)` is the
    /// opposite escape hatch — run them this time although the setting says off. The
    /// router is the layer that turns `None` into an answer (2.13.1 作用域), so this
    /// struct never stores a default the dialog did not choose.
    ///
    /// It is a *hook* decision rather than a mirror of any git flag on purpose. A
    /// `no_verify: bool` here would be a second authority over the question `git.runHooks`
    /// already answers — the same objection that keeps the signing cell from growing a
    /// second override ([`crate::app::AppRouter::set_sign_commits`]) — and it would invert
    /// the default: hooks run unless the user thinks to tick a box, instead of the user's
    /// own setting deciding and the box being the exception. It would also have carried the
    /// wrong scope: `--no-verify` is what this lane used to emit, and measuring it against
    /// `-c core.hooksPath=` found them to be different questions, not strong and weak forms
    /// of one (`.tmp/pullhooks-1212/EVIDENCE.md`: on a fast-forward pull the flag silences
    /// nothing at all, on a divergent one it leaves `post-merge` firing, on the rebase arm
    /// eleven hooks fire either way). A field named after the flag would have pinned that
    /// scope into the domain layer.
    ///
    /// What the answer buys is **every hook the switch covers**, on both arms that have a
    /// hook surface — the merge arm's four (`pre-merge-commit`, `prepare-commit-msg`,
    /// `commit-msg`, `post-merge`) and the rebase arm's per-replay roster. It is not a
    /// promise about git's plumbing pair (`post-index-change`,
    /// `reference-transaction`), which the option does not silence for any verb and which
    /// [`crate::domain::hooks::HOOK_EXEMPT_VERBS`] records; and the `Reset` strategy never
    /// sees this field at all, because `fetch` + `reset --hard` fires nothing the switch
    /// covers.
    pub run_hooks: Option<bool>,
}

impl Default for PullOptions {
    fn default() -> Self {
        Self {
            strategy: PullStrategy::Merge,
            ff_only: false,
            no_ff: false,
            squash: false,
            no_commit: false,
            run_hooks: None,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PullOptionsError {
    /// `--ff-only` and `--no-ff` are mutually exclusive.
    #[error("pull.conflicting_flags")]
    ConflictingFlags,
    /// Rebase/Reset do not take merge-only fast-forward flags.
    #[error("pull.flags_not_applicable")]
    FlagsNotApplicable,
}

impl PullOptionsError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::ConflictingFlags => "pull.conflicting_flags",
            Self::FlagsNotApplicable => "pull.flags_not_applicable",
        }
    }
}

impl PullOptions {
    pub fn validate(&self) -> Result<(), PullOptionsError> {
        if self.ff_only && self.no_ff {
            return Err(PullOptionsError::ConflictingFlags);
        }
        // Measured on git 2.56.0.windows.2 (`.tmp/pull-strat/probe5.log`, every
        // row): `--squash` with `--no-ff` is refused by git itself —
        // `fatal: options '--squash' and '--no-ff.' cannot be used together` —
        // which is a usage error, not a merge outcome. The dialog can only
        // disable the row if the engine refuses the same combination the CLI
        // does (2.11.3: the dialog disables, it does not surface a usage dump).
        if self.squash && self.no_ff {
            return Err(PullOptionsError::ConflictingFlags);
        }
        // `--no-commit` with `--squash` is refused even though git accepts it. Measured
        // in `.tmp/pulladv-agent/out.log` (P4): the result is byte-identical to
        // `--squash` alone and leaves **no `MERGE_HEAD`** — so, unlike every other
        // `--no-commit` outcome, there is nothing to Continue and nothing to Abort. The
        // flag's whole safety premise is that the repository lands in the "still
        // merging" state the conflict banner and the merge node already offer to finish
        // or discard (2.10.2); squash voids that premise and would strand the user in a
        // staged tree the app shows as ordinary and can only unwind with a raw reset.
        // git does not refuse the pair, so this refusal is the product's, not a relay of
        // a usage error — the one place the promise 「提交前先看一眼」 can be kept honest
        // is by not offering the combination that breaks it.
        if self.squash && self.no_commit {
            return Err(PullOptionsError::ConflictingFlags);
        }
        // `--ff-only` + `--no-commit` is refused for the same structural reason: the first
        // flag forbids the very commit the second one withholds. Measured in the same probe
        // (P3, P5b), the pair can never reach the withheld state — on an ff-able branch git
        // fast-forwards and moves HEAD anyway (a fast-forward creates no merge commit, so
        // there is nothing to stop before), and on a divergent one it exits 128 with
        // `fatal: Not possible to fast-forward, aborting.` A ticked box on either leg is a
        // box that did nothing, so the dialog must not offer the pair and the engine must
        // not accept it.
        if self.ff_only && self.no_commit {
            return Err(PullOptionsError::ConflictingFlags);
        }
        // Neither ff flag + `--no-commit` stays allowed even though P3 measured the same
        // nothing-happens outcome on an ff-able branch. The difference is knowability:
        // `--ff-only` *demands* a fast-forward, so the withheld state is provably
        // unreachable and the box could never do anything; plain `--ff` only fast-forwards
        // when the inbound change happens to be linear, which no option set can know in
        // advance (2.11.3: the dialog disables what it can prove dead, not what it merely
        // hopes for). Refusing here would forbid the flag for every divergent pull, which
        // is the only case it exists for. What the run did is reported from the outcome,
        // so an ff-able branch says 「已更新」 and shows no merge banner — the box is
        // inert in a way the user can verify, rather than confidently wrong.
        if self.strategy != PullStrategy::Merge && (self.ff_only || self.no_ff || self.squash) {
            return Err(PullOptionsError::FlagsNotApplicable);
        }
        // `--no-commit` means "do not create the *merge* commit". Neither other
        // strategy makes a merge commit to withhold — rebase replays commits and Reset
        // moves a pointer — and the refusal is not cosmetic: measured on git
        // 2.56.0.windows.2 (`.tmp/pulladv-agent/out.log` P6/P6b, both flag orders),
        // `pull --rebase --no-commit` exits **0 and silently ignores the flag**,
        // completing the rebase anyway. Forwarding it would hand the user a ticked
        // 「提交前先看一眼」 box that git threw away, so the run would report a review
        // opportunity that never existed. Refusing here is the only place the promise
        // can be kept (2.11.3: the dialog disables, it does not surface a silently
        // ignored box).
        if self.strategy != PullStrategy::Merge && self.no_commit {
            return Err(PullOptionsError::FlagsNotApplicable);
        }
        // Hook skipping is **not** validated, and the reason is a difference from the
        // flags above rather than an oversight. `--ff-only` and `--no-commit` change the
        // outcome the user is told about, so silently dropping them would report a
        // result that never happened. The hooks answer does not: it changes which of the
        // repository's own checks run, not what the update does, and every strategy with a
        // hook surface receives it (`adapters::cli::CliSync::pull` splices the option
        // before the subcommand on both the merge and the rebase arm). The one strategy that
        // has no hook surface — `Reset`, which is `fetch` plus `reset --hard` and fires only
        // git's plumbing pair — is not refused either, and the reason is the cost side of the
        // same rule: an inert tick is not a misleading tick, and refusing the user's update
        // because a box did nothing costs them the update while informing them of nothing
        // they could not read off the strategy they just picked.
        // The one hook combination that *looks* like it deserves a refusal is
        // `--no-commit` + hook skipping, and it does not get one — for two independent
        // reasons, either of which is sufficient.
        //
        // The first is that the pair is not misleading, and the older, stronger claim that
        // it was *inert* has since been measured false and dropped. The reasoning on record
        // used to be that a withheld merge creates no commit, so the suppressed hooks have
        // nothing to guard and the adapter simply drops the flag. That held for the commit
        // hooks and missed everything else: `pull --no-commit` on an ff-able branch does not
        // stop anywhere — it fast-forwards, moves HEAD and fires `post-merge`
        // (`.tmp/pulladv-agent/out.log` P3 for the fast-forward, `.tmp/pullhooks-1212/out4.log`
        // T1 for the hook, T2 for the option silencing it). On the divergent shape both legs
        // still fire nothing (T3 ≡ T4), so the drop was inert exactly where it was written
        // and wrong everywhere else. Keeping the combination expressible is now also the
        // *useful* rule rather than merely the safe one.
        //
        // The second is why a refusal could not be written at this layer even if it were
        // wanted. By the time an options set reaches `validate`, the router has already
        // turned `run_hooks == None` into the global `git.runHooks` answer (D27), so
        // `Some(false)` here does not mean "the user ticked 跳过 hooks in this dialog" —
        // it also means "this user has hooks switched off in settings", which is the
        // state of every user who set 2.11.2 「Git hooks 开关」 to off and the one case
        // 「提交前先检查」 exists to serve. A refusal would block their update over a
        // setting they never mentioned in this dialog and cannot see from it. Where an
        // engine truly cannot distinguish an explicit request from an ambient default, the
        // rule is to keep the request expressible — exactly the `no_ff` + `no_commit`
        // asymmetry above, decided on knowability rather than on what a probe happened to
        // measure once.
        Ok(())
    }
}

use std::collections::BTreeSet;

use crate::domain::ids::{Oid, RepoPath};

/// The `pull` argv for one options set, suppression included.
///
/// Lives here rather than in [`crate::adapters::cli`] for the reason the `clone` and restore
/// builders live in their domains: the order of these flags is a measured property (a `-c`
/// after the subcommand is rc 129; an unnamed strategy inherits the user's `pull.rebase`),
/// and a property that is measured has to be assertable without spawning git against a real
/// remote. The adapter supplies only what a domain cannot know — the remote/branch positionals
/// and their positional guard — by appending to what this returns.
///
/// `run_hooks` is the resolved answer, not the carried `Option`: resolution belongs to
/// [`crate::domain::hooks::HookPolicy::resolve`], which is the only place a three-state
/// request becomes a bool, and taking the option here would put a second resolver on the
/// network lane.
///
/// Returns an empty vector for [`PullStrategy::Reset`], which is not a `git pull` at all —
/// see the strategy's arm in [`crate::adapters::cli`]. A caller that treats an empty argv as
/// "run it" fails loudly instead of running a merge the user did not ask for.
pub fn pull_args(options: &PullOptions, run_hooks: bool) -> Vec<String> {
    if matches!(options.strategy, PullStrategy::Reset) {
        return Vec::new();
    }
    let mut args: Vec<String> = vec!["pull".to_string()];
    if matches!(options.strategy, PullStrategy::Rebase) {
        args.push("--rebase".to_string());
    } else {
        args.push(if options.ff_only {
            "--ff-only".to_string()
        } else if options.no_ff {
            "--no-ff".to_string()
        } else {
            "--ff".to_string()
        });
        if options.squash {
            args.push("--squash".to_string());
        }
        // `--no-commit` needs the strategy already decided: an undecided pull fetches and
        // then dies with `Need to specify how to reconcile divergent branches`
        // (`.tmp/pulladv-agent/out.log` P0), and this branch decides it. `validate` refused
        // the flag for the other strategies because git ignores it there.
        if options.no_commit {
            args.push("--no-commit".to_string());
        }
        // Last so it wins the reading of the flag list: `--squash` needs the merge engine and
        // this is the flag that guarantees it. `validate` already refused `--squash` together
        // with `--no-ff`, which git rejects as a usage error, so no emitted combination here
        // is invalid.
        args.push("--no-rebase".to_string());
    }
    if !run_hooks {
        // Spliced ahead of the verb, not pushed after it: `-c` is a git-level option, and
        // after the subcommand git answers rc 129 `unknown switch 'c'`
        // (`.tmp/pullhooks-1212/out.log` P8). The measurement behind *whether* it travels is
        // in [`crate::domain::hooks`]'s verb tables and in
        // `.tmp/pullhooks-1212/EVIDENCE.md`; the reason it is this spelling rather than
        // `--no-verify` is recorded on [`PullOptions::run_hooks`].
        args.splice(
            0..0,
            crate::domain::argv::DISABLE_HOOKS_OPTION
                .iter()
                .map(|s| s.to_string()),
        );
    }
    args
}

/// Ceiling on how many auto-merged paths travel with a pull/update result.
///
/// Same basis as [`crate::domain::checkout::MAX_BLOCKED_PATHS`], which this mirrors
/// rather than re-derives: the list exists to be *read* under a 「查看」 affordance
/// inside a corner notice, so a few dozen rows is already past the point where
/// scrolling beats acting on the count, and the cap bounds the payload one IPC frame
/// carries — a repository that merged 30 000 files must not turn a routine 「已自动
/// 合并 N 个文件」 toast into a megabyte-sized result. Above the cap `truncated`
/// stays honest and the full count still travels (D34, same rule as the blocked-path
/// and cleanup listings).
pub const MAX_AUTO_MERGED_PATHS: usize = 100;

/// What the merge engine actually merged (DESIGN.md 2.10.1 「无冲突 | 不弹窗；Toast
/// 「已自动合并 N 个文件」+ [查看]」 and 「部分冲突 | … 统计「自动合并 3，
/// 冲突 2」」).
///
/// `auto_merged` excludes conflicts by definition: DESIGN.md 2.10.1 states the two numbers as a
/// partition of the work the run did, so a file counted in both would make
/// 「自动合并 3，冲突 2」 describe five files touched by a run that touched four.
///
/// The paths are the files the 「查看」 affordance lists; the count is never inferred
/// from `paths.len()` because the list is capped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeTally {
    pub auto_merged: usize,
    pub auto_merged_paths: Vec<RepoPath>,
    pub truncated: bool,
}

impl MergeTally {
    /// The tally for a run that merged nothing: [`PullStrategy::Reset`], which moves a
    /// pointer, and `Already up to date`, which moves nothing.
    pub const NOTHING: MergeTally = MergeTally {
        auto_merged: 0,
        auto_merged_paths: Vec::new(),
        truncated: false,
    };
}

/// Everything [`merge_tally`] reads, named as fields because four of the six are the
/// same type and a transposed call would silently attribute the user's own staged work
/// to the merge — the one error this computation must not make.
pub struct MergeInputs<'a> {
    /// `GitWrite::staged_changes()` captured **before** the command was sent. This is
    /// what separates "the merge merged this" from "you had this staged already".
    pub staged_before: &'a BTreeSet<RepoPath>,
    /// `GitWrite::staged_changes()` after the run.
    pub staged_after: &'a [RepoPath],
    /// `GitRead::changed_files_between(before, after)` paths; ignored when HEAD did not
    /// move (there is then no pair, and the leg is measured to read empty anyway).
    pub commit_diff: &'a [RepoPath],
    /// HEAD before the run; `None` is an unborn repository.
    pub head_before: Option<Oid>,
    /// HEAD after the run.
    pub head_after: Option<Oid>,
    /// Paths git left unmerged, so they are counted as conflicts and not as merges.
    pub conflicts: &'a BTreeSet<RepoPath>,
    /// The strategy the run used. [`PullStrategy::Reset`] merges nothing and is answered
    /// with [`MergeTally::NOTHING`] before either read is consulted: its commit diff
    /// lists the local commit that was just discarded, which would otherwise be reported
    /// to the user as inbound work they never received.
    pub strategy: PullStrategy,
}

/// Which of the two available reads describe the merge, given how the run ended.
///
/// Two primitives exist and each is blind to what the other sees, measured on git
/// 2.56.0.windows.2 in `.tmp/pullprobe-1212/probe10.log`:
///
/// * **Commit → commit** is immune to the user's own uncommitted work — Z4 had
///   `my-staged.txt` staged before the run and the diff never mentioned it — and does
///   not double-count the user's own replayed commit (Z7's rebase reported only the two
///   inbound files, not the local commit carried on top of them).
/// * **Index → HEAD of the result** is the only read that sees anything when HEAD does
///   not move: the `--squash` leg (Z6) and every merge that stops on a conflict (Z3,
///   rc 1, `Automatic merge failed`) left the commit diff completely empty while the
///   merged files sat staged. That read *does* include work the user had already
///   staged (Z6 listed `my-staged.txt` beside the two inbound files), which is why the
///   caller captures the pre-run set and it is subtracted here.
///
/// The union — commit diff when HEAD moved, plus the index rows that were not already
/// staged, minus the conflicts — is correct on every leg without the caller deciding
/// which shape it is in, because on the legs the commit diff completes the index read
/// is empty (Z1, Z2, Z4, Z7, Z9) and on the legs the index read is required the commit
/// diff contributes nothing (Z3, Z6).
pub fn merge_tally(inputs: MergeInputs<'_>) -> MergeTally {
    if inputs.strategy == PullStrategy::Reset {
        return MergeTally::NOTHING;
    }
    let head_moved = match (inputs.head_before, inputs.head_after) {
        (Some(before), Some(after)) => before != after,
        // Unborn before or after: no commit pair exists, so only the index read speaks.
        _ => false,
    };
    let mut merged: BTreeSet<RepoPath> = BTreeSet::new();
    if head_moved {
        merged.extend(inputs.commit_diff.iter().cloned());
    }
    for path in inputs.staged_after {
        if !inputs.staged_before.contains(path) {
            merged.insert(path.clone());
        }
    }
    for path in inputs.conflicts {
        merged.remove(path);
    }

    let auto_merged = merged.len();
    let auto_merged_paths: Vec<_> = merged.into_iter().take(MAX_AUTO_MERGED_PATHS).collect();
    MergeTally {
        auto_merged,
        truncated: auto_merged > auto_merged_paths.len(),
        auto_merged_paths,
    }
}

/// The commits one inbound run brought in, kept as **the two endpoints of the range that
/// names them** (DESIGN.md 2.10.1 「更新后在 Log 顶部显示 incoming 摘要」, delivered under the
/// O4 ruling 「不做独立 Update Info 页签，复用 Log + incoming 标识」).
///
/// `base` is HEAD as it stood *before* the run and `tip` the commit the run integrated,
/// so `base..tip` is exactly "reachable now, unreachable before" — the two-dot range the
/// existing compare surface (`session.compare`) already pages, files included.
///
/// **Why a range rather than a list of ids.** The Log strip offers 「查看」, and a list
/// would have to answer "how many ids may travel?", for which no existing constant
/// transfers: [`MAX_AUTO_MERGED_PATHS`] and
/// [`crate::domain::checkout::MAX_BLOCKED_PATHS`] are bounded by *dialog legibility*
/// (420 px ÷ 28 px per row, DESIGN 5.2/5.3) and [`crate::app::MAX_LOG_PAGE`] by one
/// page's row count — none is a budget for "how many commits an update may bring in", so
/// picking one would be a magic number borrowed from an unrelated measurement. The range
/// needs no such number, and it is the *better* answer on its own merits: the 「查看」
/// affordance lands on the paged compare dialog, where every inbound commit is readable
/// and selectable, instead of on a truncated slice the user cannot act on. It also cannot
/// be reconstructed UI-side from `CommitDto::parents`, because the Log is paginated
/// (`LOG_ROW_BUDGET`): a commit inside the range may sit outside the loaded window, and
/// walking what is loaded would silently under-report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IncomingRange {
    pub base: Oid,
    pub tip: Oid,
}

impl IncomingRange {
    /// The range an update describes, or `None` when nothing can be claimed about it.
    ///
    /// Both endpoints must be known and distinct, and each absence means something
    /// different, which is why the caller passes the two readings separately rather than
    /// a pre-built option:
    ///
    /// * `base` is `None` for an **unborn** repository. `..tip` over an unborn HEAD is
    ///   not "the whole history" in git's own counting (`rev-list` on an unborn HEAD
    ///   resolves nothing), so a number there would be invented.
    /// * `tip` is `None` when the network lane could not say what it integrated — the
    ///   answer for a port that does not report it, and the honest difference from
    ///   "integrated zero commits" (D34: absence is not zero).
    /// * equal endpoints is 「Already up to date」: the range is empty, and an empty
    ///   summary line above the Log is noise that displaces the rows it qualifies.
    pub fn new(base: Option<Oid>, tip: Option<Oid>) -> Option<Self> {
        match (base, tip) {
            (Some(base), Some(tip)) if base != tip => Some(Self { base, tip }),
            _ => None,
        }
    }
}

/// One remote that failed during "fetch every remote", named so the UI can say
/// which account needs attention instead of showing one generic failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedRemote {
    pub remote: String,
    /// i18n key of *that remote's* failure (`fetch.auth_failed`, `fetch.failed`, …),
    /// carried as a key rather than text so the message stays localized.
    pub message_key: String,
}

/// Result of a fetch, distinguishing "everything worked" from "some remotes
/// failed" (2.11.1 "Fetch all").
///
/// `Partial` exists because a multi-remote fetch genuinely is a partial operation:
/// measured on git 2.56, a fetch of three remotes where one is unreachable still
/// updates the reachable remotes. Collapsing that into a success would hide a broken
/// or unauthorized account; collapsing it into a failure would hide that the
/// repository did move forward — and the second one is what the code did before this
/// type existed.
///
/// `Cancelled` is kept separate from `Partial` on purpose. A stopped loop has not
/// decided anything about the remotes it never contacted: they are neither healthy
/// nor broken, and folding them into `failed` would send the user to re-enter
/// credentials for an account that was never asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchOutcome {
    Fetched,
    Partial {
        fetched: usize,
        failed: Vec<FailedRemote>,
    },
    Cancelled {
        fetched: usize,
        failed: Vec<FailedRemote>,
        /// Remotes the loop never reached, in the order it would have tried them.
        remaining: Vec<String>,
    },
}

impl FetchOutcome {
    /// `true` when nothing failed and nothing was skipped.
    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Fetched)
    }

    pub fn failed(&self) -> &[FailedRemote] {
        match self {
            Self::Fetched => &[],
            Self::Partial { failed, .. } | Self::Cancelled { failed, .. } => failed,
        }
    }

    /// Remotes that were deliberately not contacted (only ever non-empty for
    /// [`Self::Cancelled`]).
    pub fn remaining(&self) -> &[String] {
        match self {
            Self::Cancelled { remaining, .. } => remaining,
            _ => &[],
        }
    }

    /// Message key for the summary line, chosen by *shape* rather than by the UI switching
    /// on the enum: the three cases differ only in which remotes need attention, and the
    /// names themselves come from [`crate::api`].
    ///
    /// `all_remotes` is what the caller *asked for*, not what happened. The success and
    /// cancelled sentences state a scope ("every remote was fetched", "the remotes below
    /// were never contacted"), and after `git fetch origin` on a five-remote repository
    /// both of them are unearned — the other four were never contacted and nothing was
    /// learned about them. The scope therefore has to come from the request, because the
    /// outcome of the one remote that was contacted cannot speak for the four that were
    /// not.
    ///
    /// Written as one match so the copy gate (`ui/scripts/check-i18n.mjs`, which collects
    /// `=> "key"` literals) can prove every returned key has copy in both locales.
    pub fn summary_key(&self, all_remotes: bool) -> &'static str {
        match (self, all_remotes) {
            (Self::Fetched, true) => "fetch.complete",
            (Self::Fetched, false) => "fetch.one_complete",
            (Self::Cancelled { .. }, true) => "fetch.cancelled",
            (Self::Cancelled { .. }, false) => "fetch.one_cancelled",
            // A single-remote fetch cannot come back `Partial`: one remote is fetched,
            // fails outright, or is interrupted, and those are the three shapes above. The
            // multi-remote sentence is the deliberate fallback for the impossible case —
            // inventing a second sentence would add copy describing a state that cannot
            // occur, which is worse than one slightly-odd sentence if a port ever misbehaves.
            (Self::Partial { .. }, _) => "fetch.partial",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_outcome_reports_the_remote_that_needs_attention() {
        let partial = FetchOutcome::Partial {
            fetched: 2,
            failed: vec![FailedRemote {
                remote: "work".to_string(),
                message_key: "fetch.auth_failed".to_string(),
            }],
        };
        assert!(!partial.is_complete());
        assert_eq!(partial.failed()[0].remote, "work");
        assert!(partial.remaining().is_empty());
        assert_eq!(partial.summary_key(true), "fetch.partial");
        // A single-remote fetch cannot produce this shape, so there is no single-remote
        // sentence for it; the multi-remote one is the deliberate fallback.
        assert_eq!(partial.summary_key(false), "fetch.partial");
    }

    #[test]
    fn a_cancelled_fetch_names_what_it_never_asked() {
        // The distinction the UI depends on: `failed` may be empty (nothing was broken,
        // the user just stopped it) while `remaining` says which accounts were not
        // contacted — so the login dialog is not offered for a remote that never spoke.
        let cancelled = FetchOutcome::Cancelled {
            fetched: 1,
            failed: Vec::new(),
            remaining: vec!["b".to_string(), "c".to_string()],
        };
        assert!(!cancelled.is_complete());
        assert!(cancelled.failed().is_empty());
        assert_eq!(cancelled.remaining(), ["b", "c"]);
        assert_eq!(cancelled.summary_key(true), "fetch.cancelled");
        // One remote, stopped mid-spawn: "some remotes were not contacted" would be a
        // statement about remotes this run never intended to touch.
        assert_eq!(cancelled.summary_key(false), "fetch.one_cancelled");

        let with_failure = FetchOutcome::Cancelled {
            fetched: 0,
            failed: vec![FailedRemote {
                remote: "a".to_string(),
                message_key: "fetch.failed".to_string(),
            }],
            remaining: vec!["b".to_string()],
        };
        assert_eq!(with_failure.failed().len(), 1);
        assert_eq!(with_failure.remaining(), ["b"]);
    }

    #[test]
    fn a_clean_fetch_has_nothing_to_report() {
        assert!(FetchOutcome::Fetched.is_complete());
        assert!(FetchOutcome::Fetched.failed().is_empty());
        assert!(FetchOutcome::Fetched.remaining().is_empty());
        assert_eq!(FetchOutcome::Fetched.summary_key(true), "fetch.complete");
        assert_eq!(
            FetchOutcome::Fetched.summary_key(false),
            "fetch.one_complete"
        );
    }

    #[test]
    fn merge_accepts_ff_flags() {
        assert!(PullOptions {
            strategy: PullStrategy::Merge,
            ff_only: true,
            ..Default::default()
        }
        .validate()
        .is_ok());
        assert!(PullOptions {
            strategy: PullStrategy::Merge,
            no_ff: true,
            ..Default::default()
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn ff_only_and_no_ff_conflict() {
        let options = PullOptions {
            ff_only: true,
            no_ff: true,
            ..Default::default()
        };
        assert_eq!(options.validate(), Err(PullOptionsError::ConflictingFlags));
    }

    #[test]
    fn withheld_commit_keeps_every_hook_answer_expressible() {
        assert!(PullOptions {
            no_commit: true,
            ..Default::default()
        }
        .validate()
        .is_ok());
        // The three hook states stay valid *as answers* even alongside `no_commit`, which the
        // adapter used to treat as a reason to drop the flag and no longer does (see the note
        // above: a `--no-commit` pull of a linear branch fast-forwards and fires
        // `post-merge`). Either way the combination stays expressible, and for the reason that
        // does not depend on the measurement: `Some(false)` cannot be read as "the user ticked
        // the box in this dialog" once the router has resolved the global `git.runHooks`
        // answer, so a refusal here would be a settings page blocking an update.
        for run_hooks in [None, Some(true), Some(false)] {
            assert!(PullOptions {
                no_commit: true,
                run_hooks,
                ..Default::default()
            }
            .validate()
            .is_ok());
        }
    }

    #[test]
    fn squash_and_no_commit_conflict() {
        // Refused by the product, not by git: `.tmp/pulladv-agent/out.log` P4 measured the
        // pair as byte-identical to `--squash` alone, with **no `MERGE_HEAD`**, so the
        // staged result has no Continue and no Abort. `--no-commit`'s promise is 「先看一眼
        // 再提交」, and a state that cannot be committed from inside the app does not keep
        // it — hence ConflictingFlags rather than FlagsNotApplicable: the flags are both
        // merge flags, they simply cancel each other's premise.
        let options = PullOptions {
            squash: true,
            no_commit: true,
            ..Default::default()
        };
        assert_eq!(options.validate(), Err(PullOptionsError::ConflictingFlags));
    }

    #[test]
    fn rebase_and_reset_reject_a_withheld_commit() {
        // Measured in the same probe (P6/P6b, both flag orders): git exits 0 and ignores
        // `--no-commit` under `--rebase`. So the refusal is what keeps the box honest —
        // forwarding it would report a review opportunity the run never created.
        for strategy in [PullStrategy::Rebase, PullStrategy::Reset] {
            let options = PullOptions {
                strategy,
                no_commit: true,
                ..Default::default()
            };
            assert_eq!(
                options.validate(),
                Err(PullOptionsError::FlagsNotApplicable)
            );
        }
    }

    #[test]
    fn hook_skipping_is_validated_on_no_strategy() {
        // The asymmetry this lane settled on, pinned so a future "tighten the validation"
        // pass cannot quietly turn a tick into a blocked update: a promise-changing flag is
        // refused above, the hooks answer is refused nowhere. It reaches the two arms with a
        // hook surface (`pull_args_carries_the_hooks_answer_before_the_subcommand`) and is
        // inert-but-harmless on `Reset`, whose leg fires only git's plumbing pair.
        for strategy in [
            PullStrategy::Merge,
            PullStrategy::Rebase,
            PullStrategy::Reset,
        ] {
            assert!(PullOptions {
                strategy,
                run_hooks: Some(false),
                ..Default::default()
            }
            .validate()
            .is_ok());
        }
    }

    /// The pull lane's argv, pinned where it is built.
    ///
    /// This is the contract the 2.11.2 switch actually depends on, and it had no test while
    /// the builder lived inside the adapter's spawn path: an assertion there would need a
    /// real remote, so the pull tests measured outcomes and refs instead and nothing checked
    /// *how* the answer was said. The same reason moved `clone` and 「取得此版本」 argv into
    /// their domain builders (`domain::clone::clone_args`, `domain::restore::restore_argv`)
    /// in earlier rounds — a flag order that is a measured safety property has to be
    /// assertable without a spawn.
    #[test]
    fn pull_args_carries_the_hooks_answer_before_the_subcommand() {
        // Off: the two-element option leads, and leads *before* the verb. Position is not
        // cosmetic — `.tmp/pullhooks-1212/out.log` P8 measured
        // `git pull --ff --no-rebase -c core.hooksPath=` dying with rc 129
        // `error: unknown switch 'c'`, because `-c` is a git-level option.
        for strategy in [PullStrategy::Merge, PullStrategy::Rebase] {
            let argv = pull_args(
                &PullOptions {
                    strategy,
                    ..Default::default()
                },
                false,
            );
            assert_eq!(&argv[..2], &["-c", "core.hooksPath="], "{strategy:?}");
            assert_eq!(argv[2], "pull", "{strategy:?}");
            assert_eq!(
                argv.iter()
                    .filter(|arg| arg.as_str() == "core.hooksPath=")
                    .count(),
                1,
                "one suppression per run, whatever else travelled into argv"
            );
        }
        // On: nothing is spliced, so the run reads as an ordinary pull.
        let argv = pull_args(&PullOptions::default(), true);
        assert_eq!(argv[0], "pull");
    }

    /// The two spellings of one switch must not meet again.
    ///
    /// The pull lane emitted `--no-verify` until `.tmp/pullhooks-1212/EVIDENCE.md` measured
    /// it answering a different question (it silences nothing on a fast-forward or a squash
    /// pull and leaves `post-merge` firing on a divergent one). Re-introducing it anywhere in
    /// this builder would put the merge button and the Update button back on opposite
    /// mechanisms, which is what the user experiences as 「我明明关了 hooks」.
    #[test]
    fn pull_args_never_emits_no_verify() {
        let shapes = [
            PullOptions::default(),
            PullOptions {
                strategy: PullStrategy::Rebase,
                ..Default::default()
            },
            PullOptions {
                strategy: PullStrategy::Reset,
                ..Default::default()
            },
            PullOptions {
                squash: true,
                ..Default::default()
            },
            PullOptions {
                no_commit: true,
                ..Default::default()
            },
            PullOptions {
                ff_only: true,
                ..Default::default()
            },
            PullOptions {
                no_ff: true,
                ..Default::default()
            },
        ];
        for options in shapes {
            options.validate().expect("a shape this test builds");
            for run_hooks in [true, false] {
                let argv = pull_args(&options, run_hooks);
                assert!(
                    !argv.iter().any(|arg| arg.contains("no-verify")),
                    "{options:?} emitted {argv:?}"
                );
            }
        }
    }

    /// The strategy the dialog answered with is the strategy that runs.
    ///
    /// A bare `git pull` inherits `pull.rebase` and `pull.ff` from the user's own config —
    /// measured in `.tmp/pull-strat/probe5.log`, all three ambient blocks: with
    /// `pull.rebase=true` a pull this module labelled "merge" actually rebased, with
    /// `pull.ff=only` it aborted with `fatal: Not possible to fast-forward, aborting.`, and
    /// with neither set on a divergent branch it failed outright with `Need to specify how to
    /// reconcile divergent branches`. So every merge arm names the fast-forward mode *and*
    /// says `--no-rebase`, and the rebase arm says `--rebase`.
    #[test]
    fn pull_args_names_the_strategy_so_ambient_config_cannot_change_it() {
        let merge = pull_args(&PullOptions::default(), true);
        assert!(merge.contains(&"--no-rebase".to_string()));
        assert!(merge.contains(&"--ff".to_string()));
        // Last so it wins the reading of the flag list: `--squash` needs the merge engine and
        // this is the flag that guarantees it.
        assert_eq!(merge.last().map(String::as_str), Some("--no-rebase"));
        for (options, expected) in [
            (
                PullOptions {
                    ff_only: true,
                    ..Default::default()
                },
                "--ff-only",
            ),
            (
                PullOptions {
                    no_ff: true,
                    ..Default::default()
                },
                "--no-ff",
            ),
        ] {
            let argv = pull_args(&options, true);
            assert!(argv.contains(&expected.to_string()), "{argv:?}");
            assert!(!argv.contains(&"--ff".to_string()), "{argv:?}");
        }
        let rebase = pull_args(
            &PullOptions {
                strategy: PullStrategy::Rebase,
                ..Default::default()
            },
            true,
        );
        assert!(rebase.contains(&"--rebase".to_string()));
        // The ff flags are merge-only and `validate` refuses them elsewhere, so nothing here
        // may leak one into the rebase arm.
        assert!(!rebase.iter().any(|arg| arg.starts_with("--ff")));
    }

    /// `Reset` builds no pull argv at all, and that absence is the documented exemption.
    ///
    /// The strategy is `fetch` plus `reset --hard`, which fires only `post-index-change` and
    /// `reference-transaction` — the plumbing pair `-c core.hooksPath=` does not reach
    /// (`domain::hooks::HOOK_EXEMPT_VERBS`). Returning nothing rather than an argv with a
    /// suppression in it keeps that reasoning in one place: an adapter that has to ask
    /// "does this strategy have a hook surface?" is an adapter that will get it wrong for the
    /// rebase arm the way the old `--no-verify` lane did.
    #[test]
    fn reset_strategy_has_no_pull_argv_to_build() {
        for run_hooks in [true, false] {
            assert!(pull_args(
                &PullOptions {
                    strategy: PullStrategy::Reset,
                    ..Default::default()
                },
                run_hooks,
            )
            .is_empty());
        }
    }

    #[test]
    fn squash_and_no_ff_conflict() {
        // Same error class as above, different reason: git itself refuses the pair
        // (`options '--squash' and '--no-ff.' cannot be used together`, measured
        // in `.tmp/pull-strat/probe5.log`), so the combination is unbuildable
        // rather than merely pointless.
        let options = PullOptions {
            squash: true,
            no_ff: true,
            ..Default::default()
        };
        assert_eq!(options.validate(), Err(PullOptionsError::ConflictingFlags));
        // `--squash` with `--ff-only` is *not* refused: measured in the same probe
        // (rc 128, `Not possible to fast-forward`) — a real outcome of a real
        // strategy, so the dialog keeps offering it.
        assert!(PullOptions {
            squash: true,
            ff_only: true,
            ..Default::default()
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn rebase_and_reset_reject_merge_only_flags() {
        for strategy in [PullStrategy::Rebase, PullStrategy::Reset] {
            let options = PullOptions {
                strategy,
                ff_only: true,
                ..Default::default()
            };
            assert_eq!(
                options.validate(),
                Err(PullOptionsError::FlagsNotApplicable)
            );
            assert!(PullOptions {
                strategy,
                ..Default::default()
            }
            .validate()
            .is_ok());
        }
    }

    fn path(name: &str) -> RepoPath {
        RepoPath::from_git_output(name)
    }

    fn paths(names: &[&str]) -> Vec<RepoPath> {
        names.iter().map(|n| path(n)).collect()
    }

    fn set(names: &[&str]) -> BTreeSet<RepoPath> {
        names.iter().map(|n| path(n)).collect()
    }

    /// Distinct Oids standing in for the two HEAD readings; the domain function only
    /// ever compares them, so the values carry no meaning.
    fn oid(byte: u8) -> Oid {
        Oid::from_bytes([byte; crate::domain::ids::OID_LEN])
    }

    /// One probe10 leg, with the readings that leg printed. `head` is `None` for the
    /// legs where HEAD did not move, which is also how the unborn repository reads.
    struct Leg {
        head: Option<(u8, u8)>,
        commit_diff: Vec<RepoPath>,
        staged_after: Vec<RepoPath>,
        staged_before: BTreeSet<RepoPath>,
        conflicts: BTreeSet<RepoPath>,
    }

    impl Leg {
        fn tally(&self, strategy: PullStrategy) -> MergeTally {
            merge_tally(MergeInputs {
                staged_before: &self.staged_before,
                staged_after: &self.staged_after,
                commit_diff: &self.commit_diff,
                head_before: self.head.map(|(b, _)| oid(b)),
                head_after: self.head.map(|(_, a)| oid(a)),
                conflicts: &self.conflicts,
                strategy,
            })
        }

        /// Z1/Z2/Z4/Z7/Z9 shape: HEAD moved and the result index is clean.
        fn head_moved(commit_diff: &[&str]) -> Leg {
            Leg {
                head: Some((1, 2)),
                commit_diff: paths(commit_diff),
                staged_after: Vec::new(),
                staged_before: BTreeSet::new(),
                conflicts: BTreeSet::new(),
            }
        }
    }

    #[test]
    fn a_fast_forward_counts_the_inbound_files_and_nothing_else() {
        // probe10 Z1: `A inbound-1.txt | A inbound-2.txt`, empty index read.
        let tally = Leg::head_moved(&["inbound-1.txt", "inbound-2.txt"]).tally(PullStrategy::Merge);
        assert_eq!(tally.auto_merged, 2);
        assert_eq!(
            tally.auto_merged_paths,
            paths(&["inbound-1.txt", "inbound-2.txt"])
        );
        assert!(!tally.truncated);
    }

    #[test]
    fn a_rebase_does_not_count_the_users_own_replayed_commit() {
        // probe10 Z7: the run carried our commit on top of two inbound files, and the
        // commit→commit diff named only those two. Had the count come from `git log
        // before..after` instead, the user would be told their own commit arrived.
        let tally =
            Leg::head_moved(&["inbound-1.txt", "inbound-2.txt"]).tally(PullStrategy::Rebase);
        assert_eq!(tally.auto_merged, 2);
    }

    #[test]
    fn already_up_to_date_counts_zero() {
        // probe10 Z9: both reads empty even though HEAD "moved" to itself.
        let leg = Leg {
            head: Some((3, 3)),
            ..Leg::head_moved(&[])
        };
        assert_eq!(leg.tally(PullStrategy::Merge), MergeTally::NOTHING);
    }

    #[test]
    fn a_merge_that_stops_on_a_conflict_counts_the_merged_files_minus_it() {
        // probe10 Z3 (rc 1, `Automatic merge failed`): commit diff completely empty,
        // index read `U c.txt | A inbound-1 | A inbound-2`. :388 wants 「自动合并 2，
        // 冲突 1」, which needs the index read *and* the conflict exclusion — neither
        // primitive alone produces it.
        let leg = Leg {
            head: Some((4, 4)),
            commit_diff: paths(&["would-only-appear-if-head-moved.txt"]),
            staged_after: paths(&["c.txt", "inbound-1.txt", "inbound-2.txt"]),
            staged_before: BTreeSet::new(),
            conflicts: set(&["c.txt"]),
        };
        let tally = leg.tally(PullStrategy::Merge);
        assert_eq!(tally.auto_merged, 2);
        assert_eq!(
            tally.auto_merged_paths,
            paths(&["inbound-1.txt", "inbound-2.txt"])
        );
    }

    #[test]
    fn a_conflicted_file_is_never_also_counted_as_merged() {
        // The :388 partition, stated on its own: a path the commit diff reports *and*
        // git left unmerged is a conflict, not a merge.
        let leg = Leg {
            head: Some((5, 6)),
            commit_diff: paths(&["a.txt", "b.txt"]),
            staged_after: Vec::new(),
            staged_before: BTreeSet::new(),
            conflicts: set(&["b.txt"]),
        };
        let tally = leg.tally(PullStrategy::Merge);
        assert_eq!(tally.auto_merged, 1);
        assert_eq!(tally.auto_merged_paths, paths(&["a.txt"]));
    }

    #[test]
    fn work_the_user_had_already_staged_is_not_inbound() {
        // probe10 Z6 (`--squash`): HEAD unmoved, index read
        // `A inbound-1 | A inbound-2 | A my-staged.txt`. Without the pre-run capture the
        // toast would claim a file the user wrote themselves.
        let leg = Leg {
            head: Some((7, 7)),
            commit_diff: Vec::new(),
            staged_after: paths(&["inbound-1.txt", "inbound-2.txt", "my-staged.txt"]),
            staged_before: set(&["my-staged.txt"]),
            conflicts: BTreeSet::new(),
        };
        let tally = leg.tally(PullStrategy::Merge);
        assert_eq!(tally.auto_merged, 2);
        assert_eq!(
            tally.auto_merged_paths,
            paths(&["inbound-1.txt", "inbound-2.txt"])
        );
    }

    #[test]
    fn a_clean_ff_with_staged_local_work_still_reads_the_commit_diff() {
        // probe10 Z4: HEAD moved, commit diff holds the two inbound files, and the index
        // read holds only the user's `my-staged.txt`. Both arms must contribute: taking
        // the index read alone would report 0 for a real update.
        let leg = Leg {
            head: Some((8, 9)),
            commit_diff: paths(&["inbound-1.txt", "inbound-2.txt"]),
            staged_after: paths(&["my-staged.txt"]),
            staged_before: set(&["my-staged.txt"]),
            conflicts: BTreeSet::new(),
        };
        assert_eq!(leg.tally(PullStrategy::Merge).auto_merged, 2);
    }

    #[test]
    fn reset_reports_no_merges_even_though_its_diff_is_full() {
        // probe10 Z8: `reset --hard origin/main` left a diff of
        // `M c.txt | A inbound-1 | A inbound-2` where `c.txt` was the *discarded* local
        // edit. Counting it would tell the user the update brought them a file they had
        // just lost.
        let leg = Leg {
            head: Some((10, 11)),
            commit_diff: paths(&["c.txt", "inbound-1.txt", "inbound-2.txt"]),
            staged_after: Vec::new(),
            staged_before: BTreeSet::new(),
            conflicts: BTreeSet::new(),
        };
        assert_eq!(leg.tally(PullStrategy::Reset), MergeTally::NOTHING);
        // Same repository state under the strategies that do merge still counts.
        assert_eq!(leg.tally(PullStrategy::Merge).auto_merged, 3);
    }

    #[test]
    fn an_unborn_head_falls_back_to_the_index_read() {
        // No commit pair exists, so the `Some/Some` arm must not silently disable both
        // legs: a pull into a repository whose first commit arrived with the update is
        // still an update.
        let leg = Leg {
            head: None,
            commit_diff: Vec::new(),
            staged_after: paths(&["inbound-1.txt"]),
            staged_before: BTreeSet::new(),
            conflicts: BTreeSet::new(),
        };
        assert_eq!(leg.tally(PullStrategy::Merge).auto_merged, 1);
    }

    #[test]
    fn the_path_list_is_capped_but_the_count_is_not() {
        // D34: the 「查看」 list is bounded, the number in the headline is not.
        let many: Vec<String> = (0..MAX_AUTO_MERGED_PATHS + 7)
            .map(|i| format!("dir/file-{i:05}.txt"))
            .collect();
        let names: Vec<&str> = many.iter().map(|s| s.as_str()).collect();
        let tally = Leg::head_moved(&names).tally(PullStrategy::Merge);
        assert_eq!(tally.auto_merged, MAX_AUTO_MERGED_PATHS + 7);
        assert_eq!(tally.auto_merged_paths.len(), MAX_AUTO_MERGED_PATHS);
        assert!(tally.truncated);
    }

    #[test]
    fn a_run_at_exactly_the_cap_is_not_reported_as_truncated() {
        let many: Vec<String> = (0..MAX_AUTO_MERGED_PATHS)
            .map(|i| format!("f-{i:05}.txt"))
            .collect();
        let names: Vec<&str> = many.iter().map(|s| s.as_str()).collect();
        let tally = Leg::head_moved(&names).tally(PullStrategy::Merge);
        assert_eq!(tally.auto_merged_paths.len(), tally.auto_merged);
        assert!(!tally.truncated);
    }

    #[test]
    fn duplicate_readings_count_a_file_once() {
        // The two reads overlap by construction on a run that both moved HEAD and left
        // files staged; the union is a set, so the same path in both is one file.
        let leg = Leg {
            head: Some((12, 13)),
            commit_diff: paths(&["a.txt", "b.txt"]),
            staged_after: paths(&["a.txt", "b.txt"]),
            staged_before: BTreeSet::new(),
            conflicts: BTreeSet::new(),
        };
        assert_eq!(leg.tally(PullStrategy::Merge).auto_merged, 2);
    }

    #[test]
    fn an_incoming_range_needs_both_endpoints() {
        // Each absence is a different sentence in the UI, but all three render no strip, so
        // they must all answer `None` from one place rather than each caller deciding.
        assert_eq!(
            IncomingRange::new(None, Some(oid(2))).map(|range| range.tip),
            None,
            "an unborn HEAD has no range to name"
        );
        assert_eq!(
            IncomingRange::new(Some(oid(1)), None).map(|range| range.base),
            None,
            "a lane that could not name its tip has not reported zero commits"
        );
        assert_eq!(IncomingRange::new(None, None), None);
    }

    #[test]
    fn an_already_up_to_date_run_describes_no_range() {
        // 「Already up to date」 moves nothing, so the endpoints are equal and a heading
        // above the Log would displace rows to say "nothing happened".
        assert_eq!(IncomingRange::new(Some(oid(7)), Some(oid(7))), None);
    }

    #[test]
    fn a_range_keeps_its_endpoints_the_way_it_was_handed_them() {
        // base/tip order is the range direction (`base..tip`), which is what the compare
        // dialog is handed; a swap would flip the summary into "commits you have that they
        // do not" — the outbound direction, counted wrong and shown in the wrong place.
        let range = IncomingRange::new(Some(oid(3)), Some(oid(9))).expect("distinct endpoints");
        assert_eq!(range.base, oid(3));
        assert_eq!(range.tip, oid(9));
    }
}
