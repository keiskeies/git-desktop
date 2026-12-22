/**
 * Contract guards for the `{{context}}` interpolation (DESIGN.md 2.12.1, 第 90 轮).
 *
 * Ten engine copy keys carry a `{{context}}` the guard fills with the one number
 * (or path) it can honestly state before it refuses — the hard-reset row count,
 * the skip/abort foreign-work count, the history-order ceiling and stale count,
 * the window limit, the settings/file byte caps, the LFS offender name. i18next
 * with the default `skipOnVariables: true` renders an unfilled placeholder
 * **verbatim**, so a refusal rendered through a bare `t(key, { defaultValue: key })`
 * reaches the user as "throws away  of your uncommitted changes" with a literal
 * `{{context}}` in it — the exact bug class `toolErrorNotice.ts` documents for the
 * tool lane and `repoOps.messageParamsOf` now owns for every other error surface.
 *
 * Why a test instead of a lint: `check-i18n.mjs` proves the placeholder *exists*
 * in the catalog and `check-pseudolocale.mjs` passes `{{…}}` through byte-identical
 * (toolErrorNotice.test.ts records both) — neither can see whether the call site
 * supplies the value. The inventory tests below are the only place on disk that
 * joins "this copy has a hole" to "this renderer fills it".
 *
 * What each test defends:
 * 1. the token inventory — exactly these ten keys, identical in both shipped
 *    locales. A new `{{context}}` copy turns this red on purpose: the author must
 *    then thread `messageParamsOf` (or an explicit `context`) into every surface
 *    that can render the new key and add the key here;
 * 2. `messageParamsOf`'s contract — a refusal's context rides through, a
 *    context-less failure spreads nothing (not `{ context: undefined }`, which
 *    would make `undefined` ride into interpolation as the string "undefined"
 *    under some i18next configurations);
 * 3. the real catalog renders every token-bearing copy with the number filled,
 *    in en and zh — and the negative control proves the assertion would have
 *    caught the original bug (rendered WITHOUT params, the literal token is
 *    exactly what ships).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { availableLanguages, i18n, changeLanguage } from '../../i18n/index';
import { engineMessages } from '../../i18n/engineMessages';
import { messageParamsOf } from '../repoOps';

/**
 * The ten keys as of 第 90 轮, with the surface that threads the value. A new
 * entry here means a new refusal copy: the renderer column is the promise that
 * the sentence never reaches a user half-filled.
 */
const TOKEN_KEYS = [
  // Launch lane: `App.tsx` launch notice and `RepoTabStrip` pass `context` straight
  // off the ApiError (they dispatch the window open themselves).
  'error.window_limit',
  'error.window_open_failed',
  // History lane: raised by `apply_history_op` for cherry-pick / revert, both
  // dispatched through `CommitListPane.runAction`'s catch.
  'history_order.too_far',
  'history_order.stale_selection',
  // LFS lane: `LfsDialogs` passes the offender path on both renders.
  'lfs.plan.unaddressable_scope',
  // Rebase lane: `conflictOps.reportFailure` (banner + commit-node menu share it).
  'rebase.skip_drops_unrelated_work',
  'rebase.abort_drops_unrelated_work',
  // Reset lane: `CommitListPane.runAction` and `ReflogDialog`'s reset catch.
  'reset.hard_drops_work',
  // Settings lane: the store keeps `errorContext`; dialog line, save toast and
  // document banner all render it.
  'settings.over_cap',
  // Tool lane: `toolErrorNotice.toolNotice` (the pattern every lane above copies).
  'tools.staged_oversized',
].sort();

/** Dotted paths of every string in a locale tree that contains the placeholder. */
function tokenPaths(locale: keyof typeof engineMessages): string[] {
  const found: string[] = [];
  const walk = (node: unknown, prefix: string) => {
    if (typeof node === 'string') {
      if (node.includes('{{context}}')) found.push(prefix);
      return;
    }
    if (typeof node === 'object' && node !== null) {
      for (const [key, value] of Object.entries(node)) {
        walk(value, prefix ? `${prefix}.${key}` : key);
      }
    }
  };
  walk(engineMessages[locale], '');
  return found.sort();
}

test('the `{{context}}` inventory is exactly the ten threaded keys, in both locales', () => {
  // The catalog is walked through the live import, but the locale split is read
  // off the source: `withEngineMessages` merges engine keys into the UI catalog,
  // and walking the merged object would let a UI-locale key slip into an
  // engine-only assertion. The file has exactly two top-level locale blocks.
  for (const locale of availableLanguages) {
    assert.deepEqual(
      tokenPaths(locale),
      TOKEN_KEYS,
      `${locale}: a copy with {{context}} must have its renderer listed in TOKEN_KEYS`,
    );
  }
});

test('the placeholder survives as a literal when params are not passed (why the threading exists)', async () => {
  await changeLanguage('en-US');
  // Negative control, the `门禁必须自证会红` shape applied to a unit test: with
  // i18next's default `skipOnVariables`, an unthreaded render ships the raw token.
  // If this assertion ever goes green-by-change (i18next starts blanking it),
  // the threading below stays correct but this file's premise needs re-reading.
  const bare = String(i18n.t('reset.hard_drops_work', { defaultValue: 'reset.hard_drops_work' }));
  assert.ok(bare.includes('{{context}}'), 'unthreaded copy must render the raw placeholder');
  assert.ok(!bare.includes('3'), 'and therefore names no row count');
});

test('messageParamsOf carries the refusal number and spreads nothing otherwise', () => {
  const refusal = { code: 'E_RESET_GUARD', messageKey: 'reset.hard_drops_work', context: '3' };
  assert.deepEqual(messageParamsOf(refusal), { context: '3' });
  // A context-less failure must not even appear to interpolate: `{ context:
  // undefined }` is not the same object as nothing after a spread, and i18next
  // treats a present-but-undefined variable differently across versions. The key
  // is a real tokenless one (`reset.failed`) because check-i18n audits the test
  // sources too — an invented key is a finding, and a real tokenless key is also
  // the honest shape of the case.
  assert.equal(
    messageParamsOf({ code: 'E_RESET_FAILED', messageKey: 'reset.failed' }),
    undefined,
  );
  assert.equal(messageParamsOf(new Error('plain')), undefined);
});

test('every token-bearing copy renders the number in en and zh through the real catalog', async () => {
  const params = messageParamsOf({ code: 'X', messageKey: 'x', context: '3' });
  for (const language of availableLanguages) {
    await changeLanguage(language);
    for (const key of TOKEN_KEYS) {
      const rendered = String(i18n.t(key, { defaultValue: key, ...params }));
      assert.ok(!rendered.includes('{{'), `${language}/${key}: unfilled placeholder`);
      assert.ok(rendered.includes('3'), `${language}/${key}: the row count is missing`);
    }
  }
  await changeLanguage('en-US');
});

test('the renderers that can receive these keys keep threading the value', () => {
  // Source-level pin (the `bootstrapScope.test.ts` precedent): the five surfaces
  // audited on 第 90 轮 stay threaded. Deleting a thread is silent in every other
  // gate — tsc passes, the copy still resolves, only the number vanishes.
  const read = (...parts: string[]) =>
    fs.readFileSync(path.resolve(import.meta.dirname, '../..', ...parts), 'utf8');
  assert.match(read('lib', 'conflictOps.ts'), /messageParamsOf\(failure\)/);
  assert.match(read('components', 'log', 'CommitListPane.tsx'), /messageParamsOf\(failure\)/);
  assert.match(read('components', 'log', 'ReflogDialog.tsx'), /messageParamsOf\(failure\)/);
  assert.match(read('components', 'settings', 'SettingsDialog.tsx'), /context: errorContext/);
  assert.match(read('components', 'shell', 'SettingsDocumentBanner.tsx'), /context: errorContext/);
  assert.match(read('lib', 'toolErrorNotice.ts'), /\{ context \}/);
});
