#!/usr/bin/env node
/**
 * Supply-chain advisory gate for git-desktop.
 *
 * Runs (or consumes the JSON output of) cargo audit and npm audit, then requires every
 * reported vulnerability to be present in audit-baseline.json with a named owner, a
 * written reason, and an expiry date that has not passed. Any unregistered or expired
 * advisory fails the gate (exit 1). Cargo audit warnings (unmaintained / unsound / yanked)
 * are reported but do not fail: they are not exploitable vulnerabilities and are tracked
 * here only for visibility.
 *
 * Usage:
 *   node scripts/supply-chain/audit.mjs
 *   node scripts/supply-chain/audit.mjs --cargo-audit-json <file> --npm-audit-json <file>
 *   node scripts/supply-chain/audit.mjs --self-test
 *
 * In CI the script runs both tools itself: cargo audit needs the advisory database
 * (fetched automatically on first run, cargo audit >= 0.22 clones it to ~/.cargo/advisory-db)
 * and Rust 1.81+; npm audit talks to the npm registry.
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const BASELINE_PATH = join(ROOT, 'scripts', 'supply-chain', 'audit-baseline.json');
const TODAY_DEFAULT = new Date().toISOString().slice(0, 10);

function fail(message) {
  process.exitCode = 1;
  console.error('audit: FAIL ' + message);
}

function stripBom(text) {
  return text.replace(/^\uFEFF/, '');
}

function readJsonFile(path) {
  return JSON.parse(stripBom(readFileSync(path, 'utf8')));
}

function run(command, args, options) {
  const r = spawnSync(command, args, {
    encoding: 'utf8',
    maxBuffer: 128 * 1024 * 1024,
    ...options,
  });
  return r;
}

/** Run cargo audit --json in the repository root. Returns parsed JSON (exit 1 = vulns found is normal). */
function runCargoAudit() {
  const r = run('cargo', ['audit', '--file', 'Cargo.lock', '--json'], { cwd: ROOT });
  if (r.error) throw new Error('could not run cargo audit: ' + r.error.message);
  const text = stripBom((r.stdout || '').trim());
  if (!text.startsWith('{')) {
    throw new Error('cargo audit produced no JSON (exit ' + r.status + '): ' +
      ((r.stderr || '').trim().slice(0, 800) || text.slice(0, 800)));
  }
  const parsed = JSON.parse(text);
  if (!parsed.vulnerabilities || !Array.isArray(parsed.vulnerabilities.list)) {
    throw new Error('cargo audit JSON has no vulnerabilities.list');
  }
  if (r.status !== 0 && parsed.vulnerabilities.found === 0) {
    throw new Error('cargo audit exited ' + r.status + ' without reporting vulnerabilities: ' +
      (r.stderr || '').trim().slice(0, 800));
  }
  return parsed;
}

/** Run npm audit --json in ui/ against the public registry (offline caches still need the audit endpoint). */
function runNpmAudit() {
  const uiDir = join(ROOT, 'ui');
  // npm is npm.cmd on Windows; Node >= 20.12 refuses to spawn .cmd without a shell.
  // The argv is a static literal, so shell:true is safe here.
  const r = run('npm audit --json --registry=https://registry.npmjs.org/', [], { cwd: uiDir, shell: true });
  if (r.error) throw new Error('could not run npm audit: ' + r.error.message);
  const text = stripBom((r.stdout || '').trim());
  if (!text.startsWith('{')) {
    throw new Error('npm audit produced no JSON (exit ' + r.status + '): ' +
      ((r.stderr || '').trim().slice(0, 800) || text.slice(0, 800)));
  }
  const parsed = JSON.parse(text);
  if (!parsed.vulnerabilities || !parsed.metadata) throw new Error('npm audit JSON has unexpected shape');
  return parsed;
}

/** Map of npm package name -> installed version from ui/package-lock.json, for reporting. */
function npmVersions() {
  try {
    const lock = JSON.parse(readFileSync(join(ROOT, 'ui', 'package-lock.json'), 'utf8'));
    const out = new Map();
    for (const [key, p] of Object.entries(lock.packages || {})) {
      if (!key) continue;
      const name = key.slice(key.lastIndexOf('node_modules/') + 'node_modules/'.length);
      if (p.version) out.set(name, p.version);
    }
    return out;
  } catch {
    return new Map();
  }
}

/** Normalise cargo audit and npm audit output to [{ecosystem,id,package,version,title,url}]. */
export function collectAdvisories(cargoAudit, npmAudit, versions = new Map()) {
  const advisories = [];
  for (const v of cargoAudit.vulnerabilities.list || []) {
    const a = v.advisory || {};
    advisories.push({
      ecosystem: 'cargo',
      id: a.id || 'UNKNOWN',
      package: a.package || (v.package && v.package.name) || '?',
      version: (v.package && v.package.version) || '?',
      title: a.title || '(no title)',
      url: a.url || '',
    });
  }
  for (const [name, v] of Object.entries(npmAudit.vulnerabilities || {})) {
    for (const via of v.via || []) {
      if (typeof via !== 'object' || via === null) continue; // string via = transitive pointer
      const m = /GHSA-[0-9a-z-]+/i.exec(via.url || '');
      advisories.push({
        ecosystem: 'npm',
        id: m ? m[0].toUpperCase() : (via.source ? 'npm-source-' + via.source : 'UNKNOWN'),
        package: name,
        version: versions.get(name) || '?',
        title: via.title || '(no title)',
        url: via.url || '',
      });
    }
  }
  const seen = new Set();
  return advisories.filter((a) => {
    const k = a.ecosystem + ':' + a.id + ':' + a.package;
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

export function warningSummary(cargoAudit) {
  const out = {};
  for (const [kind, list] of Object.entries(cargoAudit.warnings || {})) {
    out[kind] = (list || []).map((w) => {
      const p = w.package || {};
      const id = w.advisory && w.advisory.id ? w.advisory.id : null;
      return { id, package: p.name + ' ' + p.version };
    });
  }
  return out;
}

/** Compare advisories to the baseline. Pure function so the self-test can drive it. */
export function evaluate(advisories, baseline, today) {
  if (!baseline || !Array.isArray(baseline.entries)) throw new Error('baseline: entries[] missing');
  const problems = [];
  const used = new Set();
  for (const entry of baseline.entries) {
    if (!entry.id || !entry.ecosystem || !entry.owner || !entry.reason || !entry.expires) {
      problems.push('baseline entry is missing id/ecosystem/owner/reason/expires: ' + JSON.stringify(entry));
    }
    if (!/^\d{4}-\d{2}-\d{2}$/.test(entry.expires || '')) {
      problems.push('baseline entry has invalid expiry (want YYYY-MM-DD): ' + entry.id);
    }
  }
  // Advisory ids are compared case-insensitively: npm audit URLs carry an upper-case GHSA id,
  // while the baseline is written in the canonical lower-case form (GHSA-xxxx-xxxx-xxxx).
  const norm = (eco, id) => (eco + ':' + id).toLowerCase();
  const byKey = new Map();
  for (const e of baseline.entries) byKey.set(norm(e.ecosystem, e.id), e);

  const unapproved = [];
  const expired = [];
  for (const a of advisories) {
    const e = byKey.get(norm(a.ecosystem, a.id));
    if (!e) {
      unapproved.push(a);
      continue;
    }
    used.add(norm(e.ecosystem, e.id));
    if (e.package !== a.package) {
      problems.push('baseline entry ' + e.id + ' names package ' + e.package + ' but the advisory is for ' + a.package);
    }
    if (e.expires < today) {
      expired.push(a);
    }
  }
  const stale = baseline.entries.filter((e) => !used.has(norm(e.ecosystem, e.id)));
  return { unapproved, expired, stale, problems };
}

function loadBaseline(path) {
  const b = readJsonFile(path);
  if (b.schemaVersion !== 1) throw new Error('baseline: unsupported schemaVersion ' + b.schemaVersion);
  return b;
}

function selfTest() {
  let checks = 0;
  const ok = (c, m) => {
    if (!c) throw new Error('self-test failed: ' + m);
    checks++;
  };
  const cargo = {
    vulnerabilities: {
      found: 1,
      count: 1,
      list: [{
        advisory: { id: 'RUSTSEC-2099-0001', package: 'badcrate', title: 'bad', url: 'https://example.invalid/a' },
        versions: { patched: ['>=2.0.0'] },
        package: { name: 'badcrate', version: '1.0.0' },
      }],
    },
    warnings: { unmaintained: [{ advisory: { id: 'RUSTSEC-2099-0002', title: 'unmaintained' }, package: { name: 'old', version: '0.1.0' } }], yanked: [{ advisory: null, package: { name: 'y', version: '1.0.0' } }] },
  };
  const npm = {
    vulnerabilities: {
      i18next: { name: 'i18next', severity: 'moderate', via: [{ source: 1, name: 'i18next', title: 'deepExtend', url: 'https://github.com/advisories/GHSA-aaaa-bbbb-cccc', range: '<2' }], range: '<2' },
    },
    metadata: { vulnerabilities: { total: 1 } },
  };
  const adv = collectAdvisories(cargo, npm);
  ok(adv.length === 2, 'collects one cargo + one npm advisory, got ' + adv.length);
  ok(adv.find((a) => a.ecosystem === 'npm').id === 'GHSA-AAAA-BBBB-CCCC', 'npm advisory id from GHSA url');
  ok(adv.find((a) => a.ecosystem === 'cargo').id === 'RUSTSEC-2099-0001', 'cargo advisory id');

  const baseline = { schemaVersion: 1, entries: [
    { id: 'RUSTSEC-2099-0001', ecosystem: 'cargo', package: 'badcrate', title: 'bad', owner: 'supplychain', reason: 'accepted', expires: '2099-12-31' },
    { id: 'GHSA-AAAA-BBBB-CCCC', ecosystem: 'npm', package: 'i18next', title: 'deepExtend', owner: 'supplychain', reason: 'accepted', expires: '2099-12-31' },
  ] };
  let r = evaluate(adv, baseline, '2026-12-23');
  ok(r.unapproved.length === 0 && r.expired.length === 0 && r.problems.length === 0, 'registered + unexpired passes');

  r = evaluate(adv, baseline, '2100-01-01');
  ok(r.expired.length === 2, 'expired entries are reported (' + r.expired.length + ')');

  r = evaluate(adv, { schemaVersion: 1, entries: baseline.entries.slice(0, 1) }, '2026-12-23');
  ok(r.unapproved.length === 1 && r.unapproved[0].id === 'GHSA-AAAA-BBBB-CCCC', 'unregistered advisory is reported');

  r = evaluate(adv, { schemaVersion: 1, entries: [] }, '2026-12-23');
  ok(r.unapproved.length === 2, 'empty baseline fails closed');

  const baddate = JSON.parse(JSON.stringify(baseline));
  baddate.entries[0].expires = 'tomorrow';
  r = evaluate(adv, baddate, '2026-12-23');
  ok(r.problems.some((p) => p.includes('invalid expiry')), 'malformed expiry is a problem');

  const wrongpkg = JSON.parse(JSON.stringify(baseline));
  wrongpkg.entries[0].package = 'othercrate';
  r = evaluate(adv, wrongpkg, '2026-12-23');
  ok(r.problems.some((p) => p.includes('names package othercrate')), 'package mismatch is a problem');

  const warnings = warningSummary(cargo);
  ok(warnings.unmaintained.length === 1 && warnings.unmaintained[0].id === 'RUSTSEC-2099-0002', 'warning summary keeps advisory id');
  ok(warnings.yanked.length === 1 && warnings.yanked[0].id === null, 'yanked warning without advisory id');

  // Expiry boundary: expires today is still allowed until the date passes.
  r = evaluate(adv, baseline, '2099-12-31');
  ok(r.expired.length === 0, 'entry expiring today is still valid');
  r = evaluate(adv, baseline, '2100-01-01');
  ok(r.expired.length === 2, 'entry valid through its expiry date, invalid the day after');

  console.log('audit self-test: OK (' + checks + ' checks)');
}

function printReport(advisories, warnings, baseline, result, today) {
  console.log('audit: ' + advisories.length + ' vulnerability advisory(ies) currently reported');
  for (const a of advisories) {
    const e = baseline.entries.find((x) => x.ecosystem === a.ecosystem && x.id.toLowerCase() === a.id.toLowerCase());
    const state = e ? (e.expires < today ? 'EXPIRED' : 'accepted') : 'UNREGISTERED';
    console.log('  [' + state + '] ' + a.ecosystem + ' ' + a.id + ' ' + a.package + '@' + a.version + ' - ' + a.title);
    if (e) console.log('      owner ' + e.owner + ', reason: ' + e.reason + ', expires ' + e.expires);
  }
  for (const [kind, list] of Object.entries(warnings)) {
    console.log('audit: cargo audit warning ' + kind + ': ' + list.length + (list.length
      ? ' (' + list.map((w) => (w.id ? w.id + ' ' : '') + w.package).join('; ') + ')' : ''));
  }
  if (result.stale.length) {
    console.log('audit: note - baseline entries not currently reported: ' +
      result.stale.map((e) => e.id).join(', '));
  }
  for (const p of result.problems) console.log('audit: baseline problem: ' + p);
}

function main(argv) {
  const args = argv.slice(2);
  if (args.includes('--self-test')) {
    selfTest();
    return 0;
  }
  if (args.includes('--help') || args.includes('-h')) {
    console.log('usage: node scripts/supply-chain/audit.mjs [--cargo-audit-json <file>] [--npm-audit-json <file>] [--baseline <file>] [--today YYYY-MM-DD] [--self-test]');
    return 0;
  }
  let cargoJson = null;
  let npmJson = null;
  let baselinePath = BASELINE_PATH;
  let today = TODAY_DEFAULT;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--cargo-audit-json') cargoJson = args[++i];
    else if (args[i] === '--npm-audit-json') npmJson = args[++i];
    else if (args[i] === '--baseline') baselinePath = args[++i];
    else if (args[i] === '--today') today = args[++i];
    else {
      console.error('audit: FAIL unknown argument ' + args[i]);
      return 2;
    }
  }
  const cargoAudit = cargoJson ? readJsonFile(resolve(cargoJson)) : runCargoAudit();
  const npmAudit = npmJson ? readJsonFile(resolve(npmJson)) : runNpmAudit();
  const baseline = loadBaseline(baselinePath);
  const advisories = collectAdvisories(cargoAudit, npmAudit, npmVersions());
  const warnings = warningSummary(cargoAudit);
  const result = evaluate(advisories, baseline, today);
  printReport(advisories, warnings, baseline, result, today);

  const npmTotal = npmAudit.metadata && npmAudit.metadata.vulnerabilities
    ? npmAudit.metadata.vulnerabilities.total : advisories.filter((a) => a.ecosystem === 'npm').length;
  console.log('audit: npm metadata vulnerabilities.total=' + npmTotal + ', cargo found=' +
    (cargoAudit.vulnerabilities.found ?? advisories.filter((a) => a.ecosystem === 'cargo').length));

  if (result.problems.length || result.unapproved.length || result.expired.length) {
    for (const a of result.unapproved) console.error('audit: FAIL unregistered advisory ' + a.ecosystem + ' ' + a.id + ' ' + a.package + ' - ' + a.title);
    for (const a of result.expired) console.error('audit: FAIL expired baseline entry for ' + a.ecosystem + ' ' + a.id + ' ' + a.package);
    for (const p of result.problems) console.error('audit: FAIL ' + p);
    return 1;
  }
  console.log('audit: OK ' + advisories.length + ' known advisory(ies) are baselined and unexpired');
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv);
  } catch (e) {
    console.error('audit: FAIL ' + (e && e.stack ? e.stack : e));
    process.exitCode = 1;
  }
}
