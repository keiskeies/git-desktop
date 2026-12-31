/**
 * High-contrast palette gate (O6, DESIGN.md 4.8 / 2064): the ratios that
 * `tokens.css` claims in its inline `[before -> after]` annotations are
 * re-measured here from the stylesheet itself, so a palette edit cannot keep
 * the prose and lose the compliance.
 *
 * Why this file exists separately from `contrast.test.ts`: that file pins the
 * WCAG *math*, the resolution contract and a handful of representative pairs
 * written as hex literals. Literals cannot notice that `--ag-border` was edited
 * to #888 — this file reads the cascade off disk, so it does.
 *
 * Nothing here is a magic number without a source:
 * - the two floors are the rules stated in tokens.css's own header — R1 (text)
 *   targets WCAG 2.1 SC 1.4.6's 7:1, R2 (non-text UI) takes SC 1.4.11's 3.0 and
 *   strengthens it to 4.5;
 * - the faces each token is measured on are the faces its declaration comment
 *   lists (`panel/chrome/…` or the `--ag-titlebar-bg` gradient stops);
 * - the expected ratios are the brackets in those same comments, so editing a
 *   colour without re-measuring, or editing a claim without re-designing, both
 *   fail. Rows without a bracket are the ones whose value is a *review* rather
 *   than a restyle (focus ring, the dot role of a status colour, inherited
 *   graph lanes); they carry the floor and no claim, which the guards below
 *   check in the other direction too.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { contrastRatio, blendSrgb, dichromatAddDelSeparation, WCAG_NON_TEXT } from '../lib/contrast';

const CSS_PATH = path.resolve(import.meta.dirname, '../theme/tokens.css');
const CSS = fs.readFileSync(CSS_PATH, 'utf8');
const STYLES_DIR = path.resolve(import.meta.dirname, '../styles');

type Theme = 'light' | 'dark';

/** One `--token: value;` line plus the `/* … *\/` note that documents it. */
type Decl = { value: string; comment: string };

function parseBlocks(text: string): { sel: string; decls: Map<string, Decl> }[] {
  const out: { sel: string; decls: Map<string, Decl> }[] = [];
  // Comments are consumed inside the loop instead of being stripped up front:
  // the annotation is the evidence for the value on the same line.
  const re = /([^{}\/]+)\{([^{}]*)\}/g;
  for (const block of text.matchAll(re)) {
    const decls = new Map<string, Decl>();
    const lineRe = /(--[\w-]+)\s*:\s*([^;]+);((?:\s*\/\*[\s\S]*?\*\/)?)/g;
    for (const line of block[2].matchAll(lineRe)) {
      decls.set(line[1], {
        value: line[2].trim(),
        comment: (line[3].match(/\/\*([\s\S]*?)\*\//) ?? ['', ''])[1].trim(),
      });
    }
    out.push({ sel: block[1].trim(), decls });
  }
  return out;
}

const BLOCKS = parseBlocks(CSS);
const HC_SEL = (theme: Theme) => `[data-contrast='high'][data-theme='${theme}']`;
const STD_SEL = (theme: Theme) => `[data-theme='${theme}']`;

function blockIf(sel: string): Map<string, Decl> | undefined {
  const found = BLOCKS.filter((b) => b.sel === sel);
  assert.ok(found.length <= 1, `tokens.css repeats the selector '${sel}' ${found.length} times`);
  return found[0]?.decls;
}

function block(sel: string): Map<string, Decl> {
  const found = blockIf(sel);
  assert.ok(found, `tokens.css has no '${sel}' block — the gate would silently measure nothing`);
  return found;
}

/**
 * Cascade in the order the browser applies it: `:root` holds the light
 * palette, then the theme block, then the high-contrast block. Light has no
 * theme block of its own (that is what makes it the default), while dark does —
 * skipping the middle layer makes every dark lookup fall back to a light value,
 * the single most misleading way this measurement can be wrong, because the
 * numbers stay plausible.
 */
function rawValue(theme: Theme, token: string, hc: boolean): Decl | undefined {
  const chain = [':root', STD_SEL(theme), ...(hc ? [HC_SEL(theme)] : [])];
  let found: Decl | undefined;
  for (const sel of chain) {
    const d = blockIf(sel)?.get(token);
    if (d) found = d;
  }
  return found;
}

/** Resolve to a hex, following `var()` aliases (tokens.css aliases lanes). */
function color(theme: Theme, token: string, hc: boolean, depth = 0): string {
  const decl = rawValue(theme, token, hc);
  assert.ok(decl, `tokens.css has no ${token}`);
  const hex = decl.value.match(/#[0-9a-f]{6}/i);
  if (hex) return hex[0].toLowerCase();
  const alias = decl.value.match(/^var\((--[\w-]+)\)$/);
  assert.ok(alias && depth < 5, `${token} is not a resolvable colour: '${decl.value}'`);
  return color(theme, alias[1], hc, depth + 1);
}

/** The titlebar is a gradient; every stop is a real background under text. */
function gradientStops(theme: Theme): string[] {
  const decl = rawValue(theme, '--ag-titlebar-bg', false);
  assert.ok(decl, 'tokens.css has no --ag-titlebar-bg');
  const stops = [...decl.value.matchAll(/#[0-9a-f]{6}/gi)].map((m) => m[0].toLowerCase());
  assert.ok(stops.length >= 2, `--ag-titlebar-bg should be a gradient, got ${decl.value}`);
  return stops;
}

/**
 * The translucent row washes resolved to the pixel they actually paint.
 *
 * `--ag-selected-bg` / `--ag-scope-bg` / `--ag-active-bg` are `color-mix(in srgb,
 * var(--ag-accent) N%, transparent)`, so `color()` cannot read them (it resolves
 * hex and plain
 * `var()` aliases only) — and a selected row IS a background under text:
 * `.ag-branch-row.is-head` paints `--ag-selected-bg` under `.ag-ahead`, and
 * `.ag-change-row.is-selected` does the same under the `A` badge. Parsing the
 * declaration here (rather than hard-coding a blended hex) keeps the measurement
 * tied to the paint: change the mix percent or the accent and the faces move.
 *
 * The wash is measured over `--ag-panel-bg` because that is the surface the
 * wash-bearing text sits on: the commit panel's change tree, the branch tree, and
 * — since D230 coloured the detail pane's file names — the commit-details tree,
 * whose open row paints `--ag-scope-bg` under the name and whose hovered/active
 * row paints over the panel. The Log column's own wash stays out of scope for a
 * different reason than before: it is still the case that no Log-column text
 * paints a status hue, but the pair that used to make that sentence true was
 * added-green, and added text now also paints in the detail tree, so the claim is
 * about Log specifically and not about `is-added` matching nothing anywhere.
 *
 * The row's third wash, `--ag-hover-bg`, is deliberately NOT a face. It was
 * measured (D230): on every token these tables pin, the hover pixel sits between
 * the panel and the selected wash in luminance, so it never becomes the worst
 * face — light hover #eff1f4 / selected #ebe5fa, dark hover #292a2f / pill
 * #32353b. A face that cannot bind is a face that cannot fail, and this file will
 * not carry one; if a future palette move makes hover the worst surface, the
 * worst-face number on these rows moves and the pin fails, which is the alarm.
 *
 * `--ag-active-bg` (D244) joins the loop for the same reason the selected wash
 * is here: the keyboard-highlighted non-selected row is a real background under
 * text. It is deliberately weaker than the selected wash (10% light / 12% the
 * other three, never stacked on it), so including it must not move any worst-face
 * number — the pins below prove that.
 */
function washFaces(theme: Theme, hc: boolean): string[] {
  const base = color(theme, '--ag-panel-bg', hc);
  const out: string[] = [];
  for (const token of ['--ag-selected-bg', '--ag-scope-bg', '--ag-active-bg']) {
    const decl = rawValue(theme, token, hc);
    if (!decl) continue;
    const m = /color-mix\(in srgb,\s*var\((--[\w-]+)\)\s+(\d+(?:\.\d+)?)%,\s*transparent\)/.exec(decl.value);
    if (!m) continue;
    out.push(blendSrgb(color(theme, m[1], hc), base, Number(m[2]) / 100));
  }
  return out;
}


/**
 * Every stylesheet under `src/styles/`, comments stripped.
 *
 * Stripped rather than raw because the tint percentages below are a *paint*
 * inventory: `diff-conflict.css` discusses `border-bottom: 1px solid
 * var(--ag-status-conflict)` in prose, and a reader that scanned raw text would
 * happily turn that sentence into a background face. Scanning all of them rather
 * than a named list means a banner added in a new file is measured the day it
 * lands.
 */
const STYLES = fs
  .readdirSync(STYLES_DIR, { withFileTypes: true })
  .filter((e) => e.isFile() && e.name.endsWith('.css'))
  .map((e) => fs.readFileSync(path.join(STYLES_DIR, e.name), 'utf8'))
  .join('\n')
  .replace(/\/\*[\s\S]*?\*\//g, '');

/** A conflict-tinted *background*, at whatever percentage the rule paints it. */
const AMBER_TINT_RE = /background:\s*color-mix\(in srgb,\s*var\(--ag-status-conflict\)\s+(\d+(?:\.\d+)?)%,\s*(?:var\(--ag-panel-bg\)|transparent)\)/g;

/**
 * The amber banner tints, resolved to the pixels they paint.
 *
 * Conflict is the one status hue that paints its own background: the banner rows
 * set `background: color-mix(in srgb, var(--ag-status-conflict) N%, …)`, so amber
 * words sit on an amber field and that field is a face the way a panel is. The
 * percentages are read off the stylesheets rather than hard-coded — 10/12/16/18
 * today across app.css, diff-conflict.css and diff-threeway.css — so adding a
 * paler or stronger banner adds a face automatically, which is what kept the old
 * hand-mixed amber from being judged on the surface it actually appeared on.
 *
 * The tint is mixed over `--ag-panel-bg` because every rule that paints one sits
 * on a panel surface: the banners (`.ag-conflicts-*`, `.ag-3p-*`,
 * `diff-conflict.css`'s rows) are panel/diff/three-way-modal content, and the two
 * banners that could sit higher in the shell — `SettingsDocumentBanner` and
 * `TrustBanner`, siblings of `.ag-main-row` in App.tsx rather than children of
 * `.ag-header` — are panel-backed too, so no amber tint is painted on a gradient
 * stop or on the statusbar chrome. A `.ag-header` descendant never uses the
 * conflict hue at all: the tab strip's own marks are `--ag-status-modified` (the
 * draft dot) and `--ag-text-secondary` (invalid/loading), with `--ag-status-watch`
 * for the parked badge, which is why the header stops are still measured — through
 * `gradient`, for the watch/suspended badge — while the tint is not.
 */
function amberTintFaces(theme: Theme, hc: boolean): string[] {
  const base = color(theme, '--ag-panel-bg', hc);
  const seed = color(theme, '--ag-status-conflict', hc);
  return amberTintPercents().map((pct) => blendSrgb(seed, base, pct / 100));
}

/** Every `background: color-mix(… var(--ag-status-conflict) N% …)` in styles/. */
function amberTintPercents(): number[] {
  const out = new Set<number>();
  for (const m of STYLES.matchAll(AMBER_TINT_RE)) {
    const pct = Number(m[1]);
    assert.ok(Number.isFinite(pct), `unparsable amber tint percentage: '${m[0]}'`);
    out.add(pct);
  }
  assert.ok(out.size > 0, 'no amber tint backgrounds found in styles/ — the face would measure nothing');
  return [...out].sort((a, b) => a - b);
}

const SURFACE_TOKEN: Record<string, string> = {
  panel: '--ag-panel-bg',
  app: '--ag-app-bg',
  chrome: '--ag-chrome-bg',
  elevated: '--ag-elevated-bg',
  pill: '--ag-pill-bg',
  log: '--ag-log-bg',
  tabPill: '--ag-tab-active-bg',
  addTint: '--ag-diff-add-bg',
  delTint: '--ag-diff-del-bg',
  gradient: '--ag-titlebar-bg',
};

/**
 * A face is a named surface, `gradient` for the titlebar's stops, `wash` for the
 * translucent row washes, or `amberTint` for the conflict banners' own field. Only
 * flat surfaces: the ref labels used to sit on a 14% tint of their own hue, and this
 * gate used to read that alpha out of `styles/app.css` — the labels are plain
 * text now (D171), so a tint face would measure a paint that no longer exists.
 * (The amber tint is different in kind: it is still painted, and read off the
 * stylesheet rather than asserted — see `amberTintFaces`.)
 */
type Face = string;

function backgrounds(theme: Theme, hc: boolean, faces: Face[]): string[] {
  const out: string[] = [];
  for (const face of faces) {
    if (face === 'gradient') out.push(...gradientStops(theme));
    else if (face === 'wash') out.push(...washFaces(theme, hc));
    else if (face === 'amberTint') out.push(...amberTintFaces(theme, hc));
    else out.push(color(theme, SURFACE_TOKEN[face], hc));
  }
  return out;
}

/**
 * The `[before -> after]` pair a declaration carries, if it carries one. An
 * alias token inherits its claim from the token it points at (light
 * `--ag-ref-remote` is `var(--ag-graph-lane-4)`), because the colour being
 * measured is the alias target's and that is where its measurement is written.
 */
function claim(theme: Theme, token: string, depth = 0): { before: number; after: number } | null {
  const decl = blockIf(HC_SEL(theme))?.get(token) ?? blockIf(STD_SEL(theme))?.get(token);
  if (!decl) return null;
  const m = /([\d.]+)\s*->\s*([\d.]+)/.exec(decl.comment);
  if (m) return { before: Number(m[1]), after: Number(m[2]) };
  const alias = decl.value.match(/^var\((--[\w-]+)\)$/);
  return alias && depth < 3 ? claim(theme, alias[1], depth + 1) : null;
}

/**
 * R1 — text. `claim` is the number in the declaration's comment; `null` means
 * the row is a review (no restyle claimed) and only the floor applies.
 */
const R1: Record<Theme, [string, Face[], number | null][]> = {
  light: [
    ['--ag-chrome-text', ['chrome', 'gradient'], 7.1],
    ['--ag-text-secondary', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint'], 7.05],
    ['--ag-text-ignored', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint'], 7.04],
    ['--ag-accent', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint'], 7.1],
    // The seed is no longer a text colour (D189): every `color:` consumer routes to
    // --ag-status-added-text, so it is reviewed under R2 with its non-text faces.
    ['--ag-status-added-text', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint', 'wash'], 7.03],
    // `wash` joined this row in D230: the commit-details pane paints the modified
    // hue on a file name, and that row is scope-washed while its diff is the open
    // tab. The old value held 7.10 on the flat faces but only 6.12 on the wash, so
    // the HC value re-solved one step darker (#5436a6 -> #4a3093) — hue held.
    ['--ag-status-modified', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint', 'wash'], 7.03],
    ['--ag-status-deleted', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint'], 7.04],
    // Same split as `added` above (D190): the seed's remaining jobs are strokes and
    // fields, so it is an R2 row, and its text job — including `--ag-ref-tag` and
    // `--ag-status-watch`, which alias this token — is reviewed here. The amber
    // tints are faces for the ink too: the conflict banners paint their own field,
    // so amber words sit on amber.
    ['--ag-status-conflict-text', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint', 'wash', 'amberTint'], 7.03],
    ['--ag-ref-chip', ['panel', 'log'], 8.84],
    // Light solves the remote-ref role with a token of its own: the lane hue is
    // 4.44 on the log surface (under AA), so `--ag-ref-remote` steps one darker
    // and the HC block overrides it directly instead of via the lane alias.
    ['--ag-ref-remote', ['panel', 'log'], 8.93],
  ],
  dark: [
    ['--ag-chrome-text', ['chrome', 'elevated', 'panel', 'gradient'], 7.05],
    ['--ag-text-secondary', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint'], 7.04],
    ['--ag-text-ignored', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint'], 7.04],
    ['--ag-accent', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint'], 7.06],
    // The seed is a fill/dot colour in this mode too (D189); its text job is the
    // role token, which is an alias here because the seed already clears 7.0.
    ['--ag-status-added-text', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint', 'wash'], 7.02],
    // Same D230 move as the light row: with the detail pane's scope/selection wash
    // in the face set the old #c8bbff measured 6.00, so the HC value lifted one
    // step (#c8bbff -> #d7cdff) to land back on 7.03, on the wash.
    ['--ag-status-modified', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'addTint', 'delTint', 'wash'], 7.03],
    ['--ag-status-deleted', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'addTint', 'delTint'], 7.05],
    // See the light block. The dark ink role is an alias of the seed — that seed
    // already clears 7.0 on every ink face, including the gradient's first stop,
    // which is where the row binds in this mode — so the split costs dark mode
    // nothing but the name.
    ['--ag-status-conflict-text', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint', 'wash', 'amberTint'], 7.03],
    ['--ag-ref-chip', ['panel', 'log'], 9.82],
    ['--ag-ref-remote', ['panel', 'log'], 9.71],
  ],
};

/** R2 — borders, bands, scrollbars, graph lanes, focus rings, dot roles. */
const R2: Record<Theme, [string, Face[], number | null][]> = {
  light: [
    ['--ag-border', ['panel', 'app', 'chrome', 'pill', 'gradient'], 4.7],
    ['--ag-divider', ['panel', 'app', 'chrome', 'pill', 'log'], 4.61],
    ['--ag-log-border', ['log', 'panel', 'chrome'], 4.61],
    ['--ag-tab-active-border', ['tabPill'], 4.63],
    ['--ag-diff-add-band', ['addTint', 'panel'], 4.62],
    ['--ag-diff-del-band', ['delTint', 'panel'], 4.54],
    ['--ag-scrollbar-thumb', ['panel', 'app', 'chrome', 'log'], 4.61],
    ['--ag-scrollbar-thumb-hover', ['panel', 'app', 'chrome', 'log'], 7.21],
    ['--ag-graph-lane-1', ['log'], 4.57],
    ['--ag-graph-lane-2', ['log'], 4.58],
    ['--ag-graph-lane-3', ['log'], 4.56],
    ['--ag-graph-lane-4', ['log'], null],
    ['--ag-graph-lane-5', ['log'], 4.62],
    ['--ag-focus-ring', ['chrome', 'panel'], null],
    // The added seed's remaining jobs are all strokes and fills: the clean status
    // dot, the change-block spine/edge, the current-branch inset stripe, the patch
    // preview's left border. No del-tint face: nothing added-coloured is painted
    // on a deleted line.
    ['--ag-status-added', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint'], 7.02],
    // The conflict seed's remaining jobs, same reasoning: the banner borders — solid
    // 1px rules here and in diff-conflict.css, since D191 replaced the `color-mix`
    // 55% hairline — the dirty status dot, the LFS inset stripe, and the tint fields
    // themselves. `amberTint` is the binding face here — the seed painted on a field
    // of its own hue — and in this mode it still clears the floor, unlike standard
    // mode, where the same field measured 2.60 until D191 moved the seed (3.61 now,
    // held by STD_FIELD_REGISTER below).
    ['--ag-status-conflict', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'amberTint'], 6.3],
  ],
  dark: [
    ['--ag-border', ['panel', 'chrome', 'elevated', 'pill', 'log', 'gradient'], 4.54],
    ['--ag-divider', ['panel', 'chrome', 'elevated'], 4.59],
    ['--ag-log-border', ['log', 'panel', 'chrome'], 4.51],
    ['--ag-tab-active-border', ['tabPill'], 4.56],
    ['--ag-diff-add-band', ['addTint', 'panel'], 4.55],
    ['--ag-diff-del-band', ['delTint', 'panel'], 4.59],
    ['--ag-scrollbar-thumb', ['panel', 'chrome', 'elevated', 'log'], 4.57],
    ['--ag-scrollbar-thumb-hover', ['panel', 'chrome', 'elevated', 'log'], 6.09],
    ['--ag-graph-lane-1', ['log'], null],
    ['--ag-graph-lane-2', ['log'], null],
    ['--ag-graph-lane-3', ['log'], null],
    ['--ag-graph-lane-4', ['log'], null],
    ['--ag-graph-lane-5', ['log'], null],
    ['--ag-focus-ring', ['pill', 'chrome', 'panel'], null],
    // The draft/worktree dot is a colour dot, not text: on the titlebar
    // gradient the same value is reviewed at the R2 floor instead.
    ['--ag-status-modified', ['gradient'], null],
    // Added seed, non-text jobs — see the light block. The titlebar's first stop
    // is the binding face in this mode as well.
    ['--ag-status-added', ['panel', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint'], 7.02],
    // Conflict seed, non-text jobs — see the light block. The gradient's first stop
    // binds here as it does for `added`; the amber tints, painted on the dark panel,
    // stay well clear, which is why this mode needs no field-mode remedy.
    ['--ag-status-conflict', ['panel', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'amberTint'], 5.87],
  ],
};

const FLOORS = { R1: 7.0, R2: 4.5 };

function worstOn(theme: Theme, token: string, hc: boolean, faces: Face[]): number {
  const fg = color(theme, token, hc);
  return Math.min(...backgrounds(theme, hc, faces).map((bg) => contrastRatio(fg, bg)));
}

for (const theme of ['light', 'dark'] as Theme[]) {
  test(`R1: HC text keeps 7:1 on every face its declaration claims (${theme})`, () => {
    for (const [token, faces, expected] of R1[theme]) {
      const measured = worstOn(theme, token, true, faces);
      const where = `${theme} ${color(theme, token, true)} on ${faces.join('/')}`;
      assert.ok(
        measured >= FLOORS.R1 - 1e-9,
        `${where}: worst ratio ${measured.toFixed(2)} is below the R1 floor 7.0 (SC 1.4.6)`,
      );
      const claimed = claim(theme, token)?.after ?? null;
      if (expected !== null) {
        assert.ok(
          Math.abs(measured - expected) < 0.005,
          `${where}: table pins ${expected} but the stylesheet now measures ${measured.toFixed(2)}`,
        );
      }
      if (claimed !== null && expected !== null) {
        assert.ok(
          Math.abs(claimed - expected) < 0.005,
          `${where}: tokens.css comment claims ${claimed} but the gate table pins ${expected}`,
        );
      }
    }
  });

  test(`R2: HC non-text UI keeps the strengthened 4.5 floor (${theme})`, () => {
    for (const [token, faces, expected] of R2[theme]) {
      const measured = worstOn(theme, token, true, faces);
      const where = `${theme} ${color(theme, token, true)} on ${faces.join('/')}`;
      assert.ok(
        measured >= FLOORS.R2 - 1e-9,
        `${where}: worst ratio ${measured.toFixed(2)} is below the R2 floor 4.5 (SC 1.4.11 strengthened)`,
      );
      const claimed = claim(theme, token)?.after ?? null;
      if (expected !== null) {
        assert.ok(
          Math.abs(measured - expected) < 0.005,
          `${where}: table pins ${expected} but the stylesheet now measures ${measured.toFixed(2)}`,
        );
      }
      if (claimed !== null && expected !== null) {
        assert.ok(
          Math.abs(claimed - expected) < 0.005,
          `${where}: tokens.css comment claims ${claimed} but the gate table pins ${expected}`,
        );
      }
    }
  });

  test(`high contrast never paints a lower-contrast pair than standard (${theme})`, () => {
    // The point of the mode is that every reviewed pair improves. A row that
    // drops means either the HC value or a shared surface was edited against
    // the mode's purpose — the ratio may still pass its floor and be wrong.
    for (const [rule, table] of [['R1', R1[theme]], ['R2', R2[theme]]] as const) {
      for (const [token, faces] of table) {
        const hc = worstOn(theme, token, true, faces);
        const std = worstOn(theme, token, false, faces);
        assert.ok(
          hc >= std - 1e-9,
          `${rule} ${theme} ${token}: HC measures ${hc.toFixed(2)} where standard measures ${std.toFixed(2)}`,
        );
      }
    }
  });
}

test('word-highlight tokens keep the primary text they are painted under', () => {
  // Compromise 2 in tokens.css: R1 constrains the *text on the highlight*, not
  // the highlight against the panel. `--ag-text-primary` is deliberately not
  // overridden in either HC block, so the pair is checked with that value.
  for (const theme of ['light', 'dark'] as Theme[]) {
    const highlight = color(theme, '--ag-word-highlight', true);
    const ink = color(theme, '--ag-text-primary', true);
    // The exclusion itself: primary text is AAA already, so the HC blocks leave
    // it alone and the pair rides on the highlight value.
    assert.equal(
      rawValue(theme, '--ag-text-primary', true)?.value,
      rawValue(theme, '--ag-text-primary', false)?.value,
      `${theme}: --ag-text-primary is overridden in the HC block, which breaks this pair's premise`,
    );
    const ratio = contrastRatio(ink, highlight);
    assert.ok(
      ratio >= FLOORS.R1 - 1e-9,
      `${theme} ${ink} on word highlight ${highlight}: ${ratio.toFixed(2)} below the R1 floor 7.0`,
    );
    const claimed = /(\d\.\d{2})\s*$/.exec(block(HC_SEL(theme)).get('--ag-word-highlight')!.comment);
    if (claimed) {
      assert.ok(
        Math.abs(Number(claimed[1]) - ratio) < 0.005,
        `${theme}: comment claims ${claimed[1]} on the highlight, measured ${ratio.toFixed(2)}`,
      );
    }
  }
});

test('disabled labels keep AA on the surfaces that host them', () => {
  // antdTheme.ts maps AntD's colorTextDisabled onto the HC secondary token
  // instead of inventing a fourth grey; that decision has to carry the AA load
  // on the chrome bar and the pill, which is where disabled labels appear.
  for (const theme of ['light', 'dark'] as Theme[]) {
    const ink = color(theme, '--ag-text-secondary', true);
    for (const face of ['chrome', 'panel', 'pill']) {
      const ratio = contrastRatio(ink, color(theme, SURFACE_TOKEN[face], true));
      assert.ok(ratio >= 4.5, `${theme} disabled label ${ink} on ${face}: ${ratio.toFixed(2)} below AA 4.5`);
    }
  }
});

/**
 * Standard mode's own text floor. R1/R2 above walk the HIGH-CONTRAST values only
 * (`worstOn(…, true, …)`), which is how a status colour could sit at 4.22 as text
 * on the titlebar's blue stop in the mode everyone actually uses while every gate
 * stayed green (D189). WCAG 1.4.3 asks 4.5:1 of standard-mode text, so this is the
 * same SC one notch down, not a new opinion.
 *
 * `STD_AA` pins the roles that clear it, in the mode's own faces — the flat
 * surfaces, the titlebar's gradient stops and `wash`, the translucent row
 * washes resolved to the pixel they paint (a selected change row or HEAD branch
 * row is a real background under these words). A pinned role that drifts fails:
 * that is the point, since the drift that started this was invisible for exactly
 * as long as nothing measured the mode.
 *
 * `STD_SHORTFALL` is the honest remainder. These roles are still below 4.5 in
 * standard mode — known, measured, and deferred to the palette pass that
 * redesigns the hue (the amber cannot hold 4.5 on a violet wash at any useful
 * saturation, so it is a colour decision, not a tweak). The register is
 * shrink-only: a recorded number may fall as the palette improves, and a role may
 * leave the list, but a role entering it or dropping further fails. That keeps
 * the deferral visible and auditable instead of either pretending the numbers are
 * fine or blocking unrelated work on a redesign that has not happened yet.
 */
const STD_AA: Record<Theme, [string, Face[], number][]> = {
  light: [
    ['--ag-status-added-text', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint', 'wash'], 5.04],
    // Left STD_SHORTFALL in D190: the conflict ink role holds AA on every face an
    // amber word can reach, the selection wash and the amber fields included. The
    // seed that used to sit here as text is now an R2 row — see the split above.
    // Re-solved in D191 with the seed it scales from: #8a6100 -> #905b05, and the
    // binding face moved from the selection wash (4.65) to the 18% amber tint (4.53).
    ['--ag-status-conflict-text', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint', 'wash', 'amberTint'], 4.53],
    // Entered STD_AA in D230 with the detail pane's file names: the modified hue
    // became text in standard mode too, on the same faces its HC row reviews. The
    // value itself did not move — #7048d8 already clears AA everywhere; what moved
    // is that something now paints it on the selection wash, which is the binding
    // face here. It sits in this table rather than STD_SHORTFALL precisely because
    // it passes, so a future darkening of the accent cannot quietly take it below 4.5.
    ['--ag-status-modified', ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint', 'wash'], 4.75],
  ],
  dark: [
    ['--ag-status-added-text', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint', 'wash'], 5.11],
    // The alias. Pinned anyway, because an alias is a decision that can be broken
    // by re-pointing it at a weaker value.
    ['--ag-status-conflict-text', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint', 'wash', 'amberTint'], 4.73],
    // D230, as in light: the modified hue is now standard-mode text on the faces its
    // HC row reviews. No `gradient` face, for the same reason that row has none —
    // in this mode the value's titlebar job is the draft dot, a fill reviewed under
    // R2. Binding face is `--ag-pill-bg` (5.54), not the wash.
    ['--ag-status-modified', ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'addTint', 'delTint', 'wash'], 5.54],
  ],
};

const STD_SHORTFALL: Record<Theme, [string, number][]> = {
  light: [
    // The wash is the binding face for the whole family: #ebe5fa is 14% of the
    // violet accent over the panel, and the mid-tone status colours were picked
    // for white panels (GitHub's palette), not for a violet header.
    ['--ag-text-secondary', 4.36],
    ['--ag-text-ignored', 4.43],
    ['--ag-status-deleted', 4.37],
    // `--ag-status-conflict` left this list in D190 — not because the amber got
    // better, but because it is no longer a text colour. Its text job moved to
    // --ag-status-conflict-text (pinned in STD_AA above); what remains of the seed
    // is a field, and a field answers SC 1.4.11 rather than 1.4.3, so it is
    // registered in STD_FIELD_REGISTER below. The number that made this row
    // notorious (2.56) is unchanged — it just lives under the right rule now.
  ],
  dark: [
    // `--ag-accent` is a text colour here: app.css:1830 paints it on
    // `.ag-diff-gutter-head-eol-right`. Same seed, 4.75 in light — the violet is
    // simply too dark against the dark violet header.
    ['--ag-accent', 2.42],
    ['--ag-text-secondary', 3.82],
    ['--ag-text-ignored', 3.82],
    // Registered as 3.44 by D189, which is this colour's ratio on `pill` — the
    // number was taken from the HC block's own face list, which has no titlebar
    // stop, while this register's face set does. On `gradient`'s first stop
    // (#473a63) the red measures 2.86: further below AA than the list admitted, and
    // invisible for exactly as long as the assertion below only failed on
    // improvement. The token's own `[3.44 -> 7.05]` HC annotation is unaffected —
    // that bracket describes the high-contrast measurement on its own face set.
    ['--ag-status-deleted', 2.86],
  ],
};

const STD_SHORTFALL_FACES: Record<Theme, Face[]> = {
  light: ['panel', 'app', 'chrome', 'log', 'pill', 'gradient', 'addTint', 'delTint', 'wash'],
  dark: ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'gradient', 'addTint', 'delTint', 'wash'],
};

/**
 * Standard mode's NON-TEXT register (D190). SC 1.4.11's own 3.0, not the 4.5 this
 * file strengthens it to for high contrast, and not the 4.5 of `STD_SHORTFALL`,
 * which is about words.
 *
 * A field role is a different pair from a text role and answers a different
 * criterion, so it gets its own register rather than a row in the text one — the
 * same split `tokens.css` makes between `--ag-status-conflict` and
 * `--ag-status-conflict-text`. The amber is the reason it exists: once its words
 * moved to an ink role, what was left of the seed was a dot, some borders and four
 * tinted banner fields, and nobody had ever measured those as their own pairs.
 *
 * A `class` is one kind of boundary, and every pair inside it is a rule the
 * stylesheets actually paint — nothing here is a hypothetical face, because a
 * register that measures a surface no rule paints on manufactures a failure (the
 * `gradient` faces are deliberately absent: no amber mark is painted on the header,
 * whose subtree uses `--ag-status-modified`, `--ag-text-secondary` and the watch
 * ink, so an amber-on-gradient ratio would be fiction):
 *   `mark`      the seed as a mark over the ground under it — the dirty status dot
 *               on the chrome bar, the banner's own 1px border, the solid 1px borders
 *               in `diff-conflict.css` over their own tint, the inset LFS stripe;
 *   `edge`      a tinted banner field against the panel beside it.
 * `shortfall` rows fail SC 1.4.11 — since D191 the amber has none, and the verdict
 * stays available because a regression has to arrive as a row, not as a deleted
 * assertion; `exempt` rows are SC 1.4.11's own exception — a tinted *region* whose
 * meaning is stated in words (every `background: color-mix(… conflict …)` rule in
 * the app is a banner that says what it is: `.ag-conflicts-title`, the trust and
 * settings banner sentences, `.ag-batch-seal` under `role="note"`), so the field is
 * decoration around text, not the information. That exemption is the honest reading
 * of the criterion, not a loophole: the same colour as a *dot* (`mark`) gets no
 * exemption, which is why the dot sat at 2.60 as a registered shortfall while the
 * field around it stayed exempt — and why D191 fixed the dot by moving the seed
 * rather than by re-classifying it.
 *
 * Rows are pinned to the exact measured number, like the R1/R2 and STD_AA tables.
 * Any movement — better or worse — fails and forces the row to be re-adjudicated,
 * which is the only way an exemption stays a claim someone checked rather than a
 * comment nobody re-read.
 */
const STD_FIELD_REGISTER: Record<Theme, [Face, boolean, number, 'shortfall' | 'exempt' | 'pass'][]> = {
  light: [
    // D191 closed every non-exempt light row at once. Two levers, both measured in
    // `.tmp/amber-hue-solve3.mjs` / `.tmp/amber-post.mjs` against `src/lib/contrast.ts`:
    // the seed moved to the reference client's own `colors.yellow-80` #a56906, and the
    // banner border stopped blending toward the panel it has to stand out from
    // (55% → solid). The old `hairline` class is not a row any more because it is not
    // a separate measurement — a solid border IS the seed on the panel, which is the
    // `mark` class's `panel` face (4.54), so the binding mark is the 18% tint at 3.61.
    // No lighter amber clears it: `mark` is worst on the seed's own tint, and IDEA's
    // own `yellow-90` #c28013 — 1.4 luminance points from the old seed — only reaches
    // 2.71 there, so 2.60 was never a rounding error to be nudged past.
    ['mark', false, 3.61, 'pass'],
    // High contrast was never the mark's problem (6.30, pinned by R2 above) and D191's
    // solid border lifted this mode's border from 2.77 to 8.47, so nothing is held
    // open here either.
    ['edge', false, 1.13, 'exempt'],
    ['edge', true, 1.17, 'exempt'],
  ],
  dark: [
    // Every mark clears 3.0 in this mode — a mid-amber against a dark panel is a
    // different problem from a mid-amber against white — so these rows hold nothing
    // open. They are pinned anyway: a face set nobody measures is how the light amber
    // got to 2.60 in the first place. (The HC marks, 6.68, are pinned by R2.)
    // The border is not measured separately since D191: the banner's is solid, so it
    // is inside the `mark` set's `panel` face — 8.07 standard and 10.00 high contrast,
    // against the 3.30 and 3.89 the old 55% blend managed. Both seeds are unchanged
    // in this mode; only the shared border percent moved, and it moved upward.
    ['mark', false, 5.69, 'pass'],
    ['edge', false, 1.19, 'exempt'],
    ['edge', true, 1.22, 'exempt'],
  ],
};

/** Every ratio in one boundary class, worst last. */
function fieldPairs(theme: Theme, hc: boolean, cls: Face): number[] {
  const seed = color(theme, '--ag-status-conflict', hc);
  const panel = color(theme, '--ag-panel-bg', hc);
  if (cls === 'mark') {
    return backgrounds(theme, hc, ['panel', 'app', 'chrome', 'elevated', 'pill', 'log', 'amberTint']).map(
      (bg) => contrastRatio(seed, bg),
    );
  }
  // No `hairline` class since D191: the only blended amber border in the app became a
  // solid one, so a border is the seed over the panel and belongs to `mark`. Keeping a
  // class whose rule no longer exists would mean the register measures a face nothing
  // paints — the failure mode its own header warns about.
  if (cls === 'edge') return amberTintFaces(theme, hc).map((tint) => contrastRatio(tint, panel));
  assert.fail(`unknown field class '${cls}'`);
}

for (const theme of ['light', 'dark'] as Theme[]) {
  test(`standard-mode non-text field pairs are registered and pinned (${theme})`, () => {
    for (const [cls, hc, recorded, verdict] of STD_FIELD_REGISTER[theme]) {
      const measured = Math.min(...fieldPairs(theme, hc, cls));
      const where = `${theme}${hc ? ' HC' : ' standard'} field class '${cls}'`;
      assert.ok(
        Math.abs(measured - recorded) < 0.005,
        `${where}: registers ${recorded} but the stylesheet now measures ${measured.toFixed(2)} — re-measure the class, and if it reached 3.0 delete the row`,
      );
      if (verdict === 'shortfall') {
        assert.ok(
          measured < WCAG_NON_TEXT,
          `${where}: now measures ${measured.toFixed(2)}, clear of SC 1.4.11's 3.0 — delete the row, the shortfall is fixed`,
        );
      }
      if (verdict === 'pass') {
        assert.ok(
          measured >= WCAG_NON_TEXT,
          `${where}: was registered as meeting SC 1.4.11 at ${recorded}, now measures ${measured.toFixed(2)} — it belongs in the shortfall list`,
        );
      }
    }
  });
}

/**
 * The `mark` class measures the seed against `panel`, which is the banner border's
 * ratio only while that border paints the seed itself. It did not: the one
 * `border: 1px solid color-mix(… var(--ag-status-conflict) 55%, transparent)` rule was
 * a far weaker pair against the panel (1.82 in light standard) and carried its own
 * reader, `amberHairlinePercent()`, so the register could not drift from the percent.
 * D191 replaced the blend with a solid border — which is also what the reference client
 * paints — and deleted the class, because a solid border IS the seed on the panel. That
 * deletion is what leaves nothing measuring a re-blend: it would be read as a solid
 * border and pass. So the shape is pinned here, where the claim lives.
 */
test('the conflict banner border paints the seed solid, so mark/panel is its ratio (D191)', () => {
  // Line-anchored, the way the ink check below is: an unanchored property match
  // sweeps up `border-radius: var(--ag-radius)` and reports a blend that is not there.
  const blended = STYLES.split('\n')
    .filter((line) => /^\s*border[-\w]*:\s*[^;]*color-mix\(in srgb,\s*var\(--ag-status-conflict\)/.test(line))
    .map((line) => line.trim());
  assert.deepEqual(
    blended,
    [],
    `an amber border blends toward transparent again (${blended.join(' / ')}); that pair is weaker than the seed over the panel, so the mark class would over-state it — re-add a field class that measures the blend itself`,
  );
  // Rule-scoped, not `STYLES.includes(…)`: `diff-conflict.css` already has two solid
  // amber borders, so a file-wide search stays true even if the banner's own border
  // is re-pointed at another colour and the ratio mark/panel measures is no longer
  // the one the banner paints.
  const banner = /\.ag-tauri-banner\s*\{([^}]*)\}/.exec(STYLES);
  assert.ok(banner, 'no .ag-tauri-banner rule in styles/ — the border this class measures would not exist');
  assert.ok(
    /border:\s*1px solid var\(--ag-status-conflict\)\s*;/.test(banner[1]),
    'the .ag-tauri-banner border is no longer `1px solid var(--ag-status-conflict)` — mark/panel measures the seed, which is only what a solid amber border paints',
  );
});

/**
 * The dichromatic cost of the amber ink step, registered rather than floored.
 *
 * `dichromatAddDelSeparation` measures how far two colours stay apart after red-
 * green simulation. The added/deleted pair above has a floor (1.10) because that
 * pair's separation *is* its meaning. The amber has no such floor and this file will
 * not invent one — but deepening the ink to reach AA did move its distance from both
 * neighbours it shares a change list with, so both are measured off the cascade and
 * pinned exactly, which is what makes the trade a recorded decision:
 *   `added`  the ink against the green of the same list — where the step costs most
 *            (light standard: 1.67 → 1.04 protan, D190's accepted cost);
 *   `deleted` the ink against the red it shares a conflict row with.
 * What makes the trade legitimate is on disk, not in this table: every amber mark
 * also states its meaning in a second channel — `aria-label` + `role="img"` on
 * `.ag-status-badge` (`components/common/Ui.tsx`), the 「冲突」 heading plus a numeral
 * beside `.ag-conflicts-count` (`components/commit/CommitPanel.tsx`), a distinct
 * glyph on `.ag-conflict-icon` / the banner icons, weight 600 on the LFS plan rows —
 * so hue is never the only channel (DESIGN.md 2.12 ③, D52 ③). A future edit that
 * strips one of those channels has to re-justify 1.09 first. That is the point of
 * writing the number down.
 */
const AMBER_SEPARATION: Record<Theme, [boolean, number, number][]> = {
  //         hc     vs added  vs deleted
  light: [
    [false, 1.09, 1.19],
    [true, 1.08, 1.06],
  ],
  dark: [
    [false, 1.03, 1.49],
    [true, 1.06, 1.18],
  ],
};

for (const theme of ['light', 'dark'] as Theme[]) {
  test(`the amber ink's dichromatic distance from its neighbours is recorded (${theme})`, () => {
    for (const [hc, vsAdded, vsDeleted] of AMBER_SEPARATION[theme]) {
      const ink = color(theme, '--ag-status-conflict-text', hc);
      const del = color(theme, '--ag-status-deleted', hc);
      const add = color(theme, '--ag-status-added-text', hc);
      const where = `${theme}${hc ? ' HC' : ' standard'} amber ink ${ink}`;
      for (const [neighbour, recorded, sep] of [
        ['added text', vsAdded, dichromatAddDelSeparation(ink, add)],
        ['deleted', vsDeleted, dichromatAddDelSeparation(ink, del)],
      ] as const) {
        const measured = Math.min(sep.protan, sep.deuteran);
        assert.ok(
          Math.abs(measured - recorded) < 0.005,
          `${where} vs ${neighbour}: registers ${recorded} but the palette now measures ${measured.toFixed(2)} (protan ${sep.protan.toFixed(2)} / deuteran ${sep.deuteran.toFixed(2)}) — re-adjudicate the second channels listed above before changing this number`,
        );
      }
    }
  });
}

/**
 * A standard-mode row's claim, read from the `[x -> y]` bracket on the token's
 * declaration in its OWN mode's block: `:root` for light (which has no theme
 * block) and the theme block for dark — never the HC block, whose bracket
 * describes the HC measurement. `claim()` above deliberately prefers the HC block
 * and is the wrong reader for a standard-mode row.
 */
function stdClaim(theme: Theme, token: string): { before: number; after: number } | null {
  const decl = blockIf(STD_SEL(theme))?.get(token) ?? blockIf(':root')?.get(token);
  const m = decl && /([\d.]+)\s*->\s*([\d.]+)/.exec(decl.comment);
  return m ? { before: Number(m[1]), after: Number(m[2]) } : null;
}

for (const theme of ['light', 'dark'] as Theme[]) {
  test(`standard mode keeps WCAG 1.4.3 on every role the gate pins (${theme})`, () => {
    for (const [token, faces, expected] of STD_AA[theme]) {
      const measured = worstOn(theme, token, false, faces);
      const where = `${theme} standard ${color(theme, token, false)} on ${faces.join('/')}`;
      assert.ok(measured >= 4.5 - 1e-9, `${where}: ${measured.toFixed(2)} is below AA 4.5 (SC 1.4.3)`);
      assert.ok(
        Math.abs(measured - expected) < 0.005,
        `${where}: table pins ${expected} but the stylesheet now measures ${measured.toFixed(2)}`,
      );
      // A standard-mode declaration that brackets its own before -> after is held
      // to that claim, so a hex edit cannot keep the comment's number.
      const bracket = stdClaim(theme, token);
      if (bracket) {
        assert.ok(
          Math.abs(bracket.after - measured) < 0.005,
          `${where}: tokens.css comment claims ${bracket.after} on the worst face, measured ${measured.toFixed(2)}`,
        );
      }
    }
  });

  test(`standard-mode AA shortfalls are recorded and cannot grow (${theme})`, () => {
    for (const [token, recorded] of STD_SHORTFALL[theme]) {
      const measured = worstOn(theme, token, false, STD_SHORTFALL_FACES[theme]);
      const where = `${theme} standard ${color(theme, token, false)} on ${STD_SHORTFALL_FACES[theme].join('/')}`;
      // Checked in this order so the actionable case names itself: a role that
      // reached AA is progress and should move to STD_AA, while anything that only
      // moved the wrong way is a palette regression.
      assert.ok(
        measured < 4.5,
        `${where}: now measures ${measured.toFixed(2)}, clear of AA — delete it from STD_SHORTFALL and pin it in STD_AA`,
      );
      // The direction matters and was wrong when this register was written (D189):
      // `measured <= recorded` reads as "may not exceed the record", which lets a
      // ratio fall as far as it likes and fails only when the palette IMPROVES — the
      // opposite of a shrink-only deficit register. Proven by mutation: lightening
      // `--ag-text-secondary` from #666b75 to #b0b4bc (4.36 → 2.6) left the whole
      // suite green. A recorded number is a floor; the number a human may lower is
      // the row's own value, and only once the measured ratio has risen to meet it.
      assert.ok(
        measured >= recorded - 0.005,
        `${where}: now measures ${measured.toFixed(2)} against the ${recorded} recorded in STD_SHORTFALL — the palette got worse`,
      );
    }
  });
}

test('the added text step keeps the add/delete distinction colour-blind safe', () => {
  // The light block's note on --ag-status-added-text claims the AA step *raises*
  // the pair's worst dichromatic separation rather than trading it away, and that
  // claim was written by a probe, so it is measured here off the cascade: the same
  // role token the stylesheet paints, against the mode's own deleted colour.
  // The floor is not a designed threshold: 1.10 is the worst separation the
  // signed-off palette measures today (dark HC, 1.11), rounded down. What this
  // protects is that no future palette edit pushes any mode's add/delete pair
  // below the state the design already accepted as colour-blind-safe — a state that
  // itself leans on the `+`/`-` row markers rather than hue, per DESIGN.md 4.8 and
  // the JND note in `contrast.test.ts`.
  for (const theme of ['light', 'dark'] as Theme[]) {
    for (const hc of [false, true]) {
      const add = color(theme, '--ag-status-added-text', hc);
      const del = color(theme, '--ag-status-deleted', hc);
      const { protan, deuteran } = dichromatAddDelSeparation(add, del);
      const where = `${theme}${hc ? ' HC' : ' standard'} ${add} vs ${del}`;
      assert.ok(
        Math.min(protan, deuteran) >= 1.10,
        `${where}: worst simulated separation ${Math.min(protan, deuteran).toFixed(2)}:1 falls below 1.10:1, the worst the accepted palette measures`,
      );
    }
  }
  // And the specific claim: in light standard mode the text step separates the pair
  // better than the fill seed would have as text, which is why darkening the text —
  // rather than the seed or the red — was the right lever.
  const add = color('light', '--ag-status-added-text', false);
  const seed = color('light', '--ag-status-added', false);
  const del = color('light', '--ag-status-deleted', false);
  const asText = dichromatAddDelSeparation(add, del);
  const asSeed = dichromatAddDelSeparation(seed, del);
  assert.ok(
    Math.min(asText.protan, asText.deuteran) > Math.min(asSeed.protan, asSeed.deuteran),
    `light standard: text step ${add} separates the pair at ${Math.min(asText.protan, asText.deuteran).toFixed(2)}, no better than the seed ${seed} at ${Math.min(asSeed.protan, asSeed.deuteran).toFixed(2)} — the note in tokens.css is wrong`,
  );
});

test('every colour the HC blocks override is reviewed by the gate above', () => {
  // New HC colour = new decision. Without this guard the file grows tokens
  // whose ratio nobody measured, and the two tests above keep passing because
  // they only walk the tables they already know.
  const reviewed = new Set<string>([
    ...R1.light.map(([t]) => t),
    ...R1.dark.map(([t]) => t),
    ...R2.light.map(([t]) => t),
    ...R2.dark.map(([t]) => t),
  ]);
  // Not colours in the R1/R2 sense: translucent fills whose own comment states
  // the compromise. --ag-word-highlight is reviewed by its own test below,
  // because R1 constrains the text painted on it rather than the token itself.
  // The three accent-role tokens are likewise out of the face tables: they are
  // mirrors of ShadePlan fields (accentFill/linkBase/fillInk), gated against the
  // recomputed plan by accent-roles.test.ts — pinning a *derived* paint value to
  // a flat face ratio here would fight the plan (the dark-HC fill is a light
  // step on purpose; its job is 8.92 under the ink, not 7.00 as text).
  const fillOrAlias = new Set([
    '--ag-hover-bg',
    '--ag-selected-bg',
    // Scope wash (D166): the same translucent-accent family as selected-bg, at
    // half its strength, and exempt for the same reason — a wash has no boundary
    // of its own to hold 4.5 against a face; the text painted on it is the pair,
    // and it is strictly lighter than selected-bg, whose text is reviewed.
    '--ag-scope-bg',
    // Keyboard highlight wash (D244): the same translucent-accent family, weaker
    // than selected-bg so the reviewed selected face still binds; the text on it
    // is the pair, and the active wash is only ever painted on non-selected rows.
    '--ag-active-bg',
    // Not a colour at all: a blur radius in px, overridden to 0 by both HC blocks
    // so the frosted scrims withdraw there. That is a transparency policy, not a
    // contrast pair — there is no ratio to register, and a backdrop blur adds no
    // boundary for SC 1.4.11 to measure. The scrims it serves keep their alphas
    // untouched, so every pair the tables above measure is unchanged.
    '--ag-scrim-blur',
    '--ag-word-highlight',
    '--ag-accent-fill',
    '--ag-accent-text',
    '--ag-accent-ink',
    // The warning ink role (tag chips, favourite star, watch / suspended badges) is a
    // direct alias of the conflict ink step in all four palettes: one hex, one measured
    // row, two semantic names. Reviewed as an alias, not as a flat colour.
    '--ag-status-warning-text',
  ]);
  for (const theme of ['light', 'dark'] as Theme[]) {
    for (const [token, decl] of block(HC_SEL(theme))) {
      if (fillOrAlias.has(token)) continue;
      assert.ok(reviewed.has(token), `tokens.css overrides ${token} for ${theme} HC but no gate row measures it`);
      // A flat colour must document its worst face: the number is the audit
      // trail, and without it the next palette edit is a guess.
      if (/#[0-9a-f]{6}/i.test(decl.value)) {
        assert.ok(
          decl.comment.length > 0,
          `tokens.css ${theme} HC ${decl.value} (${token}) has no annotation stating its measured ratio`,
        );
      }
    }
  }
});

test('the conflict seed is never painted as ink (D190 role split)', () => {
  // The point of `--ag-status-conflict-text` is that the seed's ratio no longer has
  // to serve two jobs — and the split only survives if nothing puts the seed back on
  // a `color:` declaration. A comment cannot keep that promise: the two places that
  // hand-mixed `color-mix(… conflict 70%, text-primary)` as body text both claimed AA
  // in their own comments while measuring 4.08. So the promise is checked against the
  // stylesheets, whose comments are stripped here (prose about a border is not a
  // paint — `diff-conflict.css` discusses one in a header comment).
  const asInk: string[] = [];
  for (const line of STYLES.split('\n')) {
    // Anchored, so `border-color: var(--ag-status-conflict)` — a stroke, which is
    // exactly what the seed is for — is not mistaken for ink.
    if (/^\s*color:\s*var\(--ag-status-conflict\)\s*;/.test(line)) asInk.push(line.trim());
  }
  assert.deepEqual(
    asInk,
    [],
    `--ag-status-conflict is painted as ink (${asInk.join(' / ') || 'none'}); route it to --ag-status-conflict-text, which holds AA on every ink face`,
  );
  // And the two amber-as-ink roles stay aliases of the role token rather than
  // hand-picked hexes. Both were hand-mixed before D190, and a reader who re-picked
  // "a slightly darker amber" for the tag or the watch badge would silently undo the
  // measurement above, because nothing would be measuring their colour any more.
  // D171 revision: the warning ink role is the semantic name tag chips, the favourite star,
  // watch and suspended badges read. It stays a direct alias of the conflict ink step in all
  // four palettes — one hex, one measured row, two names — and the two role aliases point at
  // it, so a hand-picked amber cannot creep back in at either layer.
  for (const theme of ['light', 'dark'] as Theme[]) {
    for (const hc of [false, true]) {
      assert.equal(
        rawValue(theme, '--ag-status-warning-text', hc)?.value,
        'var(--ag-status-conflict-text)',
        `${theme}${hc ? ' HC' : ''} --ag-status-warning-text is no longer an alias of the ink role`,
      );
    }
  }
  for (const token of ['--ag-ref-tag', '--ag-status-watch']) {
    for (const theme of ['light', 'dark'] as Theme[]) {
      for (const hc of [false, true]) {
        assert.equal(
          rawValue(theme, token, hc)?.value,
          'var(--ag-status-warning-text)',
          `${theme}${hc ? ' HC' : ''} ${token} is no longer an alias of the warning ink role — it has become a hand-picked colour again`,
        );
      }
    }
  }
});