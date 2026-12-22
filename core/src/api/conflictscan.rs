//! Wire types for the 「Resolve All Simple Conflicts」 batch entry (DESIGN.md
//! 2.12.4 登记项, product position 见 D91: 列出候选 + 逐个预览 + 明确不自动应用).
//!
//! Every DTO here is a *mirror* of [`crate::domain::conflict_scan`] — one
//! `From` impl per type, exhaustive match, so a new domain arm breaks this
//! file at compile time instead of deserialising into a stale shape on the TS
//! side (posture copied verbatim from [`crate::api::lfs`]'s module doc). The
//! DTOs carry no judgement logic beyond *display projection*: eligibility,
//! previews and skip reasons are what the domain computed, and the engine
//! ships `message_key`s where a sentence is needed (DESIGN.md 4.12.2).
//!
//! # The one projection that touches content: preview truncation
//!
//! [`BlockPreviewDto::resolved`] is the only field this layer shortens, and it
//! is the only field that is *display* rather than *judgement*: the rows a
//! panel renders are the candidates/skipped lists and the header numbers, and
//! those are computed over the domain's whole report before any line list is
//! clipped. This is the repo's standing lesson (lfs_fetch.rs `MAX_PLAN_PATHS`
//! doc, checkout.rs `cap` doc): 被截断的列表不得再喂给任何计数/记账 — a
//! truncated list must never feed a count. [`ConflictScanTotalsDto`] is
//! therefore projected from [`domain::ScanTotals`], never from the visible
//! vectors, and [`ConflictScanDto::files_truncated`] /
//! [`BlockPreviewDto::preview_truncated`] self-report every shortening
//! instead of hiding it.
//!
//! # Read-lane refusals are file-level rows, not an error and not an omission
//!
//! The session lane reads each conflicted path through the same worktree read
//! lane the editor uses; a file that lane refuses (binary, non-UTF-8, too
//! large, missing, non-regular) arrives here as an
//! [`ConflictScanFileDto::Unreadable`] arm with the refusal's existing
//! `message_key` (`edit.refuse.*` / `conflict.*`). Dropping it would let the
//! header say "no candidates" when the truth is "could not look" — the same
//! honesty family as [`crate::api::lfs`]'s partial-run posture and DESIGN
//! D40/D48/D88.
//!
//! Numeric rule (repo-wide, same wording as [`crate::api::lfs`]): no bare
//! `u64`/`i64` crosses here — every one is `#[specta(type = f64)]` with an
//! inline proof that the lossy range beyond 2^53 is unreachable for that
//! field. No `#[specta::specta]` attributes: these are plain data carriers;
//! the command wrapper (main lane) owns annotation.

use crate::api::advanced::{
    ConflictClassDto, ConflictRegionDto, ConflictResolutionDto, ConflictSideDto, ConflictStyleDto,
};
use crate::domain::conflict_scan as domain;
use serde::{Deserialize, Serialize};

/// Cap on the number of conflicted *files* whose rows a scan returns. The
/// app's existing list caps — `checkout::MAX_BLOCKED_PATHS` (checkout.rs:23)
/// and `lfs_fetch::MAX_PLAN_PATHS` (lfs_fetch.rs:933) — are both `100`:
/// "one number across the app means one truncation story in the UI"
/// (lfs_fetch.rs:912-915). The rows this caps are the same shape (cheap
/// per-file entries in a fixed-height panel), so capping them at a *different*
/// number would force the UI to learn two truncation stories for no measured
/// gain (AGENT-RULES §5.2: 宁可少一个常量).
///
/// Scope rule that keeps this cap honest: it only ever drops files the caller
/// did *not* ask for. A path the caller names in `scope_paths` is never
/// dropped — refusing a selection the user explicitly made would silently
/// shrink their own request, and the session lane enforces that before this
/// projection runs. Exceeding the cap sets
/// [`ConflictScanDto::files_truncated`] and shortens only `files`; the
/// [`ConflictScanDto::totals`] stay the domain's whole-report totals, so the
/// header keeps telling the truth about a body the panel scrolls past.
pub const SCAN_FILES_MAX: usize = 100;

/// Cap on how many lines of a preview's adopted text ride the wire.
/// Derivation, same arithmetic shape as `lfs_fetch::LFS_STATUS_PAGE_MAX_PATHS`
/// (its pin test `the_status_page_budget_is_the_arithmetic_it_claims` is the
/// pattern copied into this file's `the_preview_budget_is_the_arithmetic_it_claims`
/// test):
///
/// * The message budget is DESIGN 4.12.4's 「单条消息上限 1MB」 =
///   1 048 576 bytes. A scan answers for *many* files at once, so no single
///   preview may claim the whole message; half the budget is the preview
///   quota — the same half-budget split `lfs_fetch.rs` prices its status page
///   with (the page must fit half the budget at its worst-case row width).
/// * Worst-case bytes per preview line: a preview line is one line of a file
///   that passed the read lane, and the read lane's own gate is
///   `diff::LARGE_FILE_BYTES = 1 << 20` (diff.rs:10) on the *whole file*, so
///   one line is at most ~1 MiB of content. The cap is therefore not sized to
///   that monster (a lone pathological line fits no budget anyway, and the
///   `preview_truncated` self-report covers it); it is sized to a normal
///   code-file price — 256 bytes per line, the same 2-byte-UTF-8 ×
///   2-char-escape + quotes/comma pricing the pin test restates.
/// * `1_048_576 / 256 / 2 = 2048`.
///
/// Truncation clips only [`BlockPreviewDto::resolved`] and sets
/// [`BlockPreviewDto::preview_truncated`] plus the untruncated
/// [`BlockPreviewDto::resolved_lines`]; `before_lines`/`after_lines` always
/// describe the full preview, because they are the `before → after` numbers
/// of the click, not a list.
pub const PREVIEW_LINES_MAX: usize = 2048;

/// The sealed posture marker (domain `NotApplied`, one inhabitant). Mirrored
/// as a unit-enum tag so the TS side sees `"sealed"` — a literal, not a
/// boolean, exactly because `applied: false` is a shape that also contains
/// `applied: true` (domain `NotApplied` doc). Forward-compat: a future second
/// posture would be a new tag the exhaustive TS switch fails loudly on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictNotAppliedDto {
    /// The only value the engine sends: the report lists; nothing was applied.
    #[default]
    Sealed,
}

impl From<domain::NotApplied> for ConflictNotAppliedDto {
    fn from(value: domain::NotApplied) -> Self {
        // Passing the one inhabitant through rather than ignoring it: the
        // one-value story must survive the wire boundary (domain `SEALED` doc).
        let domain::NotApplied = value;
        Self::Sealed
    }
}

/// Why a skipped block is not this entry's candidate (`domain::SkipReason`).
/// Tagged union per the `ConflictClassDto` house pattern — the panel buckets
/// rows off `type`, tooltips read the payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ConflictSkipReasonDto {
    /// Both sides changed and ancestor content vanished — human decision.
    Conflicting,
    /// No `|||||||` ancestor section — which side changed is unknowable.
    WithoutBase,
    /// Non-conflicting block owned by the *other* button; `take` names the side.
    DecidedByBatchLane { take: ConflictSideDto },
    /// The one-click oracle refused a class-suspected block; the engine will
    /// not offer it. Unreachable today by design (domain doc) and mirrored
    /// anyway — a new domain arm must break this file, not the TS switch.
    OracleRefusal,
}

impl From<domain::SkipReason> for ConflictSkipReasonDto {
    fn from(value: domain::SkipReason) -> Self {
        match value {
            domain::SkipReason::Conflicting => Self::Conflicting,
            domain::SkipReason::WithoutBase => Self::WithoutBase,
            domain::SkipReason::DecidedByBatchLane { take } => {
                Self::DecidedByBatchLane { take: take.into() }
            }
            domain::SkipReason::OracleRefusal => Self::OracleRefusal,
        }
    }
}

/// Coarse audience for a skipped row (`domain::SkipAudience`, from
/// `SkipReason::needs`). Plain snake_case vocabulary enum, no payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictSkipAudienceDto {
    /// The human decides this block in the editor.
    Human,
    /// The non-conflicting batch pass owns this block.
    BatchButton,
    /// Neither one-click nor batch: the engine refuses.
    Refused,
}

impl From<domain::SkipAudience> for ConflictSkipAudienceDto {
    fn from(value: domain::SkipAudience) -> Self {
        match value {
            domain::SkipAudience::Human => Self::Human,
            domain::SkipAudience::BatchButton => Self::BatchButton,
            domain::SkipAudience::Refused => Self::Refused,
        }
    }
}

/// What the click would do to one block (`domain::BlockPreview`), with the
/// display-only clipping described at [`PREVIEW_LINES_MAX`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BlockPreviewDto {
    /// The adopted lines, clipped to [`PREVIEW_LINES_MAX`]. Display data:
    /// nothing downstream may count these against the report.
    pub resolved: Vec<String>,
    /// Lines the block occupies today, marker lines included — always the
    /// full number, never affected by clipping.
    pub before_lines: u32,
    /// `resolved_lines` — the full adopted length, from the same read.
    pub after_lines: u32,
    /// `domain::BlockPreview::resolved.len()`: the untruncated adopted length.
    /// Carried so the panel can say "showing 2048 of N lines" without
    /// re-deriving anything from the clipped list (截断的列表不得再喂给计数).
    pub resolved_lines: u32,
    /// Self-report: `resolved` was shortened. Never silent.
    pub preview_truncated: bool,
    /// `ConflictParseError::message_key()` when the adopted text does not
    /// re-read as a conflict file — the save gate's own key, borrowed, so the
    /// panel says in git's words that resolving this block leaves a file the
    /// engine refuses to save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damaged: Option<String>,
}

impl From<domain::BlockPreview> for BlockPreviewDto {
    fn from(value: domain::BlockPreview) -> Self {
        let resolved_lines = value.resolved.len();
        let preview_truncated = resolved_lines > PREVIEW_LINES_MAX;
        // Clip after the full-set numbers are read off, and only ever the
        // display list — before/after came from the domain's own tally.
        let mut resolved = value.resolved;
        resolved.truncate(PREVIEW_LINES_MAX);
        Self {
            resolved,
            before_lines: value.before_lines as u32,
            after_lines: value.after_lines as u32,
            resolved_lines: resolved_lines as u32,
            preview_truncated,
            damaged: value.damaged.map(|error| error.message_key().to_string()),
        }
    }
}

/// A block the entry could take (`domain::ScanCandidate`). The row's click
/// stays the existing per-block `EditConflicts` flow carrying `resolution`;
/// listing changes nothing about how acceptance happens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictScanCandidateDto {
    pub region: ConflictRegionDto,
    pub class: ConflictClassDto,
    pub resolution: ConflictResolutionDto,
    pub preview: BlockPreviewDto,
}

impl From<domain::ScanCandidate> for ConflictScanCandidateDto {
    fn from(value: domain::ScanCandidate) -> Self {
        Self {
            region: value.region.into(),
            class: value.class.into(),
            resolution: value.resolution.into(),
            preview: value.preview.into(),
        }
    }
}

/// A block this entry leaves to another surface (`domain::SkippedBlock`).
/// Both the full class verdict and the pass reason ride because they answer
/// different questions (domain doc): the row shows the class, the tooltip
/// explains the pass, and the bucketing off `audience` is the projection of
/// `needs()` done engine-side so the UI never re-derives the grouping.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictScanSkippedDto {
    pub region: ConflictRegionDto,
    pub class: ConflictClassDto,
    pub reason: ConflictSkipReasonDto,
    pub audience: ConflictSkipAudienceDto,
}

impl From<domain::SkippedBlock> for ConflictScanSkippedDto {
    fn from(value: domain::SkippedBlock) -> Self {
        // `needs()` runs before `reason` moves, so the grouping is the
        // engine's function, not a restated match.
        let audience = value.reason.needs();
        Self {
            region: value.region.into(),
            class: value.class.into(),
            reason: value.reason.into(),
            audience: audience.into(),
        }
    }
}

/// Why a conflicted file produced no rows at all — every arm is a refusal
/// that already has an engine `message_key`; this enum only names which lane
/// refused. Split from the domain's `FileScan::Unreadable` (which carries only
/// `ConflictParseError`) because the session lane refuses *before* the domain
/// is ever asked, and "the editor would not open it" is a different sentence
/// from "git's markers are broken".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ConflictScanRefusalDto {
    /// `edit.refuse.binary` — NUL in the bytes; no text to scan.
    NotText,
    /// `edit.refuse.encoding` — not valid UTF-8; the no-conversion promise
    /// forbids decoding it here.
    NotUtf8,
    /// `edit.refuse.lone_cr` — CR line breaks make every line number lie.
    LoneCr,
    /// `edit.refuse.large` — past the viewer's byte budget. `size` is the
    /// measured byte length; the byte-edit gate (`LARGE_FILE_BYTES`, 1 MiB)
    /// fires long before 2^53, so the value is exact as an f64 (repo-wide
    /// numeric rule).
    TooLarge {
        #[specta(type = f64)]
        size: u64,
    },
    /// Symlink/directory/special file — there are no worktree bytes to scan.
    NotFile,
    /// The path is in the conflicted index but has no worktree file (e.g. a
    /// deleted-by-one-side conflict row); there is nothing to preview.
    Missing,
    /// `conflict.unterminated` / `conflict.malformed` — the domain read the
    /// text but the marker structure is broken (domain `FileScan::Unreadable`).
    Damaged { message_key: String },
    /// The read lane itself failed (OS error, unsupported lane). `code` and
    /// `message_key` are the engine's own; context folded into the row so a
    /// dead file still cannot be mistaken for a clean one.
    ReadFailed { code: String, message_key: String },
}

/// One conflicted file's row (`domain::FileScan`, extended with the
/// session-lane refusal arms above). Tagged union so an unknown tag fails
/// loudly in the TS `switch` rather than as `undefined` (lfs.rs posture).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ConflictScanFileDto {
    /// A file the parse could read; its blocks are exactly the two lists.
    Scanned {
        path: String,
        style: ConflictStyleDto,
        candidates: Vec<ConflictScanCandidateDto>,
        skipped: Vec<ConflictScanSkippedDto>,
    },
    /// A file that produced no rows, with the typed reason it did not.
    /// `reason` stays a nested object rather than a `#[serde(flatten)]`: the
    /// inner refusal is itself internally tagged with `type`, and flattening
    /// two `type` tags into one map would have the inner one overwrite the
    /// outer — the panel reads `type == "unreadable"` first, then
    /// `reason.type` for the which-lane.
    Unreadable {
        path: String,
        reason: ConflictScanRefusalDto,
    },
}

impl ConflictScanFileDto {
    /// The row's path, whichever arm it is. The session lane needs it to keep
    /// refusal rows and scan rows in the domain's single path order (the
    /// domain sorts by `RepoPath::as_str`; one merged sort keeps the panel a
    /// plain list render).
    pub fn path(&self) -> &str {
        match self {
            Self::Scanned { path, .. } | Self::Unreadable { path, .. } => path,
        }
    }
}

impl From<domain::FileScan> for ConflictScanFileDto {
    fn from(value: domain::FileScan) -> Self {
        match value {
            domain::FileScan::Scanned(file) => Self::Scanned {
                path: file.path.as_str().to_string(),
                style: file.style.into(),
                candidates: file.candidates.into_iter().map(Into::into).collect(),
                skipped: file.skipped.into_iter().map(Into::into).collect(),
            },
            domain::FileScan::Unreadable { path, error } => Self::Unreadable {
                path: path.as_str().to_string(),
                reason: ConflictScanRefusalDto::Damaged {
                    message_key: error.message_key().to_string(),
                },
            },
        }
    }
}

/// The header numbers (`domain::ScanTotals`), projected from the domain's
/// tally for the set the domain actually parsed. The session lane adds its
/// pre-scan refusals into [`Self::files_unreadable`] (see the lane's comment),
/// so the header always describes exactly the rows on the wire — and is never
/// recomputed from a (possibly clipped) list.
///
/// Width basis: every count is `u32`. The counts count files and blocks
/// already inside a worktree status listing whose bounded payloads this
/// engine ships (status caps paths at 100-row stories and file sizes at
/// 1 MiB/1 GiB ceilings); a scan whose block count exceeded `u32::MAX` could
/// not have been read by any lane that produced it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictScanTotalsDto {
    pub files_scanned: u32,
    pub files_unreadable: u32,
    pub files_with_candidates: u32,
    pub candidate_blocks: u32,
    pub skipped_blocks: u32,
}

impl From<domain::ScanTotals> for ConflictScanTotalsDto {
    fn from(value: domain::ScanTotals) -> Self {
        Self {
            files_scanned: value.files_scanned as u32,
            files_unreadable: value.files_unreadable as u32,
            files_with_candidates: value.files_with_candidates as u32,
            candidate_blocks: value.candidate_blocks as u32,
            skipped_blocks: value.skipped_blocks as u32,
        }
    }
}

/// The full answer to one batch scan (session `conflict_scan_batch`). The
/// sealed marker leads the struct for the same reason the domain puts
/// `not_applied` first: it qualifies every field after it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictScanDto {
    pub not_applied: ConflictNotAppliedDto,
    /// One row per *covered* conflicted file, sorted by path (the domain's
    /// order, kept through the merge with the session lane's refusal rows).
    /// Coverage is [`plan_scan_coverage`]'s decision; this vector is only its
    /// display.
    pub files: Vec<ConflictScanFileDto>,
    /// Header numbers for the covered set (the domain's tally of the files it
    /// actually parsed — never recomputed from any clip above).
    pub totals: ConflictScanTotalsDto,
    /// How many conflicted files the scope contains in total — the
    /// denominator of the truncation tail. Differs from `files.len()` exactly
    /// when `files_truncated` is set, or when an explicit selection named
    /// only part of the conflicted set.
    pub conflicted_files_total: u32,
    /// Self-report: the covered set was cut to [`SCAN_FILES_MAX`]; `totals`
    /// describe the covered subset, not the whole repo. The panel must render
    /// a "scanned the first 100 of N" tail from this, never infer
    /// completeness from list length.
    pub files_truncated: bool,
}

/// Plan which conflicted files one batch scan will cover, given the caller's
/// optional selection. Lives here (next to [`SCAN_FILES_MAX`], the number it
/// implements) so the scope rule, the cap and the self-report flag are one
/// tested story the session lane only executes.
///
/// * `conflicted`: the repo's conflicted paths, any order (sorted here).
/// * `selection`: paths the caller explicitly named, already validated and
///   normalized. Their intersection with `conflicted` is covered in full —
///   refusing a selection the user explicitly made would silently shrink
///   their own request. A selected path that is *not* conflicted is out of
///   this entry's jurisdiction (it lists conflict candidates), so it names no
///   row; the row count vs. [`ConflictScanDto::conflicted_files_total`] makes
///   that omission visible.
/// * No selection: cover the whole conflicted set, cut to [`SCAN_FILES_MAX`].
///   The cut happens *before the reads* — with a cap the whole point of which
///   is bounding the work, reading every file and displaying 100 would pay
///   the cost the cap exists to refuse.
///
/// Returns the covered paths in display order (by path, the order the domain
/// row list keeps) and whether anything fell off the back (`files_truncated`
/// verbatim — the flag the panel renders, never inferred from list length).
pub fn plan_scan_coverage(
    conflicted: &std::collections::BTreeSet<String>,
    selection: Option<&std::collections::BTreeSet<String>>,
) -> (Vec<String>, bool) {
    let covered: Vec<String> = match selection {
        Some(selected) => conflicted
            .iter()
            .filter(|path| selected.contains(*path))
            .cloned()
            .collect(),
        None => conflicted.iter().take(SCAN_FILES_MAX).cloned().collect(),
    };
    // Truncation is the cap falling, which only the repo-wide path can do.
    // A selection covering less than the whole conflicted set is the caller's
    // own scope, not the engine dropping rows — flagging it would let the
    // panel say "showing the first 100 of 250" about a request for one file.
    let truncated = selection.is_none() && covered.len() < conflicted.len();
    (covered, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::conflict_scan::{scan_simple_conflicts, ConflictScanInput, SkipReason};
    use crate::domain::ids::RepoPath;

    fn api_input<'a>(path: &str, text: &'a str) -> ConflictScanInput<'a> {
        ConflictScanInput {
            path: RepoPath::from_git_output(path),
            text,
        }
    }

    fn json(value: &impl Serialize) -> serde_json::Value {
        serde_json::to_value(value).expect("scan DTOs must serialize")
    }

    /// Fixture bytes copied verbatim from the domain's test block (same
    /// marker shapes, git 2.56.0 diff3 output), so the wire mirror is pinned
    /// against the same ground truth the domain tests are.
    const SIMPLE: &str =
        "a1\n<<<<<<< o.txt\nOB1\nb2\n||||||| b.txt\nb1\nb2\n=======\nb1\nTB2\n>>>>>>> t.txt\nc1\n";
    const TWO_WAY: &str = "top\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feature\nafter\n";
    const ONE_SIDE: &str = "top\n<<<<<<< HEAD\nOB1\nb2\n||||||| merged common ancestors\nb1\nb2\n=======\nb1\nb2\n>>>>>>> br\nend\n";
    const HARD: &str = "<<<<<<< H\nx\n||||||| b\ngone\n=======\ny\n>>>>>>> T\n";

    fn probe_preview_lines(text: &str) -> BlockPreviewDto {
        let report = scan_simple_conflicts(&[api_input("p.txt", text)]);
        match &report.files[0] {
            domain::FileScan::Scanned(file) => file.candidates[0].preview.clone().into(),
            other => panic!("expected a scanned candidate, got {other:?}"),
        }
    }

    #[test]
    fn conflict_scan_wire_shape_is_the_house_serde_shape() {
        // camelCase fields, snake_case tags, sealed literal, and the skip
        // vocabulary keeping one `type` word per refusal.
        let report = scan_simple_conflicts(&[
            api_input("a/core.rs", &format!("{SIMPLE}{ONE_SIDE}")),
            api_input("z/hard.rs", HARD),
        ]);
        let files: Vec<ConflictScanFileDto> = report.files.into_iter().map(Into::into).collect();
        let value = json(&files[0]);
        assert_eq!(value["type"], "scanned");
        assert_eq!(value["style"], "with_base");
        let candidate = &value["candidates"][0];
        assert_eq!(candidate["region"]["start"], 1);
        assert_eq!(candidate["class"]["type"], "simple_both_sides");
        assert_eq!(candidate["resolution"], "both");
        assert_eq!(candidate["preview"]["beforeLines"], 10);
        assert_eq!(candidate["preview"]["afterLines"], 4);
        assert_eq!(candidate["preview"]["previewTruncated"], false);
        assert!(
            candidate["preview"].get("damaged").is_none(),
            "no damaged key when none: {candidate}"
        );
        let skipped = &value["skipped"][0];
        assert_eq!(skipped["reason"]["type"], "decided_by_batch_lane");
        assert_eq!(skipped["reason"]["take"], "ours");
        assert_eq!(skipped["audience"], "batch_button");
        let hard = json(&files[1]);
        assert_eq!(hard["skipped"][0]["reason"]["type"], "conflicting");
        assert_eq!(hard["skipped"][0]["audience"], "human");
    }

    #[test]
    fn conflict_scan_empty_input_is_an_empty_honest_report() {
        // 无冲突仓库: scan of zero inputs is the empty report, and the sealed
        // marker still rides — the DTO cannot express "applied".
        let report = scan_simple_conflicts(&[]);
        assert_eq!(report.not_applied, domain::NotApplied::SEALED);
        let dto = ConflictScanDto {
            not_applied: report.not_applied.into(),
            files: Vec::new(),
            totals: report.totals.into(),
            conflicted_files_total: 0,
            files_truncated: false,
        };
        let value = json(&dto);
        assert_eq!(value["notApplied"], "sealed");
        assert_eq!(value["files"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["totals"]["filesScanned"], 0);
        assert_eq!(value["filesTruncated"], false);
    }

    #[test]
    fn conflict_scan_unreadable_file_keeps_its_message_key() {
        // A lone open marker: domain refuses to structure it; the row carries
        // the existing `conflict.malformed` key, no new i18n debt.
        let report = scan_simple_conflicts(&[api_input("z/broken.rs", "<<<<<<< HEAD\nours\n")]);
        let dto: ConflictScanFileDto = report.files[0].clone().into();
        let value = json(&dto);
        assert_eq!(value["type"], "unreadable");
        assert_eq!(value["path"], "z/broken.rs");
        // The refusal tag rides nested under `reason` (see the arm doc for
        // why the two `type` tags must not share one map).
        assert_eq!(value["reason"]["type"], "damaged");
        assert_eq!(value["reason"]["messageKey"], "conflict.malformed");
        // And the header still counts it: files_unreadable, not silence.
        let totals: ConflictScanTotalsDto = report.totals.into();
        assert_eq!(totals.files_unreadable, 1);
        assert_eq!(totals.files_scanned, 0);
    }

    #[test]
    fn conflict_preview_truncation_never_moves_a_count() {
        // A SimpleBothSides block whose adoption is huge. The shape must keep
        // every base line surviving (classify's rule), so `ours` starts with
        // the base lines and then runs 2998 filler lines: Both = ours(3000)
        // ++ theirs(2) = 3002 adopted lines, well past PREVIEW_LINES_MAX.
        let mut ours_lines: Vec<String> = vec!["b0".into(), "b1".into()];
        ours_lines.extend((0..2998).map(|i| format!("o{i}")));
        let ours: String = ours_lines.iter().map(|line| format!("{line}\n")).collect();
        let text = format!("<<<<<<< H\n{ours}||||||| b\nb0\nb1\n=======\nb0\nt1\n>>>>>>> T\n");
        let preview = probe_preview_lines(&text);
        assert!(preview.preview_truncated, "3002 > 2048 must self-report");
        assert_eq!(preview.resolved.len(), PREVIEW_LINES_MAX);
        assert_eq!(preview.resolved_lines, 3002);
        assert_eq!(
            preview.after_lines, 3002,
            "after_lines is the full count, not the clip"
        );
        assert_eq!(preview.before_lines, 3008);
        // And the report totals around it are untouched by the projection:
        // truncation happened only inside one display field.
        let report = scan_simple_conflicts(&[api_input("p.txt", &text)]);
        let totals: ConflictScanTotalsDto = report.totals.into();
        assert_eq!(totals.candidate_blocks, 1);
        assert_eq!(totals.files_with_candidates, 1);
    }

    #[test]
    fn conflict_file_cap_plans_coverage_and_self_reports() {
        use std::collections::BTreeSet;
        let conflicted: BTreeSet<String> = (0..250).map(|i| format!("f{i:03}.rs")).collect();
        // No selection: exactly the cap is not truncation, past it self-reports.
        let small: BTreeSet<String> = (0..100).map(|i| format!("f{i:03}.rs")).collect();
        let (covered, truncated) = plan_scan_coverage(&small, None);
        assert_eq!(covered.len(), 100);
        assert!(!truncated, "exactly the cap is not truncation");
        let (covered, truncated) = plan_scan_coverage(&conflicted, None);
        assert_eq!(covered.len(), SCAN_FILES_MAX);
        assert!(
            truncated,
            "past the cap must self-report, never silently drop"
        );
        assert_eq!(
            covered.first().map(String::as_str),
            Some("f000.rs"),
            "path order"
        );
        // Explicit selection: intersected, never capped, even when the caller
        // named more files than the cap would allow — shrinking a selection
        // the user made is refusing the request, not bounding the work.
        let selection: BTreeSet<String> = conflicted.iter().cloned().collect();
        let (covered, truncated) = plan_scan_coverage(&conflicted, Some(&selection));
        assert_eq!(covered.len(), 250);
        assert!(!truncated);
        // A selection with nothing conflicted in it covers nothing — and says
        // so as an empty plan, not as an error or a repo-wide fallback.
        let unrelated: BTreeSet<String> = ["clean.rs".to_string()].into_iter().collect();
        let (covered, truncated) = plan_scan_coverage(&conflicted, Some(&unrelated));
        assert!(covered.is_empty());
        assert!(
            !truncated,
            "the caller got exactly what they asked for: nothing conflicted"
        );
    }

    #[test]
    fn conflict_skip_audience_projects_all_three_classes() {
        // Human and BatchButton come out of a real scan; Refused's only
        // producer (SkipReason::OracleRefusal) is unreachable through
        // scan_simple_conflicts today (domain doc: simple_resolution *is* the
        // class test), so the honest way to pin its projection is the direct
        // one: the enum arm exists, needs() says Refused, From carries it.
        let report = scan_simple_conflicts(&[
            api_input("hard.rs", HARD),
            api_input("core.rs", &format!("{SIMPLE}{ONE_SIDE}")),
            api_input("two.txt", TWO_WAY),
        ]);
        let mut audiences: Vec<ConflictSkipAudienceDto> = Vec::new();
        let mut without_base_to_human = false;
        for file in &report.files {
            if let domain::FileScan::Scanned(file) = file {
                for skipped in &file.skipped {
                    audiences.push(skipped.reason.needs().into());
                    if matches!(skipped.reason, SkipReason::WithoutBase) {
                        without_base_to_human = true;
                    }
                }
            }
        }
        assert!(audiences.contains(&ConflictSkipAudienceDto::Human));
        assert!(
            without_base_to_human,
            "the base-less two-way block says without_base"
        );
        assert!(audiences.contains(&ConflictSkipAudienceDto::BatchButton));
        assert!(
            !audiences.contains(&ConflictSkipAudienceDto::Refused),
            "unreachable by scan today"
        );
        assert_eq!(
            ConflictSkipAudienceDto::from(SkipReason::OracleRefusal.needs()),
            ConflictSkipAudienceDto::Refused
        );
        assert_eq!(
            json(&ConflictSkipReasonDto::from(SkipReason::OracleRefusal))["type"],
            "oracle_refusal"
        );
    }

    #[test]
    fn the_preview_budget_is_the_arithmetic_it_claims() {
        // Pattern copied from lfs_fetch's same-named pin: the constant's doc
        // is a derivation, so its arithmetic is asserted here.
        const MESSAGE_BUDGET_BYTES: usize = 1_048_576; // DESIGN 4.12.4 「单条消息上限 1MB」
        const WORST_LINE_BYTES: usize = 256; // 120-char line × 2-byte UTF-8 × 2-char escape + quotes/comma
        assert_eq!(
            PREVIEW_LINES_MAX,
            MESSAGE_BUDGET_BYTES / WORST_LINE_BYTES / 2
        );
        assert_eq!(
            PREVIEW_LINES_MAX * WORST_LINE_BYTES,
            MESSAGE_BUDGET_BYTES / 2,
            "one full preview quota is exactly half the message budget"
        );
    }
}
