/**
 * Contract guards for DESIGN.md 2.14.4 「模板命令执行前展示完整命令」 reporting
 * half, and 4.10 「绝不在不受信仓库执行」's read refusals: one pure classifier
 * (`lib/toolErrorNotice.ts`) decides what the one-line external-tool notice
 * prints, and both hook files call it. What each test defends, and the plausible
 * edit it catches:
 *
 * 1. **The two `context` families stay apart.** Every `tools.*` refusal used to be
 *    rendered as "the engine's context is the setting to fix" because that was the
 *    only family. The staging read (2.9.x content gate) added refusals whose
 *    context is a path and a size pair; a notice that translates those prints an
 *    untranslated key and, worse, sends the user to a settings field that is
 *    already correct.
 * 2. **A size-bearing sentence gets its numbers.** `tools.staged_oversized` says
 *    「超出本应用读取的大小（{{context}}）」. The interpolation rides the classifier's
 *    output, not a call-site literal, so both hook files get it and neither can
 *    forget it — `check-i18n.mjs` proves the placeholder *exists*, nothing else
 *    proves it is filled.
 * 3. **The settings button tracks fixability, not prefix.** A read refusal offers
 *    no settings button; a failed spawn does, even though its context is data.
 * 4. **An unclassified key defaults to the honest branch.** Adding a refusal on the
 *    Rust side must not silently acquire a placeholder it does not have or a button
 *    that fixes the wrong thing.
 * 5. **The classified list matches the catalog.** The setting family is enumerated
 *    here as Rust string literals with no type or build-time link to
 *    `engineMessages.ts` or to `core/src/domain/tools.rs`; a rename on either side
 *    degrades the notice with no compiler complaint. This test reads the module's
 *    own source (rather than restating the keys) and cross-checks both locales.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { toolNotice, toolNoticeOf } from '../toolErrorNotice';
import { engineMessages } from '../../i18n/engineMessages';

const read = (rel: string) => fs.readFileSync(path.resolve(import.meta.dirname, '../../../..', rel), 'utf8');

/** Identity translator: the key comes back, so the test pins which key and params each branch picks. */
const t = (key: string, params?: { context?: string }): string =>
  params?.context === undefined ? key : `${key}<context=${params.context}>`;

test('a broken setting names the setting and offers the tools page', () => {
  // `context` is a message key in this family, so it is translated rather than
  // shown. The value is a real `ToolKind::settings_key()` answer.
  const notice = toolNotice(t, 'tools.not_configured', 'tools.diff_tool');
  assert.equal(notice.description, 'tools.diff_tool');
  assert.equal(notice.offersSettings, true);
  // The setting-name sentences have no `{{context}}`; passing the setting key as an
  // interpolation value would be the same mistake in the other direction.
  assert.equal(notice.messageParams, undefined);

  // A real template failure is an error; nothing is broken when the tool is simply
  // unset — the user is choosing, not recovering, so only that one stays a warning.
  assert.equal(notice.isWarning, true);
  assert.equal(toolNotice(t, 'tools.template_invalid', 'tools.diff_tool').isWarning, false);

  // A refusal with nothing to name still offers the page: the family is defined by
  // what the fix is, and an empty context must not raise on the description line.
  const silent = toolNotice(t, 'tools.template_invalid', null);
  assert.equal(silent.description, undefined);
  assert.equal(silent.offersSettings, true);
});

test('a data context is shown as reported, and fills the sentence that asks for it', () => {
  // The command line the user just confirmed (2.10.4). Re-rendering it as a setting
  // name would drop the one fact they need, so it is printed verbatim — but the
  // tools page is still where that program is configured.
  const spawn = toolNotice(t, 'tools.launch_failed', 'beyondcompare {local} {remote}');
  assert.equal(spawn.description, 'beyondcompare {local} {remote}');
  assert.equal(spawn.offersSettings, true);

  // The staging read's two refusals. Neither is fixable on the tools page: one is
  // the wrong kind of path, the other is a file that is what it says and too big.
  const notFile = toolNotice(t, 'tools.staged_not_file', 'docs/diagram');
  assert.equal(notFile.description, 'docs/diagram');
  assert.equal(notFile.offersSettings, false);

  const oversized = toolNotice(t, 'tools.staged_oversized', 'data/big.csv: 3.2 GiB / 1.0 GiB');
  assert.deepEqual(oversized.messageParams, { context: 'data/big.csv: 3.2 GiB / 1.0 GiB' });
  assert.equal(oversized.offersSettings, false);
  assert.equal(oversized.description, 'data/big.csv: 3.2 GiB / 1.0 GiB');

  // `toolNoticeOf` is the entry point both hooks use; it must not lose the pair.
  assert.deepEqual(
    toolNoticeOf(t, { code: 'tools', messageKey: 'tools.staged_oversized', context: 'a: 1 / 2 bytes' })
      .messageParams,
    { context: 'a: 1 / 2 bytes' },
  );
});

test('an unclassified tools key defaults to data, and a non-tools key claims no fix', () => {
  // The default matters more than the two lists: a refusal added in Rust lands here
  // until someone classifies it, and the safe rendering is "show what was reported".
  // `__unknown__` is the i18n gate's probe marker (UNKNOWN_MARKER), so the literal
  // below stands for a key this build has no copy for — the loud-fallback case.
  const future = toolNotice(t, 'tools.__unknown__.some_new_refusal', 'whatever the engine sent');
  assert.equal(future.description, 'whatever the engine sent');
  assert.equal(future.offersSettings, false);

  // A failure from the same lane that is not the tool lane's own vocabulary:
  // `plan_error` turns a path the view can no longer address into
  // `error.invalid_path`, and that reaches this same catch. No description line
  // (nothing was classified) and no settings button.
  const other = toolNotice(t, 'error.invalid_path', 'src/deleted-elsewhere.ts');
  assert.equal(other.description, undefined);
  assert.equal(other.offersSettings, false);
  // Still interpolated, though: an unknown key with a `{{context}}` would otherwise
  // print the placeholder, and one without ignores the value outright.
  assert.deepEqual(other.messageParams, { context: 'src/deleted-elsewhere.ts' });

  assert.deepEqual(toolNotice(t, 'error.invalid_path', null), {
    description: undefined,
    offersSettings: false,
    messageParams: undefined,
    isWarning: false,
  });
});

test('the setting family matches the engine catalog in both locales', () => {
  const source = read('ui/src/lib/toolErrorNotice.ts');
  const block = /const SETTING_KEY_CONTEXT[^=]*= new Set\(\[([\s\S]*?)\]\);/.exec(source);
  assert.ok(block, 'the setting family must stay an explicit literal list — this test reads it');
  const keys = [...block![1].matchAll(/'(tools\.[a-z_]+)'/g)].map((m) => m[1]);
  assert.ok(keys.length >= 4, 'expected the four ToolLaunchError keys, found ' + keys.length);

  // Harvested from the Rust enum rather than restated: `ToolLaunchError::message_key`
  // is the producer, and a key here that it no longer emits would keep its settings
  // button for a refusal that cannot occur.
  const rust = read('core/src/domain/tools.rs');
  const emitted = new Set([...rust.matchAll(/=> "(tools\.[a-z_]+)"/g)].map((m) => m[1]));

  for (const key of keys) {
    assert.ok(emitted.has(key), `${key} is classified as a setting but no Rust arm emits it`);
    const leaf = key.slice('tools.'.length);
    for (const locale of Object.keys(engineMessages)) {
      const entry = (engineMessages as unknown as Record<string, Record<string, Record<string, string>>>)[locale]
        .tools;
      assert.ok(entry, `engine copy has no tools namespace (${locale})`);
      assert.equal(typeof entry[leaf], 'string', `engine copy missing for ${key} (${locale})`);
      // A setting-name sentence must not also interpolate: the description line is
      // the only place the key appears, and the message would print the placeholder.
      assert.equal(
        entry[leaf].includes('{{context}}'),
        false,
        `${key} (${locale}) is classified as a setting name but carries {{context}}`,
      );
    }
  }

  // The mirror direction, over the whole namespace: any tools sentence with a
  // `{{context}}` must reach the data branch, or its numbers never appear.
  for (const [locale, block2] of Object.entries(
    engineMessages as unknown as Record<string, { tools?: Record<string, string> }>,
  )) {
    for (const [leaf, sentence] of Object.entries(block2.tools ?? {})) {
      if (!sentence.includes('{{context}}')) continue;
      const notice = toolNotice(t, `tools.${leaf}`, 'a: 1 / 2 bytes');
      assert.deepEqual(
        notice.messageParams,
        { context: 'a: 1 / 2 bytes' },
        `tools.${leaf} (${locale}) interpolates {{context}} but is classified as a setting name`,
      );
    }
  }

  // The `context` of the setting family is itself a key, so its copy has to exist
  // too — otherwise the description line is the bare leaf it started as, which is
  // the exact failure mode the banner test exists for on the settings side.
  const settingsKeys = new Set([...rust.matchAll(/ToolKind::\w+ => "(tools\.[a-z_]+)"/g)].map((m) => m[1]));
  assert.equal(settingsKeys.size, 4, 'expected one settings key per tool kind');
  for (const key of settingsKeys) {
    const leaf = key.slice('tools.'.length);
    for (const locale of Object.keys(engineMessages)) {
      const entry = (engineMessages as unknown as Record<string, Record<string, Record<string, string>>>)[locale]
        .tools;
      assert.equal(typeof entry[leaf], 'string', `the notice would print a bare ${key} (${locale})`);
    }
  }
});

test('both tool hooks route through the classifier instead of restating the rule', () => {
  // The notice lives in two files on purpose (different call shapes and copy), so
  // the one question they share has exactly one answer or they drift.
  for (const rel of ['ui/src/lib/externalRoles.tsx', 'ui/src/lib/openEditor.tsx']) {
    const source = read(rel);
    assert.match(source, /toolNoticeOf\(/, `${rel} must classify through toolErrorNotice`);
    assert.equal(
      /apiError\.context\s*\?\s*t\(/.test(source),
      false,
      `${rel} still translates an ApiError context directly — that is the setting-key assumption`,
    );
    assert.match(source, /btn: notice\.offersSettings/, `${rel} must gate the settings button`);
  }
});
