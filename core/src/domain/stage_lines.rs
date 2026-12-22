//! The single hunk-walk both staging directions share (TASK-line-unstage §3.1).
//!
//! `stage_lines` (2.9.1, adopt = New: the selected lines come *from* the working
//! tree into the index) and `unstage_lines` (adopt = Old: the selected lines are
//! removed *back to* HEAD inside the index) are the same projection viewed from
//! opposite sides of one diff. A second copy of the walk would be a second
//! chance to drift — the pre-lane code carried the byte-level tail-newline rule
//! inline in `session.rs` where it was one copy-paste away from a silent
//! content bug — so the walk, the stale-selection validation and the trailing
//! newline all live here, once, std-only (DESIGN.md 4.7).
//!
//! Deviation from the task book's suggested signature: it takes/returns
//! `Vec<String>`, but §3.1 also demands the byte-level tail rule
//! (`old_bytes.is_empty()` has its own branch) move in here, and that rule is
//! only observable on bytes. Taking the same `&[u8]` pair the caller already
//! loaded and returning the final blob bytes keeps `split_lines`, the join and
//! the tail in one implementation instead of three callers agreeing on them.

use crate::domain::diff::{join_projected, split_lines, FileDiff, LineStatus};
use std::collections::BTreeSet;

/// Which side of the diff the *selected* lines adopt. Unselected changed lines
/// and the rest of the file follow the opposite side, which is what makes a
/// partial selection a partial write instead of an all-or-nothing apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdoptSide {
    /// Stage: selected lines move to the new side (working tree / index).
    New,
    /// Unstage: selected lines move back to the old side (HEAD).
    Old,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionError {
    /// Nothing was selected. Callers gate on this earlier; the variant exists
    /// so the projection cannot be talked into rewriting a file unchanged by
    /// the request when a future caller forgets its own guard.
    Empty,
    /// A requested line number did not land on a changed line of the
    /// recomputed diff (TASK §1.4): the content moved since the caller rendered
    /// it, so applying the selection would write lines the user never picked.
    /// `requested` is how many numbers were sent, `resolved` how many landed;
    /// the message text asks the user to refresh and reselect.
    Stale { requested: usize, resolved: usize },
}

/// Rebuild the target blob from `old_bytes` by adopting, for each selected line,
/// the `adopt` side of `diff` (computed from the same byte pair), and the
/// opposite side for every unselected changed line.
///
/// `selected_old` addresses left-side (HEAD/index) line numbers of Removed
/// lines; `selected_new` addresses right-side (worktree/index) numbers of Added
/// lines — the same two-sided key space the UI's `${side}:${line}` selection
/// and `StageLineDto` carry. Every requested number must land on a changed line
/// of this exact diff or the whole call fails [`ProjectionError::Stale`]; a
/// silently-ignored stale line would let a drifted selection write content the
/// user did not choose (TASK §1.4 reverses the old contract here deliberately).
pub fn project_index(
    old_bytes: &[u8],
    new_bytes: &[u8],
    diff: &FileDiff,
    selected_old: &BTreeSet<u32>,
    selected_new: &BTreeSet<u32>,
    adopt: AdoptSide,
) -> Result<Vec<u8>, ProjectionError> {
    if selected_old.is_empty() && selected_new.is_empty() {
        return Err(ProjectionError::Empty);
    }
    let old_lines = split_lines(old_bytes);
    let mut desired: Vec<String> = Vec::new();
    // Whether the last projected line came from the new side; every push below
    // restates it, so the value after the walk describes the *tail*. See
    // `diff::join_projected` for why the terminator follows that line and
    // `hunk_grain`'s module doc for the measurement.
    let mut last_from_new = false;
    let mut consumed_old: BTreeSet<u32> = BTreeSet::new();
    let mut consumed_new: BTreeSet<u32> = BTreeSet::new();
    let mut old_cursor = 0usize;
    for hunk in &diff.hunks {
        // A pure-insertion hunk reports `left_start` as the line *after which*
        // it inserts (count 0); a counting hunk's `left_start` is the first
        // line itself, so the walk rewinds one. Measured shape of
        // `@@ -N,0 +M,K @@` headers in `.tmp/lu-probe/probe.log` §Q3a.
        let start = if hunk.left_count == 0 {
            hunk.left_start as usize
        } else {
            (hunk.left_start as usize).saturating_sub(1)
        };
        let start = start.min(old_lines.len());
        while old_cursor < start {
            desired.push(old_lines[old_cursor].clone());
            last_from_new = false;
            old_cursor += 1;
        }
        for line in &hunk.lines {
            match line.status {
                LineStatus::Context => {
                    if let Some(text) = old_lines.get(old_cursor) {
                        desired.push(text.clone());
                        last_from_new = false;
                    }
                    old_cursor += 1;
                }
                LineStatus::Removed => {
                    let selected = line
                        .left_line
                        .is_some_and(|number| selected_old.contains(&number));
                    if let Some(number) = line.left_line {
                        consumed_old.insert(number);
                    }
                    // Selected lines adopt `adopt`; unselected lines follow the
                    // other side (stage keeps an unselected removal's HEAD line,
                    // unstage keeps an unselected deletion of it).
                    let keep = if selected {
                        adopt == AdoptSide::Old
                    } else {
                        adopt == AdoptSide::New
                    };
                    if keep {
                        if let Some(text) = old_lines.get(old_cursor) {
                            desired.push(text.clone());
                            last_from_new = false;
                        }
                    }
                    old_cursor += 1;
                }
                LineStatus::Added => {
                    let selected = line
                        .right_line
                        .is_some_and(|number| selected_new.contains(&number));
                    if let Some(number) = line.right_line {
                        consumed_new.insert(number);
                    }
                    let push = if selected {
                        adopt == AdoptSide::New
                    } else {
                        adopt == AdoptSide::Old
                    };
                    if push {
                        desired.push(line.text.clone());
                        // An Added line has content on the new side only, so the
                        // terminator follows the new side whenever one is
                        // projected — including the unstage direction's fallback
                        // copy above. A hunk's unselected tail is shared text
                        // present on both sides, and two sides cannot disagree
                        // about that line's terminator: only a changed final
                        // line can, and that line is what the walk just resolved.
                        last_from_new = true;
                    }
                }
            }
        }
    }
    while old_cursor < old_lines.len() {
        desired.push(old_lines[old_cursor].clone());
        last_from_new = false;
        old_cursor += 1;
    }
    let requested = selected_old.len() + selected_new.len();
    let resolved = selected_old
        .iter()
        .filter(|n| consumed_old.contains(n))
        .count()
        + selected_new
            .iter()
            .filter(|n| consumed_new.contains(n))
            .count();
    if resolved != requested {
        return Err(ProjectionError::Stale {
            requested,
            resolved,
        });
    }
    // Byte-level finish shared with the hunk tier (`diff::join_projected`; the
    // measurement behind the rule is in `hunk_grain`'s module doc). The
    // terminator follows the side that supplied the last projected line, which is
    // the adopted side exactly when the selection reached the last line — a
    // selection that stops short leaves the tail as unselected context, and then
    // the projection ends on the side it did not move.
    Ok(join_projected(
        &desired,
        old_bytes,
        new_bytes,
        last_from_new,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diff::{WhitespaceStrategy, DEFAULT_CONTEXT};

    fn bytes(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }

    fn select(values: &[u32]) -> BTreeSet<u32> {
        values.iter().copied().collect()
    }

    fn diff(old: &[u8], new: &[u8]) -> FileDiff {
        FileDiff::compute(old, new, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT)
    }

    /// Stage direction, one Modified line: the row's pair is what the UI
    /// selects together (`splitChunkRuns` emits left-then-right per changed
    /// row), so both numbers go in and the row swaps atomically.
    #[test]
    fn stage_adopts_only_selected_new_lines() {
        let old = bytes("a\nb\nc\n");
        let new = bytes("a\nB\nc\n");
        let out = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[2]),
            &select(&[2]),
            AdoptSide::New,
        )
        .unwrap();
        assert_eq!(out, b"a\nB\nc\n");
    }

    /// Selecting only the Added line of a Modified row inserts it without
    /// staging the sibling removal — the pre-lane semantics, preserved: the
    /// unselected Removed line keeps the HEAD text (stage direction).
    #[test]
    fn stage_selected_added_keeps_unselected_removed() {
        let old = bytes("a\nb\nc\n");
        let new = bytes("a\nB\nc\n");
        let out = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &BTreeSet::new(),
            &select(&[2]),
            AdoptSide::New,
        )
        .unwrap();
        assert_eq!(out, b"a\nb\nB\nc\n");
    }

    /// Unstage direction over the same diff shape (H vs I): the selected Added
    /// line is dropped and the unselected Removed line stays removed, so a
    /// Modified line unstaged from the right yields HEAD-minus-that-line.
    #[test]
    fn unstage_drops_selected_added_and_keeps_other_index_content() {
        let head = bytes("a\nb\nc\n");
        let index = bytes("a\nB\nc\n");
        let out = project_index(
            &head,
            &index,
            &diff(&head, &index),
            &BTreeSet::new(),
            &select(&[2]),
            AdoptSide::Old,
        )
        .unwrap();
        assert_eq!(out, b"a\nc\n");
    }

    /// Unstaging the Removed side of a Modified line restores the HEAD line
    /// while the unselected Added side stays in the index (its opposite-number
    /// twin is untouched because only the left number was requested).
    #[test]
    fn unstage_restores_selected_removed_line() {
        let head = bytes("a\nb\nc\n");
        let index = bytes("a\nB\nc\n");
        let out = project_index(
            &head,
            &index,
            &diff(&head, &index),
            &select(&[2]),
            &BTreeSet::new(),
            AdoptSide::Old,
        )
        .unwrap();
        // Selected removal restores "b"; the Added "B" is unselected, so it
        // follows the adopted-old rule for selected and the other-side rule
        // for unselected: unselected Added keeps the index copy.
        assert_eq!(out, b"a\nb\nB\nc\n");
    }

    /// Selecting both sides of one Modified row returns exactly HEAD for that
    /// line — the §1.2 self-consistency case where I' == H.
    #[test]
    fn unstage_both_sides_of_modified_line_equals_head() {
        let head = bytes("a\nb\nc\n");
        let index = bytes("a\nB\nc\n");
        let out = project_index(
            &head,
            &index,
            &diff(&head, &index),
            &select(&[2]),
            &select(&[2]),
            AdoptSide::Old,
        )
        .unwrap();
        assert_eq!(out, head);
    }

    /// Full selection in either direction collapses to one whole side.
    #[test]
    fn full_selection_projects_the_adopted_side() {
        let old = bytes("x\ny\n");
        let new = bytes("p\nq\nr\n");
        let stage = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[1, 2]),
            &select(&[1, 2, 3]),
            AdoptSide::New,
        )
        .unwrap();
        assert_eq!(stage, new);
        let unstage = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[1, 2]),
            &select(&[1, 2, 3]),
            AdoptSide::Old,
        )
        .unwrap();
        assert_eq!(unstage, old);
    }

    /// An out-of-range number is not a changed line of this diff: stale, not
    /// silently dropped (the reversed §1.4 contract).
    #[test]
    fn out_of_range_selection_is_stale() {
        let old = bytes("a\nb\n");
        let new = bytes("a\nB\n");
        let error = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[9]),
            &BTreeSet::new(),
            AdoptSide::New,
        )
        .unwrap_err();
        assert_eq!(
            error,
            ProjectionError::Stale {
                requested: 1,
                resolved: 0
            }
        );
    }

    /// Half of a two-line hunk resolves, the drifted half does not — partial
    /// resolution must still fail loudly.
    #[test]
    fn partially_drifted_selection_is_stale() {
        let old = bytes("a\nb\nc\nd\n");
        let new = bytes("a\nB\nC\nd\n");
        let error = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[2, 3, 4]),
            &BTreeSet::new(),
            AdoptSide::New,
        )
        .unwrap_err();
        assert_eq!(
            error,
            ProjectionError::Stale {
                requested: 3,
                resolved: 2
            }
        );
    }

    /// A left-side number that lands in the hunk's *context* or in a pure
    /// insertion region never reaches a Removed line: still stale.
    #[test]
    fn selection_on_unchanged_line_is_stale() {
        let old = bytes("1\n2\n3\n4\n5\n6\n7\n8\n9\n");
        let new = bytes("1\n2\n3\n4\nX\n6\n7\n8\n9\n");
        let error = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[1]),
            &BTreeSet::new(),
            AdoptSide::New,
        )
        .unwrap_err();
        assert_eq!(
            error,
            ProjectionError::Stale {
                requested: 1,
                resolved: 0
            }
        );
    }

    #[test]
    fn empty_selection_is_rejected_before_any_walk() {
        let old = bytes("a\n");
        let new = bytes("b\n");
        assert_eq!(
            project_index(
                &old,
                &new,
                &diff(&old, &new),
                &BTreeSet::new(),
                &BTreeSet::new(),
                AdoptSide::New
            )
            .unwrap_err(),
            ProjectionError::Empty
        );
    }

    /// Empty diff + any selection = stale (the UI raced a refresh).
    #[test]
    fn selection_against_empty_diff_is_stale() {
        let same = bytes("a\n");
        let error = project_index(
            &same,
            &same,
            &diff(&same, &same),
            &select(&[1]),
            &BTreeSet::new(),
            AdoptSide::New,
        )
        .unwrap_err();
        assert_eq!(
            error,
            ProjectionError::Stale {
                requested: 1,
                resolved: 0
            }
        );
    }

    /// No-tail-newline files: the terminator follows the line the projection
    /// actually ended on (probe `.tmp/lu-probe/probe.log` §Q3a). Both selections
    /// below reach the final line, so "the adopted side" and "the side that
    /// supplied the last line" agree here — the partial case, where they split,
    /// is `partial_selection_short_of_the_tail_keeps_the_old_termination`.
    #[test]
    fn tail_newline_follows_adopted_side() {
        // Worktree loses the final newline and changes the line: staging the
        // full row must not resurrect the terminator.
        let old = bytes("a\nb\n");
        let new = bytes("a\nB");
        let staged = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[2]),
            &select(&[2]),
            AdoptSide::New,
        )
        .unwrap();
        assert_eq!(staged, b"a\nB");
        // Unstaging back onto a HEAD that has no terminator keeps it off.
        let head = bytes("a\nb");
        let index = bytes("a\nB\n");
        let unstaged = project_index(
            &head,
            &index,
            &diff(&head, &index),
            &select(&[2]),
            &select(&[2]),
            AdoptSide::Old,
        )
        .unwrap();
        assert_eq!(unstaged, head);
    }

    /// `l1..l{n}`, each line terminated unless `terminated` is false and it is the
    /// last one. `changed` lists 1-based line numbers whose text gains an `X`.
    fn body(n: usize, changed: &[usize], terminated: bool) -> String {
        let mut out = String::new();
        for i in 1..=n {
            if changed.contains(&i) {
                out.push('X');
            }
            out.push_str(&format!("l{i}"));
            if i < n || terminated {
                out.push('\n');
            }
        }
        out
    }

    /// A selection that stops short of the last line must not move the file's
    /// terminator, in either direction. This is where "the adopted side" and "the
    /// side that supplied the last line" disagree, so the two answers cannot both
    /// be right: a partial selection ends on unselected content, and only a
    /// *changed* final line can make the sides disagree about termination, so that
    /// line is by definition not what the user selected. Measured against real
    /// `git apply --cached` in `.tmp/m57-tail/tail-probe.log` (arms A-h0 / B-h0);
    /// the pre-fix rule dropped the terminator in the first case and fabricated one
    /// in the second, which is why this is a content test and not formatting.
    #[test]
    fn partial_selection_short_of_the_tail_keeps_the_old_termination() {
        // HEAD terminated; the worktree changes line 2 *and* rewrites the last
        // line without a terminator, giving two hunks 17 lines apart.
        let old = bytes(&body(20, &[], true));
        let new = bytes(&body(20, &[2, 20], false));
        assert_eq!(diff(&old, &new).hunks.len(), 2);
        // Select only the line-2 row: the projection ends on old-side context, so
        // the file stays terminated even though the worktree is not.
        let staged = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[2]),
            &select(&[2]),
            AdoptSide::New,
        )
        .unwrap();
        assert_eq!(staged, body(20, &[2], true).into_bytes());
        // Select the tail row too and the terminator follows the worktree, so the
        // rule is not "always HEAD's".
        let with_tail = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[2, 20]),
            &select(&[2, 20]),
            AdoptSide::New,
        )
        .unwrap();
        assert_eq!(with_tail, new);

        // Mirrored: HEAD has no terminator, the index's last line was rewritten
        // with one. Unstaging *only* the unrelated line-2 row leaves that staged
        // tail line in place, so the projection ends on index content and keeps
        // the index's terminator — the tail is reverted only when the selection
        // reverts the tail line.
        let head = bytes(&body(20, &[], false));
        let index = bytes(&body(20, &[2, 20], true));
        assert_eq!(diff(&head, &index).hunks.len(), 2);
        let unstaged = project_index(
            &head,
            &index,
            &diff(&head, &index),
            &select(&[2]),
            &select(&[2]),
            AdoptSide::Old,
        )
        .unwrap();
        assert_eq!(unstaged, body(20, &[20], true).into_bytes());
        // Revert the tail row itself and the terminator goes back with it, which
        // is the line-tier shape of the hunk tier's B-h0 arm.
        let tail_out = project_index(
            &head,
            &index,
            &diff(&head, &index),
            &select(&[20]),
            &select(&[20]),
            AdoptSide::Old,
        )
        .unwrap();
        assert_eq!(tail_out, body(20, &[2], false).into_bytes());
    }

    /// A fresh file (no old bytes) stages with the new side's termination — not
    /// because an empty old side synthesizes one, but because every projected line
    /// came from the new side, so that is the side the tail belongs to. The
    /// difference is visible on an unterminated fresh file, which must stay
    /// unterminated (`hunk_grain::added_file_carries_its_own_termination`).
    #[test]
    fn fresh_file_adopts_new_side_tail() {
        let old: Vec<u8> = Vec::new();
        let new = bytes("n1\nn2\n");
        let staged = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &BTreeSet::new(),
            &select(&[1, 2]),
            AdoptSide::New,
        )
        .unwrap();
        assert_eq!(staged, new);
    }

    /// Last-line hunks and multi-hunk gaps: untouched regions are copied from
    /// the old side in order, so the join cannot reorder or drop lines. The two
    /// changes sit 17 lines apart — beyond twice `DEFAULT_CONTEXT`, so they are
    /// genuinely separate hunks whose gap the cursor walk copies verbatim. The
    /// second change happens to drop the worktree's final newline, which makes
    /// this the case where the sides *disagree* about termination; the selection
    /// decides, not the side.
    #[test]
    fn multi_hunk_gap_content_is_preserved() {
        let old: Vec<u8> = (1..=20)
            .map(|n| format!("l{n}\n"))
            .collect::<String>()
            .into_bytes();
        let new: Vec<u8> = (1..=20)
            .map(|n| match n {
                2 => "CHANGED2\n".to_string(),
                20 => "CHANGED20".to_string(),
                _ => format!("l{n}\n"),
            })
            .collect::<String>()
            .into_bytes();
        let staged = project_index(
            &old,
            &new,
            &diff(&old, &new),
            &select(&[2]),
            &select(&[2]),
            AdoptSide::New,
        )
        .unwrap();
        // Full row 2 staged; the last row is unselected, so its HEAD line
        // survives (stage direction keeps unselected removals) and the final
        // line the walk emits is a HEAD line — which is what decides
        // termination, not the side named by `AdoptSide`. The worktree's
        // missing final newline therefore does NOT propagate: measured as arm
        // A-h0 in `.tmp/m57-tail/tail-probe.log` (base terminated, worktree
        // not, tail hunk not kept ⇒ `blob_tail_nl=yes`), and pinned by the
        // direct comparison in `partial_selection_short_of_the_tail_keeps_the_old_termination`.
        let expected: String = (1..=20)
            .map(|n| match n {
                2 => "CHANGED2".to_string(),
                _ => format!("l{n}"),
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        assert_eq!(staged, expected.into_bytes());
    }

    /// Two hunks separated by more than twice the context lines: the gap copy
    /// runs between them and a selection in the *second* hunk applies exactly
    /// there (left numbers are absolute, so the first hunk's geometry must not
    /// shift the second's).
    #[test]
    fn selection_in_later_hunk_keeps_absolute_line_numbers() {
        let old: Vec<u8> = (1..=10)
            .map(|n| format!("l{n}\n"))
            .collect::<String>()
            .into_bytes();
        let new: Vec<u8> = (1..=10)
            .map(|n| match n {
                1 => "X1\n".to_string(),
                9 => "X9\n".to_string(),
                _ => format!("l{n}\n"),
            })
            .collect::<String>()
            .into_bytes();
        let file_diff = diff(&old, &new);
        assert!(
            file_diff.hunks.len() >= 2,
            "fixture must produce separated hunks, got {}",
            file_diff.hunks.len()
        );
        let staged = project_index(
            &old,
            &new,
            &file_diff,
            &BTreeSet::new(),
            &select(&[9]),
            AdoptSide::New,
        )
        .unwrap();
        // Right line 9 adopted; its sibling Removed 9 unselected keeps the HEAD
        // line, and line 1's row is fully unselected, so only "X9" is inserted.
        let expected: String = (1..=10)
            .flat_map(|n| {
                if n == 9 {
                    vec![format!("l{n}"), "X9".to_string()]
                } else {
                    vec![format!("l{n}")]
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(staged, format!("{expected}\n").into_bytes());
    }
}
