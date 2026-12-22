/**
 * Style-value gate (DESIGN.md 3.2 「视觉令牌单一来源」).
 *
 * `check-styles.mjs` proves an applied class has a rule. This proves the rule's
 * *values* come from `theme/tokens.css`, which is the half the class check cannot
 * see: `.ag-row { padding: 6px }` passes a class gate perfectly while contributing
 * to the defect the 2026-12-14 audit measured — 201 literal font sizes against 28
 * token reads, so 设置 ▸ 外观 ▸ 字体 resized about a fifth of the interface, and a
 * spacing change that had to be made in eleven places was made in ten.
 *
 * Why a gate and not a fix list, same reasoning as the class gate: the audit closed
 * those sites and the next pane adds new ones. A one-off audit is worth one screen.
 *
 * What it checks, in properties the token system claims to own — margin/padding/gap
 * (the spacing scale), border-radius (the radius scale) and font-size (the text
 * ramp): a declaration whose value contains a bare `<n>px` must either
 *  - read a `var(--ag-*)` token, or
 *  - appear in BASELINE below with a reason.
 *
 * What it deliberately does NOT check, each because the check would then lie:
 *  - `0`. Zero is not a taste value and `--ag-space-0` would be a token that cannot
 *    change, which is the shape of the dead-token defect, not a cure for it.
 *  - Percentages, `em`, `rem`, `vh`/`vw`, `calc()` results and `var()` values. Only
 *    the literal-px *legs* inside a compound value are inspected, so
 *    `padding: var(--ag-space-2) 28px` is still reported for its 28px.
 *  - `width`/`height`/`min-height` and the rest of the dimension properties. These
 *    are per-surface geometry (a 22px monogram, a 240px column), not rhythm, and
 *    most already have a named token where naming was honest. Pulling them in would
 *    demand ~200 new entries whose only shared property is being numbers.
 *  - AntD's own theme file (`theme/antdTheme.ts`). AntD's tokens are *numbers*, not
 *    CSS values, so `borderRadius: 8` there cannot read `var(--ag-radius)`; that
 *    pairing is instead pinned by `__tests__/antd-shades.test.ts`, which asserts the
 *    JS seed and the CSS token hold the same px. A gate that demanded a token here
 *    would be answered by a `as any` cast and would then guard nothing.
 *
 * A baseline entry that goes unused is reported as stale, so the list shrinks as
 * surfaces are converted instead of accreting as an excuse archive.
 *
 * Run: npm run check-values
 *      npm run check-values -- --self-test   (proves the gate detects injected drift)
 */
import { mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const uiRoot = dirname(dirname(fileURLToPath(import.meta.url)));
const repoRoot = join(uiRoot, '..');
const posix = (p) => p.split(sep).join('/');
const rel = (p) => posix(relative(repoRoot, p));
/**
 * Baseline keys are rooted at `ui/`, not at the repository root: the gate's own
 * location must not be part of a key, or moving the UI into a subdirectory would
 * invalidate every exception at once — and a broken key reads as *stale*, which
 * invites someone to delete a reason that is still doing work.
 */
const keyPath = (p) => posix(relative(uiRoot, p));

/**
 * Properties whose value the token system owns. `margin`/`padding` cover both the
 * shorthand and the logical longhands actually used in this stylesheet set.
 */
const CHECKED_PROPS = new Set([
  'margin', 'margin-top', 'margin-bottom', 'margin-left', 'margin-right', 'margin-inline', 'margin-block',
  'padding', 'padding-top', 'padding-bottom', 'padding-left', 'padding-right', 'padding-inline', 'padding-block',
  'gap', 'row-gap', 'column-gap',
  'border-radius',
  'font-size',
]);

/**
 * Inline-style keys in TSX and the CSS property each maps to, so one rule set covers
 * both languages.
 */
const STYLE_KEY_TO_PROP = {
  margin: 'margin', marginTop: 'margin-top', marginBottom: 'margin-bottom', marginLeft: 'margin-left',
  marginRight: 'margin-right', marginInline: 'margin-inline', marginBlock: 'margin-block',
  padding: 'padding', paddingTop: 'padding-top', paddingBottom: 'padding-bottom', paddingLeft: 'padding-left',
  paddingRight: 'padding-right', paddingInline: 'margin-inline', paddingBlock: 'margin-block',
  gap: 'gap', rowGap: 'row-gap', columnGap: 'column-gap',
  borderRadius: 'border-radius', fontSize: 'font-size',
};

/**
 * Files never scanned for literals, each with the reason.
 *  - `theme/antdTheme.ts` — see the header: AntD takes numbers, and the pairing to
 *    CSS is pinned by a test rather than by this gate.
 */
const SKIP_FILES = new Set(['src/theme/antdTheme.ts']);

/**
 * Sanctioned literals: `"file|selector-or-component|property"` -> why.
 *
 * The key is deliberately coarse (file + rule + property, not file + line) so the
 * entry survives an unrelated edit two lines above. A bare `6px` in a rule not
 * listed here fails the build, which is the point: the exception has to name the
 * rule it excuses, so it cannot quietly cover the next one too.
 */
export const BASELINE = new Map([
  // ---- 6px: deliberately off the 4px rhythm; the scale's own note in tokens.css
  // ---- explains the shape, and each of these three shares no job with the others.
  ['src/styles/app.css|.ag-workspace|padding', 'IDEA-sized workspace inset: the 6px seam is now the drag hitzone, not a visual gap (DESIGN.md D187 fuses the seam to the panels in dark, so an invisible seam has no width to argue over; light still reads it as a gutter). Its padding-top leg takes --ag-space-1-2, so the top gap still follows density.'],
  ['src/styles/app.css|.ag-console-output pre|margin', 'separates a command line from its own output block — tighter than the 8px between entries so the pair reads as one record.'],
  ['src/styles/app.css|.ag-3p-cat|padding', 'category header of the three-way pane: roomy above, 1px below so the label hugs the rows it titles. Documented as the one undocumented 6px in the scale note.'],
  ['src/styles/app.css|.ag-3p-detail|margin', 'same three-way pane, outer card offset; paired with the header above and not part of the shared scale.'],

  // ---- one-off geometry that is a *size*, not rhythm
  ['src/styles/app.css|.ag-icon-badge|padding', 'horizontal pad inside a fixed 12px-tall counter whose height/line-height are --ag-badge-h; 3px is what fits a two-digit count without widening the pill past the icon it rides.'],
  ['src/styles/app.css|.ag-open-error-card|padding', 'generous inset for the 520px error card, matched to .ag-welcome-card so the two welcome-screen surfaces read as one family.'],
  ['src/styles/app.css|.ag-welcome-card|padding', 'see .ag-open-error-card: the two cards state the same inset independently and must stay equal.'],
  ['src/styles/app.css|.ag-empty-icon|font-size', 'a decorative glyph sized as an object (28px), not as text; on the text ramp it would grow with 设置 ▸ 字体 and outrun the copy under it.'],
  ['src/styles/app.css|.ag-welcome-card h1|font-size', 'display type at 22px. --ag-font-size-xl is seed+2 and exists for inline emphasis; a headline that follows 字体 up to 22px+ breaks the card it sits in.'],
  ['src/styles/app.css|.ag-settings-caps|gap', 'row gap of 2px inside a grid whose column gap is --ag-space-3: the capability lines belong to one tile, and a 4px row gap reads as a gap between tiles.'],
]);

/** Files scanned. CSS under src/, plus TSX/TS that can carry an inline style. */
function collect(dir, out = []) {
  for (const entry of readdirSync(dir)) {
    if (entry === 'node_modules' || entry === 'dist' || entry === '.tmp') continue;
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) collect(full, out);
    else if (/\.(css|tsx|ts)$/.test(entry) && !full.includes('__tests__')) out.push(full);
  }
  return out;
}

/** Comments blanked with spaces, so line numbers survive and prose cannot pass as a value. */
function blankComments(text) {
  return text
    .replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, ' '))
    .replace(/(^|[\s;{])\/\/[^\n]*/g, (m, lead) => lead + ' ');
}

/**
 * The px legs of a value — the parts a reader would call a hardcoded number.
 *
 * `0` is the only exemption, and it is the only one that can be stated without a
 * loophole. A token for zero could never change its value, so demanding one there
 * manufactures the dead-token defect this gate exists to prevent.
 *
 * Values wrapped in `calc()` are *not* waved through, which is the tempting rule and
 * the wrong one: an exemption keyed on syntax is defeated by writing `calc(6px)`
 * around any number someone would rather not explain, and the gate would spend its
 * authority guarding nothing. So `border-radius: calc(var(--ag-space-1) - 1px)` is
 * reported, and it belongs in BASELINE — that derivation really is deliberate (its
 * own rule comment says so), and the baseline is where a deliberate decision is
 * written down rather than hidden in a parser rule.
 */
function barePxLegs(value) {
  const legs = [];
  for (const m of value.matchAll(/(-?\d+(?:\.\d+)?)px\b/g)) {
    if (m[1] !== '0') legs.push(`${m[1]}px`);
  }
  // A bare number in an inline style (`marginBottom: 6`) is px by React's style-object
  // convention, so it is a literal too. Only when the whole value is one number, which
  // keeps `flex: 2` and `zIndex: 3` out of the check.
  const trimmed = value.trim();
  if (/^\d+(?:\.\d+)?$/.test(trimmed) && trimmed !== '0') legs.push(`${trimmed}px`);
  return legs;
}

/** Every checked declaration in one CSS file, as {selector, prop, value, line}. */
function cssDeclarations(text) {
  const found = [];
  for (const match of text.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selector = match[1].trim().replace(/\s+/g, ' ');
    // @media/@supports wrappers carry the inner rules' braces; a keyframe percent is
    // not a selector either. Both are skipped as a *rule*, never as a declaration.
    if (selector.startsWith('@') || /^\d|^from$|^to$/i.test(selector)) continue;
    const line = text.slice(0, match.index).split('\n').length;
    for (const d of match[2].matchAll(/(?:^|;)\s*([a-z-]+)\s*:\s*([^;]+)/g)) {
      const prop = d[1].trim();
      if (!CHECKED_PROPS.has(prop)) continue;
      found.push({ selector, prop, value: d[2].trim(), line });
    }
  }
  return found;
}

/**
 * Every checked inline-style declaration in one TS/TSX file, as {selector, prop, value, line}.
 *
 * Only the inside of a `style={{…}}` (or `style={ident}` whose literal is found on the
 * same line) is scanned, deliberately not "any object literal". The difference matters
 * and was measured: `api/types.ts` declares `defaultSettings()` — a plain data object
 * mirroring the Rust `Settings::default` across the IPC boundary — whose `fontSize: 13`
 * is a *serialized number*, exactly like an AntD theme seed. Treating it as a style
 * literal would report a value that no stylesheet can read, and the only way to silence
 * that report is to route a settings default through a CSS variable, which is worse
 * than the finding.
 */
function inlineDeclarations(text) {
  const found = [];
  const lines = text.split('\n');
  for (const region of styleRegions(text, lines)) {
    for (let i = region.from; i <= region.to && i < lines.length; i += 1) {
      const line = lines[i];
      for (const [key, prop] of Object.entries(STYLE_KEY_TO_PROP)) {
        // `padding: '4px 8px'` / `marginBottom: 6` / `gap: 'var(--ag-space-2)'`.
        const re = new RegExp(`\\b${key}\\s*:\\s*(?:'([^']*)'|"([^"]*)"|\`([^\`]*)\`|([0-9]+(?:\\.[0-9]+)?))`, 'g');
        for (const m of line.matchAll(re)) {
          found.push({
            selector: nearestClass(lines, i),
            prop,
            value: m[1] ?? m[2] ?? m[3] ?? m[4],
            line: i + 1,
          });
        }
      }
    }
  }
  return found;
}

/**
 * Line ranges (0-based, inclusive) covered by a JSX `style={…}` attribute value.
 *
 * The brace depth is counted from the `{` after `style=` so a nested object
 * (`style={{ display: 'flex', gap: … }}`) and a conditional
 * (`style={wide ? { gap: 6 } : undefined}`) are both covered, while an object literal
 * that merely *looks* like a style — a store default, an AntD component token — is not.
 */
function styleRegions(text, lines) {
  const regions = [];
  // Line start offsets, so a match offset maps back to a line number.
  const starts = [0];
  for (let i = 0; i < text.length; i += 1) if (text[i] === '\n') starts.push(i + 1);
  const lineOf = (offset) => {
    let lo = 0;
    let hi = starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid] <= offset) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  };
  for (const match of text.matchAll(/\bstyle\s*=\s*\{/g)) {
    const open = match.index + match[0].length - 1;
    let depth = 0;
    let end = text.length - 1;
    for (let i = open; i < text.length; i += 1) {
      if (text[i] === '{') depth += 1;
      else if (text[i] === '}') {
        depth -= 1;
        if (depth === 0) {
          end = i;
          break;
        }
      }
    }
    regions.push({ from: lineOf(open), to: lineOf(end) });
  }
  return regions;
}

/** Best-effort `className` for the element carrying an inline style, else `<inline>`. */
function nearestClass(lines, index) {
  for (let i = index; i >= Math.max(0, index - 8); i -= 1) {
    const m = lines[i].match(/className\s*=\s*["'`{]?([a-z][a-z0-9 -]*)/);
    if (m) return `.${m[1].trim().split(/\s+/)[0]}`;
  }
  return '<inline>';
}

/**
 * The check. Returns one problem per unbaselined literal, plus one per baseline
 * entry that no longer matches anything (stale) or carries no reason.
 */
export function findUnbaselinedValues(files, baseline = BASELINE) {
  const problems = [];
  const seen = new Set();

  for (const file of files) {
    const shown = rel(file);
    if (SKIP_FILES.has(keyPath(file))) continue;
    const text = blankComments(readFileSync(file, 'utf8'));
    const decls = shown.endsWith('.css') ? cssDeclarations(text) : inlineDeclarations(text);

    for (const { selector, prop, value, line } of decls) {
      const legs = barePxLegs(value);
      if (legs.length === 0) continue;
      // A rule counts as its own exception scope: `file|selector|property`. Coarse
      // enough to survive an unrelated edit above it, specific enough that an entry
      // cannot excuse the rule next to it.
      const key = `${keyPath(file)}|${selector}|${prop}`;
      seen.add(key);
      if (baseline.has(key)) continue;
      problems.push(`${shown}:${line}  ${selector} { ${prop}: ${value} }  -> ${legs.join(', ')} with no token (key ${key})`);
    }
  }

  for (const [key, reason] of baseline) {
    if (!reason || !reason.trim()) problems.push(`baseline entry ${key} carries no reason`);
    else if (!seen.has(key)) problems.push(`baseline entry ${key} is stale: no such literal declaration remains`);
  }
  return { problems: [...new Set(problems)], checked: seen.size };
}

/** Fixtures that inject drift: the gate must fail on each, and stay silent on the rest. */
const SELF_CASES = [
  {
    name: 'a bare px padding is reported',
    css: '.ag-row { padding: 6px; }',
    tsx: '',
    expect: /\.ag-row.*padding/,
  },
  {
    name: 'a token value passes',
    css: '.ag-row { padding: var(--ag-space-2); }',
    tsx: '',
    expect: null,
  },
  {
    name: 'zero is not a literal',
    css: '.ag-row { margin: 0; padding: 0 var(--ag-space-2); }',
    tsx: '',
    expect: null,
  },
  {
    name: 'a compound value reports only its px leg',
    css: '.ag-card { padding: var(--ag-space-2) 28px; }',
    tsx: '',
    expect: /28px/,
  },
  {
    name: 'a comment mentioning a px value is not a declaration',
    css: '/* padding: 6px was here */\n.ag-row { padding: var(--ag-space-1); }',
    tsx: '',
    expect: null,
  },
  {
    name: 'a JSX inline style number is reported',
    css: '',
    tsx: '<div style={{ marginBottom: 6 }} />',
    expect: /margin-bottom/,
  },
  {
    name: 'a JSX inline style reading a token passes',
    css: '',
    tsx: '<div style={{ marginBottom: \'var(--ag-space-2)\' }} />',
    expect: null,
  },
  {
    name: 'a baselined rule passes',
    css: '.ag-workspace { padding: 6px; }',
    tsx: '',
    expect: null,
    baseline: { '@FILE@|.ag-workspace|padding': 'documented workspace inset' },
  },
  {
    name: 'a sibling rule the baseline does not name still fails',
    css: '.ag-workspace { padding: 6px; }\n.ag-other { padding: 6px; }',
    tsx: '',
    expect: /ag-other/,
    baseline: { '@FILE@|.ag-workspace|padding': 'documented workspace inset' },
  },
  {
    name: 'a baseline entry with no reason is rejected',
    css: '.ag-workspace { padding: 6px; }',
    tsx: '',
    expect: /carries no reason/,
    baseline: { '@FILE@|.ag-workspace|padding': '   ' },
  },
  {
    name: 'a baseline entry that matches nothing is stale',
    css: '.ag-row { padding: var(--ag-space-2); }',
    tsx: '',
    expect: /stale/,
    baseline: { '@FILE@|.ag-gone|padding': 'nothing declares this any more' },
  },
  {
    name: 'properties outside the token system are not checked',
    css: '.ag-row { width: 37px; min-height: 21px; z-index: 4; line-height: 24px; }',
    tsx: '',
    expect: null,
  },
  {
    name: 'a font-size literal is reported',
    css: '.ag-x { font-size: 12px; }',
    tsx: '',
    expect: /font-size/,
  },
  {
    name: 'a radius literal is reported',
    css: '.ag-x { border-radius: 4px; }',
    tsx: '',
    expect: /border-radius/,
  },
  {
    name: 'a media query wrapper is not treated as a selector',
    css: '@media (max-width: 900px) { .ag-row { padding: 6px; } }',
    tsx: '',
    expect: /\.ag-row/,
  },
  {
    name: 'a px leg inside calc() is still reported, so calc() is no loophole',
    css: '.ag-x { border-radius: calc(var(--ag-scrollbar-w) / 2); padding: calc(var(--ag-space-1) + 6px); }',
    tsx: '',
    expect: /6px/,
  },
  {
    name: 'a plain object literal is not an inline style',
    css: '',
    tsx: 'export function defaults() {\n  return { fontSize: 13, density: \'compact\' };\n}',
    expect: null,
  },
  {
    name: 'the same number inside style={{}} is an inline style',
    css: '',
    tsx: 'const n = <div className="ag-row" style={{ fontSize: 13 }} />;',
    expect: /font-size/,
  },
];

function runSelfTest() {
  const dir = join(uiRoot, '.tmp-values-selftest');
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  let failures = 0;
  try {
    for (const [index, test] of SELF_CASES.entries()) {
      const stem = join(dir, `${index}-${test.name.replace(/[^a-z0-9]+/gi, '-')}`);
      writeFileSync(`${stem}.css`, test.css, 'utf8');
      writeFileSync(`${stem}.tsx`, test.tsx, 'utf8');
      const baseline = new Map();
      // `@FILE@` stands for the fixture's own key path. Spelling the key out literally
      // would bake this tool's location into the fixtures: they would then pass by
      // never matching anything, which is how the first version of this file "proved"
      // baselining worked while every entry read as stale.
      const cssKey = keyPath(`${stem}.css`);
      for (const [key, reason] of Object.entries(test.baseline ?? {})) {
        baseline.set(key.replace('@FILE@', cssKey), reason);
      }
      const result = findUnbaselinedValues([`${stem}.css`, `${stem}.tsx`], baseline);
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
  const files = collect(join(uiRoot, 'src'));
  const { problems, checked } = findUnbaselinedValues(files);
  if (problems.length) {
    for (const problem of problems) console.error(`values: ${problem}`);
    console.error(
      `values: ${problems.length} literal px value(s) in the properties the token system owns. ` +
        'Read a --ag-* token, or add the rule to BASELINE in this file with a reason.',
    );
    process.exit(1);
  }
  console.log(`values: every literal px in the checked properties is baselined (${checked} sites tracked).`);
}
