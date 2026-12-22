#!/usr/bin/env node
/**
 * Pseudo-locale gate (DESIGN.md 4.9 「防回归」: 伪语言截断测试, 布局允许 N% 文案膨胀).
 *
 * The design promises that the layout tolerates N% copy inflation, measured by a
 * pseudo-locale check that exposes truncation before a user sees it. This script is
 * the offline half of that promise: it inflates every catalogue value by the budget
 * read from DESIGN.md at runtime and proves that each statically-rendered chrome
 * label lands in a container whose CSS declares an overflow policy.
 *
 * The failure this exists for is visible-without-being-measured: zh-CN chrome strips
 * were sized for CJK glyphs, en-US is longer by a large factor, and a label that
 * overflows `white-space: nowrap` chrome (toolbar button, status-bar segment, dialog
 * footer) silently pushes or clips the strip on the locale nobody screenshotted.
 *
 * The budget is never a constant here. `parseInflationPercent` reads the normative
 * 「布局允许 N% 文案膨胀」 clause out of DESIGN.md §4.9 on every run; the magic-number
 * rule (AGENT-RULES §5.2) forbids hard-coding `1.3`, because the design line and the
 * gate would then drift apart while both still "pass". An unparseable clause aborts
 * the run (`BUDGET_UNREADABLE`) rather than falling back to a number.
 *
 * Counting rule (stated because asserting lengths without one is meaningless):
 * a "length" is a GRAPHEME count via `Intl.Segmenter` (Node built-in, no dependency).
 * Code points would split combining marks and emoji ZWJ sequences; UTF-16 units split
 * astral characters; graphemes match what a human counts as "characters of copy",
 * which is what a truncation budget is spent on. A zh-CN value inflated with CJK
 * fillers is therefore compared on the same ruler it was budgeted with: the filler
 * choice (CJK 文 vs Latin x) follows the dominant script of the original value, so a
 * Chinese sentence is measured in CJK graphemes on both sides of the comparison.
 *
 * The transform preserves structure the i18next runtime needs:
 *   - interpolation placeholders `{{name}}`, `{{- name}}`, `{{ts, datetime}}` (any
 *     `{{…}}` run without nested braces) pass through byte-identical — mangling one
 *     would make the gate pass for the wrong reason, since the runtime would crash
 *     on a broken placeholder instead of truncating;
 *   - HTML/JSX-ish tags (`<b>`, `</code>`, and literals like `<remote>/<branch>`
 *     that read as tags) pass through untouched;
 *   - leading/trailing whitespace — the layout-meaningful kind — stays verbatim at
 *     the edges; the filler is injected before any trailing run of whitespace, and
 *     zero-width characters inside a text run are never moved;
 *   - plural/singular structure lives in the KEY (`key_one`/`key_other`), which this
 *     gate never rewrites — only values are inflated, per leaf, independently.
 *
 * What a finding means (stable token, greppable like the other gates'):
 *   UNGUARDED_NOWRAP  a literal t('key') rendered as JSX text sits in an element
 *                     chain where some rule declares `white-space: nowrap` and no
 *                     rule in the chain declares an overflow policy (text-overflow,
 *                     a wrapping white-space, min-width: 0, max-width, or overflow
 *                     clipping). The inflated label CAN push that layout.
 *   INFLATION_SHORTFALL internal invariant: the transform produced a value shorter
 *                     than ceil(base × factor) — the gate itself is broken.
 *   BUDGET_UNREADABLE thrown when the DESIGN.md clause cannot be parsed; no run
 *                     happens on a guessed budget.
 *
 * Scope limits, stated so the gate is not trusted beyond what it does — see the
 * gap notes at each heuristic:
 *   - containers are recovered by a JSX-lite tag scan per .tsx: comments are
 *     blanked (a doc comment's `hit<keys.length` reads as an opening tag and
 *     corrupts every later chain otherwise), TS generics are guarded by the
 *     preceding character (`Array<string>` is not markup), attribute braces are
 *     brace-aware (`className={`a ${b}`}` must not swallow the file until its
 *     next `>`), and className interpolations are blanked. It remains a
 *     heuristic: unbalanced generated markup can still mis-nest, and an
 *     unmatched close tag pops to the nearest frame of the same name, so a chain
 *     can end up shorter — which fails toward "no container found"
 *     (report-only), never toward a false finding;
 *   - a label whose container chain carries no `nowrap` is safe by CSS default
 *     (white-space is `normal`, i.e. the text wraps) and is reported, not
 *     flagged; a `flex-wrap: wrap` ancestor row counts as a declared policy
 *     because the chip drops to the next line instead of widening the layout;
 *   - attribute-position copy (`title=`, `aria-label=`, `placeholder=`,
 *     `okText=`, …) and object-property copy (the `title:`/`content:`/`okText:`
 *     of a confirm-dialog config, menu `label:`, …) is not in-flow text:
 *     tooltips and dialogs size themselves, and AntD modal footers are library
 *     CSS this repo does not own, so those sites are listed with their policy as
 *     "attribute/library — not asserted" but cannot produce findings;
 *   - copy first stored in a JS value — `hints.push(t(…))` building a tooltip,
 *     `const label = t(…)`, a template-literal fragment, an array of hint
 *     strings — has no statically-attributable container at the call site; it is
 *     bucketed "JS value — not asserted". It can still reach the screen through
 *     the variable later, which is exactly why computed sites are not audited;
 *   - keys rendered through computed lookups (`t(job.titleKey)`) have no static
 *     site to attribute a container to; they appear in the longest-values list only.
 *
 * Run: node scripts/check-pseudolocale.mjs
 *      node scripts/check-pseudolocale.mjs --self-test   (fixtures must fire / not-fire)
 * `--self-test` proves the gate can fail: each fixture names the drift it injects.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { transformSync } from 'esbuild';

const here = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(here, '..');
const repoRoot = path.resolve(uiRoot, '..');
const designPath = path.join(repoRoot, 'DESIGN.md');

/** The normative clause; the percent is the ONLY source of the budget. */
const BUDGET_CLAUSE = /布局允许\s*(\d+(?:\.\d+)?)\s*%\s*文案膨胀/;

/**
 * Parse the inflation budget out of a DESIGN.md text. Throws instead of defaulting:
 * a silently-guessed factor is the drift this design line exists to prevent.
 */
export function parseInflationPercent(designText) {
  const match = BUDGET_CLAUSE.exec(designText);
  if (!match) {
    throw new Error(
      'BUDGET_UNREADABLE: the 「布局允许 N% 文案膨胀」 clause of DESIGN.md §4.9 (防回归) is missing or rewritten; ' +
        'this gate refuses to run on a guessed budget — restore the clause or update this parser together with the design line',
    );
  }
  return Number(match[1]);
}

/* ------------------------------------------------------------------ counting */

const segmenter = new Intl.Segmenter('en', { granularity: 'grapheme' });

/** Grapheme count — the counting rule documented in the header. */
export function countGraphemes(value) {
  let n = 0;
  for (const _ of segmenter.segment(value)) n += 1;
  return n;
}

/* ---------------------------------------------------------------- transform */

/** Structural spans the transform must never touch (header lists the reasons). */
const STRUCTURE_SPLIT = /(\{\{[^{}]*\}\}|<\/?[A-Za-z][^<>]*>)/;

/** CJK presence decides the filler so the ruler matches the script. */
const CJK = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]/u;

/**
 * Deterministic pseudo-locale form of one catalogue value. The longest text run
 * carries the whole pad, injected before its trailing whitespace, so edge
 * whitespace and zero-width runs at the value boundary keep their positions.
 * Guaranteed: countGraphemes(result) >= ceil(countGraphemes(value) * factor) + 1
 * for every non-blank value (the +1 keeps the margin unambiguous at rounding
 * boundaries — a result that merely *equals* the budget would let an off-by-one
 * in either the parser or the segmenter nullify the gate).
 */
export function pseudoValue(value, factor) {
  if (value.trim() === '') return value;
  const base = countGraphemes(value);
  const target = Math.ceil(base * factor) + 1;
  const filler = CJK.test(value) ? '文' : 'x';
  const tokens = value.split(STRUCTURE_SPLIT);
  let longest = -1;
  let longestLen = -1;
  for (let i = 0; i < tokens.length; i += 1) {
    // Odd indices are the captured structural spans — split keeps them inline.
    if (i % 2 === 1) continue;
    const len = countGraphemes(tokens[i]);
    if (len > longestLen) {
      longestLen = len;
      longest = i;
    }
  }
  if (longest < 0) return value + filler.repeat(Math.max(0, target - base));
  const pad = filler.repeat(Math.max(0, target - base));
  const [_, lead, core, trail] = /^(\s*)([\s\S]*?)(\s*)$/.exec(tokens[longest]);
  tokens[longest] = lead + core + pad + trail;
  return tokens.join('');
}

/* --------------------------------------------------------------- catalogue */

/**
 * Evaluate one TS module and return its exports — same loader shape as
 * check-i18n.mjs, so both gates read the same meaning out of the catalogues.
 */
const moduleCache = new Map();
function loadModule(file) {
  const resolved = path.resolve(file);
  if (moduleCache.has(resolved)) return moduleCache.get(resolved);
  const ext = path.extname(resolved);
  const target = ext ? resolved : `${resolved}.ts`;
  const code = transformSync(fs.readFileSync(target, 'utf8'), { loader: 'ts', format: 'cjs' }).code;
  const mod = { exports: {} };
  moduleCache.set(resolved, mod.exports);
  const localRequire = (specifier) => {
    if (!specifier.startsWith('.')) throw new Error(`unexpected import "${specifier}" in ${target}`);
    return loadModule(path.resolve(path.dirname(target), specifier));
  };
  new Function('module', 'exports', 'require', code)(mod, mod.exports, localRequire);
  moduleCache.set(resolved, mod.exports);
  return mod.exports;
}

const leaves = (node, prefix = '') =>
  Object.entries(node).flatMap(([key, value]) =>
    value && typeof value === 'object' ? leaves(value, prefix ? `${prefix}.${key}` : key) : [[prefix ? `${prefix}.${key}` : key, value]],
  );

/** Every catalogue leaf as `locale -> key -> value`, engine copy merged under screen copy like `index.ts` does. */
export function loadCatalog() {
  const { resources } = loadModule(path.join(uiRoot, 'src/i18n/resources.ts'));
  const { engineMessages } = loadModule(path.join(uiRoot, 'src/i18n/engineMessages.ts'));
  const catalog = {};
  // Every locale in the catalogue, derived from `resources.ts`: the transform
  // invariant in `main` must see all of them. The site analysis keeps its
  // en-US ruler by design — en is the longest-form locale the budget was
  // budgeted against (see the header note on CJK fillers).
  for (const locale of Object.keys(resources)) {
    const flat = new Map(leaves(resources[locale].translation));
    for (const [key, value] of leaves(engineMessages[locale])) {
      if (!flat.has(key)) flat.set(key, value);
    }
    catalog[locale] = flat;
  }
  return catalog;
}

/* ------------------------------------------------------------------- CSS */

/** Block comments only — `//` is not a comment in CSS (same stripper as check-styles.mjs). */
const stripCssComments = (text) => text.replace(/\/\*[\s\S]*?\*\//g, '');

/**
 * Per-class overflow facts from the stylesheets: which classes declare `nowrap`
 * and which declare a policy. A rule "governs" a class when its selector names
 * it, as ancestor or directly — same selector-mention semantics as
 * check-styles.mjs's definedClasses, because an ancestor `nowrap` is exactly the
 * inherited risk the design clause is about, and an ancestor `overflow: hidden`
 * is exactly the inherited protection.
 */
export function classOverflowPolicies(cssFiles) {
  const byClass = new Map();
  for (const file of cssFiles) {
    const text = stripCssComments(fs.readFileSync(file, 'utf8'));
    for (const block of text.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      const selector = block[1].trim();
      const body = block[2];
      if (!selector.startsWith('.') && !/\.ag-/.test(selector)) continue;
      const names = new Set();
      for (const m of selector.matchAll(/\.(ag-[a-z0-9]+(?:-[a-z0-9]+)*)\b/g)) names.add(m[1]);
      const nowrap = /white-space\s*:\s*nowrap/.test(body);
      const policies = [];
      if (/text-overflow\s*:/.test(body)) policies.push('text-overflow');
      if (/white-space\s*:\s*(normal|pre-wrap|pre-line|break-spaces)/.test(body)) policies.push('wraps');
      // A wrapping flex row protects the same way a wrapping white-space does:
      // the chip drops to the next line instead of widening the layout.
      if (/flex-wrap\s*:\s*wrap/.test(body)) policies.push('wraps row');
      if (/min-width\s*:\s*0/.test(body)) policies.push('min-width:0');
      if (/max-width\s*:/.test(body)) policies.push('max-width');
      // `overflow-y` alone only scrolls vertically — it says nothing about the
      // horizontal axis the inflated label pushes on, so it is not a policy.
      if (/overflow(-x)?\s*:\s*(hidden|auto|scroll|clip)/.test(body)) policies.push('clips');
      // `flex-shrink: 0` / `flex: none` is the opposite of a policy — it
      // *guarantees* the row grows with the label — so it is reported as info,
      // never counted as protection.
      const info = [];
      if (/flex-shrink\s*:\s*0/.test(body)) info.push('flex-shrink:0 (grows with the label)');
      else if (/flex\s*:\s*none/.test(body)) info.push('flex:none (grows with the label)');
      for (const name of names) {
        const entry = byClass.get(name) ?? { nowrap: false, policies: new Set(), info: new Set() };
        entry.nowrap ||= nowrap;
        for (const p of policies) entry.policies.add(p);
        for (const i of info) entry.info.add(i);
        byClass.set(name, entry);
      }
    }
  }
  for (const entry of byClass.values()) {
    entry.policies = [...entry.policies];
    entry.info = [...entry.info];
  }
  return byClass;
}

/* ------------------------------------------------------------- JSX sites */

/** The translate-call shapes that prove a literal is copy (same callee set as check-i18n.mjs). */
const RENDER_CALL = /(?:^|[^\w$])((?:[\w$]+\.)*(?:t|translate))\s*\(\s*(['"])([A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)+)\2\s*[,)]/g;

/**
 * Blanks `//` and block comments with same-length spaces (newlines kept, so
 * indices and line numbers survive). A comment's `hit<keys.length` otherwise
 * reads as an opening tag, and an unterminated quote-looking apostrophe in a
 * comment would swallow real markup from any later quote scanner — strings are
 * skipped intact rather than blanked, because the tag scanner needs their
 * quotes to stay in place.
 */
function blankComments(source) {
  const out = source.split('');
  const blank = (a, b) => {
    for (let k = a; k < b && k < out.length; k += 1) if (out[k] !== '\n') out[k] = ' ';
  };
  let i = 0;
  while (i < source.length) {
    const c = source[i];
    if (c === '/' && source[i + 1] === '/') {
      let j = i;
      while (j < source.length && source[j] !== '\n') j += 1;
      blank(i, j);
      i = j;
      continue;
    }
    if (c === '/' && source[i + 1] === '*') {
      let j = i + 2;
      while (j < source.length && !(source[j] === '*' && source[j + 1] === '/')) j += 1;
      blank(i, j + 2);
      i = j + 2;
      continue;
    }
    if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < source.length && source[j] !== c && source[j] !== '\n') {
        if (source[j] === '\\') j += 1;
        j += 1;
      }
      i = source[j] === c ? j + 1 : i + 1;
      continue;
    }
    if (c === '`') {
      let j = i + 1;
      while (j < source.length && source[j] !== '`') {
        if (source[j] === '\\') j += 1;
        j += 1;
      }
      i = j < source.length ? j + 1 : j;
      continue;
    }
    i += 1;
  }
  return out.join('');
}

/** Forward consume a `'`/`"`/`` ` `` literal from its opening quote; -1 if unterminated. */
function skipQuoted(src, i) {
  const q = src[i];
  let k = i + 1;
  while (k < src.length) {
    if (src[k] === '\\') { k += 2; continue; }
    if (src[k] === q) return k + 1;
    if (q === '`' && src[k] === '$' && src[k + 1] === '{') {
      const e = skipBraced(src, k + 1);
      if (e < 0) return -1;
      k = e;
      continue;
    }
    // A quote-only literal never spans a line; anything that does was never a string.
    if (q !== '`' && src[k] === '\n') return -1;
    k += 1;
  }
  return -1;
}

/** Forward consume a balanced `{…}` (string-aware) from the opening brace; -1 if unbalanced. */
function skipBraced(src, i) {
  let depth = 0;
  let k = i;
  while (k < src.length) {
    const c = src[k];
    if (c === '{') depth += 1;
    else if (c === '}') {
      depth -= 1;
      if (depth === 0) return k + 1;
    } else if (c === '"' || c === "'" || c === '`') {
      const e = skipQuoted(src, k);
      if (e < 0) return -1;
      k = e;
      continue;
    }
    k += 1;
  }
  return -1;
}

/** Words that legitimately precede a JSX expression (`return <div>`) and so must not trip the generic guard. */
const JSX_LEAD_WORDS = /^(?:return|case|do|else|yield|await)$/;

/**
 * Does the `<` at i open a tag? `Array<string>`, `useState<FlatRow[]>` and
 * `hit<keys.length` all look like tags to a scanner that ignores context: a
 * real opening tag never follows an identifier, `.` `)` `]` or a plain `>`,
 * so those reject (keywords like `return` excepted). The guard is one-sided
 * on purpose — a JSX text run like `text <b>` is missed rather than tracked,
 * which shortens a chain toward report-only, never toward a false finding.
 */
function opensTag(src, i) {
  // A closing tag may follow JSX text (`English</Radio>`), so only openings
  // carry the generic guard.
  if (src[i + 1] === '/') return /[A-Za-z]/.test(src[i + 2] ?? '');
  if (!/[A-Za-z]/.test(src[i + 1] ?? '')) return false;
  let p = i - 1;
  while (p >= 0 && (src[p] === ' ' || src[p] === '\t')) p -= 1;
  if (p < 0) return true;
  const c = src[p];
  if (/[\w$]/.test(c)) {
    let s = p;
    while (s >= 0 && /[\w$]/.test(src[s])) s -= 1;
    return JSX_LEAD_WORDS.test(src.slice(s + 1, p + 1));
  }
  return c !== '.' && c !== ')' && c !== ']';
}

/**
 * Tag spans of a blanked TSX source, walked by index. The old one-shot regex
 * died three ways: `{[^}]*}` truncated at the first inner brace of
 * `` className={`a ${b}`} `` and then swallowed the file until its next `>`;
 * generics parsed as tags; and comments contributed phantom opens. Braces and
 * quotes now consume to their partners, so each tag span is exact.
 */
function scanTags(src) {
  const tags = [];
  let i = 0;
  while (i < src.length) {
    if (src[i] !== '<' || !opensTag(src, i)) {
      i += 1;
      continue;
    }
    let j = i + 1;
    const close = src[j] === '/';
    if (close) j += 1;
    const nameStart = j;
    while (j < src.length && /[\w.:-]/.test(src[j])) j += 1;
    const name = src.slice(nameStart, j);
    if (name === '') {
      i += 1;
      continue;
    }
    let end = -1;
    let selfClose = false;
    let k = j;
    while (k < src.length) {
      const c = src[k];
      if (c === '{') {
        const e = skipBraced(src, k);
        if (e < 0) break;
        k = e;
        continue;
      }
      if (c === '"' || c === "'" || c === '`') {
        const e = skipQuoted(src, k);
        if (e < 0) break;
        k = e;
        continue;
      }
      if (c === '>') {
        end = k + 1;
        selfClose = k - 1 > j && src[k - 1] === '/';
        break;
      }
      k += 1;
    }
    if (end > 0) {
      tags.push({ index: i, close, name, selfClose, attrEnd: end });
      i = end;
      continue;
    }
    i += 1;
  }
  return tags;
}

/**
 * The innermost-construct verdict for a call: walk the blanked source back
 * from the callee, skipping string/template literals, counting brackets. The
 * first unmatched construct decides — `(` or `[` means the copy is a JS value
 * (call argument, array element, callback body); a `{` preceded by `>` is a
 * JSX expression container, so the text renders in flow; a `{` preceded by
 * `=` is an attribute expression; a `{` that opens an object literal puts the
 * call at property position when the token before it is `:`. Everything else
 * (statement boundary, block body) is a JS value. A grouping paren around a
 * JSX children expression is never reached: the children `{` comes first.
 */
function verdictAt(blank, callStart, stack) {
  for (const frame of stack) {
    // Any copy inside an opening tag's attribute span is prop/library text.
    if (callStart > frame.attrStart && callStart < frame.attrEnd - 1) return 'attribute';
  }
  let i = callStart - 1;
  let depth = 0;
  while (i >= 0) {
    const c = blank[i];
    if (c === '"' || c === "'") {
      let j = i - 1;
      let found = false;
      while (j >= 0 && blank[j] !== '\n') {
        if (blank[j] === '\\') { j -= 2; continue; }
        if (blank[j] === c) { found = true; break; }
        j -= 1;
      }
      // No same-line opening quote: a JSX-text apostrophe, not a string.
      i = found ? j - 1 : i - 1;
      continue;
    }
    if (c === '`') {
      let j = i - 1;
      let found = false;
      while (j >= 0) {
        if (blank[j] === '\\') { j -= 2; continue; }
        if (blank[j] === '`') { found = true; break; }
        j -= 1;
      }
      i = found ? j - 1 : i - 1;
      continue;
    }
    if (c === ')' || c === ']' || c === '}') {
      depth += 1;
      i -= 1;
      continue;
    }
    if (c === '(' || c === '[') {
      if (depth === 0) return 'value';
      depth -= 1;
      i -= 1;
      continue;
    }
    if (c === ';') return 'value';
    if (c === '{') {
      if (depth > 0) {
        depth -= 1;
        i -= 1;
        continue;
      }
      let p = i - 1;
      while (p >= 0 && /\s/.test(blank[p])) p -= 1;
      const prev = p >= 0 ? blank[p] : '';
      // `>` (tag end, not `=>`) or `}` (adjacent expression): a JSX expression
      // container — whatever ternaries or colons its arms hold, the copy renders.
      if ((prev === '>' && blank[p - 1] !== '=') || prev === '}') return 'text';
      // Not a container: an object literal, attribute expression, or block.
      // A `:` with no unpaired `?` before it marks property position; quoted
      // spans are skipped so a colon inside `'16:00'` does not pose as one.
      let bd = 0;
      let q = 0;
      let col = 0;
      for (let k = i + 1; k < callStart; k += 1) {
        const b = blank[k];
        if (b === '"' || b === "'" || b === '`') {
          const e = skipQuoted(blank, k);
          if (e > 0 && e <= callStart) k = e - 1;
          continue;
        }
        if (b === '(' || b === '[' || b === '{') bd += 1;
        else if (b === ')' || b === ']' || b === '}') bd -= 1;
        else if (bd === 0 && b === '?') q += 1;
        else if (bd === 0 && b === ':') col += 1;
      }
      if (col > q) return 'property';
      if (prev === '=') return 'attribute';
      return 'value';
    }
    i -= 1;
  }
  return 'value';
}

/** Cut `${…}` interpolations so a template className reads whole (blankInterpolations in check-styles.mjs). */
const blankInterpolations = (s) => s.replace(/\$\{(?:[^{}]|\{[^{}]*\})*\}/g, (m) => ' '.repeat(m.length));

/**
 * The class tokens of a className attribute value. Quotes, braces and template
 * backticks all become one token soup: `blankInterpolations` first (a template
 * like `ag-row${i}` must yield `ag-row`, its real base class, exactly as
 * check-styles.mjs decided), then a plain `\bag-…` word scan, so the ternary
 * form `className={cond ? 'a' : 'b'}` yields both arms rather than nothing.
 */
const classesInAttribute = (attr) => {
  const m = /class(?:Name)?\s*=\s*(?:"([^"]*)"|'([^']*)'|\{([^}]*)\}|`([^`]*)`)/.exec(attr);
  if (!m) return [];
  const value = m[1] ?? m[2] ?? m[3] ?? m[4] ?? '';
  return [...blankInterpolations(value).matchAll(/\bag-[a-z0-9]+(?:-[a-z0-9]+)*\b/g)].map((t) => t[0]);
};

/**
 * Literal translate sites of one TSX source with their JSX ancestor chain and a
 * flow verdict ('text' | 'attribute' | 'property' | 'value'). Only 'text' copy
 * is width-governed at the call site, so only 'text' can produce a finding.
 * The tag scan is JSX-lite (header: heuristic, fails toward report-only): open
 * tags push their className tokens, matching close tags pop, self-closing tags
 * never push.
 */
export function renderSites(source) {
  const blank = blankComments(source);
  const tags = scanTags(blank);
  const calls = [];
  for (const m of blank.matchAll(RENDER_CALL)) {
    calls.push({ key: m[3], index: m.index + m[0].indexOf(m[1]) });
  }
  const sites = [];
  const stack = [];
  let ti = 0;
  for (const call of calls) {
    while (ti < tags.length && tags[ti].index < call.index) {
      const tag = tags[ti];
      if (tag.close) {
        for (let s = stack.length - 1; s >= 0; s -= 1) {
          if (stack[s].name === tag.name) {
            stack.length = s;
            break;
          }
        }
      } else if (!tag.selfClose) {
        stack.push({
          name: tag.name,
          classes: classesInAttribute(blank.slice(tag.index, tag.attrEnd)),
          attrStart: tag.index,
          attrEnd: tag.attrEnd,
        });
      }
      ti += 1;
    }
    sites.push({
      key: call.key,
      index: call.index,
      line: source.slice(0, call.index).split('\n').length,
      verdict: verdictAt(blank, call.index, stack),
      chain: stack.flatMap((f) => f.classes),
    });
  }
  return sites;
}

/* -------------------------------------------------------------- analysis */

/**
 * Cross-check rendered sites against CSS policies. `unguarded` are the findings;
 * `rows` is the review table (every flow site, so the reviewer sees the *longest*
 * labels and their container's declared policy, not only the failures).
 */
export function analyzeSites(sitesByFile, policies, catalog, factor) {
  const findings = [];
  const rows = [];
  const en = catalog['en-US'];
  for (const [file, sites] of sitesByFile) {
    for (const site of sites) {
      // Plurals are stored suffixed (`key_one`/`key_other`) while the call site
      // names the stem, exactly as check-i18n.mjs resolves; audit the longest
      // category, which is the truncation worst case.
      let base = en.get(site.key);
      if (typeof base !== 'string') {
        const forms = ['_one', '_other'].map((s) => en.get(site.key + s)).filter((v) => typeof v === 'string');
        base = forms.sort((a, b) => countGraphemes(b) - countGraphemes(a))[0];
      }
      if (typeof base !== 'string') continue;
      const inflated = pseudoValue(base, factor);
      const row = {
        key: site.key,
        file,
        line: site.line,
        base: countGraphemes(base),
        inflated: countGraphemes(inflated),
        verdict: site.verdict,
        container: site.chain.length ? site.chain[site.chain.length - 1] : '-',
        policies: [...new Set(site.chain.flatMap((c) => [...(policies.get(c)?.policies ?? [])]))],
        info: [...new Set(site.chain.flatMap((c) => [...(policies.get(c)?.info ?? [])]))],
      };
      const nowrap = site.chain.some((c) => policies.get(c)?.nowrap);
      // Only in-flow JSX text can push a width-constrained layout at its call
      // site; the other verdicts are listed for the reviewer but silenced.
      if (site.verdict === 'attribute') {
        row.policies.push('attribute/library — not asserted');
      } else if (site.verdict === 'property') {
        row.policies.push('property — not asserted');
      } else if (site.verdict === 'value') {
        row.policies.push('JS value — not asserted');
      } else if (nowrap && row.policies.length === 0) {
        findings.push(
          `UNGUARDED_NOWRAP: ${site.key} — inflated ${row.base}→${row.inflated} graphemes; ` +
            `rendered at ${file}:${site.line} inside .${row.container} whose chain declares white-space:nowrap ` +
            `but no overflow policy (text-overflow / wrapping / min-width:0 / max-width / overflow clip); ` +
            `the ${factor.toFixed(2)}× label can push the layout`,
        );
        row.policies.push('none found');
      } else {
        row.policies.push(nowrap ? 'nowrap+policy' : 'wraps by default');
      }
      if (row.info.length > 0) row.policies.push(...row.info);
      rows.push(row);
    }
  }
  return { findings, rows };
}

/* ------------------------------------------------------------- self-test */

const SELF_DIR = path.join(repoRoot, '.tmp', 'pseudolocale-selftest');

/**
 * Each case names the drift it injects; `expect` null pins the negative direction
 * (a gate that fires on everything is switched off by the next unrelated edit).
 */
const SELF_CASES = [
  {
    name: 'nowrap chain with no policy fires',
    css: '.ag-app { display: flex; }\n.ag-strip { white-space: nowrap; }',
    tsx: 'export const A = () => (\n  <div className="ag-app"><span className="ag-strip">{t(\'commit.show\')}</span></div>\n);',
    expectToken: 'UNGUARDED_NOWRAP',
    expectKey: 'commit.show',
  },
  {
    name: 'nowrap with max-width is guarded',
    css: '.ag-strip { white-space: nowrap; max-width: 260px; }',
    tsx: 'export const A = () => <span className="ag-strip">{t(\'commit.show\')}</span>;',
    expectToken: null,
  },
  {
    name: 'inherited nowrap guarded by ancestor overflow hidden',
    css: '.ag-strip { white-space: nowrap; overflow: hidden; }\n.ag-item { color: red; }',
    tsx: 'export const A = () => (\n  <div className="ag-strip"><span className="ag-item">{t(\'commit.show\')}</span></div>\n);',
    expectToken: null,
  },
  {
    name: 'no nowrap anywhere means the text wraps and is safe',
    css: '.ag-item { color: red; }',
    tsx: 'export const A = () => <span className="ag-item">{t(\'commit.show\')}</span>;',
    expectToken: null,
  },
  {
    name: 'attribute copy in nowrap chrome is not in-flow and cannot fire',
    css: '.ag-strip { white-space: nowrap; }',
    tsx: 'export const A = () => <button className="ag-strip" title={t(\'commit.show\')}>icon</button>;',
    expectToken: null,
  },
  {
    name: 'a later sibling with no container cannot erase an earlier finding',
    css: '.ag-strip { white-space: nowrap; }',
    tsx:
      'export const A = () => (\n  <div>\n    <div className="ag-strip"><span>{t(\'commit.show\')}</span></div>\n    <div className="ag-loose"><span>{t(\'commit.show\')}</span></div>\n  </div>\n);',
    expectToken: 'UNGUARDED_NOWRAP',
    expectKey: 'commit.show',
  },
  {
    name: 'copy built as a JS value has no static container and cannot fire',
    css: '.ag-strip { white-space: nowrap; }',
    tsx:
      'export const A = (hints: string[]) => {\n  hints.push(t(\'commit.show\'));\n  return <span className="ag-strip">fixed</span>;\n};',
    expectToken: null,
  },
  {
    name: 'confirm-dialog object property copy cannot fire',
    css: '.ag-strip { white-space: nowrap; }',
    tsx:
      'const cfg = {\n  title: t(\'commit.show\'),\n  okText: \'OK\',\n};\nexport const A = () => <span className="ag-strip">{cfg.title}</span>;',
    expectToken: null,
  },
  {
    name: 'ternary arm rendered as JSX children stays in flow and fires',
    css: '.ag-strip { white-space: nowrap; }',
    tsx: 'export const A = ({ on }: { on: boolean }) => <span className="ag-strip">{on ? \'yes\' : t(\'commit.show\')}</span>;',
    expectToken: 'UNGUARDED_NOWRAP',
    expectKey: 'commit.show',
  },
  {
    name: 'wrapping flex row guards a nowrap chip',
    css: '.ag-row { display: flex; flex-wrap: wrap; }\n.ag-chip { white-space: nowrap; }',
    tsx: 'export const A = () => <div className="ag-row"><span className="ag-chip">{t(\'commit.show\')}</span></div>;',
    expectToken: null,
  },
  {
    name: 'markup quoted inside a comment contributes no frames',
    css: '.ag-strip { white-space: nowrap; }\n.ag-item { color: red; }',
    tsx: '/** legacy: <div className="ag-strip"> wrapped this */\nexport const A = () => <div className="ag-item">{t(\'commit.show\')}</div>;',
    expectToken: null,
  },
  {
    name: 'a comment between tags keeps the finding on the real container',
    css: '.ag-strip { white-space: nowrap; }',
    tsx:
      '// hit>0 && hit<keys.length guards the match\nexport const A = () => (\n  <div className="ag-app"><span className="ag-strip">{t(\'commit.show\')}</span></div>\n);',
    expectToken: 'UNGUARDED_NOWRAP',
    expectKey: 'commit.show',
    expectIncludes: ['.ag-strip'],
  },
  {
    name: 'TS generics are not tags and keep the chain clean',
    css: '.ag-strip { white-space: nowrap; }',
    tsx:
      'const rows: Array<string> = [];\nexport const A = () => {\n  const [v] = useState<Row[]>([]);\n  return <div className="ag-strip">{t(\'commit.show\')}</div>;\n};',
    expectToken: 'UNGUARDED_NOWRAP',
    expectKey: 'commit.show',
    expectIncludes: ['.ag-strip'],
  },
];

function runSelfTest() {
  const problems = [];
  fs.rmSync(SELF_DIR, { recursive: true, force: true });
  fs.mkdirSync(SELF_DIR, { recursive: true });
  try {
    /* The budget is a measurement, so the self-test asserts the instrument: a
       different clause text must move the factor, and a missing clause must throw. */
    if (parseInflationPercent('布局允许 30% 文案膨胀') !== 30) problems.push('the 30% clause did not parse to 30');
    if (parseInflationPercent('布局允许 45.5% 文案膨胀') !== 45.5) problems.push('the budget is hard-coded instead of parsed');
    let threw = false;
    try {
      parseInflationPercent('布局允许文案膨胀');
    } catch (error) {
      threw = error.message.includes('BUDGET_UNREADABLE');
    }
    if (!threw) problems.push('a DESIGN without the clause ran on a guessed budget');

    const factor = 1 + parseInflationPercent(fs.readFileSync(designPath, 'utf8')) / 100;
    const invariant = (value, why) => {
      const out = pseudoValue(value, factor);
      if (countGraphemes(out) < Math.ceil(countGraphemes(value) * factor) + 1) {
        problems.push(`INFLATION_SHORTFALL: ${why}: "${value}" -> "${out}"`);
      }
      return out;
    };
    const latin = invariant('Push rejected because remote diverged', 'latin');
    if (!latin.startsWith('Push rejected')) problems.push('the inflate must extend the value, not rewrite its head');
    const cjk = invariant('远程已更新，请先拉取', 'cjk');
    if (!/文$/.test(cjk) || !/^远程/.test(cjk)) problems.push(`CJK value was not padded with CJK filler at the text end: ${cjk}`);
    const ph = invariant('Delete {{count}} stashes?', 'placeholder');
    if (!ph.includes('{{count}}')) problems.push('INFLATION_SHORTFALL: {{count}} was mangled: ' + ph);
    const html = pseudoValue('{{- raw}} and <b>bold</b> tail', factor);
    if (!html.includes('{{- raw}}') || !html.includes('<b>') || !html.includes('</b>')) problems.push('a formatted placeholder or tag was mangled: ' + html);
    const fmt = pseudoValue('as of {{ts, datetime}}', factor);
    if (!fmt.includes('{{ts, datetime}}')) problems.push('a formatted interpolation was mangled: ' + fmt);
    const ws = pseudoValue('  spaced label  ', factor);
    if (!ws.startsWith('  ') || !ws.endsWith('  ')) problems.push('layout whitespace at the edges was moved: ' + JSON.stringify(ws));
    const zw = pseudoValue('\u200Bzero width', factor);
    if (zw.startsWith('\u200B') === false) problems.push('a leading zero-width character was moved');
    if (pseudoValue('same text', factor) !== pseudoValue('same text', factor)) problems.push('the transform is not deterministic');
    if (pseudoValue('', factor) !== '') problems.push('the empty value was not left empty');

    /* Cross-file half: fixture catalogues are invented (a shipped key that a fixture
       CSS fails would mean this repo already ships a defect, and the self-test must
       prove the detector's mechanism, not re-litigate the catalogue). */
    const catalog = { 'en-US': new Map([['commit.show', 'a very long chrome label indeed']]), 'zh-CN': new Map() };
    for (const [index, test] of SELF_CASES.entries()) {
      const stem = path.join(SELF_DIR, `${index}-${test.name.replace(/[^a-z0-9]+/gi, '-')}`);
      fs.writeFileSync(`${stem}.css`, test.css, 'utf8');
      fs.writeFileSync(`${stem}.tsx`, test.tsx, 'utf8');
      const policies = classOverflowPolicies([`${stem}.css`]);
      const sites = new Map([[`${stem}.tsx`, renderSites(fs.readFileSync(`${stem}.tsx`, 'utf8'))]]);
      const { findings } = analyzeSites(sites, policies, catalog, factor);
      const joined = findings.join('\n');
      if (test.expectToken === null) {
        if (findings.length > 0) problems.push(`self-test FAIL (${test.name}): expected silence, got ${joined}`);
      } else {
        if (!joined.includes(test.expectToken)) problems.push(`self-test FAIL (${test.name}): expected ${test.expectToken}, got ${joined || 'silence'}`);
        if (test.expectKey && !joined.includes(test.expectKey)) problems.push(`self-test FAIL (${test.name}): finding does not name ${test.expectKey}`);
        for (const needle of test.expectIncludes ?? []) {
          if (!joined.includes(needle)) problems.push(`self-test FAIL (${test.name}): finding does not name container ${needle}`);
        }
      }
    }
  } finally {
    fs.rmSync(SELF_DIR, { recursive: true, force: true });
  }
  if (problems.length > 0) {
    console.error(`pseudolocale self-test failed:\n  ${problems.join('\n  ')}`);
    process.exit(1);
  }
  console.log(`pseudolocale self-test: ${SELF_CASES.length} drift fixtures and the transform invariants behaved as expected`);
}

/* ------------------------------------------------------------------ main */

function collect(dir, match, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === 'node_modules' || entry.name === 'dist') continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) collect(full, match, out);
    else if (match(entry.name, full)) out.push(full);
  }
  return out;
}

function main() {
  const percent = parseInflationPercent(fs.readFileSync(designPath, 'utf8'));
  const factor = 1 + percent / 100;
  const catalog = loadCatalog();

  // Transform invariant over the whole catalogue: every non-blank leaf must reach
  // the budget. A shortfall means this file's own transform regressed.
  let keys = 0;
  for (const locale of Object.keys(catalog)) {
    for (const [key, value] of catalog[locale]) {
      if (typeof value !== 'string') continue;
      keys += 1;
      if (value.trim() === '') continue;
      if (countGraphemes(pseudoValue(value, factor)) < Math.ceil(countGraphemes(value) * factor) + 1) {
        console.error(`INFLATION_SHORTFALL: ${locale} ${key} cannot reach the ${percent}% budget`);
        process.exit(1);
      }
    }
  }

  const cssFiles = collect(path.join(uiRoot, 'src'), (name) => name.endsWith('.css'));
  const tsxFiles = collect(
    path.join(uiRoot, 'src'),
    (name, full) => name.endsWith('.tsx') && !full.includes(`${path.sep}__tests__${path.sep}`),
  );
  const policies = classOverflowPolicies(cssFiles);
  const sitesByFile = new Map();
  for (const file of tsxFiles) {
    const sites = renderSites(fs.readFileSync(file, 'utf8'));
    if (sites.length > 0) sitesByFile.set(path.relative(uiRoot, file).split(path.sep).join('/'), sites);
  }
  const { findings, rows } = analyzeSites(sitesByFile, policies, catalog, factor);

  // Review table (DESIGN 4.9 asks for one-screen visibility, not just a verdict):
  // the longest IN-FLOW labels grouped per namespace, each with its container's
  // declared overflow policy. 24 rows is a terminal screen, not a tuned threshold.
  const flow = rows.filter((r) => r.verdict === 'text');
  flow.sort((a, b) => b.inflated - a.inflated);
  const perNamespace = new Map();
  for (const row of flow) {
    const ns = row.key.split('.')[0];
    if (!perNamespace.has(ns)) perNamespace.set(ns, []);
    if (perNamespace.get(ns).length < 3) perNamespace.get(ns).push(row);
  }
  const table = [...perNamespace.values()].flat().sort((a, b) => b.inflated - a.inflated).slice(0, 24);
  console.log(`pseudo-locale (budget ${percent}% from DESIGN.md 4.9, factor ×${factor.toFixed(2)}; lengths in graphemes):`);
  console.log('  namespace.key                          base→pseudo  container                  overflow policy');
  for (const row of table) {
    console.log(
      `  ${(row.key + ' ').padEnd(40)} ${String(row.base + '→' + row.inflated).padEnd(12)} ${(row.container + ' ').padEnd(26)} ${row.policies.join(' + ')}`,
    );
  }
  if (flow.length > table.length) console.log(`  … ${flow.length - table.length} further rendered labels in the same audit trail (raise the row cap here if the top rows are all clean)`);

  if (findings.length > 0) {
    for (const finding of findings) console.error(finding);
    console.error(`pseudolocale: ${findings.length} rendered label(s) sit in nowrap chrome with no overflow policy at ${percent}% budget.`);
    process.exit(1);
  }
  console.log(
    `pseudolocale: ${keys} catalogue values pass the ${percent}% inflation; ${flow.length} rendered chrome labels checked, none unguarded.`,
  );
}

if (process.argv.includes('--self-test')) {
  runSelfTest();
} else if (process.argv[1] && import.meta.url === pathToFileURL(fs.realpathSync(process.argv[1])).href) {
  main();
}
