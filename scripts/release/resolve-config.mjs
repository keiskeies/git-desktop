#!/usr/bin/env node
// Release-only Tauri config resolver.
//
// `src-tauri/tauri.release.conf.json` is a tracked template with placeholder
// values for the two requirement-driven settings: the updater public key and
// the updater endpoint list. This script fills them from the repository's
// GitHub Actions variables (UPDATER_PUBKEY, UPDATER_ENDPOINTS) and from the
// optional Windows code-signing settings, validates everything the shipped
// app already validates at runtime (core/src/domain/appupdate.rs
// validate_endpoint, and the updater plugin's base64 minisign public key),
// and writes the resolved config used by `cargo tauri build --config`.
//
// Usage:
//   node scripts/release/resolve-config.mjs --out <file> [--template <file>]
//   node scripts/release/resolve-config.mjs --self-test
//
// Inputs (environment; never printed):
//   UPDATER_PUBKEY             base64 minisign public key, or a path to the
//                              `.pub` file written by `tauri signer generate`.
//   UPDATER_ENDPOINTS          JSON array, or newline/comma separated URLs.
//   WINDOWS_CERT_THUMBPRINT    thumbprint of the imported signing certificate
//                              (alternate spelling: WINDOWS_CERTIFICATE_THUMBPRINT).
//   WINDOWS_TIMESTAMP_URL      optional RFC 3161 timestamp URL.
//   WINDOWS_DIGEST_ALGORITHM   optional digest algorithm (e.g. sha256).
//
// Exit 1 with a clear message on any invalid input; the message never includes
// a secret value.

import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, '..', '..');
const DEFAULT_TEMPLATE = join(REPO_ROOT, 'src-tauri', 'tauri.release.conf.json');

export class ConfigError extends Error {}

const KNOWN_PLACEHOLDERS = new Set(['target', 'arch', 'current_version', 'bundle_type']);

// Mirrors core/src/domain/appupdate.rs::validate_endpoint: https only, a host,
// and only the four placeholders the updater plugin actually expands.
export function validateEndpoint(url) {
  if (typeof url !== 'string' || url.trim() === '') throw new ConfigError('endpoint is empty');
  if (!url.startsWith('https://')) throw new ConfigError(`endpoint must start with https://: ${url}`);
  const rest = url.slice('https://'.length);
  const slash = rest.indexOf('/');
  const host = slash === -1 ? rest : rest.slice(0, slash);
  if (host.length === 0) throw new ConfigError(`endpoint has no host: ${url}`);
  let index = 0;
  while (index < url.length) {
    const open = url.indexOf('{', index);
    if (open === -1) break;
    const doubled = url.startsWith('{{', open);
    const closeToken = doubled ? '}}' : '}';
    const afterOpen = url.slice(open + (doubled ? 2 : 1));
    const end = afterOpen.indexOf(closeToken);
    if (end === -1) {
      throw new ConfigError(
        doubled
          ? `endpoint has an unterminated {{ placeholder: ${url}`
          : `endpoint uses a single-brace placeholder (double braces are required): ${url}`,
      );
    }
    const name = afterOpen.slice(0, end);
    if (!doubled) throw new ConfigError(`endpoint uses a single-brace placeholder {${name}}: ${url}`);
    if (!KNOWN_PLACEHOLDERS.has(name)) {
      throw new ConfigError(
        `endpoint uses unknown placeholder {{${name}}} (allowed: target, arch, current_version, bundle_type): ${url}`,
      );
    }
    index = open + 2 + name.length + 2;
  }
  // Also reject a URL that is structurally invalid once placeholders are filled.
  try {
    new URL(url.replace(/\{\{[a-z_]+\}\}/g, 'x'));
  } catch {
    throw new ConfigError(`endpoint is not a valid URL after placeholder expansion: ${url}`);
  }
}

// Validates a base64 minisign public key (what plugins.updater.pubkey holds) or
// raw minisign text, returns the canonical base64 text the plugin expects.
export function canonPubkey(raw) {
  if (typeof raw !== 'string' || raw.trim() === '') {
    throw new ConfigError('UPDATER_PUBKEY is empty: set the repository variable to the base64 public key from `tauri signer generate`');
  }
  let value = raw.trim();
  // Accept a path to the `.pub` file (the value the generator writes is base64).
  try {
    if (existsSync(resolve(value)) && statSync(resolve(value)).isFile()) {
      value = readFileSync(resolve(value), 'utf8').trim();
    }
  } catch {
    // Path probing is best-effort; fall through to base64 validation.
  }
  let text = Buffer.from(value, 'base64').toString('utf8');
  if (!text.includes('untrusted comment:')) {
    if (value.includes('untrusted comment:')) text = value;
    else throw new ConfigError('UPDATER_PUBKEY is not a base64 minisign public key (no `untrusted comment:` line after base64 decoding)');
  }
  const lines = text.replace(/\r/g, '').split('\n').map((line) => line.trim()).filter(Boolean);
  if (!lines[0].startsWith('untrusted comment:')) {
    throw new ConfigError('UPDATER_PUBKEY: the decoded minisign public key must start with an `untrusted comment:` line');
  }
  if (!lines.some((line) => line.startsWith('RW'))) {
    throw new ConfigError('UPDATER_PUBKEY: the decoded minisign public key has no `RW...` key line');
  }
  return Buffer.from(text, 'utf8').toString('base64');
}

export function parseEndpoints(raw) {
  if (typeof raw !== 'string' || raw.trim() === '') {
    throw new ConfigError('UPDATER_ENDPOINTS is empty: set the repository variable to a JSON array (or one URL per line)');
  }
  const trimmed = raw.trim();
  let list;
  if (trimmed.startsWith('[')) {
    try {
      list = JSON.parse(trimmed);
    } catch (error) {
      throw new ConfigError(`UPDATER_ENDPOINTS is not valid JSON: ${error.message}`);
    }
    if (!Array.isArray(list) || list.some((item) => typeof item !== 'string')) {
      throw new ConfigError('UPDATER_ENDPOINTS JSON must be an array of URL strings');
    }
  } else {
    list = trimmed.split(/[\n,]+/).map((item) => item.trim()).filter(Boolean);
  }
  if (list.length === 0) throw new ConfigError('UPDATER_ENDPOINTS resolves to no endpoint');
  for (const endpoint of list) validateEndpoint(endpoint);
  return list;
}

export function resolveConfig(template, env) {
  const out = structuredClone(template);
  out.build = { ...(out.build ?? {}), beforeBuildCommand: '' };
  out.bundle = { ...(out.bundle ?? {}), createUpdaterArtifacts: true };
  out.plugins = { ...(out.plugins ?? {}) };
  out.plugins.updater = {
    ...(out.plugins.updater ?? {}),
    pubkey: canonPubkey(env.UPDATER_PUBKEY),
    endpoints: parseEndpoints(env.UPDATER_ENDPOINTS),
  };
  const thumbprint = (env.WINDOWS_CERT_THUMBPRINT ?? env.WINDOWS_CERTIFICATE_THUMBPRINT ?? '').trim();
  const timestampUrl = (env.WINDOWS_TIMESTAMP_URL ?? '').trim();
  const digestAlgorithm = (env.WINDOWS_DIGEST_ALGORITHM ?? '').trim();
  if (thumbprint || timestampUrl || digestAlgorithm) {
    out.bundle.windows = { ...(out.bundle.windows ?? {}) };
    if (thumbprint) out.bundle.windows.certificateThumbprint = thumbprint;
    if (timestampUrl) out.bundle.windows.timestampUrl = timestampUrl;
    if (digestAlgorithm) out.bundle.windows.digestAlgorithm = digestAlgorithm;
  }
  return out;
}

function parseArgs(argv) {
  const options = { selfTest: false };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--self-test') { options.selfTest = true; continue; }
    if (arg === '--out' || arg === '--template') {
      const value = argv[i + 1];
      if (!value || value.startsWith('--')) throw new ConfigError(`${arg} needs a value`);
      options[arg.slice(2)] = value;
      i += 1;
      continue;
    }
    throw new ConfigError(`unknown argument: ${arg}`);
  }
  return options;
}

export function selfTest() {
  assert.throws(() => validateEndpoint('http://example.com/latest.json'), /https/);
  assert.throws(() => validateEndpoint('https:///latest.json'), /no host/);
  assert.throws(() => validateEndpoint('https://example.com/{{arch}}/{target}'), /single-brace/);
  assert.throws(() => validateEndpoint('https://example.com/{{version}}'), /unknown placeholder/);
  assert.throws(() => validateEndpoint('https://example.com/{{arch'), /unterminated/);
  validateEndpoint('https://github.com/owner/repo/releases/latest/download/latest.json');
  validateEndpoint('https://updates.example.com/{{target}}/{{current_version}}/{{arch}}/{{bundle_type}}');
  const fakeKeyText = 'untrusted comment: minisign public key: 0123456789ABCDEF\nRWQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';
  const fakeKey = Buffer.from(fakeKeyText, 'utf8').toString('base64');
  assert.equal(canonPubkey(fakeKey), fakeKey);
  assert.equal(canonPubkey(fakeKeyText), fakeKey);
  assert.throws(() => canonPubkey('not a key'), /base64 minisign public key/);
  const template = JSON.parse(readFileSync(DEFAULT_TEMPLATE, 'utf8'));
  const resolved = resolveConfig(template, {
    UPDATER_PUBKEY: fakeKey,
    UPDATER_ENDPOINTS: '["https://updates.example.com/{{target}}/latest.json"]',
    WINDOWS_CERT_THUMBPRINT: 'AB'.repeat(20),
  });
  assert.equal(resolved.build.beforeBuildCommand, '');
  assert.equal(resolved.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(resolved.plugins.updater.endpoints, ['https://updates.example.com/{{target}}/latest.json']);
  assert.equal(resolved.plugins.updater.pubkey, fakeKey);
  assert.equal(resolved.bundle.windows.certificateThumbprint, 'AB'.repeat(20));
  const dir = mkdtempSync(join(tmpdir(), 'ai-git-resolve-config-'));
  try {
    const out = join(dir, 'resolved.json');
    writeFileSync(out, JSON.stringify(resolved, null, 2));
    assert.deepEqual(JSON.parse(readFileSync(out, 'utf8')), resolved);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`resolve-config: ${error.message}`);
    process.exit(2);
  }
  if (options.selfTest) {
    selfTest();
    console.log('resolve-config self-test: OK (endpoint and pubkey validation cases)');
    return;
  }
  try {
    if (!options.out) throw new ConfigError('--out <file> is required');
    const templatePath = resolve(options.template ?? DEFAULT_TEMPLATE);
    const template = JSON.parse(readFileSync(templatePath, 'utf8'));
    const resolved = resolveConfig(template, process.env);
    const outPath = resolve(options.out);
    mkdirSync(dirname(outPath), { recursive: true });
    writeFileSync(outPath, JSON.stringify(resolved, null, 2) + '\n');
    console.log('resolve-config: wrote ' + outPath);
    console.log('resolve-config: endpoints=' + resolved.plugins.updater.endpoints.length +
      ' windowsSigning=' + (resolved.bundle.windows?.certificateThumbprint ? 'yes' : 'no'));
  } catch (error) {
    console.error(`resolve-config: ${error.message}`);
    process.exit(1);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
