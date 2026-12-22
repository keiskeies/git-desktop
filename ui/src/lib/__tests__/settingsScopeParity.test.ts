/**
 * The UI half of the settings parity contract: the same
 * `core/tests/fixtures/settings_effective_parity.json` the engine reads in
 * `core/tests/settings_parity.rs`, resolved through `effectiveAppearance`,
 * `effectiveGit` and `effectiveDiff`. See that Rust file for why the contract
 * needs an answer table at all (hand-written mirror + an engine that never calls
 * `effective` = nothing else notices merge drift) and why the fixture is read
 * from disk instead of copied.
 *
 * The asymmetry this test tolerates, deliberately: the Rust side resolves after
 * `Settings::load`, which runs `normalize` and clamps stored overrides; this side
 * merges an unnormalised document, because the interface resolves the document it
 * was handed. The clamp cases exist precisely so the two paths must still agree —
 * and `effectiveDiff` re-clamping `contextLines` is what makes them agree, not a
 * courtesy.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { defaultSettings, type RepositoryOverrides, type Settings } from '../../api/types';
import { CONTEXT_LINES_MAX, CONTEXT_LINES_MIN } from '../diffContext';
import { effectiveAppearance, effectiveDiff, effectiveGit, isOverrideEmpty } from '../settingsScope';
import { UI_SCALE_MAX, UI_SCALE_MIN } from '../../store/appStore';

/** Shared with the Rust reader: the whole point is one answer table, two readers. */
const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../../../core/tests/fixtures/settings_effective_parity.json',
);

/** The slots each reader is contracted to resolve — mirrors the Rust lists. */
const APPEARANCE_SLOTS = ['theme', 'uiScale'] as const;
const GIT_SLOTS = [
  'updateStrategy',
  'pushAutoUpdate',
  'updateStashChanges',
  'updateCleanDeleted',
  'protectedBranches',
] as const;
// Mirrors `DIFF_SLOTS` in core/tests/settings_parity.rs; the wire type is the
// referee (see the bindings assertion below), which is how `showBreadcrumbs` was
// caught missing from both lists at once.
const DIFF_SLOTS = [
  'viewMode',
  'whitespace',
  'highlight',
  'contextLines',
  'showWhitespaces',
  'showLineNumbers',
  'showIndentGuides',
  'softWrap',
  'alignChanges',
  'showBreadcrumbs',
  'collapseUnchanged',
  'syntaxHighlighting',
] as const;

type Fixture = {
  schemaVersion: number;
  global: {
    appearance?: Partial<Settings['appearance']>;
    git?: Partial<Settings['git']>;
    diff?: Partial<Settings['diff']>;
  };
  repositories: Record<string, RepositoryOverrides>;
  cases: {
    id: string;
    repository: string | null;
    expect: Record<string, unknown>;
  }[];
};

function readFixture(): Fixture {
  // Parsed rather than imported: the file lives outside `ui/` (outside the TS
  // project root), so an import would be resolved by the loader's accident rather
  // than by this path.
  return JSON.parse(fs.readFileSync(FIXTURE, 'utf8')) as Fixture;
}

/**
 * The fixture's global sections written over *this* reader's defaults, key by key.
 * The fixture is partial on purpose: filling the gaps from each side's own
 * defaults is what makes a drifted default visible, since the expectations are
 * written against values that deliberately disagree with the defaults.
 */
function document(fixture: Fixture): Settings {
  const base = defaultSettings();
  return {
    ...base,
    appearance: { ...base.appearance, ...fixture.global.appearance },
    git: { ...base.git, ...fixture.global.git },
    diff: { ...base.diff, ...fixture.global.diff },
    repositories: fixture.repositories,
  };
}

/**
 * `uiScale` is an `f32` on the engine, so a stored scale reaches this side over
 * the wire as the widened value (`0.8f32` → `0.800000011920929`) and the mirror
 * hands that back. Bit-exact comparison against a clean decimal would therefore
 * report real parity as drift. The band is the same one the Rust reader applies:
 * wide enough for a f32 round-trip inside the zoom range (the ulp at
 * `UI_SCALE_MAX` is ~1.2e-7) and far below the finest scale the interface can
 * produce, a whole percent (`ZOOM_STEP_PERCENT` in App.tsx, i.e. 0.01).
 */
const SCALE_TOLERANCE = 1e-6;

function answersMatch(expected: unknown, actual: unknown, key: string): void {
  if (typeof expected === 'number' && typeof actual === 'number') {
    assert.ok(
      Math.abs(expected - actual) <= SCALE_TOLERANCE,
      `${key}: expected ${expected}, resolved ${actual}`,
    );
    return;
  }
  assert.deepEqual(actual, expected, key);
}

/**
 * Resolve one case the way the components do: three scoped reads, projected onto
 * the slots the fixture answers. The reads are explicit property accesses rather
 * than a cast to `Record<string, unknown>`: the compiler then checks every slot
 * name against the resolved type, so a rename on either side is a compile error
 * here instead of an `undefined` that quietly compares unequal.
 */
function resolve(settings: Settings, repository: string | null): Record<string, unknown> {
  const appearance = effectiveAppearance(settings, repository);
  const git = effectiveGit(settings, repository);
  const diff = effectiveDiff(settings, repository);
  return {
    theme: appearance.theme,
    uiScale: appearance.uiScale,
    updateStrategy: git.updateStrategy,
    pushAutoUpdate: git.pushAutoUpdate,
    updateStashChanges: git.updateStashChanges,
    updateCleanDeleted: git.updateCleanDeleted,
    protectedBranches: git.protectedBranches,
    viewMode: diff.viewMode,
    whitespace: diff.whitespace,
    highlight: diff.highlight,
    contextLines: diff.contextLines,
    showWhitespaces: diff.showWhitespaces,
    showLineNumbers: diff.showLineNumbers,
    showIndentGuides: diff.showIndentGuides,
    softWrap: diff.softWrap,
    alignChanges: diff.alignChanges,
    showBreadcrumbs: diff.showBreadcrumbs,
    collapseUnchanged: diff.collapseUnchanged,
    syntaxHighlighting: diff.syntaxHighlighting,
  };
}

test('the shared fixture exists and answers every slot it is asked about', () => {
  const fixture = readFixture();
  assert.equal(fixture.schemaVersion, 1, 'the parity table has its own schema so readers can migrate');
  assert.ok(fixture.cases.length >= 8, `the table must cover the boundary cases, found ${fixture.cases.length}`);
  const expectedKeys = [...APPEARANCE_SLOTS, ...GIT_SLOTS, ...DIFF_SLOTS].sort();
  for (const item of fixture.cases) {
    assert.deepEqual(
      Object.keys(item.expect).sort(),
      expectedKeys,
      `case ${item.id}: \`expect\` must state every movable slot`,
    );
  }
});

test('every case resolves through the UI mirror to the shared answers', () => {
  const fixture = readFixture();
  const settings = document(fixture);
  for (const item of fixture.cases) {
    const actual = resolve(settings, item.repository);
    for (const key of Object.keys(item.expect)) {
      answersMatch(item.expect[key], actual[key], `case ${item.id}: ${key}`);
    }
  }
});

/**
 * The field names of a generated `_Serialize` block in `api/bindings.ts`.
 * `bindings.ts` is regenerated from the Rust types and `check-bindings` fails on
 * a stale copy, so its key set *is* the Rust struct's key set -- the only
 * in-repo artifact that reflects the engine's shape at test time. Reading it
 * beats asserting against an object literal this file also wrote, which would
 * pass no matter what the engine grows. Same source-reading technique as
 * `__tests__/accent-roles.test.ts` uses on `theme/tokens.css`.
 */
function bindingFields(name: string): string[] {
  const source = fs.readFileSync(
    path.resolve(import.meta.dirname, '../../api/bindings.ts'),
    'utf8',
  );
  const marker = `export type ${name}_Serialize = {`;
  const start = source.indexOf(marker);
  assert.ok(start >= 0, `${name} is not in the generated bindings — regenerate before pinning it`);
  const body = source.slice(start + marker.length);
  const end = body.indexOf('\n};');
  assert.ok(end >= 0, `${name}_Serialize block is unterminated`);
  return [...body.slice(0, end).matchAll(/^\t(\w+)\??:/gm)].map((match) => match[1]);
}

test('the projection matches the wire types the engine publishes', () => {
  // A slot added to `RepositoryOverrides` or `DiffSettings` lands here through
  // the regenerated bindings, so the three lists above cannot go stale while
  // every case stays green: an uncovered new slot fails this instead.
  assert.deepEqual(bindingFields('DiffSettings').sort(), [...DIFF_SLOTS].sort());
  assert.deepEqual(
    bindingFields('RepositoryOverrides').sort(),
    [...APPEARANCE_SLOTS, ...GIT_SLOTS, 'diff', 'trusted'].sort(),
    'every slot the override record offers must be covered by the projection',
  );
});

test('the clamp cases really exercise the ranges both sides claim', () => {
  // The fixture's clamped expectations are only meaningful if its inputs are
  // outside the ranges; a fixture edited into range would make both readers pass
  // without testing the clamp at all.
  const fixture = readFixture();
  const high = fixture.repositories['C:/repo/clamp-high'];
  const low = fixture.repositories['C:/repo/clamp-low'];
  assert.ok(high.uiScale! > UI_SCALE_MAX, 'the high case must exceed the zoom ceiling');
  assert.ok(high.diff!.contextLines! > CONTEXT_LINES_MAX, 'the high case must exceed the context ceiling');
  assert.ok(low.uiScale! < UI_SCALE_MIN, 'the low case must fall below the zoom floor');
  assert.ok(low.diff!.contextLines! < CONTEXT_LINES_MIN, 'the low case must fall below the context floor');
});

test('a trust-only record is not an override on either side', () => {
  // `RepositoryOverrides::is_empty` excludes trust, and `effective` ignores it;
  // both halves of that rule are pinned here because the panel's 恢复全部 affordance
  // reads `isOverrideEmpty` while the merge reads the effective views.
  const fixture = readFixture();
  assert.equal(isOverrideEmpty(fixture.repositories['C:/repo/trusted-only']), true);
  const settings = document(fixture);
  const caseRow = fixture.cases.find((item) => item.repository === 'C:/repo/trusted-only');
  assert.ok(caseRow, 'the table carries the trust-only case');
  const actual = resolve(settings, 'C:/repo/trusted-only');
  for (const key of Object.keys(caseRow.expect)) {
    answersMatch(caseRow.expect[key], actual[key], `trust-only: ${key}`);
  }
});

test('every override record is resolved by a case', () => {
  const fixture = readFixture();
  const used = new Set(fixture.cases.map((item) => item.repository));
  for (const key of Object.keys(fixture.repositories)) {
    assert.ok(used.has(key), `override record ${key} is resolved by no case`);
  }
});
