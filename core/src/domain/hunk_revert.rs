//! Hunk-grain revert decision (DESIGN.md D94 ①: the missing baseline adjudication).
//!
//! The 「Revert Hunk…」 row on the HEAD-vs-worktree diff panel was deliberately
//! disabled — 「丢弃 hunk 刻意不做（不是遗忘）… "丢这个 hunk"有两种读法，选错那种就是
//! 静默毁工作，需要自己的基准裁定」. This module *is* that ruling, expressed as a
//! pure function: bytes in, decision out. It writes nothing, spawns nothing, and
//! knows nothing of git — the caller owns paths, snapshots and the actual worktree
//! write, exactly like [`crate::domain::restore`] leaves every spawn to its session
//! lane.
//!
//! # The adjudication: which baseline makes the button mean what the panel shows
//!
//! **Rule: revert a hunk = make the worktree hold the HEAD side of the selected
//! hunks of the recomputed `diff(HEAD, worktree)`, touching only the worktree;
//! the index is never written.** A hunk the panel shows has `-` lines from HEAD
//! and `+` lines from the worktree; "revert this hunk" can only honestly mean
//! "the `+` lines go away and the `-` lines come back" — that is the HEAD
//! baseline by definition. The index reading ("collapse to the index") answers a
//! different question and silently keeps `+` lines the panel showed as additions.
//!
//! Measured (git 2.56.0.windows.2, `.tmp/m99-hunkrevert/out.log`), one file whose
//! single displayed hunk is half-staged (index `S4`, worktree `S4`+`X6`, status
//! `MM`):
//!
//! - `git restore --worktree --source=HEAD -- a.txt` (HEAD baseline) wrote HEAD's
//!   bytes and left the index at `S4` (out.log lines 15-16: `index=[…S4…]`,
//!   `worktree=[…l4…l6…]`) — the staged half survives as a *committable* staged
//!   change (`staged_survives=1 1`, line 58) while the worktree shows exactly the
//!   reversal the panel depicted. Nothing is destroyed; the user is left with a
//!   loud `MM` row whose unstaged half now points *back at* the staged half.
//! - `git restore --worktree -- a.txt` (index baseline) left `S4` in the file
//!   (out.log line 30) even though the panel showed `S4` as a worktree-side
//!   `+` line — the button visibly failed to revert the selected hunk.
//! - `git checkout HEAD -- a.txt` destroyed the staged `S4` *from the index* as
//!   well (out.log line 62: `index=[…l4…]`) — "stages/overwrites what it writes",
//!   the port note this confirms. Forbidden as a revert lane.
//! - The whole-file rollback shape (force HEAD tree + index reset, the
//!   `git restore --source=HEAD --staged --worktree` twin of `rollback_paths`)
//!   wiped the staged half too (out.log line 73) — the D95 ④ trap, so a hunk
//!   revert must not degenerate into it even when every hunk is selected.
//!
//! The half-staged case is therefore not a reason to refuse the HEAD baseline —
//! it is the reason the decision is *split*: an overlap between the reverted
//! region and a staged region turns the answer into
//! [`HunkRevertDecision::NeedsConfirmation`], because after this write the file
//! will disagree with the index *inside* the hunk the user is looking at (the
//! staged `S4` survives in the index while the file goes back to `l4`). That is
//! legal and recoverable (probe: `staged_survives=1 1`), but it is exactly the
//! "选错那种就是静默毁工作" surprise, so the engine asks instead of assuming —
//! mirroring how [`crate::domain::restore::assess`] keeps confirmation out of
//! refusals and out of silent executes.
//!
//! # Why the projection reuses `project_hunks` with a complemented keep-set
//!
//! [`crate::domain::hunk_grain::project_hunks(base, target, keep)`] rebuilds
//! "base + the kept hunks of `diff(base, target)`". Reverting selects *HEAD-side*
//! content, so the call is `project_hunks(head, worktree, complement_of_selected)`
//! — every non-selected hunk keeps the worktree side (kept ⇒ target adopted),
//! every selected hunk stays on the HEAD side. The orientation stays
//! `diff(HEAD, worktree)`, which is *the panel's own numbering*: flipping base and
//! target to "start from the worktree" would number hunks over
//! `diff(worktree, HEAD)`, where context merging happens in worktree coordinates
//! and can merge two panel-hunks into one (a wide HEAD-side deletion collapses
//! the worktree-side gap to zero) — the indices the user clicked would address
//! different text. `stage_hunks` carrying its own copy of this walk is precisely
//! how the two directions drifted apart on the tail-newline rule (session.rs
//! records it; hunk_grain's module doc owns the rule); one mechanism, one walk.
//!
//! The complement is empty when *every* hunk is selected; `project_hunks`
//! answers that with `Unchanged` ("the projection is base by definition"), and
//! here "base" is HEAD — i.e. the worktree must become HEAD verbatim. That is a
//! real write, reported as `RevertPlan::full_revert` so the caller can tell
//! "revert-everything selected" apart from "the selection changed nothing"
//! ([`HunkRevertDecision::ChangedNothing`]) instead of letting one degrade into
//! the other. It is still not the rollback lane: the index stays untouched.
//!
//! # Why writes to the *worktree* gate on byte-faithfulness
//!
//! `split_lines` decodes lossily (`from_utf8_lossy`) and strips `\r`;
//! `join_projected` re-emits `\n` only. For the staging lanes that is correct —
//! blob bytes are normalized content. A revert writes into the *worktree file*
//! the user opened in an editor, where endings and bytes are real bytes, so the
//! [`crate::domain::editable`] rule — refuse rather than approximate — reads:
//! a side is accepted only when it decodes as strict UTF-8 *and* its
//! terminators are uniform (every break the same `\r\n`, or no `\r` at all).
//! Mixed endings or a lone `\r` stay refused under `revert.lossy_bytes`: the
//! differ strips one trailing `\r` per line and its join only knows `\n`, so
//! for those files it has no honest per-line answer at all. A uniform-CRLF file
//! — the state Git for Windows *ships* (`core.autocrlf=true` in
//! `/etc/gitconfig`, so blob LF + worktree CRLF is normal, which is exactly
//! what the old refuse-on-any-`\r` rule turned off for most real files) — is
//! accepted: the projection runs over the LF-normalized line model as before
//! and the result is re-emitted joined with the file's own terminator, the tail
//! rule unchanged: the side that supplied the last line still decides whether
//! the file ends with a terminator, so a HEAD side without one does not gain
//! one, and untouched lines keep their bytes.
//!
//! Basis: `.tmp/hreol/out.log` (git 2.56.0.windows.2; empty global/system
//! config, `GIT_DIR`/`GIT_WORK_TREE`/`GIT_ATTR_INDEX`/`GIT_CONFIG_PARAMETERS`
//! unset, `LC_ALL=C`). Probe B — repo-local `core.autocrlf=true` (the
//! Git-for-Windows `/etc/gitconfig` shape), LF blob, hand-written
//! uniformly-CRLF worktree: `git restore --worktree --source=HEAD -- f` left
//! `CRLF=14 bareLF=0 bytes=70` before and after, hex `6c30 310d 0a6c 3032
//! 0d0a…6c31 340d 0a` — the restored HEAD lines came back as CRLF, matching
//! the file, not the blob's LF. Probe B2 (region-scoped: `git apply -R` of one
//! hunk) agrees: the reverted line is back to HEAD's text, the file stays
//! `CRLF=14 bareLF=0`, no LF restripe anywhere. Probe C (mixed worktree,
//! `CRLF=13 bareLF=1`): restore *flattens* the file to uniform CRLF — no
//! per-line answer exists, which is the refusal's subject. Probe A (autocrlf
//! unset — the isolation floor, where restore writes the blob verbatim) and
//! probe D (uniform LF, stays LF) bound the rule; the accepted lane follows the
//! *file's* uniform terminator because the write lands in the editor-visible
//! file and this layer never sees checkout config.
//!
//! # Why the freshness gate compares a token and not bytes (D101)
//!
//! The write must prove the file still holds the bytes the panel rendered. The
//! panel's hunks come from a `diff_scope(HeadToWorktree)` read, so the only
//! bytes that can honestly vouch for the view are the bytes *that* read
//! returned — and the session mints [`HunkRevertInput::viewed_token`] from
//! exactly those bytes, the same stateless blob hash the save lane re-mints from
//! disk (`save_gate` in [`crate::domain::ignore`] is the pure equality this
//! mirrors). The UI could in principle ship the viewed bytes and this layer
//! could compare them, but that puts a whole file on the wire per click and
//! copies it again per keystroke of the confirmation — for a check that is one
//! hash either way. `None` means the caller cannot vouch at all: the gate
//! weakens to the hunk-index range check instead of silently passing, and
//! because the session always passes `Some(..)`, every real lane keeps the
//! strict comparison.

use crate::domain::diff::{ContentStatus, FileDiff, WhitespaceStrategy};
use crate::domain::eol::{ensure_crlf, inspect_worktree, WorktreeEol};
use crate::domain::hunk_grain::{project_hunks, HunkProjection};
use std::collections::BTreeSet;

/// Everything `assess` reads. All four byte slots are `Option` because "absent"
/// is a repository fact the caller knows and this layer must be able to express:
/// no HEAD side (new file), no index side (staged deletion / untracked), no
/// worktree side (deleted on disk). The booleans are likewise caller-supplied
/// status facts (conflict stage present, rename detected, submodule gitlink) —
/// none of them is derivable from bytes, and inventing a byte heuristic for a
/// gitlink (whose content *is* an OID, not a blob) is how a revert ends up
/// "reverting" a submodule pointer through a fake file.
#[derive(Clone, Copy, Debug)]
pub struct HunkRevertInput<'a> {
    /// The blob HEAD holds for the path, `None` when the path is new.
    pub head: Option<&'a [u8]>,
    /// The blob the index holds, `None` when the path has no index stage.
    pub index: Option<&'a [u8]>,
    /// The bytes on disk, `None` when the file is deleted in the worktree.
    pub worktree: Option<&'a [u8]>,
    /// The content token of the worktree bytes the panel actually diffed against
    /// HEAD when it drew the hunk list the selection comes from — minted by the
    /// caller from the *same* read that produced those hunks, so this gate
    /// answers "is the file still what the user clicked in" rather than "did any
    /// byte ever change". `None` = the caller cannot vouch for the view, which
    /// weakens the staleness verdict to the range check alone (and says so by
    /// omitting it); the session lane always passes `Some(..)`.
    pub viewed_token: Option<&'a str>,
    /// The content token of `worktree` as just re-read, minted by the caller
    /// with the *same* stateless function as `viewed_token` (the git2 lane:
    /// `blob_token`) — this layer only compares the two strings, the way
    /// [`crate::domain::ignore::save_gate`] compares the ignore-file tokens.
    /// `Some(viewed)` with `None` here fails the gate: a caller that vouches
    /// for the view but cannot hash the present bytes is not vouching for
    /// anything.
    pub worktree_token: Option<&'a str>,
    /// The path carries conflict stages (index entries 1/2/3).
    pub unmerged: bool,
    /// Status reported the path as a rename.
    pub renamed: bool,
    /// The path is a submodule gitlink.
    pub gitlink: bool,
    /// 0-based hunk indices into the panel's `diff(HEAD, worktree)` listing.
    pub selected: &'a BTreeSet<usize>,
    /// The viewer's whitespace strategy, `None` meaning "Do not ignore" — the
    /// same posture the read side takes (`unwrap_or(DoNotIgnore)`).
    pub display: Option<WhitespaceStrategy>,
    /// Context the panel rendered with; hunk indices only mean something
    /// against the same `context` they were drawn with.
    pub context: usize,
}

/// One HEAD-line range: `start` is the hunk's own 1-based `left_start` (for a
/// zero-count insertion, its 0-based insertion point), `count` its
/// `left_count`. Region *arithmetic* normalizes both spellings to half-open
/// 0-based spans; keeping the header spelling in the plan lets the UI re-quote
/// `@@ -N,M @@` numbers the user saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineRegion {
    pub start: u32,
    pub count: u32,
}

impl LineRegion {
    /// Half-open 0-based HEAD-line span. A zero-count insertion has an *empty*
    /// span at its insertion point — it touches neighbours but covers no line.
    fn span(self) -> (u64, u64) {
        if self.count == 0 {
            (self.start as u64, self.start as u64)
        } else {
            let start = (self.start as u64).saturating_sub(1);
            (start, start + u64::from(self.count))
        }
    }

    /// Overlap with conservative touching for insertions: a zero-count region
    /// counts as overlapping any region it touches, because "the staged change
    /// is inserted exactly where this revert rewrites text" is a boundary the
    /// user should see, and a false confirmation is cheap while a false "no
    /// overlap" hides one.
    fn overlaps(&self, other: &LineRegion) -> bool {
        let (a0, a1) = self.span();
        let (b0, b1) = other.span();
        if self.count == 0 || other.count == 0 {
            a0 <= b1 && b0 <= a1
        } else {
            a0 < b1 && b0 < a1
        }
    }
}

/// What the worktree must become, plus the facts the confirmation dialog quotes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertPlan {
    /// The exact bytes to write to the worktree file.
    pub bytes: Vec<u8>,
    /// HEAD-side regions being reverted (the selected hunks), in hunk order.
    pub revert_regions: Vec<LineRegion>,
    /// HEAD-side regions where the index already differs from HEAD. Non-empty
    /// ones *overlapping* `revert_regions` are what triggered
    /// [`HunkRevertDecision::NeedsConfirmation`]; they are listed even when they
    /// sit elsewhere, because "you also have staged work in this file" is true
    /// either way and the dialog is the place to say it.
    pub staged_regions: Vec<LineRegion>,
    /// The subset of `staged_regions` that overlaps a reverted region, in
    /// `staged_regions` order. The dialog quotes these numbers as *the* reason it
    /// is asking, which is why they are computed here rather than re-derived by
    /// the caller: [`LineRegion::overlaps`] carries the insertion-touching rule,
    /// and a second implementation on the far side of IPC would be free to
    /// disagree with it — exactly the split that made the two stage lanes drift
    /// on the tail-newline rule.
    pub overlapping_staged: Vec<LineRegion>,
    /// Every hunk was selected, so `bytes` is HEAD verbatim. A distinguishable
    /// outcome, not a special case to hide: the caller may want to offer the
    /// whole-file affordances instead, and it is *not* the rollback lane —
    /// `full_revert` still never proposes touching the index (D95 ④).
    pub full_revert: bool,
}

/// Refusals: states where no hunk revert runs, whatever the user answers. The
/// theme is the restore.rs one — each is a case where the naive write would
/// "succeed" and destroy or lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevertRefusal {
    /// Conflict stages exist. `git apply --cached -R` measured rc 0 while
    /// flattening stages 1/2/3 (D94 H arm); the engine must not be smarter at
    /// picking "a" side than git is at keeping the stages it refuses to name.
    Unmerged,
    /// A rename pairs two paths; the panel's `-` side lives under the *old*
    /// name, so a hunk write under the new name would edit one side of a
    /// content pairing the revert cannot keep coherent.
    Rename,
    /// A gitlink's content is an OID, not a blob; there are no lines to project
    /// and "reverting" the pointer is a submodule operation, not a file edit.
    Gitlink,
    /// No HEAD side exists, so there is no `-` half of any hunk to restore —
    /// "revert" has no meaning before the file's first commit. The escape hatch
    /// is discarding the whole file (untracked lane), not a hunk.
    NewFile,
    /// The file is gone in the worktree. Hunk-grain revert needs a base to
    /// rebuild from; restoring the file is the whole-file lane's job, and
    /// silently resurrecting a deleted file from a hunk click is a surprise.
    WorktreeMissing,
    /// Binary or oversized on either side — the same [`ContentStatus`] sniff the
    /// unstage lane applies to both sides (NUL in the first 8000 bytes / > 1 MiB).
    /// The panel shows a notice, not hunks, so any selection is fiction anyway;
    /// the gate is there because the engine lane is reachable without the panel.
    NonText,
    /// The bytes would not survive the differ's line model unchanged: a
    /// strict-UTF-8 failure (`from_utf8_lossy` would rewrite bytes with
    /// U+FFFD) or terminators that are not uniform — mixed `\n`/`\r\n`, or a
    /// lone `\r` (the differ strips one trailing `\r` per line and its join
    /// only knows `\n`, so no re-emission reproduces such a file; probe C in
    /// the module doc: even git's own restore flattens it). A *uniform*-CRLF
    /// side is accepted and re-emitted with its own terminator — module doc.
    /// Same remediation, same key: the repair is still whole-file rollback or
    /// editing the lines by hand.
    LossyEncoding,
    /// The panel's whitespace display does not reproduce the strict hunk
    /// partition — the session lane gates the staging paths the same way (see
    /// `require_honest_hunk_partition`): equal hunk *counts* hide an erased
    /// hunk, merged/split hunks, and whitespace-only lines demoted to Context,
    /// and each shifts what the clicked index addresses. Only whole-`FileDiff`
    /// equality between the displayed and the strict recomputation blocks all
    /// three.
    WhitespaceDisplayMismatch,
}

impl RevertRefusal {
    /// Engine message keys. The rule is the one `stage.binary`'s comment states:
    /// a refusal sentence's job is to name the repair, and a repair named for the
    /// wrong direction is a lie even when the diagnosis is right. So a key is
    /// reused only where the whole sentence holds for this lane —
    /// `stage.unmerged_path` ("no hunk can be moved in or out. Resolve the conflicts
    /// first") does. The four states whose staging sentence ends in "Unstage the
    /// whole file instead" get `revert.*` siblings: on a row labelled 「Revert
    /// Hunk」 that ending sends the user to a different command, and `unstage.rename`
    /// in particular would tell someone who clicked Revert to go Unstage a file they
    /// never said was staged. `stage.whitespace_display_mismatch` cannot be reused
    /// either: it reports that "nothing was changed in the staging area", and this
    /// lane writes the worktree, so the one thing that sentence states about the
    /// aftermath is false here.
    pub const fn message_key(self) -> &'static str {
        match self {
            Self::Unmerged => "stage.unmerged_path",
            Self::Rename => "revert.rename",
            Self::Gitlink => "revert.gitlink",
            Self::NewFile => "revert.new_file",
            Self::WorktreeMissing => "revert.worktree_missing",
            Self::NonText => "revert.binary",
            Self::LossyEncoding => "revert.lossy_bytes",
            Self::WhitespaceDisplayMismatch => "revert.whitespace_display_mismatch",
        }
    }
}

/// The decision. The variants are answers the caller acts on differently —
/// refuse (say why), ask (say what is at stake), write (write these bytes), or
/// answer "nothing happened" — so they must not collapse into `Option<Vec<u8>>`
/// (which would report ChangedNothing as a write and NeedsConfirmation as a
/// refusal in disguise or vice versa).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HunkRevertDecision {
    /// No hunk selected. A fact about the request, checked before any content:
    /// the UI disables the row in this state, but the same call is reachable
    /// from a shortcut with a lost selection, and "revert nothing" must never
    /// be silently reinterpreted as "revert everything".
    EmptySelection,
    /// A state where the write must not run at all — see [`RevertRefusal`].
    Refused { refusal: RevertRefusal },
    /// A clicked index is outside the freshly recomputed `diff(HEAD, worktree)`.
    /// The stale-selection verdict the staging lanes already use: never clamped,
    /// never dropped — the panel is showing a different file state than this
    /// call can see, and guessing which hunk the user meant is how a revert
    /// destroys unselected work.
    Stale { requested: usize, present: usize },
    /// The worktree's content token no longer matches the token the panel diffed
    /// (the caller vouches via [`HunkRevertInput::viewed_token`]). Checked before
    /// the range check because it explains it: content moved, so indices may well
    /// still be in range while addressing different text — a byte-identical diff
    /// would be luck. Repair: refresh the panel.
    StaleView,
    /// The write would produce the bytes that are already there. Defensive: the
    /// gates above make this unreachable on strict, byte-faithful sides (every
    /// hunk carries a real difference), and it exists so "identical bytes" can
    /// never be reported as a write or a success toast. It is *not*
    /// `EmptySelection` and not the full-revert outcome.
    ChangedNothing,
    /// Write `plan.bytes` to the worktree, leave the index alone.
    Write(RevertPlan),
    /// The reverted region overlaps staged content: the write is legal and
    /// destroys nothing (probe: the staged half survives in the index), but it
    /// leaves the file disagreeing with the index *inside* the hunk on screen —
    /// the two readings of D94 ① visibly disagree here, so the engine asks.
    /// Re-call with `confirm = true` after the user accepts to get
    /// [`HunkRevertDecision::Write`] with the same plan.
    NeedsConfirmation(RevertPlan),
}

impl HunkRevertDecision {
    /// The plan for a decision that describes work; `None` when nothing runs.
    pub fn plan(&self) -> Option<&RevertPlan> {
        match self {
            Self::EmptySelection
            | Self::Refused { .. }
            | Self::Stale { .. }
            | Self::StaleView
            | Self::ChangedNothing => None,
            Self::Write(plan) | Self::NeedsConfirmation(plan) => Some(plan),
        }
    }

    /// The engine message key for the states that announce themselves; the work
    /// states speak through their plan (and the confirmation dialog has its own
    /// UI copy, like every other 「可能覆盖工作区更改」 ask).
    ///
    /// `Stale` is *not* `stage.stale_selection` even though the staging lanes use
    /// that for the same two numbers: its sentence blames the staging area, and this
    /// lane never reads the index — it recomputes `diff(HEAD, worktree)`, so the side
    /// that moved may well be HEAD (a commit or a pull while the panel was open).
    /// Same diagnosis, different culprit, so a different key; the repair the two
    /// share (refresh, then act again) is stated in the new sentence too.
    pub fn message_key(&self) -> Option<&'static str> {
        match self {
            Self::EmptySelection => Some("revert.empty_selection"),
            Self::Refused { refusal } => Some(refusal.message_key()),
            Self::Stale { .. } => Some("revert.stale_hunk"),
            Self::StaleView => Some("revert.stale_view"),
            Self::ChangedNothing => Some("revert.changed_nothing"),
            Self::Write(_) | Self::NeedsConfirmation(_) => None,
        }
    }
}

/// Decide one 「Revert Hunk…」 request.
///
/// Gate order is load-bearing, in the restore.rs sense: facts about the request
/// and the path shape are refused *before* any question is asked, because a
/// dialog that offers to confirm a write that would corrupt a lossy file or
/// flatten conflict stages promises an action that must never run; and view
/// staleness is checked before range staleness because it subsumes it.
///
/// `confirm` is the caller's answer to a previous
/// [`HunkRevertDecision::NeedsConfirmation`] (the dialog's 「继续」 button); it
/// is inert when no overlap exists. The function is deterministic, so the
/// re-call re-verifies everything and can legitimately answer stale again if
/// the world moved while the dialog was open — the confirmation is of the
/// *question*, not of a frozen write.
pub fn assess(input: &HunkRevertInput<'_>, confirm: bool) -> HunkRevertDecision {
    // Request-shape first: an empty selection is fiction regardless of content,
    // and it is the input whose wrong answer ("revert all") is destructive.
    if input.selected.is_empty() {
        return HunkRevertDecision::EmptySelection;
    }
    // Path-shape refusals. Unmerged wins over every later gate: it is the one
    // state where a plausible-looking success (rc 0) destroys the stages, and
    // like restore.rs it must not lose a race against staleness or honesty.
    if input.unmerged {
        return refused(RevertRefusal::Unmerged);
    }
    if input.renamed {
        return refused(RevertRefusal::Rename);
    }
    if input.gitlink {
        return refused(RevertRefusal::Gitlink);
    }
    let Some(head) = input.head else {
        return refused(RevertRefusal::NewFile);
    };
    let Some(worktree) = input.worktree else {
        return refused(RevertRefusal::WorktreeMissing);
    };
    // Both sides classified, like the unstage lane: a one-side binary pair is
    // still a pair the line model cannot represent.
    if !matches!(ContentStatus::classify(head), ContentStatus::Text(_))
        || !matches!(ContentStatus::classify(worktree), ContentStatus::Text(_))
    {
        return refused(RevertRefusal::NonText);
    }
    // Byte-faithfulness for worktree writes, see module doc (a staged write
    // would normalize; this one must not). The accepted shape is one uniform
    // terminator per side; the write then follows the *worktree's* spelling —
    // the file the user edits — which probes B/B2 show is what git's own
    // restore does. HEAD must be uniform too even though its spelling is not
    // the write's: a mixed HEAD carries break shapes no line model preserves,
    // and re-emitting it would silently re-strip lines nobody selected.
    let worktree_term = match (terminator_of(head), terminator_of(worktree)) {
        (Some(_), Some(term)) => term,
        _ => return refused(RevertRefusal::LossyEncoding),
    };
    // View freshness before any re-derivation from the current bytes. A token
    // mismatch means the disk moved after the panel drew its hunks, which is the
    // one failure this layer cannot repair by recomputing: the selection would
    // still be in range and still be wrong. See the module doc for why the two
    // tokens come from one hashing function and why this layer never hashes.
    if let Some(viewed) = input.viewed_token {
        if input.worktree_token != Some(viewed) {
            return HunkRevertDecision::StaleView;
        }
    }
    // The honesty gate mirrors `require_honest_hunk_partition`: None and
    // DoNotIgnore are the same posture as the read side; any lenient strategy
    // must reproduce the *whole* strict FileDiff (hunks and change_count, via
    // derived PartialEq over line status and text) or the clicked indices do
    // not address what the panel drew.
    if let Some(display) = input.display {
        if display != WhitespaceStrategy::DoNotIgnore {
            let shown = FileDiff::compute(head, worktree, display, input.context);
            let strict = FileDiff::compute(
                head,
                worktree,
                WhitespaceStrategy::DoNotIgnore,
                input.context,
            );
            if shown != strict {
                return refused(RevertRefusal::WhitespaceDisplayMismatch);
            }
        }
    }
    let diff = FileDiff::compute(
        head,
        worktree,
        WhitespaceStrategy::DoNotIgnore,
        input.context,
    );
    if let Some(&requested) = input
        .selected
        .iter()
        .find(|index| **index >= diff.hunks.len())
    {
        return HunkRevertDecision::Stale {
            requested,
            present: diff.hunks.len(),
        };
    }

    let revert_regions: Vec<LineRegion> = input
        .selected
        .iter()
        .map(|&index| LineRegion {
            start: diff.hunks[index].left_start,
            count: diff.hunks[index].left_count,
        })
        .collect();
    // Staged regions come from diff(HEAD, index) at the *same* context: the
    // index side is a second diff of HEAD, and reusing the caller's context
    // keeps "the same region" meaning the same on both sides of the comparison.
    // A missing index side is a staged deletion: it covers every HEAD line, so
    // the overlap test below will (correctly) ask for every revert.
    let staged_regions: Vec<LineRegion> = match input.index {
        None => vec![LineRegion {
            start: 1,
            count: crate::domain::diff::split_lines(head).len() as u32,
        }],
        Some(index) => {
            FileDiff::compute(head, index, WhitespaceStrategy::DoNotIgnore, input.context)
                .hunks
                .iter()
                .map(|hunk| LineRegion {
                    start: hunk.left_start,
                    count: hunk.left_count,
                })
                .collect()
        }
    };
    let overlapping_staged: Vec<LineRegion> = staged_regions
        .iter()
        .filter(|staged| revert_regions.iter().any(|region| region.overlaps(staged)))
        .copied()
        .collect();
    let full_revert = input.selected.len() == diff.hunks.len();
    let bytes = if full_revert {
        // project_hunks' documented answer for an empty keep-set is "base by
        // definition" — here base *is* HEAD, and for the worktree that is a
        // write, so the projection is stated rather than called (the call would
        // only answer `Unchanged`). Index untouched even here: D95 ④. The
        // spelling follows the file, not the blob: probes B/B2 show git's own
        // whole-file restore writes HEAD's lines back in the worktree file's
        // uniform CRLF under the shipped autocrlf=true config, and the tail
        // rule rides the conversion — HEAD without a final break gains none.
        match worktree_term {
            "\r\n" => ensure_crlf(head),
            _ => head.to_vec(),
        }
    } else {
        let keep: BTreeSet<usize> = (0..diff.hunks.len())
            .filter(|index| !input.selected.contains(index))
            .collect();
        match project_hunks(head, worktree, &keep, input.context) {
            // The projection is LF-joined (blob discipline, shared with the
            // staging lanes); the revert's write target is the *file*, so the
            // uniform-CRLF case is re-emitted here, at the one call site whose
            // output is editor-visible.
            Ok(bytes) => match worktree_term {
                "\r\n" => ensure_crlf(&bytes),
                _ => bytes,
            },
            // Unchanged needs an empty keep, which full_revert took; Stale
            // needs an out-of-range keep, impossible under a validated
            // selection. Both map to honest verdicts instead of unreachable!(),
            // because "the projection disagreed with the pre-checks" deserves an
            // answer even if today it cannot happen.
            Err(HunkProjection::Unchanged) => {
                return HunkRevertDecision::ChangedNothing;
            }
            Err(HunkProjection::Stale { requested, present }) => {
                return HunkRevertDecision::Stale { requested, present };
            }
        }
    };
    decide_outcome(
        bytes,
        worktree,
        revert_regions,
        staged_regions,
        overlapping_staged,
        full_revert,
        confirm,
    )
}

fn refused(refusal: RevertRefusal) -> HunkRevertDecision {
    HunkRevertDecision::Refused { refusal }
}

/// The final three-way: identical bytes are an answer (`ChangedNothing`),
/// overlapping staged work is a question (`NeedsConfirmation`), anything else
/// is the write. Split out so the mapping itself is testable even where the
/// gates make one arm defensive.
fn decide_outcome(
    bytes: Vec<u8>,
    worktree: &[u8],
    revert_regions: Vec<LineRegion>,
    staged_regions: Vec<LineRegion>,
    overlapping_staged: Vec<LineRegion>,
    full_revert: bool,
    confirm: bool,
) -> HunkRevertDecision {
    if bytes == worktree {
        return HunkRevertDecision::ChangedNothing;
    }
    let overlap = !overlapping_staged.is_empty();
    let plan = RevertPlan {
        bytes,
        revert_regions,
        staged_regions,
        overlapping_staged,
        full_revert,
    };
    if overlap && !confirm {
        HunkRevertDecision::NeedsConfirmation(plan)
    } else {
        HunkRevertDecision::Write(plan)
    }
}

/// The one line terminator a side uses exclusively — `Some("\r\n")` when every
/// break is `\r\n`, `Some("\n")` when it carries no `\r` at all — or `None`
/// when the bytes fail strict UTF-8 (the differ decodes lossily), contain a
/// lone `\r`, or mix bare `\n` with `\r\n`. Only a uniform side round-trips
/// `split_lines` → join-with-own-terminator byte-for-byte; a mixed one has no
/// per-line answer to give (module doc, probe C). The editable.rs rule that a
/// save must not rewrite bytes the operation never touched, applied per file.
///
/// The classification itself is [`inspect_worktree`], the same profile the EOL
/// column and the inline editor read: three lanes asking "what breaks does this
/// file use" must not be allowed to answer in three different ways. What is
/// local here is only the *decision* — which profiles this write lane accepts.
fn terminator_of(bytes: &[u8]) -> Option<&'static str> {
    if std::str::from_utf8(bytes).is_err() {
        return None;
    }
    match inspect_worktree(bytes) {
        // No break at all is spelling-indifferent: the LF join the projection
        // uses is the identity on such a side, so it needs no re-spelling.
        WorktreeEol::Empty | WorktreeEol::Lf => Some("\n"),
        WorktreeEol::Crlf => Some("\r\n"),
        WorktreeEol::Mixed | WorktreeEol::LoneCr => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diff::DEFAULT_CONTEXT;

    fn set(indices: &[usize]) -> BTreeSet<usize> {
        indices.iter().copied().collect()
    }

    /// Stand-in for the caller's content hash. This layer only compares tokens,
    /// so the test stand-in has to be *injective* (`{:?}` over bytes is) — a lossy
    /// one would make two different files share a token and silently weaken every
    /// staleness test below.
    fn token(bytes: &[u8]) -> String {
        format!("tok:{bytes:?}")
    }

    /// One call site for every test: the boring facts are defaults, the four
    /// byte slots and the selection are the test's story. `None` strings are the
    /// absent-slot cases.
    fn check(
        head: Option<&str>,
        index: Option<&str>,
        worktree: Option<&str>,
        selected: &[usize],
    ) -> HunkRevertDecision {
        check_with(head, index, worktree, None, selected, None)
    }

    fn check_with(
        head: Option<&str>,
        index: Option<&str>,
        worktree: Option<&str>,
        viewed: Option<&str>,
        selected: &[usize],
        display: Option<WhitespaceStrategy>,
    ) -> HunkRevertDecision {
        assess(
            &HunkRevertInput {
                head: head.map(str::as_bytes),
                index: index.map(str::as_bytes),
                worktree: worktree.map(str::as_bytes),
                // The session mints both tokens with one function, so the test
                // helper must too: `viewed` is "the bytes the panel diffed", and
                // a stale view is that slot holding *other* bytes.
                viewed_token: viewed.map(|bytes| token(bytes.as_bytes())).as_deref(),
                worktree_token: worktree.map(|bytes| token(bytes.as_bytes())).as_deref(),
                unmerged: false,
                renamed: false,
                gitlink: false,
                selected: &set(selected),
                display,
                context: DEFAULT_CONTEXT,
            },
            false,
        )
    }

    fn bytes_of(decision: &HunkRevertDecision) -> Vec<u8> {
        decision
            .plan()
            .expect("decision must carry a plan")
            .bytes
            .clone()
    }

    fn lines(n: usize) -> String {
        (1..=n).map(|n| format!("l{n}\n")).collect()
    }

    fn lines_changed(n: usize, changed: &[usize]) -> String {
        let mut out = String::new();
        for i in 1..=n {
            if changed.contains(&i) {
                out.push_str(&format!("X{i}\n"));
            } else {
                out.push_str(&format!("l{i}\n"));
            }
        }
        out
    }

    /// The fixture D94 ① is about: one hunk half-staged, one hunk untouched by
    /// the index. Seven lines of spacing keeps the changes in two hunks.
    fn half_staged_fixture() -> (String, String, String) {
        let head = lines(20);
        let index = lines_changed(20, &[12]); // staged: line 12 became X12
        let worktree = lines_changed(20, &[2, 12]); // + unstaged: line 2 became X2
        (head, index, worktree)
    }

    #[test]
    fn revert_uses_head_not_the_index_inside_a_half_staged_region() {
        // THE baseline adjudication. Panel shows 2 hunks of diff(HEAD, worktree);
        // the user reverts hunk 1, whose line 12 was staged AND then carried into
        // the worktree. If anyone "simplifies" the baseline to the index reading
        // (project against the index, or collapse the file to it), the
        // diff(index, worktree) here has ONE hunk (line 2 only), so selection {1}
        // stops being a Write at all — this test goes red naming exactly that —
        // and under a byte-collapsing variant line 12 would keep X12, the very
        // line the panel showed as a `+` the user asked to remove.
        let (head, index, worktree) = half_staged_fixture();
        let decision = check(Some(&head), Some(&index), Some(&worktree), &[1]);
        // Line 12 is inside the staged region, so the engine must ask first…
        let HunkRevertDecision::NeedsConfirmation(plan) = &decision else {
            panic!("half-staged region must ask, got {decision:?}");
        };
        assert!(
            !plan.full_revert,
            "one of two hunks selected is not a full revert"
        );
        // The dialog quotes `overlapping_staged` rather than re-deriving it, so
        // this is the assertion that pins the contract: the ask must carry the
        // very regions whose overlap caused the ask, and they must be a subset of
        // `staged_regions` (a dialog that lists a region the engine never found
        // staged is inventing work the user has to disprove).
        assert_eq!(plan.overlapping_staged.len(), 1);
        assert!(plan.staged_regions.contains(&plan.overlapping_staged[0]));
        assert!(plan
            .revert_regions
            .iter()
            .any(|reverted| reverted.overlaps(&plan.overlapping_staged[0])));
        // …and the bytes it offers must answer the question HEAD-style: line 12
        // back to HEAD's `l12`, line 2 (unselected hunk) left at the worktree's
        // `X2`. The index reading fails both halves: `l12` would stay `X12`, and
        // the index-coordinate walk would not even have a hunk 1.
        assert_eq!(plan.bytes, lines_changed(20, &[2]).as_bytes());
        let confirmed = assess(
            &HunkRevertInput {
                head: Some(head.as_bytes()),
                index: Some(index.as_bytes()),
                worktree: Some(worktree.as_bytes()),
                viewed_token: Some(&token(worktree.as_bytes())),
                worktree_token: Some(&token(worktree.as_bytes())),
                unmerged: false,
                renamed: false,
                gitlink: false,
                selected: &set(&[1]),
                display: None,
                context: DEFAULT_CONTEXT,
            },
            true,
        );
        match &confirmed {
            HunkRevertDecision::Write(plan2) => assert_eq!(plan2.bytes, plan.bytes),
            other => panic!("confirmed request must be the same write, got {other:?}"),
        }
        // And the answer is *not* the index content — the staged half lives on in
        // the index, which this layer never proposes to write.
        assert_ne!(plan.bytes, index.as_bytes());
    }

    #[test]
    fn staged_change_outside_the_reverted_region_never_asks() {
        // The everyday MM workflow stays quiet: reverting the *unstaged* hunk
        // while a different hunk is staged is not a surprise to confirm — the
        // panel showed both, the user clicked one, and the staged half survives
        // untouched (probe T1: `staged_survives=1 1`). Reverting hunk 0 of the
        // fixture restores line 2 to HEAD and leaves line 12 at the worktree's
        // content, which happens to equal the staged content.
        let (head, index, worktree) = half_staged_fixture();
        let decision = check(Some(&head), Some(&index), Some(&worktree), &[0]);
        match &decision {
            HunkRevertDecision::Write(plan) => {
                assert_eq!(plan.bytes, index.as_bytes());
                assert!(!plan.full_revert);
            }
            other => panic!("disjoint hunk revert must be a plain write, got {other:?}"),
        }
        // …and the plan still lists the staged region, because "this file also
        // holds staged work" is honest dialog material either way.
        assert!(!decision.plan().unwrap().staged_regions.is_empty());
    }

    #[test]
    fn empty_selection_is_a_fact_about_the_request_not_the_content() {
        // No hunks selected: refused as an empty request even though "the
        // projection of nothing" would answer worktree-identical bytes — and
        // *before* any path-shape gate, so the UI can answer a stray shortcut
        // press without knowing whether the path is even conflicted.
        let head = lines(4);
        let worktree = lines_changed(4, &[2]);
        assert_eq!(
            check(Some(&head), Some(&head), Some(&worktree), &[]),
            HunkRevertDecision::EmptySelection
        );
    }

    #[test]
    fn out_of_range_hunk_answers_stale_with_the_recomputed_count() {
        // Classic stale click (the panel is showing 2 hunks, this file now has
        // 1): reported with both numbers, never clamped — the same contract the
        // staging lanes carry, with the culprit left to the sentence (see
        // `HunkRevertDecision::message_key` for why the key is not theirs).
        let head = lines(10);
        let worktree = lines_changed(10, &[2]);
        assert_eq!(
            check(Some(&head), Some(&head), Some(&worktree), &[1]),
            HunkRevertDecision::Stale {
                requested: 1,
                present: 1
            }
        );
        // Mixed valid + stale stays stale; silently reducing to the valid part
        // would revert a hunk the user did not click.
        assert_eq!(
            check(Some(&head), Some(&head), Some(&worktree), &[0, 7]),
            HunkRevertDecision::Stale {
                requested: 7,
                present: 1
            }
        );
    }

    #[test]
    fn selecting_every_hunk_is_the_full_revert_not_changed_nothing() {
        // "kept nothing" of the worktree side = the worktree must become HEAD
        // verbatim — a REAL write (index untouched!), flagged as full_revert so
        // it can never be confused with ChangedNothing or with the rollback
        // lane (D95 ④: rollback would also reset the index).
        let head = lines(10);
        let worktree = lines_changed(10, &[2, 9]);
        // The two changes sit inside the merge window, so this is one hunk — the
        // smallest shape of "every hunk".
        let decision = check(Some(&head), Some(&head), Some(&worktree), &[0]);
        match &decision {
            HunkRevertDecision::Write(plan) => {
                assert!(plan.full_revert);
                assert_eq!(plan.bytes, head.as_bytes());
            }
            other => panic!("keep-nothing-of-worktree must be a full-revert write, got {other:?}"),
        }
    }

    #[test]
    fn changed_nothing_is_never_reported_as_a_write() {
        // Defensive arm: the gates make bytes == worktree unreachable on strict
        // byte-faithful sides (every hunk carries a real difference), but if the
        // projection ever does answer identical bytes, the user gets "nothing
        // changed", not a write nor a success toast. Direct unit of the mapping,
        // because reaching it through assess is what must stay impossible.
        let region = LineRegion { start: 1, count: 1 };
        let decision = decide_outcome(
            b"a\nb\n".to_vec(),
            b"a\nb\n",
            vec![region],
            vec![],
            vec![],
            false,
            false,
        );
        assert_eq!(decision, HunkRevertDecision::ChangedNothing);
        // And an identical-bytes plan whose overlap set is populated still is
        // ChangedNothing — there is nothing to confirm. The overlap arrives as
        // the region list now, so this is also the test that the ask is driven by
        // that list rather than by a flag some caller could set alone.
        let decision = decide_outcome(
            b"a\nb\n".to_vec(),
            b"a\nb\n",
            vec![region],
            vec![region],
            vec![region],
            false,
            false,
        );
        assert_eq!(decision, HunkRevertDecision::ChangedNothing);
    }

    #[test]
    fn zero_count_regions_touching_the_revert_point_count_as_overlap() {
        // HEAD holds the *empty* blob, so the only regions on either side are
        // zero-count insertions at offset 0 — a staged one (`top`) and the
        // reverted worktree content above it. They share no HEAD line (there are
        // none), but they meet exactly at the revert's boundary, and the
        // conservative touching rule asks instead of truncating the file past
        // the insertion the user staged.
        let decision = check(Some(""), Some("top\n"), Some("top\nx\n"), &[0]);
        let HunkRevertDecision::NeedsConfirmation(plan) = &decision else {
            panic!("insertion meeting the revert point must ask, got {decision:?}");
        };
        assert!(plan.full_revert, "HEAD's one hunk is the only hunk");
        assert_eq!(plan.bytes, b"");
        assert_eq!(plan.staged_regions.len(), 1);
    }

    #[test]
    fn unmerged_wins_when_a_request_touches_both_a_refusal_and_a_stale_view() {
        // restore.rs's ordering principle, same test shape: a path with conflict
        // stages is refused even when the view is ALSO stale and the selection
        // ALSO out of range — the stages must never be traded against any
        // explanation, because every plausible success here (measured rc 0, D94
        // H arm) flattens stages 1/2/3.
        let head = lines(4);
        let worktree = lines_changed(4, &[2]);
        let decision = assess(
            &HunkRevertInput {
                head: Some(head.as_bytes()),
                index: Some(head.as_bytes()),
                worktree: Some(worktree.as_bytes()),
                viewed_token: Some(&token(head.as_bytes())), // also stale
                worktree_token: Some(&token(worktree.as_bytes())),
                unmerged: true,
                renamed: false,
                gitlink: false,
                selected: &set(&[99]), // also stale
                display: None,
                context: DEFAULT_CONTEXT,
            },
            false,
        );
        assert_eq!(
            decision,
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::Unmerged
            }
        );
    }

    #[test]
    fn path_shapes_without_a_head_side_or_a_line_model_are_refused() {
        let head = lines(4);
        let worktree = lines_changed(4, &[2]);
        let refused = |refusal| HunkRevertDecision::Refused { refusal };
        // New file: no HEAD side at all (None), so no `-` half exists to restore.
        assert_eq!(
            check(None, Some(&worktree), Some(&worktree), &[0]),
            refused(RevertRefusal::NewFile)
        );
        // Deleted in the worktree: the whole-file lane owns resurrection.
        assert_eq!(
            check(Some(&head), Some(&head), None, &[0]),
            refused(RevertRefusal::WorktreeMissing)
        );
        // Rename and gitlink are caller status facts; each refusal is keyed so
        // the UI can name the state that has to change instead of the hunk.
        let mut input = HunkRevertInput {
            head: Some(head.as_bytes()),
            index: Some(head.as_bytes()),
            worktree: Some(worktree.as_bytes()),
            viewed_token: Some(&token(worktree.as_bytes())),
            worktree_token: Some(&token(worktree.as_bytes())),
            unmerged: false,
            renamed: true,
            gitlink: false,
            selected: &set(&[0]),
            display: None,
            context: DEFAULT_CONTEXT,
        };
        assert_eq!(assess(&input, false), refused(RevertRefusal::Rename));
        input.renamed = false;
        input.gitlink = true;
        assert_eq!(assess(&input, false), refused(RevertRefusal::Gitlink));
    }

    #[test]
    fn binary_and_oversized_are_refused_on_either_side() {
        // Same ContentStatus sniff as the unstage lane: NUL in the first 8000
        // bytes, > 1 MiB — and either side is enough, because the differ needs
        // both sides to be line-shaped text.
        let text = lines(10);
        let binary = format!("{}\u{0}tail\n", lines(2));
        assert_eq!(
            check(Some(&text), Some(&text), Some(&binary), &[0]),
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::NonText
            }
        );
        let big = "a\n".repeat((1 << 20) + 1);
        assert_eq!(
            check(Some(&big), Some(&big), Some(&text), &[0]),
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::NonText
            }
        );
    }

    #[test]
    fn mixed_endings_and_invalid_utf8_are_refused_not_restriped() {
        // The write is the user's file, not a blob: a side whose breaks are not
        // one uniform shape has no per-line restoration to offer — the differ
        // strips one trailing `\r` per line and its join only knows `\n`, so
        // any re-emission rewrites a break shape nobody selected (module doc,
        // probe C: even git's own restore flattens such a file). editable.rs's
        // rule — refuse rather than approximate — so these are refusals, not
        // fixes, and they keep the `revert.lossy_bytes` key.
        let head = "a\nb\n";
        // Mixed endings in the worktree: bare LF and `\r\n` in one file.
        assert_eq!(
            check(Some(head), Some(head), Some("a\nB\r\n"), &[0]),
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::LossyEncoding
            }
        );
        // A lone `\r` (old-Mac break) is equally unrepresentable.
        assert_eq!(
            check(Some(head), Some(head), Some("a\rB\r\n"), &[0]),
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::LossyEncoding
            }
        );
        // Mixed on the HEAD side refuses too: the accepted predicate is per
        // side, because re-emitting a mixed side in the file's spelling would
        // silently re-strip breaks on lines the selection never touched.
        assert_eq!(
            check(Some("a\r\nb\n"), Some("a\r\nb\n"), Some("a\r\nB\r\n"), &[0]),
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::LossyEncoding
            }
        );
        // Invalid UTF-8 without a NUL is Text to the sniffer — which is exactly
        // why the strict decode gate exists. Raw bytes: a `&str` test helper
        // cannot even carry this file.
        let decision = assess(
            &HunkRevertInput {
                head: Some(b"a\nb\n"),
                index: Some(b"a\nb\n"),
                worktree: Some(b"a\n\xc3\x28\n"),
                viewed_token: None,
                worktree_token: None,
                unmerged: false,
                renamed: false,
                gitlink: false,
                selected: &set(&[0]),
                display: None,
                context: DEFAULT_CONTEXT,
            },
            false,
        );
        assert_eq!(
            decision,
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::LossyEncoding
            }
        );
    }

    /// The autocrlf=true shape Git for Windows ships: HEAD's blob is LF (what
    /// `git2` hands back for the blob) and the worktree file on disk is
    /// uniformly CRLF.
    fn crlf_fixture(n: usize, changed: &[usize]) -> (String, String) {
        let head = lines(n);
        let worktree = {
            let mut s = String::new();
            for i in 1..=n {
                let body = if changed.contains(&i) {
                    format!("X{i}")
                } else {
                    format!("l{i}")
                };
                s.push_str(&body);
                s.push_str("\r\n");
            }
            s
        };
        (head, worktree)
    }

    #[test]
    fn a_uniform_crlf_file_reverts_in_its_own_terminator() {
        // Probes B/B2: under the shipped config git's restore writes HEAD's
        // lines back as CRLF, file-consistent — so the engine must too, and it
        // must leave untouched lines' bytes alone rather than restriping the
        // file to the blob's LF (the old rule refused this exact file; this is
        // the hole this lane closes).
        let (head, worktree) = crlf_fixture(20, &[2, 12]);
        let decision = check(Some(&head), Some(&head), Some(&worktree), &[1]);
        let HunkRevertDecision::Write(plan) = &decision else {
            panic!("uniform CRLF must be accepted, got {decision:?}");
        };
        // Line 12 back to HEAD's `l12` in the file's own CRLF; line 2 (the
        // unselected hunk) stays at the worktree's `X2` — every untouched line
        // keeps its exact bytes, terminators included.
        let mut expected = String::new();
        for i in 1..=20 {
            let body = if i == 2 {
                "X2".to_string()
            } else {
                format!("l{i}")
            };
            expected.push_str(&body);
            expected.push_str("\r\n");
        }
        assert_eq!(plan.bytes, expected.as_bytes());
        assert!(!String::from_utf8(plan.bytes.clone())
            .unwrap()
            .contains("\r\r\n"));
    }

    #[test]
    fn full_revert_of_a_crlf_file_returns_head_spelled_crlf_not_the_blob() {
        // The fast path states HEAD instead of projecting; stating the *blob*
        // verbatim would restripe the whole file to LF — probe B measures
        // git's own whole-file restore keeping every break CRLF (bytes=70,
        // CRLF=14, bareLF=0 before and after), so the write must follow the
        // file's spelling, not HEAD's.
        let (head, worktree) = crlf_fixture(6, &[3]);
        let decision = check(Some(&head), Some(&head), Some(&worktree), &[0]);
        let HunkRevertDecision::Write(plan) = &decision else {
            panic!("uniform CRLF must be accepted, got {decision:?}");
        };
        assert!(plan.full_revert);
        assert_eq!(plan.bytes, head.replace('\n', "\r\n").as_bytes());
        assert!(!plan.bytes.windows(2).any(|pair| pair == b"\r\r"));
    }

    /// Uniform-CRLF `l1..lN`, `X` on `changed`, optionally without the very
    /// last break (an unterminated tail in the file's own spelling).
    fn crlf_lines(n: usize, changed: &[usize], terminated_tail: bool) -> String {
        let mut s = String::new();
        for i in 1..=n {
            let body = if changed.contains(&i) {
                format!("X{i}")
            } else {
                format!("l{i}")
            };
            s.push_str(&body);
            if i < n || terminated_tail {
                s.push_str("\r\n");
            }
        }
        s
    }

    #[test]
    fn a_crlf_head_without_a_final_break_does_not_gain_one() {
        // The tail rule in the CRLF spelling: HEAD's last line is unterminated
        // (uniform `\r\n` breaks before it), the worktree's tail is changed and
        // unterminated too. Reverting the tail must restore HEAD's text and
        // NOT invent a closing `\r\n` — `reverting_the_tail_restores_heads_terminator`'s
        // rule, restated for the accepted file.
        let head = crlf_lines(12, &[], false);
        let worktree = crlf_lines(12, &[2, 12], false);
        let decision = check(Some(&head), Some(&head), Some(&worktree), &[1]);
        let HunkRevertDecision::Write(plan) = &decision else {
            panic!("uniform CRLF must be accepted, got {decision:?}");
        };
        assert_eq!(plan.bytes, crlf_lines(12, &[2], false).as_bytes());
        assert!(
            !plan.bytes.ends_with(b"\n"),
            "HEAD's unterminated tail stays unterminated"
        );
    }

    #[test]
    fn reverting_a_crlf_tail_that_head_terminates_restores_the_crlf_break() {
        // Reverting the tail hunk restores `l12` with HEAD's CRLF; reverting
        // the early hunk restores line 2's `l2` and leaves the worktree's
        // unterminated X12 alone. Two selections, two files.
        let head = crlf_lines(12, &[], true);
        let worktree = crlf_lines(12, &[2, 12], false);
        let tail = check(Some(&head), Some(&head), Some(&worktree), &[1]);
        let early = check(Some(&head), Some(&head), Some(&worktree), &[0]);
        assert_eq!(bytes_of(&tail), crlf_lines(12, &[2], true).as_bytes());
        assert_eq!(bytes_of(&early), crlf_lines(12, &[12], false).as_bytes());
    }

    #[test]
    fn a_crlf_revert_reports_the_same_hunk_count_as_the_lf_lane() {
        // The UI quotes `revertedHunks` = `revert_regions.len()`, derived from
        // the diff(HEAD, worktree) hunk headers. That derivation runs on the
        // differ's line model, which is `\r`-insensitive by construction — so
        // accepting a uniform-CRLF file must not change the count claim the
        // api lane pins (`reverted_hunks == 1` for one hunk): the CRLF twin of
        // the half-staged fixture reverts hunk 1 exactly and names exactly one
        // reverted region.
        let head = lines(20);
        let crlf = |s: &str| s.replace('\n', "\r\n");
        let worktree = crlf(&lines_changed(20, &[2, 12]));
        let index = crlf(&lines_changed(20, &[12]));
        let decision = check(Some(&head), Some(&index), Some(&worktree), &[1]);
        let HunkRevertDecision::NeedsConfirmation(plan) = &decision else {
            panic!("staged overlap asks the same in either spelling, got {decision:?}");
        };
        assert_eq!(plan.revert_regions.len(), 1);
        assert!(!plan.full_revert);
        // Same count the LF lane produces for the same logical change: the
        // spellings differ only in bytes between lines.
        let lf = check(
            Some(&head),
            Some(&index),
            Some(&lines_changed(20, &[2, 12])),
            &[1],
        );
        let HunkRevertDecision::NeedsConfirmation(lf_plan) = &lf else {
            panic!("LF lane regression, got {lf:?}");
        };
        assert_eq!(plan.revert_regions, lf_plan.revert_regions);
        assert_eq!(plan.staged_regions, lf_plan.staged_regions);
    }

    #[test]
    fn lenient_display_that_hides_a_hunk_is_refused() {
        // The panel trimmed the only hunk away (trailing-space change): the
        // strict diff has 1 hunk, the display has 0, so the clicked index 0
        // addresses text the strict walk never puts in any hunk. Count-only
        // equality would not help even if counts matched; whole-FileDiff
        // equality is the gate (D94 ②'s three dishonesties).
        let head = "keep  \n".to_string();
        let worktree = "keep\n".to_string();
        let decision = check_with(
            Some(&head),
            Some(&head),
            Some(&worktree),
            None,
            &[0],
            Some(WhitespaceStrategy::TrimWhitespaces),
        );
        assert_eq!(
            decision,
            HunkRevertDecision::Refused {
                refusal: RevertRefusal::WhitespaceDisplayMismatch
            }
        );
    }

    #[test]
    fn lenient_display_that_matches_the_strict_diff_is_accepted() {
        // A change no whitespace rule can hide: display and strict recompute the
        // same FileDiff, so the indices are honest and the revert proceeds.
        let head = lines(10);
        let worktree = lines_changed(10, &[5]);
        let decision = check_with(
            Some(&head),
            Some(&head),
            Some(&worktree),
            None,
            &[0],
            Some(WhitespaceStrategy::TrimWhitespaces),
        );
        match &decision {
            HunkRevertDecision::Write(plan) => assert_eq!(plan.bytes, head.as_bytes()),
            other => panic!("honest lenient display must write, got {other:?}"),
        }
    }

    #[test]
    fn a_worktree_that_moved_after_the_view_is_refused_before_range_checks() {
        // The file was reverted behind the panel's back: the view is stale and
        // the index is now out of range too — the view verdict must win, because
        // "refresh the panel" is the repair, while `Stale { present: 0 }` would
        // describe a diff the user never saw.
        let head = lines(10);
        let viewed = lines_changed(10, &[2]);
        let decision = check_with(
            Some(&head),
            Some(&head),
            Some(&head),
            Some(&viewed),
            &[0],
            None,
        );
        assert_eq!(decision, HunkRevertDecision::StaleView);
        // A view the caller vouches for stays on the normal lane.
        let decision = check_with(
            Some(&head),
            Some(&head),
            Some(&viewed),
            Some(&viewed),
            &[0],
            None,
        );
        assert!(matches!(decision, HunkRevertDecision::Write(_)));
    }

    #[test]
    fn reverting_the_tail_restores_heads_terminator() {
        // The tail rule inherited from hunk_grain, verified from the revert
        // side: head terminated, worktree's last line changed and unterminated;
        // 2 hunks so reverting one leaves a partial projection (not the
        // full-revert fast path). Reverting the tail hunk must give HEAD's
        // terminator back; reverting the early one must leave the worktree's
        // unterminated tail alone — two different selections, two different
        // files.
        let head = {
            let mut s = String::new();
            for i in 1..=14 {
                s.push_str(&format!("l{i}\n"));
            }
            s
        };
        let mut worktree = String::new();
        for i in 1..=14 {
            worktree.push_str(if i == 2 || i == 14 { "X" } else { "l" });
            worktree.push_str(&format!("{i}"));
            if i < 14 {
                worktree.push('\n');
            }
        }
        let sel_tail = set(&[1]);
        let sel_early = set(&[0]);
        let tail = assess(
            &HunkRevertInput {
                head: Some(head.as_bytes()),
                index: Some(head.as_bytes()),
                worktree: Some(worktree.as_bytes()),
                viewed_token: Some(&token(worktree.as_bytes())),
                worktree_token: Some(&token(worktree.as_bytes())),
                unmerged: false,
                renamed: false,
                gitlink: false,
                selected: &sel_tail,
                display: None,
                context: DEFAULT_CONTEXT,
            },
            false,
        );
        let early = assess(
            &HunkRevertInput {
                head: Some(head.as_bytes()),
                index: Some(head.as_bytes()),
                worktree: Some(worktree.as_bytes()),
                viewed_token: Some(&token(worktree.as_bytes())),
                worktree_token: Some(&token(worktree.as_bytes())),
                unmerged: false,
                renamed: false,
                gitlink: false,
                selected: &sel_early,
                display: None,
                context: DEFAULT_CONTEXT,
            },
            false,
        );
        let tail_bytes = bytes_of(&tail);
        let early_bytes = bytes_of(&early);
        assert_eq!(tail_bytes, lines_changed(14, &[2]).as_bytes());
        assert!(
            tail_bytes.ends_with(b"\n"),
            "HEAD supplied the last line, terminator is HEAD's"
        );
        // Early revert: line 14 keeps the worktree's X14 and its missing newline.
        assert!(
            !early_bytes.ends_with(b"\n"),
            "the worktree's unterminated tail is nobody else's business"
        );
        assert_ne!(
            tail_bytes, early_bytes,
            "two different selections must not project the same bytes"
        );
    }

    #[test]
    fn full_revert_of_a_file_whose_deletion_is_staged_asks_first() {
        // Index absent = the whole file is a staged deletion = the staged region
        // covers every HEAD line, so a select-everything revert (which hands
        // back HEAD's bytes) is maximal overlap and must be confirmed. The plan
        // still promises no index write: the caller's dialog has to say so.
        let head = lines(6);
        let worktree = lines_changed(6, &[3]);
        let decision = check(Some(&head), None, Some(&worktree), &[0]);
        let HunkRevertDecision::NeedsConfirmation(plan) = &decision else {
            panic!("reverting over a staged deletion must ask, got {decision:?}");
        };
        assert!(plan.full_revert);
        assert_eq!(plan.bytes, head.as_bytes());
        assert_eq!(plan.staged_regions.len(), 1);
        // A staged deletion covers every HEAD line, so the revert-to-HEAD region
        // overlaps it maximally — the ask must name that, not just the fact that
        // the file has staged work somewhere.
        assert_eq!(plan.overlapping_staged.len(), 1);
    }

    #[test]
    fn refusal_keys_are_all_namespaced() {
        // Every key carries a lowercase first segment (the i18n harvest grammar)
        // and every announcing decision answers with one.
        for refusal in [
            RevertRefusal::Unmerged,
            RevertRefusal::Rename,
            RevertRefusal::Gitlink,
            RevertRefusal::NewFile,
            RevertRefusal::WorktreeMissing,
            RevertRefusal::NonText,
            RevertRefusal::LossyEncoding,
            RevertRefusal::WhitespaceDisplayMismatch,
        ] {
            let key = refusal.message_key();
            let (ns, rest) = key.split_once('.').unwrap_or_default();
            assert!(
                !ns.is_empty() && ns.starts_with(|c: char| c.is_ascii_lowercase()),
                "{key}"
            );
            assert!(!rest.is_empty(), "{key}");
        }
        assert_eq!(
            HunkRevertDecision::StaleView.message_key(),
            Some("revert.stale_view")
        );
        assert_eq!(
            HunkRevertDecision::EmptySelection.message_key(),
            Some("revert.empty_selection")
        );
        assert_eq!(
            HunkRevertDecision::ChangedNothing.message_key(),
            Some("revert.changed_nothing")
        );
    }
}
