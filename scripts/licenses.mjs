#!/usr/bin/env node
/**
 * Third-party notice generator (DESIGN.md 4.10 「许可证」: 「发布生成第三方声明」).
 *
 * A shipped desktop binary carries the licence of every dependency it links, so the
 * notice list must be a *function of the lockfiles*, never prose someone forgets to
 * update. This script derives two machine-generated manifests:
 *
 *   ui/src/data/third-party-rust.json   ← Cargo.lock + unpacked registry sources
 *   ui/src/data/third-party-node.json   ← ui/package-lock.json
 *
 * Usage (from anywhere, paths are resolved relative to this file):
 *   node scripts/licenses.mjs            # regenerate both JSON artifacts
 *   node scripts/licenses.mjs --check    # CI mode: regenerate in memory, exit 1 if a
 *                                        # committed artifact no longer matches the
 *                                        # lockfiles it claims to be derived from
 *
 * Offline by construction: no network, no cargo invocation, no new npm dependency —
 * only `node:` builtins. The registry licence data is read from the local cargo
 * unpacked sources (and the `.crate` tarballs as a fallback), both under CARGO_HOME.
 *
 * Honesty rules baked in (commercial-release requirement):
 * - An SPDX id is only ever emitted from LICENSE_MAP below (each row cites why its
 *   input spelling is canonically that expression). An unrecognised licence string
 *   becomes the sentinel `unknown` — never a best guess — and the UI must surface it.
 * - A `license-file` declaration is recorded as a file reference, never paraphrased
 *   into an SPDX id.
 * - Copyleft or licence *exceptions* (notably the vendored libgit2 GPL-2.0 text plus
 *   its linking exception) are classified into a category the UI groups by, with a
 *   note key telling the reader the exception's terms must be read. The category set
 *   is derived from what this lockfile pair actually contains (LLVM-exception crates,
 *   MPL-2.0 crates, an LGPL *option* inside an OR, and the vendored GPL) — see
 *   classify() for the mapping and its evidence.
 * - The artifacts are byte-stable: no timestamp, entries sorted by a fixed
 *   comparator, every array sorted. Staleness detection instead stores the sha256 of
 *   the exact lockfile bytes the manifest was derived from, plus a contentHash over
 *   the canonical form of the payload; `--check` regenerates and byte-compares.
 */
import { readFileSync, readdirSync, writeFileSync, existsSync, statSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { gunzipSync } from 'node:zlib';
import { homedir } from 'node:os';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '..');
const OUT_DIR = path.join(REPO, 'ui', 'src', 'data');
const RUST_OUT = path.join(OUT_DIR, 'third-party-rust.json');
const NODE_OUT = path.join(OUT_DIR, 'third-party-node.json');
const SCHEMA_VERSION = 1;
/** The single honest value for "the licence of this exact bytes is unidentified". */
const UNKNOWN = 'unknown';

/* ------------------------------------------------------------------ */
/* licence → SPDX mapping                                              */
/* ------------------------------------------------------------------ */

/**
 * Table-driven mapping from a licence string found ON DISK to a canonical SPDX
 * expression. Canonical source for every id: the SPDX License List 3.x
 * (https://spdx.org/licenses/), and for the exception id GPL-2.0-only WITH
 * LLVM-exception the SPDX exception list (https://spdx.org/exceptions/). Nothing
 * outside this table is ever emitted; anything unlisted falls to `unknown`.
 *
 * Rows whose spelling is not itself valid SPDX are included only where the spelling
 * is a documented ecosystem convention for an expression, cited per row:
 * - `A/B` and `A / B` mean `A OR B` in the crates.io ecosystem: the cargo book
 *   documents `license` as an SPDX expression and `MIT/Apache-2.0` is the long-standing
 *   pre-expression spelling for exactly that choice (thousands of published crates,
 *   e.g. the 202 entries below use it).
 * - `Unlicense/MIT` is the literal spelling used by `wasi`-family crates for the same
 *   OR (observed in this lockfile's own registry copies).
 * - `LicenseRef-...` is not a licence "guess": SPDX reserves the `LicenseRef-` scheme
 *   for licences with no SPDX id (SPDX spec clause "License List" / custom license
 *   references), which is exactly what libgit2's custom linking exception is.
 */
const LICENSE_MAP = new Map([
  ['MIT', { spdx: 'MIT', category: 'permissive' }],
  ['Apache-2.0', { spdx: 'Apache-2.0', category: 'permissive' }],
  ['ISC', { spdx: 'ISC', category: 'permissive' }],
  ['BSD-2-Clause', { spdx: 'BSD-2-Clause', category: 'permissive' }],
  ['BSD-3-Clause', { spdx: 'BSD-3-Clause', category: 'permissive' }],
  ['0BSD', { spdx: '0BSD', category: 'permissive' }],
  ['Zlib', { spdx: 'Zlib', category: 'permissive' }],
  ['Unlicense', { spdx: 'Unlicense', category: 'permissive' }],
  ['MIT-0', { spdx: 'MIT-0', category: 'permissive' }],
  ['CC0-1.0', { spdx: 'CC0-1.0', category: 'permissive' }],
  ['BSL-1.0', { spdx: 'BSL-1.0', category: 'permissive' }],
  ['Unicode-3.0', { spdx: 'Unicode-3.0', category: 'permissive' }],
  ['MPL-2.0', { spdx: 'MPL-2.0', category: 'file-level-copyleft' }],
  ['CC-BY-4.0', { spdx: 'CC-BY-4.0', category: 'attribution' }],
  ['MIT OR Apache-2.0', { spdx: 'MIT OR Apache-2.0', category: 'permissive' }],
  ['Apache-2.0 OR MIT', { spdx: 'MIT OR Apache-2.0', category: 'permissive' }],
  ['MIT/Apache-2.0', { spdx: 'MIT OR Apache-2.0', category: 'permissive' }],
  ['Apache-2.0/MIT', { spdx: 'MIT OR Apache-2.0', category: 'permissive' }],
  ['Apache-2.0 / MIT', { spdx: 'MIT OR Apache-2.0', category: 'permissive' }],
  ['Unlicense/MIT', { spdx: 'Unlicense OR MIT', category: 'permissive' }],
  ['Unlicense OR MIT', { spdx: 'Unlicense OR MIT', category: 'permissive' }],
  ['MIT OR Apache-2.0 OR Zlib', { spdx: 'MIT OR Apache-2.0 OR Zlib', category: 'permissive' }],
  ['MIT OR Zlib OR Apache-2.0', { spdx: 'MIT OR Apache-2.0 OR Zlib', category: 'permissive' }],
  ['Zlib OR Apache-2.0 OR MIT', { spdx: 'MIT OR Apache-2.0 OR Zlib', category: 'permissive' }],
  ['Apache-2.0 OR ISC OR MIT', { spdx: 'Apache-2.0 OR ISC OR MIT', category: 'permissive' }],
  ['BSD-3-Clause OR Apache-2.0', { spdx: 'BSD-3-Clause OR Apache-2.0', category: 'permissive' }],
  ['BSD-3-Clause/MIT', { spdx: 'BSD-3-Clause OR MIT', category: 'permissive' }],
  ['BSD-3-Clause OR MIT OR Apache-2.0', { spdx: 'BSD-3-Clause OR MIT OR Apache-2.0', category: 'permissive' }],
  ['BSD-2-Clause OR Apache-2.0 OR MIT', { spdx: 'BSD-2-Clause OR Apache-2.0 OR MIT', category: 'permissive' }],
  ['0BSD OR MIT OR Apache-2.0', { spdx: '0BSD OR MIT OR Apache-2.0', category: 'permissive' }],
  ['CC0-1.0 OR MIT-0 OR Apache-2.0', { spdx: 'CC0-1.0 OR MIT-0 OR Apache-2.0', category: 'permissive' }],
  ['BSD-3-Clause AND MIT', { spdx: 'BSD-3-Clause AND MIT', category: 'permissive' }],
  ['Apache-2.0 AND MIT', { spdx: 'Apache-2.0 AND MIT', category: 'permissive' }],
  ['Apache-2.0 AND ISC', { spdx: 'Apache-2.0 AND ISC', category: 'permissive' }],
  ['(Apache-2.0 OR MIT) AND BSD-3-Clause', { spdx: '(MIT OR Apache-2.0) AND BSD-3-Clause', category: 'permissive' }],
  ['(MIT OR Apache-2.0) AND Unicode-3.0', { spdx: '(MIT OR Apache-2.0) AND Unicode-3.0', category: 'permissive' }],
  [
    'Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT',
    { spdx: '(Apache-2.0 WITH LLVM-exception) OR Apache-2.0 OR MIT', category: 'permissive-with-exception' },
  ],
  [
    'MIT OR Apache-2.0 OR LGPL-2.1-or-later',
    { spdx: 'MIT OR Apache-2.0 OR LGPL-2.1-or-later', category: 'copyleft-option' },
  ],
]);

/**
 * Content signatures for licence TEXT found on disk (used for nested/vendored files
 * and as documentation of what a file is — never as the only basis for a crate's
 * primary expression, which always comes from the crate's own metadata).
 * The GPL/LGPL tests require the canonical ALL-CAPS TITLE PAIR ("GNU GENERAL PUBLIC
 * LICENSE" on one line, "Version 2, June 1991" on the next), not a case-insensitive
 * substring. The pairing is load-bearing: the MPL-2.0 text mentions "GNU General
 * Public License" inside its "Incompatible Later Versions" clause, and an unanchored
 * case-insensitive contains() classified all six MPL-2.0 cssparser-family crates plus
 * dtoa-short/option-ext as GPL in an on-disk probe (measured: 7 false positives; none
 * of those files contains the all-caps title pair — verified with grep). The test is
 * multiline rather than byte-0-anchored because libgit2's own COPYING opens with a
 * "libgit2 is Copyright … v2, not v2.2 or v3.x" note block before its GPL title at
 * line 23 (measured). Canonical texts: spdx.org/licenses/GPL-2.0-only, LGPL-2.1-only,
 * MPL-2.0, Apache-2.0, MIT, ISC, BSD-3-Clause.
 */
const CONTENT_SIGNATURES = [
  {
    spdx: 'GPL-2.0-only',
    test: (head) => /^\s*GNU GENERAL PUBLIC LICENSE\s*\r?\n\s*Version 2, June 1991/m.test(head),
  },
  {
    spdx: 'LGPL-2.1-only',
    test: (head) =>
      /^\s*GNU LESSER GENERAL PUBLIC LICENSE\s*\r?\n\s*Version/m.test(head) ||
      /^\s*GNU LIBRARY GENERAL PUBLIC LICENSE\s*\r?\n\s*Version/m.test(head),
  },
  { spdx: 'MPL-2.0', test: (head) => /^\s*Mozilla Public License Version 2\.0/.test(head) },
  { spdx: 'Apache-2.0', test: (head) => /^\s*Apache License\s+Version 2\.0/.test(head) },
  { spdx: 'MIT', test: (head) => /^\s*(MIT License|Permission is hereby granted, free of charge)/.test(head) },
  {
    spdx: 'ISC',
    test: (head) => /^\s*ISC License|^\s*Permission to use, copy, modify, and(\/or)? distribute this software/.test(head),
  },
  {
    spdx: 'BSD-3-Clause',
    test: (head) => /^\s*(The )?BSD 3-Clause License|Redistribution and use in source and binary forms/.test(head)
      && /neither the name of/.test(head),
  },
];

/**
 * The vendored libgit2 linking exception (measured in this tree at
 * registry src `libgit2-sys-0.18.8+1.9.7/libgit2/COPYING`, header block
 * "LINKING EXCEPTION / In addition to the permissions in the GNU General
 * Public License, the authors give you unlimited permission to link the
 * compiled version of this library into combinations with other programs").
 * There is no SPDX exception id for it, hence the SPDX-sanctioned
 * `LicenseRef-` custom reference; the file also pins "v2, not v2.2 or v3.x",
 * which is why the base id is GPL-2.0-only, not the deprecated "GPL-2.0".
 */
const LIBGIT2_EXCEPTION_SPDX =
  'GPL-2.0-only WITH LicenseRef-libgit2-linking-exception';
const LIBGIT2_COPYING_RE = /(^|\n)\s*LINKING EXCEPTION\s*(\n|$)/;

/* ------------------------------------------------------------------ */
/* shared helpers                                                      */
/* ------------------------------------------------------------------ */

const sha256 = (buf) => createHash('sha256').update(buf).digest('hex');

/**
 * Canonical JSON: object keys sorted lexicographically (order-independent so the
 * consumer can verify the hash from a re-parsed object), arrays keep their order.
 * `lib/thirdParty.ts` re-implements this byte-for-byte; the pinned test
 * `thirdParty.test.ts` fails the moment the two drift.
 */
function canonicalStringify(value) {
  if (value === null || typeof value !== 'object') return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonicalStringify).join(',')}]`;
  const keys = Object.keys(value).sort();
  const parts = keys.map((k) => `${JSON.stringify(k)}:${canonicalStringify(value[k])}`);
  return `{${parts.join(',')}}`;
}

/**
 * Fixed total order: by name, then version, both compared as UTF-16 code units
 * (`<`), never `localeCompare` — locale-sensitive sorting would make the artifact
 * machine-dependent, which defeats byte-stability.
 */
const entryOrder = (a, b) =>
  a.name < b.name ? -1 : a.name > b.name ? 1 : a.version < b.version ? -1 : a.version > b.version ? 1 : 0;

/** Read the literal `license` / `license-file` of one table (line-based;
 *  registry Cargo.tomls are CRLF and comment-studded, so a regex over the whole file
 *  mis-frames the tables — measured during probe). `section` is `'package'` for
 *  crate manifests and `'workspace.package'` for the workspace root (whose license
 *  sits under `[workspace.package]`, not `[package]` — a fixed bug in this script). */
function packageTableFields(cargoToml, section = 'package') {
  const out = {};
  let current = '';
  for (const line of cargoToml.replace(/\r\n/g, '\n').split('\n')) {
    const s = line.trim();
    if (s.startsWith('#')) continue;
    const sec = s.match(/^\[([^\]]+)\]/);
    if (sec) {
      current = sec[1];
      continue;
    }
    if (current !== section) continue;
    const kv = s.match(/^(license|license-file)\s*=\s*"([^"]*)"/);
    if (kv && out[kv[1]] === undefined) out[kv[1]] = kv[2];
    if (/^license\.workspace\s*=\s*true$/.test(s)) out.inherits = 'workspace';
  }
  return out;
}

function classify(declared) {
  if (typeof declared !== 'string') return { spdx: UNKNOWN, category: UNKNOWN };
  const row = LICENSE_MAP.get(declared.trim());
  return row ? { spdx: row.spdx, category: row.category } : { spdx: UNKNOWN, category: UNKNOWN };
}

function detectContent(buf) {
  const head = buf.toString('latin1', 0, Math.min(buf.length, 4000));
  for (const sig of CONTENT_SIGNATURES) if (sig.test(head)) return sig.spdx;
  return null;
}

/** Basenames conventionally holding a licence text (matched case-insensitively). */
const LICENCE_NAME_RE = /^(un)?licen[cs]e|copying|copyright|notice(\.md|\.txt)?$/i;

/* ------------------------------------------------------------------ */
/* cargo registry access (offline: unpacked src dirs + .crate tars)    */
/* ------------------------------------------------------------------ */

/** All registry package dirs cargo unpacked, newest hashes included. */
function cargoHome() {
  return process.env.CARGO_HOME || path.join(homedir(), '.cargo');
}

function registryDirs() {
  const srcRoot = path.join(cargoHome(), 'registry', 'src');
  if (!existsSync(srcRoot)) return [];
  return readdirSync(srcRoot)
    .filter((d) => statSync(path.join(srcRoot, d)).isDirectory())
    .sort()
    .map((d) => path.join(srcRoot, d));
}

function registryCacheDirs() {
  const cacheRoot = path.join(cargoHome(), 'registry', 'cache');
  if (!existsSync(cacheRoot)) return [];
  return readdirSync(cacheRoot)
    .filter((d) => statSync(path.join(cacheRoot, d)).isDirectory())
    .sort()
    .map((d) => path.join(cacheRoot, d));
}

/** List of `name-version` basenames available unpacked, mapped to their dir. */
function unpackedIndex() {
  const map = new Map();
  for (const dir of registryDirs()) {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      if (e.isDirectory() && !map.has(e.name)) map.set(e.name, path.join(dir, e.name));
    }
  }
  return map;
}

function crateTarIndex() {
  const map = new Map();
  for (const dir of registryCacheDirs()) {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      if (!e.isFile() || !e.name.endsWith('.crate')) continue;
      const base = e.name.slice(0, -'.crate'.length);
      if (!map.has(base)) map.set(base, path.join(dir, e.name));
    }
  }
  return map;
}

/** Minimal ustar/pax reader — `.crate` files are gzipped tars with predictable
 *  layout, and depending on an npm tar package for this would violate the
 *  zero-dependency rule. Long-name records ('L' GNU and 'path' pax) and the ustar
 *  prefix field are honoured so long paths do not silently truncate to ''. */
function tarRead(buf, wanted, pkgDir) {
  const files = new Map();
  let namesOnly = [];
  let pendingLong = null;
  let off = 0;
  while (off + 512 <= buf.length) {
    const hdr = buf.subarray(off, off + 512);
    if (hdr.every((b) => b === 0)) break;
    const nameBuf = hdr.subarray(0, 100).toString('utf8').replace(/\0[\s\S]*$/, '');
    const prefix = hdr.subarray(345, 500).toString('utf8').replace(/\0[\s\S]*$/, '');
    const size = parseInt(hdr.subarray(124, 136).toString('ascii').replace(/\0[\s\S]*$/, '').trim(), 8) || 0;
    const type = String.fromCharCode(hdr[156]);
    const dataOff = off + 512;
    if (type === 'L') {
      pendingLong = buf.subarray(dataOff, dataOff + size).toString('utf8').replace(/^\.\//, '').replace(/\0+$/, '');
    } else if (type === 'x') {
      const rec = buf.subarray(dataOff, dataOff + size).toString('utf8');
      const m = rec.match(/\bpath=([^\n]+)\n/);
      if (m) pendingLong = m[1].replace(/^\.\//, '');
    } else if (type === '0' || type === '\0') {
      const full = pendingLong ?? (prefix ? `${prefix}/${nameBuf}` : nameBuf);
      pendingLong = null;
      if (full.startsWith(`${pkgDir}/`)) {
        const rel = full.slice(pkgDir.length + 1);
        namesOnly.push(rel);
        const target = wanted.has(rel);
        if (target) files.set(rel, buf.subarray(dataOff, dataOff + size));
      }
    } else {
      pendingLong = null;
    }
    off = dataOff + Math.ceil(size / 512) * 512;
  }
  return { files, namesOnly };
}

/* ------------------------------------------------------------------ */
/* Cargo.lock                                                          */
/* ------------------------------------------------------------------ */

function parseCargoLock(text) {
  const pkgs = [];
  for (const block of text.split('[[package]]').slice(1)) {
    const g = (key) => {
      const m = block.match(new RegExp(`^${key} = "(.*)"$`, 'm'));
      return m ? m[1] : null;
    };
    const deps = [];
    const depBlock = block.match(/^dependencies = \[([\s\S]*?)^\]$/m);
    if (depBlock) for (const d of depBlock[1].matchAll(/"([^"]+)"/g)) deps.push(d[1]);
    pkgs.push({ name: g('name'), version: g('version'), source: g('source'), checksum: g('checksum'), deps });
  }
  // Integrity check: dependency references ("name version" when a version is
  // disambiguated) must resolve inside the lock, or the file is not the one cargo
  // used and every licence row derived from it would be suspect.
  const locked = new Set(pkgs.map((p) => p.name));
  for (const p of pkgs) for (const d of p.deps) {
    const depName = d.split(' ')[0];
    if (!locked.has(depName)) throw new Error(`Cargo.lock: dependency "${d}" of ${p.name} resolves to no locked package`);
  }
  return pkgs;
}

/* ------------------------------------------------------------------ */
/* Rust lane                                                           */
/* ------------------------------------------------------------------ */

function nestedLicenceFiles(crateDir) {
  // Vendored licence texts (libgit2's COPYING lives one level down). Bounded walk:
  // depth <= 3, directories matching the skip list are never opened, and the number
  // of reported matches is capped — enough to find a vendored library's COPYING,
  // cheap enough to run over every crate on disk in well under a second (measured).
  const found = [];
  const stack = [[crateDir, '', 0]];
  while (stack.length) {
    const [dir, rel, depth] = stack.pop();
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const e of entries) {
      const relPath = rel ? `${rel}/${e.name}` : e.name;
      if (e.isDirectory()) {
        if (depth < 3 && !/^(target|tests|examples|benches|node_modules|\.github|fixtures)$/i.test(e.name)) {
          stack.push([path.join(dir, e.name), relPath, depth + 1]);
        }
      } else if (e.isFile() && LICENCE_NAME_RE.test(e.name)) {
        let spdx = detectContent(readFileSync(path.join(dir, e.name)));
        let exception = false;
        if (spdx === 'GPL-2.0-only') {
          const txt = readFileSync(path.join(dir, e.name), 'latin1');
          if (LIBGIT2_COPYING_RE.test(txt)) {
            spdx = LIBGIT2_EXCEPTION_SPDX;
            exception = true;
          }
        }
        if (spdx) found.push({ path: relPath, spdx, exception });
      }
    }
  }
  found.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  return found.slice(0, 16);
}

function rootLicenceFileNames(crateDir) {
  const names = [];
  for (const e of readdirSync(crateDir, { withFileTypes: true })) {
    if (e.isFile() && LICENCE_NAME_RE.test(e.name)) names.push(e.name);
  }
  names.sort();
  return names.slice(0, 20);
}

function buildRustEntries(report) {
  const lockPath = path.join(REPO, 'Cargo.lock');
  const lockText = readFileSync(lockPath, 'utf8');
  const pkgs = parseCargoLock(lockText);
  const unpacked = unpackedIndex();
  const tars = crateTarIndex();

  // Workspace-local crates inherit `[workspace.package] license` when they spell
  // `license.workspace = true` (measured: root Cargo.toml declares
  // `license = "MIT OR Apache-2.0"` under `[workspace.package]` — NOT `[package]`,
  // the root is a virtual manifest — and core/bench/src-tauri all inherit it).
  const rootToml = readFileSync(path.join(REPO, 'Cargo.toml'), 'utf8');
  const rootFields = packageTableFields(rootToml, 'workspace.package');
  if (!rootFields.license) Object.assign(rootFields, packageTableFields(rootToml, 'package'));
  const workspaceSpdx = rootFields.license ? classify(rootFields.license) : { spdx: UNKNOWN, category: UNKNOWN };

  // sibling hint oracle: name → [version] with a *known* licence, from any locally
  // available copy — a hint for auditors only, never the entry's own expression.
  const byNameKnown = new Map();
  for (const key of new Set([...unpacked.keys(), ...tars.keys()])) {
    const idx = key.lastIndexOf('-');
    if (idx <= 0) continue;
    const name = key.slice(0, idx);
    if (!byNameKnown.has(name)) byNameKnown.set(name, []);
    byNameKnown.get(name).push(key.slice(idx + 1));
  }

  const entries = [];
  for (const p of pkgs) {
    const dirKey = `${p.name}-${p.version}`;
    let declared = null;
    let licenseFileRef = null;
    let licenseFiles = [];
    let vendored = [];
    let provenance;
    if (!p.source) {
      // Workspace member: its licence IS the workspace's declared licence.
      const manifest = [path.join(REPO, 'core'), path.join(REPO, 'bench'), path.join(REPO, 'src-tauri')]
        .map((d) => path.join(d, 'Cargo.toml'))
        .find((f) => existsSync(f) && packageTableFields(readFileSync(f, 'utf8')).inherits === 'workspace');
      if (rootFields.license) {
        // If no member manifest on disk says `license.workspace = true`, claiming
        // the workspace licence for this crate would be an unverified assertion —
        // fail loudly instead of shipping a wrong notice row.
        if (manifest === undefined) {
          throw new Error(
            `${p.name}: workspace member without a manifest spelling 'license.workspace = true' — ` +
              'its licence cannot be attributed to the workspace declaration without evidence',
          );
        }
        entries.push({
          ecosystem: 'rust',
          name: p.name,
          version: p.version,
          source: 'workspace',
          checksum: null,
          spdx: workspaceSpdx.spdx,
          licenseDeclared: rootFields.license,
          category: workspaceSpdx.category,
          noteKeys: ['licenses.note.self'],
          licenseFiles: [],
          vendoredLicences: [],
          provenance: 'workspace',
          siblingHint: null,
        });
        continue;
      }
      provenance = 'workspace';
    } else if (unpacked.has(dirKey)) {
      const dir = unpacked.get(dirKey);
      const fields = packageTableFields(readFileSync(path.join(dir, 'Cargo.toml'), 'utf8'));
      declared = fields.license ?? null;
      licenseFileRef = fields['license-file'] ?? null;
      licenseFiles = rootLicenceFileNames(dir);
      vendored = nestedLicenceFiles(dir);
      provenance = 'registry-src';
    } else if (tars.has(dirKey)) {
      const buf = gunzipSync(readFileSync(tars.get(dirKey)));
      const wanted = new Map([['Cargo.toml', true]]);
      const { files, namesOnly } = tarRead(buf, wanted, dirKey);
      const toml = files.get('Cargo.toml');
      if (toml) {
        const fields = packageTableFields(toml.toString('utf8'));
        declared = fields.license ?? null;
        licenseFileRef = fields['license-file'] ?? null;
        licenseFiles = namesOnly
          .filter((rel) => !rel.includes('/') && LICENCE_NAME_RE.test(rel))
          .sort()
          .slice(0, 20);
      }
      provenance = toml ? 'registry-crate-tar' : 'registry-crate-tar-unreadable';
    } else {
      provenance = 'unavailable';
    }

    let { spdx, category } = classify(declared);
    const noteKeys = [];
    if (licenseFileRef && !declared) {
      // license-file is a file reference; the *expression* stays unknown because
      // paraphrasing a file name into an SPDX id would be a guess.
      noteKeys.push('licenses.note.licenseFileRef');
      declared = `license-file: ${licenseFileRef}`;
    }

    // A crate whose OWN expression is permissive but which VENDORS GPL code is
    // still the stricter licence for the shipped artifact: libgit2-sys declares
    // `MIT OR Apache-2.0` for its binding layer while `libgit2/COPYING` inside the
    // same package is GPL-2.0 WITH the linking exception. Measured: exactly one
    // locked crate (libgit2-sys 0.18.8+1.9.7) carries a vendored GPL file.
    const vendoredException = vendored.find((v) => v.exception);
    if (vendoredException && category === 'permissive') {
      const base = spdx;
      spdx = `${base} AND ${LIBGIT2_EXCEPTION_SPDX}`;
      category = 'copyleft-with-linking-exception';
    }
    if (category === 'copyleft-with-linking-exception') noteKeys.push('licenses.note.linkingException');
    else if (category === 'copyleft-option') noteKeys.push('licenses.note.copyleftOption');
    else if (category === 'permissive-with-exception') noteKeys.push('licenses.note.readException');
    if (vendored.length) noteKeys.push('licenses.note.vendored');
    if (spdx === UNKNOWN) {
      category = UNKNOWN;
      noteKeys.push('licenses.note.unknown');
    }

    // For an unknown entry, an auditor should at least see what a *neighbouring*
    // version of the same crate declared. This is explicitly a hint, not an
    // override: the entry's own expression stays `unknown`, because a different
    // version's metadata is not evidence about these exact bytes (relicensing
    // between releases is real and happens in both directions).
    let siblingHint = null;
    if (spdx === UNKNOWN) {
      const versions = (byNameKnown.get(p.name) ?? []).slice().sort();
      for (const v of versions) {
        if (v === p.version) continue;
        const hintKey = `${p.name}-${v}`;
        let hintSpdx = UNKNOWN;
        if (unpacked.has(hintKey)) {
          const f = packageTableFields(readFileSync(path.join(unpacked.get(hintKey), 'Cargo.toml'), 'utf8'));
          hintSpdx = classify(f.license).spdx;
        } else if (tars.has(hintKey)) {
          const { files } = tarRead(gunzipSync(readFileSync(tars.get(hintKey))), new Map([['Cargo.toml', true]]), hintKey);
          const toml = files.get('Cargo.toml');
          hintSpdx = toml ? classify(packageTableFields(toml.toString('utf8')).license).spdx : UNKNOWN;
        }
        if (hintSpdx !== UNKNOWN) {
          siblingHint = { version: v, spdx: hintSpdx };
          break;
        }
      }
    }

    entries.push({
      ecosystem: 'rust',
      name: p.name,
      version: p.version,
      source: p.source ?? 'workspace',
      checksum: p.checksum,
      spdx,
      licenseDeclared: declared ?? (licenseFileRef ? `license-file: ${licenseFileRef}` : null),
      category,
      noteKeys: [...new Set(noteKeys)].sort(),
      licenseFiles,
      vendoredLicences: vendored,
      provenance,
      siblingHint,
    });
  }
  entries.sort(entryOrder);

  // DESIGN 4.10 cross-check: the generator must not silently drop the headline
  // rows the design hand-lists. (JetBrains Mono is excluded here by construction —
  // it is a font asset per DESIGN 4.11, not a lockfile dependency; the consumer
  // module documents that.)
  for (const probe of [
    { design: 'gix', name: 'gix' },
    { design: 'libgit2', name: 'libgit2-sys' },
    { design: 'git2-rs', name: 'git2' },
    { design: 'Tauri', name: 'tauri' },
  ]) {
    if (!entries.some((e) => e.name === probe.name)) report.rustHeadlineMissing.push(probe.design);
  }
  const libgit2 = entries.find((e) => e.name === 'libgit2-sys');
  if (libgit2 && libgit2.category !== 'copyleft-with-linking-exception') {
    throw new Error(
      `libgit2-sys classified as "${libgit2.category}" — the vendored GPL-2.0 WITH linking exception ` +
        'must not lose its category, DESIGN 4.10 names it as the licence risk of the product',
    );
  }
  return { entries, lockDigest: sha256(readFileSync(lockPath)) };
}

/* ------------------------------------------------------------------ */
/* npm lane                                                            */
/* ------------------------------------------------------------------ */

/**
 * Dev-dependency decision (deliberate, per the brief):
 * - packages with `"dev": true` are EXCLUDED: they are unreachable from any runtime
 *   edge, are omitted by `npm ci --omit=dev`, and nothing of vite/esbuild/tsc is
 *   present in the shipped bundle (the desktop binary ships the vite *output*).
 * - packages with `"devOptional": true` (measured: exactly `typescript`, an optional
 *   peer of i18next/react-i18next that npm keeps on production installs) are
 *   INCLUDED: npm's own semantics say a production consumer receives them, so
 *   excluding them could under-report a real shipped package; over-reporting one
 *   Apache-2.0 entry is the safe direction for a notice file.
 * - the root entry (`packages[""]`, this app itself) is skipped, as are `link`s.
 */
function buildNodeEntries(report) {
  const lockPath = path.join(REPO, 'ui', 'package-lock.json');
  const raw = readFileSync(lockPath, 'utf8');
  const lock = JSON.parse(raw);
  if (lock.lockfileVersion !== 2 && lock.lockfileVersion !== 3) {
    throw new Error(`unexpected package-lock.json lockfileVersion ${lock.lockfileVersion}`);
  }
  const packages = lock.packages;
  if (!packages) throw new Error('package-lock.json has no "packages" map (v1 layout unsupported)');

  const entries = [];
  for (const [key, meta] of Object.entries(packages)) {
    if (key === '' || meta.link) continue;
    if (meta.dev === true) continue;
    const name = key.startsWith('node_modules/')
      ? key.slice(key.lastIndexOf('node_modules/') + 'node_modules/'.length)
      : null;
    if (!name) throw new Error(`unexpected package key shape: ${key}`);
    let declared = null;
    if (typeof meta.license === 'string') declared = meta.license;
    else if (meta.license && typeof meta.license === 'object') {
      // npm's legacy {type,url} form is a file reference, not an expression.
      declared = null;
    }
    const { spdx, category } = classify(declared);
    const noteKeys = [];
    if (spdx === UNKNOWN) noteKeys.push('licenses.note.unknown');
    if (category === 'copyleft-with-linking-exception') noteKeys.push('licenses.note.linkingException');
    else if (category === 'copyleft-option') noteKeys.push('licenses.note.copyleftOption');
    else if (category === 'permissive-with-exception') noteKeys.push('licenses.note.readException');
    let source = null;
    if (meta.resolved) {
      try {
        source = new URL(meta.resolved).host;
      } catch {
        source = null;
      }
    }
    entries.push({
      ecosystem: 'node',
      name,
      version: meta.version ?? null,
      source,
      checksum: typeof meta.integrity === 'string' ? meta.integrity : null,
      spdx,
      licenseDeclared: declared,
      category: spdx === UNKNOWN ? UNKNOWN : category,
      noteKeys: [...new Set(noteKeys)].sort(),
      licenseFiles: typeof meta.licenseFile === 'string' ? [meta.licenseFile] : [],
      provenance: declared ? 'package-lock' : meta.license ? 'package-lock-object' : 'package-lock-missing',
      siblingHint: null,
      shipsWithRuntime: meta.devOptional === undefined && meta.optional !== true ? true : false,
      devOptional: meta.devOptional === true,
    });
  }
  entries.sort(entryOrder);

  for (const probe of [
    { design: 'AntD', name: 'antd' },
    // Named by DESIGN 4.1/4.10, absent from the lockfile: the product ships AntD's
    // own icon set instead. The label is the package name rather than the prose
    // nickname so a `missing = [lucide-react]` line reads as a spec/disk mismatch on
    // its own — an earlier version explained the gap in a hardcoded sentence, which
    // is a fact about disk frozen into a string that never re-checks disk. It stayed
    // true here by luck, and this round has already removed one gate for less.
    { design: 'lucide-react', name: 'lucide-react' },
  ]) {
    if (!entries.some((e) => e.name === probe.name)) report.nodeHeadlineMissing.push(probe.design);
  }
  // Which icon package actually ships, read from the lockfile. This is the half of
  // the sentence above that has to be measured: naming a missing package is a claim
  // about the design, naming the present one is a claim about the product, and only
  // the second can be checked here.
  report.nodeIconPackages = entries
    .filter((e) => /icon|lucide/i.test(e.name) && e.shipsWithRuntime)
    .map((e) => `${e.name}@${e.version}`)
    .sort();
  return { entries, lockDigest: sha256(readFileSync(lockPath)) };
}

/* ------------------------------------------------------------------ */
/* manifest assembly                                                   */
/* ------------------------------------------------------------------ */

function assemble(ecosystem, entries, lockDigests) {
  const payload = { schemaVersion: SCHEMA_VERSION, ecosystem, sources: lockDigests, entries };
  const contentHash = sha256(Buffer.from(canonicalStringify(payload), 'utf8'));
  // Fixed key order for the artifact file itself (canonicalStringify sorts for the
  // hash; the file stays human-diffable with a stable layout).
  return `${JSON.stringify(
    {
      schemaVersion: SCHEMA_VERSION,
      ecosystem,
      contentHash,
      sources: lockDigests,
      entries,
    },
    null,
    2,
  )}\n`;
}

function main() {
  const check = process.argv.includes('--check');
  const t0 = Date.now();
  const report = { rustHeadlineMissing: [], nodeHeadlineMissing: [], nodeIconPackages: [] };
  const rust = buildRustEntries(report);
  const node = buildNodeEntries(report);

  // Both manifests record BOTH lockfile digests: an entry in either file is only
  // trustworthy while the full dependency picture that produced it is unchanged.
  const digests = {
    cargoLock: rust.lockDigest,
    packageLock: node.lockDigest,
    cargoLockPackages: parseCargoLock(readFileSync(path.join(REPO, 'Cargo.lock'), 'utf8')).length,
    packageLockIncluded: node.entries.length,
  };
  const rustFile = assemble('rust', rust.entries, digests);
  const nodeFile = assemble('node', node.entries, digests);

  const summarize = (label, text, entries, file) => {
    const cats = new Map();
    for (const e of entries) cats.set(e.category, (cats.get(e.category) ?? 0) + 1);
    const unknowns = entries.filter((e) => e.spdx === UNKNOWN);
    console.log(
      `${label}: ${entries.length} entries | ` +
        [...cats.entries()]
          .sort((a, b) => (a[0] < b[0] ? -1 : 1))
          .map(([c, n]) => `${c}=${n}`)
          .join(' ') +
        ` | unknown=${unknowns.length} | ${Buffer.byteLength(file)} bytes`,
    );
    return unknowns;
  };

  const rustUnknown = summarize('third-party-rust.json', rustFile, rust.entries, rustFile);
  const nodeUnknown = summarize('third-party-node.json', nodeFile, node.entries, nodeFile);
  const hints = rustUnknown.filter((e) => e.siblingHint).length;
  console.log(
    `unknown-with-sibling-hint=${hints}/${rustUnknown.length} (hint = another version of the same crate ` +
      'whose licence IS on disk; informational only, the entry stays unknown)',
  );
  if (rustUnknown.length) {
    console.log(
      `first unknown rust names: ${rustUnknown.slice(0, 6).map((e) => e.name).join(', ')} … ` +
        '(offline: no copy of these exact versions exists under CARGO_HOME; resolve with a networked `cargo fetch` + re-run)',
    );
  }
  const flagged = [...rust.entries, ...node.entries].filter(
    (e) => e.category === 'copyleft-with-linking-exception' || e.category === 'copyleft-option' || e.category === 'file-level-copyleft',
  );
  console.log(`flagged copyleft/exception entries: ${flagged.length} (${flagged.map((e) => `${e.name}@${e.version}:${e.category}`).join(', ')})`);
  console.log(
    `DESIGN 4.10 cross-check: rust missing = [${report.rustHeadlineMissing.join(', ') || 'none'}]; ` +
      `node missing = [${report.nodeHeadlineMissing.join(', ') || 'none'}]; ` +
      `icon packages actually shipped = [${report.nodeIconPackages.join(', ') || 'none'}] ` +
      '(the design names an icon library the lockfile does not carry; this line says what is ' +
      'actually in the product instead of guessing)',
  );

  if (check) {
    let stale = false;
    for (const [file, text] of [
      [RUST_OUT, rustFile],
      [NODE_OUT, nodeFile],
    ]) {
      const onDisk = existsSync(file) ? readFileSync(file, 'utf8') : null;
      if (onDisk !== text) {
        stale = true;
        console.error(`STALE: ${path.relative(REPO, file)} does not match the lockfiles — run \`node scripts/licenses.mjs\` and commit the result.`);
      } else {
        console.log(`check ok: ${path.relative(REPO, file)}`);
      }
    }
    process.exitCode = stale ? 1 : 0;
  } else {
    writeFileSync(RUST_OUT, rustFile);
    writeFileSync(NODE_OUT, nodeFile);
    console.log(`wrote ${path.relative(REPO, RUST_OUT)} + ${path.relative(REPO, NODE_OUT)} in ${Date.now() - t0} ms`);
  }
}

main();
