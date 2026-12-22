// Round 86: the 「Remove remote」 dialog disclosed only the remote-tracking refs
// while `git remote remove` also deletes every branch.<b>.remote/branch.<b>.merge
// pointing at the remote (measured in `.tmp/r86c-copy/rmtree-probe2/`: afterwards
// `feat@{upstream}` prints 「no upstream configured」, rc 128), and one surface
// drew the raw URL as the whole body. The copy now lives in one builder
// (`lib/remoteOps.ts`) shared by the manager dialog and the log pane, so the two
// cannot drift; this file pins the builder's key sequence and the shipped prose.
// Assertions ride the `commitDropConfirm.test.ts` convention: an identity
// translator echoing key + parameters pins WHICH key renders with WHICH data,
// and the prose test reads the real catalogs for both locales.
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { i18n, changeLanguage } from '../../i18n/index';
import type { Translate } from '../editGuard';
import { removeRemoteConfirmCopy } from '../remoteOps';

/**
 * Identity translator: every returned string carries the catalog key plus the
 * interpolated values, so a failure names the exact key and the exact data that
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

test('the dialog spreads exactly the five confirm fields and always styles the button dangerous', () => {
  const { t, calls } = makeT();
  const copy = removeRemoteConfirmCopy(t, { name: 'origin' });
  assert.deepEqual(
    Object.keys(copy).sort(),
    ['cancelText', 'content', 'okButtonProps', 'okText', 'title'],
    'the builder hands modal.confirm exactly the copy fields',
  );
  assert.equal(copy.title, 'remotes.removeTitle<name=origin>', 'only the name rides the title');
  assert.equal(copy.content, 'remotes.removeBody remotes.removeSurvives', 'loss sentence, then reassurance');
  assert.equal(copy.okText, 'remotes.remove');
  assert.equal(copy.cancelText, 'context.cancel');
  // The verb deletes refs and config with no undo record (`with_session`, no
  // UndoKind remote variant), so there is no non-dangerous arm to drift into.
  assert.deepEqual(copy.okButtonProps, { danger: true });
  // Key sequence in emission order: a swap of either body key, of `remotes.remove`
  // or of `context.cancel` has to fail here rather than silently rejoin two
  // different sentences on the two surfaces.
  assert.deepEqual(
    calls.map((call) => call.key),
    ['remotes.removeTitle', 'remotes.removeBody', 'remotes.removeSurvives', 'remotes.remove', 'context.cancel'],
  );
});

test('the name is the only fact the copy carries', () => {
  // The type already refuses more (`RemoveRemoteConfirmFacts` has one field);
  // this pins the runtime half: the title call receives exactly `{ name }`, so
  // a later edit cannot start echoing a URL (the manager dialog's old "body")
  // or a branch count neither surface holds (RemoteEntryDto carries
  // name/url/credentialsEmbedded only — no branch data to count from).
  const { t, calls } = makeT();
  removeRemoteConfirmCopy(t, { name: 'origin' });
  const title = calls.find((call) => call.key === 'remotes.removeTitle');
  assert.deepEqual(title?.options, { name: 'origin' });
  for (const call of calls) {
    assert.ok(!('url' in (call.options ?? {})), `${call.key} must not receive a URL`);
    assert.ok(!('count' in (call.options ?? {})), `${call.key} must not receive a count`);
  }
});

test('the shipped copy names the config sweep and the measured survivals, in en and zh', async () => {
  const realT = (language: string): Translate => {
    const t = ((key: string, options?: Record<string, unknown>) =>
      String(i18n.t(key, options))) as Translate & { language: string };
    t.language = language;
    return t;
  };

  await changeLanguage('en-US');
  const en = removeRemoteConfirmCopy(realT('en-US'), { name: 'origin' });
  assert.match(en.title, /origin/, 'en names the remote in the title');
  // What goes — the disclosure the old body hid (measured: branch.feat.* config
  // entries deleted, `feat@{upstream}` rc 128):
  assert.match(en.content, /its URL and fetch configuration/i, 'en names the remote config itself');
  assert.match(en.content, /remote-tracking branches/i, 'en keeps the tracking-ref disclosure');
  assert.match(en.content, /upstream tracking configuration/i, 'en names the config sweep');
  assert.match(en.content, /every local branch that tracked it/i, 'en scopes the sweep to tracking branches');
  // What survives — every clause measured (tips identical; branch.other.* verbatim;
  // `other@{upstream}` → `backup/other` rc 0; GIT_TRACE no-spawn in cli.rs):
  assert.match(en.content, /Local branches and their commits are untouched/i, 'en: tips survive');
  assert.match(en.content, /different remote keep their upstream/i, 'en: cross-remote reassurance');
  assert.match(en.content, /nothing is sent to the server/i, 'en: the verb is local-only');
  // Absence checks: no undo claim (no oplog record exists to offer), no invented
  // branch count (no digit appears anywhere in the two sentences).
  assert.ok(!/undo/i.test(en.content), 'en offers no undo for a verb with no undo lane');
  assert.ok(!/\d/.test(en.content), 'en quotes no count; the sentence names the class instead');

  await changeLanguage('zh-CN');
  const zh = removeRemoteConfirmCopy(realT('zh-CN'), { name: 'origin' });
  assert.match(zh.title, /origin/, 'zh names the remote in the title');
  assert.match(zh.content, /地址与抓取配置/, 'zh names the remote config itself');
  assert.match(zh.content, /远程跟踪分支/, 'zh keeps the tracking-ref disclosure');
  assert.match(zh.content, /上游跟踪配置/, 'zh names the config sweep');
  assert.match(zh.content, /所有以它为上游的本地分支/, 'zh scopes the sweep to tracking branches');
  assert.match(zh.content, /本地分支及其提交不受影响/, 'zh: tips survive');
  assert.match(zh.content, /跟踪其他远程的分支仍保留各自的上游/, 'zh: cross-remote reassurance');
  assert.match(zh.content, /不会向服务器发送任何内容/, 'zh: the verb is local-only');
  assert.ok(!/撤销/.test(zh.content), 'zh offers no undo for a verb with no undo lane');
  assert.ok(!/\d/.test(zh.content), 'zh quotes no count; the sentence names the class instead');

  await changeLanguage('en-US');
});
