import test from 'node:test';
import assert from 'node:assert/strict';

import { defaultSettings } from '../../api/types';
import type { PartialDiffSettings, RepositoryOverrides, Settings } from '../../api/types';
import {
  clampScale,
  DIFF_OVERRIDE_KEYS,
  effectiveAppearance,
  effectiveDiff,
  effectiveGit,
  emptyDiffOverridePatch,
  hasAnyOverride,
  hasDiffBlock,
  hasDiffOverride,
  hasScalarOverride,
  hasScalarSectionOverride,
  isDiffBlockEmpty,
  isOverrideEmpty,
  normalizeOverrideNulls,
  repositoryOverrides,
  SCALAR_OVERRIDE_KEYS,
  sectionScalarKeys,
} from '../settingsScope';

/**
 * Contract tests for settingsScope.ts as the UI mirror of `Settings::effective`
 * in core/src/settings.rs. Every assertion names the Rust-side anchor it is
 * mirroring. Where the two sides drift, the Rust side is the authority
 * (TASK-purelogic-tests §3a): these tests pin the RUST semantics, so a drift in
 * the mirror shows up red here instead of silently shipping.
 */

const REPO = 'D:/repo/a';
const OTHER = 'D:/repo/b';

/** One settings document with `overrides` registered for REPO (fresh per call — the scoped cache keys on identity). */
function settingsWith(overrides: RepositoryOverrides, extra?: Partial<Settings>): Settings {
  const settings = { ...defaultSettings(), ...extra };
  settings.repositories = { [REPO]: overrides };
  return settings;
}

test('effectiveGit: pushAutoUpdate override flows into the view (Rust Settings::effective, settings.rs:686-688)', () => {
  const on = settingsWith({ pushAutoUpdate: true });
  assert.equal(on.git.pushAutoUpdate, false, 'precondition: global default is false (defaultSettings mirrors settings.rs:346)');
  assert.equal(effectiveGit(on, REPO).pushAutoUpdate, true);

  // Some(false) over a global true must also apply — Rust `if let Some(auto_update)` overrides with false too.
  const off = settingsWith({ pushAutoUpdate: false }, { git: { ...defaultSettings().git, pushAutoUpdate: true } });
  assert.equal(off.git.pushAutoUpdate, true, 'precondition: global is true');
  assert.equal(effectiveGit(off, REPO).pushAutoUpdate, false);
});

test('effectiveGit: updateStashChanges/updateCleanDeleted overrides win in both directions (Rust update_dialog_defaults_override_in_both_directions)', () => {
  const on = settingsWith({ updateStashChanges: true, updateCleanDeleted: true });
  assert.equal(on.git.updateStashChanges, false, 'precondition: global default is false (defaultSettings mirrors settings.rs GitSettings::default)');
  assert.equal(on.git.updateCleanDeleted, false, 'precondition: global default is false');
  assert.equal(effectiveGit(on, REPO).updateStashChanges, true);
  assert.equal(effectiveGit(on, REPO).updateCleanDeleted, true);

  // `false` over a global `true` must also apply — Rust `if let Some(stash)` overrides with false too.
  const off = settingsWith(
    { updateStashChanges: false, updateCleanDeleted: false },
    { git: { ...defaultSettings().git, updateStashChanges: true, updateCleanDeleted: true } },
  );
  assert.equal(off.git.updateStashChanges, true, 'precondition: global is true');
  assert.equal(off.git.updateCleanDeleted, true, 'precondition: global is true');
  assert.equal(effectiveGit(off, REPO).updateStashChanges, false);
  assert.equal(effectiveGit(off, REPO).updateCleanDeleted, false);

  // An override equal to the global still counts as overridden (presence
  // semantics, Rust override_matching_global_value_still_counts_as_overridden)
  // while the identity fast path keeps the object reference stable.
  const equal = settingsWith({ updateStashChanges: false, updateCleanDeleted: false });
  assert.equal(hasScalarOverride(equal.repositories[REPO], 'updateStashChanges'), true, 'value equal to global is still 已覆盖');
  assert.equal(hasScalarOverride(equal.repositories[REPO], 'updateCleanDeleted'), true, 'value equal to global is still 已覆盖');
  assert.equal(effectiveGit(equal, REPO), equal.git, 'all-equal override returns the global object by reference');
});

test('effectiveGit: override is scoped to its repository (Rust `repository_overrides_apply_only_to_that_repo`, settings.rs:1084-1118)', () => {
  const settings = settingsWith({
    pushAutoUpdate: true,
    updateStashChanges: true,
    updateCleanDeleted: true,
    updateStrategy: 'rebase',
    protectedBranches: ['release'],
  });
  assert.equal(effectiveGit(settings, OTHER).pushAutoUpdate, false);
  assert.equal(effectiveGit(settings, OTHER).updateStashChanges, false, 'a repository the user never configured keeps the safe default');
  assert.equal(effectiveGit(settings, OTHER).updateCleanDeleted, false);
  assert.equal(effectiveGit(settings, OTHER).updateStrategy, defaultSettings().git.updateStrategy);
  assert.deepEqual(effectiveGit(settings, OTHER).protectedBranches, defaultSettings().git.protectedBranches);
  // null repository (no active tab) reads the pure global view.
  assert.equal(effectiveGit(settings, null).pushAutoUpdate, false);
});

test('effectiveGit: untouched fields keep global values and the identity fast path (Rust effective clones then patches, settings.rs:670-684)', () => {
  const settings = settingsWith({ updateStrategy: 'merge' });
  const view = effectiveGit(settings, REPO);
  assert.equal(view.updateStrategy, 'merge');
  // autoFetchMinutes has no override slot: it must pass through from the global document.
  assert.equal(view.autoFetchMinutes, settings.git.autoFetchMinutes);
  // An override equal to the global still applies (presence semantics) but must
  // not churn the object — zustand v5 selectors compare with Object.is.
  const equal = settingsWith({ updateStrategy: defaultSettings().git.updateStrategy });
  assert.equal(effectiveGit(equal, REPO), equal.git, 'all-equal override returns the global object by reference');
});

test('isOverrideEmpty: presence-based over every preference key including pushAutoUpdate (Rust RepositoryOverrides::is_empty, settings.rs:545-552)', () => {
  assert.equal(isOverrideEmpty(undefined), true);
  assert.equal(isOverrideEmpty({}), true);
  // `trusted` is excluded on purpose — security decision with its own row (2.13.2), settings.rs:540-543.
  assert.equal(isOverrideEmpty({ trusted: true }), true);
  assert.equal(isOverrideEmpty({ trusted: false }), true);
  // Anchor: `override_matching_global_value_still_counts_as_overridden` (settings.rs:1350) —
  // presence is the semantics, so each key on its own must flip the answer.
  assert.equal(isOverrideEmpty({ pushAutoUpdate: true }), false, 'pushAutoUpdate-only record is NOT empty (Rust is_empty counts it, settings.rs:548)');
  assert.equal(isOverrideEmpty({ pushAutoUpdate: false }), false, 'false is an override too — presence, not comparison');
  assert.equal(isOverrideEmpty({ updateStashChanges: true }), false, 'updateStashChanges-only record is NOT empty (Rust is_empty counts it)');
  assert.equal(isOverrideEmpty({ updateStashChanges: false }), false, 'an explicit "never stash here" is a present override');
  assert.equal(isOverrideEmpty({ updateCleanDeleted: true }), false, 'updateCleanDeleted-only record is NOT empty (Rust is_empty counts it)');
  assert.equal(isOverrideEmpty({ updateCleanDeleted: false }), false, 'false is an override too — presence, not comparison');
  assert.equal(isOverrideEmpty({ theme: 'dark' }), false);
  assert.equal(isOverrideEmpty({ updateStrategy: 'merge' }), false);
  assert.equal(isOverrideEmpty({ protectedBranches: [] }), false, 'an empty list is still a present override');
  assert.equal(isOverrideEmpty({ uiScale: 1 }), false);
  assert.equal(isOverrideEmpty({ diff: {} }), false, 'a present-but-empty diff block still counts (Rust diff.is_none() gate)');
});

test('hasAnyOverride: mirrors Settings::has_any_override for present/absent records (settings.rs:811)', () => {
  assert.equal(hasAnyOverride(defaultSettings(), REPO), false, 'unknown repository never has overrides');
  assert.equal(hasAnyOverride(defaultSettings(), null), false);
  assert.equal(hasAnyOverride(settingsWith({ pushAutoUpdate: true }), REPO), true);
  assert.equal(hasAnyOverride(settingsWith({ trusted: true }), REPO), false, 'trust alone is not a preference override');
});

test('effectiveAppearance: theme/uiScale overrides, clamp, identity (Rust effective appearance half, settings.rs:675-680)', () => {
  const themed = settingsWith({ theme: 'dark', uiScale: 1.5 });
  const appearance = effectiveAppearance(themed, REPO);
  assert.equal(appearance.theme, 'dark');
  assert.equal(appearance.uiScale, 1.5);
  // Global fields the override cannot touch pass through.
  assert.equal(appearance.language, themed.appearance.language);

  // Out-of-range override is clamped, not passed through — mirrors clamp_scale (settings.rs:852-858)
  // with ZOOM_MIN/ZOOM_MAX = 0.8/2.0 (settings.rs:15-16 = appStore UI_SCALE_MIN/MAX).
  assert.equal(effectiveAppearance(settingsWith({ uiScale: 0.1 }), REPO).uiScale, 0.8);
  assert.equal(effectiveAppearance(settingsWith({ uiScale: 9 }), REPO).uiScale, 2);
  // Rust: `uiScale` is normalized into range on load (settings.rs:731-733), so an out-of-range
  // value reaching the merge is a hand-edited settings.json; the clamp still applies.
  assert.equal(effectiveAppearance(settingsWith({ uiScale: Number.NaN }), REPO).uiScale, 1, 'non-finite collapses to 1 (Rust clamp_scale else-branch)');

  const same = settingsWith({ theme: defaultSettings().appearance.theme, uiScale: defaultSettings().appearance.uiScale });
  assert.equal(effectiveAppearance(same, REPO), same.appearance, 'all-equal override keeps the global reference');
});

test('clampScale: the full scale contract, 0.8..2.0 with non-finite collapsing to 1 (settings.rs:852-858)', () => {
  assert.equal(clampScale(1.2), 1.2);
  assert.equal(clampScale(0.8), 0.8);
  assert.equal(clampScale(2), 2);
  assert.equal(clampScale(0.79), 0.8);
  assert.equal(clampScale(2.01), 2);
  assert.equal(clampScale(-1e308), 0.8);
  assert.equal(clampScale(Infinity), 1);
  assert.equal(clampScale(-Infinity), 1);
  assert.equal(clampScale(NaN), 1);
});

test('effectiveDiff: per-field replace, global passthrough, defensive contextLines clamp (Rust PartialDiffSettings::apply, settings.rs:823-850)', () => {
  const settings = settingsWith({ diff: { contextLines: 7 } });
  const view = effectiveDiff(settings, REPO);
  assert.equal(view.contextLines, 7);
  assert.equal(view.viewMode, settings.diff.viewMode, 'unset block fields keep global values');
  assert.equal(effectiveDiff(settings, null).contextLines, settings.diff.contextLines);

  // Rust clamps a stored override on load/save (normalize, settings.rs:734-737); effective() itself
  // passes it through. The mirror repeats the clamp so a hand-edited settings.json cannot render a
  // value the engine would have corrected — CONTEXT_LINES_MIN/MAX = 1/20 (settings.rs:41-42).
  assert.equal(effectiveDiff(settingsWith({ diff: { contextLines: 0 } }), REPO).contextLines, 1);
  assert.equal(effectiveDiff(settingsWith({ diff: { contextLines: 99 } }), REPO).contextLines, 20);
  assert.equal(effectiveDiff(settingsWith({ diff: { contextLines: 20 } }), REPO).contextLines, 20);
  assert.equal(effectiveDiff(settingsWith({ diff: { contextLines: 1 } }), REPO).contextLines, 1);
});

test('normalizeOverrideNulls: a JSON null on an override slot means absent, not overridden (D238, serde None vs spread)', () => {
  // The on-disk shape that broke ai_terminal: serde writes every unset Option
  // as null, and the diff spread treated null as a value. Partial<...> casts
  // simulate the wire shape — the store sees exactly this from settingsLoad.
  const raw = settingsWith({
    theme: null,
    trusted: true,
    diff: {
      viewMode: 'side' as const,
      highlight: 'none' as const,
      contextLines: null,
      showIndentGuides: null,
      syntaxHighlighting: null,
    } as unknown as PartialDiffSettings,
  } as unknown as RepositoryOverrides);
  const clean = normalizeOverrideNulls(raw);
  const record = clean.repositories[REPO];
  assert.equal(record.theme, undefined, 'null scalar slot normalizes to absent');
  assert.equal(record.trusted, true, 'false-positive: a set value survives');
  assert.deepEqual(Object.keys(record.diff!), ['viewMode', 'highlight'], 'null block fields drop, set fields survive in order');
  assert.equal(hasDiffOverride(record, 'syntaxHighlighting'), false, 'a null field no longer marks 已覆盖');
  assert.equal(hasDiffBlock(record), true, 'the block itself stays present — Rust keeps the override unit');

  // The merge is where the bug lived: effectiveDiff over the normalized
  // document must inherit the GLOBAL syntax highlighting and context lines
  // (Rust PartialDiffSettings::apply skips None; the spread no longer sees null).
  const global = { ...defaultSettings().diff, syntaxHighlighting: true, contextLines: 3 };
  const settings = { ...clean, diff: global };
  const view = effectiveDiff(settings, REPO);
  assert.equal(view.syntaxHighlighting, true, 'null no longer switches the feature off in the UI');
  assert.equal(view.contextLines, 3, 'contextLines:null must not clamp to 1');
  assert.equal(view.highlight, 'none', 'a real override still wins');

  // Identity: a document without nulls passes through untouched — the scoped
  // cache and zustand key on reference, so a no-op pass must not repaint.
  const untouched = settingsWith({ diff: { viewMode: 'side' as const } });
  assert.equal(normalizeOverrideNulls(untouched), untouched, 'no null = same reference');
  const allNullBlock = settingsWith({ diff: {} as PartialDiffSettings } as unknown as RepositoryOverrides);
  const emptied = normalizeOverrideNulls(allNullBlock);
  assert.deepEqual(emptied.repositories[REPO].diff, {}, 'an all-null block becomes present-but-empty, not absent');
});

test('repositoryOverrides: scope lookup, undefined for null/unknown (no override record = pure global)', () => {
  const settings = settingsWith({ theme: 'dark' });
  assert.equal(repositoryOverrides(settings, REPO)?.theme, 'dark');
  assert.equal(repositoryOverrides(settings, OTHER), undefined);
  assert.equal(repositoryOverrides(settings, null), undefined);
});

test('scoped caching: stable identity per (document, repository), recompute on document replacement', () => {
  const settings = settingsWith({ theme: 'dark' });
  assert.equal(effectiveAppearance(settings, REPO), effectiveAppearance(settings, REPO), 'same document + repo hands out the same object');
  assert.notEqual(effectiveAppearance(settings, REPO), effectiveAppearance(settings, null));
  const replaced = { ...settings, repositories: { ...settings.repositories } };
  assert.equal(effectiveAppearance(replaced, REPO).theme, 'dark', 'a replaced document with equal content recomputes the same answer');
});

test('emptyDiffOverridePatch clears exactly the diff block slots (mirrors restoring_override_removes_keys_and_falls_back, settings.rs:1387)', () => {
  const patch = emptyDiffOverridePatch();
  assert.deepEqual(Object.keys(patch).sort(), [...DIFF_OVERRIDE_KEYS].sort());
  assert.ok(DIFF_OVERRIDE_KEYS.every((key) => patch[key] === undefined), 'every slot present as undefined — undefined deletes in patchRepositoryDiffOverride');
  assert.equal(isDiffBlockEmpty(patch), true, 'the result must read as an empty block so the store drops it');
  const block = { viewMode: 'side' as const };
  assert.equal(isDiffBlockEmpty(block), false);
  assert.equal(isDiffBlockEmpty(undefined), true);
});

test('isDiffBlockEmpty counts EVERY slot, including ones the interface cannot yet edit', () => {
  // The failure this pins is real and recent: `showBreadcrumbs` gained a slot
  // record, a merge rule, a settings row and a 恢复全局 patch, and only the
  // hand-enumerated presence test kept missing it. `patchRepositoryDiffOverride`
  // deletes a block it reads as empty (settingsStore.ts:224), so a repository whose
  // ONLY override was that field had the whole block — and the user's choice —
  // deleted on the next unrelated edit. An enumeration cannot catch its own
  // omission, which is why the implementation scans values instead.
  for (const key of DIFF_OVERRIDE_KEYS) {
    const block = { [key]: true } as never;
    assert.equal(isDiffBlockEmpty(block), false, `${key} alone must count as overridden content`);
  }
  // Numeric and string slots must not be mistaken for absent through falsiness —
  // `contextLines: 0` is a present (if clamped) choice, `''` cannot occur but the
  // rule is the same: only `undefined` means absent.
  assert.equal(isDiffBlockEmpty({ contextLines: 0 }), false, 'a falsy-but-present value is still an override');
  assert.equal(isDiffBlockEmpty({ showBreadcrumbs: false }), false, 'false over a global true is an override, not an absence');
});

test('isOverrideEmpty counts every scalar slot plus the diff block, and ignores trust (Rust RepositoryOverrides::is_empty, settings.rs:687-696)', () => {
  // Same class of bug on the record's own presence test: the enumerated version
  // already once lost `pushAutoUpdate`, which hid the panel's 恢复全部 affordance
  // for a record the engine does honor. Every classified slot must count.
  for (const key of SCALAR_OVERRIDE_KEYS) {
    const record = { [key]: true } as RepositoryOverrides;
    assert.equal(isOverrideEmpty(record), false, `${key} alone must read as an override`);
    assert.equal(hasAnyOverride(settingsWith(record), REPO), true, `${key} alone must enable 恢复全部`);
  }
  assert.equal(isOverrideEmpty({ diff: { showBreadcrumbs: true } }), false, 'the diff block is an override even when no scalar slot is set');
  // Trust is a security decision with its own row (2.13.2), never a preference
  // override — Rust `is_empty` leaves it out and so must the mirror, or a
  // repository the user merely trusted would advertise a removable override.
  assert.equal(isOverrideEmpty({ trusted: true }), true, 'trust alone is not an override');
  assert.equal(isOverrideEmpty({}), true);
  assert.equal(isOverrideEmpty(undefined), true);
});

test('sectionScalarKeys partitions SCALAR_OVERRIDE_KEYS exactly (2.13.1 section-level 恢复全局)', () => {
  const git = sectionScalarKeys('git');
  const appearance = sectionScalarKeys('appearance');
  assert.deepEqual([...git, ...appearance].sort(), [...SCALAR_OVERRIDE_KEYS].sort(), 'every scalar slot belongs to exactly one section');
  assert.equal(git.filter((key) => appearance.includes(key)).length, 0, 'sections are disjoint');
  assert.deepEqual(git.sort(), [
    'protectedBranches',
    'pushAutoUpdate',
    'updateCleanDeleted',
    'updateStashChanges',
    'updateStrategy',
  ]);
  assert.deepEqual(appearance.sort(), ['theme', 'uiScale']);

  const overrides = settingsWith({}).repositories[REPO];
  assert.equal(hasScalarSectionOverride({ pushAutoUpdate: true }, 'git'), true);
  assert.equal(hasScalarSectionOverride({ pushAutoUpdate: true }, 'appearance'), false);
  assert.equal(hasScalarSectionOverride(overrides, 'git'), false, 'empty record has no section override');
  assert.equal(hasScalarOverride({ pushAutoUpdate: false }, 'pushAutoUpdate'), true, 'presence-based per-field marker');
  assert.equal(hasDiffOverride({ diff: { softWrap: false } }, 'softWrap'), true);
  assert.equal(hasDiffOverride({ diff: {} }, 'softWrap'), false);
  assert.equal(hasDiffBlock({ diff: {} }), true);
  assert.equal(hasDiffBlock(undefined), false);
});

test('restore semantics: deleting override keys returns to the global view (Rust `restoring_override_removes_keys_and_falls_back`, settings.rs:1387)', () => {
  const settings = settingsWith({ pushAutoUpdate: true, updateStrategy: 'rebase' });
  assert.equal(effectiveGit(settings, REPO).updateStrategy, 'rebase');
  // The panel's per-field 恢复全局 deletes the key (settingsStore.patchRepositoryOverride:
  // undefined deletes); the effective view must fall straight back to global.
  const record: RepositoryOverrides = { ...settings.repositories[REPO] };
  delete record.updateStrategy;
  const restored: Settings = { ...settings, repositories: { [REPO]: record } };
  assert.equal(effectiveGit(restored, REPO).updateStrategy, defaultSettings().git.updateStrategy);
  assert.equal(effectiveGit(restored, REPO).pushAutoUpdate, true, 'the untouched override survives the restore of the other key');
  delete record.pushAutoUpdate;
  assert.equal(isOverrideEmpty(record), true, 'after the last key is deleted the record is empty and the store drops it (settingsStore.ts:175-177)');
});
