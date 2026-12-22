/**
 * Pinyin-initial lookup for command-palette matching (DESIGN.md 2.9.3 「匹配」:
 * 模糊匹配命令名 + 拼音首字母（zh）).
 *
 * Mechanism (derived, not a shipped dictionary): GB2312's level-1 syllable
 * block (rows 16-55, codes 0xB0A1-0xD7F9) is ordered by pinyin reading, so 23
 * boundary code points partition it into the 23 legal initials (i, u, v never
 * start a syllable). INITIAL_BOUNDARIES below is exactly that partition: for
 * each initial, the first character of its run and that character's GB2312
 * code.
 *
 * JavaScript cannot *encode* GB2312 (TextEncoder is UTF-8 only), so initialOf
 * recovers a character's GB2312 code by locating it inside the level-1 block
 * decoded once at first use with TextDecoder('gbk'). WHATWG's gbk decoder is
 * mandatory in every conformant engine (Chromium WebView included) and agrees
 * with GB2312 on every level-1 cell; the decode is additionally checked
 * against the boundary characters themselves, so an engine whose codec
 * disagrees with this table disables the lookup instead of guessing.
 *
 * Honest limitation: level-2 (rows 56-87, 0xD8A1-0xF7FE) is ordered by
 * radical, not phonetically, so level-2 characters -- and everything outside
 * GB2312 (Latin, rare extensions, compatibility ideographs) -- return null
 * and then match only by literal text. A silent wrong answer would be worse
 * than this gap. Polyphones report the single reading GB2312 slotted them
 * under (的 -> 'd', not 'de'/'di').
 *
 * Why derive instead of shipping a character->pinyin dictionary: a full table
 * is thousands of entries added to the bundle (size, licensing, maintenance)
 * for a question the standard already answers; 23 entries stay auditable by
 * hand. The cost is the level-2 gap above.
 *
 * Verification of every constant (never recalled):
 * `.tmp/pinyin/check.py` encodes each boundary character with Python's
 * gb2312 codec and asserts (a) it encodes to exactly the published two-byte
 * code, (b) the codes strictly increase across all 23 entries, (c) the first
 * is >= 0xB0A1 and the last <= 0xD7F9 -- all computed from the encoded bytes.
 * Its stdout is kept next to it as `.tmp/pinyin/check.txt`.
 *
 * Published sources, cross-checked: both list the same 23 boundary
 * characters and codes (the jianshu article spells them as 26 slots whose
 * duplicated 哈/塌 entries for i/u/v collapse to this 23-entry form), and
 * every code passes the encode test above, so there is no disagreement to
 * arbitrate:
 * - 「Java实现提取拼音首字母」 full a-z boundary table with hex codes:
 *   https://www.cnblogs.com/a1439775520/articles/12947791.html
 * - 「中文转首字母」 26-slot char/intial tables:
 *   https://www.jianshu.com/p/3b6978d9aafb
 */

export interface InitialBoundary {
  /** GB2312 code of the run's first character, high byte << 8 | low byte. */
  readonly code: number;
  /** The run's first character; also the runtime self-check anchor. */
  readonly char: string;
  readonly letter: string;
}

export const INITIAL_BOUNDARIES: readonly InitialBoundary[] = [
  { code: 0xb0a1, char: '啊', letter: 'a' },
  { code: 0xb0c5, char: '芭', letter: 'b' },
  { code: 0xb2c1, char: '擦', letter: 'c' },
  { code: 0xb4ee, char: '搭', letter: 'd' },
  { code: 0xb6ea, char: '蛾', letter: 'e' },
  { code: 0xb7a2, char: '发', letter: 'f' },
  { code: 0xb8c1, char: '噶', letter: 'g' },
  { code: 0xb9fe, char: '哈', letter: 'h' },
  { code: 0xbbf7, char: '击', letter: 'j' },
  { code: 0xbfa6, char: '喀', letter: 'k' },
  { code: 0xc0ac, char: '垃', letter: 'l' },
  { code: 0xc2e8, char: '妈', letter: 'm' },
  { code: 0xc4c3, char: '拿', letter: 'n' },
  { code: 0xc5b6, char: '哦', letter: 'o' },
  { code: 0xc5be, char: '啪', letter: 'p' },
  { code: 0xc6da, char: '期', letter: 'q' },
  { code: 0xc8bb, char: '然', letter: 'r' },
  { code: 0xc8f6, char: '撒', letter: 's' },
  { code: 0xcbfa, char: '塌', letter: 't' },
  { code: 0xcdda, char: '挖', letter: 'w' },
  { code: 0xcef4, char: '昔', letter: 'x' },
  { code: 0xd1b9, char: '压', letter: 'y' },
  { code: 0xd4d1, char: '匝', letter: 'z' },
];

/**
 * Last GB2312 cell whose reading order is still phonetic (row 55, cell 89).
 * GBK assigns a few more cells inside the scanned rows (0xD7FA onward); they
 * are not phonetically ordered, so codes above this bound are rejected before
 * the partition is consulted.
 */
const PHONETIC_LAST_CODE = 0xd7f9;

const LEVEL1_FIRST_CODE = INITIAL_BOUNDARIES[0].code;
const LEVEL1_ROW_FIRST = LEVEL1_FIRST_CODE >> 8;
const LEVEL1_ROW_LAST = PHONETIC_LAST_CODE >> 8;
/** GB2312 numbers 94 cells per row, both bytes starting at 0xA1. */
const CELLS_PER_ROW = 94;

/**
 * char -> GB2312 code for every assigned level-1 cell, or null when this
 * engine's gbk decoder is missing or disagrees with the published boundary
 * table (the palette then degrades to literal matching only).
 */
let levelOneCodes: Map<string, number> | null | undefined;

function buildLevelOneCodes(): Map<string, number> | null {
  try {
    const decoder = new TextDecoder('gbk');
    const cellCount = (LEVEL1_ROW_LAST - LEVEL1_ROW_FIRST + 1) * CELLS_PER_ROW;
    const bytes = new Uint8Array(cellCount * 2);
    for (let i = 0; i < cellCount; i += 1) {
      bytes[i * 2] = LEVEL1_ROW_FIRST + Math.floor(i / CELLS_PER_ROW);
      bytes[i * 2 + 1] = 0xa1 + (i % CELLS_PER_ROW);
    }
    // Unassigned cells decode to one U+FFFD each, so the i-th decoded code
    // point still maps back to the i-th cell; U+FFFD itself is skipped below.
    const block = Array.from(decoder.decode(bytes));
    if (block.length !== cellCount) return null;
    const codes = new Map<string, number>();
    for (let i = 0; i < cellCount; i += 1) {
      const ch = block[i];
      if (ch === '\uFFFD') continue;
      codes.set(ch, ((LEVEL1_ROW_FIRST + Math.floor(i / CELLS_PER_ROW)) << 8) | (0xa1 + (i % CELLS_PER_ROW)));
    }
    const tableMatchesCodec = INITIAL_BOUNDARIES.every((entry) => codes.get(entry.char) === entry.code);
    return tableMatchesCodec ? codes : null;
  } catch {
    return null;
  }
}

/** The initial letter of a single code point, or null when no initial can be
 * derived from the GB2312 phonetic block (level-2, Latin, symbols, astral). */
export function initialOf(ch: string): string | null {
  if (levelOneCodes === undefined) levelOneCodes = buildLevelOneCodes();
  const codes = levelOneCodes;
  if (!codes) return null;
  const code = codes.get(ch);
  if (code === undefined || code > PHONETIC_LAST_CODE) return null;
  let lo = 0;
  let hi = INITIAL_BOUNDARIES.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (INITIAL_BOUNDARIES[mid].code <= code) lo = mid + 1;
    else hi = mid;
  }
  // Unreachable in practice: `code >= LEVEL1_FIRST_CODE` is the decode range's
  // own lower bound, but an answer of null for a below-table code is the
  // honest one, so the function keeps the shape instead of asserting.
  return lo === 0 ? null : INITIAL_BOUNDARIES[lo - 1].letter;
}

/**
 * Pinyin-initials string of a label: one letter per character that has one
 * (Chinese characters via the block above), Latin letters kept lowercased,
 * everything else (digits, spaces, punctuation, level-2 gaps) dropped — a
 * user typing `kck` means 克隆仓库, and "显示 Log 标签" becoming `xslogbq`
 * should not carry the space's absence as noise. `null` when nothing in the
 * text has a derivable initial (pure Latin/digits), because then there is no
 * initials string for a query to mean.
 */
export function initialsOf(text: string): string | null {
  let out = '';
  let hadInitial = false;
  for (const ch of text) {
    if (/[a-z]/i.test(ch)) {
      out += ch.toLowerCase();
      continue;
    }
    const initial = initialOf(ch);
    if (initial !== null) {
      out += initial;
      hadInitial = true;
    }
  }
  return hadInitial ? out : null;
}

/**
 * The palette rebuilds its command list on every language change and t()
 * re-run, so per-label initials are memoized. 128 entries: the two locale
 * registries together hold 41 labels each (82), so normal use — including one
 * language switch per session — never evicts, while a pathological caller
 * churning fresh strings stays bounded. Map keeps insertion order and hits
 * are reinserted, so eviction drops the least-recently-used entry.
 */
const INITIALS_CACHE_LIMIT = 128;
const initialsCache = new Map<string, string | null>();

export function cachedInitials(label: string): string | null {
  const hit = initialsCache.get(label);
  if (hit !== undefined) {
    initialsCache.delete(label);
    initialsCache.set(label, hit);
    return hit;
  }
  const value = initialsOf(label);
  if (initialsCache.size >= INITIALS_CACHE_LIMIT) {
    const oldest = initialsCache.keys().next();
    if (!oldest.done) initialsCache.delete(oldest.value);
  }
  initialsCache.set(label, value);
  return value;
}
