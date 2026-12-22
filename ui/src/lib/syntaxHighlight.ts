/**
 * Diff syntax highlighting (DESIGN.md D234).
 *
 * A pure front-end layer over the existing diff DTOs: nothing in the diff
 * data chain changes. One file = one lazy highlight.js pass per hunk per side
 * — hunk-local, because a hunk is a contiguous run of real file lines and a
 * block comment crossing the hunk edge is the only state worth keeping. The
 * engine loads on demand (the full build carries 194 grammars, far too heavy
 * for the startup chunk) and the component tree re-renders once through
 * useSyntaxTick when it lands; until then every line renders exactly as it
 * did before, so the feature cannot flash or block.
 *
 * Token extraction parses the documented highlight() HTML output: spans walk
 * with a stack, entities decode back to the original characters, and the
 * OUTERMOST open scope of each output character becomes its class — an inner
 * decoration inside e.g. a meta or tag scope would fragment one visual unit
 * into three colors. The decode is trusted only when it reproduces the exact
 * line count and per-line character width of its input; anything else voids
 * the block and those lines render plain. Classes are a fixed static set
 * (check-styles.mjs only counts statically visible classNames, so the spans
 * below reach CSS by map lookup, never by literal).
 */
import { useSyncExternalStore } from 'react';
import { detectLanguage } from './syntaxLanguages';
import type { HighlightSegment } from './diffLayout';
import type { FileDiffHunkDto } from '../api/types';

/** One same-class run inside one line; offsets in ORIGINAL characters. */
export interface SyntaxTokenSpan {
  start: number;
  end: number;
  /** Static ag-syn-* class, or null for “no decoration here”. */
  cls: string | null;
}

/** A highlighted file; tokens(side, line) answers per rendered line. */
export interface FileSyntax {
  lang: string;
  tokens(side: 'left' | 'right', line: number | null | undefined): SyntaxTokenSpan[] | null;
}

/**
 * hljs scope (outermost; class attribute minus the hljs- prefix, space-
 * separated sub-classes joined with dots) to our static class. Lookup is
 * exact first, then the leading token, so title.class_.inherited__ can have
 * its own answer while unknown decorations of a known family still land in
 * the family bucket. Anything unmapped renders in the default text color.
 */
const SCOPE_CLASSES: ReadonlyMap<string, string> = new Map([
  ['keyword', 'ag-syn-keyword'],
  ['section', 'ag-syn-keyword'],
  ['literal', 'ag-syn-literal'],
  ['flag', 'ag-syn-literal'],
  ['number', 'ag-syn-number'],
  ['bullet', 'ag-syn-number'],
  ['string', 'ag-syn-string'],
  ['regexp', 'ag-syn-string'],
  ['char', 'ag-syn-string'],
  ['code', 'ag-syn-string'],
  ['link', 'ag-syn-string'],
  ['link_reference', 'ag-syn-string'],
  ['comment', 'ag-syn-comment'],
  ['doctag', 'ag-syn-comment'],
  ['quote', 'ag-syn-comment'],
  ['meta', 'ag-syn-meta'],
  ['function', 'ag-syn-function'],
  ['title', 'ag-syn-function'],
  ['title.function_', 'ag-syn-function'],
  ['params', 'ag-syn-params'],
  ['title.class_', 'ag-syn-type'],
  ['title.class_.inherited__', 'ag-syn-type'],
  ['title.structure_', 'ag-syn-type'],
  ['type', 'ag-syn-type'],
  ['class', 'ag-syn-type'],
  ['built_in', 'ag-syn-type'],
  ['type.builtin', 'ag-syn-type'],
  ['selector-class', 'ag-syn-type'],
  ['selector-id', 'ag-syn-type'],
  ['tag', 'ag-syn-tag'],
  ['name', 'ag-syn-tag'],
  ['selector-tag', 'ag-syn-tag'],
  ['attr', 'ag-syn-attr'],
  ['attribute', 'ag-syn-attr'],
  ['property', 'ag-syn-attr'],
  ['selector-attr', 'ag-syn-attr'],
  ['symbol', 'ag-syn-symbol'],
  ['variable', 'ag-syn-variable'],
  ['variable.language', 'ag-syn-variable'],
  ['template-variable', 'ag-syn-variable'],
  ['subst', 'ag-syn-variable'],
  ['operator', 'ag-syn-operator'],
]);

/** A whole-file diff over this many highlighted characters parses line by
 * line instead of block by block: one giant parse would block the frame. */
export const MAX_SYNTAX_SOURCE_CHARS = 200_000;
/** One line longer than this stays plain instead of poisoning the block. */
export const MAX_SYNTAX_LINE_CHARS = 4_000;
/** A hunk with more lines than this on either side renders plain. */
export const MAX_SYNTAX_LINES_PER_HUNK = 6_000;

/* ---------------------------------------------------------------- engine */

type HljsLike = {
  highlight(code: string, options: { language: string; ignoreIllegals?: boolean }): { value: string };
  getLanguage(name: string): unknown;
};

let engine: HljsLike | null = null;
let loading: Promise<boolean> | null = null;
let tick = 0;
const listeners = new Set<() => void>();

function notifyEngineReady() {
  tick += 1;
  for (const listener of listeners) listener();
}

/** Load the full-grammar bundle once. Resolves false when it cannot load;
 * a later call retries (the failed promise is dropped). */
export function ensureSyntaxEngine(): Promise<boolean> {
  if (engine) return Promise.resolve(true);
  if (!loading) {
    loading = import('highlight.js')
      .then((mod) => {
        // CJS/ESM dual shape: the ESM build default-exports the instance.
        const withDefault = mod as unknown as { default?: HljsLike } & HljsLike;
        const hl = withDefault.default ?? withDefault;
        if (typeof hl.highlight !== 'function' || typeof hl.getLanguage !== 'function') return false;
        engine = hl;
        notifyEngineReady();
        return true;
      })
      .catch(() => {
        loading = null;
        return false;
      });
  }
  return loading;
}

export function syntaxEngineReady(): boolean {
  return engine !== null;
}

/** Subscribe the calling component to “the engine just landed”. */
export function useSyntaxTick(): number {
  return useSyncExternalStore(
    (onStoreChange) => {
      listeners.add(onStoreChange);
      return () => {
        listeners.delete(onStoreChange);
      };
    },
    () => tick,
    () => 0,
  );
}

/* ---------------------------------------------------------------- decode */

const SPAN_OPEN = '<span class="';
const SPAN_CLOSE = '</span>';
const NAMED_ENTITIES: ReadonlyMap<string, string> = new Map([
  ['amp', '&'], ['lt', '<'], ['gt', '>'], ['quot', '"'], ['apos', "'"],
]);

/** Entity at k if one completes before limit; all decode to one character. */
function readEntity(value: string, k: number, limit: number): { text: string; length: number } | null {
  const semi = value.indexOf(';', k + 1);
  if (semi < 0 || semi > limit) return null;
  const body = value.slice(k + 1, semi);
  if (!body) return null;
  if (body.startsWith('#')) {
    const hex = body[1] === 'x' || body[1] === 'X';
    const digits = hex ? body.slice(2) : body.slice(1);
    if (!digits) return null;
    if (!(hex ? /^[0-9a-fA-F]+$/ : /^[0-9]+$/).test(digits)) return null;
    const code = parseInt(digits, hex ? 16 : 10);
    if (!Number.isFinite(code) || code < 0 || code > 0x10ffff) return null;
    try {
      return { text: String.fromCodePoint(code), length: semi + 1 - k };
    } catch {
      return null;
    }
  }
  const named = NAMED_ENTITIES.get(body);
  if (named === undefined) return null;
  return { text: named, length: semi + 1 - k };
}

/** hljs class attribute (space-separated; first token carries the prefix). */
function normalizeScope(raw: string): string | null {
  const stripped = raw.startsWith('hljs-') ? raw.slice('hljs-'.length) : raw;
  const full = stripped.split(' ').filter((part) => part.length > 0).join('.');
  if (!full) return null;
  const exact = SCOPE_CLASSES.get(full);
  if (exact) return exact;
  return SCOPE_CLASSES.get(full.split('.')[0]!) ?? null;
}

/**
 * Decode highlight() HTML into per-line runs, asserting the decode reproduced
 * its input exactly: unknown markup, an unbalanced close, a line-count or
 * per-line-width mismatch returns null and the caller renders the block
 * plain. On success the result tiles every line with monotonic runs.
 */
function decodeHighlightHtml(value: string, sourceLines: string[]): SyntaxTokenSpan[][] | null {
  const lineCount = sourceLines.length;
  const lines: SyntaxTokenSpan[][] = [];
  let runs: SyntaxTokenSpan[] = [];
  let lineIndex = 0;
  let out = 0;
  const stack: Array<string | null> = [];
  const put = (text: string): boolean => {
    if (lineIndex >= lineCount) return false;
    const cls = stack.length > 0 ? stack[0]! : null;
    const tail = runs[runs.length - 1];
    if (tail && tail.cls === cls) tail.end += text.length;
    else runs.push({ start: out, end: out + text.length, cls });
    out += text.length;
    return true;
  };
  let i = 0;
  while (i < value.length) {
    if (value.startsWith(SPAN_OPEN, i)) {
      const end = value.indexOf('">', i + SPAN_OPEN.length);
      if (end < 0) return null;
      stack.push(normalizeScope(value.slice(i + SPAN_OPEN.length, end)));
      i = end + 2;
      continue;
    }
    if (value.startsWith(SPAN_CLOSE, i)) {
      if (stack.length === 0) return null;
      stack.pop();
      i += SPAN_CLOSE.length;
      continue;
    }
    if (value[i] === '<') return null;
    let j = value.indexOf('<', i);
    if (j < 0) j = value.length;
    let k = i;
    while (k < j) {
      const ch = value[k]!;
      if (ch === '\n') {
        lines.push(runs);
        lineIndex += 1;
        if (lineIndex > lineCount) return null;
        runs = [];
        out = 0;
        k += 1;
        continue;
      }
      if (ch === '&') {
        const entity = readEntity(value, k, j);
        if (entity) {
          if (!put(entity.text)) return null;
          k += entity.length;
          continue;
        }
      }
      if (!put(ch)) return null;
      k += 1;
    }
    i = j;
  }
  lines.push(runs);
  // hljs may append one trailing newline; it is not a source line.
  if (lines.length === lineCount + 1 && (lines[lines.length - 1] ?? []).length === 0) {
    lines.pop();
  }
  if (lines.length !== lineCount) return null;
  for (let l = 0; l < lineCount; l += 1) {
    const runsForLine = lines[l]!;
    const width = sourceLines[l]!.length;
    let cursor = 0;
    for (const run of runsForLine) {
      if (run.start !== cursor || run.end <= run.start || run.end > width) return null;
      cursor = run.end;
    }
    if (cursor !== width) return null;
  }
  return lines;
}
/** One hljs pass over a contiguous run of source lines; null on any doubt. */
function parseBlock(hl: HljsLike, lang: string, texts: string[]): SyntaxTokenSpan[][] | null {
  if (texts.length === 0) return [];
  try {
    const result = hl.highlight(texts.join('\n'), { language: lang, ignoreIllegals: true });
    return decodeHighlightHtml(result.value, texts);
  } catch {
    return null;
  }
}

/**
 * Stateless per-line parse, the fallback when a block is refused (too big,
 * decode doubt, or one oversized line inside it). Lines over the width cap
 * stay plain instead of being fed to the grammar.
 */
function parseLinesStateless(hl: HljsLike, lang: string, texts: string[]): Array<SyntaxTokenSpan[] | null> {
  return texts.map((text) => {
    if (text.length === 0) return [];
    if (text.length > MAX_SYNTAX_LINE_CHARS) return null;
    return parseBlock(hl, lang, [text])?.[0] ?? null;
  });
}

/* ------------------------------------------------------------- assembling */

/** One hunk's contribution to one side, as line-numbered source. */
interface SideBlock {
  numbers: number[];
  texts: string[];
}

function sideBlock(hunk: FileDiffHunkDto, side: 'left' | 'right'): SideBlock {
  const numbers: number[] = [];
  const texts: string[] = [];
  for (const line of hunk.lines) {
    // Mirror diffLayout's own side projection: an added line has no left
    // side and a removed line no right side; a null gutter number means the
    // row is not addressable, so it gets no tokens either.
    if (side === 'left' && line.status === 'added') continue;
    if (side === 'right' && line.status === 'removed') continue;
    const no = side === 'left' ? line.leftLine : line.rightLine;
    if (no == null) continue;
    numbers.push(no);
    texts.push(line.text);
  }
  return { numbers, texts };
}

/**
 * Highlight one file's hunks. Cheap to call again with the same inputs but
 * not free, so callers keep it behind a useMemo on the diff identity; the
 * absent engine answers null so nothing renders differently before the
 * bundle lands. The grammar sees each hunk-side as one program (a block
 * comment or multi-line string keeps its state inside it), never across a
 * hunk edge — that boundary is a real discontinuity in what was parsed.
 */
export function buildFileSyntax(
  path: string,
  hunks: readonly FileDiffHunkDto[] | undefined | null,
): FileSyntax | null {
  const hl = engine;
  if (!hl || !hunks || hunks.length === 0) return null;
  const firstLine = hunks[0]?.lines[0]?.text;
  const lang = detectLanguage(path, firstLine);
  if (!lang || lang === 'plaintext') return null;
  if (!hl.getLanguage(lang)) return null;

  const blocks: Array<{ side: 'left' | 'right'; block: SideBlock }> = [];
  let totalChars = 0;
  for (const hunk of hunks) {
    for (const side of ['left', 'right'] as const) {
      const block = sideBlock(hunk, side);
      if (block.numbers.length === 0) continue;
      // A side this large is a machine-generated wall; coloring it costs
      // more than it tells. Leave those lines plain.
      if (block.numbers.length > MAX_SYNTAX_LINES_PER_HUNK) continue;
      for (const text of block.texts) totalChars += text.length + 1;
      blocks.push({ side, block });
    }
  }
  if (blocks.length === 0) return null;
  const lineByLine = totalChars > MAX_SYNTAX_SOURCE_CHARS;

  const bySide: Record<'left' | 'right', Map<number, SyntaxTokenSpan[]>> = {
    left: new Map(),
    right: new Map(),
  };
  for (const { side, block } of blocks) {
    const oversized = block.texts.some((text) => text.length > MAX_SYNTAX_LINE_CHARS);
    let perLine: Array<SyntaxTokenSpan[] | null>;
    if (lineByLine || oversized) {
      perLine = parseLinesStateless(hl, lang, block.texts);
    } else {
      const decoded = parseBlock(hl, lang, block.texts);
      // Decode doubt on the block: retry the same lines stateless, so one
      // pathological construct cannot dim the whole hunk.
      perLine = decoded ?? parseLinesStateless(hl, lang, block.texts);
    }
    for (let i = 0; i < block.numbers.length; i += 1) {
      const runs = perLine[i];
      if (!runs || runs.length === 0) continue;
      bySide[side].set(block.numbers[i]!, runs);
    }
  }
  if (bySide.left.size === 0 && bySide.right.size === 0) return null;
  return {
    lang,
    tokens(side, line) {
      if (line == null) return null;
      return bySide[side].get(line) ?? null;
    },
  };
}

/* ---------------------------------------------------------------- merging */

/**
 * One renderable run: the word-diff partition (text/changed) refined by the
 * syntax partition (cls). Both tile the same original line, so the merge is
 * an interval intersection; dropping cls from the result reproduces
 * segments after same-flag coalescing — the property that keeps word
 * highlighting authoritative over what characters exist.
 */
export interface RenderRun {
  text: string;
  changed: boolean;
  cls: string | null;
}

export function mergeTokenRuns(
  segments: readonly HighlightSegment[],
  tokens: readonly SyntaxTokenSpan[] | null | undefined,
): RenderRun[] {
  if (!tokens || tokens.length === 0) {
    return segments.map((segment) => ({ text: segment.text, changed: segment.changed, cls: null }));
  }
  const runs: RenderRun[] = [];
  const push = (text: string, changed: boolean, cls: string | null) => {
    if (text.length === 0) return;
    const tail = runs[runs.length - 1];
    if (tail && tail.changed === changed && tail.cls === cls) tail.text += text;
    else runs.push({ text, changed, cls });
  };
  // Walk both tilings by absolute offset. Segments carry the characters;
  // tokens only decorate, and a token hole decorates as null.
  let offset = 0;
  let tokIndex = 0;
  for (const segment of segments) {
    let taken = 0;
    while (taken < segment.text.length) {
      const here = offset + taken;
      // Seek the token covering here (tokens tile monotonically).
      while (tokIndex < tokens.length && tokens[tokIndex]!.end <= here) tokIndex += 1;
      const token = tokens[tokIndex] ?? null;
      if (token && token.start <= here && here < token.end) {
        const take = Math.min(segment.text.length - taken, token.end - here);
        push(segment.text.slice(taken, taken + take), segment.changed, token.cls);
        taken += take;
      } else {
        // Plain until the next token starts (or the end of the line).
        const stopAt = token && token.start > here
          ? Math.min(segment.text.length - taken, token.start - here)
          : segment.text.length - taken;
        push(segment.text.slice(taken, taken + stopAt), segment.changed, null);
        taken += stopAt;
      }
    }
    offset += segment.text.length;
  }
  return runs;
}
