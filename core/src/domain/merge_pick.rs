//! Mainline selection: what `-m` means when the commit is a merge.
//!
//! Cherry-pick and revert are both listed as available operations, and neither is defined
//! by git for a merge commit. The reason is not a missing flag — it is that a merge has no
//! single "the change it made". Its diff against parent 1 is one patch; against parent 2 a
//! different patch; there is no third answer that is "the merge itself". So the number has
//! to come from a person, and this module's job is to make sure it does.
//!
//! ## Measured behaviour (git 2.56.0.windows.2, `.tmp/cpmerge-probe/probe6.log`)
//!
//! Topology: `base ─┬─ side (adds b.txt) ─┐` / `└─ main (adds c.txt) ─ G1`. Picks land on
//! `target` (adds d.txt), so nothing is "already applied" and every case answers honestly.
//!
//! | Case | Result |
//! |---|---|
//! | `cherry-pick G1` | rc **128** `error: commit G1 is a merge but no -m option was given.` |
//! | `cherry-pick -m 1 G1` | rc 0, adds `b.txt` — the diff `G1` vs **parent 1** |
//! | `cherry-pick -m 2 G1` | rc 0, adds `c.txt` — the diff `G1` vs **parent 2** |
//! | `cherry-pick -m 3 G1` (two parents) | rc **128** `error: commit G1 does not have parent 3` |
//! | `cherry-pick -m 0 G1` | rc **129** `error: option `mainline` expects a number greater than zero` |
//! | `cherry-pick -m 1 <non-merge>` | rc 0 — `-m` is **accepted and ignored** |
//! | `cherry-pick -m 1 --no-commit G1` | rc 0, stages `b.txt`, no commit, no sequencer state |
//! | picking a merge that is already applied | rc **1** `The previous cherry-pick is now empty…`, sequencer **left parked** |
//! | `revert G1` | rc **128** `error: commit G1 is a merge but no -m option was given.` |
//! | `revert --no-edit -m 1 G1` | rc 0, deletes `b.txt`; git writes the parent SHA into the body |
//! | `revert --no-edit -m 2 G1` | rc 0, deletes `c.txt` |
//!
//! Three rows are load-bearing for the design:
//!
//! 1. **`-m` has no safe default.** `-m 1` and `-m 2` are both rc 0 and both "succeed";
//!    they differ only in which half of the merge survives. Choosing one silently would
//!    make the application responsible for a content decision it cannot derive. Hence
//!    [`Plan::decide`] never invents a number: an unresolved merge is
//!    [`Refusal::MergeNeedsChoice`], decided *before* the spawn.
//! 2. **`-m` on a non-merge is accepted and ignored**, so it cannot double as a probe for
//!    "is this a merge", and a caller must not assume the engine refused. Parent count is
//!    the only signal — and the wire already carries it (`CommitDto::parents`).
//! 3. **The already-applied case parks the sequencer** (rc 1, "use `--skip`"). That is a
//!    different shape from the mainline refusals, which all fail *before* any state is
//!    written; it is deliberately out of scope here and belongs to the existing
//!    conflict/sequencer handling.
//!
//! ## Why refusal is a plan state rather than parsed stderr
//!
//! git writes the refusal on stderr, so a classifier could map it to a key after the
//! fact. That ordering is wrong twice over. First, a spawn is the last cheap place to
//! fail: a multi-id request walks ids oldest-first
//! (`RepoSession::apply_history_op`, which is private and therefore named in prose), so a
//! refusal discovered after id #1 has landed leaves the user inside a parked sequence to
//! undo a mistake that was detectable before it started. Second, the refusal has to *ask a
//! question* (which parent?), and an error parsed out of stderr carries no parent list to
//! ask about. Asking before the spawn is what makes the answer actionable.
//!
//! ## Why no post-spawn classifier and no dialog-row builder live here anymore
//!
//! The measured refusals above remain git's live behavior for argv this module never
//! builds — pinned by exit code at `core/tests/mainline_post_spawn.rs`, so deleting the
//! stderr matcher never silenced the observation that motivated it. And no engine lane
//! can *receive* them: `revert_commit` and `cherry_pick` each read the parent count from
//! the object database and run [`Plan::decide`] before spawning (their refusal guards in
//! `adapters/git2.rs`), a commit's parentage is immutable per oid so the count cannot
//! change between reading and spawning, and a sequencer `--continue` inherits the
//! mainline of the parked pick rather than re-asking it (the same test file pins that
//! the parked pick keeps its mainline across `--continue`). A `classify_mainline_refusal`
//! stderr matcher and a `parent_options` dialog-row builder existed here with no
//! production caller and were deleted 2026-12-13 for exactly these reasons. Dialog rows
//! are built in the UI (`ui/src/components/log/mainlineChoice.ts` `parentRowsOf`),
//! because row text must live where the i18n gate can see it and the wire already
//! carries one id per row (`CommitDto::parents`). If a future feature adds an unguarded
//! `-m` spawn, the exit codes in that test file are the starting point for handling it —
//! but the honest fix is to pre-empt there the way these two lanes do.

/// The option that names the mainline parent, spelled exactly as git spells it.
///
/// A constant because it appears in argv construction and in the tests that pin argv
/// order; a typo here is a spawn git rejects with the rc 129 case in the table above.
pub const MAINLINE_OPTION: &str = "-m";

/// Which parent of a merge counts as "the line this change is measured against".
///
/// 1-based, because that is how git numbers parents and how the user counts them in a
/// dialog. Zero is unrepresentable by construction: the only way to build one is
/// [`Mainline::new`], which rejects it, so the measured `-m 0` failure is not reachable
/// from a value of this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mainline(usize);

impl Mainline {
    /// The first parent: for a normal `git merge feature` into `master`, the `master`
    /// side. Offered as the *preselected row in a dialog* — never as an assumed answer
    /// (module header, point 1).
    pub const FIRST: Mainline = Mainline(1);

    /// Validate against the commit's actual parent count.
    ///
    /// `parents` is the number the commit has, not the number the caller intends to send:
    /// an out-of-range mainline is git's rc 128 case, and refusing it here turns "the
    /// parent list changed while the dialog was open" (someone merged into the branch in
    /// the meantime) into one clear message instead of a spawn failure.
    pub fn new(index: usize, parents: usize) -> Result<Self, Refusal> {
        if index == 0 {
            return Err(Refusal::MainlineNotPositive);
        }
        if parents < 2 {
            // Not a merge: `-m` would be accepted and silently ignored, so accepting it
            // here would record a decision the operation does not actually make.
            return Err(Refusal::NotAMerge { parents });
        }
        if index > parents {
            return Err(Refusal::MainlineOutOfRange {
                requested: index,
                parents,
            });
        }
        Ok(Self(index))
    }

    /// 1-based index, the number that goes after `-m`.
    pub fn index(self) -> usize {
        self.0
    }
}

/// Why an operation cannot be planned.
///
/// The copy for every arm is operation-neutral ("this is a merge commit…"): the same
/// sentence is correct in a cherry-pick dialog and in a revert dialog, so the refusal
/// costs four bilingual keys rather than eight. The UI knows which menu it opened, so a
/// future need for operation-specific wording can add an arm without restructuring this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The commit is a merge and no mainline was chosen. The recoverable one: the UI asks
    /// which parent, then re-plans with the answer. `parents` is how many rows to show.
    MergeNeedsChoice { parents: usize },
    /// The commit has fewer than two parents, so a mainline is meaningless.
    NotAMerge { parents: usize },
    /// A mainline was chosen but the commit does not have that many parents.
    MainlineOutOfRange { requested: usize, parents: usize },
    /// Mainline numbering starts at 1 (git's `-m 0` is rc 129; see module header).
    MainlineNotPositive,
}

impl Refusal {
    /// Stable engine message key for this refusal.
    ///
    /// Every arm gets a key — including the two a correct UI should never trigger. They
    /// are reachable through a stale dialog or a hand-built request, and an arm with no
    /// message is how an unknown failure gets folded into a known optimistic one.
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::MergeNeedsChoice { .. } => "merge_pick.needs_choice",
            Self::NotAMerge { .. } => "merge_pick.not_a_merge",
            Self::MainlineOutOfRange { .. } => "merge_pick.mainline_out_of_range",
            Self::MainlineNotPositive => "merge_pick.mainline_not_positive",
        }
    }

    /// The wire shape of this refusal: `(code, message_key, context)`.
    ///
    /// The parent count rides in `context` rather than in a new DTO field, and that is
    /// what keeps the fix small: the log row the user clicked already carries
    /// `CommitDto.parents` (the graph and the revert scope read it today), so a UI that
    /// has to ask "which parent?" already has one id per row to render. `parents` is a
    /// count and never a path or remote, so it is safe under the rule that keeps
    /// repository-derived text out of `context` (4.10). The other two numbers are
    /// indexes the caller supplied, not repository content.
    ///
    /// Both codes are distinct from `E_CHERRY_PICK_FAILED` / `E_REVERT_FAILED` on
    /// purpose: those mean "git ran and failed", and their consumer offers
    /// continue/abort for a sequencer that does not exist here. Nothing was spawned.
    pub fn refusal_codes(&self) -> (&'static str, &'static str, String) {
        let (code, context) = match self {
            Self::MergeNeedsChoice { parents } => (
                crate::ports::E_MERGE_PICK_NEEDS_MAINLINE,
                parents.to_string(),
            ),
            Self::NotAMerge { parents } => {
                (crate::ports::E_MERGE_PICK_REFUSED, parents.to_string())
            }
            Self::MainlineOutOfRange { requested, parents } => (
                crate::ports::E_MERGE_PICK_REFUSED,
                format!("{requested}/{parents}"),
            ),
            Self::MainlineNotPositive => (crate::ports::E_MERGE_PICK_REFUSED, String::new()),
        };
        (code, self.message_key(), context)
    }

    /// The refusal as a [`GitError`], ready to return from a write lane.
    pub fn to_git_error(&self) -> crate::ports::GitError {
        let (code, message_key, context) = self.refusal_codes();
        let error = crate::ports::GitError::new(code, message_key);
        if context.is_empty() {
            error
        } else {
            error.with_context(context)
        }
    }
}

/// What to do about `-m`, decided before any spawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Not a merge: send the command exactly as before, with no `-m`.
    Plain,
    /// A merge with a resolved mainline: insert [`MAINLINE_OPTION`] and the index.
    WithMainline(Mainline),
    /// Do not spawn. [`Refusal`] carries why, and the parent count lets the UI ask.
    Refused(Refusal),
}

impl Plan {
    /// Decide for one commit.
    ///
    /// `mainline` is `None` when the user has not chosen — which is the same request the
    /// code sent before this module existed, and the reason for the module: that code sent
    /// it to git and surfaced git's rc 128 as a generic `cherry_pick.failed`.
    pub fn decide(parents: usize, mainline: Option<usize>) -> Self {
        match mainline {
            // A non-merge needs no validation: there is nothing to validate against.
            None if parents < 2 => Self::Plain,
            None => Self::Refused(Refusal::MergeNeedsChoice { parents }),
            Some(index) => match Mainline::new(index, parents) {
                Ok(mainline) => Self::WithMainline(mainline),
                Err(refusal) => Self::Refused(refusal),
            },
        }
    }

    /// `-m <n>` as argv fragments, empty when there is nothing to add.
    ///
    /// Returns fragments rather than mutating a caller's `Vec` so this module is the only
    /// place that knows the spelling; call sites splice them between the option flags and
    /// the commit id.
    pub fn mainline_argv(&self) -> Vec<String> {
        match self {
            Self::WithMainline(mainline) => {
                vec![MAINLINE_OPTION.to_string(), mainline.index().to_string()]
            }
            _ => Vec::new(),
        }
    }

    /// The refusal, if this plan is one. Lets a caller build the error without matching
    /// twice.
    pub fn refusal(&self) -> Option<&Refusal> {
        match self {
            Self::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_merge_is_planned_plain_exactly_as_before() {
        // The regression this guards: adding mainline handling must not change the argv of
        // the overwhelmingly common case.
        assert_eq!(Plan::decide(0, None), Plan::Plain);
        assert_eq!(Plan::decide(1, None), Plan::Plain);
        assert!(Plan::Plain.mainline_argv().is_empty());
        assert_eq!(Plan::Plain.refusal(), None);
    }

    #[test]
    fn a_merge_without_a_choice_is_refused_not_defaulted() {
        // Measured: `-m 1` and `-m 2` both exit 0 with different content, so any default
        // the engine picked would be a silent content decision.
        assert_eq!(
            Plan::decide(2, None),
            Plan::Refused(Refusal::MergeNeedsChoice { parents: 2 })
        );
        assert_eq!(
            Plan::decide(3, None),
            Plan::Refused(Refusal::MergeNeedsChoice { parents: 3 })
        );
        // The refusal must carry the row count, or the dialog cannot be built from it.
        assert_eq!(
            Plan::decide(3, None).refusal(),
            Some(&Refusal::MergeNeedsChoice { parents: 3 })
        );
    }

    #[test]
    fn a_chosen_mainline_produces_the_measured_argv() {
        // probe6.log B2: `-m 1` is literally these two fragments after the option flags.
        assert_eq!(
            Plan::decide(2, Some(1)).mainline_argv(),
            vec!["-m".to_string(), "1".to_string()]
        );
        // An octopus merge numbers parents past 2 (probe6.log T1).
        assert_eq!(
            Plan::decide(3, Some(3)).mainline_argv(),
            vec!["-m".to_string(), "3".to_string()]
        );
    }

    #[test]
    fn mainline_on_a_non_merge_is_refused_because_git_ignores_it() {
        // probe6.log B5: `-m 1` on a single-parent commit exits 0 and changes nothing.
        // Accepting it would let the engine believe it had recorded a decision.
        assert_eq!(
            Plan::decide(1, Some(1)),
            Plan::Refused(Refusal::NotAMerge { parents: 1 })
        );
        assert!(Plan::decide(1, Some(1)).mainline_argv().is_empty());
        // A root commit (no parents) is the same refusal, not a panic.
        assert_eq!(
            Plan::decide(0, Some(1)),
            Plan::Refused(Refusal::NotAMerge { parents: 0 })
        );
    }

    #[test]
    fn out_of_range_and_zero_are_refused_before_the_spawn() {
        // probe6.log B4 (rc 128) and B6 (rc 129): neither has to reach git.
        assert_eq!(
            Plan::decide(2, Some(3)),
            Plan::Refused(Refusal::MainlineOutOfRange {
                requested: 3,
                parents: 2
            })
        );
        assert_eq!(
            Plan::decide(2, Some(0)),
            Plan::Refused(Refusal::MainlineNotPositive)
        );
        assert!(Plan::decide(2, Some(0)).mainline_argv().is_empty());
    }

    #[test]
    fn a_stale_dialog_cannot_smuggle_an_out_of_range_mainline() {
        // The dialog was built while the merge had two parents; meanwhile the branch was
        // merged again, or a parent was rewritten. `Mainline::new` is the last gate.
        assert!(Mainline::new(3, 2).is_err());
        assert_eq!(Mainline::new(2, 2).map(Mainline::index), Ok(2));
        assert_eq!(Mainline::new(1, 2), Ok(Mainline::FIRST));
    }

    #[test]
    fn every_refusal_arm_has_a_distinct_message_key() {
        // check-i18n harvests these keys from Rust source: a missing bilingual pair ships
        // an untranslatable refusal, and a duplicated key hides one arm behind another's
        // copy.
        let keys = [
            Refusal::MergeNeedsChoice { parents: 2 }.message_key(),
            Refusal::NotAMerge { parents: 1 }.message_key(),
            Refusal::MainlineOutOfRange {
                requested: 3,
                parents: 2,
            }
            .message_key(),
            Refusal::MainlineNotPositive.message_key(),
        ];
        for (position, key) in keys.iter().enumerate() {
            assert!(
                !keys[..position].contains(key),
                "duplicate message key {key}"
            );
            // Engine keys are harvested by a regex whose first segment must start
            // lowercase; a camelCase key compiles, renders, and is invisible to the gate.
            let head = key.split('.').next().unwrap_or_default();
            assert!(
                head.chars()
                    .next()
                    .is_some_and(|first| first.is_ascii_lowercase()),
                "engine key must start lowercase: {key}"
            );
            assert!(key.contains('.'), "engine key must be namespaced: {key}");
        }
    }
}
