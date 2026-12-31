import type { HighlightLevel } from '../api/types';
import type { DiffLineStatus, FileDiffDto, FileDiffHunkDto } from '../api/types';

export interface DiffSideLine {
  line: number | null;
  text: string;
  status: DiffLineStatus;
}

export interface DiffRow {
  key: string;
  left: DiffSideLine | null;
  right: DiffSideLine | null;
  /** Index of the change block (only `change` rows belong to one). */
  changeIndex: number | null;
  hunkIndex: number;
  firstOfHunk: boolean;
}

export interface DiffHunkInfo {
  index: number;
  leftStart: number;
  leftCount: number;
  rightStart: number;
  rightCount: number;
  firstRow: number;
  rowCount: number;
  changeStart: number;
  changeCount: number;
}

export interface AlignedDiff {
  rows: DiffRow[];
  hunks: DiffHunkInfo[];
  changeBlocks: number;
}

const leftOf = (line: FileDiffHunkDto['lines'][number]): DiffSideLine => ({
  line: line.leftLine ?? null,
  text: line.text,
  status: line.status,
});

const rightOf = (line: FileDiffHunkDto['lines'][number]): DiffSideLine => ({
  line: line.rightLine ?? null,
  text: line.text,
  status: line.status,
});

function alignHunk(
  hunk: FileDiffHunkDto,
  hunkIndex: number,
  rows: DiffRow[],
  changeCounter: { value: number },
  unaligned: boolean,
) {
  let pendingRemoved: FileDiffHunkDto['lines'] = [];
  let pendingAdded: FileDiffHunkDto['lines'] = [];
  const flush = () => {
    if (pendingRemoved.length === 0 && pendingAdded.length === 0) return;
    const blockIndex = changeCounter.value++;
    if (unaligned) {
      pendingRemoved.forEach((line) => {
        rows.push({
          key: `h${hunkIndex}-c${blockIndex}-l${rows.length}`,
          left: leftOf(line),
          right: null,
          changeIndex: blockIndex,
          hunkIndex,
          firstOfHunk: false,
        });
      });
      pendingAdded.forEach((line) => {
        rows.push({
          key: `h${hunkIndex}-c${blockIndex}-r${rows.length}`,
          left: null,
          right: rightOf(line),
          changeIndex: blockIndex,
          hunkIndex,
          firstOfHunk: false,
        });
      });
      pendingRemoved = [];
      pendingAdded = [];
      return;
    }
    const length = Math.max(pendingRemoved.length, pendingAdded.length);
    for (let index = 0; index < length; index += 1) {
      const left = pendingRemoved[index] ? leftOf(pendingRemoved[index]) : null;
      const right = pendingAdded[index] ? rightOf(pendingAdded[index]) : null;
      rows.push({
        key: `h${hunkIndex}-c${blockIndex}-${index}`,
        left,
        right,
        changeIndex: blockIndex,
        hunkIndex,
        firstOfHunk: false,
      });
    }
    pendingRemoved = [];
    pendingAdded = [];
  };

  for (const line of hunk.lines) {
    if (line.status === 'context') {
      flush();
      rows.push({
        key: `h${hunkIndex}-x${rows.length}`,
        left: { ...leftOf(line), status: 'context' },
        right: { ...rightOf(line), status: 'context' },
        changeIndex: null,
        hunkIndex,
        firstOfHunk: false,
      });
    } else if (line.status === 'removed') {
      pendingRemoved.push(line);
    } else {
      pendingAdded.push(line);
    }
  }
  flush();
}

export function alignDiff(diff: FileDiffDto, unaligned = false): AlignedDiff {
  const rows: DiffRow[] = [];
  const hunks: DiffHunkInfo[] = [];
  const changeCounter = { value: 0 };

  diff.hunks.forEach((hunk, hunkIndex) => {
    const firstRow = rows.length;
    const changeStart = changeCounter.value;
    alignHunk(hunk, hunkIndex, rows, changeCounter, unaligned);
    if (rows.length > firstRow) rows[firstRow].firstOfHunk = true;
    hunks.push({
      index: hunkIndex,
      leftStart: hunk.leftStart,
      leftCount: hunk.leftCount,
      rightStart: hunk.rightStart,
      rightCount: hunk.rightCount,
      firstRow,
      rowCount: rows.length - firstRow,
      changeStart,
      changeCount: changeCounter.value - changeStart,
    });
  });

  return { rows, hunks, changeBlocks: changeCounter.value };
}

/**
 * Narrowest and widest line-number gutter, in digits (IDEA rule: the number
 * column is as wide as the file's longest line number, never than three digits,
 * so a short file does not collapse and a 10^9-line file cannot ask for an
 * unbounded column). The CSS token `--ag-diff-num-w` multiplies this count by
 * one `ch` of the gutter font, which is the reason it is a digit count and not
 * a pixel value: a font-size change moves the whole column with it.
 */
export const DIFF_GUTTER_MIN_DIGITS = 3;
export const DIFF_GUTTER_MAX_DIGITS = 9;

/**
 * How many digits the line-number column of a diff must hold: the widest
 * number on either side, across the rendered rows AND the file totals the DTO
 * carries, so a collapsed view that only shows small hunk numbers still has
 * room for the last line of the file. Without a DTO (bare rows) the rows alone
 * decide.
 */
export function gutterDigits(
  aligned: Pick<AlignedDiff, 'rows'>,
  leftLines?: number | null,
  rightLines?: number | null,
): number {
  let max = 0;
  const consider = (value: number | null | undefined) => {
    if (value === null || value === undefined || !Number.isFinite(value)) return;
    const digits = String(Math.trunc(Math.abs(value))).length;
    if (digits > max) max = digits;
  };
  for (const row of aligned.rows) {
    consider(row.left?.line);
    consider(row.right?.line);
  }
  consider(leftLines);
  consider(rightLines);
  return Math.min(DIFF_GUTTER_MAX_DIGITS, Math.max(DIFF_GUTTER_MIN_DIGITS, max));
}

/**
 * Per-side token cap for word highlighting (5.4). The remaining LCS is an O(n·m)
 * DP, so 600 keeps one line under ~360k cells — inside the 16.7ms frame budget
 * (DESIGN.md 5.4 性能预算 60fps) even for pathological lines; past it we fall back to
 * whole-line coloring instead of blocking the scroll.
 */
export const MAX_HIGHLIGHT_TOKENS = 600;

export interface HighlightSegment {
  text: string;
  changed: boolean;
}


const WORD_CHUNKS = /(\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_])/gu;

export function tokenize(text: string, level: HighlightLevel): string[] {
  if (level === 'characters') return Array.from(text);
  return text.match(WORD_CHUNKS) ?? [];
}

/**
 * Token LCS for word/character/split-change highlighting. Identical prefix and
 * suffix tokens are trimmed first; the remaining LCS is quadratic and bounded by
 * MAX_HIGHLIGHT_TOKENS. No IPC: this is purely client-side rendering.
 */
export function highlightPair(
  leftText: string,
  rightText: string,
  level: HighlightLevel,
): { left: HighlightSegment[]; right: HighlightSegment[] } {
  const plain = (text: string): HighlightSegment[] => [{ text, changed: false }];
  if (level === 'none' || level === 'lines') {
    return { left: plain(leftText), right: plain(rightText) };
  }
  const left = tokenize(leftText, level);
  const right = tokenize(rightText, level);
  if (left.length > MAX_HIGHLIGHT_TOKENS || right.length > MAX_HIGHLIGHT_TOKENS) {
    return { left: plain(leftText), right: plain(rightText) };
  }

  let start = 0;
  while (start < left.length && start < right.length && left[start] === right[start]) start += 1;
  let leftEnd = left.length;
  let rightEnd = right.length;
  while (leftEnd > start && rightEnd > start && left[leftEnd - 1] === right[rightEnd - 1]) {
    leftEnd -= 1;
    rightEnd -= 1;
  }

  const leftMiddle = left.slice(start, leftEnd);
  const rightMiddle = right.slice(start, rightEnd);
  const n = leftMiddle.length;
  const m = rightMiddle.length;
  const lcsLeft = new Array<boolean>(n).fill(false);
  const lcsRight = new Array<boolean>(m).fill(false);

  if (n > 0 && m > 0) {
    const width = m + 1;
    const table = new Uint32Array((n + 1) * width);
    for (let i = n - 1; i >= 0; i -= 1) {
      for (let j = m - 1; j >= 0; j -= 1) {
        table[i * width + j] =
          leftMiddle[i] === rightMiddle[j]
            ? table[(i + 1) * width + (j + 1)] + 1
            : Math.max(table[(i + 1) * width + j], table[i * width + (j + 1)]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (leftMiddle[i] === rightMiddle[j]) {
        lcsLeft[i] = true;
        lcsRight[j] = true;
        i += 1;
        j += 1;
      } else if (table[(i + 1) * width + j] >= table[i * width + (j + 1)]) {
        i += 1;
      } else {
        j += 1;
      }
    }
  }

  const build = (tokens: string[], matches: boolean[], offset: number, end: number): HighlightSegment[] => {
    const segments: HighlightSegment[] = [];
    const push = (text: string, changed: boolean) => {
      const last = segments[segments.length - 1];
      if (last && last.changed === changed) last.text += text;
      else segments.push({ text, changed });
    };
    for (let index = 0; index < start; index += 1) push(tokens[index], false);
    for (let index = 0; index < end - offset; index += 1) push(tokens[index + offset], !matches[index]);
    for (let index = end; index < tokens.length; index += 1) push(tokens[index], false);
    return segments;
  };

  return {
    left: build(left, lcsLeft, start, leftEnd),
    right: build(right, lcsRight, start, rightEnd),
  };
}

/**
 * Human readable sizes for binary/oversized notices and the disk-space advisory.
 *
 * The single formatter for every byte count the app prints. A second one is not a
 * cosmetic problem: two formatters round independently, so the same volume ends up
 * labelled `1.2 GB` in one panel and `1.21 GB` in another, and the reader has no way to
 * tell which to believe — which is fatal for the disk advisory in particular, because
 * its whole value is a number the user can check against their own disk utility.
 *
 * Binary division (1024) with decimal-looking suffixes: every input here comes from a
 * byte count or from `git count-objects`, and Explorer/Finder/`du` compute binary while
 * printing "GB", so the comparison the reader makes is against *their* tool, and both
 * must agree on the number even though the suffix is the imprecise half.
 *
 * Rounds before the unit is finalised: 1 MiB − 1 byte used to render `1024.0 KiB`, a
 * number no reader accepts, because the tenths were computed in the smaller unit and
 * then rounded up across the band boundary.
 *
 * The `GiB`-scale arms exist for the disk advisory: a gc estimate on a real repository
 * is routinely tens of gigabytes, and the previous ceiling of MiB printed `3072.0 MiB`
 * for a 3 GB operation. `Number` is exact to 2^53 (8 PiB), above any volume in range.
 */
const KIB = 1024;
const MIB = KIB * 1024;
const GIB = MIB * 1024;
const TIB = GIB * 1024;

export function formatSize(bytes: number | undefined): string | null {
  if (bytes === undefined || bytes === null) return null;
  if (bytes < KIB) return `${bytes} B`;
  // Largest band first, so the unit chosen is the widest one that still shows at least
  // one whole unit — the band a reader would name.
  const [unit, label, next] =
    bytes >= TIB
      ? [TIB, 'TB', null]
      : bytes >= GIB
        ? [GIB, 'GB', 'TB']
        : bytes >= MIB
          ? [MIB, 'MB', 'GB']
          : [KIB, 'KB', 'MB'];
  // Tenths, rounded half-up (`+ unit / 2` before the integer division).
  let tenths = Math.floor((bytes * 10 + unit / 2) / unit);
  let chosen = label;
  if (tenths >= KIB * 10 && next !== null) {
    // Rounding crossed into the next band; only reachable within half a tenth of it.
    tenths = Math.floor(tenths / KIB);
    chosen = next;
  }
  return `${Math.floor(tenths / 10)}.${tenths % 10} ${chosen}`;
}
