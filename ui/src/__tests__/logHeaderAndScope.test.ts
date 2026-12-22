/**
 * Contract guards for this round's log-pane work: the column header, the scope
 * bar and the ref drop target (DESIGN.md 2.4.2 / 5.5).
 *
 * All three are invisible to a type-checker and easy to "simplify" away:
 * a header drawn outside the grid loses its column relationship, a header inside
 * the scroll box without a matching `scrollMargin` sits on top of the first row,
 * and a drop handler that reaches `toggleBranch` would combine refs on a gesture
 * that names exactly one. Source assertions, like `gitTabScope.test.ts` — this
 * harness has no DOM.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');
const code = (source: string) =>
  source
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, '');

const pane = code(read('components', 'log', 'CommitListPane.tsx'));

test('the column labels are a row of the list grid, rendered before the virtual rows', () => {
  assert.match(pane, /role="row" aria-rowindex=\{1\}/);
  for (const key of ['log.columnText', 'log.columnAuthor', 'log.columnTimestamp']) {
    assert.match(pane, new RegExp(`t\\('${key.replace('.', '\\.')}'\\)`), `header must label ${key}`);
  }
  // No refs columnheader: refs ride inside the subject cell (D173), so the labels
  // name exactly the four tracks — graph, text, author, date — and the graph one
  // is labelled for a screen reader only.
  assert.equal(pane.split('role="columnheader"').length - 1, 4, 'graph, text, author, date cells');
  assert.equal(/columnRefs/.test(pane), false, 'a refs header would name a column that no longer exists');
  const header = pane.indexOf('className="ag-log-header"');
  const virtual = pane.indexOf('className="ag-log-virtual"');
  assert.equal(header > 0 && virtual > header, true, 'the labels must precede the virtual rows inside the scroller');
});

test('the labels take no list height and no scroll offset (D176)', () => {
  // The reference has no header row, so this one is invisible: still a row of the
  // grid — `columnheader` cells only mean something inside the grid that owns the
  // `gridcell`s — but clipped to zero height, which is why the virtualiser takes
  // no `scrollMargin` and every row is placed from the top of the scroll box.
  const scroller = pane.indexOf('className="ag-log-scroll"');
  const header = pane.indexOf('className="ag-log-header"');
  assert.equal(scroller > 0 && header > scroller, true);
  assert.equal(/scrollMargin/.test(pane), false, 'a zero-height row needs no offset — a leftover one would push row 0 down');
  assert.match(pane, /translateY\(\$\{virtualRow\.start\}px\)/);
  assert.match(pane, /height: virtualizer\.getTotalSize\(\)/);
  assert.match(pane, /aria-rowindex=\{virtualRow\.index \+ \(headerVisible \? 2 : 1\)\}/);

  const css = read('styles', 'app.css');
  const rule = css.match(/\.ag-log-header \{[\s\S]*?\}/);
  assert.ok(rule, '.ag-log-header must be styled');
  assert.match(rule![0], /height: 0;/, 'zero height, or the row comes back on every screen');
  assert.match(rule![0], /overflow: hidden;/, 'clipped rather than display:none — the cells must stay in the a11y tree');
  assert.equal(/position: sticky/.test(rule![0]), false, 'nothing to stick above when it has no height');
});

test('one template string drives the header and the rows', () => {
  assert.match(pane, /--ag-log-columns': columnTemplate/);
  assert.match(pane, /logColumnTemplate\(\{ showGraph, show \}\)/);
  // Per-row gutter width would be a second source; the scroller owns it now.
  assert.equal(/--ag-graph-gutter-w': `\$\{gutterW\}px`/.test(pane), true);
  assert.equal(pane.split('--ag-graph-gutter-w').length - 1, 1, 'exactly one writer of the gutter width');
});

test('the message track keeps a floor, so the fixed columns cannot erase it', () => {
  // Measured on a 1276px-wide pane (200% scaling): a refs track whose limit is
  // *definite* was grown with the row's free space **before** CSS sized the `1fr`
  // message track. The message resolved to 0px, the subject painted underneath
  // the labels, and every row read as `f[main]b): R..` — the one column this list
  // exists to show was gone. Refs are inline now (D173) so that track cannot come
  // back, but the floor stays: it is what keeps the subject readable beside the
  // two fixed columns at any pane width.
  const columns = code(read('lib', 'logColumns.ts'));
  assert.match(columns, /minmax\(var\(--ag-log-msg-min-w\), 1fr\)/, 'message track must have a floor');
  const tokens = read('theme', 'tokens.css');
  assert.equal(tokens.includes('--ag-refs-col-w'), false, 'the refs track is gone with D173, tokens included');
  assert.match(
    tokens,
    /--ag-log-msg-min-w: var\(--ag-log-col-w\);/,
    'the floor is one fixed column, derived rather than a new number',
  );
});

test('the message column hugs its own row graph edge (D235)', () => {
  // D226 stepped the text by merge nesting; D235 measures the reference again and
  // lets each row's text start at that row's own ink. One writer hands the shift to
  // CSS per row, reading the row layout against the pane gutter — the same two
  // numbers the graph itself was drawn from. The subject cell alone spends it; if
  // the gutter cell spent it too, the dots would slide out of the lane the graph
  // just painted, and two writers would disagree on every resize.
  assert.match(pane, /'--ag-lane-indent': `\$\{messageIndent\(showGraph \? layout : undefined, gutterW\)\}px`/, 'no graph, nothing to hug');
  assert.equal(pane.split('--ag-lane-indent').length - 1, 1, 'exactly one writer of the indent');
  const css = read('styles', 'app.css');
  const summary = css.match(/\.ag-commit-summary \{[\s\S]*?\}/);
  assert.ok(summary, '.ag-commit-summary must be styled');
  // A margin, not padding: the shift is negative, pulling the text out of the
  // message track into the dead space the gutter left empty — padding cannot go left.
  assert.match(summary![0], /margin-left: var\(--ag-lane-indent, 0px\);/, 'the cell steps the text left with a margin');
  assert.equal(/padding-left: var\(--ag-lane-indent/.test(summary![0]), false, 'padding could only push the text away from the ink');
  const gutter = css.match(/\.ag-graph-gutter \{[\s\S]*?\}/);
  assert.ok(gutter, '.ag-graph-gutter must be styled');
  assert.equal(/--ag-lane-indent/.test(gutter![0]), false, 'the gutter never spends the indent');
});

test('the date cell prints one fixed stamp and the author keeps its distance (D236)', () => {
  // User: 「用户名和时间贴太近了」 and 「时间需要固定格式，不要那种几分钟之前」.
  // Two guards, both invisible to a type-checker: the cell calls the locale-free
  // fixed formatter (a locale or `t` argument creeping back in means a bucket
  // returned), and the author column backs off the date by one spacing step on
  // top of the grid gap — D232's one-gap hug measured too tight on screen.
  assert.match(pane, /\{formatLogTimestamp\(commit\.time\)\}/, 'the cell prints the fixed stamp');
  assert.equal(/formatCommitTime|formatRelativeTime|timeYesterday/.test(pane), false, 'the D179 buckets stay deleted');
  const css = read('styles', 'app.css');
  const author = css.match(/\.ag-commit-author \{[\s\S]*?\}/);
  assert.ok(author, '.ag-commit-author must be styled');
  assert.match(author![0], /padding-right: var\(--ag-space-3\);/, 'the name backs off the date by three token steps (D239)');
  assert.match(author![0], /text-align: right;/, 'the name still rides the track edge D228 named');
  // Line-anchored: the dim rule ends in `.is-dimmed .ag-commit-time {`,
  // and a bare match would land on it instead of the column rule.
  const time = css.match(/\n\.ag-commit-time \{[\s\S]*?\n\}/);
  assert.ok(time, '.ag-commit-time must be styled');
  assert.match(time![0], /text-align: left;/, 'the fixed stamp stacks its digits flush left');
  assert.match(time![0], /font-variant-numeric: tabular-nums;/, 'equal-width digits register the column');
});
test('the branch filter names its value on the chip, not a count in a second bar (D177)', () => {
  assert.match(pane, /splitScopeCrumbs\(selectedRefs\)/);
  assert.match(pane, /scopeCrumbs\.shown\[0\]/);
  assert.match(pane, /clearLabel=\{t\('log\.scopeClear'\)\}/);
  assert.match(pane, /onClear=\{clearBranches\}/);
  // One fact, one surface: the scope bar that restated this scope 30px lower is
  // gone from both the pane and the stylesheet, and the count that named nothing
  // is gone with it.
  assert.equal(/ag-log-scope/.test(pane), false, 'a second bar would state the same scope twice');
  assert.equal(/ag-log-scope/.test(read('styles', 'app.css')), false, 'its styles went with it');
  assert.equal(/ag-more-filters-badge/.test(read('styles', 'app.css')), false, 'no count where a name belongs');
});

test('the narrow pane folds the label, never the value', () => {
  // The label is the filter's name — already carried by the icon beside it; the
  // value is the one fact the chip exists for. Folding both (as the count-era
  // chip did) left a glyph that said only "something is set here".
  const css = read('styles', 'app.css');
  const query = css.match(/@container \(max-width: 720px\) \{[\s\S]*?\n\}/);
  assert.ok(query, 'the toolbar must keep its container query');
  assert.match(query![0], /\.ag-filter-label/);
  assert.equal(/ag-filter-value/.test(query![0]), false, 'the value must survive the fold');
});

test('a dropped ref narrows to exactly that ref', () => {
  assert.match(pane, /hasRefDrag\(event\.dataTransfer\.types\)/);
  assert.match(pane, /getData\(REF_DRAG_MIME\)/);
  assert.match(pane, /if \(key\) focusRef\(key\);/);
  assert.equal(/onRefDrop[\s\S]{0,400}toggleBranch/.test(pane), false, 'a drop is a single-ref gesture, not a tick');
  assert.match(pane, /is-drop-target/);
});

test('the additive gesture says so on the button that owns it', () => {
  // The hint rides the chip's tooltip in both states: it is the whole title while
  // nothing is scoped, and the second line (after the names) once something is —
  // the chip itself can only show the first name (D177).
  assert.match(pane, /title=\{\s*selectedRefs\.length === 0\s*\?\s*t\('log\.branchMenuHint'\)/);
});

test('styles and tokens carry the three new surfaces from existing roles', () => {
  const css = read('styles', 'app.css');
  assert.match(css, /\.ag-commit-row \{[\s\S]*?grid-template-columns: var\(--ag-log-columns\)/);
  assert.match(css, /\.ag-log-header \{[\s\S]*?height: 0/);
  assert.match(css, /\.ag-branch-row\.is-scoped \{[\s\S]*?var\(--ag-scope-bg\)/);
  assert.match(css, /\.ag-detail-file\.is-open \{[\s\S]*?var\(--ag-accent-fill\)/);

  const tokens = read('theme', 'tokens.css');
  // One definition per theme block (light / dim / dark / high-contrast), so no
  // mode can inherit another mode's wash by accident.
  assert.equal(tokens.split('--ag-scope-bg:').length - 1, 4);
});
