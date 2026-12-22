/**
 * Pure consumer for the generated third-party manifests (DESIGN.md 4.10
 * 「发布生成第三方声明」). The generator (`scripts/licenses.mjs`, plain Node ESM)
 * writes `src/data/third-party-rust.json` and `third-party-node.json`; this module is
 * the only thing the UI is allowed to read them through.
 *
 * Purity rules that keep it testable without a browser or a build step:
 * - no React, no DOM, no module-level side effects, no `node:` imports (the browser
 *   bundle and `node --test` must run the same code path; the only ambient global
 *   touched is the standard `crypto.subtle`, and only inside async hash helpers);
 * - every function takes `unknown` at the trust boundary and validates, because the
 *   JSON is committed output of a script another person may edit — parsing it blindly
 *   would turn a generator bug into a runtime crash inside a settings dialog;
 * - no licence identity (name, version, SPDX id) is restated here except as data.
 *
 * i18n: this file holds no user-facing strings. Data carries `licenses.…` key NAMES;
 * the page renders them with `t('licenses.<leaf>')`. Licence-text prose never appears
 * in any .ts file, because `scripts/check-i18n.mjs` scans .tsx? sources for raw copy.
 */

/* ------------------------------------------------------------------ */
/* schema types (mirror `scripts/licenses.mjs` output byte-for-byte)   */
/* ------------------------------------------------------------------ */

/** The honest sentinel the generator emits instead of guessing an SPDX id. */
export const UNKNOWN = 'unknown';

export type Ecosystem = 'rust' | 'node';

/**
 * Licence-risk groups the generator derives from what the lockfiles actually contain.
 * Membership is measured, not theoretical: copyleft-with-linking-exception exists for
 * the vendored libgit2 GPL, copyleft-option for the r-efi LGPL-in-an-OR, file-level
 * for the six MPL-2.0 crates, attribution for CC-BY-4.0.
 */
export type LicenceCategory =
  | 'permissive'
  | 'permissive-with-exception'
  | 'file-level-copyleft'
  | 'copyleft-option'
  | 'copyleft-with-linking-exception'
  | 'attribution'
  | 'unknown';

export interface VendoredLicence {
  path: string;
  spdx: string;
  exception: boolean;
}

export interface SiblingHint {
  version: string;
  spdx: string;
}

export interface ThirdPartyEntry {
  ecosystem: Ecosystem;
  name: string;
  version: string;
  source: string | null;
  checksum: string | null;
  spdx: string;
  licenseDeclared: string | null;
  category: LicenceCategory;
  /** i18n key NAMES (`licenses.note.*`) — rendered with `t()`, never displayed raw. */
  noteKeys: string[];
  licenseFiles: string[];
  /** Rust lane only: licence texts vendored inside the package (e.g. libgit2/COPYING). */
  vendoredLicences?: VendoredLicence[];
  provenance: string;
  siblingHint: SiblingHint | null;
  /** Node lane only. */
  shipsWithRuntime?: boolean;
  devOptional?: boolean;
}

export interface ManifestSources {
  cargoLock: string;
  packageLock: string;
  cargoLockPackages: number;
  packageLockIncluded: number;
}

export interface ThirdPartyManifest {
  schemaVersion: number;
  ecosystem: Ecosystem;
  contentHash: string;
  sources: ManifestSources;
  entries: ThirdPartyEntry[];
}

/* ------------------------------------------------------------------ */
/* validation (the only trust boundary)                                */
/* ------------------------------------------------------------------ */

const CATEGORIES: ReadonlySet<string> = new Set<LicenceCategory>([
  'permissive',
  'permissive-with-exception',
  'file-level-copyleft',
  'copyleft-option',
  'copyleft-with-linking-exception',
  'attribution',
  UNKNOWN,
]);

/**
 * Shapes like `licenses.note.` are matched as a regex, never as a bare string
 * literal: `scripts/check-i18n.mjs` treats every dotted literal whose head is a
 * registered namespace as a translation key, and a bare `'licenses.note.'` prefix
 * would be harvested as a key that intentionally has no locale leaf.
 */
const NOTE_KEY_RE = /^licenses\.note\.[a-zA-Z]+$/;

function fail(pathLabel: string, problem: string): never {
  throw new Error(`third-party manifest invalid: ${pathLabel} ${problem}`);
}

function isString(v: unknown): v is string {
  return typeof v === 'string' && v.length > 0;
}

function isStringOrNull(v: unknown): v is string | null {
  return v === null || (typeof v === 'string');
}

function checkObject(v: unknown, label: string): Record<string, unknown> {
  if (typeof v !== 'object' || v === null || Array.isArray(v)) fail(label, 'must be an object');
  return v as Record<string, unknown>;
}

function checkString(v: unknown, label: string): string {
  if (!isString(v)) fail(label, 'must be a non-empty string');
  return v;
}

function checkStringArray(v: unknown, label: string): string[] {
  if (!Array.isArray(v)) fail(label, 'must be an array of strings');
  return v.map((item, i) => {
    if (typeof item !== 'string') fail(`${label}[${i}]`, 'must be a string');
    return item;
  });
}

function checkEntry(raw: unknown, index: number, expected: Ecosystem): ThirdPartyEntry {
  const e = checkObject(raw, `entries[${index}]`);
  const label = `entries[${index}] (${String(e.name)}/${String(e.version)})`;
  const ecosystem = checkString(e.ecosystem, `${label}.ecosystem`);
  if (ecosystem !== 'rust' && ecosystem !== 'node') fail(`${label}.ecosystem`, `must be "rust" or "node", got ${ecosystem}`);
  // A rust entry mixed into the node manifest (or vice versa) means the generator
  // wrote to the wrong file; the lanes are separate artifacts by design.
  if (ecosystem !== expected) fail(`${label}.ecosystem`, `expected "${expected}" manifest, got "${ecosystem}" entry`);
  const name = checkString(e.name, `${label}.name`);
  const version = checkString(e.version, `${label}.version`);
  const category = checkString(e.category, `${label}.category`);
  if (!CATEGORIES.has(category)) fail(`${label}.category`, `unknown category "${category}"`);
  const spdx = checkString(e.spdx, `${label}.spdx`);
  if (!isStringOrNull(e.source)) fail(`${label}.source`, 'must be a string or null');
  if (!isStringOrNull(e.checksum)) fail(`${label}.checksum`, 'must be a string or null');
  if (!isStringOrNull(e.licenseDeclared)) fail(`${label}.licenseDeclared`, 'must be a string or null');
  const noteKeys = checkStringArray(e.noteKeys, `${label}.noteKeys`);
  for (const k of noteKeys) {
    if (!NOTE_KEY_RE.test(k)) fail(`${label}.noteKeys`, `"${k}" is not a licenses.note.* key`);
  }
  const licenseFiles = checkStringArray(e.licenseFiles, `${label}.licenseFiles`);
  const provenance = checkString(e.provenance, `${label}.provenance`);
  // An unknown-sentinel entry whose category is NOT unknown would hide the entry
  // from the unknown view while offering no licence to display — reject the split.
  if ((spdx === UNKNOWN) !== (category === UNKNOWN)) {
    fail(`${label}`, 'spdx and category must agree about the unknown sentinel');
  }
  const entry: ThirdPartyEntry = {
    ecosystem,
    name,
    version,
    source: e.source,
    checksum: e.checksum,
    spdx,
    licenseDeclared: e.licenseDeclared,
    category: category as LicenceCategory,
    noteKeys,
    licenseFiles,
    provenance,
    siblingHint: null,
  };
  if (e.siblingHint !== null) {
    const h = checkObject(e.siblingHint, `${label}.siblingHint`);
    entry.siblingHint = {
      version: checkString(h.version, `${label}.siblingHint.version`),
      spdx: checkString(h.spdx, `${label}.siblingHint.spdx`),
    };
  }
  if (ecosystem === 'rust') {
    if (!Array.isArray(e.vendoredLicences)) fail(`${label}.vendoredLicences`, 'rust entries must carry an array');
    entry.vendoredLicences = (e.vendoredLicences as unknown[]).map((rv, vi) => {
      const v = checkObject(rv, `${label}.vendoredLicences[${vi}]`);
      return {
        path: checkString(v.path, `${label}.vendoredLicences[${vi}].path`),
        spdx: checkString(v.spdx, `${label}.vendoredLicences[${vi}].spdx`),
        exception: v.exception === true,
      };
    });
  } else {
    if (typeof e.shipsWithRuntime !== 'boolean') fail(`${label}.shipsWithRuntime`, 'node entries must carry a boolean');
    if (typeof e.devOptional !== 'boolean') fail(`${label}.devOptional`, 'node entries must carry a boolean');
    entry.shipsWithRuntime = e.shipsWithRuntime;
    entry.devOptional = e.devOptional;
  }
  return entry;
}

/**
 * Parse-and-validate one manifest. Throws a `third-party manifest invalid: …` Error
 * pinpointing the first offending field path; returns the typed manifest otherwise.
 * `expected` pins which lane the file claims to be — a rust entry inside
 * third-party-node.json is a generator bug we want at boot, not a silent mislabel.
 */
export function parseThirdPartyManifest(raw: unknown, expected: Ecosystem): ThirdPartyManifest {
  const o = checkObject(raw, 'manifest');
  if (o.schemaVersion !== 1) fail('schemaVersion', `must be 1, got ${String(o.schemaVersion)}`);
  const ecosystem = checkString(o.ecosystem, 'ecosystem');
  if (ecosystem !== expected) fail('ecosystem', `file claims "${ecosystem}" but is loaded as "${expected}"`);
  const contentHash = checkString(o.contentHash, 'contentHash');
  const sourcesRaw = checkObject(o.sources, 'sources');
  const sources: ManifestSources = {
    cargoLock: checkString(sourcesRaw.cargoLock, 'sources.cargoLock'),
    packageLock: checkString(sourcesRaw.packageLock, 'sources.packageLock'),
    cargoLockPackages: checkNonNegativeInt(sourcesRaw.cargoLockPackages, 'sources.cargoLockPackages'),
    packageLockIncluded: checkNonNegativeInt(sourcesRaw.packageLockIncluded, 'sources.packageLockIncluded'),
  };
  if (!Array.isArray(o.entries)) fail('entries', 'must be an array');
  const entries = (o.entries as unknown[]).map((e, i) => checkEntry(e, i, expected));
  return { schemaVersion: 1, ecosystem, contentHash, sources, entries };
}

function checkNonNegativeInt(v: unknown, label: string): number {
  if (typeof v !== 'number' || !Number.isInteger(v) || v < 0) fail(label, 'must be a non-negative integer');
  return v;
}

/* ------------------------------------------------------------------ */
/* canonical form + content hash                                       */
/* ------------------------------------------------------------------ */

/**
 * Byte-for-byte replica of `canonicalStringify` in `scripts/licenses.mjs`: object
 * keys sorted (order-independent canonical form), arrays keep order, primitives via
 * JSON.stringify. The generator hashes THIS form into `contentHash`; the pinned test
 * fails the moment either side drifts, so the two implementations cannot diverge
 * silently (drift would make every shipped manifest look tampered-with or stale).
 */
export function canonicalStringify(value: unknown): string {
  if (value === null || typeof value !== 'object') return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonicalStringify).join(',')}]`;
  const keys = Object.keys(value as Record<string, unknown>).sort();
  const parts = keys.map((k) => `${JSON.stringify(k)}:${canonicalStringify((value as Record<string, unknown>)[k])}`);
  return `{${parts.join(',')}}`;
}

async function sha256Hex(text: string): Promise<string> {
  const bytes = new TextEncoder().encode(text);
  const digest = await globalThis.crypto.subtle.digest('SHA-256', bytes);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
}

/**
 * Recompute the content hash of a parsed manifest: sha256 over the canonical
 * `{ schemaVersion, ecosystem, sources, entries }` payload — exactly the shape the
 * generator hashed. Async because browsers expose sha256 only via `crypto.subtle`;
 * callers can kick it off once at dialog open and ignore it until it resolves.
 */
export async function contentHashOf(manifest: ThirdPartyManifest): Promise<string> {
  const payload = {
    schemaVersion: manifest.schemaVersion,
    ecosystem: manifest.ecosystem,
    sources: manifest.sources,
    entries: manifest.entries,
  };
  return sha256Hex(canonicalStringify(payload));
}

/* ------------------------------------------------------------------ */
/* deterministic ordering                                              */
/* ------------------------------------------------------------------ */

/**
 * Total order: name, then version, both as UTF-16 code units (`<`), mirroring the
 * generator's comparator exactly — the artifact order, the UI order and the hash
 * must all agree, and `localeCompare` would make them machine-dependent.
 */
export function entryOrder(a: { name: string; version: string }, b: { name: string; version: string }): number {
  return a.name < b.name ? -1 : a.name > b.name ? 1 : a.version < b.version ? -1 : a.version > b.version ? 1 : 0;
}

/** Sorted copy; the input array is never mutated (React state safety). */
export function sortEntries(entries: readonly ThirdPartyEntry[]): ThirdPartyEntry[] {
  return [...entries].sort(entryOrder);
}

/* ------------------------------------------------------------------ */
/* grouping                                                            */
/* ------------------------------------------------------------------ */

/**
 * Display order = descending constraint the SHIPPED BINARY owes someone:
 * 1. copyleft-with-linking-exception — GPL-2.0 text actually links into the binary;
 *    the exception permits that linkage but its terms must be honoured (libgit2).
 * 2. copyleft-option — copyleft is only reachable by choosing that option in an OR
 *    (r-efi offers LGPL-2.1-or-later alongside MIT/Apache).
 * 3. file-level-copyleft — obligations attach to specific files (MPL-2.0), narrower
 *    than the whole-binary reach of the two above.
 * 4. attribution — credit owed on distribution (CC-BY-4.0) but no source duty.
 * 5. permissive-with-exception — the LLVM exception ADDS permission to Apache-2.0;
 *    as a constraint it is exactly permissive, but it is its own group because the
 *    note text differs and a reader must be able to see it was evaluated.
 * 6. permissive — no constraint beyond the notice itself.
 * 7. unknown — not "safest" but "review required": it goes last so the flagged
 *    groups lead the page, and the unknown banner (see `unknownView`) carries the
 *    count independently of position.
 */
const CATEGORY_RANK: Record<LicenceCategory, number> = {
  'copyleft-with-linking-exception': 1,
  'copyleft-option': 2,
  'file-level-copyleft': 3,
  attribution: 4,
  'permissive-with-exception': 5,
  permissive: 6,
  [UNKNOWN]: 7,
};

/** Stable list of all categories, lowest rank first; export so the page can render
 *  empty groups with a "(0)" count instead of letting a group vanish silently. */
export const CATEGORY_ORDER: readonly LicenceCategory[] = (
  Object.keys(CATEGORY_RANK) as LicenceCategory[]
).sort((a, b) => CATEGORY_RANK[a] - CATEGORY_RANK[b] || (a < b ? -1 : 1));

export interface CategoryGroup {
  category: LicenceCategory;
  entries: ThirdPartyEntry[];
}

/** Group every entry, groups in CATEGORY_ORDER, entries within a group sorted. */
export function groupByCategory(entries: readonly ThirdPartyEntry[]): CategoryGroup[] {
  const buckets = new Map<LicenceCategory, ThirdPartyEntry[]>();
  for (const e of entries) {
    const list = buckets.get(e.category);
    if (list) list.push(e);
    else buckets.set(e.category, [e]);
  }
  return CATEGORY_ORDER.filter((c) => buckets.has(c)).map((category) => ({
    category,
    entries: sortEntries(buckets.get(category) as ThirdPartyEntry[]),
  }));
}

/* ------------------------------------------------------------------ */
/* unknown view                                                        */
/* ------------------------------------------------------------------ */

/**
 * The entries whose licence this generator could NOT establish offline. The UI must
 * render them prominently (banner + list): an omitted licence is the exact failure
 * mode a commercial audit looks for, so silence here is worse than an ugly count.
 */
export function unknownView(entries: readonly ThirdPartyEntry[]): ThirdPartyEntry[] {
  return sortEntries(entries.filter((e) => e.spdx === UNKNOWN));
}

/* ------------------------------------------------------------------ */
/* cross-source merge (dedupe)                                         */
/* ------------------------------------------------------------------ */

export interface MergedEntry {
  name: string;
  version: string;
  /** Both ecosystems when the same name+version shipped through both lanes. */
  ecosystems: Ecosystem[];
  /** The original per-lane entries, in `ecosystems` order — full provenance kept. */
  origins: ThirdPartyEntry[];
}

/**
 * Dedupe across sources by (name, version) — two ecosystems are two independent
 * acquisitions of (arguably) the same licence grant, so one display row may list it
 * once while keeping BOTH provenances (checksum, registry, file paths) attached.
 * Current measurement: the two manifests are disjoint (0 shared keys), so today this
 * is a no-op; the merge is still implemented and tested because a future workspace
 * dependency published to both registries would otherwise render twice.
 */
export function mergeEntries(
  rust: readonly ThirdPartyEntry[],
  node: readonly ThirdPartyEntry[],
): MergedEntry[] {
  const byKey = new Map<string, MergedEntry>();
  const feed = (e: ThirdPartyEntry) => {
    const key = `${e.name}\u0000${e.version}`;
    const m = byKey.get(key);
    if (m) {
      if (!m.ecosystems.includes(e.ecosystem)) m.ecosystems.push(e.ecosystem);
      m.origins.push(e);
    } else {
      byKey.set(key, { name: e.name, version: e.version, ecosystems: [e.ecosystem], origins: [e] });
    }
  };
  for (const e of rust) feed(e);
  for (const e of node) feed(e);
  const merged = [...byKey.values()];
  merged.sort(entryOrder);
  for (const m of merged) m.ecosystems.sort((a, b) => (a < b ? -1 : 1));
  return merged;
}

/* ------------------------------------------------------------------ */
/* i18n key derivation                                                 */
/* ------------------------------------------------------------------ */

// Built by join, not a bare dotted literal: `scripts/check-i18n.mjs` harvests
// literals whose head is a registered namespace as USED keys, and a prefix string
// is not a key any locale defines.
const KEY_PREFIX = ['licenses', 'category'].join('.');

/**
 * The locale leaf for a category (`licenses.category.<category>`; the leaf name is
 * the category value verbatim — kebab-case in both locales, verified by the i18n
 * gate). Callers render it with a runtime-computed key, so the static scanner
 * cannot verify the leaf exists; the locale file is pinned to contain one leaf per
 * CATEGORY_ORDER member by comment contract plus the completeness gate.
 */
export function categoryKey(category: LicenceCategory): string {
  return `${KEY_PREFIX}.${category}`;
}

/* ------------------------------------------------------------------ */
/* DESIGN 4.10 headline cross-check                                    */
/* ------------------------------------------------------------------ */

export interface HeadlineProbe {
  /** Label used in DESIGN.md 4.10, for the audit report only. */
  design: string;
  ecosystem: Ecosystem;
  /** Exact package name the design row refers to in this repository's lockfiles. */
  name: string;
  /** The expression DESIGN 4.10 asserts; `null` when the design only names a risk. */
  expectSpdx: string | null;
}

/**
 * The "important six" hand-listed in DESIGN.md 4.10 that ARE lockfile packages:
 * gix, libgit2 (via its `libgit2-sys` binding crate, which VENDORS the C library),
 * git2-rs (`git2`), Tauri (`tauri` + the renderer-side `@tauri-apps/api`), AntD
 * (`antd`), lucide (`lucide-react`).
 */
export const HEADLINE_PROBES: readonly HeadlineProbe[] = [
  { design: 'gix', ecosystem: 'rust', name: 'gix', expectSpdx: 'MIT OR Apache-2.0' },
  { design: 'libgit2', ecosystem: 'rust', name: 'libgit2-sys', expectSpdx: null },
  { design: 'git2-rs', ecosystem: 'rust', name: 'git2', expectSpdx: 'MIT OR Apache-2.0' },
  { design: 'Tauri', ecosystem: 'rust', name: 'tauri', expectSpdx: 'MIT OR Apache-2.0' },
  { design: 'Tauri', ecosystem: 'node', name: '@tauri-apps/api', expectSpdx: 'MIT OR Apache-2.0' },
  { design: 'AntD', ecosystem: 'node', name: 'antd', expectSpdx: 'MIT' },
  { design: 'lucide', ecosystem: 'node', name: 'lucide-react', expectSpdx: 'ISC' },
];

/**
 * JetBrains Mono (DESIGN 4.11 font) is intentionally NOT a probe above: a font asset
 * never enters a lockfile, so no lockfile-derived manifest can vouch for it. The
 * notice page renders it as a standing manual row until packaging lands the
 * OFL-1.1 file (measured on disk: no font file exists in this tree yet), see the
 * FONT_ASSET_NOTE key.
 */
export const FONT_ASSET_NOTE = 'licenses.fontNote' as const;

export type HeadlineStatus = 'present' | 'expression-mismatch' | 'absent';

export interface HeadlineRow {
  probe: HeadlineProbe;
  status: HeadlineStatus;
  /** The matching entry when found. */
  entry: ThirdPartyEntry | null;
}

/**
 * Presence + assertion check of the DESIGN 4.10 headline rows against the parsed
 * manifests. `expression-mismatch` (found, but not the expression the design asserts)
 * is deliberately distinct from `absent`: one means the design doc drifted, the other
 * means the dependency was dropped — different fixes, same silent-UI bug if merged.
 */
export function headlineRows(rust: readonly ThirdPartyEntry[], node: readonly ThirdPartyEntry[]): HeadlineRow[] {
  const find = (p: HeadlineProbe): ThirdPartyEntry | null => {
    const lane = p.ecosystem === 'rust' ? rust : node;
    return lane.find((e) => e.name === p.name) ?? null;
  };
  return HEADLINE_PROBES.map((probe) => {
    const entry = find(probe);
    let status: HeadlineStatus = 'absent';
    if (entry) status = probe.expectSpdx === null || entry.spdx === probe.expectSpdx ? 'present' : 'expression-mismatch';
    return { probe, status, entry };
  });
}
