/**
 * WCAG 2.1 contrast math (O6, DESIGN.md 11 / 935).
 *
 * This is the single home for the contrast formulas and thresholds used by the
 * high-contrast mode: the unit tests (`src/__tests__/contrast.test.ts`) and the
 * derivation probe (`../../.tmp/probe-hc.mjs`) both import it, so a threshold is
 * written down exactly once (the drift rule in .tmp/TASK-highcontrast.md §1).
 *
 * The constants here are not design choices:
 * - `0.03928`, `0.055`, `2.4`, `0.2126/0.7152/0.0722`, `+0.05` are the WCAG 2.1
 *   definitions of Relative Luminance and Contrast Ratio themselves
 *   (https://www.w3.org/TR/WCAG21/#dfn-relative-luminance, #dfn-contrast-ratio).
 * - 4.5 / 3.0 / 7.0 are the passing ratios of SC 1.4.3 (AA normal / large text)
 *   and SC 1.4.6 (AAA normal text); 3.0 for non-text UI is SC 1.4.11.
 * - The large-text sizes are SC 1.4.3's own definition: >=18pt (24px), or
 *   >=14pt (~18.66px) bold. The UI baseline is 13px (DESIGN.md 5.2, and the font
 *   setting clamps to 11-20px per core/src/settings.rs FONT_SIZE_MAX), so every
 *   screen string in this app is judged as NORMAL text; the large thresholds are
 *   kept only so the probe can state which rule a value was checked against.
 */

/** Passing contrast ratio for normal text, WCAG 2.1 SC 1.4.3 (AA). */
export const WCAG_AA_NORMAL = 4.5;
/** Passing contrast ratio for large text, WCAG 2.1 SC 1.4.3 (AA). */
export const WCAG_AA_LARGE = 3;
/** Passing contrast ratio for normal text, WCAG 2.1 SC 1.4.6 (AAA). */
export const WCAG_AAA_NORMAL = 7;
/** Passing contrast ratio for UI components / graphical objects, SC 1.4.11. */
export const WCAG_NON_TEXT = 3;
/**
 * The high-contrast mode's strengthened non-text target: SC 1.4.11's 3.0 raised
 * to 4.5, i.e. R2 of tokens.css. The strengthening is that file's own rule, not
 * a WCAG threshold, so it lives next to the ones it strengthens and the HC block
 * cites it by name.
 */
export const WCAG_NON_TEXT_STRICT = 4.5;

/** Parse `#rgb` / `#rrggbb` into 0..1 sRGB channels. */
export function hexToRgb(hex: string): [number, number, number] {
  const h = hex.replace('#', '');
  const full = h.length === 3 ? h.split('').map((c) => c + c).join('') : h;
  if (!/^[0-9a-fA-F]{6}$/.test(full)) throw new Error(`not a hex colour: ${hex}`);
  return [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16) / 255) as [
    number,
    number,
    number,
  ];
}

export function rgbToHex(rgb: [number, number, number]): string {
  return (
    '#' +
    rgb
      .map((c) => Math.round(Math.min(1, Math.max(0, c)) * 255).toString(16).padStart(2, '0'))
      .join('')
  );
}

/** sRGB channel linearisation from the WCAG 2.1 luminance definition. */
export function linearize(channel: number): number {
  return channel <= 0.03928 ? channel / 12.92 : Math.pow((channel + 0.055) / 1.055, 2.4);
}

/** WCAG 2.1 Relative Luminance (0..1). */
export function relativeLuminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map(linearize);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG 2.1 Contrast Ratio, 1..21. */
export function contrastRatio(a: string, b: string): number {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  const lighter = Math.max(la, lb);
  const darker = Math.min(la, lb);
  return (lighter + 0.05) / (darker + 0.05);
}

/**
 * sRGB `source-over` blend at alpha `alpha` — the exact arithmetic of both
 * CSS `color-mix(in srgb, X p%, transparent)` over an opaque background and of
 * `opacity: p` on coloured text. High-contrast derivation uses it to prove what
 * a *disabled* control (opacity-dimmed text) still measures against its
 * background; without this the disabled state is the one colour pair nobody can
 * quote a ratio for.
 */
export function blendSrgb(
  fg: string,
  bg: string,
  alpha: number,
): string {
  const [fr, fgc, fb] = hexToRgb(fg);
  const [br, bgc, bb] = hexToRgb(bg);
  return rgbToHex([
    fr * alpha + br * (1 - alpha),
    fgc * alpha + bgc * (1 - alpha),
    fb * alpha + bb * (1 - alpha),
  ]);
}

/**
 * Dichromatic (red-green colour-blind) simulation matrices in *linear* RGB at
 * severity 1.0, from Machado, Oliveira & Fernandes, "A Comparison of Color
 * Deficiency Simulation Algorithms" (Vision Sciences Society, 2009) — the
 * severity table the paper publishes; these are the complete-loss rows.
 * Used only as a *test*: a high-contrast palette passes the colour-blindness
 * clause of DESIGN.md 4.8 when add and delete stay 3:1 apart (SC 1.4.11's own
 * threshold, applied because the two colours are read as adjacent UI objects)
 * after the simulation — i.e. the distinction survives on the luminance axis,
 * not on the hue axis the simulation removes.
 */
const DICHROMAT_MATRICES = {
  protan: [
    [0.152286, 1.052583, -0.204868],
    [0.114503, 0.786281, 0.099246],
    [-0.003882, -0.048116, 1.051998],
  ],
  deuteran: [
    [0.367322, 0.860646, -0.227968],
    [0.280085, 0.672501, 0.047444],
    [-0.01182, 0.04294, 0.968849],
  ],
} as const;

/** One hex colour through a dichromat simulation; returns the simulated hex. */
export function simulateDichromat(hex: string, kind: keyof typeof DICHROMAT_MATRICES): string {
  const m = DICHROMAT_MATRICES[kind];
  const [r, g, b] = hexToRgb(hex).map(linearize);
  const out = m.map((row) => row[0] * r + row[1] * g + row[2] * b);
  const encoded = out.map((c) => {
    const clamped = Math.min(1, Math.max(0, c));
    return clamped <= 0.0031308 ? clamped * 12.92 : 1.055 * Math.pow(clamped, 1 / 2.4) - 0.055;
  });
  return rgbToHex([encoded[0], encoded[1], encoded[2]]);
}

/**
 * Contrast between the add and delete marker colours *after* red-green
 * simulation. `WCAG_NON_TEXT` is the pass line; the `+`/`-` row markers
 * (UnifiedView/SideBySideView, DESIGN.md 4.8) are the belt-and-braces layer
 * that keeps the distinction even at 1.0 ratio.
 */
export function dichromatAddDelSeparation(
  addColor: string,
  delColor: string,
): Record<keyof typeof DICHROMAT_MATRICES, number> {
  return {
    protan: contrastRatio(
      simulateDichromat(addColor, 'protan'),
      simulateDichromat(delColor, 'protan'),
    ),
    deuteran: contrastRatio(
      simulateDichromat(addColor, 'deuteran'),
      simulateDichromat(delColor, 'deuteran'),
    ),
  };
}

/* ------------------------------------------------------------------ *
 * High-contrast mode state (O6).
 * ------------------------------------------------------------------ */

/**
 * The user's stance towards the high-contrast palette — re-exported from
 * `ui/src/api/types.ts` (`ContrastMode`, the wire mirror of the Rust enum in
 * `core/src/settings.rs`, which is the authority — it lives in `settings.json`).
 * `system` defers to `prefers-contrast: more`; `standard` is an explicit refusal
 * that must beat an OS asking for more; `high` is an explicit request. Three
 * states, not a boolean, because the dialog offers three answers and "I said no"
 * is not the same decision as "I never chose" — see the enum doc in settings.rs
 * and `explicit_contrast_beats_the_system_preference` there.
 */
export type { ContrastMode } from '../api/types';
import type { ContrastMode } from '../api/types';

/** Every value the wire form accepts; an unrecognised one is never adopted. */
const CONTRAST_MODES: readonly ContrastMode[] = ['system', 'standard', 'high'];

/**
 * localStorage mirror of the engine field, written by `appStore.setContrastMode`
 * on every change (the same one-writer rule as `ai-git.theme`, and the reason
 * this key is a sibling of it rather than a second opinion). Its only job is the
 * pre-paint frame: `main.tsx` runs `bootstrapHighContrast` before React can have
 * loaded the document, so without it a `prefers-contrast: more` machine — or a
 * session whose switch is on — would paint one frame of standard tokens.
 *
 * A value outside {@link CONTRAST_MODES} reads as `system` (= "no usable cache",
 * so the OS decides), never as a guess. The legacy boolean spelling that a short
 * lived build wrote is migrated: `'true'` was an explicit press of the switch and
 * stays `high`; `'false'` was that build's collapse of "never chose" and "pressed
 * standard" into one value, and is read as `system` — the same resolution the
 * engine applies to a legacy `highContrast` key
 * (`legacy_boolean_high_contrast_is_migrated_not_rejected`), so both halves of the
 * document agree. It costs nothing: this key is a cache, and the engine answer
 * arrives with the first `settingsLoad` anyway.
 */
export const CONTRAST_KEY = 'ai-git.contrast';

/** Reads the mirror back into a stance; anything unusable means `system`. */
export function readContrastMode(storage: Storage): ContrastMode {
  let stored: string | null = null;
  try {
    stored = storage.getItem(CONTRAST_KEY);
  } catch {
    return 'system';
  }
  if (stored === 'true') return 'high';
  if (stored === 'false') return 'system';
  return CONTRAST_MODES.includes(stored as ContrastMode) ? (stored as ContrastMode) : 'system';
}

/** Records the stance in the pre-paint mirror; storage failure is not fatal. */
export function writeContrastMode(storage: Storage, mode: ContrastMode): void {
  try {
    storage.setItem(CONTRAST_KEY, mode);
  } catch {
    /* storage unavailable: the engine document still carries the value */
  }
}

/**
 * The one resolution rule, engine-side mirror included: an explicit answer wins,
 * otherwise the system preference *is* the value. `prefersMore` is a parameter so
 * the rule is testable without matchMedia. Kept byte-for-byte equivalent to
 * `ContrastMode::is_high` in settings.rs — the engine cannot read a media query
 * (the OS preference lives in the webview), so both sides resolve it and these two
 * witnesses keep each other honest.
 */
export function resolveContrast(mode: ContrastMode, prefersMore: boolean): boolean {
  if (mode === 'high') return true;
  if (mode === 'standard') return false;
  return prefersMore;
}

/**
 * Writes `data-contrast="high"` on the document root — the token-override
 * selector `:root[data-contrast='high']` in tokens.css hangs off this — or
 * removes the attribute when off. Removal (not `="normal"`) keeps the default
 * cascade untouched rather than inventing a second documented state.
 */
export function applyHighContrastAttr(root: HTMLElement, on: boolean): void {
  if (on) root.dataset.contrast = 'high';
  else delete root.dataset.contrast;
}

/**
 * Pre-paint bootstrap shared by `main.tsx` (first frame, before the engine
 * document can have loaded) and the unit tests. Without it the first frame would
 * paint non-high-contrast for one tick on a `prefers-contrast: more` machine —
 * the same flash `data-theme` already guards against in `main.tsx`, and the reason
 * this key exists at all.
 *
 * The mirror is the only source here: the engine has not answered yet, so there is
 * nothing to resolve against, and `readContrastMode`'s fallback (an absent or
 * unusable cache reading as `system`) plus `prefers-contrast` gives the same answer
 * the engine will give once `settingsLoad` arrives.
 */
export function bootstrapHighContrast(): void {
  if (typeof window === 'undefined' || typeof document === 'undefined') return;
  const mode = readContrastMode(window.localStorage);
  let prefers = false;
  try {
    prefers = window.matchMedia('(prefers-contrast: more)').matches;
  } catch {
    /* matchMedia unavailable */
  }
  applyHighContrastAttr(document.documentElement, resolveContrast(mode, prefers));
}
