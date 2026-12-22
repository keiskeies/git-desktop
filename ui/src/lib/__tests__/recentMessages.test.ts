/**
 * Guards for the commit panel's history-menu depth (DESIGN.md 5.3 「历史消息」).
 *
 * The engine clamps the requested depth before the read, and the menu draws every
 * message the answer carries with no scroll region and no 「还有更多」 row. Two ways
 * that goes wrong, neither of which a type check sees:
 * 1. the UI asks for more than the clamp — the menu then offers fewer rows than the
 *    code asked for, and nothing on screen distinguishes "this repository has 17
 *    distinct subjects" from "the engine cut the answer at 20";
 * 2. a call site re-grows its own literal, so the page, the render and whatever the
 *    copy claims split apart (the `PUSH_PREVIEW_LIMIT` / `HISTORY_PAGE_SIZE` guards,
 *    same failure shape).
 *
 * The clamp is read out of `core/src/app/mod.rs` rather than restated here: a number
 * repeated in a test agrees with a stale constant and disagrees with the engine,
 * which is the drift worth catching.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { HEAD_MESSAGE_DEPTH, RECENT_MESSAGES_LIMIT } from '../recentMessages';

/** `ui/src/lib/__tests__` → repository root. */
const ROOT = path.resolve(import.meta.dirname, '../../../..');

/** The engine's own ceiling on the depth this lane will answer. */
function engineRecentMessagesLimit(): number {
  const source = fs.readFileSync(path.resolve(ROOT, 'core/src/app/mod.rs'), 'utf8');
  const declared = /pub const RECENT_MESSAGES_LIMIT: u32 = ([0-9_]+);/.exec(source)?.[1];
  if (!declared) {
    throw new Error(
      'RECENT_MESSAGES_LIMIT must stay a plain numeric literal in core/src/app/mod.rs for this guard to read it',
    );
  }
  return Number(declared.replace(/_/g, ''));
}

test('recentMessages: the menu asks for exactly the depth the engine answers', () => {
  const clamp = engineRecentMessagesLimit();
  assert.ok(RECENT_MESSAGES_LIMIT > 0, 'a depth of zero empties the menu');
  assert.equal(
    RECENT_MESSAGES_LIMIT,
    clamp,
    `menu depth ${RECENT_MESSAGES_LIMIT} against an engine clamp of ${clamp}: past the clamp the menu silently offers fewer rows than it asked for, and below it the menu is shorter than the feature is`,
  );
});

test('recentMessages: the panel has no private page size', () => {
  const file = 'ui/src/components/commit/CommitPanel.tsx';
  const source = fs.readFileSync(path.resolve(ROOT, file), 'utf8');
  assert.match(
    source,
    /from '\.\.\/\.\.\/lib\/recentMessages'/,
    `${file} must import the owned depths, not restate them`,
  );
  const literals = source.match(/repoRecentMessages\([^)]*\b\d+/g) ?? [];
  assert.deepEqual(literals, [], `${file} keeps a numeric depth at a call site: ${literals.join(', ')}`);
});

test('recentMessages: the amend pre-fill takes HEAD alone', () => {
  // One subject is the whole question: amend starts from HEAD's own message, so a
  // deeper answer is walking and de-duplicating commits only to discard them.
  assert.equal(HEAD_MESSAGE_DEPTH, 1);
});
