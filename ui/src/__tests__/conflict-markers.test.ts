/**
 * Unit tests for the diff-view conflict-marker scanner (conflictMarkers.ts).
 *
 * The scanner's whole value is a two-sided bet, so both sides are pinned here:
 * every git-emitted marker shape from the probe logs (.tmp/cmb-probe-x9/) must
 * trigger, and each false-positive class the header rejects — Markdown setext
 * `=======`, decorated separators, label-less-but-not-bare tokens, cross-hunk
 * splices, old-side-only triples — must stay silent. A regression in either
 * direction fails a test: firing on prose means the banner lies about a clean
 * file; missing a real triple means it stays quiet on the exact content the
 * user is about to stage.
 *
 * Line-number bookkeeping is asserted with distinct left/right numbers in every
 * fixture: the banner quotes these numbers to the user, and swapping the streams
 * (leftLine for rightLine) must be observable, not an accident that passes.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { DiffLineStatus, FileDiffDto, FileDiffHunkDto, FileDiffLineDto } from '../api/types';
import { detectConflictMarkers } from '../components/diff/conflictMarkers';

/**
 * Fixture builders. `lines` entries are [text, status]; each hunk numbers the
 * right stream 100 apart from the left stream (right = left + 1000) so any
 * stream confusion shows up as a wrong number instead of passing silently.
 */
const line = (text: string, status: DiffLineStatus, left: number | null, right: number | null): FileDiffLineDto => ({
  leftLine: left,
  rightLine: right,
  status,
  text,
});

const hunk = (lines: FileDiffLineDto[], leftStart = 1, rightStart = 1001): FileDiffHunkDto => ({
  leftStart,
  leftCount: lines.filter((l) => l.leftLine !== null).length,
  rightStart,
  rightCount: lines.filter((l) => l.rightLine !== null).length,
  lines,
});

const diff = (...hunks: FileDiffHunkDto[]): FileDiffDto => ({
  status: 'text',
  hunks,
  changeCount: hunks.reduce((sum, h) => sum + h.lines.filter((l) => l.status !== 'context').length, 0),
});

// A full triple on context lines: unchanged around the edit, so git shows all
// three markers as context. This is the shape the banner exists for.
const triple = (left: number, right: number, base = false): FileDiffLineDto[] => [
  line('<<<<<<< HEAD', 'context', left, right),
  line('ours', 'context', left + 1, right + 1),
  ...(base ? [line('||||||| 1a2b3c4', 'context', left + 2, right + 2)] : []),
  line('=======', 'context', base ? left + 3 : left + 2, base ? right + 3 : right + 2),
  line('theirs', 'context', base ? left + 4 : left + 3, base ? right + 4 : right + 3),
  line('>>>>>>> feature/x', 'context', base ? left + 5 : left + 4, base ? right + 5 : right + 4),
];

test('two-way conflict: one region, named by its open marker line in the new version', () => {
  // Shape byte-verified in .tmp/cmb-probe-x9/merge-markers.log (conflictStyle merge).
  const result = detectConflictMarkers(
    diff(hunk([line('keep', 'context', 1, 1001), ...triple(2, 1002), line('tail', 'context', 6, 1006)])),
  );
  assert.deepEqual(result, [{ line: 1002, hasBase: false }]);
});

test('diff3 and zdiff3: the ancestor section is reported, the region still counts once', () => {
  // `||||||| <abbrev>$` measured in the same probe log under diff3 and zdiff3.
  const result = detectConflictMarkers(diff(hunk(triple(2, 1002, true))));
  assert.deepEqual(result, [{ line: 1002, hasBase: true }]);
});

test('git merge-file bare markers (empty -L labels) count: token alone, no trailing space', () => {
  // The `-L '' -L '' -L ''` arm of .tmp/cmb-probe-x9/merge-file-markers.log shows
  // `<<<<<<<$` / `=======$` / `>>>>>>>$` — the only accepted form without a space.
  const result = detectConflictMarkers(
    diff(hunk([line('<<<<<<<', 'added', null, 1001), line('o', 'added', null, 1002), line('=======', 'added', null, 1003), line('t', 'added', null, 1004), line('>>>>>>>', 'added', null, 1005)])),
  );
  assert.deepEqual(result, [{ line: 1001, hasBase: false }]);
});

test('several regions in one file are each reported, in document order', () => {
  const result = detectConflictMarkers(
    diff(hunk([...triple(2, 1002), line('between', 'context', 6, 1006), ...triple(7, 1007, true)])),
  );
  assert.deepEqual(result, [
    { line: 1002, hasBase: false },
    { line: 1007, hasBase: true },
  ]);
});

test('Markdown prose with ======= setext underlines and ------- rules stays silent', () => {
  // The false positive named in the task brief: a setext heading underline and an
  // ASCII separator are the two commonest non-marker ======= lines in real files.
  const prose = [
    line('Title', 'context', 1, 1001),
    line('=======', 'context', 2, 1002),
    line('', 'context', 3, 1003),
    line('Section', 'added', null, 1004),
    line('=======', 'added', null, 1005),
    line('-------', 'context', 4, 1006),
    line('======= more decorated separator text', 'context', 5, 1007),
  ];
  assert.deepEqual(detectConflictMarkers(diff(hunk(prose))), []);
});

test('marker-shaped prose that git never emits is refused: no space, wrong width, mid-line', () => {
  const near = [
    line('<<<<<<<x no space after token', 'context', 1, 1001),
    line('<<<<<<<< too many angle brackets', 'context', 2, 1002),
    line('=========', 'context', 3, 1003), // 9-wide decorated rule, not git's 7
    line('text <<<<<<< mid-line mention', 'context', 4, 1004),
    line('>>>>>>>close without space', 'context', 5, 1005),
    line('  <<<<<<< indented is not a marker either', 'context', 6, 1006),
  ];
  assert.deepEqual(detectConflictMarkers(diff(hunk(near))), []);
});

test('half patterns without a full open/split/close triple do not fire', () => {
  // Open + close with no split between (git always emits the split line): an
  // unterminated or hand-damaged block is not a counted region.
  assert.deepEqual(
    detectConflictMarkers(
      diff(hunk([line('<<<<<<< HEAD', 'context', 1, 1001), line('body', 'context', 2, 1002), line('>>>>>>> x', 'context', 3, 1003)])),
    ),
    [],
  );
  // A decorated rule standing where the split should be does not complete the
  // triple either — this pins the split line being exactly `=======` (isSplit).
  assert.deepEqual(
    detectConflictMarkers(
      diff(hunk([
        line('<<<<<<< HEAD', 'context', 1, 1001),
        line('body', 'context', 2, 1002),
        line('=========', 'context', 3, 1003),
        line('theirs', 'context', 4, 1004),
        line('>>>>>>> x', 'context', 5, 1005),
      ])),
    ),
    [],
  );
});

test('markers only in removed lines describe the OLD version and must not fire', () => {
  // Deleting conflict markers is the resolution commit; firing here would call
  // the cleanup itself conflicted. The same triple as added lines does fire —
  // that asymmetry (new version counts, old version does not) is the pinned
  // behaviour decision.
  const removedTriple = triple(2, 1002).map((l) => line(l.text, 'removed', l.leftLine ?? 0, null));
  assert.deepEqual(detectConflictMarkers(diff(hunk(removedTriple))), []);
  const addedTriple = triple(2, 1002).map((l) => line(l.text, 'added', null, l.rightLine ?? 0));
  assert.deepEqual(detectConflictMarkers(diff(hunk(addedTriple))), [{ line: 1002, hasBase: false }]);
});

test('an open marker in one hunk never pairs with a close in the next', () => {
  // Hunk bodies are separated by elided lines (engine clamps context to >= 1,
  // core/src/domain/diff.rs:190), so cross-hunk pairing would splice content the
  // UI never received. Deliberate conservative miss, pinned.
  const first = hunk([line('<<<<<<< HEAD', 'context', 1, 1001), line('ours', 'context', 2, 1002)]);
  const second = hunk([line('=======', 'context', 40, 1040), line('theirs', 'context', 41, 1041), line('>>>>>>> x', 'context', 42, 1042)], 40, 1040);
  assert.deepEqual(detectConflictMarkers(diff(first, second)), []);
});

test('a ======= on the old side only cannot complete a triple on the new side', () => {
  // The split line was deleted (hand-edited file): the new version shows an open
  // and a close with no split between — a half pattern, refused like any other.
  const lines = [
    line('<<<<<<< HEAD', 'context', 1, 1001),
    line('ours', 'removed', 2, null),
    line('=======', 'removed', 3, null),
    line('theirs', 'removed', 4, null),
    line('>>>>>>> x', 'context', 5, 1002),
  ];
  assert.deepEqual(detectConflictMarkers(diff(hunk(lines))), []);
});

test('a nested open marker restarts pairing at the inner triple only', () => {
  // Git never nests (probe logs show flat blocks); a second open means prose or
  // damage, so only the innermost open…split…close run may be claimed.
  const lines = [
    line('<<<<<<< OUTER (prose)', 'context', 1, 1001),
    line('junk', 'context', 2, 1002),
    ...triple(3, 1003),
  ];
  assert.deepEqual(detectConflictMarkers(diff(hunk(lines))), [{ line: 1003, hasBase: false }]);
});

test('a clean diff and every non-text status answer "nothing conflicted"', () => {
  const clean = hunk([
    line('const a = 1;', 'context', 1, 1001),
    line('const b = 2;', 'removed', 2, null),
    line('const b = 3;', 'added', null, 1002),
  ]);
  assert.deepEqual(detectConflictMarkers(diff(clean)), []);
  for (const status of ['binary', 'oversized', 'absent'] as const) {
    // Non-text DTOs carry no hunks at all; the guard is belt-and-braces for a
    // future caller that hands one in with stale lines attached.
    assert.deepEqual(detectConflictMarkers({ status, hunks: [clean], changeCount: 0 }), []);
  }
});
