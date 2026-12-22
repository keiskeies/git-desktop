//! Three-way conflict block model (2.9.2 / 2.10.2). Blocks come from a merged
//! worktree file: `<<<<<<<` / optional `|||||||` / `=======` / `>>>>>>>`.
//! Resolution is per block, and the merged result is rebuilt from choices.
//!
//! This module also owns the *knowable half* of 2.10.5's "Apply All
//! Non-Conflicting Changes" and "Resolve All Simple Conflicts": which blocks a
//! machine may decide without a human ([`ConflictClass`]), what the file's
//! markers prove about its style ([`ConflictStyle`], [`ConflictFile::style`]),
//! and what a scoped automatic pass decided ([`ConflictFile::auto_plan`],
//! [`AutoPlan`], [`ConflictFile::apply_auto`]).
//!
//! The organising rule here is knowable versus guessed. A conflict is only
//! mechanically decidable when the file itself says which side changed, and the
//! only thing that says so is the common-ancestor section git writes between
//! `<<<<<<<` and `=======` when `merge.conflictStyle` is `diff3` or `zdiff3`
//! (git's `xdiff/xmerge.c` emits marker, space, label; the label is free text to
//! end of line — a ref name, `HEAD`, `merged common ancestors`, or empty — and
//! the `=======` marker carries no label at all). A repository left at the
//! default `merge` style emits no such section, so the ancestor is
//! [`Option`]-shaped ([`ConflictBlock::has_base`]) and every judgement that needs
//! it degrades to manual rather than assuming a side is untouched: guessing
//! "theirs is unchanged" is precisely how an "apply all non-conflicting" button
//! ends up deleting a developer's work.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictBlock {
    /// Lines from the "ours" side, marker excluded.
    pub ours: Vec<String>,
    /// Lines from the common ancestor (empty when the merge used 2-way markers).
    /// An empty `Vec` means two different things and [`Self::has_base`] is what
    /// tells them apart: no ancestor section at all (style `merge`, ancestor
    /// unknown) versus an ancestor section that was empty (both sides added
    /// different content where the ancestor had nothing).
    pub base: Vec<String>,
    /// Whether a `|||||||` ancestor section was present. `false` is the
    /// `merge.conflictStyle = merge` case and must never be read as "the
    /// ancestor was empty".
    pub has_base: bool,
    /// Lines from the "theirs" side.
    pub theirs: Vec<String>,
    /// Free text after `<<<<<<<` (git writes the ours label here, usually
    /// `HEAD` or a ref name). Display metadata only: classification never reads
    /// a label, because a label is whatever the merging command chose to call
    /// itself.
    pub ours_label: String,
    /// Free text after `|||||||`; empty when [`Self::has_base`] is false.
    pub base_label: String,
    /// Free text after `>>>>>>>` (git writes the theirs label: ref, commit
    /// summary, or `their side` text).
    pub theirs_label: String,
}

/// Which side of a block a decision takes.
///
/// The vocabulary of a *choice between sides*, deliberately `Copy` and free of
/// content: the text a developer types into the result area is not a choice
/// between sides but the current state of the file, and it travels as text
/// (DESIGN 2.9.2 keeps the result column editable, so an enum that claimed to
/// describe every editor state would either drop those edits or duplicate the
/// file inside the resolution vector).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// The ours section verbatim.
    Left,
    /// The theirs section verbatim.
    Right,
    /// Both sections, ours first: git's own "accept both" concatenation.
    Both,
    /// No decision taken: the markers stay. The editor's per-block state is
    /// derived from this variant alone, which keeps 「N/M 已解决」 and the save
    /// gate reading one fact rather than two that can disagree.
    Unresolved,
}

/// Which side of a block an automatic pass would take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Ours,
    Theirs,
}

/// What `ConflictFile::parse` could observe about the file's marker style.
///
/// This reports *evidence in the bytes*, not the git setting: a file with at
/// least one `|||||||` ancestor section was written with `merge.conflictStyle`
/// `diff3` or `zdiff3`, and nothing in the text separates the two. `zdiff3` is
/// documented (git-config, `merge.conflictStyle`) as "like diff3 but removes
/// the matching lines at the boundaries of the conflict regions if they are
/// the same on both sides" — it emits the identical marker format and only
/// trims section contents. Measured on git 2.56.0.windows.2 with
/// `git merge-file --diff3` versus `--zdiff3` over adjacent-edit, insert/
/// delete and append/prepend fixture matrices: the two styles were
/// byte-identical wherever zdiff3 had nothing to trim, so claiming to tell
/// them apart would be a guess dressed as a detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictStyle {
    /// No ancestor sections anywhere: `merge.conflictStyle = merge`, git's
    /// default. Which side changed relative to the ancestor is unknowable
    /// from such a file, and every automatic decision respects that.
    Merge,
    /// At least one block carries a `|||||||` ancestor section (`diff3` or
    /// `zdiff3`). Per-block truth stays on [`ConflictBlock::has_base`]; this
    /// summary is for messaging ("this file permits automatic decisions")
    /// and for a mixed file — user-edited or concatenated — the honest
    /// answer is that ancestor evidence exists somewhere, while each block
    /// without its own `|||||||` stays just as undecided as in style
    /// `merge`.
    WithBase,
}

impl ConflictStyle {
    /// The aggregation rule behind [`ConflictFile::style`], exposed because a
    /// caller that already holds the blocks — the projection of an edit result,
    /// where the parse lives inside the engine call that produced them — must
    /// derive the answer the same way. Two definitions of "does this file permit
    /// automatic decisions" is how a header and a row start disagreeing.
    pub fn of_blocks<'a>(blocks: impl Iterator<Item = &'a ConflictBlock>) -> Self {
        if blocks.into_iter().any(|block| block.has_base) {
            ConflictStyle::WithBase
        } else {
            ConflictStyle::Merge
        }
    }
}

/// What the file's bytes prove about one block (2.10.3 classification).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictClass {
    /// One side's text can be taken mechanically without losing information:
    /// either both sides hold identical text (adopting either is a no-op
    /// choice between equal vectors) or exactly one side differs from the
    /// ancestor ([`ConflictBlock::base`]), which means the other side is
    /// provably untouched inside this block and the changed side is what a
    /// merge would have produced without the noise. Concluded only when the
    /// block carries an ancestor section — a base-less block stays
    /// indeterminate even when its two sides match byte-for-byte, because
    /// git's xmerge auto-merges identical changes before any style is
    /// applied, so such a block came from a hand-edited or concatenated
    /// file whose surrounding bytes are no longer merge evidence.
    NonConflicting { take: Side },
    /// Both sides changed with respect to the ancestor, they changed
    /// differently, yet every ancestor line still appears in at least one
    /// side, so accepting both sides together (one click, `Resolution::Both`)
    /// drops no line either side wrote — the residue is ordering and
    /// duplication taste, which is exactly a human glance decision. This is
    /// the block behind the UI label "Resolve All Simple Conflicts"; it is
    /// one-click only and never part of a batch, per the DESIGN 2.10.3 rule
    /// that simple-both-sides merges stay under human control.
    SimpleBothSides,
    /// Both sides changed, differently, and some ancestor line appears in
    /// neither — someone deleted ancestor content and only the author knows
    /// whether that was intent. Manual.
    Conflicting,
    /// The block has no `|||||||` ancestor section, so which side changed is
    /// unknowable from the file. This is not "probably non-conflicting": it
    /// is an explicit refusal to rank the sides. Git's default
    /// `merge.conflictStyle = merge` produces these, and the honest product
    /// answer is to say the style is too lossy for automatic decisions
    /// (switch to `zdiff3` and re-merge, or resolve manually) — never to
    /// infer a side from their absence, which is how "apply all
    /// non-conflicting" deletes work.
    IndeterminateWithoutBase,
}

/// How far a batch pass may reach (DESIGN 2.10.3 "Apply All Non-Conflicting
/// Changes", 「可仅左/右」): adopt non-conflicting blocks from both sides, or
/// only from the side the user says they trust right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoApplyScope {
    Both,
    OursOnly,
    TheirsOnly,
}

impl AutoApplyScope {
    fn accepts(&self, take: Side) -> bool {
        match self {
            Self::Both => true,
            Self::OursOnly => take == Side::Ours,
            Self::TheirsOnly => take == Side::Theirs,
        }
    }
}

/// One audited decision of a batch pass: which block (ordinal among
/// [`ConflictFile::conflicts`], not segment index), what the file proved
/// about it, and which side was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoDecision {
    pub block: usize,
    pub class: ConflictClass,
    pub resolution: Resolution,
}

/// The full set of decisions a scoped batch pass would make, decided from
/// the parsed blocks with no side effects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoPlan {
    pub scope: AutoApplyScope,
    /// One entry per batch-adopted block, in block order. Blocks left to
    /// humans are *absent*, so an empty `decisions` is the honest report
    /// for a style-`merge` file, not a silent no-op.
    pub decisions: Vec<AutoDecision>,
}

/// The result of executing an [`AutoPlan`] against a text.
///
/// The older model of this operation kept a `Vec<Resolution>` per file and
/// rebuilt the file from it, which asked the caller to remember, for every
/// block, a decision the *text* already expresses: a resolved block has no
/// markers left, so there is nothing for a vector entry to describe — and once
/// a developer edits the result column, the vector no longer reproduces the
/// bytes on screen. What remains is the part that genuinely needs memory: the
/// audit trail of what the pass chose and why, paired with the edits to
/// [`ConflictFile::edit`] that carry them out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoApply {
    /// The edits to hand to [`ConflictFile::edit`] to perform the pass.
    pub edits: Vec<ConflictEdit>,
    /// The per-block audit trail (same list as the plan, for convenience).
    pub decisions: Vec<AutoDecision>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictFile {
    /// Segments in original order: either plain text or a conflict.
    pub segments: Vec<Segment>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Plain(Vec<String>),
    Conflict(ConflictBlock),
}

/// Unit variants, so the error is free to copy: it rides along inside
/// [`ConflictEditOutcome`] (which is `Clone`) and inside every DTO projection
/// of that outcome without either side having to borrow.
#[derive(Clone, Copy, Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConflictParseError {
    #[error("conflict.unterminated")]
    Unterminated,
    #[error("conflict.malformed")]
    Malformed,
}

impl ConflictParseError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::Unterminated => "conflict.unterminated",
            Self::Malformed => "conflict.malformed",
        }
    }
}

const MARKER_OURS: &str = "<<<<<<<";
const MARKER_BASE: &str = "|||||||";
const MARKER_SPLIT: &str = "=======";
const MARKER_THEIRS: &str = ">>>>>>>";

impl ConflictBlock {
    /// What the block's own bytes prove. The strict rule that makes this
    /// safe for a machine: the conclusion is `NonConflicting` only when an
    /// ancestor section is present (or, vacuously, when both sides already
    /// hold identical text — but even then a base-less block is refused,
    /// because git's xmerge auto-merges identical changes before any style
    /// is applied, so a base-less equal-sides block means the file was
    /// hand-edited or concatenated and the surrounding bytes are no longer
    /// merge evidence). Without `|||||||` the parser sees two texts and no
    /// witness for which one changed, and "theirs looks like the original"
    /// is not a proof — so the answer is [`ConflictClass::IndeterminateWithoutBase`],
    /// and the product surface is told to offer the user a re-merge under
    /// `merge.conflictStyle = zdiff3` or manual resolution.
    ///
    /// The `SimpleBothSides` test — both sides changed, differently, and
    /// every ancestor line survives somewhere — is grounded in what git
    /// already refuses: `xmerge` auto-resolves changes git can align apart,
    /// so a block where nobody deleted ancestor content is two additions
    /// competing for one position. `Resolution::Both` on such a block drops
    /// no authored line and no ancestor line, at the cost of repeating a
    /// shared prefix (git's own "ours then theirs" concatenation has the
    /// same property) — a duplicate a human spots in one glance, which is
    /// why this class is one-click and never batch. A block where some
    /// ancestor line vanished from both sides means someone deleted, and
    /// only the author knows whether that was intent: `Conflicting`.
    pub fn classify(&self) -> ConflictClass {
        if !self.has_base {
            return ConflictClass::IndeterminateWithoutBase;
        }
        if self.ours == self.theirs {
            // Either side is byte-equivalent; `Ours` keeps scope filters
            // deterministic. Git would have auto-merged this; treat it as
            // the trivial win it is when a hand-edited file still shows it.
            return ConflictClass::NonConflicting { take: Side::Ours };
        }
        if self.ours == self.base {
            return ConflictClass::NonConflicting { take: Side::Theirs };
        }
        if self.theirs == self.base {
            return ConflictClass::NonConflicting { take: Side::Ours };
        }
        let survives = |needle: &String| {
            self.ours.iter().any(|l| l == needle) || self.theirs.iter().any(|l| l == needle)
        };
        if self.base.iter().all(survives) {
            ConflictClass::SimpleBothSides
        } else {
            ConflictClass::Conflicting
        }
    }

    /// The one-click half of 2.10.3 ("Resolve simple conflicts" in IDEA,
    /// "Resolve All Simple Conflicts" in this UI): fold one block with the
    /// both-sides acceptance that keeps every line, valid only for blocks
    /// [`Self::classify`] calls `SimpleBothSides`. Any other class returns
    /// `None` rather than a guess — a `Conflicting` or base-less block accepted
    /// wholesale is exactly the silent data loss this module exists to prevent.
    /// Batch callers must loop per block themselves; there is deliberately no
    /// "simple plan" that sweeps every `SimpleBothSides` block at once.
    ///
    /// A `Resolution::Both` edit is accepted by [`ConflictFile::edit`] whatever
    /// the class says, because concatenating ours and theirs drops no line — so
    /// this is the gate for the *one-click convenience* (no judgement needed from
    /// the user), not a safety check on the edit itself. The surface's per-block
    /// Accept Left/Right stays available on every block, which DESIGN 2.9.2 asks
    /// for and which is a human decision, not a machine's.
    pub fn simple_resolution(&self) -> Option<Resolution> {
        match self.classify() {
            ConflictClass::SimpleBothSides => Some(Resolution::Both),
            _ => None,
        }
    }
}

impl ConflictFile {
    /// Parses merged worktree text. A 2-way reader on a diff3 file would read
    /// the `|||||||` ancestor lines as part of the ours section and silently
    /// adopt the ancestor when the user picks "ours", so the parser reads the
    /// optional ancestor section here and records its presence
    /// ([`ConflictBlock::has_base`]); the file's overall evidence is
    /// [`Self::style`]. A stray `=======` outside a block is plain text — the
    /// seven-equals sequence occurs legitimately (RST underlines, markdown
    /// tables) and refusing such files would make the editor unusable.
    pub fn parse(text: &str) -> Result<Self, ConflictParseError> {
        if text.is_empty() {
            return Ok(Self {
                segments: Vec::new(),
            });
        }
        let body = text.strip_suffix('\n').unwrap_or(text);
        let lines: Vec<&str> = body.split('\n').collect();
        let mut segments = Vec::new();
        let mut plain: Vec<String> = Vec::new();
        let mut index = 0;
        while index < lines.len() {
            if !is_marker(lines[index], MARKER_OURS) {
                plain.push(lines[index].to_string());
                index += 1;
                continue;
            }
            if !plain.is_empty() {
                segments.push(Segment::Plain(std::mem::take(&mut plain)));
            }
            index += 1;
            let ours_label = label_after(lines[index - 1], MARKER_OURS);
            let mut ours = Vec::new();
            while index < lines.len()
                && !is_marker(lines[index], MARKER_BASE)
                && !is_split(lines[index])
            {
                ours.push(lines[index].to_string());
                index += 1;
            }
            let mut base = Vec::new();
            let mut base_label = String::new();
            let has_base = index < lines.len() && is_marker(lines[index], MARKER_BASE);
            if has_base {
                base_label = label_after(lines[index], MARKER_BASE);
                index += 1;
                while index < lines.len() && !is_split(lines[index]) {
                    base.push(lines[index].to_string());
                    index += 1;
                }
            }
            if index >= lines.len() || !is_split(lines[index]) {
                return Err(ConflictParseError::Malformed);
            }
            index += 1;
            let mut theirs = Vec::new();
            while index < lines.len() && !is_marker(lines[index], MARKER_THEIRS) {
                theirs.push(lines[index].to_string());
                index += 1;
            }
            if index >= lines.len() {
                return Err(ConflictParseError::Unterminated);
            }
            let theirs_label = label_after(lines[index], MARKER_THEIRS);
            index += 1;
            segments.push(Segment::Conflict(ConflictBlock {
                ours,
                base,
                has_base,
                theirs,
                ours_label,
                base_label,
                theirs_label,
            }));
        }
        if !plain.is_empty() {
            segments.push(Segment::Plain(plain));
        }
        Ok(Self { segments })
    }

    pub fn conflicts(&self) -> impl Iterator<Item = &ConflictBlock> {
        self.segments.iter().filter_map(|segment| match segment {
            Segment::Conflict(block) => Some(block),
            Segment::Plain(_) => None,
        })
    }

    pub fn conflict_count(&self) -> usize {
        self.conflicts().count()
    }

    /// Aggregate marker-style evidence for the file; see [`ConflictStyle`] for
    /// why the answer is two-valued rather than merge/diff3/zdiff3.
    pub fn style(&self) -> ConflictStyle {
        ConflictStyle::of_blocks(self.conflicts())
    }

    /// Decide, without touching anything, which non-conflicting blocks a
    /// batch pass may take under `scope` (DESIGN 2.10.3 "Apply All
    /// Non-Conflicting Changes"). Only [`ConflictClass::NonConflicting`]
    /// blocks are eligible; [`ConflictClass::SimpleBothSides`] is excluded on
    /// purpose (one-click per block, not batch — see `classify`), and
    /// [`ConflictClass::IndeterminateWithoutBase`] blocks cannot be decided
    /// by *any* scope, which is why a default-style file yields an empty
    /// plan instead of a wrong one. The scope side is the user's trust
    /// statement (「可仅左/右」): with `OursOnly`, a block that provably only
    /// *theirs* changed is left for a human even though the machine knows
    /// the answer — the user asked to adopt nothing from theirs this pass,
    /// and honouring that beats being clever.
    pub fn auto_plan(&self, scope: AutoApplyScope) -> AutoPlan {
        let mut decisions = Vec::new();
        for (index, block) in self.conflicts().enumerate() {
            let class = block.classify();
            if let ConflictClass::NonConflicting { take } = class {
                if scope.accepts(take) {
                    decisions.push(AutoDecision {
                        block: index,
                        class,
                        resolution: match take {
                            Side::Ours => Resolution::Left,
                            Side::Theirs => Resolution::Right,
                        },
                    });
                }
            }
        }
        AutoPlan { scope, decisions }
    }

    /// Turn an [`AutoPlan`] into the [`ConflictEdit`]s that perform it.
    ///
    /// "Human choices are never overwritten" needs no check here, and that is
    /// the advantage of expressing a batch pass as edits rather than as a
    /// resolution vector: a block the developer already resolved has no markers
    /// left in the text, so it is not in the parse the edits index into and
    /// cannot be touched. The earlier vector model had to *remember* which
    /// slots were already claimed — and a developer who then typed in the result
    /// column broke the correspondence between the vector and the bytes, which
    /// is how a batch pass could overwrite text nobody had decided anything
    /// about. Blocks the plan skips stay in the parse, therefore stay unaddressed,
    /// therefore keep their markers.
    ///
    /// Indices in the returned edits address `self`'s own parse, so the caller
    /// must pass the same text to [`Self::edit`] — the plan is only valid for the
    /// file it was decided from, which is why a plan is never cached across a
    /// refresh.
    pub fn apply_auto(&self, plan: &AutoPlan) -> AutoApply {
        AutoApply {
            edits: plan
                .decisions
                .iter()
                .map(|decision| ConflictEdit {
                    block: decision.block,
                    resolution: decision.resolution,
                })
                .collect(),
            decisions: plan.decisions.clone(),
        }
    }

    /// [`Self::conflicts`] zipped with [`Self::regions`] — the pair every surface
    /// projection needs. A caller that fetches the two collections separately and
    /// rejoins them by searching for the matching index is one grammar change away
    /// from pairing a row with the wrong highlight; zipping here makes the pairing
    /// structural, because both halves walk [`Self::segments`] in the same order
    /// and therefore yield exactly one item per block.
    pub fn blocks_with_regions(&self) -> impl Iterator<Item = (&ConflictBlock, ConflictRegion)> {
        self.conflicts().zip(self.regions())
    }

    /// Locates every block inside the text this file was parsed from.
    ///
    /// A whole-file writer rebuilds the text from a resolution vector, which is
    /// the right model for a machine that owns the text; it is the wrong one for
    /// an editor whose result column is editable (DESIGN 2.9.2). Once the
    /// developer has typed in the result area, no vector reproduces the bytes on
    /// screen, so a later button press cannot be "re-render with a different
    /// vector" — it has to be a targeted substitution. Substitution needs line
    /// offsets, and the surface needs the same offsets to scroll and highlight
    /// the block it is talking about, so the marker grammar stays here and the
    /// surface never learns what a marker looks like.
    ///
    /// Offsets are `[start, end)` line indices into the same line split
    /// [`Self::parse`] performs: `start` is the `<<<<<<<` line, `end` is the
    /// line after the `>>>>>>>`. Because they are derived from the parsed
    /// structure rather than re-scanned, they are exact for the text that was
    /// parsed — which is why [`Self::edit`] parses the text it splices into.
    pub fn regions(&self) -> Vec<ConflictRegion> {
        let mut regions = Vec::new();
        let mut line = 0usize;
        let mut index = 0usize;
        for segment in &self.segments {
            match segment {
                Segment::Plain(lines) => {
                    line += lines.len();
                }
                Segment::Conflict(block) => {
                    // Mirrors the parse grammar exactly: open marker, ours
                    // section, optional ancestor section plus its marker, split
                    // marker, theirs section, close marker. Counting sections
                    // instead of re-reading lines keeps this in step with
                    // `parse` by construction.
                    let markers = 3 + usize::from(block.has_base);
                    let span = markers + block.ours.len() + block.base.len() + block.theirs.len();
                    regions.push(ConflictRegion {
                        block: index,
                        start: line,
                        end: line + span,
                    });
                    line += span;
                    index += 1;
                }
            }
        }
        regions
    }

    /// Applies block edits to `body` and returns the text plus what still needs
    /// a decision. This is the write path a conflict editor uses for *every*
    /// structural change — Accept Left/Right/Both, the one-click simple merge,
    /// the batch pass — so the surface holds one path instead of a splice per
    /// button.
    ///
    /// `body` is authoritative and gets parsed here, not at the caller: block
    /// indices address that parse, and offsets computed against a text the
    /// caller merely *believes* is current are how an editor rewrites the wrong
    /// lines. The contract the surface relies on: line 0 of the returned text
    /// is line 0 of `body`; every line outside an addressed block is passed
    /// through byte-for-byte — including anything typed inside a block that was
    /// *not* addressed — and an empty `edits` returns `body` unchanged apart
    /// from the trailing newline every write path in this module guarantees.
    ///
    /// The returned blocks and regions describe the *result* text, renumbered
    /// from zero, so the surface always addresses the text it is showing rather
    /// than a baseline index that shifts under it; the same type therefore
    /// serves one click, a batch pass and a revert.
    ///
    /// An index outside the parse is reported through
    /// [`ConflictEditOutcome::unknown_blocks`] rather than skipped: the only
    /// realistic source is a stale row (the file changed under the editor), and
    /// a button that silently does nothing is worse than one that says the file
    /// moved.
    ///
    /// A `body` whose markers are damaged yields `Err` — the engine will not
    /// guess at structure it cannot read. Damage introduced *by* an edit (an
    /// adopted section that itself contains marker text) is not an error here
    /// because the text is already what the user asked for; it arrives as
    /// [`ConflictEditOutcome::damaged`] so the surface can refuse to save with a
    /// reason instead of reporting a success it cannot stand behind.
    pub fn edit(
        body: &str,
        edits: &[ConflictEdit],
    ) -> Result<ConflictEditOutcome, ConflictParseError> {
        let parsed = Self::parse(body)?;
        let regions = parsed.regions();
        let stripped = body.strip_suffix('\n').unwrap_or(body);
        let lines: Vec<&str> = if stripped.is_empty() {
            Vec::new()
        } else {
            stripped.split('\n').collect()
        };
        let blocks: Vec<&ConflictBlock> = parsed.conflicts().collect();
        let mut out: Vec<&str> = Vec::with_capacity(lines.len());
        let mut cursor = 0usize;
        for region in &regions {
            // Text between blocks is always verbatim.
            out.extend_from_slice(&lines[cursor..region.start]);
            let replacement: Option<Vec<&str>> = edits
                .iter()
                .find(|edit| edit.block == region.block)
                .and_then(|edit| {
                    let block = blocks[region.block];
                    Some(match edit.resolution {
                        Resolution::Left => {
                            block.ours.iter().map(String::as_str).collect::<Vec<&str>>()
                        }
                        Resolution::Right => block
                            .theirs
                            .iter()
                            .map(String::as_str)
                            .collect::<Vec<&str>>(),
                        // Both sections, ours first: git's own concatenation.
                        Resolution::Both => block
                            .ours
                            .iter()
                            .chain(block.theirs.iter())
                            .map(String::as_str)
                            .collect::<Vec<&str>>(),
                        // Asking to stay unresolved is asking for no change, so
                        // the block is carried over verbatim below.
                        Resolution::Unresolved => return None,
                    })
                });
            match replacement {
                Some(replacement) => out.extend_from_slice(&replacement),
                // Unaddressed, or left unresolved on purpose: emit the block
                // exactly as it stands in `body`, markers and all — which is
                // what preserves text the developer typed inside those markers.
                None => out.extend_from_slice(&lines[region.start..region.end]),
            }
            cursor = region.end;
        }
        out.extend_from_slice(&lines[cursor..]);
        let text = join_lines(&out);
        // Unknown indices are judged against the parse of `body` — the text the
        // caller was looking at — not against the result, or every edit that
        // worked would also be reported as having missed.
        let unknown_blocks: Vec<usize> = edits
            .iter()
            .filter(|edit| !regions.iter().any(|region| region.block == edit.block))
            .map(|edit| edit.block)
            .collect();
        // The result is re-read rather than described from the counts above: the
        // developer may have typed a whole conflict block into the result area,
        // and only a parse of the bytes says so. A failed re-read is carried as
        // the `Err` half — the text is still what the user asked for, but the
        // engine will not present structure inside text it cannot read, which is
        // the whole point of doing the check.
        Ok(ConflictEditOutcome {
            parsed: Self::parse(&text),
            text,
            unknown_blocks,
        })
    }
}

/// One requested change to one block of the text being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConflictEdit {
    /// Ordinal among [`ConflictFile::conflicts`] *of the text passed to
    /// [`ConflictFile::edit`]*, not of some earlier baseline: the text is the
    /// coordinate system, which is what lets the editor hold no parallel
    /// numbering of its own.
    pub block: usize,
    pub resolution: Resolution,
}

/// One block's position inside the text its [`ConflictFile`] was parsed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConflictRegion {
    /// Ordinal among [`ConflictFile::conflicts`], which is the coordinate every
    /// resolution-shaped API in this module uses.
    pub block: usize,
    /// Line index of the opening `<<<<<<<`.
    pub start: usize,
    /// Line index just past the closing `>>>>>>>`.
    pub end: usize,
}

/// Output of [`ConflictFile::edit`]: everything the editor needs to repaint
/// from, so it holds no derived state that could disagree with the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictEditOutcome {
    /// The rewritten text. Newline-terminated when non-empty, which is the same
    /// shape the worktree text arrived in, so the two write paths are
    /// interchangeable at the boundary that writes the file.
    pub text: String,
    /// How much of [`Self::text`] the engine can vouch for: a re-parse of the
    /// result, so the open blocks and their offsets come from one read of one
    /// text and a row can never describe different bytes than its highlight.
    /// `Err` means the result's markers are damaged — the text is still exactly
    /// what the user asked for, but the engine will not present structure it
    /// cannot read, and the surface must refuse to save with
    /// [`ConflictParseError::message_key`] rather than let a "resolved" file
    /// through. The common cause is an adopted section containing marker-shaped
    /// lines, which is normal in a repository whose files document conflicts
    /// (patches, merge-tool fixtures).
    pub parsed: Result<ConflictFile, ConflictParseError>,
    /// Requested block indices the parse of the request text did not contain, in
    /// request order.
    pub unknown_blocks: Vec<usize>,
}

impl ConflictEditOutcome {
    /// The open blocks of [`Self::text`]; empty when the result is unreadable.
    pub fn conflicts(&self) -> impl Iterator<Item = &ConflictBlock> {
        self.parsed.iter().flat_map(|file| file.conflicts())
    }

    /// Line offsets of [`Self::conflicts`] inside [`Self::text`].
    pub fn regions(&self) -> Vec<ConflictRegion> {
        self.parsed.iter().flat_map(|file| file.regions()).collect()
    }

    /// Blocks still open in [`Self::text`] — the header's numerator, read off
    /// the text rather than tallied by the caller. Zero when the result is
    /// unreadable: a file the engine cannot read has no countable blocks.
    pub fn open_count(&self) -> usize {
        self.parsed
            .as_ref()
            .map(|file| file.conflict_count())
            .unwrap_or(0)
    }

    /// [`Self::conflicts`] paired with each block's region, so a projection
    /// cannot pair a row with a different block's offsets.
    pub fn blocks_with_regions(&self) -> Vec<(&ConflictBlock, ConflictRegion)> {
        self.parsed
            .iter()
            .flat_map(|file| file.blocks_with_regions())
            .collect()
    }

    pub fn damaged(&self) -> Option<&ConflictParseError> {
        self.parsed.as_ref().err()
    }
}

fn join_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The one and only marker predicate of this module, and the definition the
/// diff-view banner mirrors: `ui/src/components/diff/conflictMarkers.ts` is
/// documented as a port of this function and [`is_split`]. Two grammars for
/// the same bytes is how one surface calls a file conflicted while another
/// calls it clean, which is what this alignment closed (the engine used to
/// accept any line with the bare token as a prefix).
///
/// A line is a marker iff it is the seven-character token followed by the end
/// of the line, by the single space that separates git's label, or by the
/// trailing CR of a CRLF line; everything from that space to the end is the
/// free-text label ([`label_after`]). Measured on this machine (git
/// 2.56.0.windows.2, `cat -A`, isolated config per .tmp/AGENT-RULES.md §4):
/// - `.tmp/cmb-probe-x9/merge-markers.log` (sections "merge style default
///   (xmerge)", "=merge", "=diff3", "=zdiff3"): open `<<<<<<< HEAD$`, base
///   `||||||| <abbrev>$`, split `=======$`, close `>>>>>>> side$` — token,
///   one space, label, nothing else.
/// - `.tmp/cmb-probe-x9/merge-file-markers.log` ("merge-file -L empty
///   labels") and `.tmp/cfmk-align/crlf-probe.log` ("merge-file label with
///   empty label + diff3"): `git merge-file -L ''` emits the bare tokens
///   `<<<<<<<$` / `|||||||$` / `>>>>>>>$` with no trailing space — the
///   token-alone arm is git output, not leniency.
/// - `.tmp/cfmk-align/crlf-probe.log` ("CRLF worktree merge markers",
///   "merge-file --diff3 CRLF inputs"): in a CRLF worktree every marker line
///   ends `^M$` — the CR follows the label, or the token itself when the
///   label is empty — and [`ConflictFile::parse`] splits on '\n' only, so the
///   CR is part of the line string matched here. Not measured: git emitting
///   a bare CR anywhere else than as the line terminator (a lone-CR file is
///   flagged binary upstream, core/src/domain/eol.rs `looks_binary`), so the
///   CR arm accepts exactly the CRLF remnant and nothing more. The TS side
///   never sees this CR because `core/src/domain/diff.rs` `split_lines`
///   strips it before the DTO reaches the banner; over CR-stripped lines the
///   two predicates accept the same language.
///
/// What the old `starts_with` accepted that this refuses, and what it cost:
/// `.tmp/cfmk-align/probe.log` ("merge, ours side carries 8/6/8-marker
/// content") is byte-exact `git merge` output (zdiff3) whose ours section
/// holds `<<<<<<<< eight angle`, `<<<<<< six angle` and `======= eight
/// equals` — content the user committed. Prefix matching read the 8-equals
/// line as the split line, swallowed the block's real `|||||||` ancestor
/// witness and its lines into "theirs", and reported the block as style
/// `merge` without a base: an 8th marker character is prose (a setext
/// heading, a banner comment, a decorated rule), not a merge boundary.
fn is_marker(line: &str, marker: &str) -> bool {
    match line.strip_prefix(marker) {
        Some(rest) => rest.is_empty() || rest == "\r" || rest.starts_with(' '),
        None => false,
    }
}

/// The split line is stricter even than [`is_marker`]'s label form: exactly
/// the seven-equals token (plus a CRLF line's trailing CR), never a label.
/// Every section of both probe logs cited above shows git emitting `=======$`
/// bare — including `merge-file -L ''`, where the open/close tokens go label
/// -less and the split still carries nothing — so the equality test refuses
/// decorated rules (`======= Section =======`, a 9-wide ASCII separator)
/// without ever refusing a byte git writes. A `=======` outside any block
/// stays plain text for the reason already documented on
/// [`ConflictFile::parse`] (RST/Markdown underlines).
fn is_split(line: &str) -> bool {
    line.strip_suffix('\r').unwrap_or(line) == MARKER_SPLIT
}

/// Git's xdiff writes `marker + space + label` (label free text to end of
/// line, possibly empty). One leading space is git's own separator, not part
/// of the label; anything beyond it is preserved verbatim because the label
/// is free text. One trailing CR is dropped: in a CRLF worktree git writes
/// `<<<<<<< HEAD^M$` — measured in `.tmp/cfmk-align/crlf-probe.log` ("CRLF
/// worktree merge markers") — and that CR is the line terminator, not label
/// text, so it must not reach the UI's label display. This does not touch the
/// file bytes: [`ConflictFile::edit`] passes every line through verbatim and
/// labels are display metadata only.
fn label_after(line: &str, marker: &str) -> String {
    let rest = line[marker.len()..]
        .strip_prefix(' ')
        .unwrap_or(&line[marker.len()..]);
    rest.strip_suffix('\r').unwrap_or(rest).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "top\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feature\nafter\n";

    /// Byte-exact `git merge-file --diff3` output (git 2.56.0.windows.2) for
    /// adjacent edits, ours changing line 2 and theirs changing line 3:
    /// ours `[OB1, b2]` versus theirs `[b1, TB2]` over base `[b1, b2]`. Both
    /// sides changed, every ancestor line survives on some side — the
    /// `SimpleBothSides` shape, and the same inputs in style `merge` (see
    /// `simple_both_sides_untouched_by_batch`) are provably indeterminate.
    const SIMPLE_DIFF3: &str =
        "a1\n<<<<<<< o.txt\nOB1\nb2\n||||||| b.txt\nb1\nb2\n=======\nb1\nTB2\n>>>>>>> t.txt\nc1\n";

    /// A block whose `theirs` equals the ancestor: only ours changed, so
    /// taking ours loses nothing. Constructed rather than probe-derived —
    /// measured on git 2.56.0.windows.2 with `git merge-file`, a one-side-
    /// changed region never survives into a conflict block in any style
    /// because xmerge auto-merges it — so in the wild this shape arrives
    /// from other merge tools, rerere input, or hand-edited files, and the
    /// engine must still classify it correctly.
    const ONE_SIDE_DIFF3: &str =
        "top\n<<<<<<< HEAD\nOB1\nb2\n||||||| merged common ancestors\nb1\nb2\n=======\nb1\nb2\n>>>>>>> br\nend\n";

    /// Byte-exact `git merge-file --zdiff3` output for ours `[SB, b2]` versus
    /// theirs `[SB, OB2]` over base `[b1, b2]` (git 2.56.0.windows.2). The
    /// shared leading line `SB` sits outside the block — zdiff3's boundary
    /// trimming ("removes the matching lines at the boundaries of the
    /// conflict regions if they are the same on both sides", git-config);
    /// `--diff3` on the same inputs keeps `SB` as ours[0]/theirs[0] inside
    /// the region, which is why a 2-way reader on this file would silently
    /// fold the trimmed context into its ours section.
    const ZDIFF3_TRIMMED: &str =
        "a1\nSB\n<<<<<<< o.txt\nb2\n||||||| b.txt\nb1\nb2\n=======\nOB2\n>>>>>>> t.txt\nc1\n";

    #[test]
    fn parses_two_way_conflict() {
        let file = ConflictFile::parse(SAMPLE).unwrap();
        assert_eq!(file.conflict_count(), 1);
        let block = file.conflicts().next().unwrap();
        assert_eq!(block.ours, vec!["ours"]);
        assert_eq!(block.theirs, vec!["theirs"]);
        assert!(block.base.is_empty());
        assert!(!block.has_base);
        assert_eq!(block.ours_label, "HEAD");
        assert_eq!(block.theirs_label, "feature");
        assert!(block.base_label.is_empty());
    }

    #[test]
    fn parses_diff3_base_section() {
        let text = "a\n<<<<<<< HEAD\nleft\n||||||| base\nbase\n=======\nright\n>>>>>>> br\n";
        let file = ConflictFile::parse(text).unwrap();
        let block = file.conflicts().next().unwrap();
        assert_eq!(block.base, vec!["base"]);
        assert!(block.has_base);
        assert_eq!(block.base_label, "base");
        assert_eq!(file.style(), ConflictStyle::WithBase);
    }

    #[test]
    fn style_merge_without_base_sections() {
        let file = ConflictFile::parse(SAMPLE).unwrap();
        assert_eq!(file.style(), ConflictStyle::Merge);
    }

    #[test]
    fn zdiff3_trims_shared_boundary_into_plain_text() {
        let file = ConflictFile::parse(ZDIFF3_TRIMMED).unwrap();
        assert_eq!(file.style(), ConflictStyle::WithBase);
        let block = file.conflicts().next().unwrap();
        // The shared `SB` line is outside the block in zdiff3 output; a
        // 2-way reader would have folded it into ours. The base section is
        // still full ancestor content, which only a diff3-aware parser
        // separates from theirs.
        assert_eq!(block.ours, vec!["b2"]);
        assert_eq!(block.base, vec!["b1", "b2"]);
        assert_eq!(block.theirs, vec!["OB2"]);
        assert_eq!(block.ours_label, "o.txt");
        assert_eq!(block.theirs_label, "t.txt");
        // Leaving it unresolved reproduces the input byte-for-byte: labels and
        // trimmed shape survive, which no re-rendering from sections could
        // promise for a label the parser only stores as free text.
        let outcome = ConflictFile::edit(
            ZDIFF3_TRIMMED,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Unresolved,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, ZDIFF3_TRIMMED);
    }

    #[test]
    fn empty_base_section_is_not_the_same_as_no_base() {
        // Both sides added where the ancestor had nothing: the `|||||||`
        // line is present with zero lines under it.
        let text = "<<<<<<< H\nx\n|||||||\n=======\ny\n>>>>>>> T\n";
        let file = ConflictFile::parse(text).unwrap();
        let block = file.conflicts().next().unwrap();
        assert!(block.has_base);
        assert!(block.base.is_empty());
        // An unaddressed block is carried over verbatim, so the empty section
        // survives — a writer that rebuilt the block from sections would
        // rewrite a diff3 file as a merge file.
        let outcome = ConflictFile::edit(text, &[]).unwrap();
        assert_eq!(outcome.text, text);
    }

    #[test]
    fn classification_without_base_is_indeterminate() {
        // Same two texts that the diff3 fixture proves simple: with the
        // witness gone the only honest answer is "undecidable".
        let merge_text = "a1\n<<<<<<< o.txt\nOB1\nb2\n=======\nb1\nTB2\n>>>>>>> t.txt\nc1\n";
        let file = ConflictFile::parse(merge_text).unwrap();
        assert_eq!(
            file.conflicts().next().unwrap().classify(),
            ConflictClass::IndeterminateWithoutBase
        );
        // Even identical sides do not earn NonConflicting without a base.
        let equal = ConflictBlock {
            ours: vec!["same".into()],
            base: Vec::new(),
            has_base: false,
            theirs: vec!["same".into()],
            ours_label: String::new(),
            base_label: String::new(),
            theirs_label: String::new(),
        };
        assert_eq!(equal.classify(), ConflictClass::IndeterminateWithoutBase);
    }

    #[test]
    fn classification_with_base() {
        let parse_block = |text: &str| {
            let file = ConflictFile::parse(text).unwrap();
            let class = file.conflicts().next().unwrap().classify();
            class
        };
        assert_eq!(parse_block(SIMPLE_DIFF3), ConflictClass::SimpleBothSides);
        assert_eq!(
            parse_block(ONE_SIDE_DIFF3),
            ConflictClass::NonConflicting { take: Side::Ours }
        );
        // Ancestor line `gone` survives on neither side: a real deletion
        // fight, manual.
        assert_eq!(
            parse_block("<<<<<<< H\nx\n||||||| b\ngone\n=======\ny\n>>>>>>> T\n"),
            ConflictClass::Conflicting
        );
        // Identical sides with the witness present: provably nothing lost
        // either way.
        assert_eq!(
            parse_block("<<<<<<< H\nx\n||||||| b\ngone\n=======\nx\n>>>>>>> T\n"),
            ConflictClass::NonConflicting { take: Side::Ours }
        );
    }

    #[test]
    fn auto_plan_applies_only_non_conflicting_and_reports_decisions() {
        let file = ConflictFile::parse(ONE_SIDE_DIFF3).unwrap();
        let plan = file.auto_plan(AutoApplyScope::Both);
        assert_eq!(
            plan.decisions,
            vec![AutoDecision {
                block: 0,
                class: ConflictClass::NonConflicting { take: Side::Ours },
                resolution: Resolution::Left,
            }]
        );
        let applied = file.apply_auto(&plan);
        assert_eq!(
            applied.edits,
            vec![ConflictEdit {
                block: 0,
                resolution: Resolution::Left,
            }]
        );
        // (i) parse -> auto-resolve -> edit -> parse: nothing left.
        let outcome = ConflictFile::edit(ONE_SIDE_DIFF3, &applied.edits).unwrap();
        assert_eq!(outcome.conflicts().count(), 0);
        assert_eq!(outcome.regions(), Vec::new());
        assert_eq!(outcome.damaged(), None);
        // (ii) everything outside the markers is byte-identical.
        assert_eq!(outcome.text, "top\nOB1\nb2\nend\n");
    }

    #[test]
    fn scope_restrictes_which_sides_the_batch_may_take() {
        // Block 0: only ours changed (take Ours). Block 1: only theirs
        // changed (take Theirs).
        let text = "<<<<<<< H\nOB1\n||||||| b\nb1\n=======\nb1\n>>>>>>> T\nmid\n<<<<<<< H\nc1\n||||||| b\nc1\n=======\nTC1\n>>>>>>> T\n";
        let file = ConflictFile::parse(text).unwrap();
        let both = file.auto_plan(AutoApplyScope::Both);
        assert_eq!(both.decisions.len(), 2);
        let ours = file.auto_plan(AutoApplyScope::OursOnly);
        assert_eq!(
            ours.decisions,
            vec![AutoDecision {
                block: 0,
                class: ConflictClass::NonConflicting { take: Side::Ours },
                resolution: Resolution::Left,
            }]
        );
        let theirs = file.auto_plan(AutoApplyScope::TheirsOnly);
        assert_eq!(theirs.decisions.len(), 1);
        assert_eq!(theirs.decisions[0].block, 1);
        assert_eq!(theirs.decisions[0].resolution, Resolution::Right);
    }

    #[test]
    fn two_way_file_is_never_auto_applied_in_any_scope() {
        // The adversarial case: default `merge.conflictStyle = merge` bytes.
        let file = ConflictFile::parse(SAMPLE).unwrap();
        for scope in [
            AutoApplyScope::Both,
            AutoApplyScope::OursOnly,
            AutoApplyScope::TheirsOnly,
        ] {
            let plan = file.auto_plan(scope);
            assert!(plan.decisions.is_empty(), "{scope:?} decided something");
            let applied = file.apply_auto(&plan);
            assert!(applied.edits.is_empty());
            // (iii) An empty batch is byte-identical, which is what makes the
            // button's "nothing to do" case free rather than a rewrite.
            let outcome = ConflictFile::edit(SAMPLE, &applied.edits).unwrap();
            assert_eq!(outcome.text, SAMPLE);
        }
    }

    #[test]
    fn simple_both_sides_untouched_by_batch_but_one_click_resolvable() {
        let file = ConflictFile::parse(SIMPLE_DIFF3).unwrap();
        // The same content without the ancestor witness (git merge style,
        // measured from `git merge-file` on identical inputs) — also never
        // batched, because nothing is knowable.
        let merge_twin = "a1\n<<<<<<< o.txt\nOB1\nb2\n=======\nb1\nTB2\n>>>>>>> t.txt\nc1\n";
        for text in [SIMPLE_DIFF3, merge_twin] {
            let file = ConflictFile::parse(text).unwrap();
            for scope in [
                AutoApplyScope::Both,
                AutoApplyScope::OursOnly,
                AutoApplyScope::TheirsOnly,
            ] {
                assert!(file.auto_plan(scope).decisions.is_empty(), "{scope:?}");
            }
        }
        // The diff3 block is one-click eligible...
        assert_eq!(
            file.conflicts().next().unwrap().classify(),
            ConflictClass::SimpleBothSides
        );
        assert_eq!(
            file.conflicts().next().unwrap().simple_resolution(),
            Some(Resolution::Both)
        );
        // ...and Both drops every authored and ancestor line.
        let outcome = ConflictFile::edit(
            SIMPLE_DIFF3,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Both,
            }],
        )
        .unwrap();
        for line in ["OB1", "b2", "b1", "TB2"] {
            assert!(outcome.text.contains(line), "lost {line}");
        }
        // The merge twin is not, even though its texts are identical —
        // without the witness the engine cannot promise Both loses nothing.
        let twin = ConflictFile::parse(merge_twin).unwrap();
        assert_eq!(twin.conflicts().next().unwrap().simple_resolution(), None);
        // A `Conflicting` block is likewise refused.
        let hard =
            ConflictFile::parse("<<<<<<< H\nx\n||||||| b\ngone\n=======\ny\n>>>>>>> T\n").unwrap();
        assert_eq!(hard.conflicts().next().unwrap().simple_resolution(), None);
    }

    #[test]
    fn batch_touches_only_the_block_it_decides() {
        // Mixed file: one batchable block plus one human block.
        let text = "<<<<<<< HEAD\nOB1\n||||||| merged common ancestors\nb1\n=======\nb1\n>>>>>>> br\nmid\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> br\n";
        let file = ConflictFile::parse(text).unwrap();
        let plan = file.auto_plan(AutoApplyScope::Both);
        // Block 1 has no ancestor section: refused, IndeterminateWithoutBase.
        assert_eq!(plan.decisions.len(), 1);
        let applied = file.apply_auto(&plan);
        let outcome = ConflictFile::edit(text, &applied.edits).unwrap();
        // The whole seven-line block becomes its adopted side — the ancestor
        // section is not carried, which is exactly what "take ours" means.
        assert_eq!(
            outcome.text,
            "OB1\nmid\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> br\n"
        );
        // The human block survives with its own new offsets, which is all the
        // revert needs: the surface keeps the text from before the click.
        assert_eq!(
            outcome.regions(),
            vec![ConflictRegion {
                block: 0,
                start: 2,
                end: 7
            }]
        );
    }

    #[test]
    fn batch_cannot_reach_a_block_the_surface_already_resolved() {
        // The developer chose Right on the only block, so the live text no
        // longer has markers there. Re-running the batch on that text is a
        // no-op rather than an overwrite — structurally, because a resolved
        // block is not in the parse and therefore not addressable.
        let file = ConflictFile::parse(ONE_SIDE_DIFF3).unwrap();
        let plan = file.auto_plan(AutoApplyScope::Both);
        assert_eq!(plan.decisions.len(), 1);
        let human = ConflictFile::edit(
            ONE_SIDE_DIFF3,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Right,
            }],
        )
        .unwrap();
        assert_eq!(human.text, "top\nb1\nb2\nend\n");
        let after = ConflictFile::edit(&human.text, &file.apply_auto(&plan).edits).unwrap();
        assert_eq!(after.text, human.text);
        // The plan still *describes* the decision it would have made, so the
        // surface can explain an Apply All that did nothing.
        assert_eq!(after.unknown_blocks, vec![0]);
    }

    #[test]
    fn resolved_text_holds_only_the_adopted_side() {
        let outcome = ConflictFile::edit(
            SAMPLE,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Left,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, "top\nours\nafter\n");
        let outcome = ConflictFile::edit(
            SAMPLE,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Right,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, "top\ntheirs\nafter\n");
        let outcome = ConflictFile::edit(
            SAMPLE,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Both,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, "top\nours\ntheirs\nafter\n");
    }

    #[test]
    fn a_body_with_no_markers_reads_as_resolved() {
        let outcome = ConflictFile::edit(SAMPLE, &[]).unwrap();
        let reparsed = ConflictFile::parse(&outcome.text).unwrap();
        assert_eq!(reparsed.conflict_count(), 1);
        assert_eq!(ConflictFile::parse("clean\n").unwrap().conflict_count(), 0);
    }

    #[test]
    fn malformed_input_is_rejected() {
        assert_eq!(
            ConflictFile::parse("<<<<<<< HEAD\nours\n"),
            Err(ConflictParseError::Malformed)
        );
        let text = "<<<<<<< HEAD\nours\n=======\ntheirs\n";
        assert_eq!(
            ConflictFile::parse(text),
            Err(ConflictParseError::Unterminated)
        );
    }

    /// Two blocks separated by plain text, so block numbering and offset
    /// shifting are both exercised by every `edit` assertion below.
    const TWO_BLOCKS: &str = "top\n<<<<<<< HEAD\nA-ours\n=======\nA-theirs\n>>>>>>> br\nmid\n<<<<<<< HEAD\nB-ours\n=======\nB-theirs\n>>>>>>> br\ntail\n";

    /// The same file after the developer typed a line inside the *second*
    /// block's ours section by hand. Nothing about it is special except that it
    /// proves the live text is the only structure `edit` trusts: no baseline
    /// vector could describe it.
    const TYPED_INSIDE: &str = "top\n<<<<<<< HEAD\nA-ours\n=======\nA-theirs\n>>>>>>> br\nmid\n<<<<<<< HEAD\nB-ours\nB-extra\n=======\nB-theirs\n>>>>>>> br\ntail\n";

    /// Splits the way [`ConflictFile::parse`] does, for offset assertions.
    /// A plain `fn`, not a closure: a closure cannot name the lifetime it ties
    /// its `&str` items to the argument's `&str` with, so the return type would
    /// be rejected for borrowing from `text`.
    fn lines_of(text: &str) -> Vec<&str> {
        let body = text.strip_suffix('\n').unwrap_or(text);
        body.split('\n').collect()
    }

    #[test]
    fn regions_bracket_the_marker_lines() {
        for text in [SAMPLE, SIMPLE_DIFF3, ZDIFF3_TRIMMED] {
            let file = ConflictFile::parse(text).unwrap();
            let regions = file.regions();
            assert_eq!(regions.len(), 1);
            let lines = lines_of(text);
            let region = regions[0];
            assert_eq!(region.block, 0);
            assert!(
                lines[region.start].starts_with(MARKER_OURS),
                "start must be the open marker: {:?}",
                lines[region.start]
            );
            assert!(
                lines[region.end - 1].starts_with(MARKER_THEIRS),
                "end must sit just past the close marker: {:?}",
                lines[region.end - 1]
            );
            assert!(region.end <= lines.len());
        }
        // Explicit offsets for the two-way and diff3 shapes, so a grammar
        // change in `parse` cannot drift `regions` silently.
        assert_eq!(
            ConflictFile::parse(SAMPLE).unwrap().regions(),
            vec![ConflictRegion {
                block: 0,
                start: 1,
                end: 6
            }]
        );
        assert_eq!(
            ConflictFile::parse(SIMPLE_DIFF3).unwrap().regions(),
            vec![ConflictRegion {
                block: 0,
                start: 1,
                end: 11
            }]
        );
    }

    #[test]
    fn regions_number_blocks_in_text_order() {
        let regions = ConflictFile::parse(TWO_BLOCKS).unwrap().regions();
        assert_eq!(
            regions,
            vec![
                ConflictRegion {
                    block: 0,
                    start: 1,
                    end: 6
                },
                ConflictRegion {
                    block: 1,
                    start: 7,
                    end: 12
                },
            ]
        );
    }

    #[test]
    fn edit_without_edits_is_identity() {
        let outcome = ConflictFile::edit(TWO_BLOCKS, &[]).unwrap();
        assert_eq!(outcome.text, TWO_BLOCKS);
        assert_eq!(outcome.conflicts().count(), 2);
        assert_eq!(outcome.unknown_blocks, Vec::<usize>::new());
        assert_eq!(outcome.damaged(), None);
        assert_eq!(
            outcome.regions(),
            ConflictFile::parse(TWO_BLOCKS).unwrap().regions()
        );
    }

    #[test]
    fn edit_renumbers_and_reoffsets_the_surviving_blocks() {
        let outcome = ConflictFile::edit(
            TWO_BLOCKS,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Left,
            }],
        )
        .unwrap();
        assert_eq!(
            outcome.text,
            "top\nA-ours\nmid\n<<<<<<< HEAD\nB-ours\n=======\nB-theirs\n>>>>>>> br\ntail\n"
        );
        // The second block is now the only one, at its new offsets.
        let blocks: Vec<&ConflictBlock> = outcome.conflicts().collect();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].ours, vec!["B-ours"]);
        assert_eq!(
            outcome.regions(),
            vec![ConflictRegion {
                block: 0,
                start: 3,
                end: 8
            }]
        );
    }

    #[test]
    fn edit_keeps_text_typed_inside_an_unaddressed_block() {
        let outcome = ConflictFile::edit(
            TYPED_INSIDE,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Right,
            }],
        )
        .unwrap();
        assert!(outcome.text.contains("B-extra"));
        assert_eq!(
            outcome.conflicts().next().unwrap().ours,
            vec!["B-ours", "B-extra"]
        );
        // Offsets describe the hand-edited block, not a re-rendered baseline one:
        // six lines (open marker, two ours, split, theirs, close).
        let regions = outcome.regions();
        assert_eq!(regions[0].end - regions[0].start, 6);
    }

    #[test]
    fn edit_accepts_both_as_ours_then_theirs() {
        let outcome = ConflictFile::edit(
            SAMPLE,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Both,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, "top\nours\ntheirs\nafter\n");
        assert_eq!(outcome.conflicts().count(), 0);
        assert!(outcome.regions().is_empty());
    }

    #[test]
    fn edit_of_unresolved_changes_nothing_and_keeps_the_block() {
        let outcome = ConflictFile::edit(
            TWO_BLOCKS,
            &[ConflictEdit {
                block: 1,
                resolution: Resolution::Unresolved,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, TWO_BLOCKS);
        assert_eq!(outcome.regions().len(), 2);
    }

    #[test]
    fn edit_reports_indices_the_parse_does_not_contain() {
        let outcome = ConflictFile::edit(
            TWO_BLOCKS,
            &[
                ConflictEdit {
                    block: 7,
                    resolution: Resolution::Left,
                },
                ConflictEdit {
                    block: 0,
                    resolution: Resolution::Left,
                },
            ],
        )
        .unwrap();
        // Request order, so the surface can point at the row it clicked.
        assert_eq!(outcome.unknown_blocks, vec![7]);
        assert_eq!(
            outcome.text,
            "top\nA-ours\nmid\n<<<<<<< HEAD\nB-ours\n=======\nB-theirs\n>>>>>>> br\ntail\n"
        );
    }

    #[test]
    fn edit_refuses_a_body_it_cannot_read() {
        assert_eq!(
            ConflictFile::edit("<<<<<<< HEAD\nours\n=======\ntheirs\n", &[]),
            Err(ConflictParseError::Unterminated)
        );
    }

    #[test]
    fn edit_reports_damage_introduced_by_an_adopted_side() {
        // A file whose ours section legitimately contains an open marker — a
        // patch, a merge-tool fixture — resolves to text that no longer parses.
        // The text is still what the user asked for, so this is a report rather
        // than a failure, and the surface must refuse to save on it.
        let body = "<<<<<<< HEAD\n<<<<<<< nested\n=======\ntheirs\n>>>>>>> br\n";
        let outcome = ConflictFile::edit(
            body,
            &[ConflictEdit {
                block: 0,
                resolution: Resolution::Left,
            }],
        )
        .unwrap();
        assert_eq!(outcome.text, "<<<<<<< nested\n");
        assert_eq!(outcome.conflicts().count(), 0);
        assert_eq!(outcome.damaged(), Some(&ConflictParseError::Malformed));
    }

    #[test]
    fn edit_of_every_block_leaves_no_conflicts() {
        let outcome = ConflictFile::edit(
            TWO_BLOCKS,
            &[
                ConflictEdit {
                    block: 0,
                    resolution: Resolution::Right,
                },
                ConflictEdit {
                    block: 1,
                    resolution: Resolution::Both,
                },
            ],
        )
        .unwrap();
        assert_eq!(outcome.text, "top\nA-theirs\nmid\nB-ours\nB-theirs\ntail\n");
        assert_eq!(outcome.conflicts().count(), 0);
        assert_eq!(outcome.open_count(), 0);
        // The invariant behind 「0/0」: the text is the check, not a vector.
        assert_eq!(
            ConflictFile::parse(&outcome.text).unwrap().conflict_count(),
            0
        );
    }

    /// The probe-fixture bytes this test block uses, byte-exact from
    /// `.tmp/cfmk-align/probe.log` ("merge, ours side carries 8/6/8-marker
    /// content", git 2.56.0.windows.2, `cat -A` verified): a real zdiff3 block
    /// whose ours section *itself* contains `<<<<<<<<`, `<<<<<<`, `=======`
    /// plus a label and `======` plus a label. Under the old `starts_with`
    /// predicate the 8-equals line was read as the split line, the block's
    /// real `|||||||` witness and its lines were swallowed into "theirs", and
    /// the file reported style `merge` with no base — the engine auto-merge
    /// judgements silently keyed off a fiction. The aligned predicate reads it
    /// exactly as git wrote it.
    const MARKER_SHAPED_CONTENT: &str = "l1\n<<<<<<< HEAD\n<<<<<<<< eight angle\n<<<<<< six angle\n======= eight equals\n====== seven-equals-with-label-no-space\n||||||| 99b20a1\nplain\n=======\nTHEIRS\n>>>>>>> side2\nl3\n";

    /// Direct truth table for the grammar, one row per accepted and refused
    /// shape; every `true` row is a byte string from the probe logs cited on
    /// [`is_marker`]/[`is_split`], every `false` row is content the same logs
    /// show living *inside* files git considers non-conflicted at those
    /// lines (8/6/8-marker content, decorated rules, indented mentions).
    #[test]
    fn marker_predicate_matches_measured_git_shapes() {
        // (line, token, accepted) — the `true` rows are byte strings from the
        // probe logs cited on [`is_marker`], the `false` rows are content the
        // same logs show living *inside* files at those lines (8/6/8-marker
        // content, decorated rules, indented and mid-line mentions).
        let rows: &[(&str, &str, bool)] = &[
            // Accepted: exactly what git emits.
            ("<<<<<<< HEAD", MARKER_OURS, true),
            ("<<<<<<<", MARKER_OURS, true),
            ("<<<<<<<\r", MARKER_OURS, true),
            ("||||||| d81ae90", MARKER_BASE, true),
            ("|||||||", MARKER_BASE, true),
            (">>>>>>> side", MARKER_THEIRS, true),
            (">>>>>>>", MARKER_THEIRS, true),
            ("|||||||\r", MARKER_BASE, true),
            // Refused: token not at column 0, extra token characters, or a
            // non-space byte glued to the token — none of these is a shape
            // git emits (no probe-log section contains such a marker).
            ("  <<<<<<< indented", MARKER_OURS, false),
            ("text <<<<<<< mid-line", MARKER_OURS, false),
            ("<<<<<<<< eight angle", MARKER_OURS, false),
            ("<<<<<< six angle", MARKER_OURS, false),
            ("<<<<<<<x no space", MARKER_OURS, false),
            (">>>>>>>> close too wide", MARKER_THEIRS, false),
            (">>>>>>>close no space", MARKER_THEIRS, false),
            ("|||||||| eight pipes", MARKER_BASE, false),
        ];
        for (line, token, accepted) in rows {
            assert_eq!(is_marker(line, token), *accepted, "is_marker({line:?})");
        }
        // The split line has its own stricter arm (measured: git never labels
        // it), including the CRLF form — `<<<<<<<^M$` … `=======^M$` are
        // byte-exact from `.tmp/cfmk-align/crlf-probe.log` ("merge-file --diff3
        // CRLF inputs" and the CRLF worktree section).
        for line in ["=======", "=======\r"] {
            assert!(is_split(line), "is_split({line:?})");
        }
        for line in [
            "======= eight equals",
            "======= Section =======",
            "========",
            "=========",
            "====== labelled but only six",
            "=======\r ",
            "======",
            " =======",
        ] {
            assert!(!is_split(line), "is_split({line:?})");
        }
    }

    /// Plain merge-style region, shape byte-exact from
    /// `.tmp/cmb-probe-x9/merge-markers.log` ("merge style default (xmerge)"):
    /// unlabelled *content*, labelled open/close. Asserted on the parsed
    /// structure, not a boolean.
    #[test]
    fn parses_plain_merge_style_region_token_exact() {
        let text = "l1\n<<<<<<< HEAD\nMAIN\n=======\nSIDE\n>>>>>>> side\nl3\n";
        let file = ConflictFile::parse(text).unwrap();
        assert_eq!(
            file.segments,
            vec![
                Segment::Plain(vec!["l1".into()]),
                Segment::Conflict(ConflictBlock {
                    ours: vec!["MAIN".into()],
                    base: Vec::new(),
                    has_base: false,
                    theirs: vec!["SIDE".into()],
                    ours_label: "HEAD".into(),
                    base_label: String::new(),
                    theirs_label: "side".into(),
                }),
                Segment::Plain(vec!["l3".into()]),
            ]
        );
        assert_eq!(file.style(), ConflictStyle::Merge);
        assert_eq!(
            file.regions(),
            vec![ConflictRegion {
                block: 0,
                start: 1,
                end: 6
            }]
        );
    }

    /// The same block with both labels present (`<<<<<<< HEAD` /
    /// `>>>>>>> feature`): label text is carried verbatim and never changes
    /// what counts as a boundary.
    #[test]
    fn parses_labelled_region_with_both_labels() {
        let file = ConflictFile::parse(SAMPLE).unwrap();
        assert_eq!(file.conflict_count(), 1);
        let block = file.conflicts().next().unwrap();
        assert_eq!(block.ours_label, "HEAD");
        assert_eq!(block.theirs_label, "feature");
        assert!(!block.has_base);
    }

    /// A bare unlabelled region — the `git merge-file -L ''` shape measured in
    /// `.tmp/cmb-probe-x9/merge-file-markers.log` ("merge-file -L empty
    /// labels"): every token stands alone with no trailing space.
    #[test]
    fn parses_bare_unlabelled_region() {
        let text = "l1\n<<<<<<<\nOURS\n=======\nTHEIRS\n>>>>>>>\nl3\n";
        let file = ConflictFile::parse(text).unwrap();
        let blocks: Vec<&ConflictBlock> = file.conflicts().collect();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].ours, vec!["OURS"]);
        assert_eq!(blocks[0].theirs, vec!["THEIRS"]);
        assert!(blocks[0].ours_label.is_empty());
        assert!(blocks[0].theirs_label.is_empty());
        assert!(!blocks[0].has_base);
    }

    /// A zdiff3 block whose ours content itself contains marker-shaped lines
    /// (see [`MARKER_SHAPED_CONTENT`]): every decoy stays in `ours`, the
    /// `|||||||` witness is found where git wrote it, and the block survives
    /// an untouched edit byte-for-byte. This is the regression the old prefix
    /// predicate shipped: it ended `ours` at `======= eight equals` and lost
    /// `has_base`.
    #[test]
    fn eight_and_labelled_equals_markers_are_content_not_boundaries() {
        let file = ConflictFile::parse(MARKER_SHAPED_CONTENT).unwrap();
        assert_eq!(file.conflict_count(), 1);
        let block = file.conflicts().next().unwrap();
        assert_eq!(
            block.ours,
            vec![
                "<<<<<<<< eight angle",
                "<<<<<< six angle",
                "======= eight equals",
                "====== seven-equals-with-label-no-space",
            ]
        );
        assert!(block.has_base);
        assert_eq!(block.base, vec!["plain"]);
        assert_eq!(block.theirs, vec!["THEIRS"]);
        assert_eq!(block.ours_label, "HEAD");
        assert_eq!(block.theirs_label, "side2");
        assert_eq!(file.style(), ConflictStyle::WithBase);
        // Offsets bracket the whole ten-line block (open + 4 ours + base
        // marker + 1 base + split + 1 theirs + close), not a prefix of it.
        assert_eq!(
            file.regions(),
            vec![ConflictRegion {
                block: 0,
                start: 1,
                end: 11
            }]
        );
        let outcome = ConflictFile::edit(MARKER_SHAPED_CONTENT, &[]).unwrap();
        assert_eq!(outcome.text, MARKER_SHAPED_CONTENT);
    }

    /// The false positive the diff-view banner was built to refuse, now
    /// refused identically here: a Markdown setext heading double-underlined
    /// with `========` (and a bare `=======` underline), pure file content
    /// with no conflict anywhere. Decoy bytes from
    /// `.tmp/cfmk-align/probe.log` ("merge zdiff3, decoy context lines");
    /// the `=======` width itself from
    /// `.tmp/cmb-probe-x9/merge-markers.log` ("merge style default (xmerge)").
    /// On this fixture old and new agree (a setext line can only enter as
    /// content because regions open on `<<<<<<<`), so this test pins the
    /// surface agreement the alignment is about. The old predicate's real
    /// damage with the same bytes *inside* a block — a genuine open marker
    /// earlier in the file and the 8-equals setext underline consumed as the
    /// split line, losing the ancestor witness — is what
    /// [`eight_and_labelled_equals_markers_are_content_not_boundaries`] pins.
    #[test]
    fn markdown_setext_underlines_are_plain_text() {
        let text = "Title\n========\n\nSection\n=======\nbody\n";
        let file = ConflictFile::parse(text).unwrap();
        assert_eq!(file.conflicts().count(), 0);
        assert_eq!(file.style(), ConflictStyle::Merge);
        assert_eq!(file.regions(), Vec::new());
        assert_eq!(
            file.segments,
            vec![Segment::Plain(
                ["Title", "========", "", "Section", "=======", "body"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            )]
        );
    }

    /// A lone `<<<<<<<` with no split line is damaged input, not a block
    /// (git always writes the split — measured: no probe-log section shows a
    /// block without `=======`).
    #[test]
    fn lone_open_marker_without_split_is_malformed() {
        assert_eq!(
            ConflictFile::parse("<<<<<<< HEAD\nonly ours text\n"),
            Err(ConflictParseError::Malformed)
        );
        // And a decorated 8-equals line never substitutes for the split.
        assert_eq!(
            ConflictFile::parse("<<<<<<< HEAD\nours\n========\ntheirs\n>>>>>>> x\n"),
            Err(ConflictParseError::Malformed)
        );
    }

    /// A lone `=======` with no markers around it is plain text (RST/Markdown
    /// underlines; see [`ConflictFile::parse`]), and one sitting between two
    /// ordinary lines parses as text, never as a half-open block.
    #[test]
    fn lone_split_line_without_markers_is_plain_text() {
        let file = ConflictFile::parse("before\n=======\nafter\n").unwrap();
        assert_eq!(file.conflict_count(), 0);
        assert_eq!(file.regions(), Vec::new());
        assert_eq!(
            file.segments,
            vec![Segment::Plain(
                ["before", "=======", "after"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            )]
        );
    }

    /// An indented or mid-line marker never opens, continues, or closes a
    /// region: the whole file is one plain segment. Git writes markers at
    /// column 0 — the token is never preceded by anything in any probe-log
    /// section — and indented copies are how a file *documents* conflicts
    /// (indented code samples in docs), exactly the corpus a prefix parser
    /// mis-reads.
    #[test]
    fn indented_and_mid_line_markers_never_open_a_region() {
        let text =
            "intro\n    <<<<<<< HEAD\n    ours\n    =======\n    theirs\n    >>>>>>> x\noutro\n";
        let file = ConflictFile::parse(text).unwrap();
        assert_eq!(file.conflicts().count(), 0);
        assert_eq!(file.segments.len(), 1);
        // Mid-line mentions inside an otherwise real block stay section text:
        // the open/close mentions below cannot close the real region early.
        let with_mention =
            "<<<<<<< HEAD\nsee <<<<<<< inline\n=======\nmention >>>>>>> inline\n>>>>>>> real\n";
        let file = ConflictFile::parse(with_mention).unwrap();
        let block = file.conflicts().next().unwrap();
        assert_eq!(block.ours, vec!["see <<<<<<< inline"]);
        assert_eq!(block.theirs, vec!["mention >>>>>>> inline"]);
    }

    /// A CRLF worktree keeps its markers parseable. Byte-exact
    /// `<<<<<<<^M$` … `>>>>>>>^M$` blocks from
    /// `.tmp/cfmk-align/crlf-probe.log` ("CRLF worktree merge markers",
    /// "merge-file --diff3 CRLF inputs") and the bare-token CRLF form from
    /// `.tmp/cfmk-align/probe2.log` are recognised with their CR tolerated
    /// ([`is_marker`]); the CR stays part of the stored label because the
    /// write path passes every other byte of the file through verbatim. Not
    /// measured: git behaviour for a *lone* CR (no `\n`) anywhere — a
    /// lone-CR file is flagged binary upstream (`looks_binary`, eol.rs) and
    /// never reaches this parser.
    #[test]
    fn crlf_worktree_markers_are_recognised() {
        let text = "top\r\n<<<<<<< HEAD\r\nMAIN\r\n=======\r\nSIDE\r\n>>>>>>> side\r\nend\r\n";
        let file = ConflictFile::parse(text).unwrap();
        assert_eq!(file.conflict_count(), 1);
        let block = file.conflicts().next().unwrap();
        // Section lines keep their CR verbatim — only markers and labels
        // interpret it, so an untouched edit can return the file byte-for-byte.
        assert_eq!(block.ours, vec!["MAIN\r"]);
        assert_eq!(block.theirs, vec!["SIDE\r"]);
        // Labels carry no CR even though the line does: the CR is git's line
        // terminator, not label text ([`label_after`]).
        assert_eq!(block.ours_label, "HEAD");
        assert_eq!(block.theirs_label, "side");
        // The CRLF bare-token form, merged verbatim from the two probes above.
        let bare =
            "a\r\n<<<<<<<\r\nOURS\r\n|||||||\r\nbase\r\n=======\r\nTHEIRS\r\n>>>>>>>\r\nc\r\n";
        let file = ConflictFile::parse(bare).unwrap();
        let block = file.conflicts().next().unwrap();
        assert!(block.has_base);
        assert_eq!(block.base, vec!["base\r"]);
        assert!(block.ours_label.is_empty());
        assert_eq!(file.style(), ConflictStyle::WithBase);
        // An untouched edit is byte-identity, CRs included — the invariant
        // `edit` documents, checked on the CRLF shape the parser now accepts.
        let outcome = ConflictFile::edit(bare, &[]).unwrap();
        assert_eq!(outcome.text, bare);
    }
}
