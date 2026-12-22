/**
 * Pure view-model for the third-party notices page (DESIGN.md 4.10). Everything the
 * panel needs on top of `lib/thirdParty.ts` — merged rows grouped by category, a
 * search predicate, the flat list the virtualiser walks — with no React, no i18n
 * instance and no data import, so `node --test` exercises the same code the page runs.
 *
 * `lib/thirdParty.ts` owns licence semantics (validation, grouping order, merge,
 * headline probes). This module only shapes those outputs for rendering; it never
 * re-derives a licence fact.
 *
 * i18n: the only dotted literals here are the three `licenses.headline.*` status
 * keys — full leaves that exist in both locales, so the gate can verify them.
 * Category labels stay behind `categoryKey()` (runtime-computed, `defaultValue`
 * fallback) because a `licenses.category.` prefix is not a key any locale defines.
 */

import {
  CATEGORY_ORDER,
  UNKNOWN,
  type HeadlineStatus,
  type LicenceCategory,
  type MergedEntry,
} from './thirdParty';

/* ------------------------------------------------------------------ */
/* grouping over MERGED rows                                           */
/* ------------------------------------------------------------------ */

export interface MergedGroup {
  category: LicenceCategory;
  /** Display-sorted (mergeEntries already sorted the input; bucketing preserves it). */
  entries: MergedEntry[];
}

/**
 * Rank lookup derived from `CATEGORY_ORDER` itself (index = position) instead of a
 * second ranking table: a second table would be a second source of truth that could
 * drift from the one ordering `thirdParty.ts` documents.
 */
const CATEGORY_RANK = new Map<LicenceCategory, number>(CATEGORY_ORDER.map((c, i) => [c, i]));

/**
 * Group merged rows the same CATEGORY_ORDER way `groupByCategory` groups raw entries.
 * A merged row's category is the MOST restrictive rank among its origins (lowest
 * index in CATEGORY_ORDER, i.e. closest to the top of the page). Measured today the
 * two lanes are disjoint — every merged row has one origin and the rule is inert —
 * but if one package ever ships through both registries with different declarations,
 * listing it under the stricter group is the conservative, audit-safe placement:
 * the more constrained grant leads, and the expansion still shows both origins.
 */
export function groupMerged(merged: readonly MergedEntry[]): MergedGroup[] {
  const buckets = new Map<LicenceCategory, MergedEntry[]>();
  for (const m of merged) {
    let cat = m.origins[0].category;
    for (const o of m.origins) {
      if (CATEGORY_RANK.get(o.category)! < CATEGORY_RANK.get(cat)!) cat = o.category;
    }
    const list = buckets.get(cat);
    if (list) list.push(m);
    else buckets.set(cat, [m]);
  }
  return CATEGORY_ORDER.filter((c) => buckets.has(c)).map((category) => ({
    category,
    entries: buckets.get(category) as MergedEntry[],
  }));
}

/* ------------------------------------------------------------------ */
/* search filter                                                       */
/* ------------------------------------------------------------------ */

/**
 * Case-insensitive substring match over the identity fields a reader types:
 * package name, version, and either licence spelling (the SPDX expression or the
 * raw `licenseDeclared` string when the package declares one). `trim()` so a stray
 * space from pasting does not zero the list; lowercase on both sides — same
 * machine-independent comparison `entryOrder` insists on (no localeCompare).
 */
export function entryMatches(m: MergedEntry, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  if (m.name.toLowerCase().includes(q) || m.version.toLowerCase().includes(q)) return true;
  return m.origins.some(
    (o) => o.spdx.toLowerCase().includes(q) || (o.licenseDeclared?.toLowerCase().includes(q) ?? false),
  );
}

/* ------------------------------------------------------------------ */
/* flat row model (what the virtualiser walks)                         */
/* ------------------------------------------------------------------ */

export type NoticeRow =
  | {
      kind: 'category';
      /** React key AND the stable identity for a header. */
      id: string;
      category: LicenceCategory;
      /** Entries shown under the header (post-filter). */
      count: number;
      /** Entries in the group before the filter — the header shows `count / total` */
      total: number;
    }
  | {
      kind: 'entry';
      id: string;
      merged: MergedEntry;
      /** True when ANY origin carries the unknown sentinel — drives the row's honest styling. */
      unknown: boolean;
    };

/** `licenses.category.*` keys are runtime-computed; the `#` join keeps ids grep-safe. */
export const categoryId = (category: LicenceCategory): string => `cat#${category}`;
export const entryId = (m: MergedEntry): string => `ent#${m.name}#${m.version}`;

/**
 * Flatten groups into the single list the virtualiser scrolls. Empty groups drop out
 * only under an active filter (a group whose every entry failed the search has
 * nothing to say); with no query every group `groupMerged` returned keeps its header,
 * because `groupMerged` already dropped the zero-count ones upstream.
 */
export function flattenNoticeRows(groups: readonly MergedGroup[], query: string): NoticeRow[] {
  const rows: NoticeRow[] = [];
  for (const g of groups) {
    const kept = g.entries.filter((m) => entryMatches(m, query));
    if (kept.length === 0) continue;
    rows.push({ kind: 'category', id: categoryId(g.category), category: g.category, count: kept.length, total: g.entries.length });
    for (const merged of kept) {
      rows.push({
        kind: 'entry',
        id: entryId(merged),
        merged,
        unknown: merged.origins.some((o) => o.spdx === UNKNOWN),
      });
    }
  }
  return rows;
}

/* ------------------------------------------------------------------ */
/* DESIGN 4.10 headline strip                                          */
/* ------------------------------------------------------------------ */

/**
 * Status → translation key. These three literals are FULL leaves (both locales
 * define them), which is what makes plain literals safe here: the i18n gate
 * harvests any dotted literal whose head is a namespace and demands copy for it,
 * and demanding is exactly the guarantee we want for the audit vocabulary. Note the
 * locale leaf is camelCase `expressionMismatch` while the data status is kebab
 * `expression-mismatch` — this map is the one place that spells the difference.
 */
export const HEADLINE_STATUS_KEYS: Record<HeadlineStatus, string> = {
  present: 'licenses.headline.present',
  'expression-mismatch': 'licenses.headline.expressionMismatch',
  absent: 'licenses.headline.absent',
};

/**
 * Status → css tone class suffix. `expression-mismatch` (design doc drifted) must not
 * share a colour with `absent` (dependency dropped) — `thirdParty.ts` keeps the two
 * statuses apart for different fixes, and collapsing them in the visual layer would
 * undo that at read time. present=ok(green) / mismatch=warn(amber) / absent=bad(red).
 */
export const HEADLINE_STATUS_TONE: Record<HeadlineStatus, 'ok' | 'warn' | 'bad'> = {
  present: 'ok',
  'expression-mismatch': 'warn',
  absent: 'bad',
};
