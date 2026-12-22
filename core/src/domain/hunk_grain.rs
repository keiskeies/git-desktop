//! Hunk-grain forward projection (TASK-hunk-grain §3.1).
//!
//! The hunk tier of 2.9.1 staging/unstaging is a content projection, not a
//! patch reversal. Both directions answer the same question — "what bytes must
//! the index hold so that exactly these hunks differ from HEAD?" — and the
//! answer is rebuilt from the two byte sides by walking the recomputed diff:
//!
//! - **stage**: base = HEAD blob, target = worktree bytes, keep = selected
//!   hunk indices → the desired index content.
//! - **unstage**: base = HEAD blob, target = index bytes, keep = the hunk
//!   indices the user did *not* select → the index keeps every staged hunk
//!   except the selected ones.
//!
//! Why this is not `git apply -R` (measured by the task lane in
//! `.tmp/m52-hunkgrain/out.log`, git 2.56.0.windows.2): a reverse-apply of the
//! original worktree-side patch fails the moment the pre-image has drifted
//! (`stale -R rc=1 err='error: patch failed: a.txt:22…'`), and `--3way` does
//! not rescue it. The forward walk reads both sides' *current* bytes and
//! recomputes the diff itself, so it cannot carry a stale pre-image at all.
//! Callers still render a whole-file patch (`domain::patch::file_patch`) for
//! the final index write — that patch's pre-image must be the content
//! `git apply --cached` will match against (the index, for unstaging), which
//! is a caller concern, not this function's.
//!
//! This is the hunk sibling of `domain::stage_lines` (line tier, same std-only
//! layering, same terminator primitive): one mechanism per grain, so the three
//! grains cannot drift apart line by line.
//!
//! ## The rules this function owns
//!
//! - **Tail newline: the terminator belongs to the side that supplied the last
//!   projected line** — implemented by [`crate::domain::diff::join_projected`],
//!   measured in `.tmp/m57-tail/tail-probe.log` (table quoted at the end of this
//!   doc). This replaces the rule the inline copy
//!   shipped — `new_ends_with_newline || old_is_empty` — which was wrong for
//!   every *partial* projection. That rule asked the target side even when the
//!   last line was a base line the user never touched, so it fabricated a
//!   terminator when the worktree had dropped one and dropped one when the
//!   worktree had added one. The fabrication is the worse half: two different
//!   selections then project the *same* bytes, meaning one of them silently
//!   swallowed a difference the user did not select.
//! - Insertion at line 0: a `@@ -N,0 +M,K @@` hunk reports `left_start` as the
//!   line *after which* it inserts, so the walk rewinds one only for counting
//!   hunks (`left_count != 0`); a zero-count hunk inserts at `left_start`
//!   itself. Same shape `stage_lines` documents from probe §Q3a.
//! - Empty projection: no terminator is synthesized when zero lines were
//!   projected, because `"a\n"` and `""` are different files. The rule that
//!   the inline copy used to *replace* this guard (`|| old_is_empty`) is what
//!   made a brand-new unterminated file gain a byte `git add` never stages —
//!   measured: `printf 'no tail' | git hash-object --stdin` equals the hash of
//!   the 7 literal bytes, not of 8.
//! - Deletion rule: this function only produces bytes. The *patch* header rule
//!   ("an emptied projection is a deletion only when the file is gone on the
//!   other side", `session.rs` `stage_hunks`/`unstage_lines` `new_exists`
//!   argument) stays at the call site because it is about the other side's
//!   existence, which is caller knowledge.
//!
//! ## What this layer cannot express: a terminator-only change
//!
//! `split_lines` normalizes line content, so two sides whose final line differs
//! *only* by its newline diff as equal — `FileDiff::compute` reports zero hunks
//! and there is no hunk index to select. That is a differ-level gap, not
//! something this function can paper over: adding a per-line "was terminator-less"
//! fact would ripple through the renderer, the patch writer and every hunk-index
//! consumer for a change the UI cannot even draw (no line differs on screen).
//!
//! The consequence that matters for correctness is that it cannot corrupt
//! anything: with zero hunks the projection either refuses as stale or projects
//! bytes equal to the base, and both caller lanes answer "the projection equals
//! what is already there" with a fresh snapshot instead of a patch. So selecting
//! the *other* hunks of such a file leaves the terminator alone — which is now the
//! *right* answer under this rule (the tail line was not adopted), whereas the
//! pre-fix rule silently overwrote it with the other side's. Pinned by
//! `terminator_only_change_projects_to_the_base_and_writes_nothing`, written to
//! fail loudly if the differ ever starts representing the change.
//!
//! The measured table behind the tail rule is `.tmp/m57-tail/tail-probe.log`
//! (real `git apply --cached` of single-hunk patches, git 2.56.0.windows.2);
//! [`crate::domain::diff::join_projected`] states the rule at the primitive.

use crate::domain::diff::{join_projected, split_lines, FileDiff, LineStatus, WhitespaceStrategy};
use std::collections::BTreeSet;

/// Why a projection refused to produce bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkProjection {
    /// The selection kept zero hunks, so the projection is `base` by
    /// definition and there is nothing to write. This is an *outcome*, not a
    /// silent no-op: callers must decide what "the request changed nothing"
    /// means (the stage lane answers with a fresh snapshot; the unstage lane
    /// treats an all-selected request as the whole-file case it already gates
    /// before projecting).
    Unchanged,
    /// A requested hunk index lies outside the freshly recomputed diff — the
    /// classic stale selection (TASK §3.2 reuses `stage.stale_selection` for
    /// it). `requested` is the offending index, `present` how many hunks the
    /// recomputed diff has. Never guessed, never clamped: hunk numbering is
    /// positional over the recomputed diff, and silently dropping a stale
    /// index would write an index the user did not ask for.
    Stale { requested: usize, present: usize },
}

/// Rebuild the content of one file from `base` after adopting only the hunks
/// at `keep` of `diff(base, target)` — the whole-file twin of
/// `stage_lines::project_index` (byte pair in, blob bytes out, same std-only
/// layering; the brief's sketch typed `context` as `u32`, this mirrors
/// `FileDiff::compute`'s `usize` instead so callers pass
/// `DEFAULT_CONTEXT` without a cast).
///
/// The diff is recomputed here with `WhitespaceStrategy::DoNotIgnore`: a
/// whitespace-tolerant diff would move content the user never selected, which
/// is why lenient strategies are never offered on an index write (TASK
/// ground-truth (d)). `keep` addresses hunks positionally, 0-based, in the
/// recomputed diff — indices out of range answer [`HunkProjection::Stale`],
/// an empty `keep` answers [`HunkProjection::Unchanged`].
pub fn project_hunks(
    base: &[u8],
    target: &[u8],
    keep: &BTreeSet<usize>,
    context: usize,
) -> Result<Vec<u8>, HunkProjection> {
    // Checked before the diff: "kept nothing" is a fact about the request, not
    // about the content, and it must answer `Unchanged` even when the two
    // sides are identical (empty diff, empty keep — both-sides-empty stays
    // reachable, TASK §3.1).
    if keep.is_empty() {
        return Err(HunkProjection::Unchanged);
    }
    let diff = FileDiff::compute(base, target, WhitespaceStrategy::DoNotIgnore, context);
    if let Some(&requested) = keep.iter().find(|index| **index >= diff.hunks.len()) {
        return Err(HunkProjection::Stale {
            requested,
            present: diff.hunks.len(),
        });
    }
    let old_lines = split_lines(base);
    let mut desired: Vec<String> = Vec::new();
    // Which side owns the file's terminator: the one the *last* projected line
    // came from. Every push below restates it, so the value at the end of the
    // walk is the answer for the tail rather than for the last hunk — a
    // projection that keeps an early hunk ends on base lines no matter which
    // hunks were kept. See the module doc for the measurement.
    let mut last_from_target = false;
    let mut old_cursor = 0usize;
    for (index, hunk) in diff.hunks.iter().enumerate() {
        let kept = keep.contains(&index);
        // Insertion-at-line-0 shape, see module doc (the inline copy at
        // `session.rs` 5193-5198; `stage_lines` documents the probe basis).
        let start = if hunk.left_count == 0 {
            hunk.left_start as usize
        } else {
            (hunk.left_start as usize).saturating_sub(1)
        };
        let start = start.min(old_lines.len());
        while old_cursor < start {
            desired.push(old_lines[old_cursor].clone());
            last_from_target = false;
            old_cursor += 1;
        }
        for line in &hunk.lines {
            match line.status {
                LineStatus::Context => {
                    if let Some(text) = old_lines.get(old_cursor) {
                        desired.push(text.clone());
                        last_from_target = false;
                    }
                    old_cursor += 1;
                }
                LineStatus::Removed => {
                    // A dropped line survives only when the hunk was not kept.
                    if !kept {
                        if let Some(text) = old_lines.get(old_cursor) {
                            desired.push(text.clone());
                            last_from_target = false;
                        }
                    }
                    old_cursor += 1;
                }
                LineStatus::Added => {
                    // A new line enters only when the hunk was kept — this is
                    // the byte-for-byte shape `stage_hunks` walked before this
                    // function existed (TASK §3.1 refactor equivalence).
                    if kept {
                        desired.push(line.text.clone());
                        last_from_target = true;
                    }
                }
            }
        }
    }
    while old_cursor < old_lines.len() {
        desired.push(old_lines[old_cursor].clone());
        last_from_target = false;
        old_cursor += 1;
    }
    Ok(join_projected(&desired, base, target, last_from_target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diff::DEFAULT_CONTEXT;

    /// The exact pair a caller recomputes internally — tests assert against
    /// the same hunk count the production walk sees.
    fn hunk_count(base: &[u8], target: &[u8]) -> usize {
        FileDiff::compute(
            base,
            target,
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        )
        .hunks
        .len()
    }

    fn keep(indices: &[usize]) -> BTreeSet<usize> {
        indices.iter().copied().collect()
    }

    fn project(
        base: impl AsRef<[u8]>,
        target: impl AsRef<[u8]>,
        kept: &[usize],
    ) -> Result<Vec<u8>, HunkProjection> {
        project_hunks(base.as_ref(), target.as_ref(), &keep(kept), DEFAULT_CONTEXT)
    }

    /// A body of `n` terminated lines `l1..ln`, so fixtures can state the
    /// spacing their assertions actually depend on.
    fn lines(n: usize) -> String {
        (1..=n).map(|n| format!("l{n}\n")).collect()
    }

    /// `lines(n)` with one changed line at 1-based `at`, optionally dropping the
    /// file's final newline.
    fn lines_changed(n: usize, changed: &[usize], terminated: bool) -> String {
        let mut out = String::new();
        for i in 1..=n {
            let label = if changed.contains(&i) {
                format!("X{i}")
            } else {
                format!("l{i}")
            };
            out.push_str(&label);
            if i < n || terminated {
                out.push('\n');
            }
        }
        out
    }

    #[test]
    fn keep_all_adopts_the_entire_target() {
        // Two hunks, changes seven lines apart — the smallest spacing that keeps
        // them separate (`group_hunks` merges blocks whose gap is `<= 2 *
        // DEFAULT_CONTEXT`, so six unchanged lines still merge).
        let base = lines(12);
        let target = lines_changed(12, &[2, 10], true);
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 2);
        let all: BTreeSet<usize> = (0..2).collect();
        let got = project_hunks(base.as_bytes(), target.as_bytes(), &all, DEFAULT_CONTEXT).unwrap();
        assert_eq!(got, target.as_bytes());
    }

    #[test]
    fn keep_none_is_the_unchanged_outcome_not_silent_content() {
        // The projection of "adopt nothing" is base by definition; the API
        // distinguishes that outcome instead of returning it as content, so a
        // stage-lane caller cannot mistake it for a write (TASK §3.1). The
        // caller-side contract maps it to base bytes; the unstage lane gates
        // the all-selected request before projecting.
        let got = project("a\nb\n", "a\nB\n", &[]);
        assert_eq!(got, Err(HunkProjection::Unchanged));
    }

    #[test]
    fn three_hunks_keep_the_middle_one_only() {
        // Changes at 2, 10 and 18 of 24 lines: each pair is seven lines apart, so
        // all three survive as hunks and the walk really crosses base content
        // between them. Keeping #1 adopts only the middle change.
        let base = lines(24);
        let target = lines_changed(24, &[2, 10, 18], true);
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 3);
        let got = project(base, target, &[1]).unwrap();
        assert_eq!(got, lines_changed(24, &[10], true).as_bytes());
    }

    #[test]
    fn changes_within_context_merge_into_one_indivisible_hunk() {
        // Six unchanged lines between two changes is *inside* the merge rule, so
        // the hunk tier cannot offer them separately — one hunk, all or nothing.
        // This is the fact the UI's 「按块暂存会把相邻改动一起带上」 hint exists for
        // (`diff.stageHunksPartial`), and the line tier is the escape hatch.
        let base = lines(10);
        let target = lines_changed(10, &[2, 9], true);
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 1);
        let got = project(&base, &target, &[0]).unwrap();
        assert_eq!(got, target.as_bytes());
    }

    #[test]
    fn zero_count_hunk_needs_an_empty_old_side_and_prepends_cleanly() {
        // A prepend into a non-empty file is *not* the `@@ -0,0 @@` shape here:
        // `group_hunks` clamps its trailing context to the file, so any non-empty
        // old side contributes context lines and `left_count` stays non-zero.
        let base = "a\nb\n";
        let target = "top\na\nb\n";
        let diff = FileDiff::compute(
            base.as_bytes(),
            target.as_bytes(),
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(diff.hunks[0].left_count, 2);
        assert_eq!(project(base, target, &[0]).unwrap(), target.as_bytes());
        // The shape the branch is written for is an added file: empty old side,
        // so `left_start` is the 0-based insertion point and the walk must not
        // rewind off the front of the file.
        let added = FileDiff::compute(
            b"",
            target.as_bytes(),
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        assert_eq!(added.hunks.len(), 1);
        assert_eq!(added.hunks[0].left_count, 0);
        assert_eq!(project("", target, &[0]).unwrap(), target.as_bytes());
    }

    #[test]
    fn empty_on_both_sides_stays_reachable() {
        // Identical empty sides: empty keep is Unchanged (fact about the
        // request), any index is stale (fact about the diff).
        assert_eq!(project("", "", &[]), Err(HunkProjection::Unchanged));
        assert_eq!(
            project("", "", &[0]),
            Err(HunkProjection::Stale {
                requested: 0,
                present: 0
            })
        );
        // A deletion down to empty from one kept hunk: the emptied projection
        // is reachable; the caller's patch header decides whether it is a
        // deletion (the rule that stays at the call site, module doc).
        let got = project("gone\n", "", &[0]).unwrap();
        assert_eq!(got, b"");
    }

    #[test]
    fn tail_adopts_the_target_only_when_the_target_supplied_the_last_line() {
        // Probe arms A-h1 and A-all (`.tmp/m57-tail/tail-probe.log`, git 2.56):
        // base terminated, worktree's last line changed *and* unterminated. The
        // kept hunk owns the tail, so the index loses the terminator — and the
        // pre-fix rule (`target.ends_with || base.is_empty`) agreed here, which is
        // why the case alone never caught it.
        let base = lines(14);
        let target = lines_changed(14, &[2, 14], false);
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 2);
        assert_eq!(
            project(base.as_str(), target.as_str(), &[1]).unwrap(),
            lines_changed(14, &[14], false).as_bytes()
        );
        assert_eq!(
            project(base.as_str(), target.as_str(), &[0, 1]).unwrap(),
            target.as_bytes()
        );
    }

    #[test]
    fn tail_follows_the_base_when_the_last_line_was_not_adopted() {
        // Probe arm A-h0: same pair, keep only the *early* hunk. The tail line is
        // untouched base content, so the index stays terminated even though the
        // worktree is not. This is the fabricated-vs-dropped half of the fix: the
        // pre-fix rule returned the unterminated bytes here, which made keep {0}
        // and keep {1} project the same content — i.e. one of the two selections
        // silently swallowed the final line's difference.
        let base = lines(14);
        let target = lines_changed(14, &[2, 14], false);
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 2);
        let got = project(base.as_str(), target.as_str(), &[0]).unwrap();
        assert_eq!(got, lines_changed(14, &[2], true).as_bytes());
        assert_ne!(
            got,
            project(base.as_str(), target.as_str(), &[1]).unwrap(),
            "two different selections must not project the same bytes"
        );
        // Probe arm B-h0, mirrored: base unterminated, worktree terminated, and
        // the kept hunk is the early one — the index keeps HEAD's lack of a
        // terminator. Pre-fix this pushed one byte that `git add` never stages.
        let base = lines(14).trim_end_matches('\n').to_string();
        let target = lines_changed(14, &[2, 14], true);
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 2);
        assert_eq!(
            project(base.as_str(), target.as_str(), &[0]).unwrap(),
            lines_changed(14, &[2], false).as_bytes()
        );
        // …and keeping the tail hunk does adopt the worktree's terminator, so the
        // rule is not "never terminate on an unterminated base".
        assert_eq!(
            project(base.as_str(), target.as_str(), &[0, 1]).unwrap(),
            target.as_bytes()
        );
    }

    #[test]
    fn added_file_carries_its_own_termination() {
        // Probe arms E-empty-wF / E-empty-wT: `git add` of an unterminated new
        // file stages 7 bytes, not 8 (`printf 'no tail' | git hash-object
        // --stdin` = `2a5f69ba73ef08f6161a0d0a40980cebc47a3b1e`). The old
        // `base.is_empty()` arm synthesized a terminator git never records.
        assert_eq!(project("", "new\nlines\n", &[0]).unwrap(), b"new\nlines\n");
        assert_eq!(project("", "no tail", &[0]).unwrap(), b"no tail");
        // One blank line is a file of one empty line, terminated — the byte-vs-
        // line guard in `join_projected` again.
        assert_eq!(project("", "\n", &[0]).unwrap(), b"\n");
        assert_eq!(
            project("", "", &[0]),
            Err(HunkProjection::Stale {
                requested: 0,
                present: 0
            })
        );
    }

    #[test]
    fn terminator_only_change_projects_to_the_base_and_writes_nothing() {
        // Registered limitation: `split_lines` normalizes the terminator away, so
        // a final line that differs *only* by its newline is not a diff at all
        // (see the module doc's "What this layer cannot express"). The honest
        // consequence today is a no-op — the projection equals the base, so both
        // caller lanes answer with a fresh snapshot instead of a patch. Pinned so
        // a future change to the differ cannot turn this into silent corruption:
        // if this test starts failing because the sides now differ, that is the
        // moment the terminator becomes representable and the gate must be added.
        let base = lines(14);
        let target = base.trim_end_matches('\n').to_string();
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 0);
        assert_eq!(
            project(base.as_str(), target.as_str(), &[0]),
            Err(HunkProjection::Stale {
                requested: 0,
                present: 0
            })
        );
        // And with an unrelated change kept, the tail stays HEAD's.
        let target = lines_changed(14, &[2], false);
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 1);
        assert_eq!(
            project(base.as_str(), target.as_str(), &[0]).unwrap(),
            lines_changed(14, &[2], true).as_bytes()
        );
    }

    #[test]
    fn out_of_range_index_is_stale_not_a_panic() {
        let base = "a\nb\nc\n";
        let target = "a\nB\nc\n";
        assert_eq!(hunk_count(base.as_bytes(), target.as_bytes()), 1);
        // BTreeSet iteration order makes the lowest offender the reported one.
        assert_eq!(
            project(base, target, &[1]),
            Err(HunkProjection::Stale {
                requested: 1,
                present: 1
            })
        );
        assert_eq!(
            project(base, target, &[7]),
            Err(HunkProjection::Stale {
                requested: 7,
                present: 1
            })
        );
        // Mixed valid + stale stays stale: a stale selection is never
        // silently reduced to its valid part (TASK §3.2). Ten unchanged lines
        // between the changes so the fixture really has two hunks.
        assert_eq!(
            project(lines(16), lines_changed(16, &[1, 12], true), &[0, 5]),
            Err(HunkProjection::Stale {
                requested: 5,
                present: 2
            })
        );
    }

    #[test]
    fn stage_two_hunks_then_unstage_one_round_trips_through_the_projection() {
        // TASK §3.2's required round trip at the projection level: stage the
        // whole file (base → keep-all = target), then unstage hunk 1 of the
        // staged diff (base = HEAD, target = index, keep = complement {0}).
        // The result must equal "HEAD plus hunk 0 only" — which is also what
        // the pre-image=index patch (session lane) must move the index to.
        let head = lines(20);
        let worktree = lines_changed(20, &[2, 12], true);
        assert_eq!(hunk_count(head.as_bytes(), worktree.as_bytes()), 2);
        // Grain up: keeping all hunks makes the index exactly the worktree file.
        let all: BTreeSet<usize> = (0..2).collect();
        let staged =
            project_hunks(head.as_bytes(), worktree.as_bytes(), &all, DEFAULT_CONTEXT).unwrap();
        assert_eq!(staged, worktree.as_bytes());
        // The staged diff (HEAD → index) has the same two hunks — the round trip
        // only means anything if it does.
        assert_eq!(hunk_count(head.as_bytes(), &staged), 2);
        // Grain down: the user unstages #1, so the keep set is the complement.
        let unstaged = project(head.as_str(), staged_str(&staged), &[0]).unwrap();
        assert_eq!(unstaged, lines_changed(20, &[2], true).as_bytes());
        // Unstaging #0 instead keeps the other half, and the two outcomes are
        // distinct files — the projection is not collapsing selections together.
        let other = project(head.as_str(), staged_str(&staged), &[1]).unwrap();
        assert_eq!(other, lines_changed(20, &[12], true).as_bytes());
        assert_ne!(unstaged, other);
        // Unstaging both is the whole-file case the caller gates before this
        // function (`stage(path, false)`), answered as an outcome, not content.
        assert_eq!(
            project(head.as_str(), staged_str(&staged), &[]),
            Err(HunkProjection::Unchanged)
        );
    }

    fn staged_str(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).expect("test fixtures are UTF-8")
    }
}
