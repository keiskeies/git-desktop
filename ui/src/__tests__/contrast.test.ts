/**
 * Unit tests for the high-contrast mode (O6, DESIGN.md 4.8 / 2064).
 *
 * Three things are pinned here, in the order they can drift:
 * 1. the WCAG math itself, against published example pairs — the probe, the
 *    token derivation and these tests all share ui/src/lib/contrast.ts, so if
 *    the formula is right here it is right everywhere;
 * 2. the resolution contract (resolveContrast / applyHighContrastAttr /
 *    read-and-writeContrastMode / bootstrapHighContrast): explicit answers beat
 *    the system preference, the attribute is written and REMOVED, the pre-paint
 *    cache carries the *stance* and migrates the legacy boolean spelling, and the
 *    pre-paint bootstrap agrees with what App.tsx will paint one tick later;
 * 3. the colour-blind behaviour of the add/delete pair, which no ratio floor can
 *    express, and the antdTheme mirror: every `high` hex there must still exist
 *    in tokens.css (the deliberate duplication stays deliberate — a drift-guard
 *    reads both files, the same contract-guard style as conflict-markers.test.ts).
 *
 * The palette's actual ratios are NOT pinned here. `contrast-tokens.test.ts`
 * measures them off tokens.css itself; literals in this file could not notice a
 * stylesheet edit, which is exactly the drift they were meant to catch.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  applyHighContrastAttr,
  blendSrgb,
  bootstrapHighContrast,
  CONTRAST_KEY,
  contrastRatio,
  dichromatAddDelSeparation,
  hexToRgb,
  readContrastMode,
  relativeLuminance,
  resolveContrast,
  writeContrastMode,
} from '../lib/contrast';
import { setMediaFeature, testStorage } from './harness.mjs';
import type { ContrastMode } from '../api/types';

const r2 = (x: number) => Math.round(x * 100) / 100;

test('WCAG math matches published example pairs', () => {
  assert.equal(r2(contrastRatio('#000000', '#ffffff')), 21);
  assert.equal(r2(contrastRatio('#ffffff', '#ffffff')), 1);
  // WebAIM/WCAG published ratios for grey on white (two decimal places).
  assert.equal(r2(contrastRatio('#767676', '#ffffff')), 4.54);
  assert.equal(r2(contrastRatio('#595959', '#ffffff')), 7);
  assert.ok(Math.abs(relativeLuminance('#ffffff') - 1) < 1e-12);
  assert.equal(relativeLuminance('#000000'), 0);
  assert.deepEqual(hexToRgb('#fff'), [1, 1, 1]);
});

test('blendSrgb is the alpha compositing the colour-mix mirrors use', () => {
  assert.equal(blendSrgb('#000000', '#ffffff', 0), '#ffffff');
  assert.equal(blendSrgb('#000000', '#ffffff', 1), '#000000');
  // The HC light selected fill: accent #5436a6 at 20% over panel white —
  // the composite .tmp/probe-hc.mjs reports as selPanel in COMPROMISE 1.
  assert.equal(blendSrgb('#5436a6', '#ffffff', 0.2), '#ddd7ed');
});

test('resolveContrast: explicit answers beat the system preference', () => {
  // `system` is not a value, it is the question handed to the OS.
  assert.equal(resolveContrast('system', true), true);
  assert.equal(resolveContrast('system', false), false);
  assert.equal(resolveContrast('high', false), true);
  // The case a naive `mode === 'high' || prefers` gets wrong: pressing 标准 on a
  // machine whose `prefers-contrast: more` is on must actually turn it off —
  // this single line is the whole reason the field is three-valued and not a bool.
  assert.equal(resolveContrast('standard', true), false);
});

test('applyHighContrastAttr writes high and REMOVES the attribute when off', () => {
  // Off means *no* attribute: the default cascade stays the single documented
  // state; `="high"` is the only value tokens.css keys.
  const root = { dataset: {} as Record<string, string> };
  applyHighContrastAttr(root as unknown as HTMLElement, true);
  assert.equal(root.dataset.contrast, 'high');
  applyHighContrastAttr(root as unknown as HTMLElement, false);
  assert.equal('contrast' in root.dataset, false);
});

test('the pre-paint cache stores the stance, not a resolution of it', () => {
  // Fresh profile: nothing cached => `system` (the OS decides), never a guess.
  window.localStorage.removeItem(CONTRAST_KEY);
  assert.equal(readContrastMode(testStorage), 'system');

  // Every stance round-trips through the cache by its wire spelling — including
  // `standard`, whose whole point is surviving a restart as an explicit refusal.
  for (const mode of ['system', 'standard', 'high'] as const) {
    writeContrastMode(testStorage, mode);
    assert.equal(testStorage.getItem(CONTRAST_KEY), mode);
    assert.equal(readContrastMode(testStorage), mode);
  }

  // Unusable content falls back to `system` rather than to the last valid value
  // or to a guess: the engine document is the authority and arrives moments later.
  for (const junk of ['', 'HIGH', 'trueish', '42']) {
    testStorage.setItem(CONTRAST_KEY, junk);
    assert.equal(readContrastMode(testStorage), 'system');
  }

  // Legacy boolean spelling (the short-lived build that stored the resolved
  // switch). `'true'` was an explicit press, so it stays high; `'false'` was that
  // build's collapse of "never chose" and "pressed standard", so it reads as the
  // benign answer — the same migration the engine applies to a legacy
  // `highContrast` key (settings.rs
  // `legacy_boolean_high_contrast_is_migrated_not_rejected`), which keeps the two
  // halves of the document from disagreeing about the same user.
  testStorage.setItem(CONTRAST_KEY, 'true');
  assert.equal(readContrastMode(testStorage), 'high');
  testStorage.setItem(CONTRAST_KEY, 'false');
  assert.equal(readContrastMode(testStorage), 'system');
  window.localStorage.removeItem(CONTRAST_KEY);
});

test('bootstrapHighContrast paints the frame App.tsx will keep', () => {
  // Regression pin for main.tsx's pre-paint call (the flash this path exists to
  // prevent). The resolution is deliberately re-done here with the same inputs
  // App.tsx uses, so a bootstrap that drifts from the steady-state rule fails:
  // a user who sees HC on frame 1 and off frame 2 is a bug no unit test of either
  // half alone would catch.
  const root = document.documentElement;
  const media = '(prefers-contrast: more)';
  const cases: [ContrastMode, boolean][] = [
    ['system', true],
    ['system', false],
    ['standard', true],
    ['standard', false],
    ['high', true],
    ['high', false],
  ];
  for (const [mode, prefers] of cases) {
    writeContrastMode(window.localStorage, mode);
    setMediaFeature(media, prefers);
    // Clear first: a stale attribute would hide a failure to write it, exactly
    // as a stale one would hide a failure to remove it.
    delete root.dataset.contrast;
    bootstrapHighContrast();
    assert.equal(
      root.dataset.contrast,
      resolveContrast(mode, prefers) ? 'high' : undefined,
      `bootstrap disagrees for ${mode} / prefers=${prefers}`,
    );
  }
  setMediaFeature(media, false);
  window.localStorage.removeItem(CONTRAST_KEY);
  delete root.dataset.contrast;
});

test('add/del colours collapse to the luminance axis under dichromat simulation', () => {
  // Machado 2009 full-loss simulation, measured (probe COLOUR-BLIND SAFETY
  // section). The separation stays near the 1.26:1 luminance JND, NOT the 3:1
  // hue-axis line: HC darkens/desaturates both colours, so the hue channel
  // cannot carry the distinction. DESIGN.md 4.8's `+`/`-` row markers
  // (UnifiedView / SideBySideView, .ag-marker) are the colour-independent
  // guarantee. Pinned so a palette edit that changes these numbers is noticed.
  // The added side is the *text* role: since D189 the diff's `+` marker and the
  // added line's words paint --ag-status-added-text, so measuring the fill seed
  // here would simulate a pair the eye never sees. contrast-tokens.test.ts
  // re-derives all four modes from the stylesheet; these two literals pin the
  // same math against a value written in the test.
  const light = dichromatAddDelSeparation('#104e22', '#971922');
  assert.equal(r2(light.protan), 1.17);
  assert.equal(r2(light.deuteran), 1.39);
  const dark = dichromatAddDelSeparation('#b1e1c1', '#f9b2b2');
  assert.equal(r2(dark.protan), 1.35);
  assert.equal(r2(dark.deuteran), 1.11);
});

test('antdTheme high palettes mirror the tokens.css HC overrides exactly', () => {
  // The duplication in antdTheme.ts is deliberate (CSS variables cannot feed
  // AntD's algorithm); this guard is what keeps it a mirror, not a second
  // opinion — every hex under a `high:` key must also appear in tokens.css.
  const here = import.meta.dirname;
  const antdSrc = fs.readFileSync(path.resolve(here, '../theme/antdTheme.ts'), 'utf8');
  const tokens = fs.readFileSync(path.resolve(here, '../theme/tokens.css'), 'utf8');
  const highBlocks = [...antdSrc.matchAll(/high: \{([^}]*)\}/g)].map((m) => m[1]);
  assert.ok(highBlocks.length >= 2, 'expected light and dark high palettes');
  let checked = 0;
  for (const block of highBlocks) {
    for (const hex of block.match(/#[0-9a-f]{6}/g) ?? []) {
      assert.ok(
        tokens.toLowerCase().includes(hex.toLowerCase()),
        `antdTheme high palette colour ${hex} has no tokens.css counterpart`,
      );
      checked += 1;
    }
  }
  // Top-level highAccent mirrors the dark HC accent (the comment at PALETTE
  // documents why it does not live inside `dark`).
  const highAccent = antdSrc.match(/highAccent: '(#[0-9a-f]{6})'/);
  assert.ok(highAccent, 'highAccent missing from PALETTE');
  assert.ok(tokens.toLowerCase().includes(highAccent[1]));
  assert.ok(checked >= 8, 'suspiciously few mirror colours found');
});
