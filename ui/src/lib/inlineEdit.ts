import type {
  EditFinalNewlineDto,
  EditTerminatorDto,
  EolProfileDto,
  EditRefuseDto,
  WorktreeFileReadDto,
  WorktreeFileSaveDto,
} from '../api/types';
import { formatSize } from './diffLayout';
import { SHORTCUTS, formatCombo } from './shortcuts';

/**
 * The inline editor's decisions, kept away from the component (DESIGN.md 2.3
 * row ⑨ 「✎ 编辑 | 在 diff 中内联编辑（不支持则回退外部编辑器）」).
 *
 * The engine lane (`core/src/app/session.rs` `read_file_body` / `save_file_body`,
 * `core/src/domain/editable.rs`) already answers every question about *bytes*;
 * what is left is a handful of judgements about **text inside a textarea**, and
 * each one is load-bearing enough that a component should read an explained
 * function rather than re-derive it at the call site:
 *
 * - what the editor compares against to know it is dirty, once the browser has
 *   quietly rewritten the line breaks it was handed ({@link textareaEquivalent});
 * - what happens to the four submission facts after a save that changed them, and
 *   what the new baseline is ({@link seedAfterSave});
 * - which of the engine's refusals can be fixed inside the panel and which one
 *   means 「the inline editor is the wrong tool here」, and what the fallback is
 *   in that case ({@link refusalCopy}, whose header names every refused category);
 * - whether the Save control is available, and why not when it is not
 *   ({@link editorSaveBlock}).
 *
 * Nothing here reads a store, renders, or resolves copy: translations arrive as
 * the `translate` argument, so `scripts/check-i18n.mjs` can see the key literals
 * written here and a node test can resolve them in both locales.
 */

/** The four facts a save submits besides the text (`RepoCommand::saveFile`). */
export interface EditFacts {
  /** Line-break policy submitted on save; seeded from the read, re-seeded after a save. */
  terminator: EditTerminatorDto;
  /** Trailing-break choice; three-valued for the reason on {@link FINAL_NEWLINE_KEEP}. */
  finalNewline: EditFinalNewlineDto;
  /**
   * Whether to write the UTF-8 BOM back. Never a user choice: `false` adds a mark
   * the file never had and `true` deletes one it did, and either is a change to the
   * file's identity rather than an edit — so the read lane's answer travels through
   * every save untouched, exactly as `SubmitDocument::assemble` expects (its `bom`
   * field is documented as 「data from the read lane rather than a choice」).
   */
  bom: boolean;
  /**
   * The terminator profile observed at read time. Only consulted by a `preserve`
   * policy that has to invent a break for text carrying none
   * (`SubmitDocument::invented_break`), which is why it is submitted at all.
   */
  eol: EolProfileDto;
}

/**
 * The trailing-break control's initial value: the wire type's `preserve`.
 *
 * Not `finalNewlineControl(read.finalNewline)`, which would seed `add` for a file
 * that ends with a break. The two produce the same bytes for the body as read —
 * `assemble`'s `Add` arm only appends when the text does not already end with a
 * break — but they stop agreeing the moment the user deletes the last Return: `Add`
 * puts it back, and a control labelled 「按输入保留」 would then have eaten a visible
 * keystroke. `domain::editable::FinalNewline::Preserve` is documented as 「leave the
 * trailing state exactly as the submitted text expresses it」 and explicitly *not*
 * "restore whatever disk happens to hold", which is precisely the reading a seed
 * needs: the panel has not been asked to change the trailing byte, so it submits no
 * opinion about it. The engine's own note is why the seed comes from the control's
 * meaning rather than from the read lane's flag — that flag seeds the *chip*.
 */
export const FINAL_NEWLINE_KEEP: EditFinalNewlineDto = 'preserve';

/** The engine's trailing-break flag mapped to the concrete control value. */
export function finalNewlineControl(flag: boolean): EditFinalNewlineDto {
  return flag ? 'add' : 'remove';
}

/**
 * The line-break policy for a file observed with this terminator profile.
 *
 * Mirrors `domain::editable::TerminatorPolicy::for_profile`: LF and an
 * unobservable profile take LF (git's stored convention, chosen precisely because
 * it cannot be observed, so a file's bytes never depend on which OS wrote them),
 * CRLF keeps CRLF, and a mixed file takes `preserve` because it has no convention
 * to adopt — normalizing it would rewrite lines the user did not touch.
 *
 * The read path does **not** need this function: the read DTO carries `policy`,
 * computed by that Rust function, and echoing it keeps one source of truth. This
 * mirror exists for the path *after* a save, where `Saved` reports the new `eol`
 * but no policy — the same judgement, so one TS function holds it.
 */
export function terminatorForEol(eol: EolProfileDto): EditTerminatorDto {
  switch (eol) {
    case 'lf':
    // `empty` covers both the empty file and content with no break at all: neither
    // has a break to convert, so upstream's `Lf` and a `preserve` here are
    // indistinguishable — but `Lf` is the answer that stays correct if the user
    // types a multi-line body into that file, so it is the value mirrored.
    case 'empty':
      return 'lf';
    case 'crlf':
      return 'crlf';
    case 'mixed':
    // Never reaches a live panel (the read refuses it); `Preserve` upstream, and the
    // arm exists to keep this function total rather than to make a choice.
    case 'lone_cr':
      return 'preserve';
  }
}

/**
 * The break bytes a save emits for this policy, given that the body comes from a
 * textarea.
 *
 * `preserve` is not its own shape here: `assemble` writes the submitted break bytes
 * verbatim, and a textarea's value cannot contain CR or CRLF at all
 * ({@link textareaEquivalent}, measured on the WebView2 runtime this app ships), so a
 * preserved body carries LF. Naming this in a function rather than folding it into
 * {@link terminatorRewrites} is what forces a reader of either to confront the
 * consequence: **choosing 「保持文件原有行尾」 on a CRLF file converts every line to
 * LF**, because the bytes being preserved are not the bytes that were on disk. The
 * policy is honest about its inputs; the panel is the surface that has to say what
 * those inputs actually are.
 */
export function writtenBreak(choice: EditTerminatorDto): 'lf' | 'crlf' {
  return choice === 'crlf' ? 'crlf' : 'lf';
}

/**
 * The break shape the file's own convention is, for a file that has one.
 *
 * Only meaningful for `lf` and `crlf`, the two profiles that *are* a convention;
 * {@link terminatorRewrites} handles the profiles that have no single answer
 * (`empty`, `mixed`, `lone_cr`) in their own arms rather than routing them through
 * here, because a comparison of two shapes cannot express "there is no shape to
 * match". `empty` reaching this function would answer LF, and that answer is never
 * consulted — see the arm that owns it.
 */
export function fileBreak(eol: EolProfileDto): 'lf' | 'crlf' {
  return eol === 'crlf' ? 'crlf' : 'lf';
}

/**
 * Whether saving with this policy rewrites break bytes the file already has.
 *
 * The panel shows one sentence before the save rather than leaving a whole-file
 * change to be discovered in the diff afterwards (`inlineEdit.terminatorRewrites`),
 * and the honest condition is "the bytes this write emits are not the bytes the file
 * has". Switched on the profile rather than computed as a difference of two shapes,
 * because two of the three non-conventional profiles have no shape to difference
 * against — and getting those arms wrong is the failure mode where a sentence exists
 * precisely to be skipped:
 *
 * - **`lf` / `crlf`**: the ordinary case. The write matches the file when the break
 *   it emits is the file's own break. Note that `preserve` is **not** exempt: an
 *   earlier version of this function returned false for `preserve` on the reasoning
 *   that the policy means "change nothing", which is true of the policy and false of
 *   this panel — the body it preserves is a textarea's, so preserving it over CRLF
 *   disk bytes writes LF over every one of them. A user who picked 「保持文件原有行尾」
 *   to be careful would have converted the file without a word said, which is the
 *   exact surprise the sentence exists to prevent ({@link writtenBreak}).
 * - **`mixed`**: always true. The read lane *does* accept a mixed file (unlike
 *   `lone_cr`, `EditableText::classify` refuses only CR-only breaks), so this arm is
 *   reachable, and a mixed body cannot survive a textarea: the CRLF lines arrive as
 *   LF, so even the seeded `preserve` policy converts them. A mixed file therefore
 *   has no safe default, which is why the warning is the surface that has to speak.
 * - **`empty`**: always false. A file with no break at all has no break bytes to
 *   rewrite, and a write that emits nothing where there was nothing must not be
 *   dressed up as a whole-file conversion — a warning that fires on an inert choice
 *   is a warning the user learns to dismiss.
 * - **`lone_cr`**: always true, and unreachable. The read refuses it
 *   ({@link refusalCopy}), the panel cannot be holding such a body, and a CR-only
 *   file cannot be preserved by a textarea either — so the arm answers the way the
 *   fact would, rather than with a quiet false.
 */
export function terminatorRewrites(choice: EditTerminatorDto, fileEol: EolProfileDto): boolean {
  switch (fileEol) {
    case 'mixed':
    case 'lone_cr':
      return true;
    case 'empty':
      return false;
    case 'lf':
    case 'crlf':
      return writtenBreak(choice) !== fileBreak(fileEol);
  }
}

/**
 * Whether this trailing-break choice writes a different ending than the file has.
 *
 * Derived arm by arm from `assemble`, not from the label's feeling:
 * - `add` appends a break only `if !out.is_empty() && !ends_with_break(&out)`, so it
 *   changes the ending exactly when the file does **not** already end with one;
 * - `remove` calls `trim_trailing_break`, so it changes it exactly when the file
 *   **does**;
 * - `preserve` writes the submitted text's own ending, and the text starts as the
 *   normalized read body — whose ending *is* the flag the read reported
 *   (`EditableText::classify` derives both from the same bytes). So an unedited body
 *   preserves the file's ending and a changed body makes the text dirty, which is a
 *   different question. `preserve` therefore never answers true here, which is the
 *   same reasoning that seeds the control at that value
 *   ({@link FINAL_NEWLINE_KEEP}).
 *
 * The empty-body-plus-`add` contradiction is left to the engine's `NothingToWrite`
 * refusal rather than filtered out here: pre-empting it would put a second copy of
 * that rule on this side of the wire, for the same reason the inline size budget is
 * not re-declared ({@link refusalCopy}).
 */
export function trailingBreakChangesDisk(fileFlag: boolean, choice: EditFinalNewlineDto): boolean {
  if (choice === 'add') return !fileFlag;
  if (choice === 'remove') return fileFlag;
  return false;
}

/**
 * The copy key naming what the 「Last line」 control will do to the file's ending.
 *
 * Same shape as {@link refusalCopy} — key rather than sentence, so
 * `scripts/check-i18n.mjs` sees the literal and a node test can resolve both locales.
 * Null means the choice leaves the ending alone and there is nothing to say.
 *
 * Two separate sentences rather than one neutral "the ending changes": the direction
 * is the whole content of the warning, and a one-byte change is invisible in the diff
 * text, so a reader who is told only "it changes" cannot check it afterwards. The pair
 * also carries an asymmetry worth keeping visible: adding a break is the change git
 * itself nags about, removing one is the change that makes `git diff` print
 * 「\ No newline at end of file」 — the app already uses git's wording in the facts row,
 * so these two sentences are the same voice at the moment of decision.
 */
export function trailingBreakNotice(
  fileFlag: boolean,
  choice: EditFinalNewlineDto,
): string | null {
  if (!trailingBreakChangesDisk(fileFlag, choice)) return null;
  return choice === 'add' ? 'inlineEdit.finalNewlineNoticeAdd' : 'inlineEdit.finalNewlineNoticeRemove';
}

/**
 * The byte-level sentences the panel shows above its controls, in read order.
 *
 * One function owns the set because the alternative — three independent `&&`s at the
 * call site — is how a panel ends up saying the same thing twice. The dedup that
 * matters is `mixed`: the file-level sentence already states that every line ending is
 * rewritten, so printing the generic terminator sentence underneath it would repeat
 * the warning in weaker words and make the reader wonder which of the two applies.
 *
 * The order is cause before consequence: what kind of file this is, then what the
 * line-ending choice does, then what the last-line choice does — the same top-to-bottom
 * order as the two controls the sentences describe.
 *
 * Deliberately *not* included: {@link refusalCopy}'s sentences (a refusal means there
 * is no document to show controls over) and `inlineEdit.createHint` (a statement about
 * the file's existence, true from the first moment and never a warning about a
 * consequence).
 */
export function panelNotices(input: {
  eol: EolProfileDto;
  finalNewlineFlag: boolean;
  facts: EditFacts;
}): string[] {
  const keys: string[] = [];
  const mixed = input.eol === 'mixed';
  if (mixed) keys.push('inlineEdit.noticeMixed');
  if (!mixed && terminatorRewrites(input.facts.terminator, input.eol)) {
    keys.push('inlineEdit.terminatorRewrites');
  }
  const trailing = trailingBreakNotice(input.finalNewlineFlag, input.facts.finalNewline);
  if (trailing) keys.push(trailing);
  return keys;
}

/**
 * Whether a save with no text edit still writes different bytes.
 *
 * The dirty check is a comparison of *text* because that is the only thing a textarea
 * shows, and that is correct for the user's question 「did I type something」. It cannot
 * answer 「will this save do anything」, because three of the four submission facts live
 * outside the text, and for each of them an untouched body can still change the file:
 *
 * - the file may not exist at all, in which case any save creates it;
 * - the line-break policy may name a convention the file does not use, or the file
 *   may have no convention for a textarea to preserve ({@link terminatorRewrites});
 * - the trailing-break control may name an ending other than the one on disk
 *   ({@link trailingBreakChangesDisk}).
 *
 * The BOM is deliberately absent: it is a read fact re-submitted verbatim rather than
 * a choice ({@link EditFacts}.bom), so it has no state this predicate could disagree
 * with.
 *
 * Two consumers need the answer, which is why it is a function rather than an inline
 * condition. The Save gate must not grey out a panel whose controls are set to
 * rewrite the file — a control that promises a change behind a disabled button reading
 * 「没有需要保存的修改」 would be the app contradicting itself ({@link editorSaveBlock}).
 * And {@link seedAfterSave} leaves the baseline at the submitted text, so after a
 * `remove` save the screen shows a break the disk does not have: this predicate is
 * what lets the panel keep saying what the next save will do without pretending the
 * text is unsaved.
 *
 * It is **not** a close-guard input. Closing discards text the user typed; a control
 * setting that was never applied is not work product, and prompting for it would train
 * the confirmation dialog into a reflex on files the user did not change
 * ({@link closeNeedsConfirm}).
 */
export function saveWouldChangeDisk(input: {
  /** `false` = no file yet, so the next save creates it whatever else it does. */
  exists: boolean;
  /** The terminator profile the facts were last seeded from. */
  eol: EolProfileDto;
  /** Whether the file, as last read or saved, ends with a break. */
  finalNewlineFlag: boolean;
  facts: EditFacts;
}): boolean {
  if (!input.exists) return true;
  if (terminatorRewrites(input.facts.terminator, input.eol)) return true;
  return trailingBreakChangesDisk(input.finalNewlineFlag, input.facts.finalNewline);
}

/**
 * Reseed the submission facts from a save answer, given the text on screen.
 *
 * `Saved` reports the facts of the bytes actually written rather than echoing the
 * request, so an explicitly submitted normalization reseeds the panel to what the
 * file now *is* (save CRLF into an LF file and the endings chip and the policy both
 * move), and a `preserve` save keeps the file's own profile. The trailing-break
 * control moves to the concrete value just written, which is the state the file now
 * has and therefore the state a following save starts from.
 *
 * The baseline is the **submitted text**, not the bytes that ended up on disk — the
 * one deliberate asymmetry, and it is what keeps the dirtiness question honest. A
 * `remove` save strips a break the textarea still shows, and a baseline cut the same
 * way would leave the panel reporting unsaved changes the instant a save whose entire
 * job was to drop that break succeeded: the user would be told their own successful
 * save did not happen. The missing break is not pending text, it is the trailing-break
 * control's own state, which travels on every later save and keeps producing the same
 * bytes — and the control is the surface that can say so, which is why
 * {@link saveWouldChangeDisk} exists for the panel that must warn.
 */
export function seedAfterSave(
  saved: Extract<WorktreeFileSaveDto, { type: 'saved' }>,
  submitted: string,
  facts: EditFacts,
): { facts: EditFacts; baseline: string } {
  return {
    facts: {
      terminator: terminatorForEol(saved.eol),
      finalNewline: finalNewlineControl(saved.finalNewline),
      bom: facts.bom,
      eol: saved.eol,
    },
    // Already textarea-shaped: it came out of the textarea, so its breaks are LF, and
    // the dirty check stays a comparison of two values in the shape the widget holds.
    baseline: submitted,
  };
}

/**
 * Drop one trailing CRLF, LF or CR — one break, never a run of them.
 *
 * Mirrors `domain::editable::trim_trailing_break`, the `FinalNewline::Remove`
 * branch of `assemble`. Blank lines before the break are content the user can see
 * and did not ask to delete, so a loop here would put the local baseline out of
 * agreement with the bytes on disk and mark clean text dirty.
 */
export function stripOneTrailingBreak(text: string): string {
  if (text.endsWith('\r\n')) return text.slice(0, -2);
  if (text.endsWith('\n') || text.endsWith('\r')) return text.slice(0, -1);
  return text;
}

/**
 * The document the inline editor is holding, in exactly one shape.
 *
 * The read DTO is a two-arm tagged union, and the `refuse` arm has no body, no
 * baseline and no token — so every downstream helper would otherwise re-check the
 * tag. Requiring `ready` before this object can exist moves the check to the one
 * place that switches on the tag ({@link documentOf}) and makes "a panel holding an
 * unread file" unrepresentable, which is the same reason the Rust enum is not one
 * flat optional-field struct.
 */
export interface EditDocument {
  /** Engine-canonical path; what a save addresses, never a local spelling. */
  path: string;
  /** `false` = no file yet, so an unchanged save creates it (not the same as an empty body). */
  exists: boolean;
  /** The body as read: the raw read answer, so the terminator story stays recoverable. */
  body: string;
  /**
   * Text as a textarea holds it — the read body with breaks normalized the browser
   * normalizes them ({@link readBaseline}). What the editor shows and the dirty
   * check compares against.
   */
  baseline: string;
  /** Whether the file ends with a break: seeds the chip, not the control. */
  finalNewlineFlag: boolean;
  /** The engine's line count for these bytes, for the facts row. */
  lineCount: number;
  /** Staleness token; `null` exactly when the file is absent (create-on-save). */
  token: string | null;
  /**
   * Bytes on disk as the engine reported them (`Saved.writtenBytes`), or null when
   * none is known — an absent file has no size, and a freshly read file's size is
   * derived locally from `body` plus {@link bytesPerBom}. Kept separate from that
   * derivation because the two answer different questions: this is the last number
   * the engine itself measured.
   */
  diskBytes: number | null;
  facts: EditFacts;
}

/**
 * A read answer as an {@link EditDocument}, or null when the engine refused.
 *
 * The refusal is not carried here: it belongs to the panel's error state, where
 * {@link refusalCopy} turns it into a sentence with a next step, because a refusal
 * leaves nothing to edit. Returning null instead of throwing keeps the caller's
 * "no document, and here is why separately" shape — the same split
 * `IgnoreFileDialog` uses with its `loaded`/`error` pair.
 */
export function documentOf(read: WorktreeFileReadDto): EditDocument | null {
  if (read.type !== 'ready') return null;
  return {
    path: read.path,
    exists: read.exists,
    body: read.body,
    baseline: readBaseline(read),
    finalNewlineFlag: read.finalNewline,
    lineCount: read.lineCount,
    token: read.token,
    // An absent file has no size to report; an existing one's size is its BOM plus
    // the UTF-8 of the body the read handed over, which is byte-exactly what was
    // measured (`classify` proves the bytes are UTF-8 before `body` exists).
    diskBytes: read.exists ? utf8Length(read.body) + (read.bom ? bytesPerBom() : 0) : null,
    facts: readFacts(read),
  };
}

/**
 * Reseed a document from a save answer, given the text on screen.
 *
 * {@link seedAfterSave} answers the facts and the baseline; this adds the one fact
 * only the engine knows — the size now on disk — so the facts row and the live size
 * guard both speak of the written bytes rather than of a local estimate.
 */
export function documentAfterSave(
  previous: EditDocument,
  saved: Extract<WorktreeFileSaveDto, { type: 'saved' }>,
  submitted: string,
): EditDocument {
  const seeded = seedAfterSave(saved, submitted, previous.facts);
  return {
    ...previous,
    path: saved.path,
    exists: true,
    baseline: seeded.baseline,
    finalNewlineFlag: saved.finalNewline,
    lineCount: saved.lineCount,
    token: saved.token,
    diskBytes: saved.writtenBytes,
    facts: seeded.facts,
  };
}

/**
 * UTF-8 size of a string, in the bytes a save would write *before* terminator
 * normalization.
 * The boundaries are the UTF-8 encoding ranges, not tuned numbers: U+007F and below
 * is one byte, U+07FF and below two, U+FFFF and below three, and anything above
 * (a supplementary character, held as a surrogate pair in UTF-16) four. The scan
 * therefore reads **code points**, via `codePointAt`: `charCodeAt` yields UTF-16 code
 * units, which top out at U+FFFF, so a unit-based scan prices every astral character
 * as two 3-byte sequences — six bytes for a character the file stores in four. An
 * emoji, a CJK extension-B ideograph or an uncommon math glyph is ordinary content in
 * a source file or a commit-authored document, so the over-report is not a rounding
 * detail; it grows to +50% on a note whose whole job is to be the number the user
 * trusts next to the engine's own size.
 *
 * A lone surrogate (an unpaired half, which cannot survive the JSON boundary intact)
 * counts as the three bytes its own code unit falls in. If one ever did arrive, the
 * engine refuses the body as not-UTF-8 before any size talk, so this value only ever
 * decorates a refusal that is already on screen — and over-reporting stays the safe
 * direction for a size note.
 *
 * This is an *estimate of the submitted text*, never a gate: the number that decides
 * whether a file can be opened is the engine's `LARGE_FILE_BYTES`, compared against
 * the assembled bytes in `session.rs`, and it reaches this side inside the `too_large`
 * refusal. Showing the estimate next to the file's own size is what makes an oversized
 * paste legible before a save is refused.
 */
export function utf8Length(text: string): number {
  let bytes = 0;
  // `for...of` over a string iterates code points (and skips the low surrogate of
  // each pair) for exactly the reason this function needs one code point per
  // character; `for` with `codePointAt` + a conditional skip would be the same scan
  // written longer.
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    if (code <= 0x7f) bytes += 1;
    else if (code <= 0x7ff) bytes += 2;
    else if (code <= 0xffff) bytes += 3;
    else bytes += 4;
  }
  return bytes;
}

/** CR and CRLF as LF — the normalization the textarea performs on assignment. */
export function normalizeBreaks(text: string): string {
  return text.replace(/\r\n?/g, '\n');
}

/**
 * The BOM as a single character, which is what a textarea cannot carry honestly.
 *
 * U+FEFF is the code point; the engine's `domain::editable::UTF8_BOM`
 * (`[0xEF, 0xBB, 0xBF]`, public) is its UTF-8 encoding. Spelled as an escape rather
 * than the literal character because an invisible character in source is the kind of
 * thing a later reader deletes by accident.
 */
export const BOM_CHAR = '﻿';

/**
 * The BOM's width in bytes, derived rather than declared.
 *
 * {@link utf8Length} already encodes the UTF-8 width boundaries, so asking it the
 * width of {@link BOM_CHAR} yields the same fact the engine's three-byte prefix
 * encodes, with no literal `3` free to disagree with the encoder. The size figures
 * ({@link documentOf}, {@link factChips}) need the width because the engine measures
 * the assembled bytes, BOM included, while a textarea can only hold the text after
 * it.
 */
export function bytesPerBom(): number {
  return utf8Length(BOM_CHAR);
}

/**
 * One leading BOM character, removed — the rule that keeps the mark out of the text.
 *
 * The BOM is a *read fact* (`WorktreeFileReadDto.Ready.bom`) that the save submits
 * back unchanged, so a copy of it inside the text would be written twice: the engine
 * prepends its own three bytes and then writes the text that starts with U+FEFF. That
 * is not a hypothetical — a paste out of a Windows editor or a `git show` capture
 * brings the mark along, and a textarea displays U+FEFF as nothing at all, so the
 * user cannot see the character they would have to hunt down to fix it.
 *
 * The rule therefore applies to the front of the text and nowhere else: a mid-text
 * U+FEFF is the zero-width no-break space, real content someone typed on purpose, and
 * deleting it would destroy data the panel was asked to keep. It guards the two places
 * the mark could actually reach the file — the text handed to the dirty check
 * ({@link textareaEquivalent}) and the body a save submits ({@link submittedBody}) —
 * so the panel's model is one sentence: *the mark is not text, it is a read fact*.
 */
export function stripLeadingBom(text: string): string {
  return text.startsWith(BOM_CHAR) ? text.slice(BOM_CHAR.length) : text;
}

/**
 * Whether the text on screen still says what the loaded body said.
 *
 * **Measured** in the Chromium build this app ships (the WebView2 runtime Tauri v2
 * embeds): a `<textarea>`'s value cannot hold CR or CRLF — both the IDL attribute
 * and the prototype setter React assigns through normalize them to LF — while
 * U+2028, U+2029, the BOM character U+FEFF and NUL pass through untouched. So the
 * CRLF file the read lane handed over already differs from what the textarea shows
 * before the user types anything, and comparing the two raw would open every
 * Windows file marked dirty.
 *
 * The fix normalizes the *loaded* side rather than picking a winner, which keeps
 * one honest consequence: an edit that changes only line breaks is not dirty text,
 * because line breaks are not what the textarea carries — they are what the
 * terminator control expresses, and that control's own state is the surface that
 * can say 「this save will rewrite the endings」. NUL and the line/paragraph
 * separators stay in the comparison because the browser preserves them, so a real
 * edit of them is still reported.
 *
 * The pasted-BOM case is handled here too rather than by rewriting the widget's
 * value: `stripLeadingBom` applies to the *typed* side only, so pasting the mark is
 * an edit (one the user could see once they moved the caret to the first column and
 * pressed Backspace) and the save drops it —
 * {@link submittedBody} explains why the text must not carry it. Muting the
 * character instead would mean the panel displayed something it never wrote.
 */
export function textareaEquivalent(loaded: string, text: string): boolean {
  return normalizeBreaks(loaded) === stripLeadingBom(text);
}

/**
 * The baseline the dirty check compares against, derived from a read answer.
 *
 * Breaks normalized, because the textarea cannot hold the others
 * ({@link textareaEquivalent}) — so the value handed to the widget and the value the
 * dirty check reasons about are the same string. The BOM is not stripped here: the
 * read lane already removed it from `body` (`EditableText::classify` peels the byte
 * prefix before the `body` exists) and reports it as its own fact, which is what the
 * save submits back.
 */
export function readBaseline(read: Extract<WorktreeFileReadDto, { type: 'ready' }>): string {
  return normalizeBreaks(read.body);
}

/**
 * The body a save submits: the editor's text with a leading BOM character removed.
 *
 * The mark is not text, it is a read fact the save re-attaches, so a copy inside the
 * text would be written twice — the engine prepends its three bytes and then writes a
 * body that starts with U+FEFF. That is not hypothetical: a paste out of a Windows
 * editor or a `git show` capture brings the mark along, and a textarea displays U+FEFF
 * as nothing at all, so the character the user would have to hunt down is invisible.
 *
 * Front of the text only: a mid-text U+FEFF is the zero-width no-break space, content
 * someone typed on purpose, and deleting it would destroy data the panel was asked to
 * keep. The dirty check applies the same rule ({@link textareaEquivalent}), so
 * stripping can never manufacture an "unsaved changes" note on its own.
 */
export function submittedBody(text: string): string {
  return stripLeadingBom(text);
}

/** The submission facts a read answer implies. */
export function readFacts(read: Extract<WorktreeFileReadDto, { type: 'ready' }>): EditFacts {
  return {
    terminator: read.policy,
    // The file's own flag seeds the *chip*, not the control: see
    // {@link FINAL_NEWLINE_KEEP} for why the control starts at「保持原样」even for a
    // file that does end with a break.
    finalNewline: FINAL_NEWLINE_KEEP,
    bom: read.bom,
    eol: read.eol,
  };
}

/**
 * What the panel can do about a refusal, decided by the refusal's own subject.
 *
 * - `external`: the reason is a property of the file that an external tool either
 *   handles or makes moot (not text, not UTF-8, over the inline budget, CR-only
 *   breaks, not a regular file). DESIGN.md 2.3's 「不支持则回退外部编辑器」 is this
 *   arm and nothing else. Note what it opens: the tool lane takes the **path**, so
 *   the panel must not offer it while unsaved text is at stake ({@link refusalActions}).
 * - `reload`: the file moved on disk. The edit may well be the better version, so
 *   the step is a reload the user confirms, never an automatic one.
 * - `terminator`: the submission rather than the file is the problem, so the fix is
 *   the control already in the panel.
 * - `retry`: nothing in the panel fixes it; the text stays and the sentence is the
 *   report.
 */
export type RefusalStep = 'external' | 'reload' | 'terminator' | 'retry';

/** Copy plus next step for one refusal. */
export interface RefusalCopy {
  messageKey: string;
  /** Copy key naming the next step, or null when the sentence is the whole answer. */
  stepKey: string | null;
  step: RefusalStep;
  /** Interpolations for the message; only `too_large` needs any. */
  options: Record<string, string> | null;
}

/**
 * Resolve a refusal into copy with its next step attached.
 *
 * The `switch` is a `switch`, not a `` `inlineEdit.refuse.${reason.type}` ``
 * template, for the reason spelled out on `EolGuardDialog`'s `profileKey`: a
 * template resolves at runtime but is invisible to `scripts/check-i18n.mjs`, so an
 * arm the engine adds later would fail at the user's eyes instead of at the build.
 *
 * The keys are this panel's own rather than the engine catalogue's `edit.refuse.*`,
 * and not only because the leaf spellings differ (`not_text` on the wire versus
 * `binary` in the catalogue): the engine's sentences describe *why a read refused*,
 * while the panel owes the user *what it will do about it* — which is why each arm
 * pairs a sentence with a step. The engine copy still renders where a raw
 * `ApiError` from the write lane arrives instead of a refusal DTO
 * ({@link saveFaultStep}).
 *
 * `too_large` is the one refusal carrying numbers, and they come from the answer:
 * re-declaring the inline budget in TypeScript would create a second source of
 * truth for the engine's `LARGE_FILE_BYTES`.
 *
 * The switch is exhaustive over the eight arms the wire contract actually carries
 * (`EditRefuseDto` in `api/types.ts`), and it is worth naming what is deliberately
 * **not** among them, because row ⑨'s 「不支持则回退外部编辑器」 is otherwise easy to
 * over-read. Three editing contexts have no refusal arm and therefore no notice here:
 * an unmerged path (the 3-way tool at 2.9.2 is the answer there), a submodule's own
 * working tree, and a path a clean/smudge filter rewrites at checkout
 * (`core/src/domain/eol.rs`, `core/src/domain/filters.rs`). This panel cannot see any
 * of the three — the read lane answers with bytes or with one of the eight refusals —
 * so inventing refusal names for them would be copy for a state nothing can report.
 * The fallback those cases need is the same one the diff surface always offered: the
 * external editor (row ⧉), which the tool lane resolves and reports on its own terms.
 * Row ⑨ must not be read as 「inline editing made the tool lane obsolete」.
 */
export function refusalCopy(reason: EditRefuseDto): RefusalCopy {
  switch (reason.type) {
    case 'not_text':
      return {
        messageKey: 'inlineEdit.refuseNotText',
        stepKey: 'inlineEdit.stepExternal',
        step: 'external',
        options: null,
      };
    case 'not_utf8':
      return {
        messageKey: 'inlineEdit.refuseNotUtf8',
        stepKey: 'inlineEdit.stepExternal',
        step: 'external',
        options: null,
      };
    case 'too_large':
      return {
        messageKey: 'inlineEdit.refuseTooLarge',
        stepKey: 'inlineEdit.stepExternal',
        step: 'external',
        // Both numbers: the honest sentence names the size it found *and* the
        // budget it checked, and `formatSize` keeps them in the unit the binary and
        // oversized-diff notices already use.
        options: {
          bytes: formatSize(reason.bytes) ?? String(reason.bytes),
          maxBytes: formatSize(reason.maxBytes) ?? String(reason.maxBytes),
        },
      };
    case 'lone_cr':
      return {
        messageKey: 'inlineEdit.refuseLoneCr',
        stepKey: 'inlineEdit.stepExternal',
        step: 'external',
        options: null,
      };
    case 'not_file':
      // A directory or a symlink is not something 「open this file in the editor」
      // answers either, but the tool lane resolves the path itself and reports its
      // own, more specific failure — a better report than this panel can write.
      return {
        messageKey: 'inlineEdit.refuseNotFile',
        stepKey: 'inlineEdit.stepExternal',
        step: 'external',
        options: null,
      };
    case 'stale':
      return {
        messageKey: 'inlineEdit.refuseStale',
        stepKey: 'inlineEdit.stepReload',
        step: 'reload',
        options: null,
      };
    case 'lone_break':
      return {
        // The refusal is about the submission, and the fix is the terminator
        // control two rows below the notice — the engine's own sentence ends by
        // naming it, so the panel points at it rather than describing it.
        messageKey: 'inlineEdit.refuseLoneBreak',
        stepKey: 'inlineEdit.stepTerminator',
        step: 'terminator',
        options: null,
      };
    case 'nothing_to_write':
      return {
        // Empty text plus「add a trailing break」is a contradiction. The control is
        // not at fault (the user may want the break and a non-empty body), so the
        // sentence stands alone instead of pointing at a control that would not
        // resolve the request.
        messageKey: 'inlineEdit.refuseNothingToWrite',
        stepKey: null,
        step: 'retry',
        options: null,
      };
  }
}

/**
 * Whether a refusal's external-editor step may actually be offered right now.
 *
 * The tool lane opens the **file**, so offering it while the editor holds unsaved
 * text would be an offer to discard that text without saying so. The panel therefore
 * gates the button on the same fact the close guard uses: nothing to lose, or the
 * user has already been asked.
 */
export function refusalActions(copy: RefusalCopy, dirty: boolean): { external: boolean; reload: boolean } {
  return {
    external: copy.step === 'external' && !dirty,
    reload: copy.step === 'reload',
  };
}

/**
 * Next step for an engine fault note that is not a refusal DTO (the write lane's
 * `ApiError` path, where the message key comes from `lib/repoOps.messageKeyOf`).
 *
 * The engine catalogue's `edit.save.*` sentences are the right words — they describe
 * an outcome rather than something the user did — so only the step is decided here.
 * Staleness is the one with a next step; the rest are reports.
 */
export function saveFaultStep(messageKey: string): RefusalStep {
  return messageKey === 'edit.save.stale' || messageKey === 'edit.refuse.stale' ? 'reload' : 'retry';
}

/** One fact row: the label, and the value either as words (a key) or as text. */
export interface FactChip {
  labelKey: string;
  /** Copy key holding the value, when the value is a word the locales own. */
  valueKey: string | null;
  /** Literal value (a count, a size), used exactly when `valueKey` is null. */
  value: string | null;
}

/** Resolve one fact chip against a translator. One place decides which half wins. */
export function factChipText(chip: FactChip, translate: (key: string) => string): string {
  return chip.valueKey !== null ? translate(chip.valueKey) : (chip.value ?? '');
}

/**
 * The file facts a textarea structurally cannot show, in the order a reader checks
 * them: what ends the lines, how many lines there are, whether the file carries a
 * BOM, and what it weighs.
 *
 * The endings value reuses the engine catalogue's `eol.profile.*` copy — the same
 * one-word spellings the CRLF dialog uses for the same enum (`EolProfileDto` *is*
 * `WorktreeEol` on the wire), so two surfaces cannot disagree about what a file's
 * endings are called. `empty` reads as 「None / 无」, the truthful answer for a file
 * with no break at all (labelling it LF would claim an ending it does not have — the
 * reason that arm exists upstream).
 *
 * The line count is the engine's, never `text.split('\n').length`: `count_lines`
 * counts a break in the middle as a line and a trailing break as none, which is the
 * rule `git diff --numstat` agrees with. It describes the file as last read or
 * saved, so the label says 「as saved」 while the text is dirty — the number is the
 * engine's fact about disk, and presenting it as a fact about the textarea would
 * state something the panel has not measured.
 *
 * A BOM chip appears only for a file that has one, and a 「not created yet」 chip only
 * for the create-on-save case: an absent BOM is the ordinary case, so a row for it
 * would train the reader to scan past the row that matters.
 */
export function factChips(input: {
  eol: EolProfileDto;
  lineCount: number;
  bom: boolean;
  /** The file's size in bytes, or null when the engine reported none (absent file). */
  bytes: number | null;
  exists: boolean;
  dirty: boolean;
}): FactChip[] {
  const chips: FactChip[] = [
    { labelKey: 'inlineEdit.factEndings', valueKey: `eol.profile.${input.eol}`, value: null },
    {
      labelKey: input.dirty ? 'inlineEdit.factLinesSaved' : 'inlineEdit.factLines',
      valueKey: null,
      value: String(input.lineCount),
    },
  ];
  if (input.bom) chips.push({ labelKey: 'inlineEdit.factBom', valueKey: 'inlineEdit.factBomYes', value: null });
  const size = formatSize(input.bytes ?? undefined);
  // Same honesty rule as the line count: the number is the engine's measurement of
  // the file (or the byte-exact derivation from the body it handed over), so while
  // the text is being edited the label says which of the two it describes rather
  // than implying the panel has measured the pending write.
  if (size) {
    chips.push({ labelKey: input.dirty ? 'inlineEdit.factSizeSaved' : 'inlineEdit.factSize', valueKey: null, value: size });
  }
  if (!input.exists) {
    chips.push({ labelKey: 'inlineEdit.factState', valueKey: 'inlineEdit.factMissing', value: null });
  }
  return chips;
}

/** Everything the Save availability question reads, as data rather than as state. */
export interface SaveGateInput {
  /** A read answered `ready`, so a token and a baseline exist. */
  loaded: boolean;
  dirty: boolean;
  /**
   * The submission facts alone would write other bytes ({@link saveWouldChangeDisk}).
   * Required rather than defaulted: a gate that silently treats "not passed" as "no
   * effect" is how a panel ends up with an enabled-looking trailing-break control and a
   * greyed Save.
   */
  willChangeDisk: boolean;
  /** A read or a write is in flight. */
  busy: boolean;
  /** The panel is mounted and visible. */
  open: boolean;
  /** A repository is active — the dispatch would fail without one. */
  repo: boolean;
}

/**
 * Why Save is unavailable, or null when it is available.
 *
 * A predicate rather than a boolean because a commercial client should not leave a
 * disabled control mute: the toolbar ✎ button, the Save button and the Ctrl+S row
 * all answer the same question and can now say the same reason (product rule: a
 * control's state is only honest when its state is explained). `loaded` first, then
 * the "is there anything to write" question, then `busy` — the order is the order a
 * user can act on: first the file has to be readable, then there has to be something
 * to write, and finally nothing may be in flight.
 *
 * The 「nothing loaded」 case is not decoration: a failed read leaves the panel
 * without a staleness token, and writing over contents the panel could not show is
 * the one thing the engine's token gate exists to make impossible.
 *
 * 「Something to write」 is text **or** controls, which is what `willChangeDisk`
 * contributes. Dirty alone would be the wrong question: the line-ending and
 * last-line choices are not text, so a panel that says 「这会重写该文件每一行的行尾」 and
 * then refuses to save it on the grounds that nothing was typed would be the app
 * contradicting itself out loud.
 */
export function editorSaveBlock(input: SaveGateInput): string | null {
  if (!input.open || !input.repo) return 'inlineEdit.blockUnavailable';
  if (!input.loaded) return 'inlineEdit.blockNotLoaded';
  if (!input.dirty && !input.willChangeDisk) return 'inlineEdit.blockNothingChanged';
  if (input.busy) return 'inlineEdit.blockBusy';
  return null;
}

/** Whether Save is available — {@link editorSaveBlock} read as a boolean. */
export function editorCanSave(input: SaveGateInput): boolean {
  return editorSaveBlock(input) === null;
}

/**
 * Whether leaving this panel must be confirmed.
 *
 * Rides here rather than in the component because two surfaces ask it: the panel's
 * own close (Esc, the ✕, clicking the backdrop) and the app shell's tab-close and
 * `close-innermost` lanes, which today discard a diff tab without asking
 * (`App.tsx` `case 'close-innermost'`). Once a tab can hold unsaved text, an
 * unconfirmed close is a data-loss path, and the rule must have one home that both
 * the panel and the shell read.
 */
export function closeNeedsConfirm(dirty: boolean): boolean {
  return dirty;
}

/**
 * The success note after a write: what the engine says it saved.
 *
 * `writtenBytes` is carried by the answer because the BOM and the terminator policy
 * both change the count and a textarea cannot derive it, so the size the note quotes
 * is the size on disk rather than a local estimate — the difference is the whole
 * reason the field exists.
 */
export function savedNotice(
  saved: Extract<WorktreeFileSaveDto, { type: 'saved' }>,
  translate: (key: string, options?: Record<string, string>) => string,
): string {
  return translate('inlineEdit.saved', { size: formatSize(saved.writtenBytes) ?? String(saved.writtenBytes) });
}

/**
 * The save chord, read out of the shortcut table instead of spelled again.
 *
 * The tooltip must advertise the key the app actually binds — the rule `SHORTCUTS`
 * exists for, 「the dialog never advertises a dead key」. `formatCombo(combo, false)`
 * deliberately keeps the `Ctrl` spelling so `lib/platform.displayShortcut`, which
 * `IconButton` applies to every shortcut string, performs the macOS swap exactly
 * once instead of twice.
 *
 * Null when the row is absent, which makes an unadvertised chord possible rather
 * than a tooltip that lies about a key nothing listens for.
 */
export function saveFileShortcut(): string | null {
  const row = SHORTCUTS.find((binding) => binding.id === 'save-file');
  return row ? formatCombo(row.combo, false) : null;
}
