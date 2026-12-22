/**
 * Contract guards for the "resolve conflict by deletion" confirmation — the one
 * conflict action whose outcome is a deleted working file (DESIGN.md 2.10.5 family,
 * the DU/UD arm of 2.10.x; pinned on the copy builder in lib/conflictOps.ts the way
 * acceptFileSideConfirm.test.ts pins its runner: no DOM, identity `t`).
 *
 * What each test defends:
 * 1. the dialog NAMES its targets. A delete confirmation that says only "the selected
 *    files" asks the user to agree to a set they cannot check, so one path rides the
 *    `{{path}}` body and several ride the `{{paths}}` list;
 * 2. the named list is bounded and the remainder counted rather than dropped — the
 *    `editGuard` close-tabs rule, with the same documented cap;
 * 3. the count is the number of files the write removes, i.e. exactly what the caller
 *    handed over — not a selection size the caller would have to recompute;
 * 4. the affirmative button is dangerous and cancel is offered, like every other
 *    irreversible conflict dialog (`abortConfirmCopy`, `acceptFileSideConfirmCopy`);
 * 5. no undo promise and no "cannot be undone" claim: this write lane records nothing
 *    undoable, yet aborting the whole operation does bring the conflict back, so the
 *    body states only the effect that is certain. Pinned structurally (the keys it
 *    does NOT use) because the copy itself is check-i18n's job.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { ConflictOpsTranslator, resolveByRemovalConfirmCopy } from '../conflictOps';
import { DISCARD_PATHS_NAMED } from '../editGuard';

/**
 * Identity translator that also reports a language, so `joinPaths` is deterministic
 * (the editGuard.test.ts precedent). Every returned string carries the catalog key
 * plus the values interpolated into it, which is what lets the assertions below pin
 * WHICH key and WHICH numbers each branch prints without restating prose.
 */
function makeT(language = 'en-US') {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>): string => {
    calls.push({ key, options });
    const parts: string[] = [];
    if (typeof options?.path === 'string') parts.push(`path=${options.path}`);
    if (typeof options?.count === 'number') parts.push(`count=${options.count}`);
    if (typeof options?.paths === 'string') parts.push(`paths=${options.paths}`);
    return parts.length > 0 ? `${key}<${parts.join(' ')}>` : key;
  }) as ConflictOpsTranslator & { language?: string };
  // Without this the list falls back to the machine locale, and the assertions
  // below would pass or fail depending on the host's language setting.
  t.language = language;
  return { t, calls };
}

test('one file: the dialog names the file instead of counting files', () => {
  const { t, calls } = makeT();
  const copy = resolveByRemovalConfirmCopy(t, ['src/a.ts']);

  assert.equal(copy.title, 'conflict.resolveByRemovalTitle');
  assert.equal(copy.okText, 'conflict.resolveByRemovalOk');
  assert.equal(copy.cancelText, 'context.cancel');
  assert.deepEqual(copy.okButtonProps, { danger: true });
  assert.equal(copy.content, 'conflict.resolveByRemovalBody<path=src/a.ts>');

  // A single file must not read as a count: "1 file will be deleted: src/a.ts" says
  // the same thing twice, and the second half is the half the user needs.
  const bodyKey = calls.find((call) => call.key === 'conflict.resolveByRemovalBody');
  assert.ok(bodyKey, 'the singular body key fired');
  assert.equal(bodyKey.options?.count, undefined, 'no count for one file');
  assert.equal(
    calls.some((call) => call.key.startsWith('conflict.resolveByRemovalBodyMany')),
    false,
    'the plural body must not fire for one path'
  );
});

test('several files: the body counts them and lists them by name', () => {
  const { t } = makeT();
  const copy = resolveByRemovalConfirmCopy(t, ['src/a.ts', 'src/b.ts']);

  // `joinPaths` with en-US joins two items with " and ", so the list is checkable
  // verbatim here; the cap test below is what pins the bounded behaviour.
  assert.equal(
    copy.content,
    'conflict.resolveByRemovalBodyMany<count=2 paths=src/a.ts and src/b.ts>'
  );
});

test('past the cap: exactly the named window appears and the rest is counted', () => {
  const { t } = makeT();
  const paths = Array.from({ length: DISCARD_PATHS_NAMED + 2 }, (_, i) => `src/f${i}.ts`);
  const copy = resolveByRemovalConfirmCopy(t, paths);

  const body = manyBodyOf(copy.content);
  assert.equal(body.count, paths.length, 'the count is every file the write removes');
  for (const path of paths.slice(0, DISCARD_PATHS_NAMED)) {
    assert.ok(body.paths.includes(path), `${path} is inside the named window`);
  }
  for (const path of paths.slice(DISCARD_PATHS_NAMED)) {
    assert.equal(body.paths.includes(path), false, `${path} is past the cap`);
  }
  assert.ok(
    body.paths.includes(`conflict.resolveByRemovalMore<count=${paths.length - DISCARD_PATHS_NAMED}>`),
    'the overflow is counted, never silently dropped'
  );
});

/** Read back the `count` / `paths` from the marker format `makeT` above produces. */
function manyBodyOf(content: string): { count: number; paths: string } {
  const match = /^conflict\.resolveByRemovalBodyMany<count=(\d+) paths=(.*)>$/.exec(content);
  assert.ok(match, `content is the plural body with both values: ${content}`);
  return { count: Number(match[1]), paths: match[2] };
}
