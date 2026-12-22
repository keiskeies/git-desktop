/**
 * Shade pinning for the AntD token bridge (DESIGN.md 4.8; floors from 5.9, i.e.
 * R1/R2 of tokens.css).
 *
 * Why this exists. `tokens.css` guarantees the contrast floors for *our* tokens,
 * but AntD does not paint our tokens: it builds a ten-step ramp from each seed
 * colour and paints the derived steps (`genColorMapToken.js:26-80`). A derived
 * step can sit far closer to its surroundings than the seed it came from. Measured
 * through the real resolver (`src/__tests__/antd-shades.test.ts`), the reachable
 * failures were — in the accessibility mode itself — the filled primary button
 * (`#fff` on `#bfb4d9`, 1.95:1), its hover (1.37:1), its pressed state (3.10:1)
 * and the hovered link (3.30:1); and in the standard light mode the hovered
 * default button, whose label AntD paints with `colorLinkHover` at 2.28:1, below
 * legal AA. The first group is the app's primary call to action: 28
 * `type="primary"` buttons plus every confirm dialog.
 *
 * What this module does instead of hand-picking replacement hexes: it walks AntD's
 * *own* ramp for the same seed and returns the step that clears the floor in every
 * role that token paints. Every replacement is therefore a colour AntD itself
 * would have painted, the ramp keeps its own spacing, and no hex in the theme is a
 * judgement call.
 *
 * Which floors are enforced, and why that is not a shortcut (SC 1.4.3 and SC
 * 1.4.11 are independent, and a mid-tone fill cannot always satisfy both):
 *  - a token that paints TEXT — link text, the hovered label of a default button
 *    (`button/style/token.js:60-64` routes it through `colorLinkHover`), and every
 *    filled control's label — must clear the mode's text floor. Enforced in both
 *    modes, without exception: an unreadable word is a defect.
 *  - the standard mode enforces the text floors and *measures* its non-text
 *    relations without enforcing them. Every surface and indicator the app paints
 *    is already floored by tokens.css; what is left here is AntD's own tint ramp,
 *    and forcing a decorative tint (a selected card's border, a slider handle's
 *    hover) to 3:1 would repaint the component library to buy contrast on a
 *    relation that is never the only cue for a state.
 *  - the high-contrast mode enforces both floors, because separating state from
 *    surface is that mode's whole purpose and its palette has the room for it.
 *  - an unreadable word is a defect in either mode, so a text floor has no
 *    exception; where the ramp cannot meet one, `ShadePin.deviation` records the
 *    measured ratio instead of the bad value being quietly kept.
 *
 * One conflict is structural rather than a shortage of shades, and needs a
 * different lever. `colorPrimaryHover` is one token painted in two roles: the
 * primary button's hovered fill, which must *lift* (AntD lifts hover in both
 * algorithms, palette 5 against palette 6), and the hovered label of a default
 * button (`button/style/token.js:37`, `defaultHoverColor = colorPrimaryHover`),
 * which must darken. A single colour cannot do both, so the label takes the
 * separate component token it already has (`components.Button.defaultHoverColor`)
 * and is pinned as pure text, free to move to either side of the accent; same for
 * `defaultActiveColor`. Measured, that is the difference between a hovered default
 * button label at 3.06:1 in standard light and 4.32:1 in high-contrast dark,
 * against a compliant 7.14:1 and 8.66:1.
 */
import { generate } from '@ant-design/colors';
import {
  WCAG_AA_NORMAL,
  WCAG_AAA_NORMAL,
  WCAG_NON_TEXT,
  WCAG_NON_TEXT_STRICT,
  contrastRatio,
  relativeLuminance,
} from '../lib/contrast';

/**
 * The floors a shade must clear, per mode. Both tiers are the same two success
 * criteria — SC 1.4.3 (text) and SC 1.4.11 (non-text UI) — held to the target each
 * mode documents: the standard mode to the WCAG thresholds themselves, the
 * high-contrast mode to R1/R2 of tokens.css, which strengthen them to 7:1 and
 * 4.5:1. The numbers live in contrast.ts so a threshold is written once (drift
 * rule, .tmp/TASK-highcontrast.md §1).
 */
export const SHADE_FLOORS = {
  standard: { text: WCAG_AA_NORMAL, ui: WCAG_NON_TEXT },
  high: { text: WCAG_AAA_NORMAL, ui: WCAG_NON_TEXT_STRICT },
} as const;

/**
 * Which step of `generate()` output each AntD token paints, per algorithm, composed
 * from the palette maps in `antd/es/theme/themes/default/colors.js:3-18` and
 * `themes/dark/colors.js:3-18` (light palette *n* -> ramp index *n-1*; dark swaps 5,
 * 6 and 7: palette 5 -> ramp 6, 6 -> 5, 7 -> 4) with the token -> palette table in
 * `antd/es/theme/themes/shared/genColorMapToken.js:27-77`.
 *
 * Two facts in that composition are easy to get wrong and both change a control:
 *  - `colorPrimary` itself is palette 6, so in the light algorithm it is the ramp's
 *    main step (which `generate()` defines as the seed) while in the dark algorithm
 *    it is ramp step 5 — a *derived* colour, never the seed the theme passes in.
 *    Every resting value here is therefore read back through this table, measured
 *    against the live resolver by `antd-shades.test.ts`.
 *  - `colorErrorHover` is palette 5 like the accent, but `colorSuccessHover` and
 *    `colorWarningHover` are palette 4 — the same step as their `*BorderHover`.
 *    Hence `stateHover` (accent and danger, the two families that fill a control)
 *    versus `tintHover`.
 *
 * Hover is ramp 6 in dark and 4 in light — the reordering is exactly what makes
 * hover read lighter than rest in both algorithms. This is the one brittle fact in
 * the theme layer, so an antd upgrade that reorders a palette fails the suite loudly
 * instead of silently repainting a control below its floor.
 */
export const RAMP_INDEX = {
  light: { border: 2, borderHover: 3, tintHover: 3, stateHover: 4, base: 5, active: 6 },
  dark: { border: 2, borderHover: 3, tintHover: 3, stateHover: 6, base: 5, active: 4 },
} as const;

export type RampSlot = keyof (typeof RAMP_INDEX)['light'];

/** AntD's own ramp for `seed` under the active algorithm. */
export function rampOf(dark: boolean, seed: string): string[] {
  return dark ? generate(seed, { theme: 'dark' }) : generate(seed);
}

/** The step AntD paints for `slot`, from the same ramp `pinShade` searches. */
export function shadeOf(dark: boolean, ramp: string[], slot: RampSlot): string {
  return ramp[RAMP_INDEX[dark ? 'dark' : 'light'][slot]];
}

/**
 * The surface in `surfaces` that `colour` is hardest to separate from. Decided by
 * measurement rather than by "is it the panel?": one AntD control sits on the
 * container, layout or elevated surface depending on where it is mounted, and in
 * dark theme the *lightest* of them is the hardest one for a light accent.
 */
export function worstSurface(colour: string, surfaces: readonly string[]): string {
  return surfaces.reduce((worst, next) =>
    contrastRatio(colour, next) < contrastRatio(colour, worst) ? next : worst,
  );
}

/**
 * The ink of a filled control — the label AntD paints with `colorTextLightSolid`,
 * which `theme/util/alias.js:56` hardcodes to `#fff` whatever the fill is.
 *
 * Three neutral inks are offered: `colorWhite`, `colorText` and `colorBgBase`, the
 * three the theme already defines. Which one survives the accent is a measurement,
 * not a convention: the accent of the high-contrast dark mode is a near-white AAA
 * *text* colour, so white on top of it is 1.95:1 while `colorBgBase` on top of it
 * is 8.92:1. "Dark ink on a bright fill" is what a high-contrast accent button
 * looks like when the accent is a light colour — the same inversion the operating
 * system's high-contrast themes use.
 *
 * The choice is made against the *resting* fill because that is the state on screen
 * almost all the time; the hover and pressed fills are then pinned so that this
 * same ink stays legible on them, which is the shade search's job, not the ink's.
 */
export function fillInk(fill: string, inks: readonly string[]): string {
  return inks.reduce((best, next) =>
    contrastRatio(next, fill) > contrastRatio(best, fill) ? next : best,
  );
}

/** Measurement of one pinned shade, so the gate can report numbers it did not
 *  have to re-derive. */
export interface ShadeMeasure {
  /** Against the worst surface the token is painted on. */
  onSurface: number;
  /** Against the fill ink, when the token serves as a fill. */
  onInk?: number;
}

/** Outcome of one pin, kept for the gate's diagnostics and the theme's comments. */
export interface ShadePin {
  /** AntD token name, for reports. */
  token: string;
  /** The value the theme uses. */
  colour: string;
  /** What AntD would have painted, for the diff in the report. */
  antd: string;
  /** True when every *enforced* role clears its floor at `colour`. */
  passes: boolean;
  measured: ShadeMeasure;
  /**
   * Set when an enforced floor could not be met anywhere on the ramp, or when a
   * fill's advisory surface separation is below the non-text floor. Records the
   * measurement instead of hiding it — the practice tokens.css already follows for
   * the two compromises its own rules cannot solve.
   */
  deviation?: string;
}

/**
 * Pick the ramp step a shade should take, or AntD's own step untouched when it
 * already clears every enforced role — so a compliant theme stays byte-identical
 * and only the broken values move.
 *
 * Roles are passed in as a set, because one token paints several: `colorPrimary-
 * Hover` is at once the primary button's fill, the default button's hovered border
 * and its hovered label.
 *  - `surface` + `uiFloor` — the non-text role: border, indicator, or fill that has
 *    to read as separate from its surface. Omitted where the role is advisory.
 *  - `ink` + `inkFloor` — the fill role: the colour painted *under* a label.
 *  - `textFloor` — the same colour painted *as* text against `surface`.
 *  - `exclude` — shades already taken by the resting colour or by another state.
 *    A state exists to look different, so hover may not resolve onto the resting
 *    colour and pressed may not resolve onto hover.
 *
 * Selection order: keep AntD's step when it works; otherwise take the nearest step
 * that clears every enforced role; otherwise keep the *label* (SC 1.4.3 outranks SC
 * 1.4.11 for a control the user has to read) and report the shortfall; if even the
 * label is unfixable, keep the step of what is left that is most legible and report
 * it.
 *
 * `side` and `beyond` keep a filled control's states readable as a sequence. The
 * direction itself is not fixed — darkening a filled button on hover is as normal a
 * convention as lightening it (and it is the only direction that keeps a white label
 * legal, see the header) — but the three states must be monotonic: hover leaves the
 * resting colour one way, pressed continues that way rather than flipping back
 * through it. Without that, the same click would read as "lift, then sink", which
 * the eye parses as two different affordances. Tokens that paint text have no depth
 * to preserve — a link darkening on hover is as conventional as one lightening — so
 * they take neither option.
 */
export function pinShade(spec: {
  token: string;
  dark: boolean;
  ramp: string[];
  slot: RampSlot;
  /** Every surface this token is painted on; each candidate must clear every one. */
  surfaces: readonly string[];
  /** The colour the same control paints in its resting state. */
  resting: string;
  /** Restrict candidates to the lighter (+1) or darker (-1) side of `resting`. */
  side?: 1 | -1;
  /** Restrict candidates to those further from `resting` than this colour. */
  beyond?: string;
  uiFloor?: number;
  ink?: string;
  inkFloor?: number;
  textFloor?: number;
  /** Shades already taken by another state. */
  exclude?: readonly string[];
}): ShadePin {
  const {
    token,
    dark,
    ramp,
    slot,
    surfaces,
    resting,
    side,
    beyond,
    uiFloor,
    ink,
    inkFloor,
    textFloor,
    exclude = [],
  } = spec;
  const index = RAMP_INDEX[dark ? 'dark' : 'light'];
  const antd = ramp[index[slot]];
  const taken = [resting, ...exclude];
  /* The worst-case surface is a property of the candidate, not of the resting colour:
     a link lightening on hover gets harder to see on the lightest surface, while the
     same link at rest is hardest to see on the darkest one. So each colour is scored
     against the whole set and has to clear the floor on every member of it. */
  const worstOnSurfaces = (c: string) =>
    Math.min(...surfaces.map((s) => contrastRatio(c, s)));
  /* Depth is a luminance relation, not a ramp-index one: the dark algorithm's ramp
     is reordered and its step 5 is not the seed, so "darker than the resting colour"
     can only be decided by measuring lightness. */
  const restL = relativeLuminance(resting);
  const lightness = (c: string) => relativeLuminance(c) - restL;
  const onSide = (c: string) => side === undefined || Math.sign(lightness(c)) === side;
  const pastBeyond = (c: string) =>
    beyond === undefined || Math.abs(lightness(c)) > Math.abs(lightness(beyond));
  /* The label roles are the ones a person reads: the ink a fill carries, and this
     colour itself when it is painted as text. A fill's separation from its surface
     is a different success criterion (1.4.11) and must never outrank a label, so it
     is measured and reported but excluded from this function. */
  const labelOf = (c: string): number =>
    Math.min(
      ink === undefined ? Infinity : contrastRatio(ink, c),
      textFloor === undefined ? Infinity : worstOnSurfaces(c),
    );
  const labelFloor = Math.min(
    ink === undefined ? Infinity : (inkFloor ?? Infinity),
    textFloor ?? Infinity,
  );
  const labelOk = (c: string) => labelOf(c) >= labelFloor;
  const uiOk = (c: string) => uiFloor === undefined || worstOnSurfaces(c) >= uiFloor;
  const measure = (c: string): ShadeMeasure => ({
    onSurface: worstOnSurfaces(c),
    ...(ink === undefined ? {} : { onInk: contrastRatio(ink, c) }),
  });
  /* AntD's own step is kept untouched when it already clears the enforced roles —
     so a compliant theme stays byte-identical and only the broken values move.
     `resting` does not disqualify it: the state slots (3, 4, 6) are never the base
     slot (5) and a ramp is strictly monotonic in lightness, so no state step can
     *be* the resting colour. Colliding with a state that was pinned earlier is a
     different matter, and that is exactly what `exclude` still forbids — two states
     on one shade would show no state at all. */
  if (!exclude.includes(antd) && labelOk(antd) && uiOk(antd)) {
    return { token, colour: antd, antd, passes: true, measured: measure(antd) };
  }
  const pool = ramp
    .map((colour, i) => ({ colour, i }))
    .filter(({ colour, i }) => i !== index[slot] && !taken.includes(colour))
    .filter(({ colour }) => onSide(colour) && pastBeyond(colour))
    .sort((a, b) => Math.abs(a.i - index[slot]) - Math.abs(b.i - index[slot]));
  const hit = pool.find(({ colour }) => labelOk(colour) && uiOk(colour));
  if (hit) return { token, colour: hit.colour, antd, passes: true, measured: measure(hit.colour) };
  /* Nothing clears both roles, so the label decides. AntD's own step is in the
     running — unless a state pinned earlier already took that shade — because a pin
     that leaves the label *less* legible than the stock theme is a regression dressed
     up as a fix. */
  const candidates = (exclude.includes(antd) ? [] : [antd]).concat(
    pool.map(({ colour }) => colour),
  );
  const best = candidates.reduce(
    (keeper, c) => (labelOf(c) > labelOf(keeper) ? c : keeper),
    candidates[0] ?? antd,
  );
  const m = measure(best);
  const label = labelOf(best);
  const shortfall = [
    label < labelFloor ? `${label.toFixed(2)}:1 label against a ${labelFloor.toFixed(1)}:1 floor` : '',
    uiFloor !== undefined && m.onSurface < uiFloor
      ? `${m.onSurface.toFixed(2)}:1 from ${worstSurface(best, surfaces)} against a ${uiFloor.toFixed(1)}:1 floor`
      : '',
  ].filter((s) => s !== '');
  return {
    token,
    colour: best,
    antd,
    passes: labelOk(best) && uiOk(best),
    measured: m,
    ...(shortfall.length === 0
      ? {}
      : { deviation: `${token} has no ramp step clearing ${shortfall.join(' and ')}` }),
  };
}

/** Seeds, inks and surfaces a shade decision needs, all from the theme palette. */
export interface ShadeContext {
  dark: boolean;
  high: boolean;
  /** Accent seed (`colorPrimary`, which also seeds the links). */
  primary: string;
  error: string;
  success: string;
  warning: string;
  /** Theme text colour and page background, offered as fill inks. */
  text: string;
  appBg: string;
  /**
   * Every solid surface an AntD control can actually be mounted on: the container,
   * layout and elevated backgrounds, which are what panels, toolbars, dropdowns,
   * popovers and modals paint. Measured over the whole set rather than assumed to
   * be the panel, because a dropdown's border sits on the elevated colour while the
   * same button's border sits on the container.
   *
   * Excluded on evidence, not by taste: the page background is behind layout gaps
   * only (no AntD control is positioned there), and `--ag-pill-bg`, `--ag-log-bg`,
   * the diff tint bands and the titlebar gradient are painted by the app's own CSS
   * (`app.css`, `diff-hover.css`, `failure.css`, `suspend.css`) around hand-rolled
   * markup — `TitleBar.tsx` draws its own chrome icons and mounts no AntD control.
   * If a control is ever mounted on one of those, add the hex here and the pins
   * recompute; the gate will show which shades moved.
   */
  surfaces: readonly string[];
}

/** Full shade decision: the token overrides plus the report behind them. */
export interface ShadePlan {
  /** AntD token name -> value, for `ThemeConfig.token`. */
  token: Record<string, string>;
  /** The fill ink for every filled control (`colorTextLightSolid`). */
  fillInk: string;
  /**
   * The accent as AntD actually paints it: `colorPrimary`'s resolved value, which is
   * the seed in the light algorithm and the dark ramp's step 6 in the dark one.
   *
   * Exposed because the app's own CSS paints the same brand accent on solid surfaces
   * (`--ag-accent-fill`, the checkboxes, current-branch chip, selection markers). One
   * accent shown as two purples side by side — an AntD primary button beside a CSS
   * chip — is what this value exists to prevent: the CSS mirrors this hex, and the
   * unit gate recomputes it from the ramp so the mirror cannot rot.
   */
  accentFill: string;
  /**
   * The accent painted *as text*: `colorLink`, the resting colour of every
   * `type="link"` button and anchor.
   *
   * Separate from `accentFill` because the two roles want opposite ends of the same
   * ramp, and in the dark standard mode no single step serves both. Measured against
   * the three control surfaces (`ShadeContext.surfaces`): the resting fill step is
   * 2.51:1 as text — under the AA floor — while the nearest step that clears 4.5 as
   * text is 6.53, and that one is only 1.6:1 as a fill under a white label. AntD
   * itself resolves both roles to the same step, which is the defect this splits.
   *
   * Delivered through the trailing derivative in `antdTheme.ts` rather than
   * `token`, because `colorLink` is a *seed* key: `alias.js:23-25` deletes seed keys
   * from the override before the alias pass, so writing it in `ThemeConfig.token`
   * only re-seeds the ramp that produced the value we are replacing.
   */
  linkBase: string;
  /**
   * The default button's hovered and pressed labels, for
   * `ThemeConfig.components.Button`. They are separate from `token` because they are
   * component tokens: `getComponentToken` merges them over the derived defaults
   * (`@ant-design/cssinjs-utils/es/util/getComponentToken.js:23`) and they never
   * reach the global token object.
   */
  buttonLabel: { hover: string; active: string };
  /** Every pin, including the ones AntD already got right. */
  report: ShadePin[];
}

/**
 * Every derived shade the theme pins.
 *
 * The role sets come from the style sources, not from the token names. What each
 * family actually paints in *this* app:
 *  - primary — `colorPrimaryHover`/`Active` paint the primary button's hovered and
 *    pressed *fill* plus the `type="primary" ghost` outline (`button/style/index.js`
 *    `genGhostButtonStyle`), and they were AntD's choice for the default button's
 *    hovered label until `buttonDefaultLabel` moved that role here; `colorPrimary-
 *    Border`/`BorderHover` paint selected-card and input-group outlines. The
 *    `type="primary"` buttons the app actually renders (28 of them) are
 *    `color=primary variant=solid`, whose label is `colorTextLightSolid`.
 *  - error — same fill roles for `danger` buttons, plus error outlines.
 *  - success and warning — outlines and icon tints only; no filled control in this
 *    app is painted with them, so their shades are judged as non-text.
 *  - links — `type="link"` buttons and every anchor go through `genLinkStyle`
 *    (`button/style/index.js`), which paints `colorLink` / `colorLinkHover` /
 *    `colorLinkActive` as text, always. `colorLink` is AntD's own hover step for a
 *    plain `type="primary"` button's label, which is why the text pins read that
 *    step rather than their own when the step is already legible.
 *
 * Hover is pinned before pressed, and pressed may only move *further* from the
 * resting colour than hover already did, so the two states cannot collapse onto each
 * other, onto the resting colour, or back through it. The ink is resolved once,
 * against the resting primary fill: AntD has a single `colorTextLightSolid`, so one
 * ink has to serve primary and danger alike, and the error family reports a
 * deviation if it ever cannot.
 */
export function planShades(ctx: ShadeContext): ShadePlan {
  const floors = SHADE_FLOORS[ctx.high ? 'high' : 'standard'];
  const token: Record<string, string> = {};
  const report: ShadePin[] = [];
  const primaryRamp = rampOf(ctx.dark, ctx.primary);
  const primaryBase = shadeOf(ctx.dark, primaryRamp, 'base');
  const ink = fillInk(primaryBase, ['#ffffff', ctx.text, ctx.appBg]);
  /* One text role on one ramp: the mode's text floor, no side constraint, and the
     pin is only pushed to the report — the caller decides whether it becomes a global
     token override or a component-token one. */
  const textPin = (
    tokenName: string,
    ramp: string[],
    slot: RampSlot,
    resting: string,
    exclude: readonly string[],
  ): ShadePin => {
    const pin = pinShade({
      token: tokenName,
      dark: ctx.dark,
      ramp,
      slot,
      surfaces: ctx.surfaces,
      resting,
      textFloor: floors.text,
      exclude,
    });
    report.push(pin);
    return pin;
  };
  /**
   * The side of `resting` a filled control's states have to live on, or undefined
   * when both sides offer a legible fill. Decided by scanning the ramp, because
   * which side works depends on the ink: a white label on a light accent has no
   * legible step above the resting colour, so every state must darken.
   */
  const fillSide = (
    ramp: string[],
    resting: string,
    uiFloor: number | undefined,
  ): 1 | -1 | undefined => {
    const legible = (c: string) =>
      contrastRatio(ink, c) >= floors.text &&
      (uiFloor === undefined || Math.min(...ctx.surfaces.map((s) => contrastRatio(c, s))) >= uiFloor);
    const sides = [1, -1].filter((side) =>
      ramp.some((c) => Math.sign(relativeLuminance(c) - relativeLuminance(resting)) === side && legible(c)),
    );
    return sides.length === 1 ? (sides[0] as 1 | -1) : undefined;
  };
  /* One non-text floor for the whole plan: enforced in the high-contrast mode,
     advisory (measured, reported, never enforced) in the standard mode. See the
     header; keeping it in one place is what makes the rule checkable — a pin that
     asks for a stricter floor than this is a policy change, not a detail. */
  const uiFloor = ctx.high ? floors.ui : undefined;
  const family = (name: string, seed: string, roles: { fill: boolean; border: boolean }) => {
    const ramp = name === 'Primary' ? primaryRamp : rampOf(ctx.dark, seed);
    /* What AntD actually paints at rest: palette 6, which is the seed only in the
       light algorithm. In dark it is a derived step, so the resting colour of the
       HC dark accent is `#bfb4d9`, never the `#ddd0fc` the theme passes in. */
    const base = shadeOf(ctx.dark, ramp, 'base');
    const fillState = (
      tokenName: string,
      slot: RampSlot,
      opts: { side?: 1 | -1; beyond?: string },
    ): ShadePin => {
      const pin = pinShade({
        token: tokenName,
        dark: ctx.dark,
        ramp,
        slot,
        surfaces: ctx.surfaces,
        resting: base,
        side: opts.side,
        beyond: opts.beyond,
        uiFloor,
        ink: roles.fill ? ink : undefined,
        inkFloor: roles.fill ? floors.text : undefined,
        exclude: opts.beyond === undefined ? [] : [opts.beyond],
      });
      token[pin.token] = pin.colour;
      report.push(pin);
      return pin;
    };
    const side = roles.fill ? fillSide(ramp, base, uiFloor) : undefined;
    /* Danger fills a control like the accent does, so it follows the accent's hover
       step; success and warning only tint, and their hover is their border-hover. */
    const hover = fillState(`color${name}Hover`, roles.fill ? 'stateHover' : 'tintHover', { side });
    const hoverSide =
      Math.sign(relativeLuminance(hover.colour) - relativeLuminance(base)) as 1 | -1;
    fillState(`color${name}Active`, 'active', { side: hoverSide, beyond: hover.colour });
    if (roles.border) {
      for (const slot of ['border', 'borderHover'] as const) {
        const pin = pinShade({
          token: `color${name}${slot === 'border' ? 'Border' : 'BorderHover'}`,
          dark: ctx.dark,
          ramp,
          slot,
          surfaces: ctx.surfaces,
          resting: base,
          uiFloor,
        });
        token[pin.token] = pin.colour;
        report.push(pin);
      }
    }
    return base;
  };
  const primaryBaseOf = family('Primary', ctx.primary, { fill: true, border: true });
  family('Error', ctx.error, { fill: true, border: true });
  family('Success', ctx.success, { fill: false, border: true });
  family('Warning', ctx.warning, { fill: false, border: true });
  /* Links share the accent ramp, and their *resting* colour is pinned first. AntD
     resolves `colorLink` to the same palette-6 step as the button fill — one colour
     for two roles that want opposite ends of the ramp — so a link is painted with the
     fill's mid-tone: measured 2.51:1 as text against the dark mode's elevated
     surface, under the AA floor, on the six `type="link"` actions the app ships
     (the retry/reveal buttons in FailureDialog and the two external-tool openers).
     Pinning the base before the states means the states are measured against the
     colour the link actually rests on, and `exclude` keeps them off it — a hover that
     resolves onto the resting colour shows no state at all. */
  const linkBase = textPin('colorLink', primaryRamp, 'base', primaryBaseOf, []);
  const linkHover = textPin('colorLinkHover', primaryRamp, 'tintHover', linkBase.colour, [
    linkBase.colour,
  ]);
  token.colorLinkHover = linkHover.colour;
  const linkActive = textPin('colorLinkActive', primaryRamp, 'active', linkBase.colour, [
    linkBase.colour,
    linkHover.colour,
  ]);
  token.colorLinkActive = linkActive.colour;
  /* The default button's hovered and pressed *labels*, split off the fill tokens
     (header). Pinned as text on the accent ramp and against the surfaces the buttons
     sit on, so a hovered label is judged against its own surface rather than against
     the accent it would otherwise inherit. `colorText` is excluded because that is the
     resting label: a hover that resolves onto it shows no state at all. */
  const hoverLabel = textPin('defaultHoverColor', primaryRamp, 'stateHover', ctx.text, [ctx.text]);
  const activeLabel = textPin('defaultActiveColor', primaryRamp, 'active', ctx.text, [
    ctx.text,
    hoverLabel.colour,
  ]);
  return {
    token,
    fillInk: ink,
    /* The two accent roles, split because one hex cannot serve both in the dark
       standard mode (the fill-legal and text-legal steps of that ramp are disjoint
       sets — see ShadePlan.linkBase). */
    accentFill: primaryBaseOf,
    linkBase: linkBase.colour,
    buttonLabel: { hover: hoverLabel.colour, active: activeLabel.colour },
    report,
  };
}
