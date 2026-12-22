/**
 * Unit tests for the primitives of scripts/check-pseudolocale.mjs (DESIGN.md 4.9 防回归).
 *
 * The gate is a CI script: it only speaks when someone runs it, and every decision it
 * makes — the DESIGN.md budget clause, the grapheme ruler, the filler-injection
 * invariant, the JSX flow verdict, the CSS overflow lexicon — is a regex or a character
 * walk that can rot silently while the summary line still prints. These tests run under
 * `npm test`, so the rot fails the ordinary suite instead of only a gate invocation
 * nobody ran: the fire and the no-fire direction of UNGUARDED_NOWRAP, the structural
 * spans the pseudo-locale must never mangle, and the agreement between the real
 * DESIGN.md clause and its parser are all pinned here as data.
 *
 * Fixtures are inline source strings and real stylesheets rather than fixture files on
 * disk: the test fs shim is read-only, and a fixture .tsx under src would be scanned by
 * check-i18n/check-styles as product code. Where a fixture must name a catalogue key it
 * names a REAL one — check-i18n also scans this directory, so a fabricated dotted key
 * at a translate-call position would fail that gate.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import * as gate from '../../../scripts/check-pseudolocale.mjs';

const designText = fs.readFileSync(path.resolve(import.meta.dirname, '../../../../DESIGN.md'), 'utf8');
const percent = gate.parseInflationPercent(designText);
const factor = 1 + percent / 100;
const stylesDir = path.resolve(import.meta.dirname, '../../../src/styles');
const policies = gate.classOverflowPolicies([path.join(stylesDir, 'stash.css'), path.join(stylesDir, 'diff-threeway.css')]);
const catalog = gate.loadCatalog();

test('the inflation budget comes from the DESIGN.md clause, and an unparseable clause refuses to run', () => {
  assert.equal(percent, 30);
  assert.equal(gate.parseInflationPercent('「防回归：布局允许 45.5% 文案膨胀。」'), 45.5);
  let message = '';
  try {
    gate.parseInflationPercent('布局允许文案膨胀（数字丢失）');
    assert.fail('a clause without a percent must abort the run');
  } catch (error) {
    message = String(error);
  }
  assert.match(message, /BUDGET_UNREADABLE/);
});

test('lengths are counted in graphemes, not code units or code points', () => {
  assert.equal(gate.countGraphemes('abc'), 3);
  assert.equal(gate.countGraphemes('é'), 1);
  assert.equal(gate.countGraphemes('\u{1F44D}\u{1F3FD}'), 1);
});

function assertBudget(value: string): void {
  const pseudo = gate.pseudoValue(value, factor);
  assert.equal(
    gate.countGraphemes(pseudo),
    Math.ceil(gate.countGraphemes(value) * factor) + 1,
    `exact inflation target for ${JSON.stringify(value)}`,
  );
}

test('every non-blank value reaches the budget; blank values are returned verbatim', () => {
  assertBudget('Show unchanged regions');
  assertBudget('{{count}} files');
  assertBudget('确认丢弃这些决定吗');
  assert.equal(gate.pseudoValue('   ', factor), '   ');
});

test('placeholders, tags, edge whitespace and zero-width runs survive the fill untouched', () => {
  const pseudo = gate.pseudoValue('{{count}} files and {{- extra}}', factor);
  assert.deepEqual(
    [...pseudo.matchAll(/\{\{[^{}]*\}\}/g)].map((m: RegExpExecArray) => m[0]),
    ['{{count}}', '{{- extra}}'],
  );
  const tagged = gate.pseudoValue('<b>bold</b>', factor);
  assert.ok(tagged.startsWith('<b>') && tagged.endsWith('</b>'));
  const spaced = gate.pseudoValue(' padded ', factor);
  assert.ok(spaced.startsWith(' ') && spaced.endsWith(' '));
  assert.equal(gate.pseudoValue('a\u200bb', factor).indexOf('\u200b'), 1);
  assert.equal(gate.pseudoValue('确认可用', factor), gate.pseudoValue('确认可用', factor));
  // The filler follows the dominant script so the ruler matches the copy being measured.
  assert.ok(gate.pseudoValue('确认可用', factor).includes('文'));
  assert.ok(!gate.pseudoValue('plain', factor).includes('文'));
});

const SITE_FIXTURE = [
  'export function Chip() {',
  '  const rows: Array<string> = [];',
  '  // <span className="ag-3way-count"> a commented tag never nests',
  '  return (',
  '    <div className="ag-3way-head">',
  '      <span className="ag-3way-count">{t("threeWay.showUnchanged")}</span>',
  '      <button title={t("threeWay.discardTitle")}>go</button>',
  '    </div>',
  '  );',
  '}',
].join('\n');

test('renderSites separates in-flow text from attribute copy and reports the container chain', () => {
  const sites = gate.renderSites(SITE_FIXTURE);
  assert.equal(sites.length, 2);
  assert.equal(sites[0].key, 'threeWay.showUnchanged');
  assert.equal(sites[0].verdict, 'text');
  assert.equal(sites[0].line, 6);
  // The commented phantom <span> and the generic Array<string> must not reach the chain.
  assert.deepEqual(sites[0].chain, ['ag-3way-head', 'ag-3way-count']);
  assert.equal(sites[1].key, 'threeWay.discardTitle');
  assert.equal(sites[1].verdict, 'attribute');
});

const POSITION_FIXTURE = [
  'export function useCopy(hints: string[]) {',
  '  hints.push(t("threeWay.discardBody"));',
  '  const cfg = { title: t("threeWay.discardTitle") };',
  '  return (',
  '    <div className="ag-3way-head">{hints.length > 0 ? t("threeWay.discardOk") : t("threeWay.showUnchanged")}</div>',
  '  );',
  '}',
].join('\n');

test('copy stored as a JS value or an object property is never read as flow text', () => {
  const sites = gate.renderSites(POSITION_FIXTURE);
  assert.deepEqual(
    sites.map((s: { key: string; verdict: string }) => s.verdict),
    ['value', 'property', 'text', 'text'],
  );
});

test('the CSS lexicon separates the guarded nowrap class from the unguarded one', () => {
  const guarded = policies.get('ag-stash-selector');
  assert.ok(guarded.nowrap);
  assert.ok(guarded.policies.includes('text-overflow'));
  assert.ok(guarded.policies.includes('clips'));
  const risk = policies.get('ag-stash-time');
  assert.ok(risk.nowrap);
  assert.deepEqual(risk.policies, []);
  // `.ag-3way-count` was the unguarded example until the toolbar labels got real
  // overflow policies; it stays pinned as the guarded reading of the shipped
  // stylesheet so a regression that drops the guard re-opens the finding.
  const nowGuarded = policies.get('ag-3way-count');
  assert.ok(nowGuarded.nowrap);
  assert.ok(nowGuarded.policies.includes('text-overflow'));
  // The toggle's own rule only says `white-space: nowrap`; the clip comes from
  // the child selector `.ag-3way-toggle > span`, which the lexicon still
  // attributes to the named class — the exact semantics the shipped guard and
  // `.ag-reflog-row > span` rely on.
  const childGuarded = policies.get('ag-3way-toggle');
  assert.ok(childGuarded.nowrap);
  assert.ok(childGuarded.policies.includes('clips'));
});

function site(key: string, verdict: string, chain: string[]): unknown {
  return { key, index: 0, line: 1, verdict, chain };
}

test('nowrap chrome with no declared policy fires; guarded, silenced and absent keys do not', () => {
  const firing = gate.analyzeSites(
    new Map([['src/Fire.tsx', [site('threeWay.showUnchanged', 'text', ['ag-stash-time'])]]]),
    policies,
    catalog,
    factor,
  );
  assert.equal(firing.findings.length, 1);
  assert.match(firing.findings[0], /^UNGUARDED_NOWRAP: threeWay\.showUnchanged — inflated /);
  assert.ok(firing.rows[0].policies.includes('none found'));

  const guarded = gate.analyzeSites(
    new Map([['src/Guard.tsx', [site('threeWay.showUnchanged', 'text', ['ag-stash-selector'])]]]),
    policies,
    catalog,
    factor,
  );
  assert.equal(guarded.findings.length, 0);
  assert.ok(guarded.rows[0].policies.includes('nowrap+policy'));

  const silenced = gate.analyzeSites(
    new Map([['src/Attr.tsx', [site('threeWay.showUnchanged', 'attribute', ['ag-stash-time'])]]]),
    policies,
    catalog,
    factor,
  );
  assert.equal(silenced.findings.length, 0);
  assert.ok(silenced.rows[0].policies.includes('attribute/library — not asserted'));

  const absent = gate.analyzeSites(
    new Map([['src/Absent.tsx', [site('nosuchkey', 'text', ['ag-stash-time'])]]]),
    policies,
    catalog,
    factor,
  );
  assert.equal(absent.findings.length, 0);
  assert.equal(absent.rows.length, 0);
});

test('plural stems are audited through their longest category — the truncation worst case', () => {
  const result = gate.analyzeSites(
    new Map([['src/Plural.tsx', [site('commit.fileCount', 'text', ['ag-stash-time'])]]]),
    policies,
    catalog,
    factor,
  );
  assert.equal(result.findings.length, 1);
  assert.match(result.findings[0], /^UNGUARDED_NOWRAP: commit\.fileCount — inflated /);
  const row = result.rows[0];
  assert.equal(row.base, gate.countGraphemes('{{count}} files'));
  assert.equal(row.inflated, Math.ceil(row.base * factor) + 1);
});
