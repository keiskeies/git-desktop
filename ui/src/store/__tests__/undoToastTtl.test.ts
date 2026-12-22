/**
 * Pin the undo-toast lifetime to the engine's own undo TTL (DESIGN.md 2.9.4).
 *
 * `UNDO_TOAST_MS` here and `UNDO_TOAST_TTL_MS` in `core/src/app/oplog.rs` answer
 * one question — how long may this Toast still offer 「撤销」 — but two components
 * enforce the answer: this store expires the Toast, and `toast_available` on the
 * engine refuses the undo. Edit one side only and the Toast keeps offering a
 * button the engine has begun refusing: the user clicks and gets a failure for an
 * action the UI just offered. Nothing else on disk catches that drift, so this
 * test reads the Rust literal from disk instead of restating the number — a
 * restated number would agree with a stale TypeScript constant and disagree with
 * the engine, which is the drift the test exists to catch (the same pattern as
 * `src/lib/__tests__/pushPreview.test.ts`).
 *
 * What each assertion falsifies:
 * - the equality fails if either constant is edited without the other;
 * - the parse fails (throws, never silently passes) if the Rust constant is
 *   renamed, retyped, or no longer a plain digit literal — and the matched name
 *   carries the `_MS` suffix, so re-expressing the engine TTL in another unit is
 *   a failed read rather than a false pass;
 * - the safe-integer check fails if the digits no longer survive a JS `Number`
 *   faithfully, since an equality against a lossy double could then pass while
 *   the two sides differ.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { UNDO_TOAST_MS } from '../undoStore';

/**
 * The engine's undo-affordance lifetime in milliseconds (`core/src/app/oplog.rs`
 * `UNDO_TOAST_TTL_MS`, enforced by `toast_available`). The name is matched with
 * its `_MS` suffix on purpose: the unit is part of what is being pinned.
 */
function engineUndoToastTtlMs(): number {
  const source = fs.readFileSync(
    path.resolve(import.meta.dirname, '../../../../core/src/app/oplog.rs'),
    'utf8',
  );
  const declared = /pub const UNDO_TOAST_TTL_MS: i64 = ([\d_]+);/.exec(source)?.[1];
  if (!declared) {
    throw new Error(
      'UNDO_TOAST_TTL_MS must stay a plain i64 digit literal in core/src/app/oplog.rs for this pin to read it',
    );
  }
  const parsed = Number(declared.replaceAll('_', ''));
  if (!Number.isSafeInteger(parsed)) {
    throw new Error(`UNDO_TOAST_TTL_MS literal ${declared} does not survive Number() faithfully`);
  }
  return parsed;
}

test('undoStore: the toast lifetime equals the engine undo TTL it mirrors', () => {
  assert.equal(UNDO_TOAST_MS, engineUndoToastTtlMs());
});
