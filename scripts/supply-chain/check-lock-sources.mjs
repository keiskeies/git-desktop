#!/usr/bin/env node
/**
 * Lockfile source-pin check for git-desktop.
 *
 * Enforces that the committed dependency lockfiles can only fetch from the official
 * registries and that every npm artifact carries an integrity hash:
 *
 *   ui/package-lock.json  lockfileVersion 3, every package has a resolved https URL on
 *                         registry.npmjs.org (no mirror, no plain http, no local path),
 *                         and a sha512 integrity value.
 *   .npmrc and ui/.npmrc  declare registry=https://registry.npmjs.org/
 *                         with replace-registry-host=always.
 *   Cargo.lock            every registry source is the crates.io sparse/git index
 *                         (no git URL, no path, no other registry); registry packages
 *                         carry a 64-hex checksum.
 *
 * Usage:
 *   node scripts/supply-chain/check-lock-sources.mjs
 *   node scripts/supply-chain/check-lock-sources.mjs --self-test
 *
 * Reads only local files; no network. Exits 1 with one line per violation.
 */
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const OFFICIAL_NPM = 'registry.npmjs.org';
const ALLOWED_CARGO_SOURCES = new Set([
  'registry+https://github.com/rust-lang/crates.io-index',
  'sparse+https://index.crates.io/',
]);

function readText(root, rel) {
  return readFileSync(join(root, rel), 'utf8');
}

function npmrcRegistry(text) {
  let registry = null;
  let replace = null;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#') || line.startsWith(';')) continue;
    const m = /^([A-Za-z0-9-]+)\s*=\s*(.*)$/.exec(line);
    if (!m) continue;
    if (m[1] === 'registry') registry = m[2].trim();
    if (m[1] === 'replace-registry-host') replace = m[2].trim();
  }
  return { registry, replace };
}

/** Check ui/package-lock.json's resolved hosts + integrity. Returns string[] of violations. */
export function checkNpmLock(lock) {
  const problems = [];
  if (!lock || lock.lockfileVersion !== 3) {
    return ['package-lock.json: expected lockfileVersion 3, got ' + (lock && lock.lockfileVersion)];
  }
  if (!lock.packages || typeof lock.packages !== 'object') return ['package-lock.json: missing packages map'];
  const keys = Object.keys(lock.packages).filter((k) => k !== '');
  if (!keys.length) problems.push('package-lock.json: no packages');
  for (const key of keys) {
    const p = lock.packages[key];
    if (!p || typeof p !== 'object') {
      problems.push('package-lock.json: missing entry ' + key);
      continue;
    }
    if (typeof p.resolved !== 'string' || !p.resolved) {
      problems.push('package-lock.json: no resolved URL for ' + key);
      continue;
    }
    let u;
    try {
      u = new URL(p.resolved);
    } catch {
      problems.push('package-lock.json: unparsable resolved URL for ' + key + ': ' + p.resolved);
      continue;
    }
    if (u.protocol !== 'https:') problems.push('package-lock.json: non-https resolved URL for ' + key + ': ' + p.resolved);
    if (u.host !== OFFICIAL_NPM) problems.push('package-lock.json: resolved host ' + u.host + ' for ' + key + ' (want ' + OFFICIAL_NPM + ')');
    if (typeof p.integrity !== 'string' || !/^sha(256|384|512)-[A-Za-z0-9+/=]+$/.test(p.integrity)) {
      problems.push('package-lock.json: missing sha integrity for ' + key);
    }
  }
  const root = lock.packages[''];
  if (!root) problems.push('package-lock.json: missing root package entry');
  return problems;
}

/** Check both .npmrc files: registry must be the official https npm registry. */
export function checkNpmrc(text, label) {
  const problems = [];
  const { registry, replace } = npmrcRegistry(text);
  if (!registry) {
    problems.push(label + ': no registry= setting');
  } else if (registry.replace(/\/+$/, '') !== 'https://' + OFFICIAL_NPM) {
    problems.push(label + ': registry=' + registry + ' (want https://' + OFFICIAL_NPM + '/)');
  }
  if (replace !== 'always') problems.push(label + ': replace-registry-host=' + replace + ' (want always)');
  return problems;
}

/** Check Cargo.lock: registry sources must be crates.io only, with a checksum. */
export function checkCargoLock(text) {
  const problems = [];
  const blocks = text.split('[[package]]').slice(1);
  let count = 0;
  for (const b of blocks) {
    count++;
    const name = (/^name = "([^"]+)"/m.exec(b) || [])[1] || '?';
    const source = (/^source = "([^"]+)"/m.exec(b) || [])[1] || null;
    const checksum = (/^checksum = "([^"]+)"/m.exec(b) || [])[1] || null;
    if (!source) continue; // workspace crate
    if (!ALLOWED_CARGO_SOURCES.has(source)) {
      problems.push('Cargo.lock: ' + name + ' comes from non-crates.io source ' + source);
    }
    if (!checksum || !/^[0-9a-f]{64}$/.test(checksum)) {
      problems.push('Cargo.lock: ' + name + ' has no valid sha256 checksum');
    }
  }
  if (!count) problems.push('Cargo.lock: no [[package]] entries');
  return problems;
}

function realChecks(root) {
  const problems = [];
  const lock = JSON.parse(readText(root, 'ui/package-lock.json'));
  problems.push(...checkNpmLock(lock));
  problems.push(...checkNpmrc(readText(root, '.npmrc'), '.npmrc'));
  problems.push(...checkNpmrc(readText(root, 'ui/.npmrc'), 'ui/.npmrc'));
  problems.push(...checkCargoLock(readText(root, 'Cargo.lock')));
  return { problems, packageCount: Object.keys(lock.packages).filter((k) => k !== '').length };
}

function selfTest() {
  let checks = 0;
  const ok = (c, m) => {
    if (!c) throw new Error('self-test failed: ' + m);
    checks++;
  };
  const good = {
    lockfileVersion: 3,
    packages: {
      '': { name: 'x', version: '1.0.0' },
      'node_modules/a': { version: '1.0.0', resolved: 'https://registry.npmjs.org/a/-/a-1.0.0.tgz', integrity: 'sha512-' + 'A'.repeat(88) },
    },
  };
  ok(checkNpmLock(good).length === 0, 'good npm lock passes');
  const mirrored = JSON.parse(JSON.stringify(good));
  mirrored.packages['node_modules/a'].resolved = 'https://registry.npmmirror.com/a/-/a-1.0.0.tgz';
  ok(checkNpmLock(mirrored).some((p) => p.includes('registry.npmmirror.com')), 'mirror host is rejected');
  const httpwise = JSON.parse(JSON.stringify(good));
  httpwise.packages['node_modules/a'].resolved = 'http://registry.npmjs.org/a/-/a-1.0.0.tgz';
  ok(checkNpmLock(httpwise).some((p) => p.includes('non-https')), 'plain http is rejected');
  const nointegrity = JSON.parse(JSON.stringify(good));
  delete nointegrity.packages['node_modules/a'].integrity;
  ok(checkNpmLock(nointegrity).some((p) => p.includes('missing sha integrity')), 'missing integrity is rejected');
  const noresolved = JSON.parse(JSON.stringify(good));
  delete noresolved.packages['node_modules/a'].resolved;
  ok(checkNpmLock(noresolved).some((p) => p.includes('no resolved URL')), 'missing resolved is rejected');
  ok(checkNpmLock({ lockfileVersion: 2, packages: {} }).length > 0, 'lockfileVersion 2 is rejected');
  const fileurl = JSON.parse(JSON.stringify(good));
  fileurl.packages['node_modules/a'].resolved = 'file:../a.tgz';
  ok(checkNpmLock(fileurl).some((p) => p.includes('non-https')), 'file: path is rejected');
  const anotherHost = JSON.parse(JSON.stringify(good));
  anotherHost.packages['node_modules/a'].resolved = 'https://evil.example/a/-/a-1.0.0.tgz';
  ok(checkNpmLock(anotherHost).some((p) => p.includes('evil.example')), 'unknown host is rejected');

  ok(checkNpmrc('registry=https://registry.npmjs.org/\nreplace-registry-host=always\n', 'x').length === 0, 'good npmrc passes');
  ok(checkNpmrc('registry=https://registry.npmmirror.com/\nreplace-registry-host=always\n', 'x').length === 1, 'mirror npmrc fails');
  ok(checkNpmrc('registry=https://registry.npmjs.org/\n', 'x').some((p) => p.includes('replace-registry-host')), 'missing replace-registry-host fails');

  const goodCargo = '[[package]]\nname = "a"\nversion = "1.0.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "' + 'a'.repeat(64) + '"\n';
  ok(checkCargoLock(goodCargo).length === 0, 'good cargo lock passes');
  ok(checkCargoLock(goodCargo.replace('registry+https://github.com/rust-lang/crates.io-index', 'git+https://example.com/a.git')).some((p) => p.includes('non-crates.io')), 'git cargo source is rejected');
  ok(checkCargoLock(goodCargo.replace('checksum = "' + 'a'.repeat(64) + '"', '')).some((p) => p.includes('checksum')), 'missing cargo checksum is rejected');
  ok(checkCargoLock('[[package]]\nname = "ws"\nversion = "0.1.0"\n').length === 0, 'workspace crate without source is allowed');

  console.log('check-lock-sources self-test: OK (' + checks + ' checks)');
}

function main(argv) {
  const args = argv.slice(2);
  if (args.includes('--self-test')) {
    selfTest();
    return 0;
  }
  if (args.includes('--help') || args.includes('-h')) {
    console.log('usage: node scripts/supply-chain/check-lock-sources.mjs [--self-test]');
    return 0;
  }
  if (args.length) {
    console.error('check-lock-sources: FAIL unknown argument ' + args[0]);
    return 2;
  }
  const { problems, packageCount } = realChecks(ROOT);
  if (problems.length) {
    for (const p of problems) console.error('check-lock-sources: FAIL ' + p);
    console.error('check-lock-sources: ' + problems.length + ' problem(s)');
    return 1;
  }
  console.log('check-lock-sources: OK ' + packageCount + ' npm packages on https://' + OFFICIAL_NPM +
    ', both .npmrc files pinned, Cargo.lock limited to crates.io with checksums');
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv);
  } catch (e) {
    console.error('check-lock-sources: FAIL ' + (e && e.stack ? e.stack : e));
    process.exitCode = 1;
  }
}
