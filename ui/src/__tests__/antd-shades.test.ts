/**
 * Contract tests for the AntD token bridge (DESIGN.md 4.8 + 5.9, O6).
 *
 * Two separate obligations, tested separately because they fail differently:
 *
 *  1. *Density resolution* — the theme states 13px text inside 28px controls, and
 *     `compactAlgorithm` consumes `fontSize` and `controlHeight` as inputs, both of
 *     which `alias.js` deletes from `ThemeConfig.token`. So the only honest check is
 *     the fully resolved token: a `ThemeConfig` that *says* 13 and *resolves* 12 is
 *     the bug this file exists to keep fixed (D59).
 *  2. *Contrast floors* — the derived shades AntD paints (hover/pressed fills,
 *     borders, links) are checked through `planShades`, which walks AntD's own ramp.
 *     A pin that cannot clear its floor must say so through `deviation` rather than
 *     return a silently non-compliant colour, so the test asserts the *report*, not
 *     just the value.
 *
 * The numbers asserted here are the floors and the design metrics, both cited in
 * `theme/tokens.css`; nothing is a snapshot of "whatever it happens to resolve to".
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { theme as antdTheme } from 'antd';

import { buildAntdTheme, shadeContextFor, UI_LEADING } from '../theme/antdTheme';
import { planShades, SHADE_FLOORS, shadeOf, rampOf } from '../theme/antdShades';
import { contrastRatio, blendSrgb, rgbToHex, WCAG_AA_NORMAL, WCAG_AA_LARGE, WCAG_NON_TEXT } from '../lib/contrast';
import type { AliasToken } from 'antd/es/theme/interface';

/** Every mode pair the app can be in (dark × high contrast). */
const MODES = [
  { name: 'dark/standard', dark: true, high: false },
  { name: 'dark/high', dark: true, high: true },
  { name: 'light/standard', dark: false, high: false },
  { name: 'light/high', dark: false, high: true },
] as const;

/** DESIGN.md 5.2: the UI baseline the settings clamp (11-20) defaults to. */
const BASE_FONT = 13;
/** DESIGN.md 4.8/5.2 「controlHeight 28」, the seed of the whole height map. */
const BASE_HEIGHT = 28;

function resolve(dark: boolean, density: 'compact' | 'comfortable', fontSize: number, high: boolean): AliasToken {
  return antdTheme.getDesignToken(buildAntdTheme(dark, density, fontSize, high)) as AliasToken;
}

test('compact density resolves the stated font and control height (D59)', () => {
  /* compactAlgorithm sets fontSize ← derived.fontSizeSM and controlHeight ←
     controlHeight − 4. Before `restoreDensity` was appended, both survived into the
     CSS and every mode shipped 12px text in 24px controls. */
  for (const mode of MODES) {
    for (const density of ['compact', 'comfortable'] as const) {
      const token = resolve(mode.dark, density, BASE_FONT, mode.high);
      assert.equal(token.fontSize, BASE_FONT, `${mode.name}/${density} fontSize`);
      assert.equal(token.controlHeight, BASE_HEIGHT, `${mode.name}/${density} controlHeight`);
      /* The ladder comes from AntD's own e-curve generator, so SM/LG stay a scale
         instead of collapsing onto the body size. */
      assert.ok(token.fontSizeSM < token.fontSize, `${mode.name}/${density} SM below body`);
      assert.ok(token.fontSizeLG > token.fontSize, `${mode.name}/${density} LG above body`);
      /* Multi-line text needs a line box smaller than the rows it sits in, which is
         the reason 5.2's 「行高 28」 is read as the control height and not as
         lineHeight. */
      assert.ok(
        token.fontSize * token.lineHeight < token.controlHeight,
        `${mode.name}/${density} line box fits the control`,
      );
    }
  }
});

test('density changes the spacing scale without moving a single height', () => {
  /* The appearance field has to do something (D32: a switch that looks usable and
     does nothing is the most expensive bug in a commercial tool), but every row
     height in DESIGN.md 5.2 is marked 「固定」 and is app CSS, so the two densities
     differ in AntD's *size* map only. If they ever stop differing, the setting is a
     no-op; if a height ever moves, the theme is overriding a published metric. */
  const compact = resolve(true, 'compact', BASE_FONT, false);
  const roomy = resolve(true, 'comfortable', BASE_FONT, false);
  assert.notEqual(compact.size, roomy.size, 'spacing scale');
  assert.notEqual(compact.padding, roomy.padding, 'padding alias');
  assert.ok(roomy.size > compact.size, 'comfortable is the roomier one');
  for (const token of [compact, roomy]) {
    assert.equal(token.controlHeight, BASE_HEIGHT, 'resting height is density-independent');
    assert.equal(token.controlHeightSM, 26);
    assert.equal(token.controlHeightLG, 32);
  }
});

test('user font size rescales the whole ladder', () => {
  /* D32: the setting clamps to 11-20 in the engine (settings.rs FONT_SIZE_MIN/MAX),
     so the theme must follow it rather than pin a size. */
  for (const size of [11, 16, 20]) {
    const token = resolve(true, 'compact', size, false);
    assert.equal(token.fontSize, size);
    assert.equal(token.fontSizeLG > size, true, `LG above ${size}`);
  }
});

test('every computed shade either clears its floor or reports a deviation', () => {
  for (const mode of MODES) {
    const plan = planShades(shadeContextFor(mode.dark, mode.high));
    for (const pin of plan.report) {
      if (!pin.passes) {
        assert.ok(
          pin.deviation,
          `${mode.name} ${pin.token} = ${pin.colour} fails its floor without recording why`,
        );
      }
    }
  }
});

test('the reported deviations are exactly the documented ones', () => {
  /* A *new* deviation means a palette change moved a shade below a floor; a
     disappeared one means the compromise in tokens.css can be retired. Either way
     this list is where the change must be noticed, so it is pinned. */
  for (const mode of MODES) {
    const deviations = planShades(shadeContextFor(mode.dark, mode.high)).report
      .filter((pin) => pin.deviation)
      .map((pin) => pin.token);
    assert.deepEqual(deviations, [], `${mode.name} deviations`);
  }
});

test('filled controls carry a label that clears the text floor on all three fills', () => {
  /* `colorTextLightSolid` is one token for every filled control, so the ink is
     resolved once against the resting fill and the hover/pressed fills are pinned to
     keep it legible (ShadePlan notes the case where they cannot). */
  for (const mode of MODES) {
    const ctx = shadeContextFor(mode.dark, mode.high);
    const plan = planShades(ctx);
    const ramp = rampOf(mode.dark, ctx.primary);
    const floors = SHADE_FLOORS[mode.high ? 'high' : 'standard'];
    const pinOf = (token: string) => plan.report.find((entry) => entry.token === token);
    const fills: Array<[string, string]> = [
      ['resting', shadeOf(mode.dark, ramp, 'base')],
      ['hover', pinOf('colorPrimaryHover')?.colour ?? shadeOf(mode.dark, ramp, 'stateHover')],
      ['pressed', pinOf('colorPrimaryActive')?.colour ?? shadeOf(mode.dark, ramp, 'active')],
    ];
    for (const [state, fill] of fills) {
      const ratio = contrastRatio(plan.fillInk, fill);
      assert.ok(
        ratio >= floors.text,
        `${mode.name} ink ${plan.fillInk} on ${state} fill ${fill}: ${ratio.toFixed(2)} < ${floors.text}`,
      );
    }
  }
});

test('the default button label is pinned to a legible accent in every mode', () => {
  for (const mode of MODES) {
    const config = buildAntdTheme(mode.dark, 'compact', BASE_FONT, mode.high);
    const floors = SHADE_FLOORS[mode.high ? 'high' : 'standard'];
    const worstSurface = Math.min(
      ...shadeContextFor(mode.dark, mode.high).surfaces.map(
        (surface) => contrastRatio(config.components?.Button?.defaultHoverColor ?? '', surface),
      ),
    );
    assert.ok(
      worstSurface >= floors.text,
      `${mode.name} hovered default label: ${worstSurface.toFixed(2)} < ${floors.text}`,
    );
  }
});

test('the tooltip chip is legible and separated from every surface it floats over', () => {
  /* The chip inverts the theme (chip = text colour, ink = panel colour). Both
     directions are checked because AntD's derived spotlight passes the text check in
     dark mode while being 1.10:1 against the panel — an invisible chip. */
  for (const mode of MODES) {
    const config = buildAntdTheme(mode.dark, 'compact', BASE_FONT, mode.high);
    const tooltip = config.components?.Tooltip;
    assert.ok(tooltip?.colorBgSpotlight && tooltip.colorTextLightSolid, `${mode.name} tooltip pins`);
    const ctx = shadeContextFor(mode.dark, mode.high);
    const floors = SHADE_FLOORS[mode.high ? 'high' : 'standard'];
    const text = contrastRatio(tooltip.colorBgSpotlight, tooltip.colorTextLightSolid);
    assert.ok(text >= floors.text, `${mode.name} tooltip text ${text.toFixed(2)} < ${floors.text}`);
    for (const surface of [...ctx.surfaces, ctx.appBg]) {
      const separation = contrastRatio(tooltip.colorBgSpotlight, surface);
      assert.ok(
        separation >= WCAG_NON_TEXT,
        `${mode.name} tooltip chip vs ${surface}: ${separation.toFixed(2)} < ${WCAG_NON_TEXT}`,
      );
    }
  }
});

test('global tokens that are not seeds survive the algorithm chain', () => {
  /* `planShades` writes non-seed keys, so `alias.js` keeps them; if a future
     antd upgrade moves one into the seed set the pin would vanish silently. */
  for (const mode of MODES) {
    const config = buildAntdTheme(mode.dark, 'compact', BASE_FONT, mode.high);
    const plan = planShades(shadeContextFor(mode.dark, mode.high));
    const token = resolve(mode.dark, 'compact', BASE_FONT, mode.high);
    for (const [name, value] of Object.entries(plan.token)) {
      assert.equal(String(token[name as keyof AliasToken]), value, `${mode.name} ${name}`);
    }
    assert.equal(
      String(token.colorTextLightSolid),
      String(config.token?.colorTextLightSolid),
      `${mode.name} fill ink`,
    );
  }
});

test('the accent AntD resolves is the one the CSS mirrors, and links clear the text floor', () => {
  /* Seed keys behave the other way round: `ThemeConfig.token.colorPrimary` seeds the
     colour maps and `alias.js:23-25` then deletes it, so in the dark algorithm the
     resting fill is the re-ramped palette 6 (`#7951d4` for the `#8b5cf6` seed), not
     the hex the theme states. `--ag-accent-fill` mirrors that resolved value, so the
     gate asserts the plan against the resolution rather than against the seed — an
     AntD primary button and a CSS chip have to be the same purple.

     The link is the opposite role on the same ramp, and it can only be stated through
     the derivative; asserting it resolves to `plan.linkBase` is what stops a future
     antd upgrade from quietly re-deriving links onto the fill's mid-tone (2.51:1 in
     dark standard mode, under the AA floor). */
  for (const mode of MODES) {
    const ctx = shadeContextFor(mode.dark, mode.high);
    const plan = planShades(ctx);
    const token = resolve(mode.dark, 'compact', BASE_FONT, mode.high);
    assert.equal(token.colorPrimary, plan.accentFill, `${mode.name} resolved accent`);
    assert.equal(token.colorLink, plan.linkBase, `${mode.name} resolved link`);
    const floors = SHADE_FLOORS[mode.high ? 'high' : 'standard'];
    for (const surface of ctx.surfaces) {
      const ratio = contrastRatio(plan.linkBase, surface);
      assert.ok(
        ratio >= floors.text,
        `${mode.name} link ${plan.linkBase} on ${surface}: ${ratio.toFixed(2)} < ${floors.text}`,
      );
    }
  }
});

test('high contrast strengthens the disabled label; standard keeps AntD\'s own', () => {
  /* D52③: the disabled *reason* is content in HC mode, so the label becomes the
     theme's opaque secondary colour. Measured against the three control surfaces it
     clears the AA text floor in both HC modes.

     Standard mode is asserted the other way round, on a real measurement: AntD's
     stock label is `colorTextQuaternary`, 25% of the text base, which composites to
     2.23:1 on the dark mode's elevated surface — below even the large-text floor. It
     is left alone anyway, because WCAG 1.4.3's note excludes inactive components from
     the requirement and because a disabled control that reads at body-text contrast
     stops looking disabled, which is the worse usability error. The reason a control
     is disabled is delivered separately, at full contrast, in the tooltip text
     (`editMenu.disabledReason`), so nothing is *only* readable through this colour.
     The gate therefore pins the value to what a bare AntD chain produces — if it ever
     moves, either the palette or an upgrade changed an affordance silently. */
  for (const mode of MODES) {
    const token = resolve(mode.dark, 'compact', BASE_FONT, mode.high);
    const disabled = String(token.colorTextDisabled);
    const surfaces = shadeContextFor(mode.dark, mode.high).surfaces;
    const worst = Math.min(
      ...surfaces.map((surface) => contrastRatio(composite(disabled, surface), surface)),
    );
    if (mode.high) {
      assert.ok(
        worst >= WCAG_AA_NORMAL,
        `${mode.name} disabled label ${worst.toFixed(2)} < ${WCAG_AA_NORMAL}`,
      );
      /* Opaque, and the very colour the theme uses for secondary text, so a disabled
         AntD label and disabled app text cannot drift apart. */
      assert.match(disabled, /^#[0-9a-f]{6}$/i, `${mode.name} HC disabled label is opaque`);
      assert.equal(disabled, String(token.colorTextSecondary), `${mode.name} disabled = secondary`);
    } else {
      /* Stock, stated by AntD rather than re-resolved: `themes/dark/colors.js` and
         `themes/default/colors.js` both build the quaternary step as
         `getAlphaColor(colorTextBase, 0.25)`, so the disabled label is the text base
         at 25%. Asserting the alpha is what pins the affordance — if a palette change
         or an upgrade moves it, this fails. (Re-resolving a bare
         `[dark, compact]` chain would do the same, but `createTheme` keys its cache by
         the derivative array and a *prefix* of an already-cached chain trips an
         eviction bug in `ThemeCache.set`, so the contract is quoted instead.) */
      const alpha = Number(disabled.slice(5, -1).split(',')[3]);
      assert.equal(alpha, 0.25, `${mode.name} disabled alpha is AntD's own step`);
      assert.ok(worst < WCAG_AA_LARGE, `${mode.name} disabled stays dimmer than content`);
    }
  }
});

/**
 * The colour a browser actually paints for `colour` over `background`. Hexes pass
 * through; `rgba()` is composited with `blendSrgb`, which is the same arithmetic.
 */
function composite(colour: string, background: string): string {
  if (!colour.startsWith('rgba(')) return colour;
  const [r, g, b, a] = colour
    .slice(5, -1)
    .split(',')
    .map((part) => Number(part.trim()));
  assert.ok([r, g, b, a].every(Number.isFinite), `unparsable colour ${colour}`);
  return blendSrgb(rgbToHex([r, g, b]), background, a);
}

test('radius and checkbox size follow their seeds instead of being pinned', () => {
  /* The theme states the radius seed once; SM/LG come from AntD's own map, which is
     also what tokens.css uses (8 / 10). The box is `controlHeight / 2`. */
  const token = resolve(true, 'compact', BASE_FONT, false);
  assert.equal(token.borderRadius, 8);
  assert.equal(token.borderRadiusLG, 10);
  assert.equal(token.borderRadiusSM, 6);
  assert.equal(token.controlInteractiveSize, BASE_HEIGHT / 2);
  /* Q1: 菜单面板圆角固定 8 (5.2), 只有 Menu 的 LG 覆盖, Modal 等仍走派生 10. */
  const components = buildAntdTheme(true, 'compact', BASE_FONT, false).components ?? {};
  assert.equal(components.Menu?.borderRadiusLG, 8);
});

/**
 * A `--ag-*` token from tokens.css as a number, px stripped. Takes the bare name
 * (`ag-radius`, not `--ag-radius`) and reports it with the dashes.
 *
 * Only plain px values are accepted: a token that turns out to be a `calc()` or
 * a `color-mix()` fails here deliberately rather than comparing as `NaN`,
 * because every pairing below is a metric AntD has to be handed as a number.
 */
function cssTokenPx(bareName: string): number {
  const tokensCss = fs.readFileSync(
    path.resolve(import.meta.dirname, '../theme/tokens.css'),
    'utf8',
  );
  const hit = new RegExp(`--${bareName}:\\s*([^;]+);`).exec(tokensCss);
  assert.ok(hit, `tokens.css no longer declares --${bareName}`);
  const num = /^(\d+(?:\.\d+)?)px$/.exec(hit[1].trim());
  assert.ok(
    num,
    `--${bareName} is not a plain px value (got '${hit[1].trim()}'), so this pairing cannot be ` +
      'compared numerically — either the token changed shape or this assertion points at the ' +
      'wrong token',
  );
  return Number(num[1]);
}

test('the JS seeds that claim to equal a CSS token still equal it', () => {
  /* AntD's theme is configured in TypeScript and cannot read a CSS custom
     property, so several metrics exist twice: once in tokens.css for the
     hand-rolled surfaces, once here for AntD's own components. Each of those
     duplications is commented as "this is --ag-foo", and until this test that
     claim was maintained by hand — editing a token in tokens.css updated every
     CSS surface and left AntD behind, which is the same two-halves-of-one-metric
     defect D59 records for the font size.
     Asserted against the file rather than against restated numbers on purpose:
     `assert.equal(token.borderRadius, 8)` above passes whether or not
     --ag-radius is still 8, so it protects the seed and not the pairing. */
  const components = buildAntdTheme(false, 'comfortable', BASE_FONT, false).components ?? {};
  const pairs = [
    ['borderRadius seed', () => resolve(false, 'comfortable', BASE_FONT, false).borderRadius, 'ag-radius'],
    ['Menu row height', () => components.Menu?.itemHeight, 'ag-menu-row-h'],
    ['Menu row radius', () => components.Menu?.itemBorderRadius, 'ag-radius-sm'],
    ['Menu panel radius', () => components.Menu?.borderRadiusLG, 'ag-menu-radius'],
    ['Splitter bar', () => components.Splitter?.splitBarSize, 'ag-splitter-size'],
  ] as const;
  for (const [what, read, tokenName] of pairs) {
    const js = read();
    assert.ok(typeof js === 'number', `antdTheme.ts no longer sets ${what} through a number`);
    const css = cssTokenPx(tokenName);
    assert.equal(
      js,
      css,
      `${what} is ${js} in antdTheme.ts but --${tokenName} is ${css}px in tokens.css — the ` +
        'comments in antdTheme.ts say these are the same metric, so change both',
    );
  }
});

test('the small control size is a stated metric, not a compact side-effect', () => {
  /* 26 is the height the toolbars and pickers use (DESIGN.md 5.2); generated from
     the 28 seed it would be 21, and compact's own map would take it to 15. */
  for (const density of ['compact', 'comfortable'] as const) {
    assert.equal(resolve(false, density, BASE_FONT, false).controlHeightSM, 26, density);
  }
});

test('the prose leading is the CSS leading, not the generator default (D233)', () => {
  /* `genFontMapToken` derives leading as (size + 8) / size — 1.615 at the 13px base,
     1.8 at the 11px floor — an absolute +8px that widens as the ramp narrows, while
     the app's own prose reads `--ag-leading-ui`. AntD's text that sits beside that
     prose (tooltip bodies, modal copy, form descriptions) is pinned to the same
     ratio, so this asserts the pairing the px block above guards in a different
     unit: `UI_LEADING` and the token must be the same number, in both densities. */
  const tokensCss = fs.readFileSync(
    path.resolve(import.meta.dirname, '../theme/tokens.css'),
    'utf8',
  );
  const hit = /--ag-leading-ui:\s*([^;]+);/.exec(tokensCss);
  assert.ok(hit, 'tokens.css no longer declares --ag-leading-ui');
  assert.equal(
    hit[1].trim(),
    String(UI_LEADING),
    `--ag-leading-ui is ${hit[1].trim()} in tokens.css but UI_LEADING is ${UI_LEADING} in ` +
      'antdTheme.ts — the comments say these are the same metric, so change both',
  );
  for (const density of ['compact', 'comfortable'] as const) {
    const token = resolve(false, density, BASE_FONT, false);
    assert.equal(token.lineHeight, UI_LEADING, `${density} body leading`);
    assert.equal(token.lineHeightLG, UI_LEADING, `${density} LG leading`);
    assert.equal(token.lineHeightSM, UI_LEADING, `${density} SM leading`);
    /* The derived heights follow it, or the +8px returns through AntD's own boxes
       (breadcrumb/card/modal compute from `fontHeight`). AntD emits it at runtime but
       omits it from the FontMapToken type, hence the local intersection. */
    const { fontHeight } = token as AliasToken & { fontHeight: number };
    assert.equal(fontHeight, Math.round(UI_LEADING * token.fontSize), density);
    /* And the line box still clears the 28px resting control. */
    assert.ok(token.fontSize * token.lineHeight < token.controlHeight, density);
  }
});
