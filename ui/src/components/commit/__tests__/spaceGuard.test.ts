/**
 * Guards for the disk-space pre-flight (DESIGN.md 2.10.3 「预检提示，避免半途失败」,
 * D119), pinned on the pure exports of SpaceGuardDialog.tsx plus two source-level
 * wiring checks on CommitPanel.tsx (the `list-nav-wiring.test.ts` posture).
 *
 * What each test defends, and the plausible edit each one catches:
 *
 * 1. **The predicate is exactly the engine's word.** `tight` interrupts, `silent`
 *    never does. A UI-side threshold added "just to be safe" here would be a second
 *    decider disagreeing with `space.rs` — the same two-deciders failure the DTO doc
 *    forbids for the volume role.
 * 2. **The figures come out of `formatSize`, not a copy of its output.** The
 *    expectation is computed from `formatSize` itself, so a second formatter appearing
 *    in the dialog — or the copy hard-coding a byte string — cannot make this pass,
 *    and changing `formatSize`'s rounding moves the expectation with it (which is the
 *    point: one formatter, one rounding, matching the disk tool the reader
 *    cross-checks against).
 * 3. **Every copy key exists in both locales and carries its interpolations.**
 *    check-i18n.mjs resolves literal `t()` calls; the volume-role keys are looked up
 *    through a map, so this is the only gate that connects them to the catalog.
 * 4. **The commit funnel is one gate, entered once.** The source-level guards prove
 *    `runCommit` reaches the commit only through the space gate (so the direct path
 *    and the EOL dialog's replays cannot skip it or run it twice), and that the
 *    gate's own failure path is silent — no `message.` call in the whole function —
 *    because D119 chose silence deliberately, opposite to the EOL guard's D32 lane.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import type { SpaceAdviceDto } from '../../../api/types';
import { formatSize } from '../../../lib/diffLayout';
import { shouldShowSpaceDialog, spaceFigures } from '../SpaceGuardDialog';
import { commit_en, commit_zh } from '../../../i18n/locales/commit';

const TIGHT: SpaceAdviceDto = { type: 'tight', neededBytes: 1_500_000, freeBytes: 3_000, volume: 'store' };

test('predicate: tight interrupts, silent never interrupts', () => {
  assert.equal(shouldShowSpaceDialog(TIGHT), true);
  assert.equal(shouldShowSpaceDialog({ type: 'silent' }), false);
});

test('figures: come from formatSize itself, never from a second formatter', () => {
  const figures = spaceFigures(TIGHT);
  // Null on either side would make the equality below pass vacuously — prove there
  // are real strings first.
  assert.notEqual(formatSize(TIGHT.neededBytes), null);
  assert.notEqual(formatSize(TIGHT.freeBytes), null);
  assert.deepEqual(figures, {
    needed: formatSize(TIGHT.neededBytes),
    free: formatSize(TIGHT.freeBytes),
    volumeKey: 'store',
  });
  // The volume role passes through untranslated; the other arm proves the dialog
  // cannot re-derive (i.e. hard-code "store") instead of repeating the engine's answer.
  const wt = spaceFigures({ ...TIGHT, volume: 'worktree' as const });
  assert.equal(wt?.volumeKey, 'worktree');
});

test('figures: silent has no figures; a refused number degrades to no-figures, never undefined text', () => {
  assert.equal(spaceFigures({ type: 'silent' }), null);
  // `number` on the wire can still arrive absent; the dialog then renders the blind
  // sentence. Pinning null here is what keeps 「undefined KB」 off the screen.
  const malformed: SpaceAdviceDto = {
    type: 'tight',
    neededBytes: undefined as unknown as number,
    freeBytes: 2048,
    volume: 'store',
  };
  assert.equal(spaceFigures(malformed), null);
  assert.equal(spaceFigures({ ...malformed, neededBytes: 2048, freeBytes: undefined as unknown as number }), null);
});

test('copy: every key the dialog names exists in both locales', () => {
  // Literal keys from the component, plus the two the VOLUME_KEYS map resolves to at
  // runtime (invisible to check-i18n.mjs because the lookup is computed), plus the
  // shared Cancel button the dialog reuses instead of adding its own.
  const leaves = [
    'spaceTitle',
    'spaceShort',
    'spaceShortBlind',
    'spaceVolumeStore',
    'spaceVolumeWorktree',
    'spaceOverestimate',
    'spaceOffHint',
    'spaceCommitAnyway',
    'cancel',
  ];
  for (const leaf of leaves) {
    assert.ok(leaf in commit_en, `commit.${leaf} missing from en-US`);
    assert.ok(leaf in commit_zh, `commit.${leaf} missing from zh-CN`);
  }
});

test('copy: interpolations are present, and no copy hard-codes a byte figure', () => {
  for (const catalog of [commit_en, commit_zh]) {
    for (const [key, params] of [
      ['spaceShort', ['{{needed}}', '{{free}}', '{{volume}}']],
      ['spaceShortBlind', ['{{volume}}']],
    ] as const) {
      const text = catalog[key];
      for (const token of params) {
        assert.ok(text.includes(token), `commit.${key} lost its ${token} interpolation`);
      }
    }
    // Byte figures arrive via interpolation from `formatSize` only; a hard-coded
    // "about 100 MB" in copy would contradict the very number the dialog prints.
    // The `typeof` test is not padding: a catalog holds nested groups (`sign`), so
    // an entry is only prose when it says it is.
    for (const [key, text] of Object.entries(catalog)) {
      if (!key.startsWith('space') || typeof text !== 'string') continue;
      assert.doesNotMatch(text, /\d+(\.\d+)?\s*(B|KB|MB|GB|TB)\b/i, `commit.${key} hard-codes a byte figure`);
    }
  }
});

/** Slice the panel source between two declaration markers. */
function segment(source: string, from: string, to: string | null): string {
  const start = source.indexOf(from);
  assert.notEqual(start, -1, `${from} not found in CommitPanel.tsx`);
  const end = to === null ? source.length : source.indexOf(to, start + from.length);
  assert.notEqual(end, -1, `${to} not found after ${from}`);
  return source.slice(start, end);
}

/** The panel both wiring guards slice. Read per guard so a missing file names
 *  the guard that needed it instead of failing the whole module at import. */
function readPanel(): string {
  return fs.readFileSync(path.resolve(import.meta.dirname, '../CommitPanel.tsx'), 'utf8');
}

test('wiring: runCommit reaches the commit only through the space gate', () => {
  const runCommit = segment(readPanel(), 'const runCommit = async', 'const guardSpaceThenCommit');
  // No direct commit from the entry point: both the non-EOL fallthrough and the
  // EOL-check-failed path go through the gate, so no commit can skip the pre-flight
  // and no path can pass it twice.
  assert.ok(!runCommit.includes('executeCommit('), 'runCommit calls executeCommit directly, bypassing the space gate');
  assert.equal(runCommit.split('guardSpaceThenCommit(').length - 1, 2, 'runCommit has two commit paths and both must enter the gate');
});

test('wiring: the gate dispatches assessSpace once and fails silently (D119, unlike EOL/D32)', () => {
  const gate = segment(readPanel(), 'const guardSpaceThenCommit = async', 'const executeCommit = async');
  assert.equal(gate.split("type: 'assessSpace'").length - 1, 1, 'the gate must dispatch exactly one assessSpace');
  assert.ok(gate.includes('catch {'), 'expected the bare silent catch, not a binding that invites an error path');
  // Silent means silent: the whole function carries no toast lane — the deliberate
  // opposite of the EOL guard's loud D32 fallback.
  assert.ok(!gate.includes('message.'), 'the space gate lost its deliberate silence');
  // And the guard's answers are the predicate's, not a re-derived threshold.
  assert.ok(gate.includes('shouldShowSpaceDialog(advice)'), 'the gate re-implements the show/hide decision');
});
