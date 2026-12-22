// Round 86: the Drop Commit confirmation used to promise "its changes stay in the
// working tree". The engine's own test disproves that for the branch tip — after
// `drop_commit(head)` the file that commit introduced no longer exists — and the
// tip is the most common way to reach the verb (drop the commit you just made).
// The copy now lives in one place (`lib/commitDropOps.ts`) and splits on the route
// the engine actually takes; this file pins both halves. Assertions ride the
// `stashDropConfirm.test.ts` / `resetOps.test.ts` convention: an identity
// translator that echoes the key and its parameters, so the test pins WHICH key
// each arm renders with WHICH data instead of restating prose and drifting with it.
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { i18n, changeLanguage } from '../../i18n/index';
import type { Translate } from '../editGuard';
import { commitDropConfirmCopy } from '../commitDropOps';

/**
 * Identity translator: every returned string carries the catalog key plus the
 * interpolated values, so a failure names the exact arm and the exact data that
 * went wrong. Only the parameters this builder actually passes are echoed.
 */
function makeT(language = 'en-US') {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>): string => {
    calls.push({ key, options });
    return typeof options?.hash === 'string' ? `${key}<hash=${options.hash}>` : key;
  }) as Translate & { language?: string };
  t.language = language;
  return { t, calls };
}

const HASH = '1a2b3c4';

test('the dialog spreads exactly the five confirm fields and always styles the button dangerous', () => {
  for (const isTip of [true, false]) {
    const { t, calls } = makeT();
    const copy = commitDropConfirmCopy(t, { hash: HASH, isTip });
    assert.deepEqual(
      Object.keys(copy).sort(),
      ['cancelText', 'content', 'okButtonProps', 'okText', 'title'],
      `isTip=${isTip}`,
    );
    assert.equal(copy.title, `log.dropTitle<hash=${HASH}>`, `isTip=${isTip}`);
    assert.equal(copy.okText, 'log.dropConfirm', `isTip=${isTip}`);
    assert.equal(copy.cancelText, 'context.cancel', `isTip=${isTip}`);
    // Both routes destroy content — a hard reset for the tip, a replay without the
    // commit for the middle — so there is no non-dangerous arm to drift into.
    assert.deepEqual(copy.okButtonProps, { danger: true }, `isTip=${isTip}`);
    // Five calls in emission order: the two button labels are part of the contract
    // the pane no longer hand-writes, so a swap of `log.dropConfirm` or
    // `context.cancel` has to fail here rather than silently change the button.
    assert.deepEqual(
      calls.map((call) => call.key),
      [
        'log.dropTitle',
        isTip ? 'log.dropBodyTip' : 'log.dropBodyReplayed',
        'log.dropRecovery',
        'log.dropConfirm',
        'context.cancel',
      ],
      `isTip=${isTip}`,
    );
  }
});

test('the two routes get two sentences, and neither is the disproved reassurance', () => {
  // The one defect this file exists to prevent: a body that tells the user the
  // dropped commit's changes survive. Checked by absence as well as presence,
  // because the old sentence is exactly the kind of clause a later rewrite restores.
  const tip = commitDropConfirmCopy(makeT().t, { hash: HASH, isTip: true });
  const middle = commitDropConfirmCopy(makeT().t, { hash: HASH, isTip: false });
  assert.equal(
    tip.content,
    'log.dropBodyTip log.dropRecovery',
    'the tip arm is the hard-reset sentence',
  );
  assert.equal(
    middle.content,
    'log.dropBodyReplayed log.dropRecovery',
    'the non-tip arm is the replay sentence',
  );
  assert.notEqual(tip.content, middle.content, 'the routes must not collapse back to one sentence');
});

test('the shipped copy names the loss and offers the undo, in en and zh', async () => {
  // Prose pinned through the real catalog. Three claims are checked: the tip arm
  // says the commit's own changes go with it (the git2 adapter's `drop_commit`
  // spawns `git reset --hard <parent>` and its test asserts the file is gone); the
  // non-tip arm says the descendants are replayed without it; and both state the
  // app-level recovery affordance, which is real because `head_branch_guarded`
  // records a `DropCommit` undo entry and `restore_refs` checks the tree back out.
  const realT = (language: string): Translate => {
    const t = ((key: string, options?: Record<string, unknown>) =>
      String(i18n.t(key, options))) as Translate & { language: string };
    t.language = language;
    return t;
  };

  // Absence checks shared by both arms and both locales: the reassurance that got
  // this dialog written, and the file/count shapes the builder refuses to invent
  // (`CommitDto` carries no path list, and the engine refuses a dirty worktree).
  const lies = [
    /stay in the working tree/i,
    /kept in the working tree/i,
    /uncommitted changes/i,
    /\{\{count\}\}/,
    /\{\{paths?\}\}/,
  ];

  await changeLanguage('en-US');
  const en = (isTip: boolean) => commitDropConfirmCopy(realT('en-US'), { hash: HASH, isTip });
  assert.match(en(true).title, /1a2b3c4/, 'en names the commit in the title');
  assert.match(
    en(true).content,
    /removed together with the changes it introduced/i,
    'en tip arm: the changes go with the commit',
  );
  assert.match(
    en(false).content,
    /replayed without them/i,
    'en non-tip arm: descendants lose the changes too',
  );
  for (const isTip of [true, false]) {
    assert.match(
      en(isTip).content,
      /undo brings it back/i,
      `en discloses the undo affordance (isTip=${isTip})`,
    );
    assert.match(
      en(isTip).content,
      /operation history/i,
      `en names where the affordance survives the toast (isTip=${isTip})`,
    );
    assert.match(
      en(isTip).content,
      /refs have not moved/i,
      `en states the eligibility condition rather than a number (isTip=${isTip})`,
    );
    for (const lie of lies) {
      assert.ok(!lie.test(en(isTip).content), `"${lie}" is the class of claim this rewrite removed`);
    }
    // No invented bound: the toast window and the log retention both live in the
    // engine, and quoting either here would be a third copy of the number.
    assert.ok(
      !/\b30\b/.test(en(isTip).content),
      `en quotes no TTL number (isTip=${isTip}); the sentence names its condition instead`,
    );
  }

  await changeLanguage('zh-CN');
  const zh = (isTip: boolean) => commitDropConfirmCopy(realT('zh-CN'), { hash: HASH, isTip });
  assert.match(zh(true).title, /1a2b3c4/, 'zh names the commit in the title');
  assert.match(zh(true).content, /连同自己引入的改动一起被移除/, 'zh tip arm: the changes go with it');
  assert.match(zh(false).content, /被重放/, 'zh non-tip arm: descendants are replayed');
  assert.match(zh(false).content, /不含这些改动/, 'zh non-tip arm: replayed without the changes');
  for (const isTip of [true, false]) {
    assert.match(zh(isTip).content, /撤销可以把它找回/, `zh discloses the undo (isTip=${isTip})`);
    assert.match(zh(isTip).content, /操作历史/, `zh names the operation history (isTip=${isTip})`);
    assert.match(zh(isTip).content, /引用此后没有再变动/, `zh states the condition (isTip=${isTip})`);
    for (const lie of [/变更保留在工作区/, /未提交改动/]) {
      assert.ok(!lie.test(zh(isTip).content), `"${lie}" is the disproved reassurance`);
    }
    assert.ok(!/\b30\b/.test(zh(isTip).content), `zh quotes no TTL number (isTip=${isTip})`);
  }

  await changeLanguage('en-US');
});
