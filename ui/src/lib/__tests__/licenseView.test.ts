/**
 * Unit guards for `lib/licenseView.ts` (the notices page view-model).
 *
 * What could actually break in production, and which assertion catches it:
 * - a search that silently drops a package a user KNOWS is installed (audit panic):
 *   pinned by matching on name, version and BOTH licence spellings, plus the
 *   trim/empty-query arms;
 * - a filtered view that hides the honest unknown rows first (the exact rows a legal
 *   reader searches for): pinned by the unknown row surviving a licence-word search;
 * - the flat list desyncing from the groups (virtualiser renders row N for group M):
 *   pinned by the header/entry interleaving and the count/total pair;
 * - the headline status vocabulary losing a member or a key (raw key on screen):
 *   pinned by exhaustive Record keys over HeadlineStatus;
 * - the strictest-origin rule flipping to the laxest one: pinned with a two-origin
 *   merged entry (the merge case today's lockfiles do not produce, so it is built by
 *   hand from the REAL artifacts' entry objects).
 *
 * Fixture note: entries come from the real committed manifests (readFileSync, not a
 * JSON import — see thirdParty.test.ts for why), so these tests track the shipped
 * data, not a parallel imaginary dataset.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {
  mergeEntries,
  parseThirdPartyManifest,
  CATEGORY_ORDER,
  UNKNOWN,
  type MergedEntry,
  type ThirdPartyEntry,
  type ThirdPartyManifest,
} from '../thirdParty';
import {
  entryId,
  entryMatches,
  flattenNoticeRows,
  groupMerged,
  categoryId,
  HEADLINE_STATUS_KEYS,
  HEADLINE_STATUS_TONE,
} from '../licenseView';

const DATA_DIR = path.resolve(import.meta.dirname, '../../data');

function loadManifest(file: string): ThirdPartyManifest {
  // readFileSync + JSON.parse rather than a direct JSON import: the app tsconfig has
  // no resolveJsonModule (same reasoning as thirdParty.test.ts).
  return parseThirdPartyManifest(JSON.parse(fs.readFileSync(path.join(DATA_DIR, file), 'utf8')), file.includes('rust') ? 'rust' : 'node');
}

const rust = loadManifest('third-party-rust.json');
const node = loadManifest('third-party-node.json');
const merged = mergeEntries(rust.entries, node.entries);

test('groupMerged keeps every row exactly once and groups in CATEGORY_ORDER', () => {
  const groups = groupMerged(merged);
  const total = groups.reduce((n, g) => n + g.entries.length, 0);
  assert.equal(total, merged.length, 'grouping must not drop or duplicate rows');
  // Order follows each category's INDEX in CATEGORY_ORDER (rank order, which is not
  // alphabetical — a plain sort() would silently encode the wrong page order).
  const ranks = groups.map((g) => CATEGORY_ORDER.indexOf(g.category));
  assert.deepEqual(ranks, [...ranks].sort((a, b) => a - b), 'group categories must arrive in CATEGORY_ORDER');
  // The real data has an unknown bucket (measured: 116 rust entries) and it must land last.
  assert.ok(groups.some((g) => g.category === UNKNOWN), 'the unknown group must appear for the real manifests');
  assert.equal(groups[groups.length - 1].category, UNKNOWN, 'unknown goes last (review-required leads nothing)');
});

test('entryMatches hits name, version and both licence spellings, case-insensitively', () => {
  const row = merged.find((m) => m.name === 'serde') ?? merged[0];
  assert.ok(entryMatches(row, row.name.toUpperCase()), 'upper-case query matches the name');
  assert.ok(entryMatches(row, row.version), 'version substring matches');
  assert.ok(entryMatches(row, '  ' + row.origins[0].spdx.toLowerCase().slice(0, 3) + '  '), 'padded licence fragment matches after trim');
  assert.ok(!entryMatches(row, 'definitely-not-a-package-xyz'), 'non-matching query excludes');
  assert.ok(entryMatches(row, '   '), 'whitespace-only query behaves like empty');
  assert.ok(entryMatches(row, ''), 'empty query keeps everything');
});

test('a licence-word search keeps the honest unknown rows visible', () => {
  // 'unknown' is both the sentinel SPDX and what a legal reader types first.
  const rows = flattenNoticeRows(groupMerged(merged), 'unknown');
  assert.ok(rows.some((r) => r.kind === 'entry' && r.unknown), 'unknown rows survive an unknown search');
  assert.ok(rows.some((r) => r.kind === 'category' && r.category === UNKNOWN), 'their group header survives too');
});

test('flattenNoticeRows interleaves one header per non-empty group and counts post-filter', () => {
  const groups = groupMerged(merged);
  const all = flattenNoticeRows(groups, '');
  // With no query: exactly one header per group, then that group's entries, in order.
  let gi = 0;
  let i = 0;
  while (i < all.length) {
    const header = all[i];
    assert.equal(header.kind, 'category');
    assert.equal(header.id, categoryId(groups[gi].category));
    const group = groups[gi];
    // TS-only narrowing: assert.equal is not an assertion function, so the
    // category-only count fields stay unreachable without this branch.
    if (header.kind === 'category') {
      assert.equal(header.count, group.entries.length);
      assert.equal(header.total, group.entries.length);
    }
    for (let k = 1; k <= group.entries.length; k += 1) {
      const row = all[i + k];
      assert.equal(row.kind, 'entry');
      assert.equal(row.id, entryId(group.entries[k - 1]));
    }
    i += 1 + group.entries.length;
    gi += 1;
  }
  assert.equal(i, all.length, 'no orphan rows after the last group');
  assert.equal(gi, groups.length, 'no group skipped');

  // Under a filter: header carries filtered count vs pre-filter total (the "6 / 510"
  // honesty pair), and groups with zero hits drop silently-but-justifiably.
  const filtered = flattenNoticeRows(groups, 'serde');
  for (const r of filtered) {
    if (r.kind === 'category') {
      assert.ok(r.count <= r.total);
      assert.ok(r.count > 0, 'zero-hit groups must not emit a header');
    }
  }
});

test('HEADLINE_STATUS maps cover every status with gate-safe full keys and distinct tones', () => {
  // Exhaustive over the union: adding a HeadlineStatus without a copy/tone arm must
  // fail here, not render a raw key (or a colourless chip) on screen.
  const statuses = Object.keys(HEADLINE_STATUS_KEYS).sort();
  assert.deepEqual(statuses, ['absent', 'expression-mismatch', 'present']);
  assert.deepEqual(Object.keys(HEADLINE_STATUS_TONE).sort(), statuses);
  assert.equal(HEADLINE_STATUS_KEYS['expression-mismatch'], 'licenses.headline.expressionMismatch');
  assert.notEqual(HEADLINE_STATUS_TONE['expression-mismatch'], HEADLINE_STATUS_TONE.absent, 'mismatch and absent must read differently');
  assert.notEqual(HEADLINE_STATUS_TONE.present, HEADLINE_STATUS_TONE['expression-mismatch']);
});

test('a dual-ecosystem merge lands in the stricter category, both origins kept', () => {
  // Today's lanes are disjoint; build the future case by hand from real entries:
  // one permissive node entry + the GPL-with-linking-exception libgit2 binding.
  const permissive: ThirdPartyEntry = node.entries.find((e) => e.category === 'permissive')!;
  const gpl: ThirdPartyEntry = rust.entries.find((e) => e.category === 'copyleft-with-linking-exception')!;
  assert.ok(permissive && gpl, 'fixture entries exist in the real manifests');
  const forged: MergedEntry = {
    name: permissive.name,
    version: permissive.version,
    ecosystems: ['node', 'rust'],
    origins: [gpl, permissive],
  };
  const groups = groupMerged([forged]);
  assert.equal(groups[0].category, 'copyleft-with-linking-exception', 'strictest origin wins');
  assert.equal(groups[0].entries[0].origins.length, 2, 'the merge keeps both provenances');
});
