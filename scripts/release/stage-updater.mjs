#!/usr/bin/env node
// Release staging for the updater artifacts.
//
// The release workflow uploads each platform's Tauri bundle tree as its own
// artifact (bundles-<platform>), so download-artifact with merge-multiple:false
// produces one directory per platform. This script turns those directories into
// the single flat directory that scripts/update-manifest.mjs consumes.
//
// Only the artifacts the in-app updater can install are staged:
//   AppImage        (linux, in-app update)
//   *-setup.exe     (Windows NSIS, in-app update)
//   *.msi           (Windows MSI, in-app update)
//   *.app.tar.gz    (macOS app archive, in-app update)
// .deb/.rpm are updated by the system package manager and .dmg is the macOS
// disk image (the updater installs the .app.tar.gz, not the dmg), so both are
// ignored together with the .sig sidecars themselves and every other file.
// The AppImage bundler also leaves its downloaded tools (linuxdeploy and its
// plugin, both *.AppImage) under `appimage/tools/`; those are skipped by path
// before the name check, or they would be staged as artifacts with no .sig.
//
// macOS archive naming: the bundler writes <product>.app.tar.gz with no
// architecture in the name (updater_bundle.rs::bundle_update_macos derives it
// from the .app path with_added_extension), but a static update manifest needs
// distinct darwin-aarch64-app and darwin-x86_64-app keys. The architecture
// therefore comes from the staging directory name written by the workflow
// (bundles-macos-aarch64 / bundles-macos-x86_64) and the archive and its .sig
// are renamed together to <product>_<version>_<arch>.app.tar.gz.
//
// Usage:
//   node scripts/release/stage-updater.mjs --dir <downloads> [--out dist/updater]
//        [--version <x.y.z>] [--product-name <name>]
//   node scripts/release/stage-updater.mjs --self-test
//
// Exit 1 with a clear message when an artifact has no signature sidecar (a
// manifest without a signature would make every client fail verification),
// when a macOS archive has no staging directory that names its architecture, or
// when two artifacts would land on the same name. Signatures are never printed.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, '..', '..');
const DEFAULT_OUT = join(REPO_ROOT, 'dist', 'updater');
const TAURI_CONFIG = join(REPO_ROOT, 'src-tauri', 'tauri.conf.json');
const MANIFEST_SCRIPT = join(REPO_ROOT, 'scripts', 'update-manifest.mjs');

export class StageError extends Error {}

const VERSION_RE = /^[0-9A-Za-z][0-9A-Za-z.+-]*$/;

// The two names the release workflow gives the macOS download-artifact dirs.
// Accepting the short form too keeps a local run against a renamed directory
// working without weakening the rule that the architecture must be explicit.
const MAC_STAGING_RE = /^(?:bundles-)?(?:macos|darwin)-(aarch64|x86_64)$/i;

const ARCH_TOKEN_RE = /(?:^|[^0-9a-z])(amd64|arm64|aarch64|x86_64|x64)(?![0-9a-z])/g;
const ARCH_BY_TOKEN = new Map([
  ['amd64', 'x86_64'],
  ['arm64', 'aarch64'],
  ['aarch64', 'aarch64'],
  ['x86_64', 'x86_64'],
  ['x64', 'x86_64'],
]);

function kindOf(fileName) {
  const lower = fileName.toLowerCase();
  if (lower.endsWith('.app.tar.gz')) return 'app';
  if (lower.endsWith('.appimage')) return 'appimage';
  if (lower.endsWith('.msi')) return 'msi';
  if (lower.endsWith('-setup.exe')) return 'nsis';
  return null;
}

// The AppImage bundler leaves the tools it downloaded to build the bundle
// (linuxdeploy and its plugin, both AppImage files) in `appimage/tools/`.
// They match kindOf('appimage') by name but are not app artifacts, so any
// path with a `tools` segment is skipped before classification.
function isBundlerTool(relPath) {
  return relPath.split(/[\\/]/).slice(0, -1).some((segment) => segment.toLowerCase() === 'tools');
}

function walk(dir, found = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith('.')) continue;
    const path = join(dir, entry.name);
    if (entry.isDirectory()) walk(path, found);
    else if (entry.isFile()) found.push(path);
  }
  return found;
}

function readConfig(options) {
  if (options.version && options.productName) {
    return { version: options.version, productName: options.productName };
  }
  let config = {};
  if (existsSync(TAURI_CONFIG)) config = JSON.parse(readFileSync(TAURI_CONFIG, 'utf8'));
  const version = options.version ?? config.version;
  const productName = options.productName ?? config.productName ?? 'git-desktop';
  if (typeof version !== 'string' || !VERSION_RE.test(version)) {
    throw new StageError('cannot determine a usable version (src-tauri/tauri.conf.json version or --version)');
  }
  if (typeof productName !== 'string' || productName.trim() === '') {
    throw new StageError('cannot determine a usable product name');
  }
  return { version, productName };
}

// Returns the architecture named by a staging directory on the artifact path.
function archFromStaging(relPath, root) {
  const segments = relPath.split(/[\\/]/).slice(0, -1);
  const candidates = [...new Set([...segments, basename(root)].filter(Boolean))];
  for (const segment of candidates) {
    const match = MAC_STAGING_RE.exec(segment);
    if (match) return match[1].toLowerCase();
  }
  return null;
}

function archTokensIn(fileName) {
  const stem = fileName.toLowerCase().replace(/\.app\.tar\.gz$/, '').replace(/\.[^.]+$/, '');
  return [...new Set([...stem.matchAll(ARCH_TOKEN_RE)].map((match) => ARCH_BY_TOKEN.get(match[1])))];
}

export function stageUpdater(options) {
  const root = resolve(options.dir ?? '');
  const out = resolve(options.out ?? DEFAULT_OUT);
  if (!options.dir || !existsSync(root) || !statSync(root).isDirectory()) {
    throw new StageError('--dir is not a directory: ' + (options.dir ?? '(missing)'));
  }
  if (root === out) throw new StageError('--out must not be the same directory as --dir');
  const { version, productName } = readConfig(options);
  if (!VERSION_RE.test(version)) throw new StageError('version is not usable in a file name: ' + version);

  const artifacts = walk(root)
    .filter((path) => kindOf(basename(path)) !== null)
    .filter((path) => !isBundlerTool(relative(root, path)))
    .sort();
  if (artifacts.length === 0) {
    throw new StageError(
      'no updater-installable artifacts found under ' + root +
        ' (expected AppImage, *-setup.exe, *.msi or *.app.tar.gz)',
    );
  }

  const planned = new Map();
  for (const source of artifacts) {
    const rel = relative(root, source);
    const kind = kindOf(basename(source));
    let destName = basename(source);
    if (kind === 'app') {
      const arch = archFromStaging(rel, root);
      if (arch === null) {
        throw new StageError(
          'cannot determine the architecture of ' + rel +
            ': a macOS .app.tar.gz must come from a bundles-macos-aarch64 or bundles-macos-x86_64 directory',
        );
      }
      const fromName = archTokensIn(destName);
      if (fromName.length > 0 && (fromName.length > 1 || fromName[0] !== arch)) {
        throw new StageError(
          rel + ' names architecture ' + fromName.join('/') + ' but sits in a staging directory for ' + arch,
        );
      }
      destName = productName + '_' + version + '_' + arch + '.app.tar.gz';
    }
    if (planned.has(destName)) {
      throw new StageError(
        'two staged artifacts would both be named ' + destName + ': ' + planned.get(destName).rel + ' and ' + rel,
      );
    }
    const sigPath = source + '.sig';
    if (!existsSync(sigPath) || !statSync(sigPath).isFile()) {
      throw new StageError('missing signature sidecar for ' + rel + ' (expected ' + basename(sigPath) + ')');
    }
    const signature = readFileSync(sigPath, 'utf8').trim();
    if (signature.length === 0) throw new StageError('signature sidecar is empty: ' + basename(sigPath));
    if (!/^[A-Za-z0-9+/]+={0,2}$/.test(signature.replace(/\s+/g, ''))) {
      throw new StageError('signature sidecar is not base64 minisign text: ' + basename(sigPath));
    }
    planned.set(destName, { source, sigPath, rel });
  }

  mkdirSync(out, { recursive: true });
  if (readdirSync(out).length > 0) {
    throw new StageError('output directory is not empty: ' + out + ' (remove stale staged files first)');
  }
  for (const [name, entry] of planned) {
    copyFileSync(entry.source, join(out, name));
    copyFileSync(entry.sigPath, join(out, name + '.sig'));
  }
  return { out, version, staged: [...planned.keys()].sort() };
}

function parseArgs(argv) {
  const options = { selfTest: false };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--self-test') { options.selfTest = true; continue; }
    if (arg === '--dir' || arg === '--out' || arg === '--version' || arg === '--product-name') {
      const value = argv[i + 1];
      if (!value || value.startsWith('--')) throw new StageError(arg + ' needs a value');
      options[arg === '--product-name' ? 'productName' : arg.slice(2)] = value;
      i += 1;
      continue;
    }
    throw new StageError('unknown argument: ' + arg);
  }
  return options;
}

export function selfTest() {
  const dir = mkdtempSync(join(tmpdir(), 'ai-git-stage-updater-'));
  try {
    const download = join(dir, 'download');
    const sig = 'A'.repeat(88);
    const put = (rel) => {
      const path = join(download, rel);
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, 'artifact ' + rel);
      writeFileSync(path + '.sig', sig);
      return path;
    };
    put('bundles-macos-aarch64/bundle/macos/git-desktop.app.tar.gz');
    put('bundles-macos-x86_64/bundle/macos/git-desktop.app.tar.gz');
    put('bundles-windows-x86_64/nsis/git-desktop_0.1.0_x64-setup.exe');
    put('bundles-windows-x86_64/msi/git-desktop_0.1.0_x64_en-US.msi');
    put('bundles-windows-aarch64/nsis/git-desktop_0.1.0_arm64-setup.exe');
    put('bundles-windows-aarch64/msi/git-desktop_0.1.0_arm64_en-US.msi');
    put('bundles-linux-x86_64/appimage/git-desktop_0.1.0_amd64.AppImage');
    put('bundles-linux-aarch64/appimage/git-desktop_0.1.0_aarch64.AppImage');
    // Everything below must be ignored by the staging step.
    put('bundles-macos-aarch64/bundle/macos/git-desktop_0.1.0_aarch64.dmg');
    put('bundles-linux-x86_64/deb/git-desktop_0.1.0_amd64.deb');
    put('bundles-linux-x86_64/rpm/git-desktop-0.1.0-1.x86_64.rpm');
    // The AppImage bundler's downloaded tools live under appimage/tools and
    // have no .sig sidecar; they must be ignored, not treated as artifacts.
    put('bundles-linux-x86_64/appimage/tools/linuxdeploy-07333c6-x86_64.AppImage');
    put('bundles-linux-x86_64/appimage/tools/linuxdeploy-plugin-appimage-x86_64.AppImage');
    mkdirSync(join(download, 'bundles-macos-aarch64/bundle/macos/git-desktop.app'), { recursive: true });
    writeFileSync(join(download, 'bundles-macos-aarch64/bundle/macos/git-desktop.app/Info.plist'), 'x');

    const out = join(dir, 'out');
    const result = stageUpdater({ dir: download, out, version: '0.1.0' });
    assert.deepEqual(result.staged, [
      'git-desktop_0.1.0_aarch64.AppImage',
      'git-desktop_0.1.0_aarch64.app.tar.gz',
      'git-desktop_0.1.0_amd64.AppImage',
      'git-desktop_0.1.0_arm64-setup.exe',
      'git-desktop_0.1.0_arm64_en-US.msi',
      'git-desktop_0.1.0_x64-setup.exe',
      'git-desktop_0.1.0_x64_en-US.msi',
      'git-desktop_0.1.0_x86_64.app.tar.gz',
    ]);
    const names = readdirSync(out).sort();
    assert.equal(names.length, 16);
    assert.ok(!names.includes('git-desktop.app.tar.gz'));
    for (const name of names) {
      assert.ok(!/\.(deb|rpm|dmg)$/i.test(name), name);
      assert.ok(existsSync(join(out, name)), name);
    }
    for (const name of result.staged) {
      assert.equal(readFileSync(join(out, name + '.sig'), 'utf8'), sig);
    }

    // The manifest generator must accept the staged directory unchanged.
    const base = 'https://github.com/example/git-desktop/releases/download/v0.1.0';
    const manifestOut = join(dir, 'latest.json');
    const run = spawnSync(
      process.execPath,
      [MANIFEST_SCRIPT, '--dir', out, '--base-url', base, '--version', '0.1.0', '--out', manifestOut],
      { encoding: 'utf8' },
    );
    assert.equal(run.status, 0, run.stderr);
    const manifest = JSON.parse(readFileSync(manifestOut, 'utf8'));
    assert.deepEqual(Object.keys(manifest.platforms).sort(), [
      'darwin-aarch64-app',
      'darwin-x86_64-app',
      'linux-aarch64-appimage',
      'linux-x86_64-appimage',
      'windows-aarch64-msi',
      'windows-aarch64-nsis',
      'windows-x86_64-msi',
      'windows-x86_64-nsis',
    ]);
    assert.equal(manifest.platforms['darwin-aarch64-app'].url, base + '/git-desktop_0.1.0_aarch64.app.tar.gz');
    assert.equal(manifest.platforms['darwin-x86_64-app'].url, base + '/git-desktop_0.1.0_x86_64.app.tar.gz');
    assert.equal(manifest.platforms['windows-x86_64-nsis'].url, base + '/git-desktop_0.1.0_x64-setup.exe');
    assert.equal(manifest.platforms['windows-x86_64-msi'].url, base + '/git-desktop_0.1.0_x64_en-US.msi');
    const manifestText = JSON.stringify(manifest);
    assert.ok(!manifestText.includes('.deb'));
    assert.ok(!manifestText.includes('.rpm'));
    assert.ok(!manifestText.includes('.dmg'));
    assert.ok(existsSync(join(dir, 'latest.audit.json')));

    // Missing, empty and malformed signature sidecars are hard errors.
    const missing = join(dir, 'missing');
    mkdirSync(missing, { recursive: true });
    const lone = join(missing, 'git-desktop_0.1.0_amd64.AppImage');
    writeFileSync(lone, 'x');
    assert.throws(() => stageUpdater({ dir: missing, out: join(dir, 'out-missing'), version: '0.1.0' }), /missing signature sidecar/);
    writeFileSync(lone + '.sig', '   \n');
    assert.throws(() => stageUpdater({ dir: missing, out: join(dir, 'out-missing'), version: '0.1.0' }), /signature sidecar is empty/);
    writeFileSync(lone + '.sig', 'not a signature!');
    assert.throws(() => stageUpdater({ dir: missing, out: join(dir, 'out-missing'), version: '0.1.0' }), /not base64/);

    // A macOS archive outside an architecture-named staging dir cannot be named.
    const flat = join(dir, 'flat');
    mkdirSync(flat, { recursive: true });
    writeFileSync(join(flat, 'git-desktop.app.tar.gz'), 'x');
    writeFileSync(join(flat, 'git-desktop.app.tar.gz.sig'), sig);
    assert.throws(() => stageUpdater({ dir: flat, out: join(dir, 'out-flat'), version: '0.1.0' }), /cannot determine the architecture/);

    // A stale output directory would mix two releases in one manifest.
    writeFileSync(join(out, 'stale.txt'), 'x');
    assert.throws(() => stageUpdater({ dir: download, out, version: '0.1.0' }), /not empty/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error('stage-updater: ' + error.message);
    process.exit(2);
  }
  if (options.selfTest) {
    selfTest();
    console.log('stage-updater self-test: OK (macOS rename, signatures, ignores, manifest hand-off)');
    return;
  }
  try {
    if (!options.dir) throw new StageError('--dir <dir> is required');
    const result = stageUpdater(options);
    console.log('stage-updater: staged ' + result.staged.length + ' artifact(s) for ' + result.version + ' into ' + result.out);
    for (const name of result.staged) console.log('  ' + name);
  } catch (error) {
    console.error('stage-updater: ' + error.message);
    process.exit(1);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
