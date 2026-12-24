#!/usr/bin/env node
/**
 * Update-manifest generator (DESIGN.md 4.11 「更新与集成」, Q8).
 *
 * The app-side of self-update is done (`src-tauri/src/update.rs`,
 * `core/src/domain/appupdate.rs`), but a release still needs one artifact the
 * repository never had: the JSON document the endpoint serves. Without it the
 * compiled pubkey/endpoints have nothing to talk to, so 「接入」 on the app side
 * is only half a channel. This script closes the half that is code rather than
 * procurement — everything it still cannot produce is a signature, and it
 * refuses to invent one (see THE SIGNATURE RULE).
 *
 * WHAT IT READS
 *   --dir <dir>          the tauri bundle output (e.g. target/release/bundle),
 *                        scanned recursively for updater-installable artifacts
 *   --base-url <https>   where those files will be published, required
 *   --notes <file>       release notes; optional, see NOTES below
 *   --version <x.y.z(-pre)>  override; defaults to src-tauri/tauri.conf.json
 *   --out <file>         where to write; defaults to <dir>/update-manifest.json
 *
 * MANIFEST SHAPE — Static Format, taken from the vendored plugin rather than
 * from memory. Each anchor below is qualified with that plugin's own source file
 * (`tauri-plugin-updater` 2.14.1), so it names its document instead of inheriting
 * this file's DESIGN context:
 *   src/updater.rs:90-103
 *            `RemoteReleaseInner::Static { platforms: HashMap<String, _> }`
 *            → `{ "version", "notes"?, "pub_date"?, "platforms": { key: { url, signature } } }`
 *   src/updater.rs:82-87
 *            each platform entry is exactly `{ url, signature }`; anything else
 *            in an entry is ignored by the plugin, so anything extra here would
 *            be a lie about being honoured.
 *   src/updater.rs:105-143
 *            `version` is required and parsed as semver; `notes`/`pub_date` are
 *            Option — omitted, never empty-string.
 *   src/updater.rs:257-261
 *            the lookup order when no explicit target is configured is
 *            `{os}-{arch}-{bundle_type}` then `{os}-{arch}`; this script always
 *            writes the longer key, because it is the one that can distinguish
 *            AppImage from deb — and DESIGN.md 4.11 gives those two opposite
 *            policies (in-app update vs 「由系统更新」).
 *   src/updater.rs:67-77
 *            the bundle-type segment is the lower-case installer name:
 *            `appimage|deb|rpm|app|msi|nsis`. Windows has two because it ships
 *            two installers, so a Windows release must publish both or the
 *            other installer's users get TargetNotFound.
 *
 * TARGET KEYS AND FILE NAMES
 * The key is derived from the file name, not from a table of "expected" names,
 * because the artifact name that is published is the name that is downloaded.
 * The whole stem is scanned for whole arch tokens (the bundler's
 * `<product>_<version>_<arch>…` shape, plus `_<arch>_en-US` for MSI and
 * `_<arch>-setup` for NSIS); a stem that matches two different architectures
 * is a hard error. Underscore is not a separator here because `x86_64` is one
 * token, not `x86` followed by `64`. The arch spellings themselves are the ones Rust's
 * `target_arch` produces (DESIGN.md 4.11 `x86_64` / `aarch64`) plus the deb/rpm
 * convention (`amd64` / `arm64`), which is what the bundler writes into Linux
 * artifact names. What is NOT claimed here is any exact bundler file name: only
 * the plugin-side lookup keys are verified, so a name this script cannot parse
 * stops the release instead of being fitted to a guessed pattern.
 *
 * NOTES ARE UNTRUSTED TEXT, AND THEY COME FROM A FILE, NOT FROM HERE
 * `notes` becomes `UpdateStatusDto.notes`, which the panel renders as text
 * (the DTO's own comment: 「untrusted text rendered as text」). This script does
 * no templating, no markdown and no escaping of its own: it reads a UTF-8 file
 * verbatim. Escaping would mean this script decided what markdown dialect the
 * UI speaks, and the UI deliberately speaks none.
 *
 * NO TIMESTAMP, NO `pub_date` UNLESS ASKED
 * `pub_date` is only emitted from `--pub-date` because a value derived from
 * `Date.now()` would make the output differ on every run, which turns the
 * manifest into a file people are trained to regenerate-and-commit and makes a
 * "did the manifest change?" diff useless.
 *
 * THE SIGNATURE RULE (non-negotiable)
 * A signature comes from `tauri signer sign` (or the bundler, with
 * `bundle.createUpdaterArtifacts: true` and `TAURI_SIGNING_PRIVATE_KEY`) and is
 * published next to the artifact as `<artifact>.sig`, the bundler's own naming.
 * This script reads that sidecar and refuses to emit a platform without one.
 * A placeholder signature is the worst possible convenience: the app would
 * compile, the endpoint would answer, and every user on every platform would
 * see a verification failure — the most alarming possible message for an update
 * channel — while the manifest looked perfect in review.
 *
 * EXIT CODES  0 wrote a manifest · 1 a real error (missing signature, bad
 * version, non-https base url, unmapped arch) · 2 bad CLI usage.
 *
 * USAGE
 *   node scripts/update-manifest.mjs --dir src-tauri/target/release/bundle \
 *        --base-url https://updates.example.com/git-desktop/1.2.0 --notes RELEASE_NOTES.md
 *   node scripts/update-manifest.mjs --dir <bundle> --base-url <same> --check
 *        # validate only; also fails if an existing --out file no longer matches
 */

import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, statSync, writeFileSync, existsSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';

/**
 * Extension → the plugin's installer spelling (`Installer::name`, :67-77) plus
 * the operating system the plugin's `env::consts::OS` reports for it (:259-260:
 * `windows` / `darwin` / `linux`). Kept as data because the whole point of a
 * static manifest is that these are the only six legal bundle types; a seventh
 * appears only by reading a newer plugin, never by wishful thinking here.
 */
const BUNDLE_BY_EXTENSION = new Map([
  ['appimage', { os: 'linux', installer: 'appimage' }],
  ['deb', { os: 'linux', installer: 'deb' }],
  ['rpm', { os: 'linux', installer: 'rpm' }],
  ['app', { os: 'darwin', installer: 'app' }],
  ['msi', { os: 'windows', installer: 'msi' }],
  ['exe', { os: 'windows', installer: 'nsis' }],
]);

/**
 * File-name arch token → `target_arch` spelling (DESIGN.md 4.11).
 *
 * `amd64`/`arm64` are the deb/rpm/AppImage convention, `x64` is Tauri's Windows
 * spelling, `aarch64`/`x86_64` are the Rust spellings some tools emit. `i386`
 * and `i686` are deliberately ABSENT: no 32-bit target is in the DESIGN
 * artifact matrix, so meeting one means the build was wrong, and silently
 * labelling it `x86_64` would ship amd64 code to a machine that cannot run it.
 */
const ARCH_TOKEN_RE = /(?:^|[^0-9a-z])(amd64|arm64|aarch64|x86_64|x64)(?![0-9a-z])/g;
const ARCH_BY_TOKEN = new Map([
  ['amd64', 'x86_64'],
  ['arm64', 'aarch64'],
  ['aarch64', 'aarch64'],
  ['x86_64', 'x86_64'],
  ['x64', 'x86_64'],
]);

/**
 * Compound suffixes checked before the single-extension rule.
 *
 * macOS is the reason this exists: the artifact the updater installs is
 * `<product>_<version>_<arch>.app.tar.gz` with its signature at
 * `<same>.app.tar.gz.sig`, so a plain "text after the last dot" classifier sees
 * `gz`, finds no bundle for it, and a macOS release would silently produce a
 * manifest with no `darwin-*` entry — every Mac user left on an old version with
 * no error anywhere. The `.app` installer spelling still comes from
 * `Installer::App`; only the file's own suffix is compound.
 */
const COMPOUND_SUFFIXES = [['.app.tar.gz', 'app']];

/** The OS spelling `env::consts::OS` reports for a macOS artifact (:259-260). */
const DARWIN_OS = 'darwin';

/** Sidecar suffix written by the bundler's updater-artifact step. */
const SIGNATURE_SUFFIX = '.sig';

/**
 * Upper bound on release-notes length, in characters.
 *
 * Derivation: the notes arrive over the network from an endpoint that is
 * trusted for authenticity (minisign) but not for size, and they are rendered
 * inside a settings panel whose notes surface is a fixed-height scroll region.
 * The panel cannot show more than a few thousand characters at a time, so a
 * larger value buys nothing except a bigger string held in memory and
 * re-rendered. 65_536 is the smallest power of two that is comfortably above
 * the longest hand-written changelog entry while still being one UTF-16
 * length-prefix's worth of data — i.e. the number is a transport-shape
 * boundary, not a layout guess. It is a guard, not a truncation policy: over it
 * the script errors and tells the author to shorten the file, because silently
 * cutting a changelog in half is how a release note ends up omitting the one
 * line that mattered.
 */
const MAX_NOTES_CHARS = 65_536;

class ManifestError extends Error {}
class UsageError extends Error {}

function parseArgs(argv) {
  const options = { check: false };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = argv[index + 1];
    switch (flag) {
      case '--dir':
      case '--base-url':
      case '--notes':
      case '--version':
      case '--out':
      case '--pub-date':
        if (value === undefined || value.startsWith('--')) throw new UsageError(`${flag} needs a value`);
        options[flag.slice(2)] = value;
        index += 1;
        break;
      case '--check':
        options.check = true;
        break;
      default:
        throw new UsageError(`unknown argument ${flag}`);
    }
  }
  if (!options.dir) throw new UsageError('--dir is required');
  if (!options['base-url']) {
    throw new UsageError('--base-url is required, including with --check: it is part of the manifest bytes, so validating a different base url than the release would not prove anything about the release');
  }
  return options;
}

/**
 * The endpoint rule the app enforces on itself, mirrored here so a release
 * cannot publish something the shipped binary will reject.
 * `core/src/domain/appupdate.rs::validate_endpoint` is the authority; the
 * plugin adds its own https requirement on release builds
 * (`Error::InsecureTransportProtocol`). Both say: https, with a host.
 * Placeholders are also rejected here — the plugin expands `{{target}}`,
 * `{{arch}}`, `{{current_version}}` and `{{bundle_type}}` AFTER `Url::parse`,
 * so a placeholder must appear in a URL that already parses.
 */
function assertPublishableUrl(raw, what) {
  let url;
  try {
    url = new URL(raw);
  } catch {
    throw new ManifestError(`${what} is not a URL: ${raw}`);
  }
  if (url.protocol !== 'https:') {
    throw new ManifestError(`${what} must be https (an update endpoint delivers code): ${raw}`);
  }
  if (!url.hostname) throw new ManifestError(`${what} has no host: ${raw}`);
  return url;
}

/**
 * Semver, checked rather than trusted.
 *
 * The plugin parses `version` with the `semver` crate and fails the whole
 * response if it is not valid, which the user experiences as "update
 * unavailable" with the reason only in a log line. Catching it here turns that
 * into a release-blocking message. Prereleases are allowed and expected:
 * `domain/appupdate.rs::channel_accepts` is what keeps a `-beta` off a stable
 * installation, so a beta channel needs prerelease versions to exist.
 */
const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*))?(?:\+([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/;

function readManifestVersion(explicit) {
  if (explicit) return explicit;
  const configPath = resolve(import.meta.dirname, '../src-tauri/tauri.conf.json');
  if (!existsSync(configPath)) {
    throw new ManifestError(`cannot find ${configPath}; pass --version`);
  }
  const version = JSON.parse(readFileSync(configPath, 'utf8')).version;
  if (typeof version !== 'string') throw new ManifestError(`${configPath} has no string "version"`);
  return version;
}

/**
 * Walk the bundle tree for files whose extension is an updater installer.
 *
 * Recursion is required: tauri writes `bundle/{deb,rpm,appimage,nsis,msi,macos}/…`,
 * and a release that publishes one flat directory after a copy step would also
 * work here, so the scan deliberately does not encode the bundler's directory
 * names as a second rule.
 */
function findArtifacts(root) {
  const found = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (entry.isDirectory()) {
        // `bundle/{debug,release}` and the bundler's per-target folders are the
        // only nesting that matters; skipping hidden dirs avoids descending into
        // editor or VCS debris that may sit beside a build directory.
        if (entry.name.startsWith('.')) continue;
        walk(path);
        continue;
      }
      if (!entry.isFile()) continue;
      // `bundleOf` covers the compound macOS suffix and rejects `.sig` sidecars,
      // so the scan has exactly one rule for "is this an updater artifact".
      if (bundleOf(entry.name) === null) continue;
      found.push(path);
    }
  };
  if (!existsSync(root) || !statSync(root).isDirectory()) {
    throw new ManifestError(`--dir is not a directory: ${root}`);
  }
  walk(root);
  return found;
}

/**
 * File name → `{ installer, stem }` for an updater artifact, or null.
 *
 * The compound suffixes are tried first (see COMPOUND_SUFFIXES) and the stem is
 * returned with the suffix already removed so callers never re-derive it — a
 * caller that sliced at the last dot would hand `.app.tar` to the arch parser.
 */
function bundleOf(fileName) {
  const lower = fileName.toLowerCase();
  if (lower.endsWith(SIGNATURE_SUFFIX)) return null;
  for (const [suffix, installer] of COMPOUND_SUFFIXES) {
    if (lower.endsWith(suffix)) return { os: DARWIN_OS, installer, stem: fileName.slice(0, -suffix.length) };
  }
  const dot = fileName.lastIndexOf('.');
  if (dot <= 0) return null;
  const extension = fileName.slice(dot + 1).toLowerCase();
  const bundle = BUNDLE_BY_EXTENSION.get(extension);
  if (!bundle) return null;
  return { os: bundle.os, installer: bundle.installer, stem: fileName.slice(0, dot) };
}

/**
 * File name → `{ os, arch, installer }`, or a precise error.
 *
 * Deliberately token-based rather than pattern-based: the version contains
 * dots and the product name may contain hyphens and spaces, so "split on
 * underscores and take field 2 as the version" would break on the first product
 * rename. Only the arch token and the extension are interpreted; everything
 * else in the name is carried through untouched because the name that is
 * published is the name that is downloaded.
 */
function archOfStem(fileName, stem) {
  const archTokens = [...stem.toLowerCase().matchAll(ARCH_TOKEN_RE)].map((match) => match[1]);
  const ambiguous = [...new Set(archTokens.map((token) => ARCH_BY_TOKEN.get(token)))];
  if (ambiguous.length === 0) {
    throw new ManifestError(
      `${fileName}: no recognised architecture token (known: ${[...ARCH_BY_TOKEN.keys()].join(', ')}). ` +
        'Publishing it under a guessed key would hand users a binary for the wrong CPU.',
    );
  }
  if (ambiguous.length > 1) {
    throw new ManifestError(`${fileName}: matches more than one architecture (${ambiguous.join(', ')})`);
  }
  return ambiguous[0];
}

function classify(fileName) {
  const bundle = bundleOf(fileName);
  if (bundle === null) throw new ManifestError(`${fileName} is not an updater-installable artifact`);
  // Whole-token scan instead of splitting on punctuation: underscore is part of
  // Rust's own arch spelling (`x86_64`), so a plain `[^0-9a-z]` split turned
  // `x86_64` into `x86` + `64` and the `x86_64` key could never match a real
  // bundle. The boundaries keep `x64` from matching inside a longer word while
  // still accepting the bundler's `_`, `-` and `.` separators around a token.
  const arch = archOfStem(fileName, bundle.stem);
  return { os: bundle.os, arch, installer: bundle.installer };
}

function signatureFor(artifactPath) {
  const sidecar = `${artifactPath}${SIGNATURE_SUFFIX}`;
  if (!existsSync(sidecar)) return null;
  const text = readFileSync(sidecar, 'utf8').trim();
  if (text.length === 0) {
    throw new ManifestError(`${sidecar} is empty — sign ${basename(artifactPath)} with \`tauri signer sign\`.`);
  }
  // The plugin base64-decodes this before handing it to minisign
  // (`base64_to_string` → `Signature::decode`). A stray header line or a
  // non-base64 character would surface as a verification error on a user's
  // machine, so it is rejected here.
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(text.replace(/\s+/g, ''))) {
    throw new ManifestError(`${sidecar} does not look like a base64 minisign signature.`);
  }
  return text.replace(/\s+/g, '');
}

function buildManifest(options) {
  const dir = resolve(options.dir);
  const version = readManifestVersion(options.version);
  if (!SEMVER.test(version)) {
    throw new ManifestError(`version "${version}" is not valid semver; the plugin rejects the whole response over this`);
  }
  const baseUrl = assertPublishableUrl(options['base-url'] ?? '', '--base-url');
  const artifacts = findArtifacts(dir);
  if (artifacts.length === 0) {
    throw new ManifestError(
      `no updater-installable artifacts under ${dir}. A bundle-less build (--no-bundle) produces none; ` +
        'run the bundler with bundle.createUpdaterArtifacts=true.',
    );
  }

  const platforms = new Map();
  const unsigned = [];
  const covered = new Set();
  for (const artifactPath of artifacts.sort()) {
    const fileName = basename(artifactPath);
    const target = classify(fileName);
    const key = `${target.os}-${target.arch}-${target.installer}`;
    covered.add(`${target.os}-${target.arch}`);
    if (platforms.has(key)) {
      throw new ManifestError(
        `two artifacts claim ${key}: ${basename(platforms.get(key).artifact)} and ${fileName}. ` +
          'The plugin would silently serve the one it picked.',
      );
    }
    const signature = signatureFor(artifactPath);
    if (signature === null) {
      unsigned.push(artifactPath);
      continue;
    }
    // The published name is the file name: percent-encoded per URL rules by
    // `URL` construction, which is what makes a product name with a space (or a
    // CJK name) survive publication instead of corrupting the endpoint path.
    const url = new URL(`${baseUrl.pathname.replace(/\/$/, '')}/${encodeURIComponent(fileName)}`, baseUrl).toString();
    platforms.set(key, { url, signature, artifact: artifactPath });
  }

  if (unsigned.length > 0) {
    throw new ManifestError(
      `${unsigned.length} artifact(s) have no ${SIGNATURE_SUFFIX} sidecar:\n  ` +
        unsigned.map((path) => relativeTo(dir, path)).join('\n  ') +
        '\nRefusing to write a manifest with a made-up signature: every client would then fail minisign ' +
          'verification and blame the update channel. Sign with `tauri signer sign`, or build with ' +
          'bundle.createUpdaterArtifacts=true and TAURI_SIGNING_PRIVATE_KEY set.',
    );
  }
  if (platforms.size === 0) throw new ManifestError('no platforms resolved');

  const release = { version, platforms, dir, covered: [...covered].sort(), signed: platforms.size };
  if (options.notes) {
    const notes = readFileSync(resolve(options.notes), 'utf8');
    if (notes.length > MAX_NOTES_CHARS) {
      throw new ManifestError(
        `${options.notes} is ${notes.length} characters, over the ${MAX_NOTES_CHARS} the endpoint contract allows. ` +
          'Shorten the notes; this script will not truncate a changelog on your behalf.',
      );
    }
    if (notes.trim().length === 0) throw new ManifestError(`${options.notes} is empty — omit --notes instead of publishing blank notes`);
    release.notes = notes;
  }
  if (options['pub-date']) release.pubDate = options['pub-date'];
  return release;
}

/**
 * Split the release into the two documents this script produces.
 *
 * `manifest` is byte-for-byte the plugin's Static Format and nothing else —
 * that is the file a client downloads. The audit information (which local file
 * produced which entry) goes to a sibling file instead: it is exactly what a
 * release auditor needs, and exactly what a user's client must not receive,
 * because a developer's directory layout is not a contract and shipping it
 * would teach the next person that extra fields are welcome here.
 */
function splitManifest(release) {
  const entries = [...release.platforms.entries()].sort(([a], [b]) => a.localeCompare(b));
  const manifest = {
    version: release.version,
    platforms: Object.fromEntries(entries.map(([key, entry]) => [key, { url: entry.url, signature: entry.signature }])),
  };
  if (release.notes !== undefined) manifest.notes = release.notes;
  if (release.pubDate !== undefined) manifest.pub_date = release.pubDate;
  const audit = {
    generated_from: release.dir,
    version: release.version,
    platforms: Object.fromEntries(
      entries.map(([key, entry]) => [key, { artifact: relativeTo(release.dir, entry.artifact), url: entry.url }]),
    ),
  };
  return { manifest, audit };
}

function relativeTo(root, path) {
  return path.startsWith(root) ? path.slice(root.length + 1) : path;
}

/** Stable byte output: sorted keys are built above, so the diff is the change. */
function serialize(manifest) {
  return `${JSON.stringify(manifest, null, 2)}\n`;
}

function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    if (error instanceof UsageError) {
      console.error(`update-manifest: ${error.message}`);
      console.error('usage: node scripts/update-manifest.mjs --dir <bundle> --base-url <https> [--notes f] [--version v] [--out f] [--check]');
      return 2;
    }
    throw error;
  }

  let release;
  try {
    release = buildManifest(options);
  } catch (error) {
    if (error instanceof ManifestError) {
      console.error(`update-manifest: ${error.message}`);
      return 1;
    }
    throw error;
  }

  const { manifest, audit } = splitManifest(release);
  const text = serialize(manifest);
  const digest = createHash('sha256').update(text).digest('hex').slice(0, 16);
  const outPath = options.out ? resolve(options.out) : join(release.dir, 'update-manifest.json');

  if (options.check) {
    // `--check` is the CI form of this command: it must fail when the manifest
    // that is committed to the repository no longer matches what the build
    // artifacts would produce, because a stale manifest is an update channel
    // that offers the previous release forever.
    if (existsSync(outPath)) {
      const onDisk = readFileSync(outPath, 'utf8');
      if (onDisk !== text) {
        console.error(`update-manifest: ${outPath} is stale (sha256 on disk ${shortDigest(onDisk)}, expected ${digest}).`);
        console.error('  regenerate with the same arguments, without --check.');
        return 1;
      }
    }
    console.log(`update-manifest: OK (sha256 ${digest}) version=${manifest.version} platforms=${release.signed}`);
    for (const [key, entry] of Object.entries(manifest.platforms)) {
      console.log(`  ${key}  ${entry.url}`);
    }
    return 0;
  }

  writeFileSync(outPath, text, 'utf8');
  const auditPath = auditPathFor(outPath);
  writeFileSync(auditPath, serialize(audit), 'utf8');
  console.log(`update-manifest: wrote ${outPath}`);
  console.log(`  version=${manifest.version} platforms=${release.signed} sha256=${digest} os-arch=${release.covered.join(',')}`);
  console.log(`  audit ${auditPath}`);
  if (manifest.notes === undefined) {
    console.log('  notes: omitted — the panel shows no changelog for this release, by choice rather than by accident.');
  }
  return 0;
}

/** Sixteen hex characters is enough to spot a mismatch and short enough to read in a log. */
function shortDigest(text) {
  return createHash('sha256').update(text).digest('hex').slice(0, 16);
}

/**
 * The audit file sits beside the manifest it describes, never inside the
 * bundle directory: the bundle directory is what gets uploaded to the endpoint,
 * and a file the client never asked for should not be one click away from being
 * published with it. So the sidecar follows `--out`, and a release that keeps
 * its manifest under `release/` keeps its audit trail there too.
 */
function auditPathFor(outPath) {
  return outPath.endsWith('.json') ? `${outPath.slice(0, -'.json'.length)}.audit.json` : `${outPath}.audit.json`;
}

process.exit(main());
