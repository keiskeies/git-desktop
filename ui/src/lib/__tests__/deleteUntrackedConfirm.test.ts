// Round 86: the 「Delete untracked file」 confirmation named `paths[0]` whatever
// the selection was — six files or one collapsed directory read as "this one
// file goes". The engine deletes EVERY selected path (`delete_untracked` walks
// the list, `remove_from_workdir` recurses into directories) and nothing is
// recoverable (untracked content is named by no ref and no index entry, and the
// verb runs through `with_trusted_session`, not `with_undo`). The copy now lives
// in `lib/deleteUntrackedOps.ts`; this file pins the named-window discipline
// (one path / exactly the cap / cap+1 with the remainder counted) and the
// shipped prose, on the `commitDropConfirm.test.ts` convention.
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { i18n, changeLanguage } from '../../i18n/index';
import { DISCARD_PATHS_NAMED, type Translate } from '../editGuard';
import { deleteUntrackedConfirmCopy } from '../deleteUntrackedOps';

/**
 * Identity translator: every returned string carries the catalog key plus the
 * interpolated values, so a failure names the exact arm and the exact data that
 * went wrong. Only the parameters this builder actually passes are echoed.
 */
function makeT(language = 'en-US') {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>): string => {
    calls.push({ key, options });
    const params = Object.entries(options ?? {}).map(([k, v]) => `${k}=${String(v)}`);
    return params.length > 0 ? `${key}<${params.join(', ')}>` : key;
  }) as Translate & { language?: string };
  t.language = language;
  return { t, calls };
}

const paths = (n: number) => Array.from({ length: n }, (_, i) => `dir/f${i}.txt`);

test('every arm spreads exactly the five confirm fields and always styles the button dangerous', () => {
  for (const count of [1, 2, DISCARD_PATHS_NAMED + 1]) {
    const copy = deleteUntrackedConfirmCopy(makeT().t, { paths: paths(count) });
    assert.deepEqual(
      Object.keys(copy).sort(),
      ['cancelText', 'content', 'okButtonProps', 'okText', 'title'],
      `count=${count}`,
    );
    // Disk deletion of content nothing references: there is no non-dangerous
    // arm to drift into, whichever sentence the batch size selects.
    assert.deepEqual(copy.okButtonProps, { danger: true }, `count=${count}`);
    assert.equal(copy.okText, 'context.deleteConfirm', `count=${count}`);
    assert.equal(copy.cancelText, 'context.cancel', `count=${count}`);
  }
});

test('one selected row names the path and rides the singular body', () => {
  const { t, calls } = makeT();
  const copy = deleteUntrackedConfirmCopy(t, { paths: ['src/scratch.txt'] });
  assert.equal(copy.title, 'context.deleteUntrackedTitle<count=1>', 'the title is a plural stem too');
  assert.equal(copy.content, 'context.deleteUntrackedBody<path=src/scratch.txt>');
  assert.deepEqual(
    calls.map((call) => call.key),
    ['context.deleteUntrackedTitle', 'context.deleteUntrackedBody', 'context.deleteConfirm', 'context.cancel'],
  );
});

test('two rows ride the counted sentence with the locale-joined list and no remainder tail', () => {
  const { t, calls } = makeT();
  deleteUntrackedConfirmCopy(t, { paths: ['a.txt', 'b.txt'] });
  const many = calls.find((call) => call.key === 'context.deleteUntrackedMany');
  assert.equal(many?.options?.count, 2, 'the count is the whole selection, not the named window');
  assert.match(String(many?.options?.paths), /a\.txt/);
  assert.match(String(many?.options?.paths), /b\.txt/);
  assert.ok(!calls.some((call) => call.key === 'context.deleteUntrackedMore'), 'nothing past the cap means no remainder');
  assert.ok(
    !calls.some((call) => call.key === 'context.deleteUntrackedBody'),
    'a batch must never collapse back onto the single-path body',
  );
});

test('the straddle: exactly the cap names everyone, the remainder is counted, nothing dropped', () => {
  // Cap and cap+1 in one fixture: the only two inputs that prove the cut and the
  // count both happen — resetOps.test.ts's straddle restated for this builder.
  const cap = paths(DISCARD_PATHS_NAMED);
  const { t: atCap, calls: atCapCalls } = makeT();
  deleteUntrackedConfirmCopy(atCap, { paths: cap });
  const manyAtCap = atCapCalls.find((call) => call.key === 'context.deleteUntrackedMany');
  assert.equal(manyAtCap?.options?.count, DISCARD_PATHS_NAMED);
  assert.ok(!atCapCalls.some((call) => call.key === 'context.deleteUntrackedMore'), 'exactly the cap leaves no remainder');
  const listed = String(manyAtCap?.options?.paths);
  for (const path of cap) {
    assert.ok(listed.includes(path), `${path} is inside the cap and must be named`);
  }

  const over = paths(DISCARD_PATHS_NAMED + 1);
  const { t: past, calls: pastCalls } = makeT();
  const pastCopy = deleteUntrackedConfirmCopy(past, { paths: over });
  const manyPast = pastCalls.find((call) => call.key === 'context.deleteUntrackedMany');
  assert.equal(manyPast?.options?.count, over.length, 'the count is the selection, not the named window');
  const more = pastCalls.find((call) => call.key === 'context.deleteUntrackedMore');
  assert.deepEqual(more?.options, { count: 1 }, 'the name past the cap is counted, not dropped');
  const pastListed = String(manyPast?.options?.paths);
  const last = over[over.length - 1];
  assert.ok(!pastListed.includes(last), `${last} is past the cap and may not crowd the dialog`);
  // The defect this file exists to prevent, pinned by construction: a dialog
  // whose copy was built from `paths[0]` alone. The batch must render the
  // counted key, and the singular body key may not appear at all.
  assert.ok(!pastCalls.some((call) => call.key === 'context.deleteUntrackedBody'));
  assert.ok(!pastCopy.title.includes(last), 'the title carries the count, not one arbitrary path');
});

test('the shipped copy counts honestly and promises no recovery, in en and zh', async () => {
  const realT = (language: string): Translate => {
    const t = ((key: string, options?: Record<string, unknown>) =>
      String(i18n.t(key, options))) as Translate & { language: string };
    t.language = language;
    return t;
  };

  await changeLanguage('en-US');
  const enSingle = deleteUntrackedConfirmCopy(realT('en-US'), { paths: ['notes/todo.md'] });
  assert.match(enSingle.title, /^Delete untracked file\?$/, 'one row keeps the singular title');
  assert.match(enSingle.content, /notes\/todo\.md/, 'en names the path');
  assert.match(enSingle.content, /permanently deleted from disk/i, 'en: the deletion is by name of the disk write');
  assert.match(enSingle.content, /never committed/i, 'en: why nothing references it');
  assert.match(enSingle.content, /cannot be recovered/i, 'en: the absence of any way back');
  const six = paths(6);
  const enBatch = deleteUntrackedConfirmCopy(realT('en-US'), { paths: six });
  assert.match(enBatch.title, /Delete 6 untracked items\?/, 'en counts the rows in the title (plural form)');
  assert.match(enBatch.content, /6 untracked items will be permanently deleted/i, 'en body counts the whole batch');
  assert.match(enBatch.content, /dir\/f0\.txt/, 'en names inside the window');
  assert.match(enBatch.content, /and 1 more/, 'en counts the remainder past the cap');
  assert.ok(!enBatch.content.includes('dir/f5.txt'), 'the name past the cap stays out of the sentence');
  assert.ok(!/\{\{/.test(enBatch.content), 'no placeholder survives interpolation');
  // Absence checks: no recovery promise of any kind (no undo lane exists), and
  // no claim of enumerating collapsed directory contents.
  for (const copy of [enSingle, enBatch]) {
    assert.ok(!/undo|recover it|restore/i.test(copy.content), 'en offers no recovery for an unrecoverable verb');
  }
  assert.ok(!/files? inside|contents/i.test(enBatch.content), 'en counts rows, never enumerates what git collapsed');

  await changeLanguage('zh-CN');
  const zhSingle = deleteUntrackedConfirmCopy(realT('zh-CN'), { paths: ['notes/todo.md'] });
  // zh plural rules resolve every count to `other`, so even one row rides the
  // counted title — and that is the honest shape: the number is in the sentence.
  assert.equal(zhSingle.title, '删除 1 个未跟踪项？', 'zh counts every batch, one row included');
  assert.match(zhSingle.content, /notes\/todo\.md/, 'zh names the path');
  assert.match(zhSingle.content, /从磁盘永久删除/, 'zh: the deletion is permanent');
  assert.match(zhSingle.content, /从未被提交过/, 'zh: why nothing references it');
  assert.match(zhSingle.content, /事后无法恢复/, 'zh: the absence of any way back');
  const zhBatch = deleteUntrackedConfirmCopy(realT('zh-CN'), { paths: six });
  assert.equal(zhBatch.title, '删除 6 个未跟踪项？', 'zh counts the rows in the title');
  assert.match(zhBatch.content, /6 个未跟踪项将从磁盘永久删除/, 'zh body counts the whole batch');
  assert.match(zhBatch.content, /dir\/f0\.txt/, 'zh names inside the window');
  assert.match(zhBatch.content, /等 1 项/, 'zh counts the remainder past the cap');
  assert.ok(!/\{\{/.test(zhBatch.content), 'no placeholder survives interpolation');
  for (const copy of [zhSingle, zhBatch]) {
    assert.ok(!/撤销|恢复它/.test(copy.content), 'zh offers no recovery for an unrecoverable verb');
  }
  // zh glossary check: 「项」 as the counter, because a collapsed directory row
  // is not a file (status `--untracked-files=normal`, measured).
  assert.ok(!/个未跟踪文件/.test(zhBatch.title + zhBatch.content), 'zh counts 项, not 文件');

  await changeLanguage('en-US');
});
