/**
 * Unit tests for the inline editor's policy module (DESIGN.md 2.3 row ⑨
 * 「✎ 编辑 | 在 diff 中内联编辑（不支持则回退外部编辑器）」).
 *
 * Every assertion below falsifies one way the app could put bytes on disk that
 * the user never read, or tell the user something about the file that is false:
 * - a dirty check that survives the textarea's silent CR/CRLF→LF rewrite would
 *   open every Windows file marked dirty, and a Save gate reading that flag would
 *   invite a "save" of text the panel itself claimed was unsaved; the inverse —
 *   a dirty check that forgives a real content edit — sends stale text back;
 * - a BOM reaching the submitted body would be written TWICE (the engine
 *   re-attaches its own three bytes), writing a mark the user never saw, since a
 *   textarea renders U+FEFF as nothing at all;
 * - a `seedAfterSave` baseline that disagrees with what was written makes the
 *   panel lie about dirtiness after every save — the highest-value class here,
 *   because it is invisible until a discard dialog asks about work already on disk;
 * - a terminator mapping or `terminatorRewrites` drift would let a whole-file
 *   line-ending rewrite happen without the warning sentence the module promises —
 *   including the subtle direction, where the *seeded* policy is honest but the
 *   「keep the file's own」 choice is not, because the body it keeps is a textarea's;
 * - a `stripOneTrailingBreak` that loops would put the local baseline out of
 *   agreement with disk and mark clean text dirty (or vice versa: eat blank lines
 *   the user can see);
 * - a Save gate answering the wrong question when two conditions are true at once
 *   explains a disabled button with a false reason — and a gate reading ONLY the text
 *   would disable Save on a panel whose controls are set to rewrite the file, which
 *   contradicts the warning sentence printed two rows above it;
 * - `utf8Length` is an estimate shown next to the engine's size, never a gate —
 *   these tests pin its boundaries against the platform encoder the product itself
 *   uses for UTF-8 and pin that NO UI-side size gate exists;
 * - an unmapped `EditRefuseDto` arm, a locale missing a refusal key, or a locale
 *   that drops a `{{bytes}}` placeholder fails at the user's eyes — the switch and
 *   the placeholder/options parity checks are the nets;
 * - the panel-level notices (`panelNotices`) fail the day a byte-level consequence can
 *   be set without a sentence, or the same consequence is announced twice in two
 *   strengths and the reader cannot tell which one applies.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  BOM_CHAR,
  bytesPerBom,
  closeNeedsConfirm,
  documentAfterSave,
  documentOf,
  editorCanSave,
  editorSaveBlock,
  factChipText,
  factChips,
  fileBreak,
  FINAL_NEWLINE_KEEP,
  finalNewlineControl,
  normalizeBreaks,
  panelNotices,
  readBaseline,
  readFacts,
  refusalActions,
  refusalCopy,
  saveFaultStep,
  savedNotice,
  saveFileShortcut,
  saveWouldChangeDisk,
  seedAfterSave,
  stripOneTrailingBreak,
  submittedBody,
  terminatorForEol,
  terminatorRewrites,
  textareaEquivalent,
  trailingBreakChangesDisk,
  trailingBreakNotice,
  utf8Length,
  writtenBreak,
  type EditFacts,
  type SaveGateInput,
} from '../inlineEdit';
import { formatSize } from '../diffLayout';
import type {
  EditRefuseDto,
  EditTerminatorDto,
  EolProfileDto,
  WorktreeFileReadDto,
  WorktreeFileSaveDto,
} from '../../api/types';
import { inlineEdit_en, inlineEdit_zh } from '../../i18n/locales/inlineEdit';
import { engineMessages } from '../../i18n/engineMessages';

type ReadyRead = Extract<WorktreeFileReadDto, { type: 'ready' }>;
type SavedAnswer = Extract<WorktreeFileSaveDto, { type: 'saved' }>;

/** A read answer spelled the way the engine spells a `ready` one. */
function readyRead(over: Partial<ReadyRead> = {}): ReadyRead {
  return {
    type: 'ready',
    path: 'src/App.tsx',
    exists: true,
    body: 'x\n',
    bom: false,
    eol: 'lf',
    finalNewline: true,
    lineCount: 1,
    policy: 'lf',
    token: 'tok-read',
    ...over,
  };
}

/** A save answer whose defaults match `readyRead` after one ordinary edit. */
function savedAnswer(over: Partial<SavedAnswer> = {}): SavedAnswer {
  return {
    type: 'saved',
    path: 'src/App.tsx',
    token: 'tok-saved',
    lineCount: 1,
    finalNewline: true,
    eol: 'lf',
    writtenBytes: 42,
    ...over,
  };
}

/** The four submission facts, as they stand right after a `readyRead` read. */
function factsFromRead(read: ReadyRead): EditFacts {
  return readFacts(read);
}

/** Resolve an `inlineEdit.*` key in BOTH locales; a missing or empty leaf fails. */
function leafBoth(messageKey: string): { en: string; zh: string } {
  assert.ok(messageKey.startsWith('inlineEdit.'), `key escapes the namespace: ${messageKey}`);
  const name = messageKey.slice('inlineEdit.'.length);
  const en = (inlineEdit_en as Record<string, string | undefined>)[name];
  const zh = (inlineEdit_zh as Record<string, string | undefined>)[name];
  // `assert.fail` returns `never`, so these checks narrow as well as report — the
  // point of the helper is that every caller gets a `string` back and the return
  // statement cannot quietly widen to `string | undefined`.
  if (typeof en !== 'string' || en.length === 0) assert.fail(`en lacks a non-empty ${messageKey}`);
  if (typeof zh !== 'string' || zh.length === 0) assert.fail(`zh lacks a non-empty ${messageKey}`);
  return { en, zh };
}

/** The submission facts, spelled directly, for the predicates that read only facts. */
function facts(over: Partial<EditFacts> = {}): EditFacts {
  return { terminator: 'lf', finalNewline: FINAL_NEWLINE_KEEP, bom: false, eol: 'lf', ...over };
}

/**
 * UTF-8 byte length from the platform encoder — the oracle for {@link utf8Length}.
 *
 * `TextEncoder` is the API the product itself uses to get UTF-8 bytes
 * (`lib/patch.ts`) and the one the shipped WebView2 runtime implements, so agreeing
 * with it is agreeing with the encoding the app actually produces. `Buffer.byteLength`
 * would be a Node-internal second opinion instead, and the project deliberately has no
 * @types/node for the tests to type it against.
 */
function utf8Bytes(text: string): number {
  return new TextEncoder().encode(text).length;
}

/* ---------------------------------------------------------------------------
 * 1 — the two controls, and the EOL profile behind them
 * ------------------------------------------------------------------------- */

test('terminatorForEol mirrors the engine: LF and empty take LF, CRLF keeps CRLF, mixed takes preserve', () => {
  // `empty` mirrors Lf rather than a no-op because the answer must stay correct if
  // the user types a multi-line body into a file that has no break yet.
  assert.equal(terminatorForEol('lf'), 'lf');
  assert.equal(terminatorForEol('empty'), 'lf');
  assert.equal(terminatorForEol('crlf'), 'crlf');
  // A mixed file has no convention to adopt; normalizing would rewrite lines the
  // user did not touch, so preserve is the only honest seed.
  assert.equal(terminatorForEol('mixed'), 'preserve');
});

test('terminatorForEol maps lone_cr to preserve to stay total, though a ready answer can never carry it', () => {
  // The engine refuses a lone-CR file on READ (the `lone_cr` refusal arm), so this
  // arm is unreachable from a live panel — the code comment says it exists to keep
  // the switch total rather than to make a product choice. Asserted so the
  // totality is pinned, and so making the arm throw later is a conscious change.
  assert.equal(terminatorForEol('lone_cr'), 'preserve');
});

test('finalNewlineControl maps the engine flag to the two concrete values; the initial state is keep', () => {
  assert.equal(finalNewlineControl(true), 'add');
  assert.equal(finalNewlineControl(false), 'remove');
  // The constant is the honest opening state: the panel has not been asked to
  // touch the trailing byte, so it never starts on a concrete add/remove.
  assert.equal(FINAL_NEWLINE_KEEP, 'preserve');
  // The distinction the seed depends on: `preserve` is a third arm of the wire type,
  // so「按输入保留」 can mean "submit no opinion" instead of "restore the file's old
  // trailing byte". If someone collapsed it onto `finalNewlineControl(true)`, a user
  // who deleted the last Return would have that keystroke eaten by the control —
  // `domain::editable::FinalNewline::Preserve` is documented against exactly that.
  assert.notEqual(FINAL_NEWLINE_KEEP, finalNewlineControl(true), 'keep is not "add", and the difference is load-bearing');
});

test('readFacts echoes the read lane, seeds the control at keep, and carries the BOM as a read fact', () => {
  // `policy` is echoed, NOT re-derived from `eol` — one source of truth. A fixture
  // where the two disagree is the only way to see which one the code reads.
  const facts = readFacts(readyRead({ eol: 'crlf', policy: 'preserve', bom: true }));
  assert.equal(facts.terminator, 'preserve', 'the read DTO carries policy');
  assert.equal(facts.eol, 'crlf');
  assert.equal(facts.bom, true);
  // The file's own trailing-break flag seeds the CHIP (on the document), never the
  // control: the control starts at keep even though finalNewline was true.
  assert.equal(facts.finalNewline, FINAL_NEWLINE_KEEP);
});

/* ---------------------------------------------------------------------------
 * 2 — the rewrite warning: what a save emits versus what the file holds
 * ------------------------------------------------------------------------- */

test('writtenBreak reports the bytes a textarea-backed save emits, including for「keep the file’s own」', () => {
  // The premise the whole warning rests on: a textarea's value cannot hold CR, so a
  // *preserved* body is LF. Get this wrong and every assertion below is a lie about
  // the engine, because `assemble` copies preserved break bytes verbatim.
  assert.equal(writtenBreak('lf'), 'lf');
  assert.equal(writtenBreak('crlf'), 'crlf');
  assert.equal(writtenBreak('preserve'), 'lf', 'preserve keeps the widget’s bytes, and the widget only has LF');
});

test('fileBreak names a convention only for the profiles that have one', () => {
  assert.equal(fileBreak('lf'), 'lf');
  assert.equal(fileBreak('crlf'), 'crlf');
  // Reachable-but-conventionless profiles are answered by `terminatorRewrites`' own
  // arms, so these values are never consulted; they are pinned so a refactor that
  // routes them through a difference-of-shapes fails here instead of quietly
  // reporting "nothing to rewrite" for a mixed file.
  assert.equal(fileBreak('mixed'), 'lf');
  assert.equal(fileBreak('empty'), 'lf');
  assert.equal(fileBreak('lone_cr'), 'lf');
});

test('terminatorRewrites is true when an explicit choice names the other convention', () => {
  assert.equal(terminatorRewrites('lf', 'lf'), false);
  assert.equal(terminatorRewrites('crlf', 'crlf'), false);
  assert.equal(terminatorRewrites('crlf', 'lf'), true);
  assert.equal(terminatorRewrites('lf', 'crlf'), true);
});

test('preserve on a CRLF file rewrites every line, because what it preserves is the textarea’s LF', () => {
  // THE non-obvious arm, and the one that nearly shipped silently: the label says
  //「保持文件原有行尾」, the policy genuinely means "write the submitted bytes", and the
  // submitted bytes came out of a widget that cannot hold CRLF. Without this warning a
  // careful user would convert the file while choosing the setting meant to protect it.
  assert.equal(terminatorRewrites('preserve', 'crlf'), true);
  // On an LF file the same choice is inert, which is what keeps the sentence from
  // firing on every panel: the warning must be a signal, not decoration.
  assert.equal(terminatorRewrites('preserve', 'lf'), false);
});

test('a mixed file is always a rewrite, and an empty file never is', () => {
  // Mixed is REACHABLE: unlike `lone_cr`, `EditableText::classify` accepts a mixed
  // body, and the seeded policy for it is `preserve` — which converts the CRLF half
  // (previous test). So no choice can leave it alone, whatever the user picks.
  for (const choice of ['lf', 'crlf', 'preserve'] satisfies EditTerminatorDto[]) {
    assert.equal(terminatorRewrites(choice, 'mixed'), true, choice);
  }
  // An empty body under any policy, in either direction: a file with no break has no
  // break bytes to rewrite, and a warning that fires on an inert choice is a warning
  // the user learns to click through.
  for (const choice of ['lf', 'crlf', 'preserve'] satisfies EditTerminatorDto[]) {
    assert.equal(terminatorRewrites(choice, 'empty'), false, choice);
  }
  // CR-only is refused on read, so this arm keeps the fact true rather than the
  // panel quiet: a CR-only file cannot be preserved by a textarea either.
  for (const choice of ['lf', 'crlf', 'preserve'] satisfies EditTerminatorDto[]) {
    assert.equal(terminatorRewrites(choice, 'lone_cr'), true, choice);
  }
});

test('the seeded policy for each reachable profile is the one that does not rewrite it', () => {
  // The cross-check between the seed and the warning: opening a file must never show
  // the warning by default. `mixed` is the documented exception — it has no safe
  // default, which is why the panel gets its own sentence for it (`panelNotices`).
  for (const profile of ['empty', 'lf', 'crlf'] satisfies EolProfileDto[]) {
    assert.equal(
      terminatorRewrites(terminatorForEol(profile), profile),
      false,
      `${profile} would open already warning`,
    );
  }
});

/* ---------------------------------------------------------------------------
 * 2b — the trailing-break control, and the byte it moves
 * ------------------------------------------------------------------------- */

test('trailingBreakChangesDisk reads each arm out of assemble rather than out of the label', () => {
  // `Add` appends only when the text does not already end with a break, so on a file
  // that ends with one it is a no-op — the opposite of what the word suggests.
  assert.equal(trailingBreakChangesDisk(false, 'add'), true, 'a file with no final break gains one');
  assert.equal(trailingBreakChangesDisk(true, 'add'), false, 'add is inert when the break is already there');
  assert.equal(trailingBreakChangesDisk(true, 'remove'), true);
  assert.equal(trailingBreakChangesDisk(false, 'remove'), false, 'nothing to trim');
  // `preserve` writes the text's own ending, and the text starts as the normalized
  // read body — whose ending IS the flag the read reported (both come from the same
  // bytes in `EditableText::classify`). So an unedited body preserves the file.
  assert.equal(trailingBreakChangesDisk(true, 'preserve'), false);
  assert.equal(trailingBreakChangesDisk(false, 'preserve'), false);
});

test('trailingBreakNotice names the direction, because a one-byte change is invisible in the diff', () => {
  assert.equal(trailingBreakNotice(true, 'add'), null, 'nothing happens, so nothing is said');
  assert.equal(trailingBreakNotice(false, 'preserve'), null);
  const add = leafBoth(trailingBreakNotice(false, 'add')!);
  const remove = leafBoth(trailingBreakNotice(true, 'remove')!);
  // Both directions must be stated, not just "the ending changes": the reader has to
  // be able to check the sentence against the file afterwards.
  assert.ok(add.en !== remove.en, 'two different consequences cannot share one sentence');
  assert.notEqual(add.en, add.zh);
  assert.notEqual(remove.en, remove.zh);
});

/* ---------------------------------------------------------------------------
 * 2c — saveWouldChangeDisk: the question the Save gate asks beside `dirty`
 * ------------------------------------------------------------------------- */

test('saveWouldChangeDisk is true for a file the next save creates', () => {
  // Create-on-save: an untouched body over an absent file still produces a file.
  assert.equal(saveWouldChangeDisk({ exists: false, eol: 'empty', finalNewlineFlag: false, facts: facts() }), true);
});

test('saveWouldChangeDisk follows the controls when the text says nothing', () => {
  const clean = { exists: true, eol: 'lf' as EolProfileDto, finalNewlineFlag: true };
  assert.equal(saveWouldChangeDisk({ ...clean, facts: facts() }), false, 'the default state writes nothing new');
  assert.equal(
    saveWouldChangeDisk({ ...clean, facts: facts({ terminator: 'crlf' }) }),
    true,
    'a named convention the file lacks is a whole-file rewrite',
  );
  assert.equal(
    saveWouldChangeDisk({ ...clean, facts: facts({ finalNewline: 'remove' }) }),
    true,
    'the last-line control moves one byte the user cannot see in the diff text',
  );
  assert.equal(
    saveWouldChangeDisk({ ...clean, finalNewlineFlag: false, facts: facts({ finalNewline: 'add' }) }),
    true,
    'the other direction of the same control',
  );
});

test('the BOM is not a reason: it is a read fact re-submitted verbatim, never a choice', () => {
  // Pinned so nobody "fixes" this by adding a BOM term. A panel cannot change the
  // mark (lib/inlineEdit.EditFacts.bom), so agreeing with disk is the only state it
  // can be in — counting it would make every BOM file open already pending a write.
  assert.equal(
    saveWouldChangeDisk({ exists: true, eol: 'lf', finalNewlineFlag: true, facts: facts({ bom: true }) }),
    false,
  );
});

/* ---------------------------------------------------------------------------
 * 2d — panelNotices: the set of sentences above the controls
 * ------------------------------------------------------------------------- */

test('an ordinary file in its default state gets no sentence at all', () => {
  // The empty array is the important case: a panel that warns about nothing looks
  // broken, and a panel that warns about everything trains the reader to skip the
  // one sentence that is true.
  assert.deepEqual(panelNotices({ eol: 'lf', finalNewlineFlag: true, facts: facts() }), []);
  assert.deepEqual(panelNotices({ eol: 'lf', finalNewlineFlag: false, facts: facts() }), []);
});

test('a mixed file says the file-level sentence and not the generic one', () => {
  // The dedup the function exists for. `terminatorRewrites('preserve','mixed')` is
  // true, so a naive call site would print 「这会重写该文件每一行的行尾」 underneath a
  // sentence that already says every line ending is rewritten — two warnings in two
  // strengths, and the reader cannot tell which one applies.
  const keys = panelNotices({ eol: 'mixed', finalNewlineFlag: true, facts: facts({ terminator: 'preserve' }) });
  assert.deepEqual(keys, ['inlineEdit.noticeMixed']);
  assert.equal(
    terminatorRewrites('preserve', 'mixed'),
    true,
    'the generic predicate really is true here — the suppression is deliberate, not a shared shortcut',
  );
  leafBoth(keys[0]!);
});

test('a named convention the file lacks gets the generic sentence, without the mixed wording', () => {
  const keys = panelNotices({ eol: 'crlf', finalNewlineFlag: true, facts: facts({ terminator: 'lf' }) });
  assert.deepEqual(keys, ['inlineEdit.terminatorRewrites']);
  leafBoth(keys[0]!);
});

test('the last-line sentence is appended after the line-ending one — cause before consequence', () => {
  // Both controls set at once is the state where order matters, and the order is the
  // top-to-bottom order of the two controls the sentences describe.
  const keys = panelNotices({
    eol: 'crlf',
    finalNewlineFlag: true,
    facts: facts({ terminator: 'lf', finalNewline: 'remove' }),
  });
  assert.deepEqual(keys, ['inlineEdit.terminatorRewrites', 'inlineEdit.finalNewlineNoticeRemove']);
  // A mixed file keeps the same shape, with its own stronger first sentence.
  assert.deepEqual(
    panelNotices({ eol: 'mixed', finalNewlineFlag: false, facts: facts({ finalNewline: 'add' }) }),
    ['inlineEdit.noticeMixed', 'inlineEdit.finalNewlineNoticeAdd'],
  );
});

test('an empty file is never a line-ending rewrite, but its last line still is', () => {
  // `empty` is reachable (a file with no break at all) and is the one profile where
  // naming a convention changes nothing yet — the file has no lines to rewrite. The
  // trailing-break control still moves its one byte.
  assert.deepEqual(panelNotices({ eol: 'empty', finalNewlineFlag: false, facts: facts({ terminator: 'crlf' }) }), []);
  assert.deepEqual(panelNotices({ eol: 'empty', finalNewlineFlag: false, facts: facts({ finalNewline: 'add' }) }), [
    'inlineEdit.finalNewlineNoticeAdd',
  ]);
});

test('every key panelNotices can emit resolves in both locales, once and only once', () => {
  // A sweep rather than a list: the three states below are chosen to cover each of the
  // four sentences and both mutually exclusive first slots, and the checks are
  // structural (no duplicates, mixed never shares a panel with the generic sentence) so
  // a future fifth sentence is caught by the locale half even if nobody adds a case.
  const states: Array<{ eol: EolProfileDto; finalNewlineFlag: boolean; facts: EditFacts }> = [
    { eol: 'mixed', finalNewlineFlag: true, facts: facts({ terminator: 'preserve', finalNewline: 'remove' }) },
    { eol: 'crlf', finalNewlineFlag: false, facts: facts({ terminator: 'lf', finalNewline: 'add' }) },
    { eol: 'lf', finalNewlineFlag: false, facts: facts({ terminator: 'crlf', finalNewline: 'add' }) },
  ];
  const seen = new Set<string>();
  for (const state of states) {
    const keys = panelNotices(state);
    assert.ok(keys.length > 0, 'every state here sets at least one consequence');
    assert.equal(new Set(keys).size, keys.length, 'one consequence cannot be announced twice: ' + keys.join(','));
    assert.ok(
      !(keys.includes('inlineEdit.noticeMixed') && keys.includes('inlineEdit.terminatorRewrites')),
      'the file-level and generic rewrite sentences are mutually exclusive: ' + keys.join(','),
    );
    for (const key of keys) {
      leafBoth(key);
      seen.add(key);
    }
  }
  // The sweep reaches all four sentences; if one becomes unreachable this fails, which
  // is the point — a notice nobody can trigger is a dead leaf in two locales.
  assert.deepEqual(
    [...seen].sort(),
    [
      'inlineEdit.finalNewlineNoticeAdd',
      'inlineEdit.finalNewlineNoticeRemove',
      'inlineEdit.noticeMixed',
      'inlineEdit.terminatorRewrites',
    ].sort(),
  );
});

/* ---------------------------------------------------------------------------
 * 3 — stripOneTrailingBreak
 * ------------------------------------------------------------------------- */

test('stripOneTrailingBreak removes one CRLF before its LF half, and never a run', () => {
  assert.equal(stripOneTrailingBreak('a\r\n'), 'a', 'CRLF checked first: LF-first would leave a bare CR');
  assert.equal(stripOneTrailingBreak('a\n'), 'a');
  assert.equal(stripOneTrailingBreak('a\r'), 'a');
  // Blank lines before the break are content the user can see and did not ask to
  // delete; a loop here would put the baseline out of agreement with disk.
  assert.equal(stripOneTrailingBreak('a\n\n'), 'a\n');
  assert.equal(stripOneTrailingBreak('a\r\n\r\n'), 'a\r\n');
});

test('text with no trailing break is returned untouched', () => {
  assert.equal(stripOneTrailingBreak('a'), 'a');
  assert.equal(stripOneTrailingBreak('a\nb'), 'a\nb', 'a mid-text break is content, not the trailing break');
  assert.equal(stripOneTrailingBreak(''), '');
});

/* ---------------------------------------------------------------------------
 * 4 — the browser's break normalization and the dirty check
 * ------------------------------------------------------------------------- */

test('normalizeBreaks folds CR and CRLF to LF and nothing else', () => {
  assert.equal(normalizeBreaks('a\r\nb\rc\nd'), 'a\nb\nc\nd');
  assert.equal(normalizeBreaks('\r\n\r\n'), '\n\n');
  // U+2028/U+2029/NUL pass through a real textarea untouched (measured, per the
  // doc comment), so a normalizer that folded them would erase visible edits.
  assert.equal(normalizeBreaks('a\u2028b\u2029c'), 'a\u2028b\u2029c');
});

test('a CRLF file is not dirty before the user types, because the textarea already rewrote the breaks', () => {
  // The read hands over 'a\r\nb'; the widget can only ever hold 'a\nb'. Comparing
  // raw would open every Windows file marked dirty — and a Save gate reading that
  // flag would advertise a write of text the panel claims is unsaved.
  assert.ok(textareaEquivalent('a\r\nb', 'a\nb'));
  assert.ok(textareaEquivalent('a\rb', 'a\nb'));
  assert.ok(!textareaEquivalent('a\nb', 'a\nB'), 'a real content edit stays reported');
  assert.ok(!textareaEquivalent('x\n', 'x'), 'deleting the trailing break is content, not a break spelling');
  assert.ok(!textareaEquivalent('a\u2028b', 'a\u2028b\u2029'), 'a U+2029 edit is reported: the browser preserves it');
});

test('a BOM pasted into the typed side does not make the text dirty', () => {
  // The double-write hazard the module documents: the engine re-attaches its own
  // three bytes from the `bom` read fact, so the dirty check must judge the typed
  // text as if the mark were already gone — otherwise the panel displays a notice
  // about a character the widget renders as nothing, and `submittedBody` drops it
  // on the way out anyway (next test), so the write would not have differed at all.
  assert.ok(textareaEquivalent('a', BOM_CHAR + 'a'));
  // Only the front: a mid-text U+FEFF is the zero-width no-break space, real
  // content, and its paste must not be silently forgiven.
  assert.ok(!textareaEquivalent('a', 'a' + BOM_CHAR), 'the rule applies to the front and nowhere else');
});

/* ---------------------------------------------------------------------------
 * 5 — the deliberate asymmetry: readBaseline keeps a BOM, submittedBody strips one
 * ------------------------------------------------------------------------- */

test('readBaseline normalizes breaks but does NOT strip a BOM; submittedBody DOES', () => {
  // The asymmetry is the point, so both directions are pinned in one test.
  // Read lane: `EditableText::classify` peels the byte prefix before `body`
  // exists, so a ready body never carries U+FEFF; defensively keeping it also
  // states readBaseline's only job is the break normalization the widget performs.
  const baseline = readBaseline(readyRead({ body: BOM_CHAR + 'a\r\nb' }));
  assert.equal(baseline, BOM_CHAR + 'a\nb');
  // Write lane: the mark is a read fact the save re-attaches, so a copy inside the
  // body would be written TWICE. Stripping the front is the only safe direction.
  assert.equal(submittedBody(BOM_CHAR + 'a\nb'), 'a\nb');
  // Both directions differ only on the BOM, never on the breaks:
  assert.equal(submittedBody('a\r\nb'), 'a\r\nb', 'submittedBody does not touch breaks (the terminator policy owns those)');
  // And the pair cannot manufacture a false dirty note: the stripped submit of the
  // widget's text (which holds the pasted mark) still equals the baseline.
  const loaded = readBaseline(readyRead({ body: 'a\r\nb' }));
  assert.ok(textareaEquivalent(loaded, submittedBody(BOM_CHAR + 'a\nb')));
});

/* ---------------------------------------------------------------------------
 * 6 — utf8Length and the derived BOM width
 * ------------------------------------------------------------------------- */

test('utf8Length steps the UTF-8 encoding boundaries, not tuned numbers', () => {
  assert.equal(utf8Length(''), 0);
  assert.equal(utf8Length('a'), 1);
  assert.equal(utf8Length('\u007f'), 1, 'the 1-byte arm reaches exactly U+007F');
  assert.equal(utf8Length('\u0080'), 2, 'one above the boundary is already 2 bytes');
  assert.equal(utf8Length('\u07ff'), 2, 'the 2-byte arm reaches exactly U+07FF');
  assert.equal(utf8Length('\u0800'), 3);
  assert.equal(utf8Length('\uffff'), 3, 'the 3-byte arm reaches exactly U+FFFF');
  assert.equal(utf8Length('a中'), utf8Length('a') + utf8Length('中'));
});

test('bytesPerBom is derived from the encoder, never a literal', () => {
  assert.equal(bytesPerBom(), utf8Length(BOM_CHAR));
  // Spelled by code point here so a fixture cannot silently redefine the constant:
  assert.equal(bytesPerBom(), utf8Length('\uFEFF'));
  assert.ok(bytesPerBom() > 0, 'the width feeds the disk-size estimate; zero would understate every BOM file');
});

test('a supplementary character costs the four bytes the file stores, not two surrogates', () => {
  // An emoji, a CJK extension-B ideograph and an uncommon math glyph are ordinary
  // content in a source file or a commit-authored document. A `charCodeAt` scan sees
  // only UTF-16 code units (≤ U+FFFF), so it prices every one of them at 2×3 = 6
  // bytes — a +50% over-report on a note whose whole job is to be the number the user
  // trusts beside the engine's own size.
  const pair = '\u{1F600}';
  assert.equal(utf8Length(pair), utf8Bytes(pair));
  assert.equal(utf8Length(pair), 4);
  assert.equal(utf8Length('\u{20000}'), 4, 'CJK extension B, the ordinary astral case in a Chinese document');
  assert.equal(utf8Length('a\u{1F600}b'), utf8Bytes('a\u{1F600}b'));
  // A lone surrogate is not a character and cannot survive the JSON boundary intact;
  // if one ever arrived the engine refuses the body as not-UTF-8 before any size talk,
  // so pricing it by its own code unit (three bytes, the safe direction) is the whole
  // answer. Pinned as a value rather than against an encoder: `TextEncoder` reaches
  // three by a different route (it substitutes U+FFFD, itself three bytes), so an
  // equality here would be a coincidence rather than a contract.
  assert.equal(utf8Length('\uD800'), 3);
});

test('utf8Length agrees with the platform encoder across the boundaries and between them', () => {
  // Sweeping boundaries and the ranges between them: an off-by-one in a range
  // comparison is invisible in a hand-picked fixture of five strings. The oracle is
  // `TextEncoder` — the same API the product uses for UTF-8 (`lib/patch.ts`), and the
  // one the WebView2 runtime implements, so the comparison is against the encoding
  // this app actually ships rather than against a second hand-written scan.
  const samples: string[] = [
    '',
    'plain ascii\n',
    '\u0000\u007f',
    '\u0080\u07ff',
    '\u0800\uffff',
    '\u{10000}\u{10FFFF}',
    '中文测试，一句中文。',
    'a中\u{1F600}\u00e9\u0416',
    'line one\nline two\n\n',
  ];
  for (const sample of samples) {
    assert.equal(utf8Length(sample), utf8Bytes(sample), JSON.stringify(sample));
  }
});

/* ---------------------------------------------------------------------------
 * 7 — documentOf / documentAfterSave
 * ------------------------------------------------------------------------- */

test('documentOf answers null on the refuse arm — a panel holding an unread file is unrepresentable', () => {
  assert.equal(documentOf({ type: 'refuse', path: 'x', reason: { type: 'not_text' } }), null);
});

test('documentOf derives diskBytes locally for a read file and reports null for a file that does not exist yet', () => {
  const plain = documentOf(readyRead({ body: 'abc' }));
  assert.ok(plain);
  assert.equal(plain.diskBytes, utf8Length('abc'));
  // The BOM is bytes on disk a textarea cannot show, so the estimate adds it back.
  const withBom = documentOf(readyRead({ body: 'abc', bom: true }));
  assert.ok(withBom);
  assert.equal(withBom.diskBytes, utf8Length('abc') + bytesPerBom());
  // An absent file has no size — not zero, which would claim an empty file exists.
  const missing = documentOf(readyRead({ exists: false, body: '', token: null }));
  assert.ok(missing);
  assert.equal(missing.diskBytes, null);
  assert.equal(missing.token, null, 'create-on-save: no staleness token to guard');
  // A body of any size still becomes a document: the budget gate is the engine's
  // LARGE_FILE_BYTES in the `too_large` refusal, and there is deliberately no
  // UI-side size gate to re-test here.
  const big = documentOf(readyRead({ body: 'a'.repeat(2048) }));
  assert.ok(big, 'the size figure is an estimate shown beside the file, never a gate');
});

test('documentAfterSave adopts the engine’s numbers and flips exists, keeping the BOM fact through', () => {
  const before = documentOf(readyRead({ exists: false, body: '', token: null, bom: true, finalNewline: false }));
  assert.ok(before);
  const submitted = 'created\n';
  const after = documentAfterSave(
    before,
    savedAnswer({ token: 'tok-new', lineCount: 1, finalNewline: true, eol: 'crlf', writtenBytes: 1_000 }),
    submitted,
  );
  assert.equal(after.exists, true, 'the save created it; the chip and the gate must stop saying so');
  assert.equal(after.token, 'tok-new', 'the new staleness token guards the next save');
  assert.equal(after.lineCount, 1);
  assert.equal(after.finalNewlineFlag, true);
  assert.equal(after.diskBytes, 1_000, 'disk bytes are now the engine’s measurement, not the local estimate');
  assert.equal(after.facts.bom, true, 'the BOM is never a choice; it rides through every save');
  assert.equal(after.facts.terminator, 'crlf', 'the file IS CRLF now, so the chip and policy both move');
});

/* ---------------------------------------------------------------------------
 * 8 — factChips
 * ------------------------------------------------------------------------- */

test('factChips reads in check order and reuses the eol.profile.* catalogue for the endings value', () => {
  const chips = factChips({ eol: 'mixed', lineCount: 7, bom: true, bytes: 2048, exists: true, dirty: false });
  assert.deepEqual(
    chips.map((c) => c.labelKey),
    ['inlineEdit.factEndings', 'inlineEdit.factLines', 'inlineEdit.factBom', 'inlineEdit.factSize'],
  );
  // Same keys the CRLF dialog uses for the same enum — two surfaces cannot call the
  // same endings different things. Resolved against the engine catalogue in both locales.
  assert.equal(chips[0].valueKey, 'eol.profile.mixed');
  const catalog = engineMessages as unknown as Record<string, { eol: { profile: Record<string, string> } }>;
  for (const profile of ['empty', 'crlf', 'lf', 'mixed', 'lone_cr'] satisfies EolProfileDto[]) {
    assert.ok(catalog['en-US'].eol.profile[profile]?.length > 0, `eol.profile.${profile} missing in en`);
    assert.ok(catalog['zh-CN'].eol.profile[profile]?.length > 0, `eol.profile.${profile} missing in zh`);
  }
  // The count is the ENGINE's, never text.split('\\n').length:
  assert.equal(chips[1].value, '7');
  assert.equal(chips[3].value, formatSize(2048));
  // factChipText picks exactly one half:
  assert.equal(factChipText(chips[2], (key) => leafBoth(key).en), 'Present');
  assert.equal(factChipText(chips[1], () => 'unused'), '7');
});

test('factChips switches the lines/size labels to “as saved” while dirty', () => {
  const base = { eol: 'lf' as EolProfileDto, lineCount: 3, bom: false, bytes: 64, exists: true };
  const clean = factChips({ ...base, dirty: false }).map((c) => c.labelKey);
  const dirty = factChips({ ...base, dirty: true }).map((c) => c.labelKey);
  assert.ok(clean.includes('inlineEdit.factLines') && !clean.includes('inlineEdit.factLinesSaved'));
  assert.ok(dirty.includes('inlineEdit.factLinesSaved') && !dirty.includes('inlineEdit.factLines'));
  assert.ok(dirty.includes('inlineEdit.factSizeSaved') && !dirty.includes('inlineEdit.factSize'));
  // Both halves exist in both locales, or the switch just fails at render time.
  for (const key of ['inlineEdit.factLinesSaved', 'inlineEdit.factSizeSaved']) leafBoth(key);
});

test('factChips stays silent about the ordinary cases: no BOM chip without a BOM, no size without a number', () => {
  const noBom = factChips({ eol: 'lf', lineCount: 1, bom: false, bytes: 8, exists: true, dirty: false });
  assert.ok(!noBom.some((c) => c.labelKey === 'inlineEdit.factBom'), 'an absent BOM is the ordinary case');
  const noBytes = factChips({ eol: 'empty', lineCount: 0, bom: false, bytes: null, exists: false, dirty: false });
  assert.ok(!noBytes.some((c) => c.labelKey.startsWith('inlineEdit.factSize')), 'an absent file has no size to report');
});

test('the 「not created yet」 chip appears exactly when exists is false', () => {
  const withChip = factChips({ eol: 'empty', lineCount: 0, bom: false, bytes: null, exists: false, dirty: false });
  const missing = withChip.find((c) => c.labelKey === 'inlineEdit.factState');
  assert.ok(missing, 'create-on-save is the case a reader must not miss');
  assert.equal(missing.valueKey, 'inlineEdit.factMissing');
  assert.equal(factChipText(missing, (key) => leafBoth(key).en), 'Not created yet');
  const without = factChips({ eol: 'lf', lineCount: 1, bom: false, bytes: 1, exists: true, dirty: false });
  assert.ok(!without.some((c) => c.labelKey === 'inlineEdit.factState'));
});

/* ---------------------------------------------------------------------------
 * 9 — refusalCopy: a literal switch over every wire arm, copy in both locales
 * ------------------------------------------------------------------------- */

/**
 * Every `EditRefuseDto` arm with its expected mapping. `satisfies Record<…, …>` over
 * the full union makes a NEW engine arm a compile error here — the same net the
 * literal switch is for the i18n gate: an unmapped refusal must fail at the build,
 * not at the user's eyes.
 */
const REFUSAL_CASES = {
  not_text: { message: 'inlineEdit.refuseNotText', stepKey: 'inlineEdit.stepExternal', step: 'external' },
  not_utf8: { message: 'inlineEdit.refuseNotUtf8', stepKey: 'inlineEdit.stepExternal', step: 'external' },
  too_large: { message: 'inlineEdit.refuseTooLarge', stepKey: 'inlineEdit.stepExternal', step: 'external' },
  lone_cr: { message: 'inlineEdit.refuseLoneCr', stepKey: 'inlineEdit.stepExternal', step: 'external' },
  not_file: { message: 'inlineEdit.refuseNotFile', stepKey: 'inlineEdit.stepExternal', step: 'external' },
  stale: { message: 'inlineEdit.refuseStale', stepKey: 'inlineEdit.stepReload', step: 'reload' },
  lone_break: { message: 'inlineEdit.refuseLoneBreak', stepKey: 'inlineEdit.stepTerminator', step: 'terminator' },
  nothing_to_write: { message: 'inlineEdit.refuseNothingToWrite', stepKey: null, step: 'retry' },
} as const satisfies Record<EditRefuseDto['type'], { message: string; stepKey: string | null; step: string }>;

test('refusalCopy maps every EditRefuseDto arm to a key, a step, and copy that resolves in BOTH locales', () => {
  const arms: EditRefuseDto[] = [
    { type: 'not_text' },
    { type: 'not_utf8' },
    { type: 'too_large', bytes: 3 * 1024 * 1024, maxBytes: 1024 * 1024 },
    { type: 'lone_cr' },
    { type: 'not_file' },
    { type: 'stale' },
    { type: 'lone_break' },
    { type: 'nothing_to_write' },
  ];
  assert.equal(arms.length, Object.keys(REFUSAL_CASES).length, 'the arm list and the expectation table drifted apart');
  for (const arm of arms) {
    const expected = REFUSAL_CASES[arm.type];
    const copy = refusalCopy(arm);
    assert.equal(copy.messageKey, expected.message, arm.type);
    assert.equal(copy.stepKey, expected.stepKey, arm.type);
    assert.equal(copy.step, expected.step, arm.type);
    const { en, zh } = leafBoth(copy.messageKey);
    assert.notEqual(en, zh, `${copy.messageKey}: both locales must actually carry sentences, not one echoed string`);
    if (copy.stepKey !== null) leafBoth(copy.stepKey);
    if (arm.type !== 'too_large') {
      assert.equal(copy.options, null, `${arm.type} has no numbers to interpolate`);
    }
  }
});

test('too_large carries both numbers from the answer and its placeholders survive in both locales', () => {
  const FILE_BYTES = 3 * 1024 * 1024;
  const BUDGET = 1024 * 1024;
  const copy = refusalCopy({ type: 'too_large', bytes: FILE_BYTES, maxBytes: BUDGET });
  // The numbers arrive inside the refusal — re-declaring LARGE_FILE_BYTES here would
  // be a second source of truth — and they are formatted for the size vocabulary
  // every other size notice in the app uses.
  assert.deepEqual(copy.options, { bytes: formatSize(FILE_BYTES), maxBytes: formatSize(BUDGET) });
  // The real bug class: a locale that drops or renames a placeholder would render a
  // sentence whose numbers vanish. Every {{x}} in each locale must have a matching
  // option key, and both placeholders must be present in both.
  const { en, zh } = leafBoth(copy.messageKey);
  const optionKeys = new Set(Object.keys(copy.options!));
  for (const sentence of [en, zh]) {
    const placeholders = [...sentence.matchAll(/\{\{(\w+)\}\}/g)].map((m) => m[1]).sort();
    assert.deepEqual(placeholders, [...optionKeys].sort(), 'locale placeholders and interpolated options drifted');
  }
});

/* ---------------------------------------------------------------------------
 * 10 — refusalActions / saveFaultStep
 * ------------------------------------------------------------------------- */

test('the external-editor button never offers to discard unsaved text; reload does not care', () => {
  const external = refusalCopy({ type: 'not_text' });
  assert.deepEqual(refusalActions(external, false), { external: true, reload: false });
  // The tool lane takes the PATH — clicking it while the editor holds unsaved text
  // would be an offer to lose that text without saying so.
  assert.deepEqual(refusalActions(external, true), { external: false, reload: false });
  // Reload keeps its step while dirty: the reload confirmation itself asks about the
  // text at stake (reloadBody), so gating the step would hide the fix.
  assert.deepEqual(refusalActions(refusalCopy({ type: 'stale' }), true), { external: false, reload: true });
  assert.deepEqual(refusalActions(refusalCopy({ type: 'lone_break' }), false), { external: false, reload: false });
});

test('saveFaultStep sends staleness to the reload path and every other fault note to a report', () => {
  // The keys are the engine's, listed as literals so `check-i18n` proves each one is
  // defined: `edit.save.*` are the write lane's `ApiError.messageKey`s
  // (adapters/git2.rs, app/session.rs) and `edit.refuse.stale` is the refuse-DTO
  // spelling (api/mod.rs) — the two ways staleness reaches this side, which is exactly
  // why both must map to the same next step. A made-up key here would pass the
  // predicate while hiding that a real engine key had drifted out of it.
  assert.equal(saveFaultStep('edit.save.stale'), 'reload');
  assert.equal(saveFaultStep('edit.refuse.stale'), 'reload', 'both spellings of staleness mean the same next step');
  const reports = ['edit.save.not_file', 'edit.save.too_large', 'edit.save.unexpected_body'] as const;
  // Same catalogue the runtime resolves against, narrowed once rather than inside the
  // loop: the sentence has to exist in both locales or the panel renders a raw key next
  // to the 「重试」 button.
  const catalog = engineMessages as unknown as Record<string, { edit: { save: Record<string, string | undefined> } }>;
  for (const key of reports) {
    assert.equal(saveFaultStep(key), 'retry', `${key} is an outcome, not something the user can act on`);
    const leafName = key.slice('edit.save.'.length);
    for (const locale of Object.keys(engineMessages) as (keyof typeof engineMessages)[]) {
      const leaf = catalog[locale].edit.save[leafName];
      assert.ok(typeof leaf === 'string' && leaf.length > 0, `${key} missing in ${locale}`);
    }
  }
});

test('an unmapped fault code still gets a step, because a dialog cannot be left without one', () => {
  // `messageKeyOf` (lib/repoOps) falls back to the raw error CODE when the engine
  // carries no key, so this function does receive strings that are not copy keys at
  // all. The default must be the report step: guessing 「重新加载」 for an unknown
  // failure would send the user to discard their text on the strength of a code this
  // file has never heard of.
  assert.equal(saveFaultStep('E_EDIT_IO'), 'retry');
  assert.equal(saveFaultStep(''), 'retry');
});

/* ---------------------------------------------------------------------------
 * 11 — the Save gate and its precedence
 * ------------------------------------------------------------------------- */

const gate = (over: Partial<SaveGateInput> = {}): SaveGateInput => ({
  loaded: true,
  dirty: true,
  // False by default so each test that cares about the controls says so explicitly:
  // a fixture defaulting to `true` would hide the exact bug this field exists for.
  willChangeDisk: false,
  busy: false,
  open: true,
  repo: true,
  ...over,
});

test('editorSaveBlock answers the question the user can act on first, not the last condition checked', () => {
  // Two conditions true at once, each pinned against the one that must NOT win:
  assert.equal(editorSaveBlock(gate({ open: false, loaded: false, dirty: false, busy: true })), 'inlineEdit.blockUnavailable');
  assert.equal(editorSaveBlock(gate({ repo: false, loaded: false, busy: true })), 'inlineEdit.blockUnavailable', 'no repo outranks even an unread file');
  assert.equal(editorSaveBlock(gate({ loaded: false, busy: true })), 'inlineEdit.blockNotLoaded', 'a refusal leaves no token to save with, whatever the text says');
  assert.equal(editorSaveBlock(gate({ loaded: false, dirty: false })), 'inlineEdit.blockNotLoaded', 'not-loaded outranks nothing-changed: a failed read cannot know “nothing changed” honestly');
  assert.equal(editorSaveBlock(gate({ dirty: false, busy: true })), 'inlineEdit.blockNothingChanged', 'busy outranks nothing-changed only once there IS something to write');
  assert.equal(editorSaveBlock(gate({ busy: true })), 'inlineEdit.blockBusy');
  assert.equal(editorSaveBlock(gate()), null);
  assert.equal(editorCanSave(gate()), true);
  assert.equal(editorCanSave(gate({ busy: true })), false, 'the boolean is exactly the predicate, no second rule');
  for (const key of [
    'inlineEdit.blockUnavailable',
    'inlineEdit.blockNotLoaded',
    'inlineEdit.blockNothingChanged',
    'inlineEdit.blockBusy',
  ]) leafBoth(key);
});

test('the Save gate counts the controls, not only the typed text', () => {
  // The bug this pins: a panel reading「这会重写该文件每一行的行尾」above a Save button
  // greyed out for「没有改动」is the app contradicting itself out loud. Same for the
  // one-byte trailing break, which is invisible in the diff text, and for a save that
  // creates the file.
  assert.equal(editorSaveBlock(gate({ dirty: false, willChangeDisk: true })), null);
  assert.equal(editorCanSave(gate({ dirty: false, willChangeDisk: true })), true);
  // …and `busy` still outranks it once there IS something to write: the precedence
  // test above holds with the new term in place of `dirty`, not in addition to it.
  assert.equal(editorSaveBlock(gate({ dirty: false, willChangeDisk: true, busy: true })), 'inlineEdit.blockBusy');
  // Both questions negative is the only way to get the「nothing changed」 sentence, so
  // it cannot appear while a control is set to rewrite the file.
  assert.equal(editorSaveBlock(gate({ dirty: false, willChangeDisk: false })), 'inlineEdit.blockNothingChanged');
});

test('a control set while dirty reads as the same one decision, not as two reasons', () => {
  // Dirty AND a changed control: one save answers both, and the gate must stay
  // available. Asserted so nobody "clarifies" the tooltip into naming one of the two.
  assert.equal(editorSaveBlock(gate({ dirty: true, willChangeDisk: true })), null);
});

/* ---------------------------------------------------------------------------
 * 12 — the notice, the chord, the close guard
 * ------------------------------------------------------------------------- */

test('savedNotice quotes the engine’s written size, not a local estimate', () => {
  const calls: { key: string; options?: Record<string, string> }[] = [];
  // Stub translator with the app's `{{name}}` substitution, so the assertion below
  // checks what the user sees rather than the template.
  const translate = (key: string, options?: Record<string, string>) => {
    calls.push({ key, options });
    return leafBoth(key).en.replace(/\{\{(\w+)\}\}/g, (_, name: string) => options?.[name] ?? '');
  };
  const WRITTEN = 2 * 1024;
  const notice = savedNotice(savedAnswer({ writtenBytes: WRITTEN }), translate);
  assert.deepEqual(calls, [{ key: 'inlineEdit.saved', options: { size: formatSize(WRITTEN) } }]);
  // `formatSize` answers null for "no number", which a constant size cannot produce;
  // asserted rather than asserted-away with `!`, because a `null` here would make the
  // `includes` below true for every string and the test would pass on an empty notice.
  const size = formatSize(WRITTEN);
  assert.ok(typeof size === 'string' && size.length > 0, 'a fixed byte count must format');
  assert.ok(notice.includes(size), 'the note must quote the size ON DISK, not a textarea estimate');
  // Both locales must keep the placeholder, or the size the field exists to carry vanishes.
  const { en, zh } = leafBoth('inlineEdit.saved');
  assert.ok(en.includes('{{size}}') && zh.includes('{{size}}'));
});

test('saveFileShortcut advertises the Ctrl spelling so the macOS swap happens exactly once', () => {
  const chord = saveFileShortcut();
  // `assert.fail`-style narrowing rather than `notEqual`: the next line reads the
  // string, and a null here means the shortcut row vanished — the panel would then
  // advertise a dead key by silence, which is the failure this test exists for.
  if (chord === null) assert.fail('no `save-file` row in the shortcut table: the panel has no chord to advertise');
  assert.equal(chord, 'Ctrl+S');
  assert.ok(!chord.includes('\u2318'), 'module passes formatCombo(combo, false); lib/platform.displayShortcut does the swap at render');
});

test('closeNeedsConfirm rides the dirty flag — an unconfirmed close of unsaved text is the data-loss path', () => {
  assert.equal(closeNeedsConfirm(true), true);
  assert.equal(closeNeedsConfirm(false), false);
});

/* ---------------------------------------------------------------------------
 * 13 — seedAfterSave: the round-trip that keeps the panel honest after a write
 * ------------------------------------------------------------------------- */

test('seeding from a saved answer leaves the baseline textarea-equivalent to the submitted text', () => {
  // The highest-value invariant: the panel must not claim "unsaved" about text the
  // engine just wrote. Trailing break on disk → baseline IS the submitted text.
  // The submitted text is spelled in LF because a textarea can only ever hold LF
  // (textareaEquivalent's own rule): what was NORMALIZED to CRLF on disk is what
  // the save answer reports, not what the widget held.
  const submitted = 'hello\nworld\n';
  const seeded = seedAfterSave(savedAnswer({ eol: 'crlf', finalNewline: true }), submitted, factsFromRead(readyRead()));
  assert.equal(seeded.baseline, submitted);
  assert.ok(textareaEquivalent(seeded.baseline, submitted));
  // Facts reseed to what the file IS now: an explicit CRLF save moves both the chip
  // profile and the policy off their LF seeds.
  assert.equal(seeded.facts.terminator, 'crlf');
  assert.equal(seeded.facts.eol, 'crlf');
  assert.equal(seeded.facts.finalNewline, 'add', 'the control moves to the value just written — keep and the concrete value now agree');
});

test('a saved file ending without a break seeds an equivalent baseline when the submitted text had none either', () => {
  const submitted = 'no trailing break';
  const seeded = seedAfterSave(savedAnswer({ finalNewline: false }), submitted, factsFromRead(readyRead()));
  assert.equal(seeded.baseline, submitted, 'stripOneTrailingBreak on text with no break is the identity');
  assert.ok(textareaEquivalent(seeded.baseline, submitted));
  assert.equal(seeded.facts.finalNewline, 'remove');
});

test('a remove that stripped a break leaves the baseline at the text, not at the disk bytes', () => {
  // The one deliberate asymmetry, and the reason it is deliberate: `remove` deletes a
  // break the widget still shows, and cutting the baseline the same way would report
  // unsaved changes the instant a save whose entire job was to drop that break
  // succeeded — telling the user their own successful save did not happen. The missing
  // break is the control's state, not pending text: it rides on every later save and
  // reproduces the same bytes, which `saveWouldChangeDisk` is what the panel reads to
  // keep saying so.
  const submitted = 'hello\n';
  const seeded = seedAfterSave(savedAnswer({ finalNewline: false }), submitted, factsFromRead(readyRead()));
  assert.equal(seeded.baseline, submitted, 'the baseline is the text, so the panel opens clean after the save');
  assert.equal(seeded.facts.finalNewline, 'remove', 'the control moves to what was written…');
  assert.equal(
    saveWouldChangeDisk({ exists: true, eol: 'lf', finalNewlineFlag: false, facts: seeded.facts }),
    false,
    '…and on the file as it now is (no final break), a repeat of that choice is inert, so nothing is pending',
  );
});

test('a save that added the break the file lacked leaves nothing pending either', () => {
  // The mirror case: `finalNewline: true` from the engine reseeds the control to
  // `add`, and on a file that now ends with a break `add` is inert. If the baseline or
  // the control drifted apart here the panel would sit permanently dirty.
  const submitted = 'hello';
  const seeded = seedAfterSave(savedAnswer({ finalNewline: true }), submitted, factsFromRead(readyRead()));
  assert.equal(seeded.baseline, submitted);
  assert.equal(seeded.facts.finalNewline, 'add');
  assert.equal(
    saveWouldChangeDisk({ exists: true, eol: 'lf', finalNewlineFlag: true, facts: seeded.facts }),
    false,
  );
});

test('a CRLF save reseeds both the profile and the policy, so the rewrite warning stops', () => {
  // The panel warned 「这会重写该文件每一行的行尾」 before the save; after it the file IS
  // CRLF, so the warning must disappear by itself rather than need clearing. A
  // reseed that moved the chip but left the policy would keep the sentence up forever.
  const submitted = 'a\nb\n';
  const seeded = seedAfterSave(savedAnswer({ eol: 'crlf', finalNewline: true }), submitted, factsFromRead(readyRead()));
  assert.equal(seeded.facts.terminator, 'crlf');
  assert.equal(seeded.facts.eol, 'crlf');
  assert.equal(terminatorRewrites(seeded.facts.terminator, seeded.facts.eol), false);
  assert.deepEqual(panelNotices({ eol: seeded.facts.eol, finalNewlineFlag: true, facts: seeded.facts }), []);
});
