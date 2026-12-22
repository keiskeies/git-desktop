/**
 * Accent-role mirror gate (the "one seed, three jobs" defect).
 *
 * `--ag-accent` is a brand *seed*: AntD does not paint it. `planShades` resolves
 * what is actually painted — `accentFill` (the primary fill, re-ramped by the
 * dark algorithm), `linkBase` (the text step that clears the mode's text floor),
 * and `fillInk` (the label AntD resolves for ink on that fill, which is NOT
 * always white). tokens.css declares one CSS variable per role so app.css can
 * route each use site to the hex that matches its job; this file is what keeps
 * the mirror from rotting.
 *
 * It fails when:
 *  - a hex is edited in tokens.css without regenerating the plan (or vice versa)
 *    — equality against the recomputed plan catches both directions;
 *  - a palette edit moves a plan field under its floor — the text role is
 *    re-measured on the faces its use sites actually paint on, and the ink on
 *    its fill, both against SHADE_FLOORS for that mode;
 *  - a role variable loses its declaration in one of the four blocks (the old
 *    `--ag-accent-contrast` failure mode: referenced, never declared, every
 *    consumer silently falling back to white ink on a light fill).
 *
 * Style follows antd-shades.test.ts (plan recomputed, floors cited) and
 * contrast-tokens.test.ts (the cascade is read off disk, not restated).
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { shadeContextFor } from '../theme/antdTheme';
import { planShades, SHADE_FLOORS } from '../theme/antdShades';
import { contrastRatio } from '../lib/contrast';

const CSS_PATH = path.resolve(import.meta.dirname, '../theme/tokens.css');
const CSS = fs.readFileSync(CSS_PATH, 'utf8');

/** Same cascade walk contrast-tokens.test.ts uses: :root, then theme, then HC. */
function parseBlocks(text: string): Map<string, Map<string, string>> {
  const out = new Map<string, Map<string, string>>();
  const re = /([^{}\/]+)\{([^{}]*)\}/g;
  for (const block of text.matchAll(re)) {
    const decls = out.get(block[1].trim()) ?? new Map<string, string>();
    for (const line of block[2].matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) {
      decls.set(line[1], line[2].trim());
    }
    out.set(block[1].trim(), decls);
  }
  return out;
}
const BLOCKS = parseBlocks(CSS);

const MODES = [
  { name: 'light/standard', dark: false, high: false },
  { name: 'light/high', dark: false, high: true },
  { name: 'dark/standard', dark: true, high: false },
  { name: 'dark/high', dark: true, high: true },
] as const;

function selectors(mode: (typeof MODES)[number]): string[] {
  const sel = [`:root`];
  if (mode.dark) sel.push(`[data-theme='dark']`);
  if (mode.high) sel.push(`[data-contrast='high'][data-theme='${mode.dark ? 'dark' : 'light'}']`);
  return sel;
}

function declared(mode: (typeof MODES)[number], token: string): string {
  let found: string | undefined;
  for (const sel of selectors(mode)) {
    const v = BLOCKS.get(sel)?.get(token);
    if (v) found = v;
  }
  assert.ok(
    found !== undefined,
    `tokens.css never declares ${token} for ${mode.name} — every consumer would silently fall back,` +
      ` which is exactly how the --ag-accent-contrast badge defect stayed invisible`,
  );
  const hex = found.match(/#[0-9a-f]{6}/i);
  assert.ok(hex, `${token} is not a flat hex for ${mode.name}: '${found}'`);
  return hex[0].toLowerCase();
}

/** Plan values for one mode, recomputed from the live theme (never copied). */
function plan(mode: (typeof MODES)[number]) {
  return planShades(shadeContextFor(mode.dark, mode.high));
}

/** Faces the routed text-role sites actually paint on (the R1 face set from
 *  contrast-tokens.test.ts: the app surfaces plus every titlebar gradient stop). */
function textFaces(mode: (typeof MODES)[number]): string[] {
  const get = (token: string) => {
    let v: string | undefined;
    for (const sel of selectors(mode)) v = BLOCKS.get(sel)?.get(token) ?? v;
    assert.ok(v, `tokens.css has no ${token}`);
    return v;
  };
  const flat = ['--ag-panel-bg', '--ag-app-bg', '--ag-chrome-bg', '--ag-elevated-bg', '--ag-pill-bg', '--ag-log-bg'].flatMap(
    (t) => {
      const hex = get(t).match(/#[0-9a-f]{6}/i);
      return hex ? [hex[0].toLowerCase()] : [];
    },
  );
  const stops = [...get('--ag-titlebar-bg').matchAll(/#[0-9a-f]{6}/gi)].map((m) => m[0].toLowerCase());
  assert.ok(stops.length >= 2, '--ag-titlebar-bg should be a gradient');
  return [...flat, ...stops];
}

for (const mode of MODES) {
  test(`accent roles mirror the ShadePlan (${mode.name})`, () => {
    const p = plan(mode);
    assert.equal(declared(mode, '--ag-accent-fill'), p.accentFill.toLowerCase(), `${mode.name}: --ag-accent-fill must equal plan.accentFill (what AntD paints as colorPrimary)`);
    assert.equal(declared(mode, '--ag-accent-text'), p.linkBase.toLowerCase(), `${mode.name}: --ag-accent-text must equal plan.linkBase (colorLink, the readable text step)`);
    assert.equal(declared(mode, '--ag-accent-ink'), p.fillInk.toLowerCase(), `${mode.name}: --ag-accent-ink must equal plan.fillInk (colorTextLightSolid for ink on the fill)`);
  });

  test(`accent text clears the mode's text floor on every face (${mode.name})`, () => {
    const fg = declared(mode, '--ag-accent-text');
    const floor = SHADE_FLOORS[mode.high ? 'high' : 'standard'].text;
    for (const bg of textFaces(mode)) {
      const ratio = contrastRatio(fg, bg);
      assert.ok(ratio >= floor, `${mode.name}: --ag-accent-text ${fg} on ${bg} measures ${ratio.toFixed(2)}, under the ${floor} text floor`);
    }
  });

  test(`ink on the accent fill clears the mode's text floor (${mode.name})`, () => {
    // The badge/gutter/checkbox inks ride the fill, not a face — the pair is
    // what must clear the floor. White ink on the dark-HC fill measured 1.95:1
    // while --ag-accent-contrast was undeclared; that is the regression this
    // assertion exists to keep dead.
    const ratio = contrastRatio(declared(mode, '--ag-accent-ink'), declared(mode, '--ag-accent-fill'));
    const floor = SHADE_FLOORS[mode.high ? 'high' : 'standard'].text;
    assert.ok(ratio >= floor, `${mode.name}: ink ${declared(mode, '--ag-accent-ink')} on fill ${declared(mode, '--ag-accent-fill')} measures ${ratio.toFixed(2)}, under ${floor}`);
  });
}

test('the seed stays a seed', () => {
  // `--ag-accent` keeps its documented job as the hue base for color-mix washes;
  // it may legitimately equal a role value (light algorithm paints palette 6 =
  // seed), but the dark blocks must prove they are *not* the same colour — if a
  // refactor collapses the roles back onto the seed, the mirror gate must fail.
  for (const mode of MODES.filter((m) => m.dark)) {
    const seed = declared(mode, '--ag-accent');
    assert.notEqual(declared(mode, '--ag-accent-fill'), seed, `${mode.name}: the dark algorithm re-ramps the seed; fill == seed means the mirror rotted`);
    assert.notEqual(declared(mode, '--ag-accent-text'), seed, `${mode.name}: the link step is a separate pin; text == seed means the mirror rotted`);
  }
});
