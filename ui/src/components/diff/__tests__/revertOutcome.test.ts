/**
 * Unit tests for the revert-result display mapping (components/diff/revertOutcome.ts,
 * DESIGN.md D101).
 *
 * The lane's risky promise is that what the user reads about a worktree write is
 * true. Everything that decides that is pure: how a HEAD-side range is spelled, when
 * a capped preview says "and N more", and when the result line owes the staged-work
 * or whole-file qualifier. Pinning the mapping in a plain Node process — the same
 * reason `diffMenus` and `editMenu` are built as pure functions — is what makes a
 * wire change fail a test instead of ship a misleading sentence.
 *
 * The translator is an identity function: these assertions pin WHICH key and WHICH
 * interpolation args a surface sends, never the prose (the prose is check-i18n's job).
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { RevertRegionListDto, RevertRegionsDto } from '../../../api/types';
import {
  FULL_REVERT_NOTE_KEY,
  REGION_FORMAT_KEY,
  REGION_MORE_KEY,
  STAGED_NOTE_KEY,
  formatRevertRegion,
  revertRegionLines,
  revertRegionMoreCount,
  revertRegionMoreText,
  revertResultNotes,
} from '../revertOutcome';

/** Identity translator: pins the key and its args, not the wording. */
const t = ((key: string, args?: Record<string, unknown>) =>
  args === undefined ? key : `${key}|${JSON.stringify(args)}`) as never;

const emptyList = (): RevertRegionListDto => ({ regions: [], total: 0, truncated: false });

const regions = (over: Partial<RevertRegionsDto> = {}): RevertRegionsDto => ({
  revertRegions: { regions: [{ start: 12, count: 3 }], total: 1, truncated: false },
  stagedRegions: emptyList(),
  overlappingStaged: emptyList(),
  fullRevert: false,
  ...over,
});

test('a region is spelled the way the hunk header spells it', () => {
  // The dialog must re-quote the `@@ -N,M @@` numbers the user read above the rows,
  // so the format key and its arg NAMES are the contract (a `start` renamed to
  // `line` would print a template with a hole in it).
  assert.equal(formatRevertRegion(t, 12, 3), `${REGION_FORMAT_KEY}|{"start":12,"count":3}`);
  // A pure insertion is count 0 in the engine's spelling and must stay 0 rather than
  // be normalised to 1 — the header above the rows shows 0 too, and a "1" here would
  // disagree with the row the user pointed at.
  assert.equal(formatRevertRegion(t, 7, 0), `${REGION_FORMAT_KEY}|{"start":7,"count":0}`);
});

test('region lines keep the engine order and key on the rendered text', () => {
  const list: RevertRegionListDto = {
    regions: [
      { start: 4, count: 2 },
      { start: 4, count: 0 },
      { start: 90, count: 1 },
    ],
    total: 3,
    truncated: false,
  };
  const lines = revertRegionLines(t, list);
  assert.deepEqual(
    lines.map((line) => line.text),
    [
      `${REGION_FORMAT_KEY}|{"start":4,"count":2}`,
      `${REGION_FORMAT_KEY}|{"start":4,"count":0}`,
      `${REGION_FORMAT_KEY}|{"start":90,"count":1}`,
    ],
  );
  // Two regions may share a start (a deletion and an insertion at one line), which is
  // why the key is start+count: a start-only key would collide and React would drop a
  // row from a list whose whole job is to be complete.
  assert.equal(new Set(lines.map((line) => line.key)).size, 3);
  // Empty preview renders no lines rather than one empty line.
  assert.deepEqual(revertRegionLines(t, emptyList()), []);
});

test('the truncation tail counts the remainder and appears only when there is one', () => {
  // The flag decides, never a length comparison: `truncated` is precomputed by the
  // engine for exactly this reason (its own doc in api/types.ts).
  assert.equal(revertRegionMoreCount({ regions: [{ start: 1, count: 1 }], total: 5, truncated: false }), 0);
  assert.equal(revertRegionMoreCount({ regions: [{ start: 1, count: 1 }], total: 5, truncated: true }), 4);
  // A DTO that over-reported truncation yields 0, never a negative "and -2 more".
  assert.equal(revertRegionMoreCount({ regions: [{ start: 1, count: 1 }], total: 0, truncated: true }), 0);

  // The text form is what the dialog renders, and it exists so the two previews in
  // that dialog cannot interpolate different things into one key.
  assert.equal(
    revertRegionMoreText(t, { regions: [{ start: 1, count: 1 }], total: 5, truncated: true }),
    `${REGION_MORE_KEY}|{"count":4}`,
  );
  // `null`, not "": a caller that forgets the test renders nothing instead of a blank
  // line under the list.
  assert.equal(revertRegionMoreText(t, { regions: [{ start: 1, count: 1 }], total: 1, truncated: false }), null);
  assert.equal(revertRegionMoreText(t, { regions: [{ start: 1, count: 1 }], total: 1, truncated: true }), null);
});

test('the result notes fire on the two facts the user could otherwise misread', () => {
  // Baseline: a plain revert of a range the index agrees with needs no qualifier.
  assert.deepEqual(revertResultNotes(t, regions()), []);
  // Staged overlap: the index still holds the bytes the file just lost. Read the
  // OTHER way ("the revert unstaged it") a user would go re-stage work that is fine.
  const overlap = regions({ overlappingStaged: { regions: [{ start: 12, count: 3 }], total: 1, truncated: false } });
  assert.deepEqual(revertResultNotes(t, overlap), [STAGED_NOTE_KEY]);
  // The count is the engine's, so a total with no displayed rows still qualifies:
  // the fact is that the index disagrees somewhere in range.
  const countedOnly = regions({ overlappingStaged: { regions: [], total: 2, truncated: true } });
  assert.deepEqual(revertResultNotes(t, countedOnly), [STAGED_NOTE_KEY]);
  // Whole-file: the file became HEAD verbatim, which is a bigger claim than "these
  // ranges went back" and must be said even when it is not the user's intent.
  assert.deepEqual(revertResultNotes(t, regions({ fullRevert: true })), [FULL_REVERT_NOTE_KEY]);
  // Both at once, in the order the toast is read: the qualifier about OTHER state
  // first, the statement about THIS file second.
  assert.deepEqual(revertResultNotes(t, { ...overlap, fullRevert: true }), [STAGED_NOTE_KEY, FULL_REVERT_NOTE_KEY]);
  // `stagedRegions` alone (index differs somewhere, but not inside the reverted
  // ranges) is NOT a reason to warn — the write cannot have disturbed it.
  assert.deepEqual(
    revertResultNotes(t, regions({ stagedRegions: { regions: [{ start: 40, count: 1 }], total: 1, truncated: false } })),
    [],
  );
});
