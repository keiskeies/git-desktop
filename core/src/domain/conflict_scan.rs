//! Candidate listing for the 「Resolve All Simple Conflicts」 entry (the IDEA
//! parity row at DESIGN.md 2.10.5 and the 「Merge Conflicts 节点」 context-menu row
//! at DESIGN.md 2.12.4), decided per the product position settled in the ledger at
//! DESIGN.md 2.11.4 item ⑥: *list the candidates, preview each one, never apply
//! from this surface*. The three statements that ledger closes — 2.10.1 refusing
//! batch auto-apply, 2.10.5/2.12.4 requiring the menu entry, and `conflict.rs:312-332`
//! deliberately shipping no sweep — agree once this module exists: the entry
//! opens a report, and the applying stays exactly where it already is, in the
//! per-block [`ConflictFile::edit`] call the editor makes behind each button.
//! This module has no write path, no spawn and no I/O; it reads texts it is
//! handed.
//!
//! # Why this is not a second `AutoPlan`
//!
//! `AutoPlan`/`AutoDecision`/`AutoApply` (conflict.rs:185-222) are the
//! *non-conflicting batch lane*'s vocabulary: a scoped pass that decides many
//! blocks and the [`ConflictEdit`]s that carry it out. `SimpleBothSides` blocks
//! are excluded from that lane on purpose — `auto_plan` "is excluded on purpose
//! (one-click per block, not batch)", conflict.rs:434-436 — so a module that
//! swept them into an `AutoPlan` would rebuild the very sweep
//! conflict.rs:318-319 refuses ("there is deliberately no 'simple plan'"). The
//! types here therefore say *scan*, *candidate*, *preview* and *skip*, never
//! plan/decision/apply, and nothing in [`SimpleConflictScan`] is consumable by
//! [`ConflictFile::apply_auto`]. One click resolves one block, from the row the
//! user looked at; the report only tells them which rows those are.
//!
//! # The oracle is asked, never imitated
//!
//! A block is a candidate iff `ConflictBlock::simple_resolution` returns
//! `Some` (conflict.rs:327-332). The module calls it and stores what it
//! returns; it never re-derives eligibility from `has_base` or side
//! comparisons, because two definitions of "one-click safe" is how a panel
//! starts offering a button the engine would refuse. `ConflictBlock::classify`
//! (conflict.rs:286-310) is *also* called — not to gate, but because its verdict
//! is the words the panel shows ("true conflict" vs "no ancestor witness" vs
//! "already decidable by the batch button"), and the skipped half of the panel
//! is exactly where those words earn their keep: "6 blocks in 3 files qualify,
//! 2 do not, and here is why each one does not."
//!
//! # A report that cannot say "done"
//!
//! [`NotApplied`] is the report's posture field, and the honesty family
//! (DESIGN D40/D48/D88: a preview must never render as a success) is why it is
//! a type and not a boolean: `applied: false` is a shape that also contains
//! `applied: true`, so every future refactor of it into "maybe a value"
//! re-opens the bug this module exists to avoid. `NotApplied` has exactly one
//! value. The report likewise carries no [`ConflictEditOutcome`] and no text
//! for the caller to mistake for a saved file — the only record of "did" in
//! this product stays what [`ConflictFile::edit`]'s contract makes it
//! (conflict.rs:553-566): the bytes in the text.
//!
//! # Determinism
//!
//! The UI paginates and diffs these lists, and this app has already paid once
//! for order that depended on traversal luck (D54's multi-commit-order fix was
//! that class of bug), so the order is fixed by the data: files sorted by
//! [`RepoPath::as_str`] byte order (stable, so two inputs with one path keep
//! their input order rather than trading places between renders), blocks in
//! their in-file ordinal. No hash container is touched anywhere.
//!
//! # No list cap, and why that is the derived answer
//!
//! `MAX_PLAN_PATHS` (lfs_fetch.rs:909, same basis and number as
//! `checkout::MAX_BLOCKED_PATHS`, checkout.rs:23) caps *path listings* — cheap
//! rows whose count a repository grows without bound — against the dialog
//! height and IPC payload its doc cites. The payload shape here differs
//! measurably: every line of every [`BlockPreview::resolved`] is a line that
//! already lives inside the `text` the caller passed in, so the total bytes
//! this report adds is at most a small multiple of its input, which each caller
//! already bounded upstream — no conflicted text exists past the read lane's
//! ceiling (`ports::WORKTREE_READ_LIMIT`, ports/mod.rs:2338, the per-file gate
//! every worktree read passes). A cap added on top would be a number without a
//! story — AGENT-RULES §5.2: 宁可少一个常量，不要一个来路不明的常量.
//!
//! No `message_key`s are introduced. The panel labels come from the UI's own
//! table over these structures, the same split [`crate::api::advanced`] uses
//! for `ConflictClassDto` ("the UI owns the label table, the engine owns the
//! truth"), and the only error surface here reuses the existing
//! [`ConflictParseError::message_key`] keys.

use crate::domain::conflict::{
    ConflictClass, ConflictEdit, ConflictEditOutcome, ConflictFile, ConflictParseError,
    ConflictRegion, ConflictStyle, Resolution, Side,
};
use crate::domain::ids::RepoPath;

/// One conflicted file offered to [`scan_simple_conflicts`]: the path the panel
/// rows are labelled with, and the merged worktree text *as it is right now*.
///
/// The text travels rather than a [`ConflictFile`] because the preview is
/// produced by [`ConflictFile::edit`], which is documented (conflict.rs:559-565)
/// to parse the body it splices rather than trust a caller's structure — a
/// parse handed in could be a different read of the text than the one the
/// preview must match byte-for-byte, and blocks cannot be re-rendered back into
/// their marker bytes anyway (labels and trimmed shapes survive only in the
/// original bytes, conflict.rs:916-928).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictScanInput<'a> {
    pub path: RepoPath,
    pub text: &'a str,
}

/// The full answer to one scan: what a 「Resolve All Simple Conflicts」 click
/// *would* take, per file, what it cannot take and why — and the typed proof
/// that none of it happened. Every field is a *would*; see [`NotApplied`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimpleConflictScan {
    /// The posture marker: this struct is the "would" type, and the type
    /// system has no second state for it. Declared first because it qualifies
    /// everything after it.
    pub not_applied: NotApplied,
    /// One entry per input, sorted by [`RepoPath::as_str`] (module doc,
    /// Determinism). Inputs with the same path stay as two entries in input
    /// order — dropping the second would hide an editor tab, and dedup is the
    /// session layer's business, not a report's.
    pub files: Vec<FileScan>,
    /// The panel header's numbers, tallied once at construction so the header
    /// and the rows cannot disagree.
    pub totals: ScanTotals,
}

/// The report's only posture, and the reason this module can promise a preview
/// never renders as a success: the type has exactly one inhabitant — no field,
/// no state, nothing that could ever hold an "applied". A boolean (or an
/// `Option<applied>`) in this position would be the bug the ledger item ⑥
/// honesty note is about — the same shape meaning both "would" and "did" for
/// whoever reads it later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NotApplied;

impl NotApplied {
    /// Naming the single value where a multi-state type would have `new(true)`:
    /// a report exists ⇔ a scan ran, and a scan only ever lists. (Later
    /// projections pass this value through rather than inventing a second one,
    /// so the one-value story survives the wire boundary.)
    pub const SEALED: Self = Self;
}

/// One file's answer. Parse failure is a *file-level* arm rather than a block
/// reason because a failed parse yields no block ordinals at all — inventing
/// rows for them would be presenting structure over unreadable text, which is
/// exactly the refusal `ConflictEditOutcome::parsed` documents
/// (conflict.rs:701-705). The panel lists the file with
/// [`ConflictParseError::message_key`] and moves on: one damaged file must not
/// hide the other files' candidates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileScan {
    Scanned(ScannedFile),
    Unreadable {
        path: RepoPath,
        error: ConflictParseError,
    },
}

/// A file the parse could read: every one of its blocks appears in exactly one
/// of the two lists, in ordinal order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedFile {
    pub path: RepoPath,
    /// Marker evidence for the file, kept because it is the sentence that makes
    /// an all-skipped file honest: on a `Merge`-style file "nothing qualifies"
    /// is git's default style being too lossy (conflict.rs:154-162), not a
    /// broken button.
    pub style: ConflictStyle,
    /// The blocks one click takes, in ordinal order.
    pub candidates: Vec<ScanCandidate>,
    /// The blocks this entry cannot take, with the typed reason, in ordinal
    /// order. Never summarized away to a count — the ledger answer is
    /// "2 do not, and here is why."
    pub skipped: Vec<SkippedBlock>,
}

/// A block the entry could take, with the preview of taking it. The row's click
/// stays a per-block [`ConflictFile::edit`] carrying
/// [`ScanCandidate::resolution`] — the same shape `ConflictBlockDto::simple`
/// already sends back today (`api/advanced.rs`), so listing changes nothing
/// about how the acceptance happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanCandidate {
    /// Where the block sits and which ordinal the click addresses
    /// ([`ConflictRegion::block`] is the coordinate; it is stored once inside
    /// the region rather than duplicated beside it, so an ordinal and its
    /// offsets cannot disagree — precedent `ConflictRegionDto`).
    pub region: ConflictRegion,
    /// The classifier's own words for the block. Today these are always
    /// [`ConflictClass::SimpleBothSides`] — `simple_resolution` is keyed on
    /// exactly that class (conflict.rs:327-333) — and carrying it keeps the
    /// candidate and skipped rows in one vocabulary the panel renders from.
    pub class: ConflictClass,
    /// What [`ConflictBlock::simple_resolution`] returned, verbatim. The
    /// candidate list is built from this call only; the value is carried so the
    /// click sends what the engine chose instead of the UI hard-coding
    /// `Resolution::Both`.
    pub resolution: Resolution,
    pub preview: BlockPreview,
}

/// A block this entry leaves to its own surface. `class` is the classifier's
/// full verdict and `reason` is why *this button* passes; they overlap today
/// and answer different questions — the row shows the class, the tooltip
/// explains the pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedBlock {
    pub region: ConflictRegion,
    pub class: ConflictClass,
    pub reason: SkipReason,
}

/// Why a conflicted block is not a 「Resolve All Simple Conflicts」 candidate —
/// the ledger's "and here is why" vocabulary, one arm per refusal the existing
/// engine can actually produce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// Both sides changed and ancestor content vanished from both: manual, per
    /// [`ConflictClass::Conflicting`] (conflict.rs:150-153).
    Conflicting,
    /// No `|||||||` ancestor section (`ConflictBlock::has_base == false`), so
    /// which side changed is unknowable and `Both` cannot be promised to lose
    /// nothing ([`ConflictClass::IndeterminateWithoutBase`], conflict.rs:154-162).
    WithoutBase,
    /// "Already non-conflicting": one side provably did not change, so the
    /// block belongs to the *other* button — "Apply All Non-Conflicting Changes"
    /// resolves it via [`ConflictFile::auto_plan`] without a human, and
    /// `auto_plan` excludes `SimpleBothSides` on the same two-button rule that
    /// excludes this lane from `NonConflicting` (conflict.rs:432-443). The
    /// panel points at that button instead of stealing its click.
    DecidedByBatchLane { take: Side },
    /// [`ConflictBlock::simple_resolution`] said `None` on a block
    /// [`ConflictBlock::classify`] calls `SimpleBothSides`. Unreachable in
    /// today's conflict.rs — `simple_resolution` (conflict.rs:327-332) is
    /// *defined* as that class test — and kept deliberately, because the module
    /// is forbidden from trusting `classify` over `simple_resolution`: if the
    /// gate ever narrows (a second guard on the one-click), the block lands
    /// here and the panel says "not one-click, and the engine refuses it",
    /// rather than offering a button the engine would reject. An exhaustive
    /// `match` is what forces this arm to exist when the class set grows.
    OracleRefusal,
}

impl SkipReason {
    /// The two words a compact row needs: is this block waiting for the batch
    /// button, for a human, or for nothing the engine would accept? Display
    /// copy stays the UI's (module doc); this only groups the arms so a
    /// projection can bucket rows without restating the match.
    pub fn needs(&self) -> SkipAudience {
        match self {
            SkipReason::Conflicting => SkipAudience::Human,
            SkipReason::WithoutBase => SkipAudience::Human,
            SkipReason::DecidedByBatchLane { .. } => SkipAudience::BatchButton,
            SkipReason::OracleRefusal => SkipAudience::Refused,
        }
    }
}

/// Coarse audience for a skipped row — see [`SkipReason::needs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipAudience {
    /// The human decides this block in the editor.
    Human,
    /// The non-conflicting batch pass owns this block.
    BatchButton,
    /// Neither one-click nor batch: the engine refuses (only [`SkipReason::OracleRefusal`]
    /// produces this, and today it cannot occur).
    Refused,
}

/// What the click would do to one block, computed by the write path itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockPreview {
    /// The lines that replace the whole marker region — the exact middle slice
    /// of what [`ConflictFile::edit`] returned for this block's
    /// [`ConflictEdit`] (see `preview_of`: the slice identity, not a
    /// re-implemented concatenation). Markers included in the region but not
    /// in these lines: the click deletes the markers, and `Resolution::Both`
    /// is git's ours-then-theirs order (conflict.rs:619-625).
    pub resolved: Vec<String>,
    /// Lines the block occupies today, marker lines included — what disappears.
    pub before_lines: usize,
    /// `resolved.len()` — what appears. Stored rather than left to the reader
    /// because the diff-shaped row shows `before → after` and both numbers must
    /// come from the same read that produced `resolved`.
    pub after_lines: usize,
    /// The adopted text does not re-read as a conflict file — an adopted
    /// section carrying marker-shaped content, the same evidence class as
    /// [`ConflictEditOutcome::damaged`] (conflict.rs:698-705). The candidate
    /// stays listed (the click still does what the user asked and the preview
    /// shows it truthfully), and the panel must borrow the save gate's words
    /// for it ([`ConflictParseError::message_key`]): resolving this block
    /// would leave a file the engine refuses to save.
    pub damaged: Option<ConflictParseError>,
}

/// The header numbers, so "6 blocks in 3 files qualify, 2 do not" is one
/// computed fact rather than three `.len()` calls in three places that can
/// disagree after the next field is added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanTotals {
    /// Files the parse could read.
    pub files_scanned: usize,
    /// Files listed as [`FileScan::Unreadable`]; `files_scanned + files_unreadable`
    /// equals the input length by construction.
    pub files_unreadable: usize,
    /// Scanned files with at least one candidate — the "in 3 files" half.
    pub files_with_candidates: usize,
    /// Candidate blocks across all files — the "6 blocks" half.
    pub candidate_blocks: usize,
    /// Skipped blocks across all files; their reasons are read per row from
    /// [`SkippedBlock::reason`], not flattened here, because a flat reason
    /// tally is a second vocabulary the rows would have to agree with.
    pub skipped_blocks: usize,
}

impl ScanTotals {
    fn of(files: &[FileScan]) -> Self {
        let mut totals = ScanTotals::default();
        for file in files {
            match file {
                FileScan::Scanned(file) => {
                    totals.files_scanned += 1;
                    if !file.candidates.is_empty() {
                        totals.files_with_candidates += 1;
                    }
                    totals.candidate_blocks += file.candidates.len();
                    totals.skipped_blocks += file.skipped.len();
                }
                FileScan::Unreadable { .. } => totals.files_unreadable += 1,
            }
        }
        totals
    }
}

/// List what a 「Resolve All Simple Conflicts」 click could take — nothing more.
/// The function has no way to apply anything: it reads the texts, asks
/// [`ConflictBlock::simple_resolution`] per block, and previews each
/// acceptance through [`ConflictFile::edit`] on a value the caller never loses
/// (the texts are borrowed). Applying a candidate remains the existing per-row
/// editor flow, which is the whole product position of DESIGN.md 2.11.4 ⑥:
/// 列出候选 + 逐个预览 + 明确不自动应用.
pub fn scan_simple_conflicts(inputs: &[ConflictScanInput<'_>]) -> SimpleConflictScan {
    // Sorted by the display coordinate, stably: two inputs sharing a path keep
    // input order, so repeated scans over the same set render identically (see
    // module doc, Determinism).
    let mut ordered: Vec<&ConflictScanInput> = inputs.iter().collect();
    ordered.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    let files: Vec<FileScan> = ordered
        .into_iter()
        .map(|input| scan_file(input.path.clone(), input.text))
        .collect();
    let totals = ScanTotals::of(&files);
    SimpleConflictScan {
        not_applied: NotApplied::SEALED,
        files,
        totals,
    }
}

fn scan_file(path: RepoPath, text: &str) -> FileScan {
    let parsed = match ConflictFile::parse(text) {
        Ok(parsed) => parsed,
        Err(error) => return FileScan::Unreadable { path, error },
    };
    // Counted once with `edit`'s own line split; the preview slices below are
    // indices into exactly this numbering.
    let line_count = body_lines(text).len();
    let mut candidates: Vec<ScanCandidate> = Vec::new();
    let mut skipped: Vec<SkippedBlock> = Vec::new();
    // Structural pairing of blocks with regions (conflict.rs:495-503) is why
    // the ordinal stored in a row and the offsets shown for the same row come
    // from one walk: enumerate-by-search is how a row gets paired with another
    // block's highlight.
    for (block, region) in parsed.blocks_with_regions() {
        // Ask the oracle; do not imitate it (module doc). `classify` runs for
        // the row's words on both halves, `simple_resolution` decides only
        // eligibility.
        let class = block.classify();
        let Some(resolution) = block.simple_resolution() else {
            skipped.push(SkippedBlock {
                region,
                class,
                reason: skip_reason(class),
            });
            continue;
        };
        // The preview *is* the write path: same body, same single
        // [`ConflictEdit`] the button will send. A preview computed by any
        // other route would be a second implementation of the concatenation,
        // and two implementations of the acceptance is how a preview starts
        // showing bytes the click would not produce. The `Err` arm cannot fire
        // for a body that parsed lines above (same parser, same bytes); if it
        // ever fires, the only honest report is the one conflict.rs gives for
        // unreadable text — no structure is presented for it.
        let outcome = match ConflictFile::edit(
            text,
            &[ConflictEdit {
                block: region.block,
                resolution,
            }],
        ) {
            Ok(outcome) => outcome,
            Err(error) => return FileScan::Unreadable { path, error },
        };
        candidates.push(ScanCandidate {
            region,
            class,
            resolution,
            preview: preview_of(&outcome, &region, line_count),
        });
    }
    FileScan::Scanned(ScannedFile {
        path,
        style: parsed.style(),
        candidates,
        skipped,
    })
}

fn skip_reason(class: ConflictClass) -> SkipReason {
    match class {
        ConflictClass::Conflicting => SkipReason::Conflicting,
        ConflictClass::IndeterminateWithoutBase => SkipReason::WithoutBase,
        ConflictClass::NonConflicting { take } => SkipReason::DecidedByBatchLane { take },
        // Only reachable if `simple_resolution` and `classify` stop agreeing —
        // see [`SkipReason::OracleRefusal`] for why refusing is the answer.
        ConflictClass::SimpleBothSides => SkipReason::OracleRefusal,
    }
}

/// Read the adopted lines back out of the edit's own output.
///
/// [`ConflictFile::edit`] documents its splice contract (conflict.rs:562-566):
/// every line outside the addressed block passes through byte-for-byte, so for
/// a single edit the result is `body[..start] ++ replacement ++ body[end..]`
/// with both flanks exactly as long as in the body. That identity is what lets
/// the replacement be *slice-indexed out of the outcome* — `replacement` is
/// `result[start .. len(result) - (len(body) - end)]` — instead of this module
/// chaining `ours` and `theirs` itself. Chaining them here would compile to the
/// same bytes today and silently drift the day the acceptance changes shape
/// (a trimmed `Both`, a label comment); the slice cannot drift because it is
/// taken from the call the click will make.
fn preview_of(
    outcome: &ConflictEditOutcome,
    region: &ConflictRegion,
    line_count: usize,
) -> BlockPreview {
    let result = body_lines(&outcome.text);
    let tail = line_count - region.end;
    let head = region.start;
    // `result` is `head + replacement + tail` lines long by the contract above,
    // so the bounds below cannot underflow; an out-of-range panic here would
    // mean `edit` broke its pass-through contract, which its own test block
    // pins (conflict.rs `edit_without_edits_is_identity` family).
    let resolved: Vec<String> = result[head..result.len() - tail]
        .iter()
        .map(|line| line.to_string())
        .collect();
    let after_lines = resolved.len();
    BlockPreview {
        resolved,
        before_lines: region.end - region.start,
        after_lines,
        damaged: outcome.damaged().copied(),
    }
}

/// [`ConflictFile::edit`]'s line split, verbatim: a trailing `\n` terminates
/// the last line rather than adding an empty one (conflict.rs:591-596), and an
/// empty text is zero lines. Sharing the spelling with `edit` — rather than
/// `split('\n').count()`, which would count one line for `""` — is what makes
/// the slice arithmetic in [`preview_of`] exact for every body shape.
fn body_lines(text: &str) -> Vec<&str> {
    let stripped = text.strip_suffix('\n').unwrap_or(text);
    if stripped.is_empty() {
        Vec::new()
    } else {
        stripped.split('\n').collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Byte-exact `git merge-file --diff3` shape (git 2.56.0.windows.2), the
    /// same fixture bytes conflict.rs's `SIMPLE_DIFF3` pins: both sides changed,
    /// every ancestor line survives somewhere — `SimpleBothSides`, region at
    /// lines 1..11, and the acceptance keeps 4 of the block's 10 lines.
    const SIMPLE: &str =
        "a1\n<<<<<<< o.txt\nOB1\nb2\n||||||| b.txt\nb1\nb2\n=======\nb1\nTB2\n>>>>>>> t.txt\nc1\n";

    /// git-default `merge.conflictStyle = merge`: no `|||||||` witness, so the
    /// one-click promise ("loses nothing") cannot be made (conflict.rs:154-162).
    const TWO_WAY: &str = "top\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feature\nafter\n";

    /// Only ours changed against the ancestor — `NonConflicting { take: Ours }`,
    /// the batch button's block, never this entry's. Constructed (the shape is
    /// not producible by `git merge` itself, per conflict.rs's same note on its
    /// `ONE_SIDE_DIFF3`), arriving in real life from rerere or other tools.
    const ONE_SIDE: &str = "top\n<<<<<<< HEAD\nOB1\nb2\n||||||| merged common ancestors\nb1\nb2\n=======\nb1\nb2\n>>>>>>> br\nend\n";

    /// Ancestor line `gone` survives on neither side: a real deletion fight.
    const HARD: &str = "<<<<<<< H\nx\n||||||| b\ngone\n=======\ny\n>>>>>>> T\n";

    /// A `SimpleBothSides` block whose theirs section carries a marker-shaped
    /// line (`<<<<<<< fake` is content only while the parser is inside a
    /// theirs section, conflict.rs:390): the ancestor lines still survive on
    /// the two sides, but the ours+theirs adoption leaves that opener with no
    /// split line before EOF, so the adopted text re-reads as `Malformed` —
    /// the preview's `damaged` half, the same evidence class conflict.rs pins
    /// in `edit_reports_damage_introduced_by_an_adopted_side`.
    const DAMAGE_CANDIDATE: &str =
        "<<<<<<< H\nx\n||||||| b\nx\ny\n=======\ny\n<<<<<<< fake\n>>>>>>> T\n";

    fn input<'a>(path: &str, text: &'a str) -> ConflictScanInput<'a> {
        ConflictScanInput {
            path: RepoPath::from_git_output(path),
            text,
        }
    }

    fn scanned(report: &SimpleConflictScan, index: usize) -> &ScannedFile {
        match &report.files[index] {
            FileScan::Scanned(file) => file,
            other => panic!("expected a scanned file at {index}, got {other:?}"),
        }
    }

    #[test]
    fn mixed_scan_lists_candidates_and_types_every_skip() {
        let report = scan_simple_conflicts(&[
            input("z/hard.rs", HARD),
            // Candidate at block 0, batch-lane block at block 1.
            input("a/core.rs", &format!("{SIMPLE}{ONE_SIDE}")),
            input("b/two-way.rs", TWO_WAY),
            // A lone open marker: no split line (conflict.rs `Malformed`).
            input("z/broken.rs", "<<<<<<< HEAD\nours\n"),
        ]);
        // Panel header, from the totals rather than from ad-hoc `.len()`s.
        assert_eq!(report.totals.files_scanned, 3);
        assert_eq!(report.totals.files_unreadable, 1);
        assert_eq!(report.totals.files_with_candidates, 1);
        assert_eq!(report.totals.candidate_blocks, 1);
        assert_eq!(report.totals.skipped_blocks, 3);
        // Files by path order, whatever the input order was.
        let paths: Vec<&str> = report
            .files
            .iter()
            .map(|file| match file {
                FileScan::Scanned(file) => file.path.as_str(),
                FileScan::Unreadable { path, .. } => path.as_str(),
            })
            .collect();
        assert_eq!(
            paths,
            ["a/core.rs", "b/two-way.rs", "z/broken.rs", "z/hard.rs"]
        );

        let core = scanned(&report, 0);
        assert_eq!(core.style, ConflictStyle::WithBase);
        assert_eq!(core.candidates.len(), 1);
        let candidate = &core.candidates[0];
        assert_eq!(candidate.region.block, 0);
        assert_eq!(
            candidate.class,
            ConflictClass::SimpleBothSides,
            "the candidate row carries the classifier's word, not a restated one"
        );
        assert_eq!(candidate.resolution, Resolution::Both);
        assert_eq!(core.skipped.len(), 1);
        assert_eq!(core.skipped[0].region.block, 1);
        assert_eq!(
            core.skipped[0].reason,
            SkipReason::DecidedByBatchLane { take: Side::Ours }
        );
        assert_eq!(core.skipped[0].reason.needs(), SkipAudience::BatchButton);

        let two_way = scanned(&report, 1);
        assert_eq!(two_way.style, ConflictStyle::Merge);
        assert!(two_way.candidates.is_empty());
        assert_eq!(two_way.skipped[0].reason, SkipReason::WithoutBase);
        assert_eq!(
            two_way.skipped[0].class,
            ConflictClass::IndeterminateWithoutBase
        );

        match &report.files[2] {
            FileScan::Unreadable { path, error } => {
                assert_eq!(path.as_str(), "z/broken.rs");
                assert_eq!(*error, ConflictParseError::Malformed);
                // Existing keys, no new i18n debt (module doc).
                assert_eq!(error.message_key(), "conflict.malformed");
            }
            other => panic!("expected the unreadable arm, got {other:?}"),
        }

        let hard = scanned(&report, 3);
        assert_eq!(hard.skipped[0].reason, SkipReason::Conflicting);
        assert_eq!(hard.skipped[0].reason.needs(), SkipAudience::Human);
    }

    /// The headline anti-bug: eligibility in the report is exactly the set
    /// `simple_resolution` authorises — asked per block from the same texts,
    /// never re-derived. This fails the day this module grows its own
    /// eligibility test and the two drift.
    #[test]
    fn the_oracle_is_never_re_derived() {
        let text = format!("{SIMPLE}mid\n{TWO_WAY}mid\n{ONE_SIDE}");
        let report = scan_simple_conflicts(&[input("a/core.rs", &text)]);
        let file = scanned(&report, 0);
        let parsed = ConflictFile::parse(&text).unwrap();
        for candidate in &file.candidates {
            let block = parsed.conflicts().nth(candidate.region.block).unwrap();
            assert_eq!(
                block.simple_resolution(),
                Some(candidate.resolution),
                "candidate {:?} the oracle does not authorise",
                candidate.region
            );
        }
        for skip in &file.skipped {
            let block = parsed.conflicts().nth(skip.region.block).unwrap();
            assert_eq!(
                block.simple_resolution(),
                None,
                "skipped {:?} but the oracle says one-click",
                skip.region
            );
        }
        // And the two lists cover every block exactly once.
        assert_eq!(
            file.candidates.len() + file.skipped.len(),
            parsed.conflict_count()
        );
    }

    #[test]
    fn already_non_conflicting_is_the_batch_lanes_block() {
        // The "already non-conflicting" ledger case: provably one side changed,
        // so this entry passes and names the button that owns it — it is never
        // listed as a candidate, even though resolving it is trivially safe.
        let report = scan_simple_conflicts(&[input("lib/one-side.rs", ONE_SIDE)]);
        let file = scanned(&report, 0);
        assert!(file.candidates.is_empty());
        assert_eq!(file.skipped.len(), 1);
        assert_eq!(
            file.skipped[0].class,
            ConflictClass::NonConflicting { take: Side::Ours }
        );
        assert_eq!(
            file.skipped[0].reason,
            SkipReason::DecidedByBatchLane { take: Side::Ours }
        );
        assert_eq!(report.totals.files_with_candidates, 0);
    }

    #[test]
    fn file_without_any_candidate_reports_only_skips() {
        let report = scan_simple_conflicts(&[input("two-way-only.rs", TWO_WAY)]);
        let file = scanned(&report, 0);
        assert!(file.candidates.is_empty());
        assert_eq!(file.skipped.len(), 1);
        assert_eq!(file.skipped[0].reason, SkipReason::WithoutBase);
        // The style is what lets the panel say "git's default style is too
        // lossy for one-click" rather than "broken button" (conflict.rs:154-162).
        assert_eq!(file.style, ConflictStyle::Merge);
        assert_eq!(report.totals.files_with_candidates, 0);
        assert_eq!(report.totals.candidate_blocks, 0);
        assert_eq!(report.totals.skipped_blocks, 1);
    }

    #[test]
    fn unreadable_files_are_a_file_level_typed_reason() {
        // Both `ConflictParseError` shapes ride the same arm, and the scan
        // still answers for every other file rather than failing whole.
        let report = scan_simple_conflicts(&[
            input("malformed.rs", "<<<<<<< HEAD\nours\n"),
            input("unterminated.rs", "<<<<<<< HEAD\nours\n=======\ntheirs\n"),
            input("fine.rs", SIMPLE),
        ]);
        assert_eq!(report.totals.files_unreadable, 2);
        assert_eq!(report.totals.files_scanned, 1);
        // Byte order puts the readable file *first* (`f` < `m` < `u`): the
        // scan answers for the good file instead of failing whole.
        match &report.files[0] {
            FileScan::Scanned(file) => assert_eq!(file.path.as_str(), "fine.rs"),
            other => panic!("{other:?}"),
        }
        match &report.files[1] {
            FileScan::Unreadable { error, .. } => {
                assert_eq!(*error, ConflictParseError::Malformed);
                assert_eq!(error.message_key(), "conflict.malformed");
            }
            other => panic!("{other:?}"),
        }
        match &report.files[2] {
            FileScan::Unreadable { error, .. } => {
                assert_eq!(*error, ConflictParseError::Unterminated);
                assert_eq!(error.message_key(), "conflict.unterminated");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(report.totals.candidate_blocks, 1);
    }

    #[test]
    fn ordering_is_deterministic_across_input_orders() {
        let a = input("a/core.rs", SIMPLE);
        let b = input("b/two-way.rs", TWO_WAY);
        let z = input("z/hard.rs", HARD);
        // Different input orders, equal reports: the order is a function of the
        // data. (Byte order, not case-insensitive: `M` sorts before `m`, so the
        // sorted-first paths below are load-bearing.)
        let forward = scan_simple_conflicts(&[a.clone(), b.clone(), z.clone()]);
        let backward = scan_simple_conflicts(&[z.clone(), b.clone(), a.clone()]);
        assert_eq!(forward, backward);
        let paths: Vec<&str> = forward
            .files
            .iter()
            .map(|file| match file {
                FileScan::Scanned(file) => file.path.as_str(),
                FileScan::Unreadable { path, .. } => path.as_str(),
            })
            .collect();
        assert_eq!(paths, ["a/core.rs", "b/two-way.rs", "z/hard.rs"]);
    }

    #[test]
    fn blocks_are_ordered_by_position_and_previews_keep_their_offsets() {
        // Candidate, skip, candidate in one file: ordinals 0/2 qualify with a
        // gap, the middle block is skipped, and the *second* candidate's
        // preview is sliced at its real offsets — off-by-one block numbering is
        // exactly what a preview that splices the wrong lines looks like.
        let text = format!("{SIMPLE}mid\n{TWO_WAY}mid2\n{SIMPLE}");
        let report = scan_simple_conflicts(&[input("multi.rs", &text)]);
        let file = scanned(&report, 0);
        let candidate_blocks: Vec<usize> = file
            .candidates
            .iter()
            .map(|candidate| candidate.region.block)
            .collect();
        assert_eq!(candidate_blocks, [0, 2]);
        assert_eq!(
            file.skipped
                .iter()
                .map(|skip| skip.region.block)
                .collect::<Vec<_>>(),
            [1]
        );
        // SIMPLE occupies lines 0..12, `mid` line 12, TWO_WAY's own `top` line
        // 13 and its no-base block 14..19, `after` line 19, `mid2` line 20, the
        // second `a1` line 21, so the second block sits at 22..32.
        assert_eq!(file.candidates[1].region.start, 22);
        assert_eq!(file.candidates[1].region.end, 32);
        for candidate in &file.candidates {
            assert_eq!(candidate.preview.resolved, vec!["OB1", "b2", "b1", "TB2"]);
            assert_eq!(candidate.preview.before_lines, 10);
            assert_eq!(candidate.preview.after_lines, 4);
        }
    }

    /// The preview is the click's own bytes: applying the candidate's
    /// `(block, resolution)` through `edit` produces a text whose middle slice
    /// *is* `preview.resolved`, with the marker lines gone. This fails the day
    /// the preview stops coming from `ConflictFile::edit`.
    #[test]
    fn preview_is_the_existing_edits_own_output() {
        let report = scan_simple_conflicts(&[input("a/core.rs", SIMPLE)]);
        let candidate = &scanned(&report, 0).candidates[0];
        let outcome = ConflictFile::edit(
            SIMPLE,
            &[ConflictEdit {
                block: candidate.region.block,
                resolution: candidate.resolution,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, "a1\nOB1\nb2\nb1\nTB2\nc1\n");
        assert_eq!(candidate.preview.resolved, vec!["OB1", "b2", "b1", "TB2"]);
        assert_eq!(candidate.preview.before_lines, 10);
        assert_eq!(candidate.preview.after_lines, 4);
        assert_eq!(candidate.preview.damaged, None);
    }

    /// The bug this module exists to avoid, pinned from both sides: the report
    /// cannot be read as an applied state, and the applied state is readable
    /// only from the text.
    #[test]
    fn report_cannot_be_mistaken_for_an_applied_state() {
        let report = scan_simple_conflicts(&[input("a/core.rs", SIMPLE)]);
        // There is no second value to read: the posture field's type has
        // exactly one, and it is the "nothing happened" one.
        assert_eq!(report.not_applied, NotApplied::SEALED);
        // Scanning changed nothing — the inputs are borrowed and a re-scan of
        // the same texts reproduces the report byte-identically.
        let again = scan_simple_conflicts(&[input("a/core.rs", SIMPLE)]);
        assert_eq!(report, again);
        // The click happens where it always did, per block, outside this module.
        let outcome = ConflictFile::edit(
            SIMPLE,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Both,
            }],
        )
        .unwrap();
        assert_eq!(outcome.open_count(), 0);
        // The report is still the same *would* snapshot after the click —
        // nothing in it flipped to a "did".
        let still = scan_simple_conflicts(&[input("a/core.rs", SIMPLE)]);
        assert_eq!(report, still);
        // And only re-scanning the applied text knows the block is gone: no
        // marker region survives, so it leaves both lists rather than turning
        // into a row claiming a state it never had.
        let after = scan_simple_conflicts(&[input("a/core.rs", &outcome.text)]);
        assert_eq!(after.totals.candidate_blocks, 0);
        assert_eq!(after.totals.skipped_blocks, 0);
        assert_eq!(after.not_applied, NotApplied::SEALED);
    }

    #[test]
    fn damaged_preview_is_reported_without_losing_the_candidate() {
        let report = scan_simple_conflicts(&[input("docs/conflict-notes.md", DAMAGE_CANDIDATE)]);
        let file = scanned(&report, 0);
        // The block *is* SimpleBothSides and stays one-click eligible...
        assert_eq!(file.candidates.len(), 1);
        assert_eq!(file.candidates[0].class, ConflictClass::SimpleBothSides);
        let preview = &file.candidates[0].preview;
        assert_eq!(preview.resolved, vec!["x", "y", "<<<<<<< fake"]);
        assert_eq!(preview.before_lines, 9);
        assert_eq!(preview.after_lines, 3);
        // ...but the adopted text no longer re-reads, so the panel must borrow
        // the save gate's words: the click works, the save would be refused.
        let damaged = preview.damaged.expect("adoption must report damage");
        assert_eq!(damaged, ConflictParseError::Malformed);
        assert_eq!(damaged.message_key(), "conflict.malformed");
    }

    #[test]
    fn empty_and_clean_inputs_scan_without_inventing_rows() {
        let empty = scan_simple_conflicts(&[]);
        assert!(empty.files.is_empty());
        assert_eq!(empty.totals, ScanTotals::default());
        // A "conflicted file" whose markers the user already resolved: zero
        // blocks, both lists empty, and *not* an error — the text simply has no
        // structure left to list (conflict.rs:560-565, the text is the truth).
        let clean = scan_simple_conflicts(&[input("resolved.md", "just text\n")]);
        let file = scanned(&clean, 0);
        assert!(file.candidates.is_empty() && file.skipped.is_empty());
        assert_eq!(clean.totals.files_scanned, 1);
        assert_eq!(clean.totals.skipped_blocks, 0);
    }
}
