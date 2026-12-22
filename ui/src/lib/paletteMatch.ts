/**
 * Pure fuzzy matcher for the command palette (DESIGN.md 2.9.3 「匹配」: 模糊
 * 匹配命令名 + 拼音首字母（zh）). No React, no i18n, no store — the component
 * passes the label, its cached pinyin initials and its id in, so the ranking
 * here is testable in isolation.
 *
 * Rank order (MATCH_RANK): literal prefix > literal word-boundary > literal
 * substring > pinyin-initials > plain letter-subsequence. Contiguous literal
 * hits always beat scattered ones; initials beat a ragged subsequence because
 * zh users typing `kck` mean 克隆仓库, not any label that happens to contain
 * those letters somewhere.
 */

/** How a query matched, best first. */
export type MatchKind = 'prefix' | 'word' | 'substring' | 'initials' | 'subsequence';

export const MATCH_RANK: Readonly<Record<MatchKind, number>> = {
  prefix: 0,
  word: 1,
  substring: 2,
  initials: 3,
  subsequence: 4,
};

/** `[start, end)` UTF-16 range inside the candidate the hit was found in. */
export interface MatchRange {
  start: number;
  end: number;
}

export interface PaletteMatch {
  kind: MatchKind;
  rank: number;
  /**
   * True when `ranges` index into `label`. An id-only hit carries id-relative
   * ranges — highlighting the label with them would mark the wrong text, so
   * the UI must check this flag before rendering `<mark>`.
   */
  fromLabel: boolean;
  /**
   * Ascending, non-overlapping. A contiguous hit is one span; a subsequence
   * hit is one span per consumed character; an initials hit is empty — the
   * match lives in the initials string, not the label, and highlighting label
   * text for it would be a lie.
   */
  ranges: readonly MatchRange[];
}

/** `[start, end)` in UTF-16 indices of the *candidate* the hit was found in. */
function contiguous(text: string, needle: string): { kind: MatchKind; ranges: readonly MatchRange[] } | null {
  const start = text.indexOf(needle);
  if (start < 0) return null;
  const kind: MatchKind = start === 0 ? 'prefix' : isWordStart(text, start) ? 'word' : 'substring';
  return { kind, ranges: [{ start, end: start + needle.length }] };
}

function isWordStart(text: string, index: number): boolean {
  const before = text[index - 1];
  // A hit right after a non-alphanumeric (space, punctuation, CJK — Chinese
  // has no word spaces, so every CJK-to-Latin seam counts) reads as the start
  // of a word: "New branch…" matches `branch` at a boundary, not mid-token.
  return before !== undefined && !/[a-z0-9]/i.test(before);
}

function subsequence(text: string, needle: string): readonly MatchRange[] | null {
  const ranges: MatchRange[] = [];
  let cursor = 0;
  for (const ch of needle) {
    const at = text.indexOf(ch, cursor);
    if (at < 0) return null;
    ranges.push({ start: at, end: at + 1 });
    cursor = at + 1;
  }
  return ranges;
}

const PURE_INITIAL_QUERY = /^[a-z]+$/;

/**
 * Match `query` (trimmed + lowercased by the caller; empty queries never reach
 * the matcher — the component shows the registry order then) against one
 * command. `label`/`id` are the human label and internal id, `initials` the
 * label's cached pinyin-initials string (see i18n/pinyinInitials). Returns
 * null when nothing matches.
 *
 * Two candidates per command: the label usually carries the meaning, but zh
 * labels have no Latin text at all ("clone" must still find 克隆仓库), so the
 * id participates too; ties go to the label because its ranges are the ones
 * the UI can honestly highlight.
 *
 * The initials pass runs only for pure-ASCII-letter queries: digits and
 * punctuation can never be initials, and mixed queries like "git stash" mean
 * their literal part.
 */
export function matches(
  query: string,
  label: string,
  initialLetters: string | null,
  id = '',
): PaletteMatch | null {
  if (!query) return null;
  const haystack = label.toLowerCase();

  let bestKind: MatchKind | null = null;
  let bestRanges: readonly MatchRange[] = [];
  let bestFromLabel = false;
  const consider = (kind: MatchKind, ranges: readonly MatchRange[], fromLabel: boolean) => {
    if (!bestKind || MATCH_RANK[kind] < MATCH_RANK[bestKind]) {
      bestKind = kind;
      bestRanges = ranges;
      bestFromLabel = fromLabel;
    }
  };

  considerLiteral(contiguous(haystack, query), true);
  considerLiteral(contiguous(id.toLowerCase(), query), false);
  // Scattered matching only once every contiguous route is exhausted.
  const labelSeq = bestKind === null ? subsequence(haystack, query) : null;
  const idSeq = bestKind === null ? subsequence(id.toLowerCase(), query) : null;
  if (labelSeq) consider('subsequence', labelSeq, true);
  if (idSeq) consider('subsequence', idSeq, false);

  if (PURE_INITIAL_QUERY.test(query) && initialLetters) {
    const inInitials = subsequence(initialLetters, query);
    if (inInitials && (!bestKind || MATCH_RANK.initials < MATCH_RANK[bestKind])) {
      return { kind: 'initials', rank: MATCH_RANK.initials, fromLabel: true, ranges: [] };
    }
  }
  if (!bestKind) return null;
  return {
    kind: bestKind,
    rank: MATCH_RANK[bestKind],
    fromLabel: bestFromLabel,
    ranges: bestRanges,
  };

  function considerLiteral(
    hit: { kind: MatchKind; ranges: readonly MatchRange[] } | null,
    fromLabel: boolean,
  ) {
    if (hit) consider(hit.kind, hit.ranges, fromLabel);
  }
}
