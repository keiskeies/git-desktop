/**
 * Guards for `HISTORY_PAGE_SIZE` and the sentence it appears in
 * (DESIGN.md 4.5: a bounded answer names its bound).
 *
 * The page depth is the number printed in 文件历史 / Reflog / 操作历史 when the
 * engine says the history continues, so the tests below pin the three ways it can
 * rot — none of which a type check notices:
 * 1. drifting past an engine clamp, which would leave the sentence naming a depth
 *    the engine silently cut (`PUSH_PREVIEW_LIMIT`'s guard, extended to the oplog's
 *    own ceiling because 操作历史 has a stricter clamp than the repository reads);
 * 2. the wire dropping the field the sentence depends on;
 * 3. a dialog re-growing its own literal page size, which splits one family of
 *    dialogs across three different "newest N" claims.
 *
 * Reads the Rust sources rather than trusting a copy of their numbers: a guard that
 * restates a constant proves nothing about the file that owns it. Same approach as
 * `pushPreview.test.ts`, which reads `MAX_LOG_PAGE` out of `core/src/app/mod.rs`.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { HISTORY_PAGE_SIZE } from '../historyPage';

/** `ui/src/lib/__tests__` → repository root. */
const ROOT = path.resolve(import.meta.dirname, '../../../..');

/** The plain-literal form of a Rust `pub const`, read from the file that owns it. */
function rustConst(relative: string, name: string): number {
  const source = fs.readFileSync(path.resolve(ROOT, relative), 'utf8');
  const pattern = new RegExp(`pub const ${name}: (?:u32|usize) = ([0-9_]+);`);
  const declared = pattern.exec(source)?.[1];
  if (!declared) {
    throw new Error(`${name} must stay a plain numeric literal in ${relative} for this guard to read it`);
  }
  return Number(declared.replace(/_/g, ''));
}

/** The body of one `pub struct` in a Rust source file, or null when it is absent. */
function rustStruct(relative: string, name: string): string | null {
  const source = fs.readFileSync(path.resolve(ROOT, relative), 'utf8');
  const started = source.indexOf(`pub struct ${name} {`);
  if (started < 0) return null;
  const end = source.indexOf('\n}', started);
  return end < 0 ? null : source.slice(started, end);
}

const WIRE = 'core/src/api/advanced.rs';
const HISTORY_DTOS = ['ReflogDto', 'CommitListDto', 'UndoHistoryDto'];

test('historyPage: the page stays inside every engine clamp that can cut it', () => {
  const clamps: Array<[string, number]> = [
    // Repository reads (file history, reflog) clamp here…
    ['core/src/app/mod.rs', rustConst('core/src/app/mod.rs', 'MAX_LOG_PAGE')],
    // …and 操作历史 has the stricter one, derived from the message cap.
    ['core/src/app/oplog.rs', rustConst('core/src/app/oplog.rs', 'MAX_OPLOG_PAGE')],
  ];
  assert.ok(HISTORY_PAGE_SIZE > 0, 'a page of zero asks the engine for nothing');
  for (const [file, clamp] of clamps) {
    assert.ok(
      HISTORY_PAGE_SIZE <= clamp,
      `page ${HISTORY_PAGE_SIZE} exceeds the ${clamp} clamp in ${file}: the dialog would print a depth the engine cut`,
    );
  }
});

test('historyPage: the sentence has a wire field to stand on', () => {
  for (const dto of HISTORY_DTOS) {
    const body = rustStruct(WIRE, dto);
    assert.ok(body, `${dto} must exist in ${WIRE} — the bounded-read copy describes its answer`);
    // The field is required rather than optional: an absent `hasMore` on a cut page
    // is the silent truncation this round exists to remove, and `Option<bool>` would
    // let "unknown" render as "complete".
    assert.match(body, /pub has_more: bool/, `${dto} must answer whether the history continues`);
  }
});

test('historyPage: the dialogs share one depth instead of three literals', () => {
  const dialogs = [
    'ui/src/components/log/FileHistoryDialog.tsx',
    'ui/src/components/log/ReflogDialog.tsx',
    'ui/src/components/undo/OperationHistoryDialog.tsx',
  ];
  for (const file of dialogs) {
    const source = fs.readFileSync(path.resolve(ROOT, file), 'utf8');
    assert.match(
      source,
      /from '\.\.\/\.\.\/lib\/historyPage'/,
      `${file} must import the shared page depth, not restate it`,
    );
    const literals = source.match(/limit:\s*\d+/g) ?? [];
    assert.deepEqual(literals, [], `${file} keeps a numeric page size: ${literals.join(', ')}`);
  }
});
