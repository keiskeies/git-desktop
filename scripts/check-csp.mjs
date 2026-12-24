#!/usr/bin/env node
/**
 * Content-Security-Policy gate for the Tauri shell (D7).
 *
 * The desktop webview can call 93 #[tauri::command] handlers that read and write git
 * repositories and the filesystem, and src-tauri/tauri.conf.json used to ship "csp": null.
 * An injected script (a rendered diff, a clipped patch, a compromised dependency) would have
 * had full IPC authority with no origin restriction. This gate pins the strict policy now in
 * app.security.csp and fails the tree if it is loosened, dropped, duplicated in ui/index.html,
 * or silently voided by Tauri's build-time CSP rewriting.
 *
 * The allowlist is the measured minimum for this UI:
 *   script-src  'self'                  bundled module only; no inline script, no eval, no CDN.
 *   style-src   'self' 'unsafe-inline'  antd 5 CSS-in-JS inserts <style> at runtime and the
 *                                       app uses inline style props; both need unsafe-inline.
 *                                       No StyleProvider/nonce exists, so dropping it breaks every
 *                                       antd component.
 *   img-src     'self' blob:            ImageDiffView renders URL.createObjectURL blobs in <img>.
 *                                       No data:, http(s): or asset: image source is used.
 *   font-src    'self'                  no @font-face and no remote font is referenced.
 *   connect-src ipc: http://ipc.localhost
 *                                       Tauri v2 invoke() is fetch() to the IPC protocol:
 *                                       http://ipc.localhost/<cmd> on Windows, ipc://localhost on
 *                                       other platforms. No http(s), ws(s) or EventSource fetch
 *                                       exists in ui/src.
 *   object-src / frame-src / worker-src / media-src / manifest-src 'none', base-uri /
 *   form-action / frame-ancestors 'none' -- none are used, so they are closed instead of
 *   falling back to default-src. Every other directive is rejected so a typo such as
 *   script-src-elem cannot quietly reopen script-src.
 *
 * dangerousDisableAssetCspModification: ["style-src"] is required, not a relaxation: Tauri
 * appends a nonce/hash to style-src when it sees an inline <style> (or the isolation pattern).
 * Under CSP3 a nonce/hash in a directive makes the browser IGNORE unsafe-inline there, which
 * would block antd runtime styles. script-src stays protected by Tauri's own injection.
 *
 * Deliberately not checked here:
 *   - Runtime WebView2 behaviour (needs a rebuild and a manual smoke; this gate is static).
 *   - Desktop tauri dev: it loads the Vite devUrl directly and Tauri only applies csp/devCsp
 *     to embedded assets, so the dev server page receives no Tauri-injected CSP. Follow-up:
 *     a dev-only CSP meta plugin in ui/vite.config.ts (owned by the UI task).
 *   - Whether the 93 commands validate their own inputs (outside D7 scope).
 *
 * Usage:
 *   node scripts/check-csp.mjs               # audit the real config, exit 1 on findings
 *   node scripts/check-csp.mjs --self-test   # every rule fires on a fixture, quiet cases stay quiet
 *
 * Offline, no dependencies: node: builtins only.
 */
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CONF_PATH = join(ROOT, 'src-tauri', 'tauri.conf.json');
const INDEX_PATH = join(ROOT, 'ui', 'index.html');

/** The only sources each directive may carry. Order-insensitive; everything else is a finding. */
const STRICT = new Map([
  ['default-src', ["'self'"]],
  ['script-src', ["'self'"]],
  ['style-src', ["'self'", "'unsafe-inline'"]],
  ['img-src', ["'self'", 'blob:']],
  ['font-src', ["'self'"]],
  ['connect-src', ['ipc:', 'http://ipc.localhost']],
  ['object-src', ["'none'"]],
  ['frame-src', ["'none'"]],
  ['worker-src', ["'none'"]],
  ['media-src', ["'none'"]],
  ['manifest-src', ["'none'"]],
  ['base-uri', ["'none'"]],
  ['form-action', ["'none'"]],
  ['frame-ancestors', ["'none'"]],
]);

/** Every code auditConfig() can emit; the self-test proves each one has a must-fire fixture. */
const CODES = [
  'CSP_MISSING',
  'CSP_MALFORMED',
  'CSP_EMPTY_DIRECTIVE',
  'CSP_WILDCARD',
  'DIRECTIVE_MISSING',
  'DIRECTIVE_UNSAFE',
  'DIRECTIVE_UNEXPECTED',
  'CSP_MODIFICATION_MISSING',
  'CSP_MODIFICATION_UNSAFE',
  'DEV_CSP_LOOSE',
  'ASSET_PROTOCOL_UNCOVERED',
  'INDEX_META_CSP',
  'INDEX_INLINE_SCRIPT',
  'INDEX_INLINE_STYLE',
  'INDEX_EVENT_HANDLER',
];

/** Order/whitespace-insensitive text form used only to compare csp against devCsp. */
function canonicalPolicy(csp) {
  if (typeof csp !== 'string') return '';
  return csp
    .split(';')
    .map((part) => part.trim())
    .filter(Boolean)
    .map((part) => {
      const tokens = part.split(/\s+/);
      const name = tokens.shift().toLowerCase();
      return name + ' ' + tokens.sort().join(' ');
    })
    .sort()
    .join('; ');
}

function sameSet(a, b) {
  if (a.length !== b.length) return false;
  const seen = new Set(a);
  return b.every((token) => seen.has(token));
}

function auditPolicy(csp) {
  const findings = [];
  if (typeof csp !== 'string' || csp.trim() === '') {
    return { directives: new Map(), findings: [{ code: 'CSP_MISSING', detail: 'app.security.csp is missing, null or empty' }] };
  }
  const directives = new Map();
  for (const raw of csp.split(';')) {
    const clause = raw.trim();
    if (!clause) continue;
    const tokens = clause.split(/\s+/);
    const name = tokens.shift().toLowerCase();
    if (!/^[a-z][a-z0-9-]*$/.test(name)) {
      findings.push({ code: 'CSP_MALFORMED', detail: 'bad directive name: ' + JSON.stringify(name) });
      continue;
    }
    if (directives.has(name)) findings.push({ code: 'CSP_MALFORMED', detail: 'duplicate directive: ' + name });
    if (!tokens.length) {
      findings.push({ code: 'CSP_EMPTY_DIRECTIVE', detail: name + ' has no source list' });
      continue;
    }
    for (const token of tokens) {
      if (token.includes('*')) findings.push({ code: 'CSP_WILDCARD', detail: name + ' has wildcard source ' + JSON.stringify(token) });
    }
    directives.set(name, tokens);
  }
  for (const [name, expected] of STRICT) {
    const got = directives.get(name);
    if (!got) {
      findings.push({ code: 'DIRECTIVE_MISSING', detail: name + ' missing; required: ' + expected.join(' ') });
      continue;
    }
    if (!sameSet(got, expected)) {
      findings.push({ code: 'DIRECTIVE_UNSAFE', detail: name + ' is [' + got.join(' ') + ']; must be exactly [' + expected.join(' ') + ']' });
    }
  }
  for (const name of directives.keys()) {
    if (!STRICT.has(name)) findings.push({ code: 'DIRECTIVE_UNEXPECTED', detail: name + ' is not in the gate allowlist' });
  }
  return { directives, findings };
}

function auditIndex(html) {
  const findings = [];
  for (const m of html.matchAll(/<meta\b[^>]*>/gi)) {
    if (/http-equiv\s*=\s*["']?\s*content-security-policy/i.test(m[0])) {
      findings.push({ code: 'INDEX_META_CSP', detail: 'ui/index.html carries a meta CSP; the policy lives only in tauri.conf.json' });
    }
  }
  for (const m of html.matchAll(/<script\b[^>]*>/gi)) {
    if (!/\bsrc\s*=/i.test(m[0])) findings.push({ code: 'INDEX_INLINE_SCRIPT', detail: 'ui/index.html has an inline script; script-src is exactly self' });
  }
  if (/<style\b/i.test(html)) {
    findings.push({ code: 'INDEX_INLINE_STYLE', detail: 'ui/index.html has an inline style block; the only style allowance is for antd runtime styles' });
  }
  for (const m of html.matchAll(/<[a-z][a-z0-9-]*\b[^>]*>/gi)) {
    if (/\son[a-z]+\s*=/i.test(m[0])) {
      findings.push({ code: 'INDEX_EVENT_HANDLER', detail: 'inline event handler is blocked by script-src self: ' + m[0].slice(0, 60) });
    }
  }
  return findings;
}

function auditConfig(conf, indexHtml) {
  const findings = [];
  const sec = conf && conf.app && conf.app.security;
  if (!sec || typeof sec !== 'object') {
    findings.push({ code: 'CSP_MISSING', detail: 'app.security is missing from tauri.conf.json' });
  } else {
    findings.push(...auditPolicy(sec.csp).findings);
    const flag = sec.dangerousDisableAssetCspModification !== undefined
      ? sec.dangerousDisableAssetCspModification
      : sec['dangerous-disable-asset-csp-modification'];
    if (flag === undefined) {
      findings.push({ code: 'CSP_MODIFICATION_MISSING', detail: 'dangerousDisableAssetCspModification must be ["style-src"] (a style nonce/hash would void unsafe-inline)' });
    } else if (!Array.isArray(flag) || flag.length !== 1 || flag[0] !== 'style-src') {
      findings.push({ code: 'CSP_MODIFICATION_UNSAFE', detail: 'dangerousDisableAssetCspModification is ' + JSON.stringify(flag) + '; must be exactly ["style-src"] (script-src stays protected)' });
    }
    const ap = sec.assetProtocol !== undefined ? sec.assetProtocol : sec['asset-protocol'];
    if (ap && ap.enable === true) {
      findings.push({ code: 'ASSET_PROTOCOL_UNCOVERED', detail: 'assetProtocol.enable is true but the CSP has no asset: source; disable it or extend the gate deliberately' });
    }
    const devCsp = sec.devCsp !== undefined ? sec.devCsp : sec['dev-csp'];
    if (devCsp !== undefined && devCsp !== null) {
      const same = typeof devCsp === 'string' && canonicalPolicy(devCsp) === canonicalPolicy(sec.csp);
      if (!same) findings.push({ code: 'DEV_CSP_LOOSE', detail: 'devCsp is set and differs from csp; it may not relax the policy' });
    }
  }
  findings.push(...auditIndex(indexHtml));
  return findings;
}

// ---- self-test helpers ----------------------------------------------------------------

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

function setDirective(conf, name, value) {
  const parts = conf.app.security.csp
    .split(';')
    .map((part) => part.trim())
    .filter(Boolean)
    .filter((part) => part.split(/\s+/)[0].toLowerCase() !== name);
  parts.push((name + ' ' + value).trim());
  conf.app.security.csp = parts.join('; ');
  return conf;
}

function dropDirective(conf, name) {
  conf.app.security.csp = conf.app.security.csp
    .split(';')
    .map((part) => part.trim())
    .filter(Boolean)
    .filter((part) => part.split(/\s+/)[0].toLowerCase() !== name)
    .join('; ');
  return conf;
}

function selfTest() {
  const base = JSON.parse(readFileSync(CONF_PATH, 'utf8'));
  const html = readFileSync(INDEX_PATH, 'utf8');
  const failures = [];
  const baseline = auditConfig(clone(base), html);
  if (baseline.length) failures.push('real config is not clean: ' + baseline.map((f) => f.code).join(', '));

  const cases = [
    ['csp null', (c) => { c.app.security.csp = null; }, 'CSP_MISSING'],
    ['csp empty string', (c) => { c.app.security.csp = ''; }, 'CSP_MISSING'],
    ['csp key removed', (c) => { delete c.app.security.csp; }, 'CSP_MISSING'],
    ['duplicate script-src', (c) => { c.app.security.csp += "; script-src 'self'"; }, 'CSP_MALFORMED'],
    ['object-src without sources', (c) => setDirective(c, 'object-src', ''), 'CSP_EMPTY_DIRECTIVE'],
    ['img-src wildcard', (c) => setDirective(c, 'img-src', "'self' blob: *"), 'CSP_WILDCARD'],
    ['frame-ancestors removed', (c) => dropDirective(c, 'frame-ancestors'), 'DIRECTIVE_MISSING'],
    ['script-src gains unsafe-inline', (c) => setDirective(c, 'script-src', "'self' 'unsafe-inline'"), 'DIRECTIVE_UNSAFE'],
    ['script-src gains unsafe-eval', (c) => setDirective(c, 'script-src', "'self' 'unsafe-eval'"), 'DIRECTIVE_UNSAFE'],
    ['script-src gains data:', (c) => setDirective(c, 'script-src', "'self' data:"), 'DIRECTIVE_UNSAFE'],
    ['style-src loses unsafe-inline', (c) => setDirective(c, 'style-src', "'self'"), 'DIRECTIVE_UNSAFE'],
    ['style-src gains https:', (c) => setDirective(c, 'style-src', "'self' 'unsafe-inline' https:"), 'DIRECTIVE_UNSAFE'],
    ['img-src loses blob:', (c) => setDirective(c, 'img-src', "'self'"), 'DIRECTIVE_UNSAFE'],
    ['connect-src loses ipc:', (c) => setDirective(c, 'connect-src', 'http://ipc.localhost'), 'DIRECTIVE_UNSAFE'],
    ['connect-src loses http://ipc.localhost', (c) => setDirective(c, 'connect-src', 'ipc:'), 'DIRECTIVE_UNSAFE'],
    ['connect-src gains ws:', (c) => setDirective(c, 'connect-src', 'ipc: http://ipc.localhost ws:'), 'DIRECTIVE_UNSAFE'],
    ['unexpected script-src-elem', (c) => { c.app.security.csp += "; script-src-elem 'self' 'unsafe-inline'"; }, 'DIRECTIVE_UNEXPECTED'],
    ['dangerous flag removed', (c) => { delete c.app.security.dangerousDisableAssetCspModification; }, 'CSP_MODIFICATION_MISSING'],
    ['dangerous flag true', (c) => { c.app.security.dangerousDisableAssetCspModification = true; }, 'CSP_MODIFICATION_UNSAFE'],
    ['dangerous flag script-src', (c) => { c.app.security.dangerousDisableAssetCspModification = ['script-src']; }, 'CSP_MODIFICATION_UNSAFE'],
    ['asset protocol enabled', (c) => { c.app.security.assetProtocol = { enable: true }; }, 'ASSET_PROTOCOL_UNCOVERED'],
    ['loose devCsp', (c) => { c.app.security.devCsp = "default-src * 'unsafe-inline' 'unsafe-eval'"; }, 'DEV_CSP_LOOSE'],
  ];

  const firedCodes = new Set();
  for (const [label, mutate, code] of cases) {
    const candidate = clone(base);
    mutate(candidate);
    const got = auditConfig(candidate, html);
    firedCodes.add(code);
    if (!got.some((f) => f.code === code)) {
      failures.push(label + ': expected ' + code + ', got [' + (got.map((f) => f.code).join(', ') || 'clean') + ']');
    }
  }

  const indexCases = [
    ['meta CSP added', html.replace('</head>', '<meta http-equiv="Content-Security-Policy" content="default-src *" />\n</head>'), 'INDEX_META_CSP'],
    ['inline script added', html.replace('</body>', '<script>alert(1)</script>\n</body>'), 'INDEX_INLINE_SCRIPT'],
    ['inline style block added', html.replace('</head>', '<style>body{color:red}</style>\n</head>'), 'INDEX_INLINE_STYLE'],
    ['inline event handler added', html.replace('<div id="root"></div>', '<div id="root" onclick="boom()"></div>'), 'INDEX_EVENT_HANDLER'],
  ];
  for (const [label, mutated, code] of indexCases) {
    const got = auditConfig(clone(base), mutated);
    firedCodes.add(code);
    if (!got.some((f) => f.code === code)) {
      failures.push(label + ': expected ' + code + ', got [' + (got.map((f) => f.code).join(', ') || 'clean') + ']');
    }
  }

  const quiet = [
    ['style-src source order swapped', (c) => setDirective(c, 'style-src', "'unsafe-inline' 'self'")],
    ['multi-line policy whitespace', (c) => { c.app.security.csp = c.app.security.csp.replace(/; /g, ';\n  '); }],
    ['devCsp identical up to order', (c) => { c.app.security.devCsp = c.app.security.csp.split('; ').reverse().join('; '); }],
  ];
  for (const [label, mutate] of quiet) {
    const candidate = clone(base);
    mutate(candidate);
    const got = auditConfig(candidate, html);
    if (got.length) failures.push(label + ': must stay silent, fired [' + got.map((f) => f.code).join(', ') + ']');
  }
  const styleAttr = html.replace('<div id="root"></div>', '<div id="root" style="color:red"></div>');
  if (auditConfig(clone(base), styleAttr).length) failures.push('inline style attribute on index.html: must stay silent');

  const missingCodes = CODES.filter((code) => !firedCodes.has(code));
  if (missingCodes.length) failures.push('codes without a must-fire fixture: ' + missingCodes.join(', '));

  if (failures.length) {
    console.log('check-csp self-test FAILED (' + failures.length + '):');
    for (const f of failures) console.log('  ' + f);
    process.exit(1);
  }
  const mustFire = cases.length + indexCases.length;
  console.log('check-csp self-test: ' + mustFire + ' must-fire fixtures (' + CODES.length + '/' + CODES.length + ' codes), ' + (quiet.length + 1) + ' must-stay-silent fixtures, real config clean');
  process.exit(0);
}

function main() {
  let conf;
  let html;
  try {
    conf = JSON.parse(readFileSync(CONF_PATH, 'utf8'));
    html = readFileSync(INDEX_PATH, 'utf8');
  } catch (err) {
    console.error('check-csp: cannot read inputs: ' + err.message);
    process.exit(1);
  }
  const findings = auditConfig(conf, html);
  if (findings.length) {
    for (const f of findings) console.log('  [' + f.code + '] ' + f.detail);
    console.log('csp: ' + findings.length + ' finding(s). Restore the policy in src-tauri/tauri.conf.json; do not relax this gate to pass.');
    process.exit(1);
  }
  const directives = auditPolicy(conf.app.security.csp).directives;
  console.log('csp: strict policy in src-tauri/tauri.conf.json (' + directives.size + ' directives), no meta CSP in ui/index.html, Tauri style-src injection disabled as required.');
  process.exit(0);
}

if (process.argv.includes('--self-test')) selfTest();
else main();
