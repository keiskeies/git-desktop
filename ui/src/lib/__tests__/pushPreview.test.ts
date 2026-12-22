/**
 * Unit tests for the Push dialog's commit preview (DESIGN.md 2.11.3
 * 「预览提交（作者不同标 `*`）」).
 *
 * What each assertion falsifies:
 * - the page-size guard fails if the requested page grows past the engine's own
 *   clamp, which truncates the list while `hasMore` still reports the old page;
 * - the marker tests fail if "mine" is decided anywhere other than the engine's
 *   `MeFilter`, if a foreign commit goes unmarked next to one that is marked, or
 *   if an unreadable identity turns into "you wrote none of these" (D32).
 *
 * The page-size test reads the Rust constant instead of restating it: a number
 * repeated here would agree with a stale TypeScript constant and disagree with the
 * engine, which is the drift worth catching.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { foreignAuthorIds, PUSH_PREVIEW_LIMIT } from '../pushPreview';
import { meFilterOf, type MeFilter } from '../../store/identityStore';
import type { AuthorFieldDto, CommitDto, IdentitySource } from '../../api/types';

/** The engine-wide ceiling on every paginated read (`core/src/app/mod.rs`). */
function engineMaxLogPage(): number {
  const source = fs.readFileSync(path.resolve(import.meta.dirname, '../../../../core/src/app/mod.rs'), 'utf8');
  const declared = /pub const MAX_LOG_PAGE: u32 = (\d+);/.exec(source)?.[1];
  if (!declared) {
    throw new Error('MAX_LOG_PAGE must stay a plain u32 literal in core/src/app/mod.rs for this guard to read it');
  }
  return Number(declared);
}

/**
 * `CommitDto` has no optional field, so a fixture is a whole commit even though
 * the marker reads author fields alone. The committer mirrors the author: a
 * fixture that differed there would exercise a case the marker never looks at.
 */
function commit(
  id: string,
  authorName: string,
  authorEmail: string,
): CommitDto {
  return {
    id,
    parents: [],
    refs: [],
    summary: `subject of ${id}`,
    authorName,
    authorEmail,
    authorTime: 1_700_000_000,
    committerName: authorName,
    committerEmail: authorEmail,
    committerTime: 1_700_000_000,
    time: 1_700_000_000,
    onCurrent: true,
  };
}

/**
 * The filter the engine hands the shell. `source` is the config layer the needle
 * came from -- shown as the menu hint, never consulted by the marker -- so every
 * fixture uses one layer and only the consumed fields vary.
 */
function me(needle: string, field: AuthorFieldDto, source: IdentitySource = 'local'): MeFilter {
  return { needle, field, label: needle, source };
}

const mine = commit('aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111', 'Lin', 'lin@example.com');
const theirs = commit('bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222', 'Wu', 'wu@example.com');

test('pushPreview: the page asked for stays inside the engine page contract', () => {
  const max = engineMaxLogPage();
  assert.ok(PUSH_PREVIEW_LIMIT > 0, 'a page of zero asks the engine for nothing');
  assert.ok(
    PUSH_PREVIEW_LIMIT <= max,
    `page ${PUSH_PREVIEW_LIMIT} exceeds the engine clamp of ${max}: the list would be cut without hasMore saying so`,
  );
});

test('pushPreview: a commit by someone else is marked', () => {
  assert.deepEqual(foreignAuthorIds(me('lin@example.com', 'email'), [mine, theirs]), [theirs.id]);
});

test('pushPreview: commits that are all mine carry no marks', () => {
  assert.deepEqual(foreignAuthorIds(me('lin@example.com', 'email'), [mine]), []);
});

test('pushPreview: a name-resolved identity compares names, not addresses', () => {
  assert.deepEqual(foreignAuthorIds(me('Wu', 'name'), [mine, theirs]), [mine.id]);
});

test('pushPreview: an unreadable identity marks nothing (D32)', () => {
  // `meFilterOf(null)` is the engine's "I cannot establish who signs commits
  // here". An unproven identity is not evidence the user wrote none of these,
  // so the panel must stay quiet instead of flagging every row.
  const unreadable = meFilterOf(null);
  assert.equal(unreadable, null);
  assert.deepEqual(foreignAuthorIds(unreadable, [mine, theirs]), []);
});

test('pushPreview: an empty preview has nothing to mark', () => {
  assert.deepEqual(foreignAuthorIds(me('lin@example.com', 'email'), []), []);
});
