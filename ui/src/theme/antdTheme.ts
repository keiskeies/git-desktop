import { theme as antdTheme, type MappingAlgorithm, type ThemeConfig } from 'antd';
import type { MapToken } from 'antd/es/theme/interface';

/**
 * AntD token bridge (DESIGN.md 4.8). Colours mirror 5.9 for AntD controls; the
 * custom surfaces read the same values from tokens.css. CSS variables cannot be
 * passed to AntD's colour *ramp* (the algorithms do arithmetic on their inputs),
 * so the palette is repeated here intentionally — including the high-contrast
 * overrides: every `high` entry below is the exact hex of the matching
 * `[data-contrast='high']` override in tokens.css (which documents how each value
 * was derived and measured), not an independent pick. What cannot be computed —
 * a derived shade of a seed AntD picks for us — is not hand-picked either; it
 * comes from `antdShades.ts`, which walks AntD's own ramp.
 */
import genControlHeight from 'antd/es/theme/themes/shared/genControlHeight.js';
import genFontMapToken from 'antd/es/theme/themes/shared/genFontMapToken.js';
import { planShades, type ShadeContext } from './antdShades';
const PALETTE = {
  accent: '#8b5cf6',
  /* High-contrast dark accent: mirrors --ag-accent in the dark HC block. The
     top-level accent doubles as the dark accent (see buildAntdTheme), so its
     HC twin lives beside it rather than inside `dark`. */
  highAccent: '#ddd0fc',
  dark: {
    appBg: '#191a1b',
    chromeBg: '#26282d',
    panelBg: '#191a1b',
    elevatedBg: '#2d2f35',
    border: '#33363c',
    text: '#d1d3da',
    textSecondary: '#9b9ea7',
    added: '#73c991',
    deleted: '#f14c4c',
    conflict: '#e5a50a',
    /* HC deltas only; keys absent here keep their standard value. */
    high: {
      border: '#abadaf',
      textSecondary: '#d5d6da',
      added: '#b1e1c1',
      deleted: '#f9b2b2',
      conflict: '#ecbe4f',
    },
  },
  light: {
    accent: '#7048d8',
    appBg: '#f4f5f8',
    chromeBg: '#e9ebf0',
    panelBg: '#ffffff',
    elevatedBg: '#e9ebf0',
    border: '#d9dce2',
    text: '#1f2329',
    textSecondary: '#666b75',
    added: '#1a7f37',
    deleted: '#cf222e',
    conflict: '#a56906',
    high: {
      accent: '#5436a6',
      border: '#66676a',
      textSecondary: '#494d54',
      added: '#125927',
      deleted: '#971922',
      conflict: '#654800',
    },
  },
} as const;

/** The UI font baseline; a user-chosen size is passed in by App.tsx (5.2). */
const UI_FONT_BASE = 13;

/**
 * The resting control height, DESIGN.md 5.2 and 4.8 (「controlHeight 28」). It is the
 * *seed*: the height map (SM/XS/LG) is generated from it, so this is the only height
 * the theme states.
 *
 * It used to also be the row metric — the app's rows were 28px so that a field could
 * sit in a row without either side lying. D240 tightened the rows (`--ag-change-row-h`
 * and `--ag-branch-row-h` to 24, `--ag-commit-row-h` to 26) on a direct density
 * request, and this number stayed: three other consumers are pinned to 28 and none of
 * them is a row — `controlHeightXS` is `controlHeight × 0.5` = 14 = `--ag-check-size`
 * (see below), and the hand-set SMALL 26 / LARGE 32 only bracket 28, so dropping the
 * seed under them would invert the size map. AntD fields live in toolbars and dialogs,
 * not inside these lists, so the two numbers no longer need to agree.
 */
const CONTROL_HEIGHT = 28;

/**
 * The small and large control heights.
 *
 * Neither is generated. AntD's map is `controlHeight × {0.75, 1.25}`
 * (`themes/shared/genControlHeight.js`), which at this baseline gives 21 and 35, and
 * `compactAlgorithm` first takes the baseline to 24, which would give 18 and 30 —
 * neither of which is a number the app uses anywhere. Both values come from the app:
 *  - `SMALL` 26 is the height the app already paints for its own small control
 *    (`.ag-gitlog-tab`, app.css:1661). 117 controls render `size="small"`, and an
 *    AntD input beside a log tab has to agree with it.
 *  - `LARGE` 32 is 5.2's 「动作按钮 | 高 32」 and `--ag-action-btn-h`; it is what the
 *    `size="large"` commit/push actions render, so the token and the CSS row height
 *    cannot disagree.
 *
 * `controlHeightXS` is deliberately left to AntD (`controlHeight × 0.5`): at the 28
 * baseline that is 14, which is `--ag-check-size`, so the generated value is already
 * the app's own checkbox metric.
 *
 * All three heights are the same in both densities. That is the point of the setting
 * being *spacing* rather than size: every row height in 5.2 is marked 「固定」 (变更树
 * 行 24, 提交行 26, 动作按钮 32, 弹出菜单行 30, 状态栏 24), and those are app CSS, not
 * AntD. A density that grew the controls would put a 32px AntD field inside a toolbar
 * row it cannot change, so the two densities differ in AntD's size map instead —
 * measured `size`/`padding`/`margin` 8 in compact against 16 in comfortable, which is
 * what moves dialog padding, dropdown insets, form spacing and card padding while the
 * toolbars stay exactly as designed.
 */
const SMALL_CONTROL_HEIGHT = 26;
const LARGE_CONTROL_HEIGHT = 32;


/**
 * The prose leading, stated once. `--ag-leading-ui` in tokens.css holds the same
 * number for the app's own surfaces, and `antd-shades.test.ts` asserts the two
 * agree — the pairing check-values.mjs cannot enforce (it skips this file, since
 * AntD takes numbers and not `var()`). D233 tightened both from 1.5.
 */
export const UI_LEADING = 1.4;

/**
 * The shade decision inputs for one mode, derived from the palette by the same
 * rules `buildAntdTheme` uses. Separate from it so the unit test can assert the
 * plan (and the WCAG deviation list) without building a whole ThemeConfig.
 */
export function shadeContextFor(dark: boolean, high: boolean): ShadeContext {
  const theme = dark ? PALETTE.dark : PALETTE.light;
  const palette = high ? { ...theme, ...theme.high } : theme;
  return {
    dark,
    high,
    primary: high
      ? dark
        ? PALETTE.highAccent
        : PALETTE.light.high.accent
      : dark
        ? PALETTE.accent
        : PALETTE.light.accent,
    error: palette.deleted,
    success: palette.added,
    warning: palette.conflict,
    text: palette.text,
    appBg: palette.appBg,
    /* Container, layout and elevated: the three backgrounds AntD paints controls
       on. See ShadeContext.surfaces for what is excluded and why. */
    surfaces: [palette.panelBg, palette.chromeBg, dark ? palette.elevatedBg : palette.panelBg],
  };
}

/**
 * State the seed keys that the mode and density algorithms otherwise consume.
 *
 * A derivative in the algorithm chain receives the *original seed* as its first
 * argument and the previous stage's output as its second
 * (`@ant-design/cssinjs/lib/theme/Theme.js:41`, the `reduce` in
 * `getDerivativeToken`), and the seed keys are precisely the ones
 * `antd/es/theme/util/alias.js:23-25` deletes from `ThemeConfig.token` before it
 * computes the alias tokens — the non-seed overrides are re-applied afterwards
 * (`alias.js:174`), the seed ones are not. So `ThemeConfig.token` can only *seed*
 * a colour or a size; the value that finally reaches the CSS is whatever the
 * algorithms derived from that seed. Three consequences, all handled here:
 *
 *  - A compact build that wants 13px text inside 28px controls cannot say so
 *    through `token`: `fontSize` and `controlHeight` written there are dropped,
 *    and what reaches the CSS is the derived pair — 12px in 24px controls, with
 *    `fontSizeLG` dragged down onto the same line as the body text.
 *  - `colorPrimary: '#8b5cf6'` is the brand *seed*, not the accent AntD paints:
 *    the dark algorithm re-ramps it and resolves it to that ramp's step 6
 *    (`themes/dark/colors.js:5-18` reorders the palette, so palette 6 is not the
 *    input). `ShadePlan.accentFill` is the resolved value the app's CSS mirrors.
 *  - `colorLink` is a seed key too, so `alias.js` drops the `token` entry and
 *    `genColorMapToken.js:22` re-derives the links from the accent ramp — the step
 *    that cannot clear the mode's text floor (see `ShadePlan.linkBase`). Writing
 *    the computed pin into `token` therefore does nothing, and the only place a
 *    link colour can be stated is the derivative output.
 *
 * The font ladder comes from AntD's own generator (`genFontMapToken`, i.e. the
 * e-curve of `genFontSizes`), so SM/LG/headings stay a coherent scale when the user
 * rescales the UI font (D32) instead of following a hand-written `fontSize - 1`,
 * except for the leading every size in that ladder ships with — see below.
 * Together with the height map this also *undoes* `compactAlgorithm`, which takes its
 * base size from `fontSizeSM` and subtracts 4 from `controlHeight`
 * (`themes/compact/index.js`) — correct for a stock AntD app, wrong for one whose
 * row heights are a published spec. What is deliberately kept from that algorithm is
 * its size map (`genCompactSizeMapToken`), the one thing the density setting is for.
 *
 * What is overridden rather than restored is `lineHeight` — every line-height key
 * `genFontMapToken` emits, body/SM/LG and the five headings. AntD's generator
 * derives it as `(size + 8) / size`, i.e. 1.615 at 13px and 1.8 at 11px: an
 * absolute +8px of leading, which widens with the ramp in the one direction a Git
 * client should not widen. The app's prose leading is `--ag-leading-ui` in
 * tokens.css (D233 tightens it to 1.4), so the AntD text that sits beside that
 * prose — tooltip bodies, modal copy, form descriptions — is pinned to the same
 * ratio, stated once as `UI_LEADING` and asserted equal to the CSS token below.
 * Nothing fixed moves: 5.2's 「行高 28」 is this file's `controlHeight`, the row
 * heights are app CSS (D59), and `fontSize × 1.4` still clears every control and
 * row with room (`antd-shades.test.ts` keeps asserting the fit).
 */
function restoreSeedTokens(fontSize: number, link: string): MappingAlgorithm {
  return (_seed, derived) => {
    /* `derived` is only undefined when this is the *first* algorithm in the chain,
       i.e. when there is nothing to undo; here it is always the output of the mode
       algorithm (plus `compactAlgorithm` in compact density). */
    const map = derived ?? ({} as MapToken);
    /* Keep the sizes from the generator; replace the leading it ships with the
       app's. `fontHeight*` follows the same ratio (AntD rounds `lineHeight × size`
       for its own text boxes, so leaving the old pair here would re-introduce the
       +8px through the back door). */
    const fonts = genFontMapToken(fontSize);
    const lined = {
      ...fonts,
      lineHeight: UI_LEADING,
      lineHeightSM: UI_LEADING,
      lineHeightLG: UI_LEADING,
      lineHeightHeading1: UI_LEADING,
      lineHeightHeading2: UI_LEADING,
      lineHeightHeading3: UI_LEADING,
      lineHeightHeading4: UI_LEADING,
      lineHeightHeading5: UI_LEADING,
      fontHeight: Math.round(UI_LEADING * fonts.fontSize),
      fontHeightSM: Math.round(UI_LEADING * fonts.fontSizeSM),
      fontHeightLG: Math.round(UI_LEADING * fonts.fontSizeLG),
    };
    return {
      ...map,
      ...lined,
      colorLink: link,
      controlHeight: CONTROL_HEIGHT,
      ...genControlHeight({ ...map, controlHeight: CONTROL_HEIGHT }),
      controlHeightSM: SMALL_CONTROL_HEIGHT,
      controlHeightLG: LARGE_CONTROL_HEIGHT,
    };
  };
}


export function buildAntdTheme(
  dark: boolean,
  density: 'compact' | 'comfortable' = 'compact',
  fontSize = UI_FONT_BASE,
  highContrast = false,
): ThemeConfig {
  const theme = dark ? PALETTE.dark : PALETTE.light;
  /* Spread keeps every standard key and lets the HC deltas win; the result is
     still a plain palette object for the token block below. */
  const palette = highContrast ? { ...theme, ...theme.high } : theme;
  /* One source for the mode's accent and shade inputs: `shadeContextFor` decides
     which accent hex a mode uses (including the HC twins), and `colorPrimary`
     below is that same value, so a pin can never disagree with the seed it was
     measured against. */
  const shadeCtx = shadeContextFor(dark, highContrast);
  const accent = shadeCtx.primary;
  /* Selected fills mirror --ag-selected-bg: the CSS tokens mix the accent at
     14%/26% (standard) and 20% (high contrast, compromise 1 in tokens.css),
     and these AntD surfaces can only take a literal rgba, so the HC accent
     hexes and percentages are repeated here (5.9 note in tokens.css). */
  const selectedBg = highContrast
    ? dark
      ? 'rgba(221, 208, 252, 0.20)'
      : 'rgba(84, 54, 166, 0.20)'
    : dark
      ? 'rgba(139, 92, 246, 0.30)'
      : 'rgba(112, 72, 216, 0.12)';
  /* Every derived hover/pressed/link shade is computed, not picked (5.9, O6):
     `planShades` walks AntD's own colour ramp for each seed and pins the step that
     clears the mode's WCAG floor against the worst surface a control of that role
     can be mounted on. `shadeContextFor` is exported so the unit test can assert
     the same plan the app ships (and the acceptance probe can print its report). */
  const shades = planShades(shadeCtx);

  return {
    algorithm: [
      dark ? antdTheme.darkAlgorithm : antdTheme.defaultAlgorithm,
      ...(density === 'compact' ? [antdTheme.compactAlgorithm] : []),
      restoreSeedTokens(fontSize, shades.linkBase),
    ],
    cssVar: true,
    hashed: false,
    token: {
      /* The brand *seed*. `alias.js:23-25` deletes seed keys from this object before
         alias computation, so this value is an input to the colour maps rather than a
         promise about the CSS: the dark algorithm re-ramps it and its palette 6 — the
         resting fill — is `ShadePlan.accentFill`, which `--ag-accent-fill` mirrors.
         Stating the seed is still required, because it is what the ramps, the focus
         ring and every `colorPrimary*` pin in `planShades` are measured against. */
      colorPrimary: accent,
      colorInfo: accent,
      /* `colorLink` is deliberately absent: it is a seed key, so the entry would be
         dropped and the links re-derived from the accent ramp. `restoreSeedTokens`
         states the pinned value in the derivative output, the only place a seed key
         can actually be stated. */
      colorError: palette.deleted,
      colorSuccess: palette.added,
      colorWarning: palette.conflict,
      colorBgBase: palette.appBg,
      colorBgLayout: palette.chromeBg,
      colorBgContainer: palette.panelBg,
      colorBgElevated: dark ? palette.elevatedBg : palette.panelBg,
      colorText: palette.text,
      colorTextSecondary: palette.textSecondary,
      /* D52③: the disabled *reason* is content in HC mode, so the AntD
         disabled label stays readable — the HC secondary (opaque, measured
         7.12 L / 8.47 D worst-bg vs the AA 4.5 floor in .tmp/probe-hc.log)
         replaces the algorithm's faded grey. WCAG exempts inactive controls
         (1.4.3 note); this strengthens beyond the exemption on purpose. */
      ...(highContrast ? { colorTextDisabled: palette.textSecondary } : {}),
      colorBorder: palette.border,
      colorBorderSecondary: palette.border,
      colorSplit: palette.border,
      /* The radius scale is AntD's own `genRadius(base)` — 8 yields {base 8, XS 2,
         SM 6, LG 10}, and `--ag-radius` / `--ag-card-radius` in tokens.css are the
         same 8 and 10. Stating SM/LG here would therefore duplicate a derived
         value with a number that stops tracking the seed if the base changes, so
         only the seed is written. The one deliberate departure from the derived
         LG is the Menu panel: 5.2 / Q1 fix menu radius at 8 (--ag-menu-radius),
         so components.Menu states borderRadiusLG: 8 below, while Modal etc. keep
         the derived 10 (--ag-card-radius). */
      borderRadius: 8,
      /* The control heights are owned by `restoreSeedTokens` (see the note there):
         `controlHeight` is a seed and would be dropped from this object anyway, and
         stating SM/LG twice would let the two lists drift apart. */
      fontSize,
      /* The focus ring shares the app's own ring (`--ag-focus-ring` is the accent
         in all four modes — see tokens.css 33/245/304/362 — and `app.css` draws
         the ring as `0 0 0 var(--ag-focus-width)` at 30% strength, :1112 and
         :3594). AntD draws its focus shadow as `0 0 0 controlOutlineWidth
         controlOutline`, where the derived width is `lineWidth × 2` = 2 — already
         `--ag-focus-width`, so the width needs no override — but the derived
         colour is `colorPrimaryBg` blended over the container, a much weaker tint
         than the rest of the app. Only the strength is stated here, at the same
         30% the CSS uses, so a focused input and a focused app row read as the
         same ring. */
      controlOutline: `color-mix(in srgb, ${accent} 30%, transparent)`,

      /* The font ladder (SM/LG/headings/line heights) comes from
         `restoreSeedTokens`; pinning a second arithmetic here would contradict
         AntD's own e-curve scale. The one thing stated there and not here is the
         leading, and it is stated as `UI_LEADING`, not computed a second time. */
      fontFamily:
        "system-ui, 'Segoe UI', 'Microsoft YaHei UI', 'PingFang SC', sans-serif",
      fontFamilyCode:
        "'JetBrains Mono', 'Cascadia Mono', Consolas, 'Microsoft YaHei UI', monospace",
      boxShadowSecondary: dark ? '0 12px 32px rgba(0, 0, 0, 0.55)' : '0 12px 32px rgba(15, 18, 24, 0.16)',
      ...shades.token,
      /* Labels of filled controls (primary and danger buttons, the selected
         checkbox tick): resolved against the resting fills by `planShades`. */
      colorTextLightSolid: shades.fillInk,
    },
    components: {
      Button: {
        /* The 28/32 heights come from the global seed and its generated map; the
           only component-level decision left is horizontal padding, which AntD
           derives from `paddingContentHorizontal` (= padding + paddingXS = 16,
           minus the 1px border → 15). 12 is the app's own `--ag-space-3`, the step
           every toolbar gap in app.css uses, so button labels line up with the
           rows beside them. */
        paddingInline: 12,
        /* The default (unfilled) button's hovered and pressed *label* is the
           primary shade; in high contrast the plain accent is not legible on the
           panel, so the measured pin replaces it (see ShadePlan.buttonLabel). */
        defaultHoverColor: shades.buttonLabel.hover,
        defaultActiveColor: shades.buttonLabel.active,
      },
      /* Inputs are outlines on whatever surface holds them (reference filter
         bar), so the field itself carries no fill. Hover/active borders and the
         focus colour are the pinned `colorPrimaryHover`/`Active` and
         `controlOutline`, i.e. nothing needs saying here except the fill. */
      Input: {
        colorBgContainer: 'transparent',
      },
      /* Reached through the one antd `Dropdown` (`menu={scopeMenu}` in
         ConflictEditorDialog.tsx) and through every future menu/picker. The
         metrics mirror the app's own menu CSS, which is what the design points at
         as the reference (`.ag-menu-panel` / `.ag-menu-item` in app.css): panel
         radius `--ag-menu-radius` 8 (Q1), row height `--ag-menu-row-h` 30, inline
         padding `--ag-space-2`, row radius 6px. Three of those need saying here:
          - `borderRadiusLG` 8. AntD derives LG from the radius seed (8 -> 10),
            which would leave an AntD menu at 10 while the custom menus sit at 8;
            Q1 picks 8 as the menu radius, so only the Menu panel overrides LG.
            Modal and the rest keep the derived 10 (--ag-card-radius).
          - `itemHeight` 30. AntD's pitch is `itemHeight + 2 × itemMarginBlock`,
            and the margin defaults to `marginXXS` = 4, which would give a 38px
            pitch; the row's own background carries the hover/selected fill, so
            the vertical margin goes to 0 and the height carries the metric.
          - `itemBorderRadius` 6, the nested-radius step: an 8px panel radius on
            a 30px row reads fine at 6; 6 is the app's own row radius, and AntD's
            own radius map puts the step under LG there too.
         `itemMarginInline` stays at AntD's default (`marginXXS`, 4), which is the
         4px inset the panel's own `--ag-space-1` padding already produces. */
      Menu: {
        itemHeight: 30,
        itemBorderRadius: 6,
        borderRadiusLG: 8,
        itemMarginBlock: 0,
        itemBg: 'transparent',
        subMenuItemBg: 'transparent',
        itemSelectedBg: selectedBg,
        itemSelectedColor: palette.text,
      },

      /* Provisioned, not yet used: DESIGN.md 4.8 lists the commit-tree checkbox
         list and the branch sidebar as AntD `Tree`, and the tree is rendered by a
         later milestone. The metrics match the change row (`--ag-change-row-h`, 24px
         since D240) so the two lists cannot disagree when they sit side by side. */
      Tree: {
        titleHeight: 24,
        nodeSelectedBg: selectedBg,
        /* Mirrors --ag-hover-bg: elevated 78% wash (standard) or the same
           HC accent 12% tint the HC token switched to. */
        nodeHoverBg: highContrast
          ? dark
            ? 'rgba(221, 208, 252, 0.12)'
            : 'rgba(84, 54, 166, 0.12)'
          : dark
            ? 'rgba(45, 47, 53, 0.78)'
            : 'rgba(233, 235, 240, 0.72)',
      },
      /* A dialog is a page of work, not a floating chip: it holds forms, lists and
         diffs that are read at length, so it uses the same ground as a panel
         (`--ag-panel-bg`) — which is what the app's own hand-rolled dialogs already
         paint (`.ag-conflict-modal` body rows at app.css 3510 and 3623). AntD's
         default is `colorBgElevated`, i.e. the dropdown colour, and keeping it would
         make a 900px dialog the same surface as a 200px menu. The radius needs no
         override: `borderRadiusLG` is derived from the radius seed and already
         measures 10 (verified through `getDesignToken`, .tmp/d71-radius.mjs). */
      Modal: {
        contentBg: palette.panelBg,
        headerBg: palette.panelBg,
      },

      /* The tooltip is the app's one inverted surface, and the inversion is a
         swap of the theme's own ink and ground: chip = the text colour, ink = the
         panel colour. That is a rule, not a pair of picks, so it survives a theme
         or HC change without re-measuring, and it is measured in both directions:
         text 11.65 (dark) / 15.78 (light) against the AA 4.5 / AAA 7 floors, and
         the chip separated from every surface it floats over by 8.95 / 13.23 at
         the worst (.tmp/d70-tooltip.mjs). AntD's derived spotlight is a fixed
         lightness step of #000, which in dark mode lands *on top of* the panel
         colour (1.10:1 — an invisible chip) while still passing the text check,
         which is exactly the failure a text-only measurement misses. The tooltip
         style reads exactly these two tokens; there is no font-size token in it. */
      Tooltip: {
        colorBgSpotlight: palette.text,
        colorTextLightSolid: palette.panelBg,
      },

      /* Checkbox and Spin are deliberately absent. The box size is
         `controlInteractiveSize`, which the alias layer derives as
         `controlHeight / 2` = 14 — exactly `--ag-check-size`, the box the change
         tree draws — and the default dot is `controlHeightLG / 2` = 16. Pinning
         either number here would freeze a value that is supposed to follow the
         control-height seed, so the theme lets the derivation carry it. */

      /* Provisioned with DESIGN.md 4.8's split panes: 6px is `--ag-splitter-size`,
         the width the app's own resizable gutter already uses (and the drag
         handle's hit area in app.css). AntD's default bar is `lineWidth` = 1px,
         which is both invisible on the panel and far under the hit target a user
         can actually grab. */
      Splitter: {
        splitBarSize: 6,
        splitTriggerSize: 6,
      },
      /* `Message` is absent too: its content background is `colorBgElevated`, which
         is the elevated colour in dark mode and the panel colour in light mode — and
         in light the elevated tint would sit 1.16:1 against the white it floats over,
         so the separation there is AntD's drop shadow, not a fill. */
    },
  };
}
