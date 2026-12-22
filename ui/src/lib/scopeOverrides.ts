/**
 * The per-repository half of 全局默认 + 每仓库覆盖 for the numbers the shell
 * measures itself (DESIGN.md 5.2 尺寸持久化, 4.9 缩放). Pure functions only: the
 * store owns the storage keys and the clamp tables it exports, this module owns
 * precedence, the drop-when-equal invariant and the trust boundary for a
 * hand-edited or half-written localStorage document, so all three are testable
 * without storage, React or the DOM.
 */

import type { LayoutBounds, LayoutSizes } from '../store/appStore';

/** Stored layout override; `touchedAt` is the LRU key of the map's size cap. */
export interface LayoutOverrideRecord {
  sizes: LayoutSizes;
  touchedAt: number;
}

export type LayoutOverrideMap = Record<string, LayoutOverrideRecord>;

/** `LAYOUT_BOUNDS`, injected so this module shares no value-level cycle with the store. */
export type LayoutBoundsTable = Record<keyof LayoutSizes, LayoutBounds>;

/** One written layout document, plus the metadata the cap needs. */
export interface LayoutOverrideMapWrite {
  /** Clamp base for a stored document that lacks a key. */
  defaults: LayoutSizes;
  bounds: LayoutBoundsTable;
  /** The global default the written sizes are compared against (see the invariant). */
  global: LayoutSizes;
  now: number;
  cap: number;
}

/**
 * Clamps one size set into `bounds`, key by key. One implementation serves the
 * global document, a per-repository document and a drag in flight, so a value no
 * lane could accept is corrected the same way everywhere.
 */
export function clampLayoutSizes(input: unknown, defaults: LayoutSizes, bounds: LayoutBoundsTable): LayoutSizes {
  const layout: LayoutSizes = { ...defaults };
  if (!isRecord(input)) return layout;
  for (const key of Object.keys(defaults) as (keyof LayoutSizes)[]) {
    const value = input[key];
    if (typeof value === 'number' && Number.isFinite(value)) {
      const limit = bounds[key];
      layout[key] = Math.min(limit.max, Math.max(limit.min, Math.round(value)));
    }
  }
  return layout;
}

/** Reads a stored override map; anything malformed degrades to "no override". */
export function normalizeLayoutOverrides(
  raw: unknown,
  defaults: LayoutSizes,
  bounds: LayoutBoundsTable,
  cap: number,
): LayoutOverrideMap {
  const map: LayoutOverrideMap = {};
  if (!isRecord(raw)) return map;
  for (const [repoId, value] of Object.entries(raw)) {
    // A record whose sizes are absent is dropped rather than defaulted: an entry
    // made entirely of defaults cannot change anything, and the cap should only be
    // spent on entries that can.
    if (!isRecord(value) || !isRecord(value.sizes)) continue;
    map[repoId] = {
      sizes: clampLayoutSizes(value.sizes, defaults, bounds),
      touchedAt: stampOf(value.touchedAt),
    };
  }
  return evictLeastRecent(map, cap);
}

/**
 * The next map after `repoId` was resized.
 *
 * Invariant: an entry exists only while it *can* deviate. Sizes equal to the global
 * default in every key drop the repository's entry, so a drag back to the global
 * width is a removal rather than a third copy of the default, and the map never
 * accumulates no-op overrides.
 */
export function writeLayoutOverride(
  map: LayoutOverrideMap,
  repoId: string,
  sizes: LayoutSizes,
  options: LayoutOverrideMapWrite,
): LayoutOverrideMap {
  const next = { ...map };
  const clamped = clampLayoutSizes(sizes, options.defaults, options.bounds);
  if (sameSizes(clamped, options.global)) {
    delete next[repoId];
  } else {
    next[repoId] = { sizes: clamped, touchedAt: options.now };
  }
  return evictLeastRecent(next, options.cap);
}

/**
 * Forgets one repository's override, returning the same reference when it had none.
 * The identity answer is what lets the store skip a storage write for a reset that
 * changed nothing.
 */
export function removeOverride<T>(map: Record<string, T>, repoId: string): Record<string, T> {
  if (!(repoId in map)) return map;
  const next: Record<string, T> = { ...map };
  delete next[repoId];
  return next;
}

/**
 * Resolves the one lane every layout consumer paints from: the repository's override
 * wins, the global default is the fallback, and a repository with no id (the Welcome
 * screen, an invalid tab) has nothing to override.
 */
export function resolveLayout(map: LayoutOverrideMap, repoId: string | null, global: LayoutSizes): LayoutSizes {
  return (repoId ? map[repoId]?.sizes : undefined) ?? global;
}

/**
 * Caps the map by dropping the least recently touched repositories.
 *
 * The cap exists because the map is keyed by a repository id the engine mints per
 * path, and nothing bounds how many distinct paths one profile ever sees. The tradeoff
 * is deliberate: a user who has overridden more repositories than the cap loses the
 * geometry of the one they touched longest ago, rather than carrying a document that
 * only ever grows.
 */
function evictLeastRecent<T extends { touchedAt: number }>(map: Record<string, T>, cap: number): Record<string, T> {
  const keys = Object.keys(map);
  if (keys.length <= cap) return map;
  const oldestFirst = keys.slice().sort((a, b) => map[a].touchedAt - map[b].touchedAt);
  const next: Record<string, T> = {};
  for (const key of oldestFirst.slice(keys.length - cap)) next[key] = map[key];
  return next;
}

function sameSizes(a: LayoutSizes, b: LayoutSizes): boolean {
  return (Object.keys(a) as (keyof LayoutSizes)[]).every((key) => a[key] === b[key]);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/**
 * An absent or unusable stamp becomes 0, which makes the entry the first candidate
 * for eviction: a record we cannot date is the one we are least sure the user still
 * wants.
 */
function stampOf(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : 0;
}
