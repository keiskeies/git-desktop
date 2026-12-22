import { CONTEXT_LINES_MAX, CONTEXT_LINES_MIN } from './diffContext';
import type {
  AppearanceSettings,
  DiffSettings,
  GitSettings,
  PartialDiffSettings,
  RepositoryOverrides,
  Settings,
} from '../api/types';
import { samePath, UI_SCALE_MAX, UI_SCALE_MIN } from '../store/appStore';

/**
 * Per-repository override resolution (DESIGN.md 2.13.1 作用域). This is the UI
 * mirror of `Settings::effective` in core/src/settings.rs and the *only* place
 * the interface merges a repository override with the global document;
 * components read the resolved view, they never do their own
 * `override ?? global` fallback. The two sides are deliberately mirrored --
 * if the Rust merge gains a field, this file must gain it too, and
 * `override_matching_global_value_still_counts_as_overridden` in
 * core/src/settings.rs is the semantic anchor for what counts as "已覆盖":
 * the override key is *present*, not the value different. Presence mirrors
 * the user's action; a comparison would hide entries the moment the global
 * drifted to meet them while the merge kept honoring them.
 */

/** The scalar override slots of `RepositoryOverrides`, minus trust (2.13.2 has its own row). */
export type ScalarOverrideKey =
  | 'theme'
  | 'uiScale'
  | 'updateStrategy'
  | 'pushAutoUpdate'
  | 'updateStashChanges'
  | 'updateCleanDeleted'
  | 'protectedBranches';

/** One field of the diff override block (`PartialDiffSettings` in Rust). */
export type DiffOverrideKey = keyof PartialDiffSettings;

/**
 * Compiler drift guards for the overridable-key lists (2.13.1 作用域 editing UI).
 * The settings page builds its scope controls from `SCALAR_OVERRIDE_KEYS` /
 * `DIFF_OVERRIDE_KEYS` below, so "which keys can be overridden" must stay
 * derived from the wire types rather than a hand-maintained copy:
 * - A key added to `RepositoryOverrides` without being classified fails the
 *   `Exclude<keyof RepositoryOverrides, ...>` record (missing property), or --
 *   if classified scalar -- fails `SCALAR_OVERRIDE_SLOTS` until `ScalarOverrideKey`
 *   gains the member, which in turn fails every consumer record in the dialog.
 * - A member of `ScalarOverrideKey` with no Rust field fails the same record and
 *   the existing `overrides?.[key]` index in `hasScalarOverride`.
 * - A key added to `PartialDiffSettings` makes `DIFF_OVERRIDE_SLOTS` incomplete.
 * The values carry the classification's *reason*; the record shape is the check.
 */
const SCALAR_OVERRIDE_SLOTS: Record<ScalarOverrideKey, true> = {
  theme: true,
  updateStrategy: true,
  pushAutoUpdate: true,
  updateStashChanges: true,
  updateCleanDeleted: true,
  protectedBranches: true,
  uiScale: true,
};

/** Slots that exist on the record but are not preference overrides, with the reason. */
const NON_SCALAR_OVERRIDE_SLOTS: Record<Exclude<keyof RepositoryOverrides, ScalarOverrideKey>, 'security decision with its own row (2.13.2)' | 'edited per diff field via DiffOverrideKey'> = {
  trusted: 'security decision with its own row (2.13.2)',
  diff: 'edited per diff field via DiffOverrideKey',
};

/** The scalar slots the editing UI offers, derived from the classified record. */
export const SCALAR_OVERRIDE_KEYS = Object.keys(SCALAR_OVERRIDE_SLOTS) as ScalarOverrideKey[];

const DIFF_OVERRIDE_SLOTS: Record<DiffOverrideKey, true> = {
  viewMode: true,
  whitespace: true,
  highlight: true,
  contextLines: true,
  showWhitespaces: true,
  showLineNumbers: true,
  showIndentGuides: true,
  softWrap: true,
  alignChanges: true,
  showBreadcrumbs: true,
  collapseUnchanged: true,
  syntaxHighlighting: true,
};

/** Every field of the diff override block, derived from `keyof PartialDiffSettings`. */
export const DIFF_OVERRIDE_KEYS = Object.keys(DIFF_OVERRIDE_SLOTS) as DiffOverrideKey[];

/**
 * Clears every diff slot (section-level 恢复全局). `undefined` deletes the key
 * in `patchRepositoryDiffOverride`, and an emptied block is dropped there, so
 * this restores the whole block to "absent" the way Rust's
 * `restoring_override_removes_keys_and_falls_back` models it.
 */
export function emptyDiffOverridePatch(): Partial<PartialDiffSettings> {
  const patch: Partial<PartialDiffSettings> = {};
  for (const key of DIFF_OVERRIDE_KEYS) patch[key] = undefined;
  // Keep the guard records live for tree-shaking honesty: they exist to fail
  // the compile, and referencing them documents that this function's key set
  // and their classification are the same list.
  void NON_SCALAR_OVERRIDE_SLOTS;
  return patch;
}

/**
 * Scalar slots grouped by the settings section that renders them, so the
 * repository tab can offer a section-level 恢复全局 between the per-field
 * restore and the whole-repository one (2.13.1). Same compiler-drift-guard
 * contract as the records above: `GIT_SECTION_SCALAR_SLOTS` lists git's own
 * slots, and the appearance record must cover *the rest* via `Exclude`, so a
 * new `ScalarOverrideKey` classified into neither section fails the build
 * rather than silently gaining no escape hatch. The diff block is its own
 * section and is restored wholesale via `emptyDiffOverridePatch`.
 */
const GIT_SECTION_SCALAR_SLOTS: Record<
  Extract<
    ScalarOverrideKey,
    'updateStrategy' | 'pushAutoUpdate' | 'updateStashChanges' | 'updateCleanDeleted' | 'protectedBranches'
  >,
  true
> = {
  updateStrategy: true,
  pushAutoUpdate: true,
  updateStashChanges: true,
  updateCleanDeleted: true,
  protectedBranches: true,
};

const APPEARANCE_SECTION_SCALAR_SLOTS: Record<Exclude<ScalarOverrideKey, keyof typeof GIT_SECTION_SCALAR_SLOTS>, true> = {
  theme: true,
  uiScale: true,
};

/** Sections whose scalar slots can be overridden; the diff block is its own section. */
export type ScalarOverrideSection = 'appearance' | 'git';

/** The scalar slots of one section, derived from the classified records above. */
export function sectionScalarKeys(section: ScalarOverrideSection): ScalarOverrideKey[] {
  return Object.keys(
    section === 'git' ? GIT_SECTION_SCALAR_SLOTS : APPEARANCE_SECTION_SCALAR_SLOTS,
  ) as ScalarOverrideKey[];
}

/** Any scalar slot of the section is overridden -- the section button's enabled state. */
export function hasScalarSectionOverride(
  overrides: RepositoryOverrides | undefined,
  section: ScalarOverrideSection,
): boolean {
  return sectionScalarKeys(section).some((key) => hasScalarOverride(overrides, key));
}

/** Mirrors `clamp_scale` in core/src/settings.rs: non-finite collapses to 1, then the 4.9 range. */
export function clampScale(scale: number): number {
  return Number.isFinite(scale) ? Math.min(UI_SCALE_MAX, Math.max(UI_SCALE_MIN, scale)) : 1;
}

/** The active repository's record, or `undefined` when nothing is overridden for it. */
export function repositoryOverrides(settings: Settings, repository: string | null): RepositoryOverrides | undefined {
  return repository ? settings.repositories[repository] : undefined;
}

/**
 * Caches one result per (document identity, repository) pair. Zustand v5
 * compares selector results with `Object.is`, so a selector that builds a new
 * object on every call re-renders on every store change; the merge below is
 * pure, so the resolved view of an unchanged document can be handed out by
 * reference. The document is replaced on every edit, which is also the
 * invalidation signal -- no separate subscription is needed. The size cap
 * exists because every keystroke would otherwise leave another entry behind.
 */
function scoped<T>(compute: (settings: Settings, repository: string | null) => T) {
  const cache = new Map<string, { settings: Settings; result: T }>();
  return (settings: Settings, repository: string | null): T => {
    const key = repository ?? '';
    const hit = cache.get(key);
    if (hit && hit.settings === settings) return hit.result;
    const result = compute(settings, repository);
    cache.set(key, { settings, result });
    if (cache.size > 8) {
      const oldest = cache.keys().next();
      if (!oldest.done) cache.delete(oldest.value);
    }
    return result;
  };
}

/**
 * Mirrors `RepositoryOverrides::is_empty`: presence-based, and trust does not count.
 *
 * Drift fix (second occurrence, same class): the hand-enumerated version dropped
 * `pushAutoUpdate` (Rust `is_empty` counts it, core/src/settings.rs:548), and later
 * the same shape silently skipped nothing only because `diff` was still listed —
 * every new scalar slot would have had to be remembered twice. The loop reads the
 * keys off `SCALAR_OVERRIDE_KEYS`, which is itself pinned to `RepositoryOverrides`
 * by the compiler-drift guards above, so a new slot is counted the moment it is
 * classified and cannot be forgotten here.
 */
export function isOverrideEmpty(overrides: RepositoryOverrides | undefined): boolean {
  if (!overrides) return true;
  if (SCALAR_OVERRIDE_KEYS.some((key) => overrides[key] !== undefined)) return false;
  return overrides.diff === undefined;
}

/** Mirrors `Settings::has_any_override`. */
export function hasAnyOverride(settings: Settings, repository: string | null): boolean {
  return !isOverrideEmpty(repositoryOverrides(settings, repository));
}

export function hasScalarOverride(overrides: RepositoryOverrides | undefined, key: ScalarOverrideKey): boolean {
  return overrides?.[key] !== undefined;
}

export function hasDiffOverride(overrides: RepositoryOverrides | undefined, key: DiffOverrideKey): boolean {
  return overrides?.diff?.[key] !== undefined;
}

/**
 * Normalize the settings document the engine handed the store (DESIGN.md D238).
 *
 * serde writes an unset `Option<T>` override slot to disk as JSON `null`, and
 * `PartialDiffSettings::apply` reads that back as `None` = inherit the global
 * (settings.rs `if let Some(value)` per field). The UI merges with a spread,
 * where `null` is a *value* that overwrites: a repository record carrying
 * `syntaxHighlighting: null` — written by an older UI or by hand — switched the
 * feature off in the interface while the engine kept it on. That is the drift
 * this module exists to forbid, and the diff spread made it silent.
 *
 * Normalizing at the single document-entry point (load/reload) puts every
 * downstream reader — presence tests, the three merges, the scoped cache — on
 * the Rust semantics without each re-learning that null means absent. Absent
 * and null must mean the same thing on both sides of the mirror. Returns the
 * same reference when nothing was null: the scoped cache and zustand key on
 * identity, and a pass that changes nothing must not repaint anything.
 */
export function normalizeOverrideNulls(settings: Settings): Settings {
  let changed = false;
  const repositories: { [key: string]: RepositoryOverrides } = {};
  for (const [repo, record] of Object.entries(settings.repositories)) {
    const cleaned: Record<string, unknown> = {};
    let recordChanged = false;
    for (const [slot, value] of Object.entries(record)) {
      if (value === null) {
        // serde None on a scalar slot: absent, not overridden.
        recordChanged = true;
        changed = true;
        continue;
      }
      if (slot === 'diff' && typeof value === 'object' && value !== null) {
        const block: Record<string, unknown> = {};
        let blockChanged = false;
        for (const [field, fieldValue] of Object.entries(value)) {
          if (fieldValue === null) {
            blockChanged = true;
            changed = true;
            continue;
          }
          block[field] = fieldValue;
        }
        // An all-null block stays a present-but-empty object, matching Rust:
        // the block itself is the override unit, hasDiffBlock counts it, and
        // every field inside now reads as inherit-the-global.
        if (blockChanged) recordChanged = true;
        cleaned.diff = blockChanged ? (block as PartialDiffSettings) : value;
        continue;
      }
      cleaned[slot] = value;
    }
    repositories[repo] = recordChanged ? (cleaned as RepositoryOverrides) : record;
  }
  if (!changed) return settings;
  return { ...settings, repositories };
}

/** Mirrors the appearance half of `Settings::effective`. */
export const effectiveAppearance = scoped((settings: Settings, repository: string | null): AppearanceSettings => {
  const overrides = repositoryOverrides(settings, repository);
  if (!overrides) return settings.appearance;
  const theme = overrides.theme ?? settings.appearance.theme;
  const uiScale = overrides.uiScale !== undefined ? clampScale(overrides.uiScale) : settings.appearance.uiScale;
  if (theme === settings.appearance.theme && uiScale === settings.appearance.uiScale) return settings.appearance;
  return { ...settings.appearance, theme, uiScale };
});

/**
 * The `repositories` key a path refers to, or null when the document carries no
 * record for it. Bootstrap and placeholder tabs address a repository by *path*
 * (the session document and not-yet-opened tabs carry no engine root), while
 * override records are keyed by the canonical root the engine reported; the two
 * spellings legitimately differ (4.6: a path arrives from four places), so the
 * lookup goes through `samePath` -- the one path-spelling arbiter -- rather
 * than raw equality. A miss answers null: "no scope", i.e. the global
 * document. Inventing a scope for a repository that has never been overridden
 * would be exactly the made-up precedence this module forbids.
 */
export function overrideScopeForPath(settings: Settings, path: string | null): string | null {
  if (!path) return null;
  if (settings.repositories[path] !== undefined) return path;
  for (const key of Object.keys(settings.repositories)) {
    if (samePath(key, path)) return key;
  }
  return null;
}

/**
 * Which `repositories` key the *first* appearance push of a run belongs to
 * (2.13.3 启动恢复 × 2.13.1 作用域). At bootstrap the active repository is known
 * only as a path -- either the engine already reported a root for a tab this
 * window opened, or the session document names the tab the user was looking at
 * before the restart -- and neither has gone through `load()` yet. Resolving
 * the scope here lets the first post-load push land on the effective
 * appearance directly instead of painting global and repainting when the
 * engine opens the tab (the global-then-override flash DESIGN.md registers as
 * the P0). A live root outranks the session document: it is the current truth,
 * and a non-null root that has no record still answers null ("open, but not
 * overridden") rather than falling back to a stale session path.
 */
export function bootstrapAppearanceScope(
  settings: Settings,
  liveRoot: string | null,
  sessionActivePath: string | null,
): string | null {
  if (liveRoot) return overrideScopeForPath(settings, liveRoot);
  return overrideScopeForPath(settings, sessionActivePath);
}

/**
 * Mirrors the git half of `Settings::effective` (update strategy, push
 * auto-update, the two Update-dialog defaults, and protected branches — every
 * git slot the record has).
 *
 * Drift fix: this mirror used to drop `pushAutoUpdate`, while Rust
 * `Settings::effective` applies it (core/src/settings.rs:686-688, anchored by
 * `repository_overrides_apply_only_to_that_repo` at settings.rs:1084-1118).
 * The engine honored a repo-scoped choice; the UI did not: PushDialog reads
 * `effectiveGit(...).pushAutoUpdate` (PushDialog.tsx:77) for the auto-recovery
 * flow, so the per-repository toggle was a no-op in the interface.
 */
export const effectiveGit = scoped((settings: Settings, repository: string | null): GitSettings => {
  const overrides = repositoryOverrides(settings, repository);
  if (!overrides) return settings.git;
  const updateStrategy = overrides.updateStrategy ?? settings.git.updateStrategy;
  const pushAutoUpdate = overrides.pushAutoUpdate ?? settings.git.pushAutoUpdate;
  const updateStashChanges = overrides.updateStashChanges ?? settings.git.updateStashChanges;
  const updateCleanDeleted = overrides.updateCleanDeleted ?? settings.git.updateCleanDeleted;
  const protectedBranches = overrides.protectedBranches ?? settings.git.protectedBranches;
  if (
    updateStrategy === settings.git.updateStrategy &&
    pushAutoUpdate === settings.git.pushAutoUpdate &&
    updateStashChanges === settings.git.updateStashChanges &&
    updateCleanDeleted === settings.git.updateCleanDeleted &&
    protectedBranches === settings.git.protectedBranches
  ) {
    return settings.git;
  }
  return {
    ...settings.git,
    updateStrategy,
    pushAutoUpdate,
    updateStashChanges,
    updateCleanDeleted,
    protectedBranches,
  };
});

/** Mirrors the diff half of `Settings::effective`: every set block field replaces its global twin. */
export const effectiveDiff = scoped((settings: Settings, repository: string | null): DiffSettings => {
  const partial = repositoryOverrides(settings, repository)?.diff;
  if (!partial) return settings.diff;
  return {
    ...settings.diff,
    ...partial,
    ...(partial.contextLines !== undefined
      ? {
          // Rust `normalize` clamps a stored override into this range on load;
          // the merge repeats the clamp so a hand-edited settings.json cannot
          // render a value the engine would have corrected.
          contextLines: Math.min(CONTEXT_LINES_MAX, Math.max(CONTEXT_LINES_MIN, partial.contextLines)),
        }
      : {}),
  };
});

/** Whether the diff override block exists at all -- the unit 恢复全部 removes. */
export function hasDiffBlock(overrides: RepositoryOverrides | undefined): boolean {
  return overrides?.diff !== undefined;
}

/**
 * Every diff block slot unset; the UI drops such a block instead of storing it.
 *
 * Deliberately a scan of the block's own values rather than an enumeration of the
 * keys: the enumeration silently skipped `showBreadcrumbs` for a whole round (the
 * slot record, `effectiveDiff`, the settings row and the 恢复全局 patch all gained
 * the field, and only this presence test did not — so toggling the override to its
 * global value made `patchRepositoryDiffOverride` drop the entire block, and the
 * repository's breadcrumb choice vanished with it). `DIFF_OVERRIDE_KEYS` is already
 * compile-pinned to `PartialDiffSettings`, so enumerating here cannot catch what
 * the scan catches for free: a key the interface does not know how to edit still
 * counts as content, and a block that carries it is never deleted out from under it.
 * Note the scan is over *values*, not `Object.keys().length`: `emptyDiffOverridePatch`
 * hands out an object whose every key is present and `undefined`, and that is exactly
 * the shape the store must read as empty.
 */
export function isDiffBlockEmpty(block: PartialDiffSettings | undefined): boolean {
  if (!block) return true;
  return Object.values(block).every((value) => value === undefined);
}
