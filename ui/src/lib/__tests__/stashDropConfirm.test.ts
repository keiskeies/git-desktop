// Round 86: the stash-drop confirmation must disclose what the drop destroys and
// that this app offers no way back — the copy lives in exactly one place
// (lib/stashOps.ts stashDropConfirmCopy) and this file is what pins it. The
// assertions ride the resetOps.test.ts / branchDeleteForce.test.ts convention: an
// identity translator that echoes the key and its parameters, so the test pins
// WHICH key each arm renders with WHICH real data instead of restating prose and
// drifting with it.
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { i18n, changeLanguage } from '../../i18n/index';
import type { Translate } from '../editGuard';
import { stashDropConfirmCopy } from '../stashOps';

/**
 * Identity translator: every returned string carries the catalog key plus the
 * interpolated values, so a failure names the exact arm and the exact data that
 * went wrong. Only the parameters this builder actually passes are echoed.
 */
function makeT(language = 'en-US') {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>): string => {
    calls.push({ key, options });
    const parts: string[] = [];
    if (typeof options?.selector === 'string') parts.push(`selector=${options.selector}`);
    if (typeof options?.message === 'string') parts.push(`message=${options.message}`);
    return parts.length > 0 ? `${key}<${parts.join(' ')}>` : key;
  }) as Translate & { language?: string };
  t.language = language;
  return { t, calls };
}

const SELECTOR = 'stash@{2}';
const MESSAGE = 'wip on the report split';

test('the drop dialog spreads exactly the five confirm fields the pane used to hand-write', () => {
  const { t, calls } = makeT();
  const copy = stashDropConfirmCopy(t, { selector: SELECTOR, message: MESSAGE });
  assert.equal(copy.title, `stash.dropTitle<selector=${SELECTOR}>`);
  assert.deepEqual(Object.keys(copy).sort(), [
    'cancelText',
    'content',
    'okButtonProps',
    'okText',
    'title',
  ]);
  assert.equal(copy.okText, 'stash.drop');
  assert.equal(copy.cancelText, 'context.cancel');
  // Loss without an engine-side refusal: the button is styled dangerous on every arm.
  assert.deepEqual(copy.okButtonProps, { danger: true });
  // The selector is the only parameter title and body carry; the entry message is
  // data, so it rides the message line and nothing else.
  assert.deepEqual(
    calls.map((call) => call.key),
    ['stash.dropTitle', 'stash.dropBody', 'stash.dropMessage', 'stash.drop', 'context.cancel'],
  );
  assert.deepEqual(calls.find((call) => call.key === 'stash.dropBody')?.options, {
    selector: SELECTOR,
  });
  assert.deepEqual(calls.find((call) => call.key === 'stash.dropMessage')?.options, {
    message: MESSAGE,
  });
});

test('the body leads with the loss sentence and the entry message keeps its place', () => {
  // The old dialog was `content: entry.message` — identified the entry, said
  // nothing about the cost. The builder composes both facts into one string the
  // way resetOps joins body and notice, message last.
  const { t } = makeT();
  const copy = stashDropConfirmCopy(t, { selector: SELECTOR, message: MESSAGE });
  assert.equal(
    copy.content,
    `stash.dropBody<selector=${SELECTOR}> stash.dropMessage<message=${MESSAGE}>`,
  );
});

test('an empty or blank message drops the message line instead of dangling a label', () => {
  // Reachable: stash push takes free text and may hand back "" (the engine stores
  // what git's stash message field carries). A bare 「Stash message:」 teaches
  // users the label is noise.
  for (const message of ['', '   ']) {
    const { t, calls } = makeT();
    const copy = stashDropConfirmCopy(t, { selector: SELECTOR, message });
    assert.equal(copy.content, `stash.dropBody<selector=${SELECTOR}>`, JSON.stringify(message));
    assert.ok(
      !calls.some((call) => call.key === 'stash.dropMessage'),
      `blank message ${JSON.stringify(message)} must render no message line`,
    );
  }
});

test('the shipped copy says the entry leaves the stash list and promises no recovery, in en and zh', async () => {
  // Prose pinned through the real catalog: the dialog's whole job is these two
  // disclosures — what is destroyed (removed from the stash list, changes go with
  // it) and the recovery truth (the app hands nothing back). Both claims trace to
  // `.tmp/r86-stashdrop.log` on git 2.56.0.windows.2; the copy walks the same
  // tightrope as the branch force-delete body, so the "no promise" side is
  // checked by absence of every recovery-promise phrasing and by the presence of
  // the app-level no-way-back clause, never by the word "unrecoverable" the
  // measurements would not support.
  const realT = (language: string): Translate => {
    const t = ((key: string, options?: Record<string, unknown>) =>
      String(i18n.t(key, options))) as Translate & { language: string };
    t.language = language;
    return t;
  };

  await changeLanguage('en-US');
  const en = stashDropConfirmCopy(realT('en-US'), { selector: SELECTOR, message: MESSAGE });
  // The brace escapes matter: unescaped, `@{2}` is a regex quantifier, not the
  // literal selector text the title carries.
  assert.match(en.title, /stash@\{2\}/, 'en names the entry in the title');
  assert.match(en.content, /removed from the stash list/i, 'en says what happens to the entry');
  assert.match(en.content, /changes it saved go with it/i, 'en says the saved changes go too');
  assert.match(
    en.content,
    /no ref points at it anymore, so it stops being reachable by name/i,
    'en states the ref truth without claiming permanence',
  );
  assert.match(
    en.content,
    /this app will not offer a way to bring it back/i,
    'en discloses the app-level no-way-back',
  );
  assert.match(en.content, new RegExp(MESSAGE), 'en still shows the entry message');
  for (const promise of [/can be recovered/i, /can still be recovered/i, /is recoverable/i]) {
    assert.ok(!promise.test(en.content), `"${promise}" promises a recovery the app cannot honour`);
  }
  for (const claim of [/permanently deleted/i, /gone forever/i, /erased immediately/i]) {
    assert.ok(!claim.test(en.content), `"${claim}" claims a permanence the measurements refute`);
  }

  await changeLanguage('zh-CN');
  const zh = stashDropConfirmCopy(realT('zh-CN'), { selector: SELECTOR, message: MESSAGE });
  assert.match(zh.title, /stash@\{2\}/, 'zh names the entry in the title');
  assert.match(zh.content, /将从贮藏列表中移除/, 'zh says what happens to the entry');
  assert.match(zh.content, /改动也随之移除/, 'zh says the saved changes go too');
  assert.match(zh.content, /不再有引用指向它/, 'zh states the ref truth without claiming permanence');
  assert.match(zh.content, /无法再按名字被访问/, 'zh says the commit stops being reachable by name');
  assert.match(zh.content, /不会提供把它找回的途径/, 'zh discloses the app-level no-way-back');
  assert.match(zh.content, new RegExp(MESSAGE), 'zh still shows the entry message');
  // The negated 「不会提供…找回」 is the disclosure; a bare promise would read as
  // 可以找回 / 能够恢复 on its own.
  for (const promise of [/可以找回/, /能够恢复/, /随时恢复/]) {
    assert.ok(!promise.test(zh.content), `"${promise}" promises a recovery the app cannot honour`);
  }

  await changeLanguage('en-US');
});
