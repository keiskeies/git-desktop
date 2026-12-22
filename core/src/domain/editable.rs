//! Byte-level contract for editing a file's content in place (DESIGN.md 2.3 ✎
//! 「在 diff 中内联编辑（不支持则回退外部编辑器）」).
//!
//! This module exists because the *rendering* path cannot be the *editing* path.
//! [`crate::domain::diff::split_lines`] is deliberately lossy — it decodes UTF-8
//! with `from_utf8_lossy` and normalizes CRLF to LF — which is correct for drawing
//! a diff and corrupt for writing a file back: a lossy read followed by an
//! unchanged save would rewrite bytes the user never touched. So the editor is
//! handed exact bytes plus the facts it cannot derive from the text once those
//! bytes have passed through a webview textarea (which collapses CRLF to LF and
//! strips nothing else), and the answer is *refused* whenever exact round-tripping
//! is not possible. That asymmetry — refuse rather than approximate — is the whole
//! design, and it is why the refusals below are answers rather than errors.

use crate::domain::eol::{inspect_worktree, WorktreeEol};

/// The UTF-8 byte order mark, the three bytes `U+FEFF` encodes to
/// (`0xEF 0xBB 0xBF`). It is spelled out rather than derived from a `char`
/// because the value being matched is a byte sequence, and because this is the
/// one BOM the product treats as text: git stores the bytes it is given, and no
/// `text`/`eol` attribute in `gitattributes(5)` strips a BOM. Measured on
/// 2.56.0.windows.2 with an isolated config (`.tmp/editprobe/bom.log`): a file
/// holding `EF BB BF 61 6C 70 68 61 0D 0A …` stores blob
/// `ccc123a480c2edd3ce48d2cb227ed3e3d4ff0c44`, whose content and fresh-checkout
/// worktree bytes are both `efbbbf616c7068610d0a626574610d0a` — byte-identical,
/// BOM first — and `git diff` prints the mark as content of the first line
/// (`357 273 277` right after the context marker). So the mark is data, and the
/// *editor* is what hides it.
pub const UTF8_BOM: &[u8; 3] = &[0xEF, 0xBB, 0xBF];

/// What a save must do with the line breaks of the submitted text.
///
/// The submit form is terminator-free: a webview textarea hands back `value`
/// with every break already normalized to `\n`, so the document's own convention
/// cannot be recovered from the text and has to be stated. Which convention
/// applies is decided from the profile the read lane reported, not from a
/// setting invented here:
///
/// - a file whose every terminated line ends the same way is written back that
///   way, so an unchanged save is byte-identical (the property the token gate
///   promises), and text the user pastes in from elsewhere adopts the file's
///   convention instead of silently mixing two of them — which is what an
///   editor with an explicit "End of Line Sequence" state does;
/// - a file that already mixes conventions has none to adopt, and picking one
///   would be an unrequested rewrite of the untouched lines, so its breaks are
///   written as submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminatorPolicy {
    /// Every line break becomes LF.
    Lf,
    /// Every line break becomes CRLF.
    Crlf,
    /// Keep the breaks the submitted text carries.
    Preserve,
}

impl TerminatorPolicy {
    /// Derive the policy from the terminator profile the read lane observed.
    ///
    /// `Empty` covers both the empty file and the file with content but no line
    /// break at all: neither has a break to normalize, and the only observable
    /// difference they can still produce is the trailing byte, which
    /// [`FinalNewline`] decides. So LF is chosen as the policy that cannot be
    /// observed, rather than guessed at from the host platform — a save that
    /// happened to depend on which OS the app runs on would make the file's
    /// bytes depend on the machine, which is exactly what `core.autocrlf`
    /// paperwork exists to avoid.
    pub fn for_profile(profile: WorktreeEol) -> Self {
        match profile {
            WorktreeEol::Empty | WorktreeEol::Lf => Self::Lf,
            WorktreeEol::Crlf => Self::Crlf,
            // `LoneCr` never reaches here through [`EditableText::classify`],
            // which refuses it; the arm keeps this total so a future caller that
            // has a profile in hand cannot be handed a panic instead of an answer.
            WorktreeEol::Mixed | WorktreeEol::LoneCr => Self::Preserve,
        }
    }
}

/// What a save must do about the byte after the last line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinalNewline {
    /// Leave the trailing state exactly as the submitted text expresses it.
    ///
    /// Deliberately *not* "restore whatever disk happens to hold". A save lane
    /// could resolve this from the bytes it re-reads for the staleness gate, and
    /// that was rejected: the trailing Return is a keystroke the user made in the
    /// textarea, and a control named 「keep」 that ate it would overwrite a visible
    /// edit on the strength of a fact nobody asked the user about. The read lane's
    /// observed flag (`final_newline` on the read answer) is what seeds the control
    /// and the 「\ No newline at end of file」 warning; the text is what decides.
    Preserve,
    /// End the last line with the break named by the [`TerminatorPolicy`].
    Add,
    /// Drop a break after the last line.
    Remove,
}

/// One line break of a submitted body, as [`SubmitDocument::scan`] reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BreakInfo {
    /// Index in the submitted `text` where the break starts.
    pub offset: usize,
    /// Byte length of the break as written: 1 for LF or a lone CR, 2 for CRLF.
    pub length: usize,
}

/// A body the editor may hold, split into exactly the parts that survive a
/// textarea round trip and the parts that cannot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableText {
    /// Content with the BOM removed when [`Self::bom`] is set; otherwise the
    /// exact file content. Never re-encoded and never newline-normalized: the
    /// editor sees CRLF where the file has CRLF.
    ///
    /// `String` rather than `Vec<u8>` because [`Self::classify`] proves the bytes
    /// are valid UTF-8 before this value exists, so the type carries the
    /// invariant instead of asserting it in a comment. That is what lets the read
    /// answer put the body on the wire by moving it, with no lossy conversion
    /// available to reach by accident — a `Vec<u8>` here would leave every
    /// consumer choosing between `from_utf8_lossy` (which invents characters and
    /// saves them back) and an `unwrap` it has to argue about at every call site.
    pub body: String,
    /// The file opened with a UTF-8 BOM. The mark is reported separately from
    /// `body` because a text editor hides it, and hiding it inside `body` would
    /// put an invisible character at position 0 of the first line.
    pub bom: bool,
    /// Terminator profile observed on disk; [`TerminatorPolicy::for_profile`]
    /// turns it into what a save must do.
    pub eol: WorktreeEol,
    /// The file ends with a line break. `false` for the empty file, which has no
    /// break to end with — the two states are reported together because
    /// [`FinalNewline::Preserve`] needs exactly this pair to stay unchanged.
    pub final_newline: bool,
    /// Line count of the body, counted the way the diff counts it (a trailing
    /// break does not start a new line). Carried so the editor can size itself
    /// and state「共 N 行」without re-scanning, and so the number it shows is the
    /// engine's number rather than a second implementation.
    pub line_count: usize,
}

impl EditableText {
    /// Classify raw worktree bytes into an editable body or a refusal.
    ///
    /// Takes bytes, never an option: whether a path *has* bytes is a property of
    /// the read, and the read DTO reports it as `exists` the way
    /// [`crate::api::IgnoreFileDto`] does. Folding absence in here would give the
    /// same answer two ways and let an editor mistake "no file" for "empty file" —
    /// which is the difference between creating a file and clearing one.
    ///
    /// The order of the checks is the order in which the refusals become
    /// unavoidable, not the order of cost:
    ///
    /// 1. Size first, against the same `LARGE_FILE_BYTES` viewer budget the diff
    ///    uses: a file the viewer refuses to render is a file that must not be
    ///    offered an inline surface either. Checked before anything that touches
    ///    the content, so the answer for a huge file never depends on its bytes.
    /// 2. Binary next. This lane is *stricter* than the diff on purpose, and the
    ///    refusal key says so. [`crate::domain::diff::ContentStatus::classify`]
    ///    samples git's own `BINARY_SNIFF_BYTES` window; a NUL anywhere else in a
    ///    text-sized file is readable to the diff and unreadable here, because a
    ///    DOM text node cannot hold U+0000 — a browser renders U+FFFD for it, so
    ///    an editor would display a character that is not in the file and save the
    ///    replacement back, corrupting the file on an unchanged save. Within the
    ///    window the two lanes agree, which is what matters for the user's
    ///    expectation ("the diff called this binary, so of course I can't edit
    ///    it"); outside it the editor refuses a file the diff shows, and says why
    ///    rather than pretending the file is fine.
    ///    The `ContentStatus` enum itself is not reused because it clones the body
    ///    (`Text(Vec<u8>)`) and answers an `Absent` state this lane cannot reach.
    /// 3. Valid UTF-8: the byte-level binary check samples 8000 bytes, so a GBK or
    ///    Latin-1 file passes it. Decoding the whole body is what actually proves
    ///    the editor's text model applies, and it is the check that makes the
    ///    write lane's "no encoding conversion" promise true. A refused file is
    ///    not locked out — the external-editor fallback is the answer for it,
    ///    which is exactly what DESIGN.md 2.3 specifies for the unsupported case.
    /// 4. A lone CR last, because it is only detectable in text:
    ///    [`inspect_worktree`] reports `LoneCr` for a CR not followed by LF. A CR
    ///    line break is a break to a text editor and *not* a break to git, so an
    ///    editor that showed lines git does not have would put the user's
    ///    keystrokes out of phase with every diff, count and line number here.
    pub fn classify(bytes: &[u8]) -> EditableBody {
        if bytes.len() > crate::domain::diff::LARGE_FILE_BYTES {
            return EditableBody::TooLarge { size: bytes.len() };
        }
        // One scan, and deliberately stricter than the diff's sampled window: see
        // the second numbered note on `classify`.
        if bytes.contains(&0) {
            return EditableBody::NotText;
        }
        let decoded = match std::str::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => return EditableBody::NotUtf8,
        };
        let eol = inspect_worktree(bytes);
        if eol == WorktreeEol::LoneCr {
            return EditableBody::LoneCr;
        }
        let bom = bytes.starts_with(UTF8_BOM);
        // Slicing the decoded text at the mark's length is safe by construction:
        // the byte prefix check above passed, and `UTF8_BOM` is one whole
        // character, so the offset is a char boundary.
        let content = if bom {
            &decoded[UTF8_BOM.len()..]
        } else {
            decoded
        };
        EditableBody::Editable(EditableText {
            body: content.to_string(),
            bom,
            eol,
            final_newline: ends_with_break(content.as_bytes()),
            line_count: count_lines(content.as_bytes()),
        })
    }
}

/// Outcome of [`EditableText::classify`]: either an editable body or the reason
/// the bytes are not editable.
///
/// Each refusal is its own arm because each has a different next step, which is
/// the project rule for failure answers (they must be actionable, and an unknown
/// case must not be folded into a known optimistic one): a binary file needs the
/// external editor or nothing; a non-UTF-8 file needs the external editor and
/// should say so; an oversized file needs the user to explain why a 1 MiB text
/// file is in the diff at all; `LoneCr` needs a decision about the file's
/// convention before keystrokes are safe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditableBody {
    Editable(EditableText),
    /// Binary by git's own heuristic — the diff does not render it either.
    NotText,
    /// Some sequence the byte-level binary check accepted but that is not valid
    /// UTF-8, i.e. text the editor's text model cannot hold without replacing
    /// characters. Only reachable past git's 8000-byte window or in a file whose
    /// bytes were never NUL — encoding is invisible to a NUL scan.
    NotUtf8,
    /// Past the viewer's size budget.
    TooLarge {
        size: usize,
    },
    /// CR used as a line break, which git does not treat as one.
    LoneCr,
}

impl EditableBody {
    /// Engine copy key for the refusal, `None` for the editable answer. Paired
    /// EN/ZH in `ui/src/i18n/engineMessages.ts` like every other engine message.
    pub fn message_key(&self) -> Option<&'static str> {
        match self {
            Self::Editable(_) => None,
            Self::NotText => Some("edit.refuse.binary"),
            Self::NotUtf8 => Some("edit.refuse.encoding"),
            Self::TooLarge { .. } => Some("edit.refuse.large"),
            Self::LoneCr => Some("edit.refuse.lone_cr"),
        }
    }
}

/// Whether bytes end with a line break.
pub fn ends_with_break(bytes: &[u8]) -> bool {
    matches!(bytes.last(), Some(b'\n') | Some(b'\r'))
}

/// Lines in a body, counting a trailing break as ending the last line rather
/// than starting a new one — the same convention the diff's `split_lines` uses,
/// so an editor's「共 N 行」and the diff's line numbers agree.
///
/// A break in the middle adds a line; a break at the very end does not, because
/// there is nothing after it to be a line. That is exactly `split_lines`'s rule
/// (`split('\n')` then drop an empty last element), verified against its own
/// cases: `a\nb` → 2, `a\nb\n` → 2, `a\n\n` → 2 (a real blank line, which the
/// user can see), `a\n\n\n` → 3.
pub fn count_lines(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    let mut lines = 1;
    let mut index = 0;
    while index < bytes.len() {
        // Breaks are found the same way [`SubmitDocument::scan`] finds them, so
        // the two cannot disagree about where a line ends. A lone CR is counted as
        // a break even though [`EditableText::classify`] refuses bodies that carry
        // one: keeping one rule here means a future caller that has bytes without
        // having classified them still gets a number rather than a wrong one.
        let length = match bytes[index] {
            b'\r' => usize::from(bytes.get(index + 1) == Some(&b'\n')) + 1,
            b'\n' => 1,
            _ => {
                index += 1;
                continue;
            }
        };
        if index + length < bytes.len() {
            lines += 1;
        }
        index += length;
    }
    lines
}

/// Why a submitted document cannot be written as submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    /// The submitted text has no content while a trailing break was also asked
    /// for. There is no line to terminate, so the request is a contradiction;
    /// reporting it beats writing a file holding one blank line, which is not
    /// what an emptied textarea shows.
    NothingToWrite,
    /// The text contains a lone CR (a break to a text editor, not to git) while
    /// the policy is [`TerminatorPolicy::Preserve`], which would write it back
    /// verbatim. git's own binary heuristic does not look at CR, but a CR-only
    /// break desynchronizes every line number, count and hunk in the product from
    /// what the user sees, so the fix is to name a convention instead.
    LoneBreak,
}

/// What the client submits after an edit, before byte assembly.
///
/// Deliberately terminator-free (see [`TerminatorPolicy`]) and BOM-free: the two
/// facts that a textarea cannot carry come from the read DTO, so a client cannot
/// claim a convention the file never had, and cannot smuggle a BOM into the
/// middle of the first line by pasting one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmitDocument<'a> {
    pub text: &'a str,
    pub policy: TerminatorPolicy,
    pub final_newline: FinalNewline,
    /// Re-attach the BOM the read lane reported stripping. `false` is the
    /// ordinary case; setting it when the file never had a BOM would add a
    /// mark, which is why it is data from the read lane rather than a choice.
    pub bom: bool,
    /// The file's terminator profile at read time, consulted only when a
    /// `Preserve` policy has to name a break for a text that carries none —
    /// see [`Self::invented_break`].
    pub eol: WorktreeEol,
}

impl SubmitDocument<'_> {
    /// Every line break in `text`, as the byte offsets a join must replace.
    ///
    /// Recognizes LF, CRLF and lone CR: those are the three shapes a pasted
    /// fragment can bring in, and treating a lone CR as ordinary text would
    /// write it into a file whose convention the policy is about to apply,
    /// producing a mixed file out of a normalization pass.
    pub fn scan(&self) -> Vec<BreakInfo> {
        let bytes = self.text.as_bytes();
        let mut breaks = Vec::new();
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'\r' => {
                    let length = if bytes.get(index + 1) == Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                    breaks.push(BreakInfo {
                        offset: index,
                        length,
                    });
                    index += length;
                }
                b'\n' => {
                    breaks.push(BreakInfo {
                        offset: index,
                        length: 1,
                    });
                    index += 1;
                }
                _ => index += 1,
            }
        }
        breaks
    }

    /// The break bytes a policy writes between lines.
    fn terminator(&self) -> &'static [u8] {
        match self.policy {
            TerminatorPolicy::Lf => b"\n",
            TerminatorPolicy::Crlf => b"\r\n",
            // Never read: `Preserve` writes the break the text already carries.
            TerminatorPolicy::Preserve => b"\n",
        }
    }

    /// The break to write when the policy has no opinion and the text carries
    /// none. LF is the convention git itself stores, so an invented break cannot
    /// introduce a second one; a file observed as CRLF is the exception, where
    /// CRLF is the convention already in force.
    fn invented_break(&self) -> &'static [u8] {
        match self.eol {
            WorktreeEol::Crlf => b"\r\n",
            _ => b"\n",
        }
    }

    /// Assemble the exact bytes to write.
    ///
    /// Takes only what the client submits, with no re-read of the file: the save
    /// lane re-mints the staleness token from disk *before* calling this, and that
    /// gate proves disk still holds the bytes the read DTO described — so every
    /// fact in that DTO (`policy`, `bom`, `eol`) is still true of disk here. A
    /// second read would be a second source of truth about the same file, which is
    /// the shape that lets a concurrent writer's change get renamed away.
    ///
    /// `FinalNewline::Preserve` means *write what the text says*, not *restore the
    /// file's old trailing byte*. The difference is the user's last keystroke: an
    /// editor that ate a trailing Return because「keep」meant the file used to lack
    /// one would silently overwrite a visible edit. The observed state from the
    /// read DTO seeds the control's initial value and the 「\ No newline at end of
    /// file」warning; the text is authoritative.
    pub fn assemble(&self) -> Result<Vec<u8>, SubmitError> {
        let submitted = self.text.as_bytes();
        let breaks = self.scan();

        // `Preserve` writes break bytes verbatim, so it is the one policy that can
        // put a lone CR back on disk (a CRLF is fine — the read lane only ever
        // hands out a `Mixed` body, which by `inspect_worktree`'s definition has
        // no lone CR, so a CR here arrived with a paste). Refuse instead: the fix
        // is to name a convention (the control's other two values), not to hunt
        // for a CR the user cannot see.
        if self.policy == TerminatorPolicy::Preserve
            && breaks
                .iter()
                .any(|item| item.length == 1 && submitted[item.offset] == b'\r')
        {
            return Err(SubmitError::LoneBreak);
        }

        // An empty body with a break asked for is a contradiction: the result
        // would be a file holding one blank line, which is not what an emptied
        // textarea shows.
        if submitted.is_empty() && self.final_newline == FinalNewline::Add {
            return Err(SubmitError::NothingToWrite);
        }

        let mut out: Vec<u8> =
            Vec::with_capacity(submitted.len() + if self.bom { UTF8_BOM.len() } else { 0 } + 2);
        if self.bom {
            out.extend_from_slice(UTF8_BOM);
        }

        // Copy each line verbatim and write the break the policy asks for;
        // `Preserve` writes the original break bytes, which keeps a mixed file mixed.
        let mut cursor = 0;
        for item in &breaks {
            out.extend_from_slice(&submitted[cursor..item.offset]);
            if self.policy == TerminatorPolicy::Preserve {
                out.extend_from_slice(&submitted[item.offset..item.offset + item.length]);
            } else {
                out.extend_from_slice(self.terminator());
            }
            cursor = item.offset + item.length;
        }
        out.extend_from_slice(&submitted[cursor..]);

        match self.final_newline {
            FinalNewline::Add => {
                if !out.is_empty() && !ends_with_break(&out) {
                    // A policy with an opinion uses its own terminator; `Preserve`
                    // has none, so the file's convention finishes the line.
                    out.extend_from_slice(if self.policy == TerminatorPolicy::Preserve {
                        self.invented_break()
                    } else {
                        self.terminator()
                    });
                }
            }
            // One break only: blank lines before it are content the user can see
            // and did not ask to delete.
            FinalNewline::Remove => trim_trailing_break(&mut out),
            FinalNewline::Preserve => {}
        }
        Ok(out)
    }
}

/// Drop a trailing CRLF, LF or CR — one break, not a run of them.
fn trim_trailing_break(bytes: &mut Vec<u8>) {
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    } else if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editable(bytes: &[u8]) -> EditableText {
        match EditableText::classify(bytes) {
            EditableBody::Editable(text) => text,
            other => panic!("expected an editable body, got {other:?}"),
        }
    }

    #[test]
    fn a_plain_lf_file_is_editable_and_reports_its_facts() {
        let text = editable(b"alpha\nbeta\n");
        assert_eq!(text.body, "alpha\nbeta\n");
        assert!(!text.bom);
        assert_eq!(text.eol, WorktreeEol::Lf);
        assert!(text.final_newline);
        assert_eq!(text.line_count, 2);
    }

    #[test]
    fn a_crlf_file_keeps_its_breaks_in_the_body() {
        // The whole point of not reusing `split_lines`: the editor must see the
        // bytes it is going to write back, or an unchanged save changes the file.
        let text = editable(b"alpha\r\nbeta\r\n");
        // The body is a `String`, so this asserts the text with its CRLFs intact
        // rather than a byte slice: the invariant `classify` proved is what lets
        // the wire move this value with no lossy conversion available.
        assert_eq!(text.body, "alpha\r\nbeta\r\n");
        assert_eq!(text.eol, WorktreeEol::Crlf);
        assert_eq!(
            TerminatorPolicy::for_profile(text.eol),
            TerminatorPolicy::Crlf
        );
        assert_eq!(text.line_count, 2);
    }

    #[test]
    fn a_bom_is_stripped_from_the_body_and_reported_separately() {
        let text = editable(b"\xEF\xBB\xBFalpha\n");
        assert_eq!(text.body, "alpha\n");
        assert!(text.bom);
        // Without the strip, U+FEFF sits at column 1 of line 1 and the user
        // deletes it by accident while editing the first word.
        assert!(!text.body.starts_with('\u{FEFF}'));
    }

    #[test]
    fn a_bomless_file_is_not_reported_as_having_one() {
        assert!(!editable(b"alpha\n").bom);
        // U+FEFD (`EF BB BD`) shares the mark's first two bytes and is a perfectly
        // ordinary character. Matching on it would let a file whose first character
        // happens to encode that way lose its first three bytes.
        assert!(!editable("\u{FEFD}text\n".as_bytes()).bom);
    }

    #[test]
    fn the_empty_file_is_editable_as_an_empty_body() {
        // An empty file is a real file the user may legitimately want to fill in;
        // refusing it would send them to an external editor for `touch`ed files.
        let text = editable(b"");
        assert!(text.body.is_empty());
        assert!(!text.final_newline);
        assert_eq!(text.line_count, 0);
        assert_eq!(text.eol, WorktreeEol::Empty);
        assert_eq!(
            TerminatorPolicy::for_profile(text.eol),
            TerminatorPolicy::Lf
        );
    }

    #[test]
    fn a_file_without_any_break_is_one_line() {
        let text = editable(b"no trailing break");
        assert_eq!(text.line_count, 1);
        assert!(!text.final_newline);
        assert_eq!(text.eol, WorktreeEol::Empty);
    }

    #[test]
    fn a_nul_anywhere_is_refused_even_where_git_sees_text() {
        // A NUL inside git's window: both lanes call it binary, which is what the
        // user expects from a file the diff already refused to render.
        let head = b"\x00\x01\x02binary-ish";
        assert!(matches!(
            crate::domain::diff::ContentStatus::classify(head),
            crate::domain::diff::ContentStatus::Binary
        ));
        assert_eq!(EditableText::classify(head), EditableBody::NotText);

        // Below the viewer budget and pure ASCII except for one NUL *past* the
        // diff's 8000-byte sample: git's heuristic calls it text, but a DOM text
        // node cannot hold U+0000, so the editor must not either.
        let mut padded = vec![b'a'; crate::domain::diff::BINARY_SNIFF_BYTES + 10];
        padded[crate::domain::diff::BINARY_SNIFF_BYTES + 5] = 0;
        // Sanity: the byte-level diff check alone would have called this Text.
        assert!(matches!(
            crate::domain::diff::ContentStatus::classify(&padded),
            crate::domain::diff::ContentStatus::Text(_)
        ));
        assert_eq!(EditableText::classify(&padded), EditableBody::NotText);

        // Ordinary padding under the budget stays editable.
        assert_eq!(
            EditableText::classify(&vec![b'a'; 10_000]).message_key(),
            None
        );
    }

    #[test]
    fn bytes_past_the_viewer_budget_are_refused_as_too_large() {
        let size = crate::domain::diff::LARGE_FILE_BYTES + 1;
        let bytes = vec![b'a'; size];
        assert_eq!(
            EditableText::classify(&bytes),
            EditableBody::TooLarge { size }
        );
    }

    #[test]
    fn invalid_utf8_is_refused_rather_than_replaced() {
        // GBK "中文": accepted by the byte-level binary check, undecodable as text.
        let gbk = [0xD6, 0xD0, 0xCE, 0xC4, b'\n'];
        assert_eq!(EditableText::classify(&gbk), EditableBody::NotUtf8);
        assert_eq!(
            EditableBody::NotUtf8.message_key(),
            Some("edit.refuse.encoding")
        );
    }

    #[test]
    fn a_lone_cr_is_refused_because_git_does_not_see_a_line_there() {
        assert_eq!(
            EditableText::classify(b"alpha\rbeta\r"),
            EditableBody::LoneCr
        );
        assert_eq!(
            EditableBody::LoneCr.message_key(),
            Some("edit.refuse.lone_cr")
        );
    }

    #[test]
    fn a_mixed_file_is_editable_with_a_preserve_policy() {
        let text = editable(b"alpha\r\nbeta\ngamma\n");
        assert_eq!(text.eol, WorktreeEol::Mixed);
        // Picking one convention here would rewrite lines the user never touched.
        assert_eq!(
            TerminatorPolicy::for_profile(text.eol),
            TerminatorPolicy::Preserve
        );
    }

    #[test]
    fn each_refusal_names_its_own_next_step() {
        assert_eq!(
            EditableBody::NotText.message_key(),
            Some("edit.refuse.binary")
        );
        assert_eq!(
            EditableBody::NotUtf8.message_key(),
            Some("edit.refuse.encoding")
        );
        assert_eq!(
            EditableBody::TooLarge { size: 1 }.message_key(),
            Some("edit.refuse.large")
        );
        assert_eq!(
            EditableBody::LoneCr.message_key(),
            Some("edit.refuse.lone_cr")
        );
        assert_eq!(EditableBody::Editable(editable(b"a\n")).message_key(), None);
    }

    #[test]
    fn a_line_count_matches_how_the_diff_numbers_lines() {
        // The editor's「共 N 行」must be the diff's number, so the two conventions
        // are pinned against the diff's own cases rather than restated from prose.
        for (bytes, expected) in [
            (&b""[..], 0),
            (&b"a"[..], 1),
            (&b"a\n"[..], 1),
            (&b"a\nb"[..], 2),
            (&b"a\nb\n"[..], 2),
            (&b"a\r\nb\r\n"[..], 2),
            (&b"a\r\nb"[..], 2),
            (&b"a\n\n"[..], 2),
            (&b"a\n\n\n"[..], 3),
        ] {
            assert_eq!(count_lines(bytes), expected, "for {bytes:?}");
            assert_eq!(crate::domain::diff::split_lines(bytes).len(), expected);
        }
    }

    #[test]
    fn scan_recognizes_all_three_pasted_break_shapes() {
        let doc = SubmitDocument {
            text: "a\nb\r\nc\rd",
            policy: TerminatorPolicy::Lf,
            final_newline: FinalNewline::Preserve,
            bom: false,
            eol: WorktreeEol::Lf,
        };
        let breaks = doc.scan();
        assert_eq!(breaks.len(), 3);
        assert_eq!(
            breaks[0],
            BreakInfo {
                offset: 1,
                length: 1
            }
        );
        assert_eq!(
            breaks[1],
            BreakInfo {
                offset: 3,
                length: 2
            }
        );
        assert_eq!(
            breaks[2],
            BreakInfo {
                offset: 6,
                length: 1
            }
        );
    }

    #[test]
    fn an_unchanged_crlf_save_is_byte_identical() {
        // The property the staleness token promises: read, change nothing, save,
        // and the file's token still matches what the editor holds.
        let on_disk = b"alpha\r\nbeta\r\n";
        let text = editable(on_disk);
        let doc = SubmitDocument {
            text: "alpha\r\nbeta\r\n",
            policy: TerminatorPolicy::for_profile(text.eol),
            final_newline: FinalNewline::Preserve,
            bom: text.bom,
            eol: text.eol,
        };
        assert_eq!(doc.assemble().unwrap(), on_disk);
    }

    #[test]
    fn an_unchanged_lf_save_is_byte_identical() {
        let on_disk = b"alpha\nbeta\ngamma\n";
        let text = editable(on_disk);
        let doc = SubmitDocument {
            text: "alpha\nbeta\ngamma\n",
            policy: TerminatorPolicy::for_profile(text.eol),
            final_newline: FinalNewline::Preserve,
            bom: text.bom,
            eol: text.eol,
        };
        assert_eq!(doc.assemble().unwrap(), on_disk);
    }

    #[test]
    fn an_unchanged_bom_and_no_trailing_break_save_is_byte_identical() {
        let on_disk = b"\xEF\xBB\xBFalpha\nbeta";
        let text = editable(on_disk);
        let doc = SubmitDocument {
            text: "alpha\nbeta",
            policy: TerminatorPolicy::for_profile(text.eol),
            final_newline: FinalNewline::Preserve,
            bom: text.bom,
            eol: text.eol,
        };
        assert_eq!(doc.assemble().unwrap(), on_disk);
    }

    #[test]
    fn a_textarea_normalized_paste_adopts_the_file_s_convention() {
        // A webview textarea reports `value` with `\n` breaks even in a CRLF
        // file, and a Windows copy-paste can drop `\r\n` into either. The file's
        // own convention wins, so the saved file is not silently mixed.
        let doc = SubmitDocument {
            text: "one\r\ntwo\nthree",
            policy: TerminatorPolicy::Crlf,
            final_newline: FinalNewline::Remove,
            bom: false,
            eol: WorktreeEol::Crlf,
        };
        assert_eq!(doc.assemble().unwrap(), b"one\r\ntwo\r\nthree");
    }

    #[test]
    fn preserve_writes_the_breaks_the_text_carries() {
        // `Mixed` is the one editable profile whose policy is `Preserve`, and a
        // body that `inspect_worktree` calls Mixed has no lone CR, so the body's
        // own CRLFs and LFs are exactly what a round trip must reproduce.
        let doc = SubmitDocument {
            text: "one\r\ntwo\nthree\n",
            policy: TerminatorPolicy::Preserve,
            final_newline: FinalNewline::Preserve,
            bom: false,
            eol: WorktreeEol::Mixed,
        };
        assert_eq!(doc.assemble().unwrap(), b"one\r\ntwo\nthree\n");
    }

    #[test]
    fn preserve_refuses_a_pasted_lone_cr_instead_of_writing_it() {
        // The user cannot see a lone CR in the editor, so writing one back would
        // put every diff line number out of phase with what they read. The named
        // fix is the control's other two values.
        let doc = SubmitDocument {
            text: "one\rtwo\n",
            policy: TerminatorPolicy::Preserve,
            final_newline: FinalNewline::Preserve,
            bom: false,
            eol: WorktreeEol::Mixed,
        };
        assert_eq!(doc.assemble(), Err(SubmitError::LoneBreak));
        // Naming a convention makes the same text writable, which is why the
        // refusal is actionable rather than a dead end.
        let named = SubmitDocument {
            policy: TerminatorPolicy::Lf,
            ..doc
        };
        assert_eq!(named.assemble().unwrap(), b"one\ntwo\n");
    }

    #[test]
    fn final_newline_add_and_remove_override_the_submitted_text() {
        let base = SubmitDocument {
            text: "alpha\nbeta",
            policy: TerminatorPolicy::Lf,
            final_newline: FinalNewline::Add,
            bom: false,
            eol: WorktreeEol::Lf,
        };
        assert_eq!(base.assemble().unwrap(), b"alpha\nbeta\n");
        // A break already present is not doubled.
        let with_break = SubmitDocument {
            text: "alpha\nbeta\n",
            ..base
        };
        assert_eq!(with_break.assemble().unwrap(), b"alpha\nbeta\n");

        let remove = SubmitDocument {
            text: "alpha\nbeta\n\n",
            policy: TerminatorPolicy::Lf,
            final_newline: FinalNewline::Remove,
            bom: false,
            eol: WorktreeEol::Lf,
        };
        // Only the final break goes: the blank line before it is visible content.
        assert_eq!(remove.assemble().unwrap(), b"alpha\nbeta\n");
    }

    #[test]
    fn final_newline_add_uses_the_policy_s_terminator() {
        let doc = SubmitDocument {
            text: "alpha\r\nbeta",
            policy: TerminatorPolicy::Crlf,
            final_newline: FinalNewline::Add,
            bom: false,
            eol: WorktreeEol::Crlf,
        };
        assert_eq!(doc.assemble().unwrap(), b"alpha\r\nbeta\r\n");
    }

    #[test]
    fn final_newline_preserve_writes_the_text_as_submitted() {
        // The user's last keystroke wins. An editor that restored the file's old
        // trailing state would silently eat a Return they just pressed — or invent
        // one they deleted.
        let doc = SubmitDocument {
            text: "alpha\nbeta",
            policy: TerminatorPolicy::Lf,
            final_newline: FinalNewline::Preserve,
            bom: false,
            eol: WorktreeEol::Lf,
        };
        assert_eq!(doc.assemble().unwrap(), b"alpha\nbeta");
        let pressed_return = SubmitDocument {
            text: "alpha\nbeta\n",
            ..doc
        };
        assert_eq!(pressed_return.assemble().unwrap(), b"alpha\nbeta\n");
    }

    #[test]
    fn an_invented_break_follows_the_file_s_convention() {
        // `Preserve` + `Add` on a single-line body: the policy has no terminator of
        // its own, so the break comes from the profile the read lane reported.
        let lf = SubmitDocument {
            text: "alpha",
            policy: TerminatorPolicy::Preserve,
            final_newline: FinalNewline::Add,
            bom: false,
            eol: WorktreeEol::Mixed,
        };
        assert_eq!(lf.assemble().unwrap(), b"alpha\n");
        let crlf = SubmitDocument {
            text: "alpha",
            policy: TerminatorPolicy::Preserve,
            final_newline: FinalNewline::Add,
            bom: false,
            eol: WorktreeEol::Crlf,
        };
        assert_eq!(crlf.assemble().unwrap(), b"alpha\r\n");
    }

    #[test]
    fn an_empty_body_is_written_empty_rather_than_as_a_blank_line() {
        let doc = SubmitDocument {
            text: "",
            policy: TerminatorPolicy::Lf,
            final_newline: FinalNewline::Remove,
            bom: false,
            eol: WorktreeEol::Empty,
        };
        assert_eq!(doc.assemble().unwrap(), b"");
        // Asking to empty a file *and* end it with a break is a contradiction:
        // the result would be a file containing one blank line, which is not what
        // an emptied textarea shows. Refused rather than guessed.
        let contradiction = SubmitDocument {
            final_newline: FinalNewline::Add,
            ..doc
        };
        assert_eq!(contradiction.assemble(), Err(SubmitError::NothingToWrite));
        // `Preserve` on an emptied body means the same thing the textarea shows:
        // nothing. An empty file is a legitimate state, not a refusal.
        let keep = SubmitDocument {
            final_newline: FinalNewline::Preserve,
            ..doc
        };
        assert_eq!(keep.assemble().unwrap(), b"");
    }

    #[test]
    fn a_bom_is_written_back_at_byte_zero_only() {
        let doc = SubmitDocument {
            text: "alpha\n",
            policy: TerminatorPolicy::Lf,
            final_newline: FinalNewline::Preserve,
            bom: true,
            eol: WorktreeEol::Lf,
        };
        let bytes = doc.assemble().unwrap();
        assert_eq!(bytes, b"\xEF\xBB\xBFalpha\n");
        // Round trip: the bytes just written classify as editable, still flagged
        // as BOM'd, with the mark kept out of the body the editor holds.
        match EditableText::classify(&bytes) {
            EditableBody::Editable(reread) => {
                assert!(reread.bom);
                assert_eq!(reread.body, "alpha\n");
            }
            other => panic!("a saved BOM body must stay editable, got {other:?}"),
        }
    }
}
