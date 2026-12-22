//! Three-way alignment of base / staged / local for the 3-pane staging view
//! (DESIGN.md 2.11.2 「Compare HEAD, Staged and Local Versions」, layout sibling
//! :473). Conflict-marker *parsing* stays in [`crate::domain::conflict`]; this
//! module aligns three *unparsed* versions and decides, per region, what the
//! editable middle column starts from and what the user's choices assemble to.
//!
//! Product frame: the user is about to *stage*. base = HEAD, staged = index
//! (what a stage write would persist), local = worktree. 「Both changed」 is not
//! an error here — it is the reason this view exists (「同行多处修改的精细暂存」),
//! so it is a first-class region kind, never routed through an error type.

use super::diff::{myers_ops, split_lines, Op, MAX_MYERS_LINES};

/// Three-way alignment decided by the two pairwise walks below. Both use
/// [`myers_ops`] and inherit its guards from `diff.rs` for the *same* purpose:
/// `MAX_MYERS_EDIT_DISTANCE` bounds the pairwise search (a `None` return means
/// the true distance exceeded it — a completed run is bounded by construction)
/// and `MAX_MYERS_LINES` bounds the whole input. What differs is the meaning of
/// a breach downstream (see [`ThreeWay::TooLargeToAlign`]): `diff.rs` still
/// returns a plausible diff from its coarse fallback, but a plausible-looking
/// wrong three-way alignment would silently corrupt what the user stages, so
/// here a breach is a loud "fall back" instead. The caller's fallback is the
/// ordinary two-pane view.
// Measured by clippy 1.96: `Aligned(ThreeWayAlignment)` carries ≥240 bytes
// (nine `Vec` fields at 24 bytes each), so the enum is ≥240 bytes against an
// empty `TooLargeToAlign`. Boxed anyway? No, deliberately: the variant's
// payload already owns three full byte copies of the sources plus their
// split-line and terminator vectors — a computed alignment is ≥9 heap
// allocations before the enum moves once, and every move of `ThreeWay` is a
// 240-byte memcpy against that payload, not a copy of its data. Boxing would
// add one more allocation plus an indirection on exactly the per-diff path
// (three-pane read and staging apply) that the DESIGN.md 3 RSS budget cares
// about, to save 240 bytes of stack the same path spends megabytes of heap on
// — the wrong direction for the stated budget. Revisit if
// [`ThreeWayAlignment`] ever shrinks to a small fixed inline payload (e.g.
// regions-only with the sources borrowed), or if profiling shows alignment
// moves costing time on this path.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreeWay {
    /// Regions in ascending document order; total and lossless — concatenating
    /// the base/staged/local ranges over all regions reproduces each source
    /// exactly ([`ThreeWayAlignment::assert_partition`]).
    Aligned(ThreeWayAlignment),
    /// At least one pairwise diff hit a Myers guard (a side longer than
    /// `MAX_MYERS_LINES`, or changed more than `MAX_MYERS_EDIT_DISTANCE`): the
    /// alignment is *not computed*, never approximated. Distinguishable from
    /// `Aligned` with zero changed regions ("nothing differs") by construction.
    TooLargeToAlign,
}

/// A side of the comparison. Deliberately a new type: [`super::conflict::Side`]
/// names a `<<<<<<<`/`=======` pair (`Ours`/`Theirs`) and has no name for
/// base or for "neither" — reusing it would fork a near-identical enum or lie
/// about unmerged index stages, so this one speaks the product's column names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Base,
    Staged,
    Local,
}

impl Version {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Staged => "staged",
            Self::Local => "local",
        }
    }
}

/// Half-open line range `[start, end)` into one source version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub start: usize,
    pub end: usize,
}

impl Range {
    pub const fn len(self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }
}

/// How a region's three sides relate. Named by *change* (what moved away from
/// base), not by file lifecycle: added/deleted/modified is not observable on
/// byte content — an "added file" is exactly "empty base, both sides changed"
/// and a "deleted file" is "one side emptied", which the changed-both and
/// changed-staged/local kinds respectively carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    /// All three sides hold the same lines; nothing to decide.
    Stable,
    /// Only staged differs from base; the index already holds the answer.
    ChangedStaged,
    /// Only local differs from base; the worktree holds the answer.
    ChangedLocal,
    /// Staged and local are the same *and* differ from base. Git 2.56
    /// auto-merges this (`merge-file` rc=0 — `.tmp/tw3-align` oracle); for
    /// staging it is simply "already staged, nothing left here".
    BothSame,
    /// Both sides changed *differently* — the 精细暂存 case, first-class.
    BothChanged,
}

/// One region of the partition plus the ranges it occupies in each source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub index: usize,
    pub kind: RegionKind,
    pub base: Range,
    pub staged: Range,
    pub local: Range,
}

/// What each side holds for a region, with lines framed exactly as
/// [`split_lines`] frames them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionContent<'a> {
    pub base: &'a [String],
    pub staged: &'a [String],
    pub local: &'a [String],
}

/// What the middle column should show for a region when it is first opened
/// (or reset). BothChanged ships its staged lines because they are the index
/// answer the middle is initialised from; Stable ships nothing to keep a
/// per-region reset from rewriting every unchanged byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitialMiddle {
    KeepStaged,
    TakeLocal,
    Provide(Version, Vec<String>),
}

/// Per-region decision for [`ThreeWayAlignment::assemble`]: `Edit` replaces
/// this region's whole staged span with caller text (the UI hands back the
/// edited middle exactly as typed, terminator included), so an "everything
/// else as-is" stage is a region-local splice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionChoice<'a> {
    KeepStaged,
    TakeLocal,
    Edit(&'a str),
}

/// A line's trailing terminator, kept per line because both git and real
/// files mix styles mid-file (measured: `split_lines` on `a\r\nb\nc\n` keeps
/// the distinction, and git 2.56's diff3 output carries each input line's own
/// terminator into every section — `.tmp/tw3-align` crlf fixture).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnd {
    Lf,
    CrLf,
    /// The side's last line has no terminator; re-emitting it is what keeps a
    /// staging patch from inventing a trailing newline (or eating one).
    Absent,
}

impl LineEnd {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Lf => b"\n",
            Self::CrLf => b"\r\n",
            Self::Absent => b"",
        }
    }
}

/// The full alignment: sources, their split lines, line terminators, and the
/// region partition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreeWayAlignment {
    pub regions: Vec<Region>,
    pub(crate) base: Vec<u8>,
    pub(crate) staged: Vec<u8>,
    pub(crate) local: Vec<u8>,
    pub(crate) base_lines: Vec<String>,
    pub(crate) staged_lines: Vec<String>,
    pub(crate) local_lines: Vec<String>,
    /// One terminator per line ([`detect_terminators`]); empty for an empty
    /// side, so the count is the line count of that side.
    pub(crate) base_terms: Vec<LineEnd>,
    pub(crate) staged_terms: Vec<LineEnd>,
    pub(crate) local_terms: Vec<LineEnd>,
}

/// Per-line terminators, mirroring [`split_lines`] exactly: lossy UTF-8,
/// trailing newline does not create an extra line, `Absent` only ever on the
/// last line.
fn detect_terminators(bytes: &[u8]) -> Vec<LineEnd> {
    let text = String::from_utf8_lossy(bytes);
    if text.is_empty() {
        return Vec::new();
    }
    let raw: Vec<&str> = text.split('\n').collect();
    let absent = !raw[raw.len() - 1].is_empty();
    let count = if absent { raw.len() } else { raw.len() - 1 };
    (0..count)
        .map(|i| {
            // The frame `Absent` describes is *no terminator at all*: only
            // the final line can lack one, and claiming Lf/CrLf there makes
            // side_body fabricate a newline the file never had (git's own
            // no-tail-NL merge output ends without one — `.tmp/tw3-align`
            // no_tail_nl, re-measured `.tmp/tw-audit1`).
            if absent && i + 1 == count {
                LineEnd::Absent
            } else if raw[i].ends_with('\r') {
                LineEnd::CrLf
            } else {
                LineEnd::Lf
            }
        })
        .collect()
}

/// Re-frame terminator-free lines as the raw text [`RegionChoice::Edit`] takes.
///
/// One uniform terminator per join, because an edited middle pane is a text
/// buffer and a text buffer hands back one newline mode: it cannot express "this
/// line CRLF, the next LF" even when the file it came from mixes styles. Which
/// mode is the caller's decision, and the session lane derives it from the
/// region's own terminators rather than from a process default — a CRLF file
/// edited in this view must not have its whole region converted on the user's
/// first keystroke.
///
/// `keep_final` is the caller's answer to "did the file end with a newline", so
/// deleting the last line of the region stays expressible; without it, an edit
/// that drops a line silently re-adds a terminator the user just removed.
pub fn edited_region_text(lines: &[String], style: LineEnd, keep_final: bool) -> String {
    let term: &str = if style == LineEnd::CrLf { "\r\n" } else { "\n" };
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        out.push_str(line);
        let is_last = index + 1 == lines.len();
        if !is_last || keep_final {
            out.push_str(term);
        }
    }
    out
}

/// The newline style a run of terminators is written in: whichever of Lf/CrLf
/// actually occurs more often, `None` when neither does.
///
/// Majority rather than "first line wins", because mixed-style files are real
/// (a merge, a careless paste) and the first line of a region is as likely to be
/// the odd one as any other. Ties keep the first-occurring style so the answer
/// depends only on the bytes, never on iteration order.
fn dominant_style(terms: &[LineEnd]) -> Option<LineEnd> {
    let crlf = terms.iter().filter(|t| **t == LineEnd::CrLf).count();
    let lf = terms.iter().filter(|t| **t == LineEnd::Lf).count();
    if crlf == 0 && lf == 0 {
        return None;
    }
    if crlf == lf {
        // A tie can only hold when both styles occur, so the first non-`Absent`
        // terminator answers it. `Absent` is skipped by construction: it is the
        // absence of a terminator, not a style, and letting it participate would
        // "detect" a newline-less final line as a newline style.
        return terms.iter().copied().find(|t| *t != LineEnd::Absent);
    }
    Some(if crlf > lf {
        LineEnd::CrLf
    } else {
        LineEnd::Lf
    })
}

/// Byte offset in the raw side bytes of the start of each split line. The
/// final line's offset exists only when the buffer ends with a newline — the
/// same framing [`split_lines`] uses, so an end index equal to the line count
/// resolves to the very end of the buffer via [`span_bounds`].
fn line_offsets(bytes: &[u8]) -> Vec<usize> {
    let mut offsets = vec![0usize];
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index..].iter().position(|&byte| byte == b'\n') {
            Some(newline) => {
                index += newline + 1;
                offsets.push(index);
            }
            None => break,
        }
    }
    offsets
}

/// Byte span of side range `range` inside `bytes`, tolerating the missing
/// final offset for buffers without a trailing newline.
fn span_bounds(bytes: &[u8], offsets: &[usize], range: Range) -> (usize, usize) {
    let lo = *offsets.get(range.start).unwrap_or(&bytes.len());
    let hi = *offsets.get(range.end).unwrap_or(&bytes.len());
    (lo.min(bytes.len()), hi.min(bytes.len()))
}

/// One aligned segment from a pairwise op stream: base range ↔ side range,
/// `keep` when the ranges are a 1:1 shared run. A change segment with an
/// empty base range is a pure insertion; an empty side range a pure deletion.
#[derive(Clone, Copy, Debug)]
struct Segment {
    base: Range,
    side: Range,
    keep: bool,
}

fn segments(ops: &[Op]) -> Vec<Segment> {
    let mut out = Vec::new();
    let (mut base, mut side, mut pos) = (0usize, 0usize, 0usize);
    while pos < ops.len() {
        let keep_run = ops[pos].is_keep();
        let (b0, s0) = (base, side);
        while pos < ops.len() && ops[pos].is_keep() == keep_run {
            let (db, ds) = ops[pos].advance();
            base += db;
            side += ds;
            pos += 1;
        }
        out.push(Segment {
            base: Range {
                start: b0,
                end: base,
            },
            side: Range {
                start: s0,
                end: side,
            },
            keep: keep_run,
        });
    }
    out
}

/// Per-block side content sizes for one side's segments against the block cuts:
/// `own[k]` = lines carried by the block itself (keep runs distribute 1:1 over
/// the blocks they span; a change segment contributes its whole side range to
/// its first block — later blocks of the same segment then carry none, which
/// keeps the per-side cumulative tiling exact even when the *other* side cuts
/// through the segment), `attach[k]` = lines of a pure insertion at the block's
/// *end* cut, `head` = lines of a pure insertion at line 0. Attachments and the
/// head are kept separate so each insertion forms its own zero-base region
/// exactly where git's diff3 puts it (`.tmp/tw3-align` append_both: region
/// base=2..2) instead of being absorbed into a neighbouring stable block.
fn side_sizes(segs: &[Segment], cuts: &[usize], n: usize) -> (usize, Vec<usize>, Vec<usize>) {
    let mut head = 0usize;
    let mut own = vec![0usize; n];
    let mut attach = vec![0usize; n];
    for seg in segs {
        let len = seg.side.len();
        if len == 0 {
            // Pure deletion: base lines with no side counterpart.
            continue;
        }
        if seg.base.is_empty() {
            let at = seg.base.start;
            if at == 0 {
                head += len;
            } else if let Some(cut_index) = cuts.iter().position(|&cut| cut == at && cut != 0) {
                attach[cut_index - 1] += len;
            } else if n > 0 {
                // at == base_len (every segment endpoint is a cut, so the only
                // miss is the tail) — last block's tail.
                attach[n - 1] += len;
            }
            continue;
        }
        let k0 = cuts
            .iter()
            .position(|&cut| cut == seg.base.start)
            .unwrap_or(0);
        if seg.keep {
            let k1 = cuts
                .iter()
                .position(|&cut| cut == seg.base.end)
                .unwrap_or(n);
            for k in k0..k1.min(n) {
                own[k] += cuts[k + 1] - cuts[k];
            }
        } else {
            own[k0.min(n.saturating_sub(1))] += len;
        }
    }
    (head, own, attach)
}

/// One unit of the partition before merging: a base block (possibly
/// zero-width) plus the side lines that fall in it.
#[derive(Clone, Copy, Debug)]
struct Slot {
    base: Range,
    staged: Range,
    local: Range,
}

/// Change-relative classification of one region's content.
fn classify(base: &[String], staged: &[String], local: &[String]) -> RegionKind {
    let staged_changed = staged != base;
    let local_changed = local != base;
    match (staged_changed, local_changed) {
        (false, false) => RegionKind::Stable,
        (true, false) => RegionKind::ChangedStaged,
        (false, true) => RegionKind::ChangedLocal,
        (true, true) if staged == local => RegionKind::BothSame,
        (true, true) => RegionKind::BothChanged,
    }
}

impl ThreeWayAlignment {
    /// Align three unparsed versions. Pure decision: no I/O, no adapters.
    pub fn compute(base: &[u8], staged: &[u8], local: &[u8]) -> ThreeWay {
        let (base_lines, staged_lines, local_lines) =
            (split_lines(base), split_lines(staged), split_lines(local));
        if [base_lines.len(), staged_lines.len(), local_lines.len()]
            .iter()
            .any(|n| *n > MAX_MYERS_LINES)
        {
            return ThreeWay::TooLargeToAlign;
        }
        let Some(bs) = myers_ops(&base_lines, &staged_lines) else {
            return ThreeWay::TooLargeToAlign;
        };
        let Some(bl) = myers_ops(&base_lines, &local_lines) else {
            return ThreeWay::TooLargeToAlign;
        };

        let ss = segments(&bs);
        let ls = segments(&bl);
        let base_len = base_lines.len();

        // Atomic blocks: cut at every segment endpoint so no change segment
        // straddles a block without its first block carrying its content.
        let mut cuts: Vec<usize> = vec![0, base_len];
        for seg in ss.iter().chain(ls.iter()) {
            cuts.push(seg.base.start);
            cuts.push(seg.base.end);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let n = cuts.len() - 1;

        let mut regions = if n == 0 {
            // Empty base: nothing to tile, one region over the whole sides.
            // (Git's own answer for these inputs, `.tmp/tw3-align` added-file
            // probes, is a single all-content region too.)
            let kind = classify(&base_lines, &staged_lines, &local_lines);
            vec![Region {
                index: 0,
                kind,
                base: Range {
                    start: 0,
                    end: base_len,
                },
                staged: Range {
                    start: 0,
                    end: staged_lines.len(),
                },
                local: Range {
                    start: 0,
                    end: local_lines.len(),
                },
            }]
        } else {
            let (head_s, own_s, att_s) = side_sizes(&ss, &cuts, n);
            let (head_l, own_l, att_l) = side_sizes(&ls, &cuts, n);
            // Capacity bound: at most one block slot per cut interval (n) +
            // at most one attach slot per block (n) + one head slot = 2n+1.
            let mut slots: Vec<Slot> = Vec::with_capacity(2 * n + 1);
            let (mut sc, mut lc) = (0usize, 0usize);
            if head_s > 0 || head_l > 0 {
                slots.push(Slot {
                    base: Range { start: 0, end: 0 },
                    staged: Range {
                        start: sc,
                        end: sc + head_s,
                    },
                    local: Range {
                        start: lc,
                        end: lc + head_l,
                    },
                });
                sc += head_s;
                lc += head_l;
            }
            for k in 0..n {
                let base = Range {
                    start: cuts[k],
                    end: cuts[k + 1],
                };
                let s_len = own_s[k];
                let l_len = own_l[k];
                slots.push(Slot {
                    base,
                    staged: Range {
                        start: sc,
                        end: sc + s_len,
                    },
                    local: Range {
                        start: lc,
                        end: lc + l_len,
                    },
                });
                sc += s_len;
                lc += l_len;
                // Zero-width slot for insertions landing on this block's end
                // cut: keeps a tail insertion its own region (base empty),
                // exactly the shape git's diff3 emits for append_both.
                let a_s = att_s[k];
                let a_l = att_l[k];
                if a_s > 0 || a_l > 0 {
                    let at = cuts[k + 1];
                    slots.push(Slot {
                        base: Range { start: at, end: at },
                        staged: Range {
                            start: sc,
                            end: sc + a_s,
                        },
                        local: Range {
                            start: lc,
                            end: lc + a_l,
                        },
                    });
                    sc += a_s;
                    lc += a_l;
                }
            }
            debug_assert_eq!(sc, staged_lines.len(), "staged side must tile exactly");
            debug_assert_eq!(lc, local_lines.len(), "local side must tile exactly");

            // Merge consecutive slots with the same stability (git's diff3 also
            // coalesces adjacent edits into one region — `.tmp/tw3-align`
            // adjacent_nb measured base 1..3 — so one visual edit stays one
            // block). Kinds then come from the merged content, which is what
            // turns two one-sided neighbours into the honest BothChanged.
            let mut regions: Vec<Region> = Vec::new();
            let mut k = 0usize;
            while k < slots.len() {
                let stable = slot_stable(&base_lines, &staged_lines, &local_lines, &slots[k]);
                let mut end = k + 1;
                while end < slots.len()
                    && slot_stable(&base_lines, &staged_lines, &local_lines, &slots[end]) == stable
                {
                    end += 1;
                }
                let first = slots[k];
                let last = slots[end - 1];
                let region = Region {
                    index: 0,
                    kind: if stable {
                        RegionKind::Stable
                    } else {
                        classify(
                            &base_lines[first.base.start..last.base.end],
                            &staged_lines[first.staged.start..last.staged.end],
                            &local_lines[first.local.start..last.local.end],
                        )
                    },
                    base: Range {
                        start: first.base.start,
                        end: last.base.end,
                    },
                    staged: Range {
                        start: first.staged.start,
                        end: last.staged.end,
                    },
                    local: Range {
                        start: first.local.start,
                        end: last.local.end,
                    },
                };
                regions.push(region);
                k = end;
            }
            regions
        };
        for (i, region) in regions.iter_mut().enumerate() {
            region.index = i;
        }
        let alignment = ThreeWayAlignment {
            regions,
            base: base.to_vec(),
            staged: staged.to_vec(),
            local: local.to_vec(),
            base_lines,
            staged_lines,
            local_lines,
            base_terms: detect_terminators(base),
            staged_terms: detect_terminators(staged),
            local_terms: detect_terminators(local),
        };
        alignment.assert_partition();
        ThreeWay::Aligned(alignment)
    }

    /// Total + lossless: region ranges tile each source with no gaps and no
    /// overlaps, in ascending order. This is the property the three-pane UI
    /// renders from, so [`Self::compute`] asserts it before ever returning.
    pub fn assert_partition(&self) {
        let mut cursors = (0usize, 0usize, 0usize);
        for region in &self.regions {
            for (range, cursor, len) in [
                (&region.base, &mut cursors.0, self.base_lines.len()),
                (&region.staged, &mut cursors.1, self.staged_lines.len()),
                (&region.local, &mut cursors.2, self.local_lines.len()),
            ] {
                assert_eq!(
                    range.start, *cursor,
                    "partition gap before region {}",
                    region.index
                );
                assert!(
                    range.end >= range.start && range.end <= len,
                    "partition bounds in region {}",
                    region.index
                );
                *cursor = range.end;
            }
        }
        assert_eq!(
            cursors.0,
            self.base_lines.len(),
            "partition drops base tail"
        );
        assert_eq!(
            cursors.1,
            self.staged_lines.len(),
            "partition drops staged tail"
        );
        assert_eq!(
            cursors.2,
            self.local_lines.len(),
            "partition drops local tail"
        );
    }

    pub fn content(&self, region: &Region) -> RegionContent<'_> {
        RegionContent {
            base: &self.base_lines[region.base.start..region.base.end],
            staged: &self.staged_lines[region.staged.start..region.staged.end],
            local: &self.local_lines[region.local.start..region.local.end],
        }
    }

    /// The UX rule: the user opens this view to *stage*. Where only one side
    /// moved, that side is the answer they are most likely to accept, so the
    /// middle starts there (ChangedLocal → local; ChangedStaged/BothSame →
    /// staged, which already equals it). Stable ships nothing — the staged
    /// text is identical to base and rewriting unchanged bytes on every
    /// per-region reset is churn the index write pays for. BothChanged ships
    /// the staged lines: the middle is initialised from the index and the
    /// staged text is the safe default ("I changed nothing yet" stays correct
    /// while the user works through the regions); which side to *prefer*
    /// per-hunk is the user's call, surfaced via [`Self::take_side`].
    pub fn initial_middle(&self, region: &Region) -> InitialMiddle {
        match region.kind {
            RegionKind::Stable => InitialMiddle::KeepStaged,
            RegionKind::ChangedLocal => InitialMiddle::TakeLocal,
            RegionKind::ChangedStaged | RegionKind::BothSame => InitialMiddle::KeepStaged,
            RegionKind::BothChanged => {
                InitialMiddle::Provide(Version::Staged, self.content(region).staged.to_vec())
            }
        }
    }

    /// The raw bytes a side holds for a region, with each line's own
    /// terminator. An `Absent` terminator (the side's final line) is emitted as
    /// nothing and never glues a following region onto it: `Absent` exists only
    /// on a side's last line, and the region containing that line is the last
    /// region of every side, so there is nothing after it in the buffer.
    pub fn side_body(&self, region: &Region, side: Version) -> Vec<u8> {
        let lines = self.lines(side);
        let terms = self.terms(side);
        let range = self.range(side, region);
        let mut body = Vec::new();
        for index in range.start..range.end {
            body.extend_from_slice(lines[index].as_bytes());
            body.extend_from_slice(terms[index].bytes());
        }
        body
    }

    /// 「Take this side」 as a whole-buffer rewrite: replace this region's span
    /// in `current` with the side's lines, every other byte preserved. The
    /// spans are the *alignment's* staged spans, so chained takes apply to the
    /// original staged buffer (or the caller re-aligns after each edit) —
    /// successive takes on a mutated buffer would index stale spans.
    pub fn take_side(&self, region: &Region, side: Version, current: &[u8]) -> Vec<u8> {
        let (lo, hi) = span_bounds(current, &line_offsets(current), region.staged);
        let mut out = Vec::with_capacity(current.len());
        out.extend_from_slice(&current[..lo]);
        out.extend_from_slice(&self.side_body(region, side));
        out.extend_from_slice(&current[hi..]);
        out
    }

    /// Assemble the text that would be staged: walk the staged buffer region
    /// by region, applying each choice (or keeping staged when none is given).
    /// A `KeepStaged` region contributes staged bytes verbatim — terminators
    /// included — so unedited text is byte-identical, and the file's
    /// trailing-newline presence follows the last contributed line.
    pub fn assemble(&self, choices: &[RegionChoice<'_>]) -> Vec<u8> {
        let offsets = line_offsets(&self.staged);
        let mut out = Vec::with_capacity(self.staged.len());
        for region in &self.regions {
            let (lo, hi) = span_bounds(&self.staged, &offsets, region.staged);
            match choices.get(region.index) {
                None | Some(RegionChoice::KeepStaged) => {
                    out.extend_from_slice(&self.staged[lo..hi])
                }
                Some(RegionChoice::TakeLocal) => {
                    out.extend_from_slice(&self.side_body(region, Version::Local))
                }
                Some(RegionChoice::Edit(text)) => out.extend_from_slice(text.as_bytes()),
            }
        }
        out
    }

    /// The terminator an edit to this region should be framed with.
    ///
    /// The region's own staged terminators decide, because a user who retypes
    /// one line of a CRLF file must not have that line converted. A region with
    /// no text of its own (a pure insertion, whose staged span is empty) has
    /// nothing to inherit, so it takes the *file's* mode instead — silently
    /// introducing a second newline style into a single-style file is the
    /// visible bug, and the file's mode is the only style the user could have
    /// expected. LF answers an empty index (a new file, where no style exists
    /// yet) and is also the tie-break: [`split_lines`] frames on `\n` alone, so
    /// LF is the one style this crate's framer treats as canonical.
    ///
    /// [`LineEnd::Absent`] never wins a count — it means "no terminator here",
    /// not "this file's style is nothing".
    pub fn edit_style(&self, region: &Region) -> LineEnd {
        dominant_style(&self.staged_terms[region.staged.start..region.staged.end])
            .or_else(|| dominant_style(&self.staged_terms))
            .unwrap_or(LineEnd::Lf)
    }

    /// `true` when this region's staged span ends *with* a terminator, i.e.
    /// whether a replacement for it must end with one to keep what follows on its
    /// own line.
    ///
    /// A per-region question, not a per-file one: every line except a side's
    /// final one has a terminator by construction, so any region that is not the
    /// last region ends on a terminator regardless of how the file ends. Getting
    /// this wrong is asymmetric and ugly — too few and the region glues onto the
    /// next line, too many and the edit invents a blank line or resurrects the
    /// trailing newline the user just deleted.
    pub fn region_keeps_final_terminator(&self, region: &Region) -> bool {
        match self.staged_terms.get(region.staged.end) {
            // A line exists after this region, so this region's last line has a
            // terminator that the replacement must reproduce.
            Some(_) => true,
            // The region reaches the end of the staged side: inherit that side's
            // own final state.
            None => !matches!(self.staged_terms.last(), Some(LineEnd::Absent)),
        }
    }

    /// Whether this side's last line ends with a newline, i.e. the fact behind
    /// git's 「\ No newline at end of file」 marker.
    ///
    /// `None` means the side has no lines at all — an unstaged new file's index
    /// side, or a staged deletion's worktree side — where "did the last line end
    /// with a newline" has no answer to report. A view that showed `true` there
    /// would be claiming a newline the side does not have.
    ///
    /// Exposed because it is the one terminator fact the wire cannot recover:
    /// [`split_lines`] drops terminators, so the shipped line text says nothing
    /// about whether the file ended with one, and a user comparing two panes line
    /// by line cannot see the difference. `assemble` does not need it (a
    /// `KeepStaged` region contributes the staged bytes verbatim), so this is a
    /// display answer, not a write input.
    pub fn final_newline(&self, side: Version) -> Option<bool> {
        match self.terms(side).last() {
            None => None,
            Some(LineEnd::Absent) => Some(false),
            Some(_) => Some(true),
        }
    }

    fn lines(&self, side: Version) -> &Vec<String> {
        match side {
            Version::Base => &self.base_lines,
            Version::Staged => &self.staged_lines,
            Version::Local => &self.local_lines,
        }
    }

    fn terms(&self, side: Version) -> &Vec<LineEnd> {
        match side {
            Version::Base => &self.base_terms,
            Version::Staged => &self.staged_terms,
            Version::Local => &self.local_terms,
        }
    }

    fn range(&self, side: Version, region: &Region) -> Range {
        match side {
            Version::Base => region.base,
            Version::Staged => region.staged,
            Version::Local => region.local,
        }
    }
}

/// A slot is stable when all three sides hold the identical lines over it.
fn slot_stable(base: &[String], staged: &[String], local: &[String], slot: &Slot) -> bool {
    let width = slot.base.len();
    slot.staged.len() == width
        && slot.local.len() == width
        && base[slot.base.start..slot.base.end] == staged[slot.staged.start..slot.staged.end]
        && base[slot.base.start..slot.base.end] == local[slot.local.start..slot.local.end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }

    fn aligned(base: &str, staged: &str, local: &str) -> ThreeWayAlignment {
        match ThreeWayAlignment::compute(&bytes(base), &bytes(staged), &bytes(local)) {
            ThreeWay::Aligned(a) => a,
            ThreeWay::TooLargeToAlign => panic!("fixture expected aligned"),
        }
    }

    fn kinds(a: &ThreeWayAlignment) -> Vec<RegionKind> {
        a.regions.iter().map(|r| r.kind).collect()
    }

    fn find(a: &ThreeWayAlignment, kind: RegionKind) -> Region {
        a.regions.iter().find(|r| r.kind == kind).unwrap().clone()
    }

    /// Replay the partition against the raw bytes of each side — the
    /// lossless property stated where the UI reads it. A `join` *closure*
    /// cannot carry `impl Trait` parameters (E0562), so this is a generic fn.
    fn join_ranges(
        lines: &[String],
        terms: &[LineEnd],
        ranges: impl Iterator<Item = Range>,
    ) -> String {
        let mut out = String::new();
        for r in ranges {
            for i in r.start..r.end {
                out.push_str(&lines[i]);
                out.push_str(match terms[i] {
                    LineEnd::Lf => "\n",
                    LineEnd::CrLf => "\r\n",
                    LineEnd::Absent => "",
                });
            }
        }
        out
    }

    fn assert_lossless(a: &ThreeWayAlignment) {
        a.assert_partition();
        assert_eq!(
            join_ranges(
                &a.base_lines,
                &a.base_terms,
                a.regions.iter().map(|r| r.base)
            ),
            String::from_utf8_lossy(&a.base)
        );
        assert_eq!(
            join_ranges(
                &a.staged_lines,
                &a.staged_terms,
                a.regions.iter().map(|r| r.staged)
            ),
            String::from_utf8_lossy(&a.staged)
        );
        assert_eq!(
            join_ranges(
                &a.local_lines,
                &a.local_terms,
                a.regions.iter().map(|r| r.local)
            ),
            String::from_utf8_lossy(&a.local)
        );
    }

    #[test]
    fn identical_everywhere_is_one_stable_region() {
        let a = aligned("a\nb\n", "a\nb\n", "a\nb\n");
        assert_eq!(kinds(&a), vec![RegionKind::Stable]);
        assert_lossless(&a);
    }

    #[test]
    fn nothing_staged_yet_staged_equals_base() {
        // The change is the base's last line: no trailing Stable region can
        // exist, and inventing one would break the tiling.
        let a = aligned("a\nb\n", "a\nb\n", "a\nB\n");
        assert_eq!(
            kinds(&a),
            vec![RegionKind::Stable, RegionKind::ChangedLocal]
        );
        assert_lossless(&a);
    }

    #[test]
    fn nothing_left_to_stage_staged_equals_local() {
        let a = aligned("a\nb\n", "a\nB\n", "a\nB\n");
        assert_eq!(kinds(&a), vec![RegionKind::Stable, RegionKind::BothSame]);
        assert_lossless(&a);
    }

    #[test]
    fn same_line_changed_differently_is_both_changed() {
        // oracle same_line: git rc=1, region base/staged/local = 2..3.
        let a = aligned(
            "b1\nb2\nb3\nb4\nb5\n",
            "b1\nb2\nS3\nb4\nb5\n",
            "b1\nb2\nL3\nb4\nb5\n",
        );
        assert_eq!(
            kinds(&a),
            vec![
                RegionKind::Stable,
                RegionKind::BothChanged,
                RegionKind::Stable
            ]
        );
        let r = find(&a, RegionKind::BothChanged);
        assert_eq!((r.base.start, r.base.end), (2, 3));
        assert_eq!((r.staged.start, r.staged.end), (2, 3));
        assert_eq!((r.local.start, r.local.end), (2, 3));
        assert_lossless(&a);
    }

    #[test]
    fn multi_region_both_sides_at_different_offsets() {
        // oracle far_offsets: git auto-merges (rc=0); we keep two decided
        // regions — the honest disagreement recorded on the far_offsets probe.
        let base: String = (1..=12).map(|i| format!("l{i}\n")).collect();
        let mut s_lines: Vec<String> = (1..=12).map(|i| format!("l{i}")).collect();
        s_lines[1] = "S2".into();
        let mut l_lines: Vec<String> = (1..=12).map(|i| format!("l{i}")).collect();
        l_lines[9] = "L10".into();
        let a = aligned(
            &base,
            &(s_lines.join("\n") + "\n"),
            &(l_lines.join("\n") + "\n"),
        );
        assert_eq!(
            kinds(&a),
            vec![
                RegionKind::Stable,
                RegionKind::ChangedStaged,
                RegionKind::Stable,
                RegionKind::ChangedLocal,
                RegionKind::Stable
            ]
        );
        assert_lossless(&a);
        assert_eq!(a.assemble(&[]), a.staged);
    }

    #[test]
    fn append_both_sides_region_model_facts() {
        // oracle append_both: git rc=1, region staged=2..3 base=2..2 local=2..3
        // — the zero-width attach slot reproduces that exactly.
        let a = aligned("a1\na2\n", "a1\na2\nS-app\n", "a1\na2\nL-app\n");
        let both = find(&a, RegionKind::BothChanged);
        assert!(both.base.is_empty());
        assert_eq!((both.base.start, both.base.end), (2, 2));
        assert_eq!((both.staged.start, both.staged.end), (2, 3));
        assert_eq!((both.local.start, both.local.end), (2, 3));
        assert_lossless(&a);
    }

    #[test]
    fn insert_vs_delete_region_model() {
        // oracle insert_vs_delete: git auto-merges (rc=0); ours is decided:
        // the deletion and the insertion are separate staging decisions.
        let a = aligned("b1\nb2\nb3\nb4\n", "b1\nb2\nb4\n", "b1\nINS\nb2\nb3\nb4\n");
        assert_lossless(&a);
        assert!(kinds(&a).contains(&RegionKind::ChangedStaged));
        assert!(kinds(&a).contains(&RegionKind::ChangedLocal));
    }

    #[test]
    fn added_file_empty_base_identical() {
        let a = aligned("", "x\ny\n", "x\ny\n");
        assert!(kinds(&a).contains(&RegionKind::BothSame));
        assert_lossless(&a);
    }

    #[test]
    fn added_file_empty_base_sides_differ() {
        let a = aligned("", "x\n", "y\n");
        assert_eq!(kinds(&a), vec![RegionKind::BothChanged]);
        assert_lossless(&a);
    }

    #[test]
    fn deleted_locally() {
        let a = aligned("a\nb\n", "a\nb\n", "");
        assert!(kinds(&a).contains(&RegionKind::ChangedLocal));
        assert_lossless(&a);
    }

    #[test]
    fn deleted_in_index_readded_locally() {
        let a = aligned("a\nb\n", "", "a\nb\nc\n");
        assert_lossless(&a);
        assert!(matches!(
            kinds(&a).as_slice(),
            [RegionKind::BothChanged, ..]
        ));
    }

    #[test]
    fn both_sides_empty() {
        let a = aligned("", "", "");
        assert_eq!(kinds(&a), vec![RegionKind::Stable]);
        assert_eq!(a.regions[0].base, Range::default());
        assert_lossless(&a);
        assert_eq!(a.assemble(&[]), Vec::<u8>::new());
    }

    #[test]
    fn one_side_empty() {
        let a = aligned("", "", "solo\n");
        assert!(kinds(&a).contains(&RegionKind::ChangedLocal));
        assert_lossless(&a);
        let b = aligned("only\n", "only\n", "");
        assert!(kinds(&b).contains(&RegionKind::ChangedLocal));
        assert_lossless(&b);
    }

    #[test]
    fn entirely_one_changed_region() {
        let a = aligned("x\n", "y\n", "z\n");
        assert_eq!(kinds(&a), vec![RegionKind::BothChanged]);
        assert_lossless(&a);
    }

    #[test]
    fn adjacent_edits_merge_and_same_line_splits() {
        // oracle adjacent: git region 1..2 all sides (both changed same line).
        let a = aligned("l1\nl2\nl3\n", "l1\nS2\nl3\n", "l1\nL2\nl3\n");
        assert_eq!(
            kinds(&a),
            vec![
                RegionKind::Stable,
                RegionKind::BothChanged,
                RegionKind::Stable
            ]
        );
        // oracle adjacent_nb: git merges lines 1..3 into one region; slot
        // coalescing agrees.
        let b = aligned("l1\nl2\nl3\nl4\n", "l1\nS2\nl3\nl4\n", "l1\nl2\nL3\nl4\n");
        assert_eq!(
            kinds(&b),
            vec![
                RegionKind::Stable,
                RegionKind::BothChanged,
                RegionKind::Stable
            ]
        );
        let r = find(&b, RegionKind::BothChanged);
        assert_eq!((r.base.start, r.base.end), (1, 3));
        assert_lossless(&a);
        assert_lossless(&b);
    }

    #[test]
    fn trailing_newline_absence_is_preserved_by_every_path() {
        // oracle no_tail_nl: git rc=1 and its merged output keeps no final NL.
        let a = aligned("b1\nb2\nb3", "b1\nS2\nb3", "b1\nL2\nb3");
        assert_eq!(a.local_terms[2], LineEnd::Absent);
        assert_lossless(&a);
        let region = find(&a, RegionKind::BothChanged);
        let taken = a.take_side(&region, Version::Local, &a.staged);
        assert_eq!(taken, b"b1\nL2\nb3");
        assert_eq!(a.assemble(&[]), a.staged);
    }

    #[test]
    fn crlf_and_mixed_terminators_survive_take_and_assemble() {
        // oracle crlf fixture: git carried each input line's own terminator
        // into each section (see the probe log); ours keeps them per line.
        let a = aligned("b1\r\nb2\r\nb3\r\n", "b1\r\nS2\r\nb3\r\n", "b1\nL2\nb3\n");
        assert_eq!(a.local_terms[0], LineEnd::Lf);
        assert_eq!(a.staged_terms[0], LineEnd::CrLf);
        assert_lossless(&a);
        let region = find(&a, RegionKind::BothChanged);
        let taken = a.take_side(&region, Version::Local, &a.staged);
        assert_eq!(taken, b"b1\r\nL2\nb3\r\n");
        assert_eq!(a.assemble(&[]), a.staged);
    }

    #[test]
    fn take_side_rewrites_only_the_regions_span() {
        let a = aligned("b1\nb2\nb3\n", "b1\nS2\nb3\n", "b1\nL2\nb3\n");
        let region = find(&a, RegionKind::BothChanged);
        assert_eq!(
            a.take_side(&region, Version::Local, &a.staged),
            b"b1\nL2\nb3\n"
        );
        assert_eq!(a.take_side(&region, Version::Staged, &a.staged), a.staged);
        assert_eq!(
            a.take_side(&region, Version::Base, &a.staged),
            b"b1\nb2\nb3\n"
        );
    }

    #[test]
    fn initial_middle_rule_per_kind() {
        let staged_only = aligned("a\nb\n", "a\nS\n", "a\nb\n");
        assert_eq!(
            staged_only.initial_middle(&staged_only.regions[1]),
            InitialMiddle::KeepStaged
        );
        let local_only = aligned("a\nb\n", "a\nb\n", "a\nL\n");
        assert_eq!(
            local_only.initial_middle(&local_only.regions[1]),
            InitialMiddle::TakeLocal
        );
        let both = aligned("a\nb\n", "a\nS\n", "a\nL\n");
        let region = find(&both, RegionKind::BothChanged);
        assert_eq!(
            both.initial_middle(&region),
            InitialMiddle::Provide(Version::Staged, vec!["S".into()])
        );
    }

    #[test]
    fn assemble_applies_edit_and_take_per_region() {
        let a = aligned(
            "b1\nb2\nb3\nb4\nb5\n",
            "b1\nb2\nS3\nb4\nb5\n",
            "b1\nb2\nL3\nb4\nb5\n",
        );
        let out = a.assemble(&[
            RegionChoice::KeepStaged,
            RegionChoice::Edit("M3\n"),
            RegionChoice::KeepStaged,
        ]);
        assert_eq!(out, b"b1\nb2\nM3\nb4\nb5\n");
        let take = a.assemble(&[
            RegionChoice::KeepStaged,
            RegionChoice::TakeLocal,
            RegionChoice::KeepStaged,
        ]);
        assert_eq!(take, b"b1\nb2\nL3\nb4\nb5\n");
    }

    #[test]
    fn too_large_line_guard_is_distinguishable() {
        // At the ceiling lines still align; one over trips MAX_MYERS_LINES.
        let small = (0..MAX_MYERS_LINES)
            .map(|i| format!("x{i}\n"))
            .collect::<String>();
        assert!(matches!(
            ThreeWayAlignment::compute(&bytes(&small), &bytes(&small), &bytes(&small)),
            ThreeWay::Aligned(_)
        ));
        let big = (0..=MAX_MYERS_LINES)
            .map(|i| format!("x{i}\n"))
            .collect::<String>();
        assert_eq!(
            ThreeWayAlignment::compute(&bytes(&big), &bytes(&big), &bytes(&big)),
            ThreeWay::TooLargeToAlign
        );
    }

    #[test]
    fn edit_distance_guard_falls_back_not_to_a_plausible_wrong_align() {
        // MAX_MYERS_EDIT_DISTANCE: 2100 identical→different line pairs need
        // D = 4200 > 4000, so myers_ops returns None rather than a coarse guess.
        let base: String = (0..2100).map(|i| format!("b{i}\n")).collect();
        let staged: String = (0..2100).map(|i| format!("s{i}\n")).collect();
        assert_eq!(
            ThreeWayAlignment::compute(&bytes(&base), &bytes(&staged), &bytes(&base)),
            ThreeWay::TooLargeToAlign
        );
    }

    #[test]
    fn region_indices_are_ordinal() {
        let a = aligned("a\nb\nc\nd\n", "A\nb\nC\nd\n", "a\nB\nc\nD\n");
        for (i, r) in a.regions.iter().enumerate() {
            assert_eq!(r.index, i);
        }
        assert_lossless(&a);
    }

    #[test]
    fn first_and_last_line_edits_keep_their_stable_middle() {
        // Probe `.tmp/tw-audit4` firstlast: git coalesces touching head/tail
        // edits into one whole-file conflict (rc=1); this engine keeps the
        // both-sides-agree middle as its own Stable region — the UI must know
        // those lines need no decision. Head and tail edits sit on the very
        // first and very last line, so no Stable region exists at either edge.
        let a = aligned("l1\nl2\nl3\nl4\n", "S1\nl2\nl3\nS4\n", "L1\nl2\nl3\nL4\n");
        assert_eq!(
            kinds(&a),
            vec![
                RegionKind::BothChanged,
                RegionKind::Stable,
                RegionKind::BothChanged
            ]
        );
        assert_eq!((a.regions[0].base.start, a.regions[0].base.end), (0, 1));
        assert_eq!((a.regions[2].base.start, a.regions[2].base.end), (3, 4));
        assert_lossless(&a);
        let all_local: Vec<RegionChoice> =
            a.regions.iter().map(|_| RegionChoice::TakeLocal).collect();
        assert_eq!(a.assemble(&all_local), a.local);
        assert_eq!(a.assemble(&[]), a.staged);
    }

    #[test]
    fn head_insertion_forms_a_zero_base_region() {
        // Probe `.tmp/tw-audit4` b2: both sides prepend a different line →
        // git rc=1, one head conflict. The head slot reproduces that shape:
        // empty base range, one staged line, one local line, first region.
        let a = aligned("a\nb\n", "S0\na\nb\n", "L0\na\nb\n");
        assert_eq!(kinds(&a), vec![RegionKind::BothChanged, RegionKind::Stable]);
        let head = &a.regions[0];
        assert!(head.base.is_empty() && head.staged.len() == 1 && head.local.len() == 1);
        assert_lossless(&a);
        // One-sided head insertion is a plain one-sided region in the same
        // head position.
        let b = aligned("a\nb\n", "S0\na\nb\n", "a\nb\n");
        assert_eq!(
            kinds(&b),
            vec![RegionKind::ChangedStaged, RegionKind::Stable]
        );
        assert_lossless(&b);
    }

    #[test]
    fn assemble_round_trip_reproduces_either_side_byte_exact() {
        // Interleaved one-sided edits (probe far_offsets): every region
        // choosing staged == staged, every region choosing local == local,
        // and any interleaving == the same stitch of their raw bytes.
        let a = aligned("b1\nb2\nb3\nb4\n", "b1\nS2\nb3\nb4\n", "b1\nb2\nb3\nL4\n");
        assert_eq!(
            kinds(&a),
            vec![
                RegionKind::Stable,
                RegionKind::ChangedStaged,
                RegionKind::Stable,
                RegionKind::ChangedLocal,
            ]
        );
        let all_staged: Vec<RegionChoice> =
            a.regions.iter().map(|_| RegionChoice::KeepStaged).collect();
        let all_local: Vec<RegionChoice> =
            a.regions.iter().map(|_| RegionChoice::TakeLocal).collect();
        assert_eq!(a.assemble(&all_staged), a.staged);
        assert_eq!(a.assemble(&all_local), a.local);
        // keep local-tail / take-local-staged is the same stitch either way.
        let mixed = vec![
            RegionChoice::KeepStaged,
            RegionChoice::KeepStaged,
            RegionChoice::TakeLocal,
            RegionChoice::TakeLocal,
        ];
        assert_eq!(a.assemble(&mixed), b"b1\nS2\nb3\nL4\n");
        assert_lossless(&a);
    }

    #[test]
    fn assemble_round_trip_across_mixed_terminators() {
        // Adversarial framing: staged is CRLF with NO trailing newline, local
        // is plain LF with one (probe `.tmp/tw-audit3` mixedtail: git rc=1 and
        // renders conflict sections in its own frame; this engine instead
        // preserves each line's own terminator — that is the contract here).
        // The edits must not be adjacent: adjacent edits coalesce into one
        // region exactly as git's does (`.tmp/tw3-align` adjacent_nb), which
        // would hide the per-kind round trip asserted below.
        let a = aligned(
            "c1\r\nc2\r\nc3\r\nc4\r\n",
            "c1\r\nS2\r\nc3\r\nc4",
            "c1\nc2\nc3\nL4\n",
        );
        assert_eq!(a.staged_terms[3], LineEnd::Absent);
        assert_eq!(a.local_terms[3], LineEnd::Lf);
        assert_eq!(
            kinds(&a),
            vec![
                RegionKind::Stable,
                RegionKind::ChangedStaged,
                RegionKind::Stable,
                RegionKind::ChangedLocal,
            ]
        );
        let all_staged: Vec<RegionChoice> =
            a.regions.iter().map(|_| RegionChoice::KeepStaged).collect();
        let all_local: Vec<RegionChoice> =
            a.regions.iter().map(|_| RegionChoice::TakeLocal).collect();
        assert_eq!(a.assemble(&all_staged), a.staged);
        assert_eq!(a.assemble(&all_local), a.local);
        // Mixed stitch carries each contributor's own frame: local's LF
        // inside staged's CRLF body, and the staged tail stays newline-free
        // because KeepStaged contributes staged bytes verbatim.
        let mixed = vec![
            RegionChoice::KeepStaged,
            RegionChoice::TakeLocal,
            RegionChoice::KeepStaged,
            RegionChoice::KeepStaged,
        ];
        assert_eq!(a.assemble(&mixed), b"c1\r\nc2\nc3\r\nc4");
        assert_lossless(&a);
    }

    #[test]
    fn edited_text_uses_the_terminator_it_is_given() {
        let lines: Vec<String> = vec!["a".into(), "b".into()];
        assert_eq!(edited_region_text(&lines, LineEnd::Lf, true), "a\nb\n");
        assert_eq!(
            edited_region_text(&lines, LineEnd::CrLf, true),
            "a\r\nb\r\n"
        );
        // The flag is what makes "the user deleted the last line of a file that
        // had no trailing newline" expressible at all.
        assert_eq!(edited_region_text(&lines, LineEnd::Lf, false), "a\nb");
        assert_eq!(edited_region_text(&[], LineEnd::Lf, true), "");
    }

    #[test]
    fn an_edit_inherits_the_regions_own_newline_style() {
        // The regression this pins: retyping one line of a CRLF file must not
        // convert that line, which is what a process-default terminator does.
        let a = aligned(
            "l1\r\nl2\r\nl3\r\n",
            "l1\r\nS2\r\nl3\r\n",
            "l1\r\nL2\r\nl3\r\n",
        );
        let region = find(&a, RegionKind::BothChanged);
        assert_eq!(a.edit_style(&region), LineEnd::CrLf);
        assert!(a.region_keeps_final_terminator(&region));
        let body = edited_region_text(
            &["edited".into()],
            a.edit_style(&region),
            a.region_keeps_final_terminator(&region),
        );
        assert_eq!(body, "edited\r\n");
        // `assemble` keys choices by `Region::index`, so the unchanged neighbours
        // occupy their own slots.
        let mut choices: Vec<RegionChoice<'_>> = vec![RegionChoice::KeepStaged; a.regions.len()];
        choices[region.index] = RegionChoice::Edit(&body);
        assert_eq!(a.assemble(&choices), b"l1\r\nedited\r\nl3\r\n");
    }

    #[test]
    fn an_empty_region_inherits_the_file_style_not_a_default() {
        // Pure insertion: the staged span is empty, so the region has no style of
        // its own and must take the file's rather than introducing a second one.
        let a = aligned("l1\r\n", "l1\r\n", "l0\r\nl1\r\n");
        let region = find(&a, RegionKind::ChangedLocal);
        assert!(a.content(&region).staged.is_empty());
        assert_eq!(a.edit_style(&region), LineEnd::CrLf);
        // An index with no content at all has no style to inherit; LF is the
        // framer's canonical answer, not a preference.
        let empty = aligned("", "", "x\n");
        assert_eq!(empty.edit_style(&empty.regions[0]), LineEnd::Lf);
    }

    #[test]
    fn only_the_last_region_may_drop_the_final_terminator() {
        let a = aligned("l1\nl2\nl3", "l1\nS2\nl3", "l1\nL2\nl3");
        let middle = find(&a, RegionKind::BothChanged);
        assert!(
            a.region_keeps_final_terminator(&middle),
            "a region followed by another line cannot drop its newline: the next line would glue on"
        );
        // A no-trailing-newline file whose only content is one region: the edit
        // owns the file's final byte.
        let tail = aligned("x", "y", "z");
        assert_eq!(tail.regions.len(), 1);
        assert!(!tail.region_keeps_final_terminator(&tail.regions[0]));
        // Same position, file that does end with a newline: inherit that.
        let nl = aligned("x\n", "y\n", "z\n");
        assert!(nl.region_keeps_final_terminator(&nl.regions[0]));
    }

    #[test]
    fn final_newline_answers_the_marker_the_line_text_cannot_carry() {
        // The 「\ No newline at end of file」 fact per pane: identical line text,
        // different answer, and the user cannot see it without this.
        let with = aligned("l1\n", "l1\n", "l1\n");
        assert_eq!(with.final_newline(Version::Base), Some(true));
        assert_eq!(with.final_newline(Version::Staged), Some(true));
        let without = aligned("l1", "l1", "l1");
        assert_eq!(without.final_newline(Version::Base), Some(false));
        assert_eq!(without.final_newline(Version::Local), Some(false));
        // Mixed file: only the last line's terminator is reportable, which is why
        // the answer is per side and not per region.
        let mixed = aligned("a\r\nb", "a\r\nb", "a\r\nb");
        assert_eq!(mixed.final_newline(Version::Staged), Some(false));
        // An empty side has no last line, so the question has no answer — claiming
        // `true` would assert a newline the side does not have.
        let empty = aligned("", "", "x\n");
        assert_eq!(empty.final_newline(Version::Base), None);
        assert_eq!(empty.final_newline(Version::Staged), None);
        assert_eq!(empty.final_newline(Version::Local), Some(true));
    }

    #[test]
    fn majority_style_decides_and_absent_never_votes() {
        // `None` is the answer "these bytes state no style", which is what lets
        // `edit_style` fall through to the file and then to the framer's LF.
        assert_eq!(dominant_style(&[]), None);
        assert_eq!(dominant_style(&[LineEnd::Absent]), None);
        assert_eq!(
            dominant_style(&[LineEnd::Lf, LineEnd::Absent]),
            Some(LineEnd::Lf)
        );
        assert_eq!(
            dominant_style(&[LineEnd::Lf, LineEnd::CrLf, LineEnd::CrLf]),
            Some(LineEnd::CrLf)
        );
        // Tie goes to the first occurring style, so the answer is a property of
        // the bytes rather than of counting order.
        assert_eq!(
            dominant_style(&[LineEnd::CrLf, LineEnd::Absent, LineEnd::Lf]),
            Some(LineEnd::CrLf)
        );
        assert_eq!(
            dominant_style(&[LineEnd::Lf, LineEnd::CrLf]),
            Some(LineEnd::Lf)
        );
    }
}
