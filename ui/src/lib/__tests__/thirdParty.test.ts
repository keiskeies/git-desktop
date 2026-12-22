/**
 * Unit guards for `lib/thirdParty.ts` (DESIGN.md 4.10 「发布生成第三方声明」).
 *
 * What could actually break in production, and which assertion catches it:
 * - the generator's canonical-stringify and the consumer's replica drifting apart, so
 *   every shipped manifest reports itself as tampered: pinned by re-hashing the REAL
 *   committed artifact and comparing to its own recorded contentHash;
 * - the validator letting a malformed artifact through, moving the crash from boot
 *   into the settings dialog: pinned by mutation tests;
 * - the unknown bucket being silently hidden: pinned by unknownView;
 * - the DESIGN headline rows silently losing an entry or an expression: pinned by
 *   headlineRows against the real artifacts.
 *
 * i18n fixture spellings: `scripts/check-i18n.mjs` harvests any bare dotted literal
 * whose head is a registered namespace (`licenses.…`) as a used translation key, so
 * the INVALID note-key fixtures below are assembled by concatenation — the runtime
 * string is identical, the scanner cannot mistake it for screen copy. The VALID note
 * keys written literally here are real leaves in `locales/licenses.ts`.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {
  canonicalStringify,
  CATEGORY_ORDER,
  contentHashOf,
  entryOrder,
  groupByCategory,
  headlineRows,
  mergeEntries,
  parseThirdPartyManifest,
  sortEntries,
  unknownView,
  UNKNOWN,
  type MergedEntry,
  type ThirdPartyEntry,
  type ThirdPartyManifest,
} from '../thirdParty';

const DATA_DIR = path.resolve(import.meta.dirname, '../../data');

function loadManifest(file: string): ThirdPartyManifest {
  // readFileSync + JSON.parse rather than a direct JSON import: the app tsconfig has
  // no resolveJsonModule, and the page is expected to import the artifact through
  // whatever mechanism the main agent wires up — the library itself must accept
  // `unknown`, which is exactly what a parsed JSON value is.
  return parseThirdPartyManifest(JSON.parse(fs.readFileSync(path.join(DATA_DIR, file), 'utf8')), file.includes('rust') ? 'rust' : 'node');
}

const rust = loadManifest('third-party-rust.json');
const node = loadManifest('third-party-node.json');

/** Run `fn`, assert it threw synchronously with `message` inside the Error text. */
function throwsWith(fn: () => unknown, message: RegExp): void {
  try {
    fn();
  } catch (e) {
    assert.match(String((e as Error).message), message);
    return;
  }
  assert.fail(`expected a throw matching ${message.source}`);
}

/** A minimal VALID node entry every validator test then breaks in one specific way.
 *  `over` is Record<string, unknown> on purpose: several tests inject values the
 *  TYPE rejects (an invented category) because the validator's job is to catch a
 *  generator that emits them — typing `over` to the interface would only prove
 *  tsc agrees with tsc. */
function baseEntry(over: Record<string, unknown> = {}): ThirdPartyEntry {
  return {
    ecosystem: 'node',
    name: 'demo',
    version: '1.0.0',
    source: 'registry.npmmirror.com',
    checksum: null,
    spdx: 'MIT',
    licenseDeclared: 'MIT',
    category: 'permissive',
    noteKeys: [],
    licenseFiles: [],
    provenance: 'package-lock',
    siblingHint: null,
    shipsWithRuntime: true,
    devOptional: false,
    ...over,
  } as ThirdPartyEntry;
}

function manifestWrapping(entries: unknown[]): Record<string, unknown> {
  return {
    schemaVersion: 1,
    ecosystem: 'node',
    contentHash: 'x'.repeat(64),
    sources: { cargoLock: 'a', packageLock: 'b', cargoLockPackages: 0, packageLockIncluded: entries.length },
    entries,
  };
}

/* ---------------- canonical form / hash ---------------- */

test('canonicalStringify pins the generator replica with literal fixtures', () => {
  // Drift check #1 (static): if anyone changes key sorting, array handling or
  // primitive rendering in EITHER implementation, these literals stop matching and
  // the contentHash pin below fails for every real artifact.
  assert.equal(canonicalStringify({}), '{}');
  assert.equal(canonicalStringify({ b: 'x', a: [null, true, 1, 's'] }), '{"a":[null,true,1,"s"],"b":"x"}');
  // Arrays keep their order (sorted upstream); re-sorting them here would silently
  // accept a generator change that reorders noteKeys or licenseFiles.
  assert.equal(canonicalStringify(['b', 'a']), '["b","a"]');
  // Unicode survives as JSON escaping of the string value, not raw bytes.
  assert.equal(canonicalStringify({ a: 'é' }), '{"a":"é"}');
});

test('contentHashOf reproduces the committed hashes of BOTH real artifacts', async () => {
  // Drift check #2 (end-to-end): the hash in the file was computed by
  // scripts/licenses.mjs; recomputing it here with the consumer's replica must
  // reproduce it byte-for-byte. If the two implementations diverge, or if someone
  // edits the JSON without re-running the generator, this fails.
  assert.equal(await contentHashOf(rust), rust.contentHash);
  assert.equal(await contentHashOf(node), node.contentHash);
  assert.notEqual(rust.contentHash, node.contentHash);
});

/* ---------------- validation ---------------- */

test('the real committed artifacts parse and are self-consistent', () => {
  assert.equal(rust.ecosystem, 'rust');
  assert.equal(node.ecosystem, 'node');
  // One entry per locked package: a generator that dropped or duplicated a
  // [[package]] stanza would break this without breaking anything else.
  assert.equal(rust.entries.length, rust.sources.cargoLockPackages);
  assert.equal(node.entries.length, node.sources.packageLockIncluded);
  // The committed byte order IS the documented order (byte-stability promise): an
  // unsorted artifact would make every regeneration look like a content change.
  for (const m of [rust, node]) {
    for (let i = 1; i < m.entries.length; i += 1) {
      assert.ok(entryOrder(m.entries[i - 1], m.entries[i]) <= 0, `${m.ecosystem} entry ${i} out of order`);
    }
  }
});

test('the validator rejects every shape drift the generator could regress into', () => {
  const good = [baseEntry()];
  assert.ok(parseThirdPartyManifest(manifestWrapping(good), 'node').entries.length === 1);

  throwsWith(() => parseThirdPartyManifest({ ...manifestWrapping(good), schemaVersion: 2 }, 'node'), /schemaVersion/);
  throwsWith(() => parseThirdPartyManifest({ ...manifestWrapping(good), entries: {} }, 'node'), /entries must be an array/);
  // A rust entry inside the node artifact = the generator wrote lanes crosswise.
  throwsWith(
    () => parseThirdPartyManifest(manifestWrapping([baseEntry({ ecosystem: 'rust' })]), 'node'),
    /expected "node" manifest/,
  );
  // An invented category would render under no group in the UI.
  throwsWith(() => parseThirdPartyManifest(manifestWrapping([baseEntry({ category: 'maybe-copyleft' })]), 'node'), /unknown category/);
  // A note key outside `licenses.note.<letters>` would be an untranslated raw
  // string on screen. Assembled by concatenation with an invalid tail (`note-`,
  // a hyphen the leaf pattern forbids) so the i18n scanner sees neither a valid
  // nor a harvestable dotted literal in this source.
  const bogusNote = ['licenses', '.note-', 'self'].join('');
  throwsWith(() => parseThirdPartyManifest(manifestWrapping([baseEntry({ noteKeys: [bogusNote] })]), 'node'), /licenses\.note\.\* key/);
  // spdx/category must agree about `unknown`, or an unknown entry hides from the
  // unknown banner while showing no licence text.
  throwsWith(() => parseThirdPartyManifest(manifestWrapping([baseEntry({ spdx: UNKNOWN })]), 'node'), /must agree about the unknown sentinel/);
  // …and a CONSISTENT unknown entry (both sides `unknown`) must validate: rejecting
  // it would make the generator's honest sentinel un-shippable.
  assert.ok(
    parseThirdPartyManifest(manifestWrapping([baseEntry({ spdx: UNKNOWN, category: UNKNOWN })]), 'node').entries.length === 1,
  );
});

test('the validator enforces lane-specific fields', () => {
  // Node lane: shipsWithRuntime/devOptional are mandatory — without them the page
  // cannot tell the auditor what is in the shipped bundle.
  const noFlags = { ...baseEntry() } as Record<string, unknown>;
  delete noFlags.shipsWithRuntime;
  delete noFlags.devOptional;
  throwsWith(() => parseThirdPartyManifest(manifestWrapping([noFlags]), 'node'), /shipsWithRuntime/);
  // Rust lane: vendoredLicences is how libgit2's GPL is surfaced at all; dropping
  // the field must not validate.
  const rustEntry = {
    ...baseEntry(),
    ecosystem: 'rust',
    vendoredLicences: [],
    provenance: 'registry-src',
  } as Record<string, unknown>;
  delete rustEntry.vendoredLicences;
  const rustWrap: Record<string, unknown> = { ...manifestWrapping([]), ecosystem: 'rust' };
  (rustWrap.entries as unknown[]).push(rustEntry);
  throwsWith(() => parseThirdPartyManifest(rustWrap, 'rust'), /vendoredLicences/);
});

/* ---------------- ordering ---------------- */

test('entryOrder compares code units, not locale collation', () => {
  // The generator uses `<`. localeCompare (the tempting "nicer" change) orders
  // 'antd' before 'Zlib' while code units order 'Zlib' first — switching it would
  // reshuffle the committed artifact against its own contentHash.
  assert.equal(entryOrder({ name: 'Zlib', version: '0.0.0' }, { name: 'antd', version: '0.0.0' }), -1);
  assert.equal(entryOrder({ name: 'a', version: '1.0.0' }, { name: 'a', version: '1.0.10' }), -1);
  assert.equal(entryOrder({ name: 'a', version: '1.0.0' }, { name: 'a', version: '1.0.0' }), 0);
});

test('sortEntries and unknownView never mutate their input', () => {
  const input = [baseEntry({ name: 'b' }), baseEntry({ name: 'a', spdx: UNKNOWN, category: UNKNOWN })];
  const before = JSON.stringify(input);
  sortEntries(input);
  unknownView(input);
  // React state arrays are shared; an in-place sort would re-render unrelated
  // components and break memo assumptions the page will rely on.
  assert.equal(JSON.stringify(input), before);
  assert.deepEqual(unknownView(input).map((e) => e.name), ['a']);
});

/* ---------------- grouping ---------------- */

test('category groups run from most-constraining to least, unknown last', () => {
  // Derivation lives in thirdParty.ts (binary-owed constraint order). The test pins
  // the endpoints the page layout depends on: the libgit2 class leads, `unknown`
  // trails but EXISTS — deleting it from the table would drop its group silently.
  assert.equal(CATEGORY_ORDER[0], 'copyleft-with-linking-exception');
  assert.equal(CATEGORY_ORDER[CATEGORY_ORDER.length - 1], UNKNOWN);
  assert.ok(CATEGORY_ORDER.includes('file-level-copyleft'));
  assert.ok(CATEGORY_ORDER.includes('attribution'));
  const groups = groupByCategory([
    baseEntry({ name: 'z', category: UNKNOWN, spdx: UNKNOWN }),
    baseEntry({ name: 'm', category: 'copyleft-with-linking-exception', spdx: 'MIT AND GPL-2.0-only WITH LicenseRef-libgit2-linking-exception' }),
    baseEntry({ name: 'p' }),
  ]);
  assert.deepEqual(groups.map((g) => g.category), ['copyleft-with-linking-exception', 'permissive', UNKNOWN]);
  assert.equal(groups[1].entries[0].name, 'p');
});

/* ---------------- unknown view + merge ---------------- */

test('unknownView surfaces exactly the unknown-sentinel entries', () => {
  // The commercial-audit failure mode is an omitted licence; if the sentinel value
  // in the library drifts from the generator's, unknownView returns [] on real
  // data and the banner shows "0 unreviewed" — this assertion fails instead.
  const u = unknownView(rust.entries);
  assert.ok(u.length > 0);
  assert.ok(u.every((e) => e.spdx === UNKNOWN && e.category === UNKNOWN));
  assert.equal(unknownView(node.entries).length, 0);
});

test('mergeEntries dedupes (name, version) across lanes keeping both provenances', () => {
  // Today the lanes are disjoint; the merge is for the first crate that ships via
  // both registries. Dropping `origins` here would erase one lane's checksum and
  // registry from the notice row — both are audit evidence.
  const r = baseEntry({ ecosystem: 'rust', name: 'shared', version: '2.0.0', checksum: 'rsum' } as Partial<ThirdPartyEntry>);
  const n = baseEntry({ name: 'shared', version: '2.0.0', checksum: 'nsum' });
  const merged: MergedEntry[] = mergeEntries([r], [n]);
  assert.equal(merged.length, 1);
  assert.deepEqual(merged[0].ecosystems, ['node', 'rust']);
  assert.equal(merged[0].origins.length, 2);
  // Different versions are different licences-bundles; collapsing them would hide a
  // dual-version lock (the repo really has two r-efi versions).
  assert.equal(mergeEntries(rust.entries, node.entries).length, rust.entries.length + node.entries.length);
});

/* ---------------- DESIGN 4.10 headline ---------------- */

test('every DESIGN 4.10 headline row resolves against the real artifacts, lucide honestly absent', () => {
  const rows = headlineRows(rust.entries, node.entries);
  const byDesign = new Map(rows.map((row) => [`${row.probe.design}/${row.probe.name}`, row]));
  // gix, git2, tauri, @tauri-apps/api, antd: present with the asserted expression.
  // A dependency swap or relicensing flips the status and fails here — that is the
  // design document and the build disagreeing, which must not pass silently.
  for (const key of ['gix/gix', 'git2-rs/git2', 'Tauri/tauri', 'Tauri/@tauri-apps/api', 'AntD/antd']) {
    assert.equal(byDesign.get(key)?.status, 'present', key);
  }
  // libgit2 carries no expected expression (expectSpdx null): its point is the risk
  // category, which the generator hard-throws on losing; the consumer double-checks.
  const lib = byDesign.get('libgit2/libgit2-sys');
  assert.equal(lib?.status, 'present');
  assert.equal(lib?.entry?.category, 'copyleft-with-linking-exception');
  // lucide: DESIGN lists it, the lockfile does not contain it yet (the UI uses
  // @ant-design/icons today). If someone installs lucide-react with an ISC licence
  // the status flips to 'present' and this line must be flipped with it — that is
  // the intended tripwire, not a stale expectation.
  assert.equal(byDesign.get('lucide/lucide-react')?.status, 'absent');
});

test('headlineRows distinguishes a changed expression from a missing dependency', () => {
  // Both are "DESIGN says X, build says Y" but need different fixes (doc drift vs
  // dropped dependency); a UI that shows one label for both misreports the audit.
  const rows = headlineRows(
    rust.entries.map((e) => (e.name === 'gix' ? { ...e, spdx: 'MPL-2.0' } : e)),
    [node.entries.find((e) => e.name !== 'antd') as ThirdPartyEntry],
  );
  const gix = rows.find((r) => r.probe.name === 'gix');
  assert.equal(gix?.status, 'expression-mismatch');
  const antd = rows.find((r) => r.probe.name === 'antd');
  assert.equal(antd?.status, 'absent');
  assert.equal(antd?.entry, null);
});
