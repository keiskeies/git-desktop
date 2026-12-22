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
  assert.ok(
    tokenPx('ag-band-adopt-size') <= tokenPx('ag-diff-row-h'),
    `the adopt target (${tokenPx('ag-band-adopt-size')}px) no longer fits a diff row (${tokenPx('ag-diff-row-h')}px)`,
  );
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
