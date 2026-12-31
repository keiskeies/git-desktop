/**
 * Hunk-include checkbox layout contract (the unified-view drift this fixes).
 *
 * One class — `.ag-hunk-check` — is applied by BOTH diff views
 * (`SideBySideView` in the RIGHT number gutter, `UnifiedView` inside
 * `.ag-unified-header`). It carries exactly two concerns, split so neither
 * view inherits the other's:
 *  - sizing (the `--ag-band-check-size` box, 4x7px tick) on the bare class,
 *    so any future compact checkbox host gets the size without placement;
 *  - placement on the HOST, never on the control. D184 puts the checkbox after
 *    the right line number via `.ag-gutter-slot-check`; the adopt arrow lives
 *    in the left gutter, so neither control has to share a 34px seam. The
 *    shipped defect this still pins: an unscoped absolute rule made every
 *    unified header's checkbox resolve against `.ag-diff-content` and float in
 *    the middle of the panel, detached from its hunk.
 *
 * It fails when:
 *  - an absolute-positioning rule for `.ag-hunk-check` appears anywhere (the
 *    original bug in any new guise);
 *  - the checkbox leaves the right gutter slot, or the slot forgets its anchor;
 *  - the sizing drifts off `--ag-band-check-size`, the tick leaves 4x7px, or
 *    the gutter widths stop deriving from those same tokens (changing them is
 *    a design change, not a drive-by);
 *  - the dead `.ag-band-check` name comes back into app.css (renamed class
 *    with dangling rule = the state check-styles.mjs cannot see);
 *  - `.ag-hover-stage` loses its one-above-`.ag-blame-cell` lead (the chip
 *    hides behind the blame gutter);
 *  - a comment in app.css or diff-hover.css cites a hard `file.css:1234` line
 *    number — those rotted three times over and misled the last reader.
 *
 * Style follows contrast-tokens.test.ts: the stylesheet is read off disk and
 * parsed with the same block regex; the cascade is verified, not restated.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { FONT_SIZE_DEFAULT, FONT_SIZE_MAX, FONT_SIZE_MIN } from '../store/appStore';

const APP_CSS = fs.readFileSync(path.resolve(import.meta.dirname, '../styles/app.css'), 'utf8');
const HOVER_CSS = fs.readFileSync(path.resolve(import.meta.dirname, '../styles/diff-hover.css'), 'utf8');
const TOKENS_CSS = fs.readFileSync(path.resolve(import.meta.dirname, '../theme/tokens.css'), 'utf8');

/** Block comments only — `//` is not a CSS comment (same rule as check-styles.mjs). */
const stripComments = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, '');

type Rule = { sel: string; decls: Map<string, string> };

/** Flat-rule walk (app.css and diff-hover.css are not nested): selector -> decls. */
function parseRules(text: string): Rule[] {
  const out: Rule[] = [];
  for (const block of stripComments(text).matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const decls = new Map<string, string>();
    for (const decl of block[2].matchAll(/([\w-]+)\s*:\s*([^;]+);/g)) {
      decls.set(decl[1].trim(), decl[2].trim());
    }
    out.push({ sel: block[1].trim(), decls });
  }
  return out;
}

const APP_RULES = parseRules(APP_CSS);

/** A `--ag-*` custom property's value as written in tokens.css. Takes the full name. */
function token(name: string): string {
  const hit = new RegExp(`--${name}:\\s*([^;]+);`).exec(TOKENS_CSS);
  assert.ok(hit, `tokens.css no longer declares --${name}`);
  return hit[1].trim();
}

/** A `px` token as a number, so the band's arithmetic is checked, not restated. */
function tokenPx(name: string): number {
  const num = /^(\d+(?:\.\d+)?)px$/.exec(token(name));
  assert.ok(num, `--${name} is not a plain px value`);
  return Number(num[1]);
}

/** Split `value` on `separator` only where it is not nested in parentheses. */
function splitTopLevel(value: string, separator: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < value.length; index += 1) {
    const char = value[index];
    if (char === '(') depth += 1;
    else if (char === ')') depth -= 1;
    else if (depth === 0 && char === separator) {
      parts.push(value.slice(start, index));
      start = index + 1;
    }
  }
  parts.push(value.slice(start));
  return parts.map((part) => part.trim());
}

/**
 * A CSS length token evaluated at a given `--ag-font-size` seed.
 *
 * `--ag-diff-row-h` stopped being a plain px number: tokens.css spells it as
 * `max(18px, calc(var(--ag-font-size) * var(--ag-leading-ui)))`, so the adopt-fit
 * arithmetic has to resolve the expression rather than regex one number out of
 * it. The grammar accepted here is only the one that token uses — a px or
 * unitless literal, `var(--token)`, `calc(a * b)` / `calc(a + b)`, and
 * `max(a, b)` / `min(a, b)` — and anything else fails with an explicit message
 * instead of a NaN that would make every comparison silently false.
 */
function lengthPx(expr: string, seed: number): number {
  const value = expr.trim();
  const px = /^(\d+(?:\.\d+)?)px$/.exec(value);
  if (px) return Number(px[1]);
  const unitless = /^(\d+(?:\.\d+)?)$/.exec(value);
  if (unitless) return Number(unitless[1]);
  const varRef = /^var\(--([\w-]+)\)$/.exec(value);
  if (varRef) {
    return varRef[1] === 'ag-font-size' ? seed : lengthPx(token(varRef[1]), seed);
  }
  const call = /^(calc|max|min)\(([\s\S]*)\)$/.exec(value);
  if (!call) {
    assert.fail(`cannot resolve '${value}' as a CSS length at font-size seed ${seed}px`);
  }
  const [, fn, args] = call as RegExpExecArray;
  if (fn === 'max' || fn === 'min') {
    const values = splitTopLevel(args, ',').map((part) => lengthPx(part, seed));
    return fn === 'max' ? Math.max(...values) : Math.min(...values);
  }
  for (const [operator, combine] of [
    ['*', (a: number, b: number) => a * b],
    ['+', (a: number, b: number) => a + b],
  ] as const) {
    const parts = splitTopLevel(args, operator);
    if (parts.length === 2) return combine(lengthPx(parts[0], seed), lengthPx(parts[1], seed));
  }
  return lengthPx(args, seed);
}

/** A token whose value is a length expression, at a font-size seed. */
function tokenLengthPx(name: string, seed: number): number {
  return lengthPx(token(name), seed);
}

/**
 * A rule's `z-index`, resolved through the `--ag-z-*` ladder to a number.
 *
 * The two rules this is called on name their layer instead of writing a number,
 * so the comparison has to follow the name — a bare `Number()` on
 * `var(--ag-z-hover)` is NaN, and `NaN > NaN` is false, which would have made
 * this test fail *for the right reason by accident* while every future edit to
 * the ladder kept it red. Resolving it keeps the assertion about painting order
 * rather than about spelling, and a renamed or deleted token reports through
 * `token()` with the name that is missing.
 */
function zLevel(who: string, value: string | undefined): number {
  const hit = /^var\(--(ag-z-[a-z]+)\)$/.exec((value ?? '').trim());
  assert.ok(
    hit,
    `${who} no longer sets z-index through an --ag-z-* token (got '${value ?? 'nothing'}') — ` +
      'either the ladder was abandoned (then this test and the ladder should both go) or a ' +
      'literal came back, which is the drift the tokens exist to prevent',
  );
  const level = Number(token(hit[1]));
  assert.ok(Number.isFinite(level), `--${hit[1]} is not a number`);
  return level;
}

test('ag-hunk-check: the right gutter anchors it and nothing is absolutely positioned', () => {
  const users = APP_RULES.filter((r) => /\.ag-hunk-check\b/.test(r.sel));
  assert.ok(users.length > 0, 'app.css styles .ag-hunk-check nowhere — both views lost the control');
  for (const rule of users) {
    // An unscoped absolute rule was the shipped bug: in UnifiedView the box
    // resolved against .ag-diff-content and floated in the panel centre.
    assert.notEqual(
      rule.decls.get('position'),
      'absolute',
      `rule '${rule.sel}' absolutely positions the shared hunk checkbox (the shipped bug)`,
    );
  }
  const slot = APP_RULES.find((r) => r.sel === '.ag-gutter-slot-check');
  assert.ok(slot, 'the right gutter slot is gone — the checkbox has no host of its own');
  assert.equal(slot.decls.get('right'), '0', 'the checkbox no longer hugs the right gutter edge');
  const reset = APP_RULES.find((r) => r.sel === '.ag-gutter-slot-check .ag-hunk-check');
  assert.ok(reset, 'the checkbox inside its slot lost the margin reset');
  assert.equal(reset.decls.get('margin'), '0', 'the checkbox drifts inside its slot');
  const band = APP_RULES.find((r) => r.sel === '.ag-band');
  assert.equal(band?.decls.get('justify-content'), undefined, 'the band still pretends to be a toolbar');
  assert.equal(band?.decls.get('flex-direction'), 'column', 'the band stopped being the bracket-only strip');
  assert.equal(
    APP_RULES.some((r) => r.sel === '.ag-band .ag-hunk-check'),
    false,
    'the include box crept back into the seam instead of its right gutter',
  );

  // IDEA faces the two number gutters across the seam: the left one pins to the
  // RIGHT edge of its own pane, the right one to the LEFT edge of the other.
  const leftGutter = APP_RULES.find((r) => r.sel === '.ag-sbs-pane-left .ag-gutter');
  assert.ok(leftGutter, 'the left pane lost its sticky gutter rule');
  assert.equal(leftGutter.decls.get('right'), '0', 'the left numbers no longer hug the seam');
  assert.equal(leftGutter.decls.get('left'), 'auto', 'both sticky offsets remain live on the left gutter');
  const rightGutter = APP_RULES.find((r) => r.sel === '.ag-sbs-pane-right .ag-gutter');
  assert.equal(rightGutter?.decls.get('left'), '0', 'the right numbers no longer face the seam');
  const leftMarker = APP_RULES.find((r) => r.sel === '.ag-sbs-pane-left .ag-marker');
  assert.equal(
    leftMarker?.decls.get('right'),
    'var(--ag-diff-left-gutter-w)',
    'the left change marker stopped sitting immediately inboard of its gutter',
  );

  // Order, not DOM order, decides the visual sequence in both render paths.
  const orderOf = (selector: string) =>
    APP_RULES.find((r) => r.sel.includes(selector) && r.decls.has('order'))?.decls.get('order');
  assert.equal(orderOf('.ag-code-left'), '0', 'the left code no longer sits on the outer side');
  assert.equal(orderOf('.ag-gutter-left'), '2', 'the left gutter is no longer the last column of its pane');
  assert.equal(orderOf('.ag-gutter-right'), '4', 'the right gutter lost its place beside the seam');
  assert.equal(orderOf('.ag-code-right'), '6', 'the right code is no longer on the outer side');
});

test('the gutter head stays centred on the seam and owns no row state', () => {
  const head = APP_RULES.find((r) => r.sel === '.ag-diff-gutter-head');
  assert.ok(head, 'the diff rows lost the line-ending / current-version header');
  assert.equal(head.decls.get('justify-content'), 'center', 'the header no longer faces the two gutters');
  assert.equal(head.decls.get('position'), 'relative', 'the header slots lost their seam-relative origin');
  const sticky = APP_RULES.find((r) => r.sel === '.ag-diff-view.is-wrap .ag-diff-gutter-head');
  assert.equal(sticky?.decls.get('position'), 'sticky', 'the wrap header scrolls away with the first row');
});

test('gutter head: one line-ending badge per column, not a single value twice', () => {
  const left = APP_RULES.find((r) => r.sel === '.ag-diff-gutter-head-eol-left');
  const right = APP_RULES.find((r) => r.sel === '.ag-diff-gutter-head-eol-right');
  assert.ok(left && right, 'the two columns must each have their own EOL slot');
  assert.equal(left.decls.get('right'), 'calc(50% + var(--ag-space-4))',
    'the baseline badge does not end at the seam');
  // IDEA puts the right pane's separator at that pane's own outer edge, so the
  // two badges cannot be lookalikes sitting on either side of the checkbox.
  assert.ok(right.decls.has('right'), 'the worktree badge is not pinned to the outer edge');
  assert.equal(right.decls.has('left'), false, 'the worktree badge was moved back beside the seam');
});

test('ag-hunk-check: sizing and gutter widths share the same tokens', () => {
  const inner = APP_RULES.find((r) => /\.ag-hunk-check\b/.test(r.sel) && r.sel.includes('.ant-checkbox-inner') && !r.sel.includes('::after'));
  const tick = APP_RULES.find((r) => /\.ag-hunk-check\b/.test(r.sel) && r.sel.includes('::after'));
  assert.ok(inner && tick, 'the sizing rules split out of the old .ag-band-check block are gone');
  assert.equal(inner.decls.get('width'), 'var(--ag-band-check-size)');
  assert.equal(inner.decls.get('height'), 'var(--ag-band-check-size)');
  assert.equal(tick.decls.get('width'), '4px');
  assert.equal(tick.decls.get('height'), '7px');

  // Both gutters derive from the number width + their own control token. A
  // density edit that changes a control but not its gutter would clip it.
  const left = token('ag-diff-left-gutter-w');
  const right = token('ag-diff-right-gutter-w');
  assert.match(
    left,
    /var\(--ag-diff-num-w\).*var\(--ag-band-adopt-size\)/,
    `the left gutter (${left}) no longer holds the number and the adopt target`,
  );
  assert.match(
    right,
    /var\(--ag-diff-num-w\).*var\(--ag-band-check-size\)/,
    `the right gutter (${right}) no longer holds the number and the checkbox`,
  );
  const arrow = APP_RULES.find((r) => r.sel === '.ag-gutter-adopt');
  assert.ok(arrow, 'the .ag-gutter-adopt rule is gone while SideBySideView still applies the class');
  assert.equal(arrow.decls.get('width'), 'var(--ag-band-adopt-size)');
  assert.equal(arrow.decls.get('height'), 'var(--ag-band-adopt-size)');
  // The row height scales with the reader's font size, so the fit is checked at
  // every valid seed from the same FONT_SIZE_* bounds the font-size store uses.
  const adopt = tokenPx('ag-band-adopt-size');
  for (let seed = FONT_SIZE_MIN; seed <= FONT_SIZE_MAX; seed += 1) {
    const row = tokenLengthPx('ag-diff-row-h', seed);
    assert.ok(
      adopt <= row,
      `the adopt target (${adopt}px) no longer fits a diff row (${row}px) at font-size seed ${seed}px`,
    );
  }
});

test('diff row height follows the font-size seed and keeps its floor', () => {
  // tokens.css publishes one number, max(18px, font-size × leading-ui). At the
  // 13px default that is 18.2px; at the 20px maximum 28px; at the 11px minimum
  // the 15.4px product sits below the 18px D233 floor so the floor governs.
  // The expected values are products of the published tokens and the real
  // FONT_SIZE_* bounds, not another copy of the numbers.
  const leading = Number(token('ag-leading-ui'));
  assert.ok(Number.isFinite(leading), '--ag-leading-ui is not a number');
  // A zero seed leaves only the px branch of the max(), which is the floor.
  const floor = tokenLengthPx('ag-diff-row-h', 0);
  const close = (actual: number, expected: number) => Math.abs(actual - expected) < 1e-9;

  assert.ok(close(tokenLengthPx('ag-diff-row-h', FONT_SIZE_DEFAULT), FONT_SIZE_DEFAULT * leading));
  assert.ok(close(tokenLengthPx('ag-diff-row-h', FONT_SIZE_MAX), FONT_SIZE_MAX * leading));
  assert.equal(
    tokenLengthPx('ag-diff-row-h', FONT_SIZE_MIN),
    floor,
    'at the 11px minimum the scaled leading must not drop below the floor',
  );
  assert.ok(FONT_SIZE_MIN * leading < floor, 'precondition: the minimum seed sits below the floor');
  assert.ok(FONT_SIZE_DEFAULT * leading > floor, 'precondition: the default seed sits above the floor');

  let previous = -Infinity;
  for (let seed = FONT_SIZE_MIN; seed <= FONT_SIZE_MAX; seed += 1) {
    const row = tokenLengthPx('ag-diff-row-h', seed);
    assert.ok(row >= previous, `row height shrinks between seed ${seed - 1} and seed ${seed}`);
    previous = row;
  }
});

test('wrap mode lets a code row grow while a single-line row still fills the row token', () => {
  const wrapRow = APP_RULES.find((r) => r.sel === '.ag-diff-view.is-wrap .ag-sbs-row');
  assert.ok(wrapRow, 'the wrap side-by-side row rule is gone');
  assert.equal(wrapRow.decls.get('height'), 'auto', 'a wrapped side-by-side row must be free to grow');
  assert.equal(
    wrapRow.decls.get('min-height'),
    'var(--ag-diff-row-h)',
    'a wrapped side-by-side row must still fill one row token when it stays on one line',
  );
  const columns = wrapRow.decls.get('grid-template-columns') ?? '';
  assert.match(columns, /minmax\(0, 1fr\)/, 'the wrap row still has no shrinkable code column');
  assert.ok(!columns.includes('max-content'), 'a wrap column is still sized to max-content and cannot wrap');

  const wrapCode = APP_RULES.find((r) => r.sel === '.ag-diff-view.is-wrap .ag-code');
  assert.ok(wrapCode, 'wrap mode no longer turns the code cells into pre-wrap');
  assert.equal(wrapCode.decls.get('white-space'), 'pre-wrap');
  assert.equal(wrapCode.decls.get('overflow-wrap'), 'anywhere');

  const unified = APP_RULES.find((r) => r.sel === '.ag-unified-row');
  assert.ok(unified, 'the unified row base rule is gone');
  assert.equal(unified.decls.get('min-height'), 'var(--ag-diff-row-h)');
  assert.equal(unified.decls.get('line-height'), 'var(--ag-diff-row-h)');
  const unifiedWrap = APP_RULES.find((r) => r.sel === '.ag-diff-view.is-wrap .ag-unified-row');
  assert.match(
    unifiedWrap?.decls.get('grid-template-columns') ?? '',
    /minmax\(0, 1fr\)/,
    'the wrap unified row still has no shrinkable code column',
  );
});

test('split panes share ONE grid column so the sticky gutter never leaves its column mid-scroll', () => {
  // Shipped defect: with soft wrap off, each `.ag-sbs-cell` was `width: max-content`,
  // so a short row was its own narrow box. The left pane's gutter is
  // `position: sticky; right: 0` inside that box: once the pane was scrolled
  // horizontally, its sticky box (clamped to the row, not the pane) pushed the
  // number column to a different x per row — the staggered line numbers the user
  // reported. A single grid track sized by the widest row makes every row the
  // same width, so every sticky gutter resolves to the same column at any scrollLeft.
  const pane = APP_RULES.find((r) => r.sel === '.ag-sbs-pane');
  assert.ok(pane, 'the split pane rule is gone');
  assert.equal(pane.decls.get('display'), 'grid', 'the pane must share one column across its rows');
  assert.equal(
    pane.decls.get('grid-template-columns'),
    'minmax(max-content, 1fr)',
    'the pane track must be the widest row, never narrower than the pane: ' +
      '`minmax(100%, max-content)` inverts min/max and kills horizontal scroll',
  );
  assert.equal(pane.decls.get('align-content'), 'start', 'grid rows must not be stretched to fill the pane');
  // No later rule may re-declare the pane's columns (same specificity, later wins).
  assert.deepEqual(
    APP_RULES.filter((r) => r.sel === '.ag-sbs-pane' && r.decls.has('grid-template-columns')).length,
    1,
    'a second `.ag-sbs-pane` grid template would silently replace the shared track',
  );
  const cell = APP_RULES.find((r) => r.sel === '.ag-sbs-pane .ag-sbs-cell');
  assert.ok(cell, 'the split pane cell rule is gone');
  assert.equal(
    cell.decls.get('width'),
    'auto',
    'the cell must stretch to the shared grid track — `max-content` shrink-wraps it ' +
      'again and re-clamps the sticky gutter',
  );
  assert.equal(cell.decls.get('min-width'), '100%', 'a short row still fills the pane');
  const gap = APP_RULES.find((r) => r.sel === '.ag-sbs-cell.ag-gap-row');
  assert.ok(gap, 'the split gap placeholder cell rule is gone');
  assert.equal(gap.decls.get('width'), 'auto', 'the gap placeholder must stretch with the rows');
  assert.equal(gap.decls.get('min-width'), '100%', 'a short gap placeholder still fills the pane');
  // The gutter still pins to the facing edge inside the (now equal-width) row.
  const leftGutter = APP_RULES.find((r) => r.sel === '.ag-sbs-pane-left .ag-gutter');
  assert.equal(leftGutter?.decls.get('right'), '0', 'the left gutter must stay pinned at the seam');
  const rightGutter = APP_RULES.find((r) => r.sel === '.ag-sbs-pane-right .ag-gutter');
  assert.equal(rightGutter?.decls.get('left'), '0', 'the right gutter must stay pinned at the seam');
});
test('the sbs grid template is declared once, in the gutter-aware track order', () => {
  // Shipped defect: the blame-gutter block at the end of app.css re-wrote the
  // sbs grid template with a stale 24px 24px track list. Same specificity, later
  // in the file -> it won over the 1915 template, and the `order` values put the
  // code in a 24px track (one glyph per wrapped line) and the gutter in the 1fr.
  // Only asserting the FIRST match let that late duplicate ship unnoticed.
  const sbsDeclarations = APP_RULES.filter(
    (r) => r.sel.includes('.ag-sbs-row') && r.decls.has('grid-template-columns'),
  );
  assert.deepEqual(
    sbsDeclarations.map((r) => r.sel),
    [
      '.ag-sbs-row',
      '.ag-diff-view.is-wrap .ag-sbs-row',
      '.ag-diff-view.is-no-lines .ag-sbs-row',
      '.ag-diff-view.is-no-lines.is-wrap .ag-sbs-row',
    ],
    'a second rule re-declares the side-by-side grid template later in the sheet; same ' +
      'specificity + later source order means it wins and silently re-orders the tracks',
  );
  const tracks = (selector: string) =>
    splitTopLevel(
      (APP_RULES.find((r) => r.sel === selector)?.decls.get('grid-template-columns') ?? '').replace(/\s+/g, ' ').trim(),
      ' ',
    );
  // The DOM emits (order: 0..6) blame | code-left | marker-left | gutter-left |
  // band | gutter-right | marker-right | code-right. The track list must match,
  // and a real gutter can only be sized by its own token — a bare 24px twice is
  // the stale template that broke wrap mode.
  assert.deepEqual(tracks('.ag-diff-view.is-wrap .ag-sbs-row'), [
    'var(--ag-blame-col)',
    'minmax(0, 1fr)',
    '24px',
    'var(--ag-diff-left-gutter-w)',
    'var(--ag-band-w)',
    'var(--ag-diff-right-gutter-w)',
    '24px',
    'minmax(0, 1fr)',
  ]);
  assert.deepEqual(tracks('.ag-diff-view.is-no-lines.is-wrap .ag-sbs-row'), [
    'var(--ag-blame-col)',
    'minmax(0, 1fr)',
    '24px',
    'var(--ag-band-adopt-size)',
    'var(--ag-band-w)',
    'var(--ag-band-check-size)',
    '24px',
    'minmax(0, 1fr)',
  ]);
});
test('the renamed-away ag-band-check has no dangling rule in app.css', () => {
  const dangle = APP_RULES.filter((r) => r.sel.includes('ag-band-check'));
  assert.equal(
    dangle.length,
    0,
    `app.css still defines ${dangle.map((r) => r.sel).join(', ')} for a class no TSX applies — ` +
      'check-styles.mjs only catches the other direction (applied without a rule)',
  );
});

test('the line-number column width follows the diff digit count, never a fixed 24px', () => {
  // Shipped defect: --ag-diff-num-w was a plain 24px, so a four-digit line
  // number overflowed its 20px content box and .ag-gutter { overflow: hidden }
  // clipped the leading digits. The width is now the digit count times the mono
  // digit advance times the gutter font size plus the pad.
  const numW = token('ag-diff-num-w');
  assert.match(
    numW,
    /var\(--ag-diff-num-digits\).*var\(--ag-diff-digit-advance\).*var\(--ag-font-size-gutter\)/,
    `--ag-diff-num-w (${numW}) no longer scales with the diff's digit count`,
  );
  assert.equal(/^\d+(\.\d+)?px$/.test(numW), false, '--ag-diff-num-w went back to a fixed px value');
  assert.equal(token('ag-diff-num-digits'), '3', 'tokens.css must publish the 3-digit floor fallback');
  const advance = Number(token('ag-diff-digit-advance'));
  assert.ok(Number.isFinite(advance) && advance > 0.5 && advance < 0.8, `--ag-diff-digit-advance (${advance}) is not a mono digit ratio`);

  // A custom property substitutes where it is declared, so the chain has to be
  // re-declared on the view root the inline digit count is written to.
  const viewRoot = APP_RULES.find((r) => r.sel === '.ag-diff-view' && r.decls.has('--ag-diff-num-w'));
  assert.ok(viewRoot, '.ag-diff-view no longer re-declares --ag-diff-num-w for the per-diff digit count');
  assert.match(
    viewRoot.decls.get('--ag-diff-num-w') ?? '',
    /var\(--ag-diff-num-digits\).*var\(--ag-diff-digit-advance\)/,
    'the view-root override drifted off the tokens.css formula',
  );
  assert.match(viewRoot.decls.get('--ag-diff-left-gutter-w') ?? '', /var\(--ag-diff-num-w\).*var\(--ag-band-adopt-size\)/);
  assert.match(viewRoot.decls.get('--ag-diff-right-gutter-w') ?? '', /var\(--ag-diff-num-w\).*var\(--ag-band-check-size\)/);

  // The unified view's gutter track must read the same token; the stale
  // `24px 24px` pair (marker | gutter) is exactly the fixed width that clipped.
  const unifiedTracks = APP_RULES.filter(
    (r) => r.sel.includes('.ag-unified-row') && r.decls.has('grid-template-columns'),
  );
  assert.ok(unifiedTracks.length >= 2, 'the unified grid templates disappeared');
  for (const rule of unifiedTracks) {
    const columns = rule.decls.get('grid-template-columns') ?? '';
    assert.equal(columns.includes('24px 24px'), false, `'${rule.sel}' went back to the fixed 24px gutter track`);
    if (!/is-no-lines/.test(rule.sel)) {
      assert.ok(
        columns.includes('var(--ag-diff-num-w)'),
        `'${rule.sel}' (${columns}) no longer sizes its number gutter from --ag-diff-num-w`,
      );
    }
  }
  // The unified gutter cell itself is sized from the same token as the side-by-side
  // ones, so the number box cannot overflow its track.
  const unifiedGutter = APP_RULES.find((r) => r.sel === '.ag-unified-row .ag-gutter');
  assert.equal(unifiedGutter?.decls.get('width'), 'var(--ag-diff-num-w)', 'the unified gutter cell lost the shared number width');
});

test('ag-hover-stage clears the tallest diff competitor in its stacking context', () => {
  const hover = parseRules(HOVER_CSS).find((r) => r.sel === '.ag-hover-stage');
  const blame = APP_RULES.find((r) => r.sel === '.ag-blame-cell');
  assert.ok(hover && blame, '.ag-hover-stage or .ag-blame-cell rule is gone');
  const chip = zLevel('the hover chip', hover.decls.get('z-index'));
  const cell = zLevel('.ag-blame-cell', blame.decls.get('z-index'));
  assert.ok(
    chip > cell,
    `the hover chip (z ${chip}) no longer out-paints .ag-blame-cell (z ${cell}); ` +
      'both sit in the same stacking context (.ag-diff-content is position:relative with ' +
      'z-index auto), so the chip would disappear behind the blame gutter',
  );
});

test('the z ladder keeps the order diff-hover.css describes', () => {
  // Why the names exist at all: what used to be four literals across three
  // stylesheets is one ladder, and this is the ladder's only machine check. It
  // reads the tokens rather than the rules on purpose — renumbering a step in
  // tokens.css is a design change, and it has to fail here instead of painting a
  // sticky gutter over the hover chip (or a menu under a sticky dialog header).
  const ladder = ['ag-z-row', 'ag-z-sticky', 'ag-z-blame', 'ag-z-hover'] as const;
  const at = ladder.map((name) => Number(token(name)));
  for (let i = 1; i < at.length; i += 1) {
    assert.ok(
      at[i] > at[i - 1],
      `--${ladder[i - 1]} (${at[i - 1]}) must stay below --${ladder[i]} (${at[i]}); the band, ` +
        'the sticky cells, the blame gutter and the hover chip all paint in one stacking ' +
        'context, so an equal or inverted pair hides whichever one should be on top',
    );
  }
  // The popup family is separate because it answers a different question: a menu
  // that loses to a sticky diff header is a broken menu, and only the gap
  // between the two families prevents that.
  const overlay = Number(token('ag-z-overlay'));
  const popup = Number(token('ag-z-popup'));
  assert.ok(
    overlay > at[at.length - 1] && popup > overlay,
    `the shell layer must clear the content layer: content top ${at[at.length - 1]}, ` +
      `--ag-z-overlay ${overlay}, --ag-z-popup ${popup}`,
  );
});

test('a sticky head row stays a step below the sticky gutter', () => {
  // `--ag-z-head` exists because four column-title rows (`.ag-reflog-head`,
  // `.ag-eol-row.is-head`, `.ag-filehistory-row.ag-filehistory-head`,
  // `.ag-3way-head`) all said `z-index: 1`, and neither existing name fits:
  // `--ag-z-row` has the right value but a head row is not a data row, and
  // `--ag-z-sticky` is the diff pane's line-number gutter, which is a different
  // thing at a different level — pointing these four rules at it would have
  // raised all of them from 1 to 2 while looking like a pure rename.
  //
  // Being raised today would be INVISIBLE, which is the whole reason this check
  // exists: none of the four renders inside a diff pane (Reflog / EolGuard /
  // FileHistory / ThreeWay dialogs, and ThreeWayStageDialog mounts no
  // `.ag-gutter` at all), so no head and gutter share a stacking context and
  // nothing on screen would change. Only the numbers moved — and a merged step
  // is how a later reader learns the two layers are the same layer, which is not
  // true. So the assertion is about keeping the ladder honest, not about a
  // currently-reachable paint order.
  const head = Number(token('ag-z-head'));
  const gutter = Number(token('ag-z-sticky'));
  assert.ok(
    head < gutter,
    `--ag-z-head (${head}) must stay below --ag-z-sticky (${gutter}): these are two different ` +
      'layers (a dialog column-title row, the diff pane sticky gutter) and folding one into ' +
      'the other would silently raise four sticky headers by one level',
  );
});

test('the detached Diff pane reuses the shell grid instead of inventing a frame', () => {
  // 缺口二. `.ag-app.is-detached` exists to drop two of the three shell rows, and the
  // app.css comment points here for the promise that it does nothing else — because the
  // second a pane declares its own min-size, there are two floors to keep in step, and
  // the one that actually constrains the window is Rust's
  // `cmdline::MIN_WINDOW_WIDTH/HEIGHT` (launch.rs re-applies the product minimum to
  // every window, since tauri.conf.json's values are read only for the `main` entry).
  const detached = APP_RULES.find((r) => r.sel === '.ag-app.is-detached');
  const base = APP_RULES.find((r) => r.sel === '.ag-app');
  assert.ok(detached && base, 'the .ag-app or .ag-app.is-detached rule is gone');
  assert.equal(
    detached.decls.get('grid-template-rows'),
    'minmax(0, 1fr)',
    'the pane must collapse the header and status-bar rows: it mounts neither, so a ' +
      `fixed row would paint dead chrome (found '${detached.decls.get('grid-template-rows')}')`,
  );
  for (const prop of ['min-width', 'min-height']) {
    assert.equal(
      detached.decls.get(prop),
      undefined,
      `the pane declares its own ${prop}; the single floor is .ag-app's, which matches ` +
        'the minimum launch.rs applies to every window — a second value here is a number ' +
        'with no source (DESIGN.md 4.13)',
    );
  }
  // The floor the pane therefore inherits, stated so a future edit to the base rule is
  // noticed here rather than discovered as a window that can no longer show a diff.
  assert.equal(base.decls.get('min-width'), '1100px');
  assert.equal(base.decls.get('min-height'), '700px');
});

test('no stylesheet comment in the owned diff files cites a hard line number', () => {
  for (const [name, text] of [['app.css', APP_CSS], ['diff-hover.css', HOVER_CSS]] as const) {
    const hits = [...text.matchAll(/\b[\w-]+\.css:\d+/g)].map((m) => m[0]);
    assert.equal(
      hits.length,
      0,
      `${name} cites line numbers (${hits.join(', ')}) — line numbers rot when lines are ` +
        'inserted above them and mislead the next reader; cite the rule name instead',
    );
  }
});
