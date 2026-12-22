// Round 86: the tag-delete dialog asserted 「The tag is removed from this
// repository and is not pushed anywhere」 — a claim nothing on screen can know.
// `delete_tag` reads no remote before asking (core/src/app/router.rs runs it
// through `with_trusted_session`; it deletes the local `refs/tags/<name>` and
// touches nothing else), and `UndoKind` has no tag variant, so the copy must not
// offer undo either. The prose now states only what is knowable: the local ref
// goes, and if the tag was ever pushed the copies elsewhere survive — a later
// fetch can even bring it back. This file pins the shipped en/zh prose of
// `branch.deleteTagBody` (presence AND absence); the undo-absence at the call
// site is already pinned by branchMenuProtection.test.ts, which slices the same
// `const deleteTag` region.
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { i18n, changeLanguage } from '../../i18n/index';

const body = () => String(i18n.t('branch.deleteTagBody'));

test('en states the local-only deletion and the pushed-copies survival, and drops the unknowable claim', async () => {
  await changeLanguage('en-US');
  const text = body();
  assert.match(text, /removed from this repository only/i, 'en: the deletion scope is the local repo');
  assert.match(text, /if it was ever pushed/i, 'en: the pushed case is conditional, not denied');
  assert.match(text, /remote and in other clones are untouched/i, 'en: copies elsewhere survive');
  assert.match(text, /fetch can bring the tag back/i, 'en: the honest way it can come back is a fetch');
  // The defect itself, pinned by absence: the dialog must not assert the tag was
  // never pushed — it cannot know that from here.
  assert.ok(!/not pushed anywhere|never (been )?pushed/i.test(text), 'the unknowable denial is back');
  // And no undo promise: `delete_tag` records no oplog entry (no UndoKind tag
  // variant), so a recovery sentence would be a fake affordance (D32).
  assert.ok(!/undo/i.test(text), 'en promises an undo the engine never records');
});

test('zh keeps the same scope, adds the pushed case, and promises no undo', async () => {
  await changeLanguage('zh-CN');
  const text = body();
  assert.match(text, /只会从这个本地仓库删除/, 'zh: the deletion scope is the local repo');
  assert.match(text, /如果它曾被推送/, 'zh: the pushed case is conditional, not denied');
  assert.match(text, /副本都不受影响/, 'zh: copies elsewhere survive');
  assert.match(text, /获取还可能把它恢复到本地/, 'zh: the honest way back is a fetch');
  // The old absolute 「不会影响远程」 read as "there is no copy on the remote";
  // the new sentence conditions on 「如果…曾被推送」 instead of denying.
  assert.ok(!/不会影响远程/.test(text), 'the unconditional remote denial is back');
  assert.ok(!/撤销/.test(text), 'zh promises an undo the engine never records');
});

test('the two locales agree on the same four claims', async () => {
  // Parity is the i18n rule, but here it is also an honesty rule: each claim is
  // individually sourced, so one locale must not carry a clause the other lacks.
  await changeLanguage('en-US');
  const en = body();
  await changeLanguage('zh-CN');
  const zh = body();
  const claims: [RegExp, RegExp, string][] = [
    [/this repository only/i, /只会从这个本地仓库删除/, 'local-only scope'],
    [/was ever pushed/i, /如果它曾被推送/, 'conditional pushed case'],
    [/untouched/i, /不受影响/, 'surviving remote copies'],
    [/fetch/i, /获取/, 'the fetch that can restore it'],
  ];
  for (const [enClaim, zhClaim, name] of claims) {
    assert.ok(enClaim.test(en) && zhClaim.test(zh), `parity broken for 「${name}」`);
  }
  await changeLanguage('en-US');
});
