/**
 * Unit tests for the i18n engine (src/i18n/index.ts) as the app actually uses
 * it: i18next against the merged screen+engine catalog. These pin the three
 * behaviors the persistence rules depend on:
 *
 * 1. Translating is a point-in-time snapshot. A string produced by `t()` is
 *    plain text; switching the language afterwards must never rewrite it.
 *    (This is why persisted state stores keys + params, not translated text.)
 * 2. A missing key renders the key itself — the documented fallback
 *    (scripts/check-i18n.mjs header): a missing entry shows up on screen as
 *    `context.openEditorDisabled`, which is loud on purpose.
 * 3. A missing interpolation parameter leaves the raw `{{param}}` token in
 *    place rather than blanking it — so a key/params mismatch is visible,
 *    mirroring decision 2 on the parameter axis.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { testStorage } from '../__tests__/harness.mjs';
import { changeLanguage, detectLanguage, i18n, nextLanguage } from '../i18n/index';
import { resources } from '../i18n/resources';

test('i18n: missing keys fall back to the key itself, both directions of the merge', async () => {
  await changeLanguage('en-US');
  // Screen-catalog namespace, absent key: the key itself renders (documented).
  // Both halves are split so scripts/check-i18n.mjs does not scan them as a
  // referenced key — this value exists precisely to be missing.
  const absentKey = 'log.' + 'no_such_key_here';
  assert.equal(i18n.t(absentKey), absentKey);
  // Engine-catalog namespace merged at module load: present and reachable.
  assert.equal(
    i18n.t('recovery.none'),
    'There is no safe automatic fix for this failure',
  );
});

test('i18n: an already-produced string is a snapshot — language switching never rewrites it', async () => {
  await changeLanguage('en-US');
  const english = String(i18n.t('log.resetTitle', { hash: 'abc1234' }));
  assert.equal(english, 'Reset current branch to abc1234?');

  // Simulate what a persisted record holds: the finished sentence, captured at
  // creation time. After the user switches the whole UI to Chinese afterwards,
  // the old string must still be exactly what it was.
  await changeLanguage('zh-CN');
  const chinese = String(i18n.t('log.resetTitle', { hash: 'abc1234' }));
  assert.notEqual(chinese, english);
  assert.equal(english, 'Reset current branch to abc1234?');
  // And a key + params pair captured instead of text re-renders live (the
  // pattern every store persists): same key, new language, new sentence.
  assert.match(chinese, /abc1234/);
});

test('i18n: interpolation — missing params stay visible, extra params are ignored, plurals resolve', async () => {
  await changeLanguage('en-US');
  // No params at all: the token survives untranslated — a param bug is loud.
  assert.equal(i18n.t('log.resetTitle'), 'Reset current branch to {{hash}}?');
  // Extra params are simply unused.
  assert.equal(i18n.t('log.resetTitle', { hash: 'h1', unused: 'x' }), 'Reset current branch to h1?');
  // Plural stems resolve through the _one/_other suffixed catalog forms.
  assert.equal(i18n.t('log.changedFiles', { count: 1 }), 'Changed file (1)');
  assert.equal(i18n.t('log.changedFiles', { count: 2 }), 'Changed files (2)');
});

test('i18n: engine copy is merged under BOTH locales, not just the fallback', async () => {
  // withEngineMessages merges each locale separately (i18n/index.ts); a zh-CN
  // render of an engine-only key proves the merge is not a side effect of the
  // en-US fallback. The catalogs are kept disjoint on purpose (the shadow gate
  // in scripts/check-i18n.mjs fails on any key screen copy would shadow), so
  // this asserts engine reachability per locale rather than override order.
  await changeLanguage('zh-CN');
  assert.equal(i18n.t('recovery.none'), '该故障没有安全的自动修复方式');
  await changeLanguage('en-US');
  assert.equal(i18n.t('recovery.none'), 'There is no safe automatic fix for this failure');
});

test('i18n: changeLanguage persists the choice and detectLanguage reads it back; nextLanguage rotates', async () => {
  changeLanguage('zh-CN');
  assert.equal(testStorage.getItem('ai-git.language'), 'zh-CN');
  assert.equal(detectLanguage(), 'zh-CN');
  assert.equal(document.documentElement.lang, 'zh-CN');
  changeLanguage('en-US');
  assert.equal(detectLanguage(), 'en-US');
  // An unusable stored value is ignored, and detection falls back to navigator
  // (Node's navigator.language decides, which differs across machines — the
  // contract tested here is "it returns a shipped language"). The catalog is
  // the referee: every key of resources.ts is a storable, detectable code.
  const shipped = Object.keys(resources);
  assert.ok(shipped.length >= 2, 'the catalog must ship at least two locales');
  for (const code of [...shipped, 'xx-XX']) {
    testStorage.setItem('ai-git.language', code);
    assert.ok(shipped.includes(detectLanguage()), `stored ${code} must resolve to a shipped locale`);
  }
  // The rotate walks the catalog in order and wraps: from every shipped code,
  // nextLanguage returns the next one, and the last returns to the first.
  for (let i = 0; i < shipped.length; i += 1) {
    assert.equal(nextLanguage(shipped[i] as never), shipped[(i + 1) % shipped.length]);
  }
});
