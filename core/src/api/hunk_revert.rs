//! Wire types for 「还原此 Hunk」 (`RepoCommand::RevertHunks`, DESIGN.md D101).
//!
//! A leaf module beside [`crate::api::lfs`] for the same reason that one exists:
//! the command's arm, the outcome it answers with, and the copy for both change
//! together, and nothing else in `api` reads any of them.
//! [`crate::domain::hunk_revert`] stays std-only, so this is where its plan
//! becomes JSON.
//!
//! # What crosses and what does not
//!
//! The decision crosses whole; the *bytes* never do. `RevertPlan::bytes` is a
//! full file reconstruction that only the worktree write needs, and it is already
//! in the engine's hand at the moment of the write — shipping it would put a file
//! on IPC for the webview to throw away. That is the posture
//! [`crate::api::RestoreOutcomeDto`] takes for the same reason, and the opposite
//! of the explicit read commands, which exist *to* carry bytes.
//!
//! The two-stroke confirmation therefore costs one extra round trip rather than
//! one payload: the UI quotes the regions it got back, and the engine re-decides
//! the second call from live state. Same shape as `RestoreFromCommit`, and for the
//! same reason — the confirmation is of the *question* ("this hunk overlaps staged
//! work"), not of a frozen write, so a file that moved while the dialog was open
//! can still answer stale on the second call.
//!
//! # Why refusals are not repeated here
//!
//! The write lane's own failures (`edit.save.too_large`, `edit.save.not_file`,
//! `edit.save.stale`) arrive from [`crate::ports::GitWrite::save_worktree_file_body`]
//! as typed `GitError`s that already carry the honest sentence for each. This
//! module therefore has no refusal enum: a second vocabulary for the same three
//! facts is two vocabularies that drift, and the session maps them with the same
//! `api_error` every other write lane uses.

use crate::api::ApiError;
use crate::domain::hunk_revert::{HunkRevertDecision, LineRegion, RevertPlan};
use serde::{Deserialize, Serialize};

/// Ceiling on how many regions of one kind travel to the UI.
///
/// Same basis as [`crate::domain::checkout::MAX_BLOCKED_PATHS`], restated for the
/// unit this list holds: the confirmation dialog quotes one line range per row out
/// of a surface that is 420 px tall (DESIGN.md 5.3) with 28 px rows (DESIGN.md
/// 5.2), so about fifteen are legible at once, and 100 is already seven screens
/// past the point where reading the list beats acting on the count. The unit
/// differs, so the constant is its own rather than borrowed: a region is not a
/// path, and a change to how the blocked-path list renders must not silently
/// resize a dialog that quotes line ranges.
///
/// Above the cap a list's [`RevertRegionListDto::truncated`] stays honest — the true
/// count rides next to the shortened list in [`RevertRegionListDto::total`], exactly
/// as `CheckoutPlan::blocked_count` does beside the capped blocked-path list (D34).
/// The budget is per kind rather than shared, because the lists answer three
/// different questions and a shared one would let a file with many reverted hunks
/// silently drop the overlap that is the *reason* for the dialog.
pub const MAX_REVERT_REGIONS: usize = 100;

/// One HEAD-line range, in the `@@ -N,M @@` spelling the panel already shows.
///
/// A DTO rather than serde derives on [`LineRegion`] because `domain/**` owns no
/// wire dependency — the rule `domain::diff::FileDiff` follows (the hunks the
/// panel renders are domain values; their wire form is `FileDiffHunkDto`).
/// Keeping the header spelling instead of normalising to 0-based half-open spans
/// is what lets the dialog re-quote the numbers the user clicked; the arithmetic
/// stays behind [`LineRegion`]'s private `span()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RevertRegionDto {
    /// The hunk's own 1-based `left_start`; for a zero-count insertion, its
    /// 0-based insertion point, exactly as the hunk header spells it.
    pub start: u32,
    /// The hunk's `left_count`; `0` for a pure insertion.
    pub count: u32,
}

impl RevertRegionDto {
    fn new(region: &LineRegion) -> Self {
        Self {
            start: region.start,
            count: region.count,
        }
    }
}

/// One of the three region lists, capped, with the true count beside it.
///
/// A wrapper rather than three bare `Vec`s plus flags because the cap is per list and
/// the honesty is per list too: `truncated` without a `total` leaves the dialog unable
/// to say *how many* it did not show, which is the number the user acts on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RevertRegionListDto {
    /// The first [`MAX_REVERT_REGIONS`] ranges, sorted by start.
    pub regions: Vec<RevertRegionDto>,
    /// How many the engine found, before the cap.
    pub total: u32,
    /// `true` when `total` exceeds [`MAX_REVERT_REGIONS`]. Derived at the cap site
    /// rather than left to the UI to recompute from the two numbers above: an
    /// off-by-one in a webview comparison is exactly how a truncation gets hidden.
    pub truncated: bool,
}

impl RevertRegionListDto {
    /// Sorts, then cuts. Which regions survive has to be a function of the ranges
    /// themselves rather than of the order the engine walked the diff, or the same
    /// file shows a different dialog on every refresh — the reason
    /// [`crate::domain::checkout::CheckoutPlan::cap`] sorts before it cuts too.
    fn cap(regions: &[LineRegion]) -> Self {
        let total = regions.len() as u32;
        let truncated = regions.len() > MAX_REVERT_REGIONS;
        let mut list: Vec<RevertRegionDto> = regions.iter().map(RevertRegionDto::new).collect();
        list.sort_unstable_by_key(|region| (region.start, region.count));
        list.truncate(MAX_REVERT_REGIONS);
        Self {
            regions: list,
            total,
            truncated,
        }
    }
}

/// The region facts both the question and the result line quote.
///
/// One struct for both arms rather than two near-identical ones: the confirmed
/// second call repeats the same warning in its result line ("staged work in these
/// ranges still stands"), and a second copy of the field list is a copy that can
/// gain a field the other forgot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RevertRegionsDto {
    /// HEAD-side regions being reverted (the selected hunks), sorted.
    pub revert_regions: RevertRegionListDto,
    /// HEAD-side regions where the index already differs from HEAD — the whole
    /// list, so "you also have staged work in this file" is sayable even when it
    /// sits outside the reverted hunks.
    pub staged_regions: RevertRegionListDto,
    /// The subset of `staged_regions` that overlaps a reverted region: the reason
    /// the engine asked. Computed in `domain` (see
    /// [`crate::domain::hunk_revert::RevertPlan::overlapping_staged`]) rather than
    /// re-derived here, so the touching-insertion rule cannot be implemented twice.
    pub overlapping_staged: RevertRegionListDto,
    /// Every hunk was selected, so the file was rewritten to HEAD verbatim. Still
    /// not the rollback lane: the index was never touched (D95 ④).
    pub full_revert: bool,
}

impl RevertRegionsDto {
    fn new(plan: &RevertPlan) -> Self {
        Self {
            revert_regions: RevertRegionListDto::cap(&plan.revert_regions),
            staged_regions: RevertRegionListDto::cap(&plan.staged_regions),
            overlapping_staged: RevertRegionListDto::cap(&plan.overlapping_staged),
            full_revert: plan.full_revert,
        }
    }
}

/// The answer to one 「还原此 Hunk」 request.
///
/// Tagged so the webview's `switch` is exhaustive at compile time — the reason
/// [`crate::api::RestoreOutcomeDto`] is an enum rather than a struct with optional
/// fields: a struct lets a refusal and a plan be present at once, and knowing
/// which of the two to show is the dialog's entire job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum RevertOutcomeDto {
    /// No hunk was selected. The row is disabled in this state, so reaching the
    /// answer means a keyboard path lost the selection under the request; the
    /// engine answers rather than guessing, because "revert nothing" reinterpreted
    /// as "revert everything" is the destructive direction a fallback takes.
    EmptySelection,
    /// A state where the write must not run whatever the user answers. One reason
    /// key and one path (unlike restore's list): a hunk revert is always per-file,
    /// so there is no group to name. The key is the domain's own
    /// [`crate::domain::hunk_revert::RevertRefusal::message_key`], carried as data
    /// because it is one of eight and the webview has no reason to re-derive it —
    /// the sentence behind it is the staging lanes' only where that copy holds for
    /// this lane, which `message_key`'s doc lists arm by arm.
    Refused { reason_key: String, path: String },
    /// A clicked hunk index is outside the recomputed `diff(HEAD, worktree)`.
    /// Both numbers ride along because the panel has to name which of its own rows
    /// the engine could not find.
    Stale { requested: u32, present: u32 },
    /// The file's content token no longer matches the token of the read the panel
    /// drew its hunks from. Its own arm rather than a flavour of
    /// [`Self::Stale`], and checked before it upstream: the indices may be
    /// perfectly in range while addressing different text, so the only honest
    /// repair is a refresh, not a re-selection.
    StaleView,
    /// The write would produce the bytes that are already there. Reported, never
    /// folded into success — a green toast here would teach the user that the row
    /// works on hunks it does not.
    ChangedNothing,
    /// Nothing was written; the request needs the user's answer first. Unlike
    /// restore's `NeedsConfirmation`, nothing is listed as *at risk*, because
    /// nothing is at risk: the probe measured the staged half surviving in the
    /// index (`.tmp/m99-hunkrevert/out.log`, `staged_survives=1 1`). The regions
    /// say what will disagree with the index, which is the whole of what is being
    /// agreed to.
    NeedsConfirmation(RevertRegionsDto),
    /// The write ran, and only then. `reverted_hunks` is the engine's plan count,
    /// not a re-verification read: the session lock covers the whole lane, and a
    /// post-write status pass would measure git a second time and could disagree
    /// with what was actually executed.
    Done {
        reverted_hunks: u32,
        regions: RevertRegionsDto,
    },
}

impl RevertOutcomeDto {
    /// Every arm except the one that is not an answer yet.
    ///
    /// `Write` maps to `None` deliberately: the session has the bytes and has not
    /// renamed them into place yet, so an outcome claiming `done` at this point
    /// would be the false claim this DTO exists to prevent. The session builds
    /// [`Self::Done`] itself after the write succeeds, from the plan it already
    /// holds — re-deriving it from a second `assess` would re-measure git and
    /// could describe a different write than the one that ran (the same
    /// reasoning as [`crate::api::RestoreOutcomeDto::from_plan`]).
    ///
    /// The self-announcing arms carry no key field on purpose: their sentences are
    /// minted once in [`HunkRevertDecision::message_key`], and a second key on the
    /// wire would be a second source of truth for the same arm.
    pub(crate) fn from_decision(decision: &HunkRevertDecision, path: &str) -> Option<Self> {
        Some(match decision {
            HunkRevertDecision::EmptySelection => Self::EmptySelection,
            HunkRevertDecision::Refused { refusal } => Self::Refused {
                reason_key: refusal.message_key().to_string(),
                path: path.to_string(),
            },
            HunkRevertDecision::Stale { requested, present } => Self::Stale {
                requested: *requested as u32,
                present: *present as u32,
            },
            HunkRevertDecision::StaleView => Self::StaleView,
            HunkRevertDecision::ChangedNothing => Self::ChangedNothing,
            HunkRevertDecision::NeedsConfirmation(plan) => {
                Self::NeedsConfirmation(RevertRegionsDto::new(plan))
            }
            HunkRevertDecision::Write(_) => return None,
        })
    }

    /// The answer after a write that ran. `pub(crate)` for the reason stated on
    /// [`Self::from_decision`]: only the lane that performed the rename may say
    /// the file was reverted.
    pub(crate) fn done(plan: &RevertPlan) -> Self {
        Self::Done {
            // The plan's hunk count is the selection the caller handed `assess`
            // (the domain refuses any out-of-range index before building a plan),
            // so the result line can count hunks without a second diff.
            reverted_hunks: plan.revert_regions.len() as u32,
            regions: RevertRegionsDto::new(plan),
        }
    }

    /// The engine copy key for the arms that announce themselves; `None` for the
    /// two that speak through their payload (the confirmation dialog has its own UI
    /// copy, and `Done` has a result line). Kept here rather than at each call site
    /// so a toast cannot name an arm the engine did not send.
    ///
    /// These four constants duplicate
    /// [`crate::domain::hunk_revert::HunkRevertDecision::message_key`] by value rather
    /// than by call, because the DTO is what the session holds when it builds the
    /// error and the toast: threading the domain decision back through the wrapper
    /// just to ask a question the decision already answered would keep two live values
    /// per request for no added truth. The duplication is therefore pinned by
    /// `every_announcing_arm_quotes_the_domains_key`, which is what makes it a copy
    /// rather than a second source of truth.
    pub fn message_key(&self) -> Option<&'static str> {
        match self {
            Self::EmptySelection => Some("revert.empty_selection"),
            // The refusal's sentence is in its payload, and `Refused` is the one
            // arm whose key is data rather than a constant.
            Self::Refused { .. } => None,
            Self::Stale { .. } => Some("revert.stale_hunk"),
            Self::StaleView => Some("revert.stale_view"),
            Self::ChangedNothing => Some("revert.changed_nothing"),
            Self::NeedsConfirmation(_) | Self::Done { .. } => None,
        }
    }

    /// `Err` for the arms that are failures rather than outcomes, `Ok(())` for the
    /// rest. The session uses it to decide whether to emit a snapshot: a refusal
    /// changed nothing, and re-emitting a snapshot for it would refresh every pane
    /// for no reason (the posture the staging lanes take too — they emit after a
    /// write, not after a refusal).
    ///
    /// The key comes from [`Self::message_key`] rather than a second literal per arm:
    /// a toast and an error frame that name different sentences for one arm is the
    /// exact drift this method used to carry inside itself. The Ok/Err split is
    /// deliberately *not* "has a key" — [`Self::ChangedNothing`] announces itself and
    /// is still not a failure, which is the one way this method could quietly turn an
    /// honest "nothing changed" answer into a red toast.
    pub fn as_result(&self, path: &str) -> Result<(), ApiError> {
        match self {
            // Not an error: the engine ran the whole lane and answered truthfully that
            // the file already holds those bytes. Surfacing it as a failure would be
            // the same misreport as calling it a success — and the two payload arms are
            // answers too, which is why they are listed rather than caught by a `_`.
            Self::ChangedNothing | Self::NeedsConfirmation(_) | Self::Done { .. } => Ok(()),
            // `Refused` carries its key as data rather than as a constant in
            // `message_key`, which answers `None` for that arm precisely so a toast
            // cannot invent a sentence for a state the engine named itself.
            Self::Refused { reason_key, .. } => {
                Err(ApiError::new(reason_key.clone(), reason_key.clone())
                    .with_context(path.to_string()))
            }
            Self::Stale { requested, present } => {
                // Both numbers ride in the context because the panel has to name which
                // of its own rows the engine could not find; the sentence itself stays
                // number-free, as everywhere in this namespace.
                let key = self.announcing_key();
                Err(ApiError::new(key, key)
                    .with_context(format!("{path}: hunk {requested}, {present} present")))
            }
            Self::EmptySelection => {
                let key = self.announcing_key();
                Err(ApiError::new(key, key))
            }
            Self::StaleView => {
                let key = self.announcing_key();
                Err(ApiError::new(key, key).with_context(path.to_string()))
            }
        }
    }

    /// The key for the three arms that are failures and carry no key of their own.
    /// Unreachable for any other arm, so no caller can pair it with one and get a
    /// panic at runtime instead of a compile error.
    fn announcing_key(&self) -> &'static str {
        self.message_key()
            .expect("only EmptySelection, Stale and StaleView reach this")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::hunk_revert::RevertRefusal;

    fn regions(count: usize, start_at: u32) -> Vec<LineRegion> {
        (0..count)
            .map(|index| LineRegion {
                start: start_at + index as u32,
                count: 1,
            })
            .collect()
    }

    /// The same ranges, walked in the opposite order — what the diff engine would
    /// hand over if it ever changed the order it scans hunks in.
    fn regions_desc(count: usize, start_at: u32) -> Vec<LineRegion> {
        (0..count)
            .rev()
            .map(|index| LineRegion {
                start: start_at + index as u32,
                count: 1,
            })
            .collect()
    }

    fn plan(staged: usize, overlapping: usize) -> RevertPlan {
        RevertPlan {
            bytes: vec![b'a', b'\n'],
            revert_regions: regions(1, 1),
            staged_regions: regions(staged, 1),
            overlapping_staged: regions(overlapping, 1),
            full_revert: false,
        }
    }

    #[test]
    fn region_cap_sorts_before_it_cuts_so_the_survivors_do_not_depend_on_order() {
        // Two inputs holding the identical set of ranges, fed in opposite orders,
        // must produce the identical capped list. `take()` then sort would fail
        // here: it keeps whichever MAX rows the engine reached first.
        let asc = RevertRegionListDto::cap(&regions(MAX_REVERT_REGIONS + 7, 1));
        let desc = RevertRegionListDto::cap(&regions_desc(MAX_REVERT_REGIONS + 7, 1));
        assert_eq!(
            asc.regions, desc.regions,
            "the same ranges show the same dialog"
        );
        assert_eq!(asc.regions.len(), MAX_REVERT_REGIONS);
        assert_eq!(asc.total, (MAX_REVERT_REGIONS + 7) as u32);
        assert!(asc.truncated, "past the cap the UI must say so");
        assert!(asc
            .regions
            .windows(2)
            .all(|pair| pair[0].start <= pair[1].start));
        let exact = RevertRegionListDto::cap(&regions(MAX_REVERT_REGIONS, 1));
        assert_eq!(exact.regions.len(), MAX_REVERT_REGIONS);
        assert!(
            !exact.truncated,
            "at the cap nothing was cut, so the tail must not claim it was"
        );
    }

    #[test]
    fn each_list_keeps_its_own_count_and_flag() {
        // A cut overlap list must not hide behind a false flag: the per-list `total`
        // is what the dialog quotes, and one shared flag over three lists lets the
        // reason for the dialog be the one thing that silently disappears (D34).
        let payload = RevertRegionsDto::new(&plan(MAX_REVERT_REGIONS + 3, 1));
        assert!(payload.staged_regions.truncated);
        assert_eq!(payload.staged_regions.regions.len(), MAX_REVERT_REGIONS);
        assert_eq!(
            payload.staged_regions.total,
            (MAX_REVERT_REGIONS + 3) as u32
        );
        assert!(!payload.overlapping_staged.truncated);
        assert_eq!(payload.overlapping_staged.regions.len(), 1);
        assert!(!payload.revert_regions.truncated);
    }

    #[test]
    fn a_write_carries_no_outcome_until_the_session_has_written() {
        // `from_decision` answers `None` for `Write` by contract: an outcome that
        // claims `done` before the atomic rename ran is a false claim, and the
        // constructor refuses rather than inventing a placeholder the session might
        // forget to overwrite.
        assert!(
            RevertOutcomeDto::from_decision(&HunkRevertDecision::Write(plan(0, 0)), "a.txt")
                .is_none()
        );
        let ask = HunkRevertDecision::NeedsConfirmation(plan(1, 1));
        match RevertOutcomeDto::from_decision(&ask, "a.txt") {
            Some(RevertOutcomeDto::NeedsConfirmation(payload)) => {
                assert_eq!(payload.overlapping_staged.regions.len(), 1);
                assert!(!payload.overlapping_staged.truncated);
            }
            other => panic!("a confirm decision must carry its regions, got {other:?}"),
        }
    }

    #[test]
    fn every_announcing_arm_quotes_the_domains_key() {
        // The constants in `message_key` are a copy of the domain's table, not a
        // second table: this walks each decision through `from_decision` and compares
        // the two answers, so a key edited on one side fails here rather than showing
        // up as a toast that disagrees with the error frame.
        for decision in [
            HunkRevertDecision::EmptySelection,
            HunkRevertDecision::Stale {
                requested: 3,
                present: 1,
            },
            HunkRevertDecision::StaleView,
            HunkRevertDecision::ChangedNothing,
        ] {
            let dto = RevertOutcomeDto::from_decision(&decision, "a.txt")
                .expect("announcing arms all answer");
            assert_eq!(
                dto.message_key(),
                decision.message_key(),
                "the wire must quote the sentence the engine chose"
            );
            // `as_result` may not reuse the key for a different arm either, so the
            // error it mints is checked against the same table. `ChangedNothing` is
            // excluded because it announces itself without being a failure.
            match dto.as_result("a.txt") {
                Err(error) => assert_eq!(error.code, decision.message_key().expect("key")),
                Ok(()) => assert_eq!(
                    decision,
                    HunkRevertDecision::ChangedNothing,
                    "only changed_nothing answers ok among the announcing arms"
                ),
            }
        }
    }

    #[test]
    fn done_counts_the_plan_it_was_handed_and_refusals_keep_their_key() {
        let done = RevertOutcomeDto::done(&plan(2, 1));
        match done {
            RevertOutcomeDto::Done {
                reverted_hunks,
                regions,
            } => {
                assert_eq!(reverted_hunks, 1, "one hunk selected is one hunk reverted");
                assert_eq!(regions.staged_regions.regions.len(), 2);
                assert_eq!(regions.staged_regions.total, 2);
            }
            other => panic!("done must answer done, got {other:?}"),
        }
        // The dialog's `defaultValue` fallback prints the key, so a key rewritten on
        // the way through IPC is a visible regression rather than a silent one.
        let decision = HunkRevertDecision::Refused {
            refusal: RevertRefusal::Gitlink,
        };
        match RevertOutcomeDto::from_decision(&decision, "sub") {
            Some(RevertOutcomeDto::Refused { reason_key, path }) => {
                assert_eq!(reason_key, "revert.gitlink");
                assert_eq!(path, "sub");
                // The refusal's sentence is data, not a constant on the arm.
                assert_eq!(
                    RevertOutcomeDto::Refused { reason_key, path }.message_key(),
                    None
                );
            }
            other => panic!("refusal must survive, got {other:?}"),
        }
    }

    #[test]
    fn only_the_self_announcing_arms_become_errors() {
        // A snapshot is emitted after a write, not after a refusal; and
        // `changed_nothing` is neither — it is a truthful answer that happens to
        // have written nothing.
        assert!(RevertOutcomeDto::ChangedNothing.as_result("a.txt").is_ok());
        assert!(RevertOutcomeDto::EmptySelection.as_result("a.txt").is_err());
        let stale = RevertOutcomeDto::Stale {
            requested: 4,
            present: 2,
        };
        let error = stale.as_result("a.txt").expect_err("stale is a refusal");
        assert_eq!(error.code, "revert.stale_hunk");
        assert!(error
            .context
            .as_deref()
            .is_some_and(|c| c.contains("hunk 4")));
    }
}
