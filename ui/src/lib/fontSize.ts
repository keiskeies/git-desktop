import { FONT_SIZE_DEFAULT, FONT_SIZE_MAX, FONT_SIZE_MIN } from '../store/appStore';

/**
 * UI font size (DESIGN.md 2.13.1 外观: 字体). The setting has exactly one job
 * here: write the *seed*. Every other text role in `theme/tokens.css` is derived
 * from it (`--ag-font-size-code` / `-gutter` / `-sm` / `-xs` / `-xxs` / `-lg` /
 * `-xl`), and AntD gets the same number from `App.tsx` through
 * `buildAntdTheme(dark, density, fontSize)`.
 *
 * This function used to write `--ag-font-size`, `--ag-font-size-code` and
 * `--ag-font-size-gutter` itself, which meant the relationships 5.2 states
 * (代码 = UI, 行号 = UI - 1) lived in two places at once — here in arithmetic and
 * there as literals in tokens.css. That is the 硬编码孪生 shape D59 records as a
 * defect: the second the doc's relationship changes, one of the two is stale and
 * nothing fails. Deriving them in the stylesheet makes the seed the only number
 * the interface holds about text size, and it is what lets 201 rules that used to
 * hardcode `12px`/`11px` follow the setting: they read a derived token, so one
 * write here moves all of them. Values are unchanged at every legal seed —
 * `max(…, seed - 1)` equals the `Math.max(GUTTER_STEP_PX, px - GUTTER_STEP_PX)`
 * this replaces for all of 11–20.
 */
export function applyFontSize(size: number): void {
  const px = Math.round(
    Number.isFinite(size) ? Math.min(FONT_SIZE_MAX, Math.max(FONT_SIZE_MIN, size)) : FONT_SIZE_DEFAULT,
  );
  document.documentElement.style.setProperty('--ag-font-size', `${px}px`);
}
