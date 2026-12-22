import type { ChangeKind } from '../api/types';

/** IDEA status column: M / A / D / R / T / U / ! (5.3). */
export const CHANGE_BADGE: Record<ChangeKind, string> = {
  added: 'A',
  modified: 'M',
  deleted: 'D',
  renamed: 'R',
  type_changed: 'T',
  untracked: 'U',
  conflict: '!',
};

export function badgeClass(kind: ChangeKind): string {
  switch (kind) {
    case 'added':
    case 'untracked':
      return 'is-added';
    case 'modified':
      return 'is-modified';
    case 'deleted':
      return 'is-deleted';
    case 'renamed':
      return 'is-renamed';
    case 'type_changed':
      return 'is-type-changed';
    case 'conflict':
      return 'is-conflict';
  }
}

/** Middle dot: compact separator between tooltip fragments. */
export const ROW_HINT_SEPARATOR = '·';

/**
 * Rename arrow, ONE definition for every rename surface: the commit tree's row
 * chip (components/commit/ChangeTree.tsx), the Log details pane's row
 * (components/log/CommitDetailsPane.tsx) and both tooltips. It lives in the
 * shared formatting module because a second literal in either consumer would
 * let the surfaces drift; `lib/__tests__/changeTreeCounts.test.ts` pins the
 * one-definition rule. U+2192 is the glyph `ApplyPatchDialog` already uses for
 * the same `old → new` concept, so the surfaces keep one visual language.
 */
export const RENAME_ARROW = '→';

const dateFormatterCache = new Map<string, Intl.DateTimeFormat>();

export function formatDateTime(seconds: number, locale: string): string {
  let formatter = dateFormatterCache.get(locale);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(locale, {
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });
    dateFormatterCache.set(locale, formatter);
  }
  return formatter.format(new Date(seconds * 1000));
}

/**
 * The log's date cell (D236): one fixed absolute stamp — `YYYY-MM-DD HH:mm`,
 * zero-padded, locale-independent — for every row.
 *
 * D179 had the cell print relative while the commit was still "now" (「26 分钟之
 * 前」), 「昨天 23:15」 for yesterday, and the full stamp before that. D236 retired
 * the three buckets at the user's request: the relative label never names a time
 * the reader can quote, its text length changes between two rows minutes apart,
 * and the column reflows as "26 分钟" ages into "1 小时" under a stationary list.
 * An absolute stamp answers the other question — "which minute, exactly" — and
 * being one fixed width, the column stops moving while you read it.
 *
 * Composed by hand rather than through `Intl` on purpose: `Intl` would print
 * `12/19/2026, 19:02` under en-US and `2026年12月19日`-style forms under ja-JP, so
 * the column would sort-and-scan differently per locale while showing the same
 * repository. `YYYY-MM-DD HH:mm` is sortable by eye, unambiguous, and the digits
 * are tabular via `.ag-commit-time`. The per-locale full form still exists where
 * a sentence names a time (`formatDateTime`), just not as the column.
 *
 * No `now` parameter: the output is a pure function of the commit's own second.
 */
export function formatLogTimestamp(seconds: number): string {
  const d = new Date(seconds * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/**
 * The most a divergence counter prints before it turns into `99+` (D180).
 *
 * The reference caps it (`↗99+`), and the cap is doing real work in two ways: the
 * badge sits at the end of a row whose branch name has to stay readable in a
 * 220px tree pane, and past a hundred the exact number changes nothing anybody
 * acts on — "a lot ahead" is the fact, and the row's tooltip still carries the
 * real count through the branch's own menu.
 */
export const MAX_DIVERGENCE_SHOWN = 99;

/** `12` → `12`, `108` → `99+`: one definition for both arrows. */
export function formatDivergenceCount(count: number): string {
  return count > MAX_DIVERGENCE_SHOWN ? `${MAX_DIVERGENCE_SHOWN}+` : String(count);
}

export function formatBytes(bytes: number, locale: string): string {
  return new Intl.NumberFormat(locale, { style: 'unit', unit: 'byte', unitDisplay: 'short' }).format(bytes);
}

const relativeFormatters = new Map<string, Intl.RelativeTimeFormat>();

const RELATIVE_UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ['year', 365 * 24 * 3600],
  ['month', 30 * 24 * 3600],
  ['week', 7 * 24 * 3600],
  ['day', 24 * 3600],
  ['hour', 3600],
  ['minute', 60],
];

/**
 * "2 days ago" style dates for the blame gutter, the stash list, the
 * update panel — everywhere a human asks "how long ago" rather than "which minute".
 * (The log column stopped using it in D236: a commit list wants exact stamps.)
 *
 * `now` is a parameter so a bucket boundary is testable at a fixed point instead
 * of only at the moment the suite happens to run.
 */
export function formatRelativeTime(seconds: number, locale: string, now: number = Date.now()): string {
  let formatter = relativeFormatters.get(locale);
  if (!formatter) {
    formatter = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });
    relativeFormatters.set(locale, formatter);
  }
  const delta = seconds - Math.floor(now / 1000);
  const magnitude = Math.abs(delta);
  for (const [unit, size] of RELATIVE_UNITS) {
    if (magnitude >= size) return formatter.format(Math.round(delta / size), unit);
  }
  return formatter.format(delta, 'second');
}


/**
 * Duration of one operation, from the engine's own `durationMs` (integer
 * milliseconds, `Instant::elapsed().as_millis()` in `adapters/cli.rs`).
 *
 * Three tiers, and the boundaries are the unit boundaries rather than tuned
 * thresholds: 1 000 ms = 1 s and 60 s = 1 min. Decimals are set so the rounding
 * error stays under 1 % of the smallest value a tier can display — the ms tier
 * needs none because the engine's resolution *is* 1 ms, the second tier uses two
 * (0.005 s against a 1 s floor = 0.5 %), and past a minute the question being
 * asked ("was this slow?") is coarser than 1 s: every performance budget in
 * DESIGN.md 3 and 4.12.8 (200 ms warn, 300 ms open, 2 s status) is reached or
 * missed long before the minute tier's rounding could hide it.
 *
 * Deliberately unit-formatted through `Intl` rather than i18n copy: a unit is
 * locale data, and a code-owned `"ms"` string would be a second, untranslated
 * truth about the same number.
 */
export function formatDuration(milliseconds: number, locale: string): string {
  if (milliseconds < 1000) {
    return new Intl.NumberFormat(locale, {
      style: 'unit',
      unit: 'millisecond',
      unitDisplay: 'short',
      maximumFractionDigits: 0,
    }).format(milliseconds);
  }
  if (milliseconds < 60_000) {
    return new Intl.NumberFormat(locale, {
      style: 'unit',
      unit: 'second',
      unitDisplay: 'short',
      maximumFractionDigits: 2,
    }).format(milliseconds / 1000);
  }
  const minutes = Math.floor(milliseconds / 60_000);
  const seconds = Math.round((milliseconds % 60_000) / 1000);
  const minuteText = new Intl.NumberFormat(locale, {
    style: 'unit',
    unit: 'minute',
    unitDisplay: 'short',
    maximumFractionDigits: 0,
  }).format(minutes);
  // 60 s renders as "1m 0s" rather than "1m": the seconds half is never dropped,
  // so two rows of the same length never look different because one rounded up.
  return `${minuteText} ${new Intl.NumberFormat(locale, {
    style: 'unit',
    unit: 'second',
    unitDisplay: 'short',
    maximumFractionDigits: 0,
  }).format(seconds)}`;
}

/**
 * Display oid abbreviation width, in hex chars — the width the DESIGN.md
 * wireframes render for hashes everywhere (e.g. `90463ffd` in the 5.5 log row
 * and file-history line).
 *
 * The engine writes undo-record summaries at the same width through
 * `oplog::summary_oid` / `UNDO_SUMMARY_HASH_LEN` (core/src/app/oplog.rs), and a
 * summary is read next to these same hashes, so the two sides must change
 * together. `__tests__/shortHashLen.test.ts` is the link: it reads the Rust
 * literal from disk and asserts this constant still equals it, because a
 * restated number would agree with a stale TypeScript constant and disagree
 * with the engine — the drift prose failed to prevent and the pin exists to
 * catch (DESIGN.md D141 precedent).
 */
export const SHORT_HASH_LEN = 8;

/** Abbreviates an oid to `SHORT_HASH_LEN` for display. */
export function shortHash(hash: string): string {
  return hash.slice(0, SHORT_HASH_LEN);
}

/** Splits a repo-relative path into display breadcrumbs. */
export function pathSegments(path: string): string[] {
  return path.split('/').filter(Boolean);
}

export function baseName(path: string): string {
  const index = path.lastIndexOf('/');
  return index >= 0 ? path.slice(index + 1) : path;
}

export function dirName(path: string): string {
  const index = path.lastIndexOf('/');
  return index >= 0 ? path.slice(0, index) : '';
}

export function copyText(text: string): Promise<void> {
  try {
    return navigator.clipboard.writeText(text);
  } catch {
    return Promise.reject(new Error('clipboard unavailable'));
  }
}

export async function copyTextSafe(text: string): Promise<boolean> {
  try {
    await copyText(text);
    return true;
  } catch {
    try {
      const area = document.createElement('textarea');
      area.value = text;
      area.style.position = 'fixed';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      const ok = document.execCommand('copy');
      area.remove();
      return ok;
    } catch {
      return false;
    }
  }
}
