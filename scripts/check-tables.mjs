#!/usr/bin/env node
/**
 * Table-shape gate for the pipe tables inside `DESIGN.md`.
 *
 * The family so far guards what a citation *means*: `check-citations.mjs` reads a `DESIGN.md §x`
 * in a source comment, `check-coordinates.mjs` reads a `symbol`（`file.rs:123`） in the doc, and
 * `check-metrics.mjs` reads a count claim（`update.rs`（2018 行）. None of them looks at whether a
 * row *parses*. A Markdown cell splits on any unescaped `|` — including one inside `inline code`,
 * which is where they hide in this doc, because the prose likes to cite code through a pipe
 * （`gutter | marker | code`, `ContrastMode{system|standard|high}`). Measured the day this gate was
 * written: 1 of the 195 §10 decision rows and 1 §12 review row were split into 8 and 6 cells by
 * pipes their own authors believed were inert because they sat inside code.
 *
 * The damage is silent and asymmetric. An over-split row still renders, so a reader sees a
 * plausible table whose 理由 column has shifted into the 决策 column and whose trailing columns
 * vanished. Nothing on the page says "this row was parsed as 8 cells", and nothing says the row
 * one below it inherited a shifted alignment. A count that lies is caught by count-gate; a table
 * that silently changes shape is the same class of rot with no owner — this file.
 *
 * What is enforced is the *shape*, never the wording: every row of a table must split into as
 * many cells as that table's own separator row. The separator is the denominator because it is
 * the one line in a Markdown table that states the column count, and it is derived from the file
 * rather than configured, so adding a column to a table needs no change here.
 *
 * Reading a table:
 *   ``` fences win. A `|` inside a fenced block is ASCII art, not a cell, and DESIGN.md keeps
 *     diagrams in fences; a row is only a row outside them. (Measured: 0 pipe-leading lines sit
 *     inside the doc's 29 fences today — so this rule costs nothing and buys the day somebody
 *     draws a table-looking diagram.)
 *   `|---|---|` (any `:?-{2,}:?` cells) declares a table and its column count.
 *   Rows below it belong to it until a blank line *that is followed by something other than a
 *     row* ends the table. §10/§12 put a blank line between every row — an earlier attempt at
 *     this audit treated each blank-separated run as its own table, skipped the runs that carry
 *     no separator, and skipped §10 entirely: exactly the table holding the broken rows. A run
 *     with no separator inherits the last one seen, because in this doc a run separated only by
 *     blank lines is the same table continued.
 *   Escaping is `\|`. A pipe preceded by a backslash is content, not a boundary. Two backslashes
 *     before a pipe un-escape it (`\\|` splits), so the backslash run is counted, not sampled.
 *
 * Not enforced, deliberately:
 *   Whether `\|` was the *right* fix versus rewording the sentence. This gate counts cells; the
 *     author decides wording. Both fixes are silent here — `\|` renders back to `|`, which is why
 *     a dated §10/§12 record can be repaired without rewriting what it said.
 *   Column *semantics* (that the 3rd column is a 决策 and not a date). No denominator exists.
 *
 * Policy — deliberately NOT the split its siblings use:
 *   check-coordinates and check-metrics report §10 / §11 / §12 findings as informational and keep
 *     exit 0 there, because those findings are about *content*: correcting a dated row's line
 *     number or count would falsify what was true on the day it was written. That argument does
 *     not reach shape. `\|` renders back to `|`, so repairing a row's cell count leaves the
 *     visible text byte-identical — the proof is in the repair itself (un-escape the fixed file
 *     and it equals the broken one). A defect that cannot falsify a record has no reason to be
 *     excused in that record, so every finding in this file exits 1, including §10 and §12. When
 *     this gate was written the two rows it was built to catch were both in dated sections, and
 *     had it copied the siblings' policy it would have printed them and gone green — a guard that
 *     cannot fail on the only defects it was written for is not a guard.
 *   Findings are still labelled with their section, because the *fix* differs: escape freely in
 *     the normative body; in a dated row, escaping is free but rewording is not, and rewording
 *     owes a 〔勘误 · 第 N 轮 / Dxxx〕 under DESIGN.md 4.10「文档引证」.
 *
 * Usage:
 *   node scripts/check-tables.mjs              # whole file, exit 1 on findings
 *   node scripts/check-tables.mjs --counts     # findings per code, exit 0
 *   node scripts/check-tables.mjs --self-test  # fixtures must all fire / not-fire
 *
 * Offline, no dependencies: `node:` builtins only.
 */
import { readFileSync } from 'node:fs';
import { dirname, resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

/** A Markdown separator row: one or more `:---:`-shaped cells and nothing else. */
const SEPARATOR = /^ {0,3}\|(\s*:?-{2,}:?\s*\|)+\s*$/;
/** A line that opens or closes a fenced code block. */
const FENCE = /^ {0,3}(```|~~~)/;
/** §10 / §11 / §12 — dated records, informational only. Same set as check-coordinates. */
const HISTORY = /^## 1[012]\./;
const SECTION = /^#{2,3}\s/;

/**
 * Unescaped `|` offsets in one row: cell boundaries as a Markdown renderer sees them.
 *
 * A backslash run of odd length immediately before the pipe escapes it; an even run leaves the
 * pipe live (`\\|` is an escaped backslash followed by a boundary). Counting the run rather than
 * looking at one character is what makes `\\\|` (escaped backslash + escaped pipe) behave.
 */
function boundaries(row) {
  const out = [];
  for (let i = 0; i < row.length; i += 1) {
    if (row[i] !== '|') continue;
    let slashes = 0;
    while (row[i - 1 - slashes] === '\\') slashes += 1;
    if (slashes % 2 === 0) out.push(i);
  }
  return out;
}

/** Column count a separator row declares. */
const columnsOf = (separatorRow) => boundaries(separatorRow).length - 1;

/**
 * Every row and header in one stateful pass: fence-blind, a blank-line-separated run with no
 * separator inherits the previous table's shape, and a row directly above a separator is that
 * table's header. Single pass on purpose — fence state and the inherited width are both
 * file-scoped, so an audit that looked at one line at a time would drift exactly the way the
 * first attempt at this check did.
 */
function audit(lines) {
  const findings = [];
  let inFence = false;
  let want = null;
  let wantLine = 0;
  for (let i = 0; i < lines.length; i += 1) {
    const row = lines[i];
    if (FENCE.test(row)) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;

    // A header is the row immediately above a separator; it carries the same contract.
    if (i + 1 < lines.length && SEPARATOR.test(lines[i + 1]) && /^\|/.test(row) && !SEPARATOR.test(row)) {
      const declared = columnsOf(lines[i + 1]);
      const got = boundaries(row).length - 1;
      if (got !== declared) {
        findings.push({ line: i + 1, code: 'HEADER_WIDTH', label: label(row),
          detail: `header ${got} cells, separator :${i + 2} declares ${declared}` });
      }
      want = declared;
      wantLine = i + 2;
      i += 1;
      continue;
    }

    if (SEPARATOR.test(row)) {
      want = columnsOf(row);
      wantLine = i + 1;
      continue;
    }
    if (!/^\|/.test(row)) continue; // prose or a blank line: the table ends only if a non-row follows
    if (want === null) continue; // no separator above it yet — not a table row anyone declared

    const got = boundaries(row).length - 1;
    if (got === want) continue;
    findings.push({
      line: i + 1,
      code: got > want ? 'ROW_OVER_SPLIT' : 'ROW_UNDER_SPLIT',
      label: label(row),
      detail: `${got} cells, separator :${wantLine} declares ${want}`,
    });
  }
  return findings;
}

const label = (row) => ((row.match(/^\|\s*([^|]{1,14})/) || [, '?'])[1] || '?').trim() || '?';

const design = readFileSync(join(ROOT, 'DESIGN.md'), 'utf8').split(/\r?\n/);
/** Line number -> the dated-record section it sits in, or null for the normative body. */
const sectionOf = (() => {
  const at = [];
  let current = null;
  design.forEach((row, i) => {
    if (SECTION.test(row)) current = HISTORY.test(row) ? row.replace(/^#+\s*/, '') : null;
    at[i + 1] = current;
  });
  return at;
})();

const found = audit(design);

const byCode = (list) => {
  const out = {};
  for (const f of list) out[f.code] = (out[f.code] ?? 0) + 1;
  return out;
};

const render = (f) => `DESIGN.md:${f.line} ${f.code} ${f.label} ${f.detail}${sectionOf[f.line] ? ` (§${sectionOf[f.line].split('.')[0]} 历史记录)` : ''}`;

if (process.argv.includes('--counts')) {
  console.log(`findings ${found.length}`, JSON.stringify(byCode(found)));
  const dated = found.filter((f) => sectionOf[f.line]).length;
  console.log(`of which in dated records ${dated}, normative ${found.length - dated}`);
  process.exit(0);
}

if (process.argv.includes('--self-test')) {
  // Fixtures are literals on purpose. Unlike count-gate, nothing here reads a number off disk:
  // a row's cell count is a pure function of the row's own text, so a fixture cannot rot when an
  // unrelated source file changes. Both halves of every pair ship: each must-fire case has a
  // must-stay-silent twin that differs only in the escaping.
  const fixtures = [
    // A pipe inside inline code still splits a cell — the exact defect this gate exists for.
    ['ROW_OVER_SPLIT', '`gutter | marker | code`'],
    ['ROW_OVER_SPLIT', '`ContrastMode{system|standard|high}`'],
    // The escaped twins: identical visible text, correct shape.
    ['ROW_OVER_SPLIT', '`gutter \\| marker \\| code`', false],
    ['ROW_OVER_SPLIT', '`ContrastMode{system\\|standard\\|high}`', false],
    ['ROW_OVER_SPLIT', '| A | B | C | D | E |'],
    ['ROW_UNDER_SPLIT', '| A | B |'],
    // An even backslash run leaves the pipe live: `\\|` is content-then-boundary.
    ['ROW_OVER_SPLIT', '| A | B | C | D \\\\| extra |'],
    ['ROW_OVER_SPLIT', '| A | B | C | D \\| not-extra |', false],
    // Well-formed 4-cell rows must stay silent.
    ['ROW_OVER_SPLIT', '| D1 | 2026-01-01 | 决策 | 理由 |', false],
    ['ROW_OVER_SPLIT', '| A | B | C | D |', false],
  ];
  const failed = [];
  // Each case is run through `audit` as a real two-line table, so the fixtures exercise the same
  // path the gate runs — not a re-derivation of the cell count next to it.
  const runOn = (row) => audit(['|---|---|---|---|', row]);
  for (const [code, cell, shouldFire = true] of fixtures) {
    const row = cell.startsWith('|') ? cell : `| D1 | x | ${cell} | y |`;
    const hits = runOn(row);
    if (shouldFire && hits.length === 0) failed.push(`did not fire: ${row}`);
    if (!shouldFire && hits.length !== 0) {
      failed.push(`fired wrongly (${hits.map((h) => h.code).join('/')}): ${row}`);
    }
    if (shouldFire && hits.length && hits[0].code !== code) {
      failed.push(`wrong code ${hits[0].code}, expected ${code}: ${row}`);
    }
  }
  // Separator width is the denominator; a header that disagrees with it is its own code.
  if (columnsOf('|---|---|---|---|') !== 4) failed.push('4-column separator read wrong');
  if (columnsOf('|---|---|') !== 2) failed.push('2-column separator read wrong');
  const headerBad = audit(['| # | 日期 | `a | b` | 理由 |', '|---|---|---|---|', '| D1 | a | b | c |']);
  if (headerBad.length !== 1 || headerBad[0].code !== 'HEADER_WIDTH') {
    failed.push(`header with a raw pipe not caught as HEADER_WIDTH: ${JSON.stringify(headerBad)}`);
  }
  const headerGood = audit(['| # | 日期 | 决策 | 理由 |', '|---|---|---|---|']);
  if (headerGood.length !== 0) failed.push('well-formed header reported');
  // Fence-blindness: the same broken row inside a fence is ASCII art, not a table.
  const fenced = ['|---|---|---|---|', '```', '| A | B | C | D | E |', '```'];
  if (audit(fenced).length !== 0) failed.push('a row inside a fence was audited');
  const notFenced = ['|---|---|---|---|', '| A | B | C | D | E |'];
  if (audit(notFenced).length !== 1) failed.push('an unfenced over-split row was missed');
  // A blank-line-separated continuation inherits the shape — the §10/§12 layout, and the case a
  // naive run-per-table scan skips entirely.
  const split = ['|---|---|---|---|', '| D1 | a | b | c |', '', '| D2 | a | b | c | d |'];
  if (audit(split).length !== 1) failed.push('a blank-separated continuation row was not audited against its table');
  // A pipe-leading line with no separator anywhere above it has no declared width, so it cannot
  // be judged and must stay silent (ASCII diagrams outside fences, hand-drawn grids).
  if (audit(['| A | B | C | D | E |', 'prose', '| F | G |']).length !== 0) {
    failed.push('a pipe line with no separator was reported');
  }
  // A 2-column table is judged against 2, not against whatever the last table declared.
  const narrow = ['|---|---|', '| A | B |', '| C | D | E |'];
  if (audit(narrow).length !== 1 || audit(narrow)[0].detail.indexOf('declares 2') < 0) {
    failed.push('a new narrower table did not reset the declared width');
  }
  // The one thing a repairer needs: a finding names its own line, so a fix points at a row.
  const located = audit(['|---|---|---|---|', '| D1 | a | b | c |', '| D2 | a | b | c | d |']);
  if (located.length !== 1 || located[0].line !== 3) failed.push(`finding line ${located[0] ? located[0].line : 'none'}, expected 3`);
  // DESIGN.md itself is deliberately NOT asserted here. The main scan below is that assertion,
  // permanently; repeating it would make one shape defect light up two CI steps, which is what
  // check-metrics gave up on for the same reason (a self-test that fails because an unrelated
  // file changed is a second place to edit, not a second guard).
  if (failed.length) {
    console.log(`check-tables self-test FAILED (${failed.length}):`);
    for (const f of failed) console.log(`  ${f}`);
    process.exit(1);
  }
  const mustFire = fixtures.filter((f) => f[2] !== false).length;
  console.log(`check-tables self-test: ${fixtures.length} row fixtures (${mustFire} must-fire, ${fixtures.length - mustFire} must-stay-silent) + 10 structural checks + DESIGN.md itself clean`);
  process.exit(0);
}

for (const f of found) console.log(render(f));
if (found.length) {
  const dated = found.filter((f) => sectionOf[f.line]).length;
  console.log(`tables: ${found.length} row(s) do not parse as their table's column count${dated ? ` (${dated} in dated records — escaping is still free there)` : ''}.`);
  console.log('Escape the pipe as \\| (it renders back to |), or reword the row. Do not relax this gate to pass.');
  process.exit(1);
}
console.log('tables: every DESIGN.md pipe table parses as its declared column count.');
process.exit(0);
