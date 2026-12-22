/**
 * Pin the displayed oid abbreviation width to the engine's undo-summary width
 * (DESIGN.md 2.9.4).
 *
 * `SHORT_HASH_LEN` here and `UNDO_SUMMARY_HASH_LEN` in `core/src/app/oplog.rs`
 * answer one question — how wide is a hash shown to the user — but two components
 * enforce the answer: `shortHash` abbreviates every display hash, and
 * `summary_oid` on the engine abbreviates the commit named in an undo-record
 * summary. Edit one side only and the same commit appears at two widths in one
 * view (a summary row and the log row it names). The oplog doc called its comment
 * "the link"; prose has already failed once for this pattern, so this test reads
 * the Rust literal from disk instead of restating the number — a restated number
 * would agree with a stale TypeScript constant and disagree with the engine, which
 * is the drift the test exists to catch (the same pattern as
 * `src/store/__tests__/undoToastTtl.test.ts` and `pushPreview.test.ts`).
 *
 * What each assertion falsifies:
 * - the equality fails if either constant is edited without the other;
 * - the `shortHash` assertions fail if the function stops slicing at the exported
 *   constant, which would leave the pin true while the display drifted;
 * - the parse fails (throws, never silently passes) if the Rust constant is
 *   renamed, retyped, or no longer a plain digit literal;
 * - the safe-integer check fails if the digits no longer survive a JS `Number`
 *   faithfully, since an equality against a lossy double could then pass while
 *   the two sides differ.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { SHORT_HASH_LEN, shortHash } from '../format';

/**
 * The engine's undo-summary oid width (`core/src/app/oplog.rs`
 * `UNDO_SUMMARY_HASH_LEN`, consumed by `summary_oid`). The type name is matched
 * with it on purpose: renaming or retyping the constant is a failed read rather
 * than a false pass.
 */
function engineUndoSummaryHashLen(): number {
  const source = fs.readFileSync(
    path.resolve(import.meta.dirname, '../../../../core/src/app/oplog.rs'),
    'utf8',
  );
  const declared = /pub const UNDO_SUMMARY_HASH_LEN: usize = ([\d_]+);/.exec(source)?.[1];
  if (!declared) {
    throw new Error(
      'UNDO_SUMMARY_HASH_LEN must stay a plain usize digit literal in core/src/app/oplog.rs for this pin to read it',
    );
  }
  const parsed = Number(declared.replaceAll('_', ''));
  if (!Number.isSafeInteger(parsed)) {
    throw new Error(`UNDO_SUMMARY_HASH_LEN literal ${declared} does not survive Number() faithfully`);
  }
  return parsed;
}

test('format: the display hash width equals the engine undo-summary width it mirrors', () => {
  assert.equal(SHORT_HASH_LEN, engineUndoSummaryHashLen());
});

test('format: shortHash abbreviates at the pinned width', () => {
  const full = 'a'.repeat(40);
  assert.equal(shortHash(full), full.slice(0, SHORT_HASH_LEN));
  assert.equal(shortHash(full).length, SHORT_HASH_LEN);
  // A short input passes through rather than being padded to the width.
  assert.equal(shortHash('abc123'), 'abc123');
});
