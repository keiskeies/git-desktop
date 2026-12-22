/**
 * The settings-document banner (DESIGN.md 2.13.1 「配置损坏时提示并可重置」 extended
 * to every refusal, D128): one pure predicate, five mount points, and a
 * three-language copy contract. What these tests pin, and the plausible edit each
 * one catches:
 *
 * 1. **The visibility rule, including the dismissal.** `settingsBannerReason` is the
 *    only answer to "does this banner occupy a grid row?", and both callers read it.
 *    A `boolean` would let `App.tsx` reserve an `auto` row that the component then
 *    declines to fill — a permanent empty strip, the failure `trustBannerVisible`
 *    already exists to prevent.
 * 2. **Dismissal is per-error and session-scoped.** A boolean dismissal mutes the
 *    *next*, different refusal (a truncated file dismissed at startup would also hide
 *    "this document carries a newer schema"), and a persisted dismissal writes to the
 *    one document this banner reports as unreadable.
 * 3. **The over-cap key survives the language boundary.** The engine emits a message
 *    *key* (`SETTINGS_OVER_CAP_KEY` in core/src/settings.rs) plus a size pair as
 *    `context`; `settings.over_cap` is the only copy that sentence has. Nothing in the
 *    toolchain connects the Rust constant to the catalog: `check-i18n.mjs` harvests
 *    engine keys by literal shape and cannot see a `pub const`, so a rename on either
 *    side silently degrades the banner to a bare key. This test reads the Rust file
 *    rather than restating the string, because a copy here drifts the same way — and it
 *    checks the banner's own call passes `errorContext`, since a key with copy but no
 *    interpolation prints the placeholder.
 * 4. **Engine and screen copy stay disjoint.** `check-i18n.mjs` fails the *build* on
 *    any overlap between an engine leaf and a screen leaf, so the banner's own lines
 *    deliberately avoid the engine's leaf name. Pinning that keeps the next
 *    `document…` key from being added under a name the engine already owns — a failure
 *    that would otherwise surface as a red CI job rather than as a design note.
 * 5. **Every branch that mounts the banner gives it a row.** Three branches swap
 *    `grid-template-rows` outright (`.is-restoring` / `.is-invalid-repo` /
 *    `.is-welcome`) and two build their rows inline (`detachedRows` /
 *    `workspaceRows`). A fifth mount without a row, or a row without a stylesheet
 *    rule, is a banner rendered *under* the content or in a zero-height track — and
 *    `check-styles.mjs` does not check bare `is-*` hooks, so nothing else connects
 *    them.
 * 6. **Every key the component prints exists in both locales.** Same posture as
 *    `worktreeDirty.test.ts`: the catalog gate proves completeness for keys it can
 *    resolve, this proves the component points at leaves that are actually there.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { settingsBannerReason } from '../components/shell/SettingsDocumentBanner';
import { engineMessages } from '../i18n/engineMessages';
import { settings_en, settings_zh } from '../i18n/locales/settings';
import { useSettingsStore } from '../store/settingsStore';
import { testLocalStorage } from './harness.mjs';

const read = (rel: string) => fs.readFileSync(path.resolve(import.meta.dirname, '../../..', rel), 'utf8');

test('settingsBannerReason: answers with the refusal, and only for an unreadable document', () => {
  // The refusal is shown while the *load* failed. An error alone is not enough:
  // `save()` clears `loaded` before it can be set again, so reading `error !== null`
  // on its own would nag about a document that was just written successfully.
  assert.equal(settingsBannerReason(false, 'settings.over_cap', null), 'settings.over_cap');
  assert.equal(settingsBannerReason(true, 'settings.over_cap', null), null);
  assert.equal(settingsBannerReason(true, null, null), null);
  assert.equal(settingsBannerReason(false, null, null), null);

  // A dismissal mutes the refusal it was given, and only that one. `future_schema` is a
  // real engine key (`settings.future_schema`), so a second refusal that re-asks is a
  // state the product can actually reach rather than an invented one.
  assert.equal(settingsBannerReason(false, 'settings.over_cap', 'settings.over_cap'), null);
  assert.equal(settingsBannerReason(false, 'settings.future_schema', 'settings.over_cap'), 'settings.future_schema');
});

test('dismissBanner records the shown refusal and is not persisted anywhere', () => {
  const store = useSettingsStore.getState();
  assert.equal(store.bannerDismissedFor, null, 'a fresh session starts with no dismissal');

  testLocalStorage.clear();
  useSettingsStore.setState({ error: 'settings.over_cap', bannerDismissedFor: null });
  useSettingsStore.getState().dismissBanner();
  assert.equal(useSettingsStore.getState().bannerDismissedFor, 'settings.over_cap');

  // Nothing written: the document this banner reports as unreadable is not somewhere a
  // dismissal can be stored, and persisting it would mute a next-launch refusal.
  assert.equal(testLocalStorage.length, 0, 'a dismissal must not reach local storage');

  // With nothing on screen there is nothing to acknowledge — a dismissal recorded while
  // `error` is null would hide the *next* refusal under a stale key.
  useSettingsStore.setState({ error: null, bannerDismissedFor: null });
  useSettingsStore.getState().dismissBanner();
  assert.equal(useSettingsStore.getState().bannerDismissedFor, null);
});

test('the engine over-cap key has copy in both locales and no screen-side twin', () => {
  const rust = read('core/src/settings.rs');
  const match = /pub const SETTINGS_OVER_CAP_KEY: &str = "([^"]+)"/.exec(rust);
  assert.ok(match, 'the shell reads SETTINGS_OVER_CAP_KEY from core/src/settings.rs');
  const key = match![1];
  const leaf = key.split('.').pop() as string;

  // `check-i18n.mjs` cannot see a `pub const`, so this is the only link between the
  // key the engine emits and the sentence the banner prints.
  for (const locale of Object.keys(engineMessages)) {
    // Indexed through `unknown` rather than a direct cast: the catalog is a deeply
    // readonly literal object, and asserting its shape here would restate the catalog
    // — the point of the assertion is only that this one leaf is a string.
    const entry = (engineMessages as unknown as Record<string, Record<string, Record<string, string>>>)[locale]
      .settings;
    assert.ok(entry, `engine copy has no settings namespace (${locale})`);
    assert.equal(typeof entry[leaf], 'string', `engine copy missing for ${key} (${locale})`);
    // The size pair travels as `context`; a sentence without it would state a refusal
    // the user cannot compare against their own file.
    assert.ok(entry[leaf].includes('{{context}}'), `engine copy for ${key} (${locale}) must carry {{context}}`);
  }

  // Screen and engine copy stay disjoint (`shadowedKeys()` fails any overlap).
  for (const catalog of [settings_en, settings_zh]) {
    assert.equal(leaf in catalog, false, `screen copy must not reuse the engine leaf ${leaf}`);
  }

  // The sentence is only true if the placeholder gets filled. The engine sends the size
  // pair as `ApiError.context`, the store keeps it as `errorContext`, and the banner is
  // the surface that prints it — drop the option on that one call and the user reads
  // 「（{{context}}）」 where their own file's size should be. Nothing else in the
  // toolchain connects the three: `check-i18n.mjs` proves the placeholder *exists*.
  const banner = read('ui/src/components/shell/SettingsDocumentBanner.tsx');
  assert.match(
    banner,
    /t\(reason, \{ defaultValue: reason, context: errorContext/,
    'the banner must interpolate the refusal’s context into its body sentence',
  );
});

test('every banner key the component prints exists in both locales', () => {
  const source = read('ui/src/components/shell/SettingsDocumentBanner.tsx');
  const keys = [...source.matchAll(/t\('(settings\.[A-Za-z0-9_.]+)'/g)].map((m) => m[1]);
  assert.ok(keys.length >= 6, 'expected the banner to print several catalog lines, found ' + keys.length);
  for (const key of new Set(keys)) {
    if (key === 'settings.over_cap') continue; // engine-owned, checked above
    const leaf = key.slice('settings.'.length);
    assert.equal(typeof (settings_en as Record<string, unknown>)[leaf], 'string', `${key} missing from en`);
    assert.equal(typeof (settings_zh as Record<string, unknown>)[leaf], 'string', `${key} missing from zh`);
  }
});

test('each branch that mounts the banner gives it a row, and each row has a rule', () => {
  const app = read('ui/src/App.tsx');
  const css = read('ui/src/styles/app.css');

  const mounts = [...app.matchAll(/<SettingsDocumentBanner \/>/g)].length;
  // Grid branches that replace `grid-template-rows` need the modifier; branches that
  // build their rows inline (`detachedRows`, `workspaceRows`) need an `auto` entry.
  const modifiers = [...app.matchAll(/is-([a-z-]+) is-bannered/g)].map((m) => m[1]);
  const inlineRows = [...app.matchAll(/\.\.\.\(settingsWarning \? \['auto'\] : \[\]\)/g)].length;
  assert.ok(mounts >= 5, 'expected the banner on every reachable branch, found ' + mounts);
  assert.equal(
    modifiers.length + inlineRows,
    mounts,
    `a banner without a row renders in an implicit track below the content (${modifiers.length} modifiers + ${inlineRows} inline rows vs ${mounts} mounts)`,
  );

  // `check-styles.mjs` skips bare `is-*` hooks, so the pairing lives here.
  for (const modifier of modifiers) {
    const selector = `.ag-app.is-${modifier}.is-bannered`;
    assert.ok(css.includes(selector), `${selector} has no rule in app.css`);
  }

  // The welcome branch promises the collapse its comment names: block flow gives
  // `.ag-welcome`'s `min-height: 100%` the whole window, which pushes the row above it
  // past the fold.
  const welcome = /\.ag-app\.is-welcome\.is-bannered \{([^}]*)\}/.exec(css);
  assert.ok(welcome, 'the welcome banner rule is missing');
  assert.match(welcome![1], /display:\s*grid/, 'the welcome branch must switch to grid or the banner scrolls away');
});
