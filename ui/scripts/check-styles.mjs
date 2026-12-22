/**
 * Style-contract gate (DESIGN.md 4.10, 3.2 「视觉令牌单一来源」).
 *
 * `check-bindings.mjs` proves that a type crossing the IPC boundary is mirrored on
 * both sides. This gate proves the same thing one layer down: that every `ag-*`
 * class the UI *applies* is also a class some stylesheet *defines*.
 *
 * The failure this exists for is silent: an undefined class is not an error, a
 * warning, a failed type-check or a failed build. `<div className="ag-reflog-modal">`
 * with no matching rule renders with browser defaults, and because the markup is
 * correct the defect only surfaces on a screen somebody has to open by hand.
 * 2026-12-10 measured 61 of them (42 in the shipped LFS tab, 19 across eight
 * dialogs) — which is how this file was justified, not how it was meant to be run.
 *
 * Why a gate rather than a fix list: the same defect is created by every lane that
 * adds a pane, so a one-off audit is worth one screen and a gate is worth every
 * screen after it. It is deliberately read-only — it never rewrites a stylesheet,
 * because "which rule was intended" is a design question, not a parse result.
 *
 * Deliberate non-goals, each because the gate would then lie:
 *  - It does not judge whether a rule is *correct*, only whether one exists.
 *  - It does not require an `ag-*` **id** to have a rule. Ids are a different
 *    namespace, and this is handled by construction rather than by a deny-list:
 *    classes are only ever read from inside a `className`/`class` attribute or a
 *    `classList` call, so `id="ag-commit-options"` (an id clicked from two places
 *    via `getElementById`) is never even looked at.
 *  - It does not read Ant Design's own classes (`ant-*`) or bare state hooks
 *    (`is-*`), which are intentionally styled through their `ag-*` ancestor.
 *
 * Run: npm run check-styles
 *      npm run check-styles -- --self-test   (proves the gate detects injected drift)
 */
import { mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const uiRoot = dirname(dirname(fileURLToPath(import.meta.url)));
const repoRoot = join(uiRoot, '..');

const posix = (p) => p.split(sep).join('/');
const rel = (p) => posix(relative(repoRoot, p));
const readText = (abs) => readFileSync(abs, 'utf8');

/** Prefix shared by every first-party class in this UI (DESIGN.md 3.2). */
const CLASS_PREFIX = 'ag-';

/**
 * Classes applied on purpose and styled by nobody, with the reason for each. This
 * is the only sanctioned way to keep this gate green without writing a rule, and
 * every entry has to say why — an entry without a reason is the same bug with a
 * quietly passing test. An entry that later *gains* a rule is reported as stale, so
 * the baseline shrinks instead of accreting.
 */
const NO_RULE_BASELINE = new Map([]);

/** Collect files under `dir` matching `exts`, skipping build output. */
function collect(dir, exts, out = []) {
  for (const entry of readdirSync(dir)) {
    if (entry === 'node_modules' || entry === 'dist' || entry === '.git') continue;
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) collect(full, exts, out);
    else if (exts.some((ext) => entry.endsWith(ext))) out.push(full);
  }
  return out;
}

/** Block comments only — `//` is not a comment in CSS and `url(//host/x)` is real. */
function stripCssComments(text) {
  return text.replace(/\/\*[\s\S]*?\*\//g, '');
}

/**
 * Strip both comment forms so prose about a class never counts as applying it.
 *
 * `ChangeTree.tsx` is why: its comment says "`ag-change-partial` is a styling hook
 * we may ... add later" while the JSX two lines below applies it for real. Counting
 * the comment would report the same class with two different verdicts, which is how
 * a gate loses credibility.
 *
 * Line comments are only cut when `//` starts the line or follows whitespace, so the
 * `//` inside `https://` survives — otherwise every credential-masked remote URL
 * would truncate its own line and hide the classes on it.
 */
function stripComments(text) {
  return text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[\s;{])\/\/[^\n]*/g, '$1');
}

/** Byte offset -> 1-based line number, built once per file. */
function lineIndex(text) {
  const starts = [0];
  for (let i = 0; i < text.length; i += 1) if (text[i] === '\n') starts.push(i + 1);
  return (offset) => {
    let lo = 0;
    let hi = starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid] <= offset) lo = mid;
      else hi = mid - 1;
    }
    return lo + 1;
  };
}

/**
 * Read the value expression that follows `className=`.
 *
 * Returns the raw slice including its delimiters. A quoted value runs to its own
 * closing delimiter; a `{…}` value is balanced by counting, which is what makes the
 * template form `` className={`ag-x ${state}`} `` read whole — a `[^}]*` shortcut
 * stops at the `}` of `${state}` and silently reports `ag-x` as unused, i.e. the
 * gate passes for a reason that happens to be wrong.
 */
function readValue(text, start) {
  const open = text[start];
  if (open === undefined) return '';
  if (open === '"' || open === "'" || open === '`') {
    const end = text.indexOf(open, start + 1);
    return end < 0 ? text.slice(start) : text.slice(start, end + 1);
  }
  if (open !== '{') return '';
  let depth = 0;
  for (let i = start; i < text.length; i += 1) {
    if (text[i] === '{') depth += 1;
    else if (text[i] === '}') {
      depth -= 1;
      if (depth === 0) return text.slice(start, i + 1);
    }
  }
  return text.slice(start);
}

/**
 * Replace `${…}` with spaces, preserving every offset.
 *
 * This has to happen before the quote scan, not inside it: in
 * `` `ag-row${sel ? ' is-on' : ''}` `` the interpolation itself contains quotes, so a
 * quote-first scan ends the literal at the inner `'` and hands back the token
 * `ag-row${sel` — an impossible class name. 2026-12-10 produced exactly that from
 * `StashEntryDialog.tsx` and `WorktreePane.tsx`. Cutting interpolations first makes
 * the class survive intact and the state suffix simply disappear, which is the right
 * answer: `is-*` hooks are intentionally styled through their `ag-*` ancestor.
 *
 * Two brace levels are supported, enough for `${cond ? 'a' : 'b'}` and
 * `${map[x]}`; deeper nesting in a className is not a shape this codebase uses.
 */
function blankInterpolations(corpus) {
  return corpus.replace(/\$\{(?:[^{}]|\{[^{}]*\})*\}/g, (s) => ' '.repeat(s.length));
}

/** The class tokens carried by an attribute value, with their offsets. */
function tokensIn(rawCorpus) {
  const corpus = blankInterpolations(rawCorpus);
  const found = [];
  // Quoted/template literals: 'ag-x', `ag-x is-on`, the array form's items.
  const consumed = [];
  for (const lit of corpus.matchAll(/[`'"]([^`'"\n]*)[`'"]/g)) {
    const base = lit.index + corpus.indexOf(lit[1], lit.index);
    consumed.push([lit.index, lit.index + lit[0].length]);
    for (const token of lit[1].split(/[\s,]+/)) {
      // A token ending in `-` is a class *prefix* concatenated at runtime
      // (`ag-hunk-` after the interpolation is blanked). No rule can be required
      // for it, and reporting it would put an impossible class name in the output.
      if (token.startsWith(CLASS_PREFIX) && !token.endsWith('-')) found.push([token, base]);
    }
  }
  // A bare class token outside quotes (e.g. an identifier-position constant). It must
  // not run inside a literal that was already read: `` `ag-row ag-hunk-${i}` `` is one
  // class plus a runtime suffix, yet a second scan over the same bytes sees `ag-hunk`
  // as a standalone word and demands a rule for a name the code never emits.
  for (const word of corpus.matchAll(/\bag-[a-z0-9]+(?:-[a-z0-9]+)*\b/g)) {
    if (consumed.some(([from, to]) => word.index >= from && word.index < to)) continue;
    if (!found.some(([name, at]) => name === word[0] && Math.abs(at - word.index) < word[0].length + 2)) {
      found.push([word[0], word.index]);
    }
  }
  return found;
}

/**
 * Every class the UI actually applies, with one usage site each.
 *
 * Each omission below was demonstrated against the real tree before being fixed
 * here, which is why the patterns are explicit rather than "any string that looks
 * like a class":
 *   1. `className="a b"` — the JSX string attribute.
 *   2. `className={['a', cond ? 'b' : ''].filter(Boolean).join(' ')}` — the
 *      conditional array every diff surface uses; a string-attribute-only scan calls
 *      `ag-sbs` and `ag-unified` *unused* and passes.
 *   3. `` className={`ag-hunk ${i}`} `` — template literal.
 *   4. `classList.add/remove/toggle/contains('ag-x')` and `querySelector('.ag-x')` —
 *      JS-owned state. `ResizeHandle` puts `ag-resizing-col` on `<body>` during a
 *      drag; if that class has no rule the drag silently stops showing a resize
 *      cursor, which is exactly the invisible-but-real defect this gate targets.
 */
function appliedClasses(files) {
  const used = new Map();
  const note = (name, file, line) => {
    if (name.startsWith(CLASS_PREFIX) && !used.has(name)) used.set(name, `${rel(file)}:${line}`);
  };

  for (const file of files) {
    const text = stripComments(readText(file));
    const lineOf = lineIndex(text);

    for (const match of text.matchAll(/\bclass(?:Name)?\s*=\s*/g)) {
      const valueAt = match.index + match[0].length;
      const corpus = readValue(text, valueAt);
      for (const [token, offset] of tokensIn(corpus)) note(token, file, lineOf(valueAt + offset));
    }

    const js =
      /classList\s*\.\s*(?:add|remove|toggle|contains)\s*\(([^)]*)\)|querySelector(?:All)?\s*\(\s*[`'"]\.(ag-[^`'"\s.]*)[`'"]/g;
    for (const match of text.matchAll(js)) {
      if (match[1] !== undefined) {
        for (const [token, offset] of tokensIn(match[1])) note(token, file, lineOf(match.index + match[0].indexOf(match[1]) + offset));
      } else {
        note(match[2], file, lineOf(match.index + match[0].indexOf(match[2])));
      }
    }
  }
  return used;
}

/**
 * Every `.ag-*` selector token mentioned anywhere in the stylesheets.
 *
 * Selector text is taken whole, so `.ag-lfs-row.is-missing` defines `ag-lfs-row`
 * and a rule written as `.ag-lfs .ag-lfs-path` defines both tokens. The question
 * being answered is "does any rule mention this class", not "which element does it
 * match": an ancestor-only rule still styles the child, so demanding a second rule
 * for the parent would be busywork. `theme/tokens.css` counts as a definition site.
 */
function definedClasses(files) {
  const defined = new Map();
  for (const file of files) {
    const text = stripCssComments(readText(file));
    for (const match of text.matchAll(/\.(ag-[a-z0-9]+(?:-[a-z0-9]+)*)\b/g)) {
      if (!defined.has(match[1])) defined.set(match[1], rel(file));
    }
  }
  return defined;
}

/** The comparison itself, kept free of directory walking so the self-test can drive it. */
export function findUndefinedClasses(cssFiles, tsFiles, baseline = NO_RULE_BASELINE) {
  const defined = definedClasses(cssFiles);
  const applied = appliedClasses(tsFiles);
  const problems = [];

  for (const [name, site] of [...applied].sort((a, b) => a[0].localeCompare(b[0]))) {
    if (defined.has(name) || baseline.has(name)) continue;
    problems.push(`${name}: applied at ${site} but no stylesheet rule mentions it`);
  }
  for (const [name, reason] of baseline) {
    if (!reason || !reason.trim()) problems.push(`baseline entry ${name} carries no reason`);
    if (defined.has(name)) problems.push(`baseline entry ${name} is stale: a rule now defines it`);
  }
  return { problems, defined: defined.size, applied: applied.size };
}

/** Fixtures that inject drift: the gate must fail on each and stay silent on the rest. */
const SELF_CASES = [
  {
    name: 'a className with no rule anywhere is reported',
    css: '.ag-app { display: flex; }',
    ts: '<div className="ag-app ag-orphan-pane" />',
    expect: /ag-orphan-pane/,
  },
  {
    name: 'an ancestor rule counts as a definition',
    css: '.ag-sbs .ag-sbs-row { color: red; }',
    ts: '<div className="ag-sbs"><span className="ag-sbs-row" /></div>',
    expect: null,
  },
  {
    name: 'the multi-line conditional array form is scanned',
    css: '.ag-diff-view { flex: 1; }',
    ts: "className={[\n  'ag-diff-view',\n  'ag-unified',\n]\n  .filter(Boolean)\n  .join(' ')}",
    expect: /ag-unified/,
  },
  {
    name: 'a classList.add with no rule is reported',
    css: '.ag-body { margin: 0; }',
    ts: "document.body.classList.add('ag-resizing-col')",
    expect: /ag-resizing-col/,
  },
  {
    name: 'a querySelector class with no rule is reported',
    css: '.ag-mark { padding: 0; }',
    ts: 'const n = root.querySelector(".ag-marker");',
    expect: /ag-marker/,
  },
  {
    name: 'an element id is not treated as a class',
    css: '.ag-panel { padding: 4px; }',
    ts: 'const id = "ag-commit-options";\nconst el = document.getElementById("ag-commit-options");\nconst n = <div className="ag-panel" />;',
    expect: null,
  },
  {
    name: 'prose inside a comment does not count as a use',
    css: '.ag-tree { display: grid; }',
    ts: '/* `ag-tree-maybe` is a hook we may style later */\nconst n = <div className="ag-tree" />;',
    expect: null,
  },
  {
    name: 'a masked url is not read as a line comment',
    css: '.ag-row { display: flex; }',
    ts: "const u = 'https://user:token@host/ag-row/repo'; // keep\nconst n = <div className=\"ag-row\" />;",
    expect: null,
  },
  {
    name: 'a template literal class with interpolation is scanned whole',
    css: '.ag-row { margin: 0; }',
    ts: 'const n = <div className={`ag-row ag-hunk-${i}`} />;',
    expect: null,
  },
  {
    name: 'the stable half of a concatenated class is still required',
    css: '.ag-hunk-head { margin: 0; }',
    ts: 'const n = <div className={`ag-stashview-row${sel ? " is-on" : ""}`} />;',
    expect: /ag-stashview-row/,
  },
  {
    name: 'a class named in a css comment is not a definition',
    css: '/* .ag-doc-only is mentioned here */\n.ag-app { display: flex; }',
    ts: '<div className="ag-app ag-doc-only" />',
    expect: /ag-doc-only/,
  },
  {
    name: 'an entry in the baseline needs a reason',
    css: '.ag-app { display: flex; }',
    ts: '<div className="ag-app ag-hook-only" />',
    expect: /carries no reason/,
    baseline: { 'ag-hook-only': '   ' },
  },
  {
    name: 'a baseline entry that gained a rule is stale',
    css: '.ag-hook-only { outline: none; }',
    ts: '<div className="ag-hook-only" />',
    expect: /stale/,
    baseline: { 'ag-hook-only': 'behaviour hook, styled by ancestor' },
  },
  {
    name: 'a reasoned baseline entry silences a real orphan',
    css: '.ag-app { display: flex; }',
    ts: '<div className="ag-app ag-hook-only" />',
    expect: null,
    baseline: { 'ag-hook-only': 'sizing hook read by ResizeObserver, never styled' },
  },
];

function runSelfTest() {
  const dir = join(uiRoot, '.tmp-style-selftest');
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  let failures = 0;
  try {
    for (const [index, test] of SELF_CASES.entries()) {
      const stem = join(dir, `${index}-${test.name.replace(/[^a-z0-9]+/gi, '-')}`);
      writeFileSync(`${stem}.css`, test.css, 'utf8');
      writeFileSync(`${stem}.tsx`, test.ts, 'utf8');
      const baseline = new Map(NO_RULE_BASELINE);
      for (const [key, reason] of Object.entries(test.baseline ?? {})) baseline.set(key, reason);
      const result = findUndefinedClasses([`${stem}.css`], [`${stem}.tsx`], baseline);
      const joined = result.problems.join('\n');
      const ok = test.expect instanceof RegExp ? test.expect.test(joined) : result.problems.length === 0;
      if (!ok) {
        failures += 1;
        console.error(`self-test FAIL: ${test.name} -> ${joined || 'no problems reported'}`);
      }
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  if (failures) {
    console.error(`self-test: ${failures}/${SELF_CASES.length} drift fixtures failed`);
    process.exit(1);
  }
  console.log(`self-test: all ${SELF_CASES.length} drift fixtures behaved as expected`);
}

if (process.argv.includes('--self-test')) {
  runSelfTest();
} else {
  const cssFiles = collect(join(uiRoot, 'src'), ['.css']);
  const tsFiles = collect(join(uiRoot, 'src'), ['.ts', '.tsx']);
  const { problems, defined, applied } = findUndefinedClasses(cssFiles, tsFiles);
  if (problems.length) {
    for (const problem of problems) console.error(`styles: ${problem}`);
    console.error(`styles: ${problems.length} of ${applied} applied classes have no rule (${defined} defined).`);
    process.exit(1);
  }
  console.log(`styles: all ${applied} applied classes are defined by a stylesheet rule (${defined} defined).`);
}
