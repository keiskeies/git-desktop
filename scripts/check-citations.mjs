#!/usr/bin/env node
/**
 * Citation gate for `DESIGN.md` references in source comments (joins the consistency
 * family DESIGN.md 4.10 already requires of a shipped build: check-bindings / check-i18n /
 * check-styles / licenses --check).
 *
 * Why this exists (measured, 2026-12-12): the doc grows every round, and a numeric
 * `DESIGN.md :NNN` anchor silently points at whatever line slid into its place. A
 * validator over core/src + ui/src + src-tauri/src found 287 numeric citations, and a
 * third of them carried 「…」 quotes that no longer resolved at (or anywhere near) the
 * cited line. Section numbers (`2.10.1`) and decision ids (`D88`) do not drift; line
 * numbers always can. The policy enforced here:
 *
 *   A citation is  DESIGN.md <section>  or  DESIGN.md <D-id>,  optionally followed by
 *   「…」 quotes that must appear verbatim inside the cited region.
 *
 * Codes, all exit 1:
 *   UNKNOWN_SECTION   `2.99` (and `2.99.1`, whose parent is missing too) names no heading.
 *   MIXED_FORM        `DESIGN.md :2.10` — colon and section number cannot co-occur.
 *   UNKNOWN_DECISION  `DESIGN.md D999` matches no `| D999 |` row.
 *   AMBIGUOUS_BARE    `DESIGN.md 42` — not a section, too short to be a line.
 *   LINE_ANCHOR       `DESIGN.md :387` / `DESIGN.md 1733` — retired spelling; the finding
 *                     prints the containing section as the migration target.
 *   DRIFTED_QUOTE     the 「…」 paired with a citation is not inside the cited region.
 *                     Ellipsis-joined fragments (`「A … B」`) each have to occur inside it.
 *   INLINE_ANCHOR     a bare or backticked `:387` / `:535-537` inside a comment block that
 *                     mentions DESIGN but does not bind the number to `DESIGN.md` — the
 *                     second spelling the migration retired (`DESIGN.md 2.11.4 \`:536\``,
 *                     `DESIGN :453`, `:388 「统计…」`). A gate that read only the first
 *                     spelling would report green while 112 retired anchors lived on. An
 *                     unbound `:NNN` in such a block is therefore read as a DESIGN
 *                     coordinate, unless a qualified `path/file.ext:NNN` sits closer to it
 *                     than any DESIGN mention — the `updater.rs:90 到 :87` range idiom, where
 *                     the bare number continues the previous file. That is what keeps
 *                     vendored-source and probe-log line numbers silent while `DESIGN :1037`
 *                     still fires in the very same comment block.
 *   PLACEHOLDER_REF   `DESIGN.md 4.x` — a placeholder somebody meant to resolve. It resolves
 *                     to the bare parent section, so no numeric rule can surface it, and a
 *                     reference that cannot be checked names nothing.
 *
 * A citation that ends a sentence (`DESIGN.md 4.7.`) is read as that section: the reference
 * stops before the period, so `DESIGN.md:218.` reports as a retired anchor instead of
 * vanishing — ten sentence-final citations were invisible before the matcher was corrected.
 * Quote pairing: only a 「…」 that immediately follows a citation (allowing at most a
 * short connective like `见`/`:`/whitespace between) is treated as that citation's spec
 * quote and region-checked. Quotes elsewhere in the block are the code's own product/UI
 * strings and are never mistaken for spec text. Containment is whitespace-insensitive
 * (spec sentences are quoted with their own line-wrapping), punctuation-sensitive.
 *
 * Usage:
 *   node scripts/check-citations.mjs                 # whole tree, exit 1 on any finding
 *   node scripts/check-citations.mjs <file>...       # only these files (same rules)
 *   node scripts/check-citations.mjs --self-test     # injected-drift fixtures must all fire
 *   node scripts/check-citations.mjs --counts        # finding counts per code, exit 0
 *
 * Offline, no dependencies: `node:` builtins only. Generated files are excluded
 * (ui/src/api/bindings.ts is stamped from the Rust docs and is checked through them).
 */
import { readFileSync, readdirSync } from 'node:fs';
import { join, dirname, resolve, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

const TREE_DIRS = ['core/src', 'ui/src', 'src-tauri/src', 'scripts'];
const EXTS = new Set(['.rs', '.ts', '.tsx', '.mjs', '.css']);
// Generated mirror: its citations are stamped by cargo from Rust docs, so it is checked
// through the Rust side, never separately (it would double-report every finding).
// This checker is exempt too, and for the opposite reason: its own header documents the
// forbidden spellings as examples, so scanning it would report its documentation.
const EXCLUDED = new Set(['bindings.ts', 'check-citations.mjs']);
const SKIP_DIRS = new Set(['node_modules', 'target', 'dist', '.git']);

const SECTION_RE = /^#{2,6} ([0-9]+(?:\.[0-9]+)*)[ .、]/;
const DECISION_RE = /^\| (D\d{2,3}) \|/;
// The trailing class must reject a *longer number*, not any dot: `DESIGN.md 4.7.` ends a
// sentence, and requiring "not a dot" made every sentence-final citation invisible — which
// hid `DESIGN.md:218.`, a retired anchor, from a gate built to catch retired anchors.
// `(?!\d)(?!\.\d)` still refuses to report `2.10` out of `2.10.1` (maximal munch wins) while
// letting the period that ends the sentence sit outside the reference.
const CITE_RE = /DESIGN\.md\s*(§|:{1,2})?\s*(D\d{2,3}|[0-9]+(?:\.[0-9]+)*)(?!\d)(?!\.\d)/g;
const QUOTE_RE = /[「『]([^」』]{4,160})[」』]/g;
// An unbound `:NNN` (optionally a `:NNN-NNN` span) inside a DESIGN-mentioning comment
// block. The lookbehind is what keeps other files' coordinates out of the finding set:
// `src/updater.rs:90`, `out3.log:28`, `127.0.0.1:8080` and `padding:12px` all have a word
// character, dot, slash, hash, hyphen or colon glued to the colon, so they are not
// coordinates at all. A bare `:536` has nothing to attach to, and in a block that talks
// about DESIGN.md there is exactly one document it can mean — so it is reported, and the
// fix is to cite the section or name the file the number belongs to.
//
// One exemption, measured rather than guessed: a block that already names a *qualified*
// `path/file.ext:NNN` coordinate can use the `file.rs:90 到 :87` range idiom, where the bare
// number continues the previous file. Both real cases of this (scripts/update-manifest.mjs
// quoting vendored `tauri-plugin-updater` source lines, core/src/domain/hooks.rs quoting a
// probe `.log`) put such a coordinate closer to the number than any DESIGN mention, so the
// nearest preceding binding decides: DESIGN nearer means a retired DESIGN anchor, a file
// nearer means that file's line range. This keeps `DESIGN :1037` firing in the very same
// comment block where `updater.rs:90` is silent.
const INLINE_ANCHOR_RE = /(?<![\w./\\#:-]):(\d{2,5})(?:-(\d{2,5}))?(?![\d.\w])/g;
const QUALIFIED_FILE_ANCHOR_RE = /[\w./\\-]+\.[A-Za-z]{1,5}:\d{1,5}/g;
// `DESIGN.md 4.x` is a placeholder somebody meant to resolve. It reads as a section
// citation, so the numeric rules above wave it through (the prefix family exists) while
// naming nothing — a reference that cannot be checked is not a reference.
const PLACEHOLDER_RE = /DESIGN\.md\s*[0-9]+(?:\.[0-9]+)*\.x\b/g;

/** Nearest preceding binding for an unbound `:NNN`: the DESIGN doc, or a named file. */
function bindsToFile(text, at) {
  const before = text.slice(0, at);
  let file = -1;
  QUALIFIED_FILE_ANCHOR_RE.lastIndex = 0;
  for (let m = QUALIFIED_FILE_ANCHOR_RE.exec(before); m !== null; m = QUALIFIED_FILE_ANCHOR_RE.exec(before)) {
    file = m.index;
  }
  return file > before.lastIndexOf('DESIGN');
}

function ellipsis(text) {
  const t = text.replace(/\s+/g, ' ');
  return t.length <= 44 ? t : `${t.slice(0, 43)}…`;
}

function commentBody(raw) {
  const s = raw.trim();
  for (const marker of ['///', '//!', '//', '*', '/*']) {
    if (s.startsWith(marker)) return s.slice(marker.length).trim();
  }
  return null;
}

function collectFiles(dir, out) {
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    if (SKIP_DIRS.has(ent.name)) continue;
    const p = join(dir, ent.name);
    if (ent.isDirectory()) collectFiles(p, out);
    else {
      const dot = ent.name.lastIndexOf('.');
      const ext = dot < 0 ? '' : ent.name.slice(dot);
      if (EXTS.has(ext) && !EXCLUDED.has(ent.name)) out.push(p);
    }
  }
  return out;
}

/** Parse DESIGN.md into the anchor sets and region resolvers the rules need. */
export function parseDesign(docLines) {
  const headings = [];
  for (let i = 0; i < docLines.length; i += 1) {
    const m = SECTION_RE.exec(docLines[i]);
    if (m) headings.push({ section: m[1], line: i + 1, depth: m[1].split('.').length });
  }
  const sections = new Set(headings.map((h) => h.section));
  const decisions = new Map();
  for (let i = 0; i < docLines.length; i += 1) {
    const m = DECISION_RE.exec(docLines[i]);
    if (m && !decisions.has(m[1])) decisions.set(m[1], i + 1);
  }

  function sectionOf(line) {
    let cur = null;
    for (const h of headings) {
      if (h.line <= line) cur = h;
      else break;
    }
    return cur === null ? null : cur.section;
  }

  /** Own span: this heading up to the next heading that is not its descendant. */
  function ownSpan(section) {
    let start = null;
    let depth = 0;
    for (const h of headings) {
      if (h.section === section) { start = h.line; depth = h.depth; break; }
    }
    if (start === null) return null;
    let end = docLines.length;
    for (const h of headings) {
      if (h.line <= start) continue;
      if (h.section.startsWith(`${section}.`)) continue;
      if (h.depth <= depth) { end = h.line - 1; break; }
    }
    return [start, end];
  }

  /**
   * Region a citation names. An exact section uses its own span; a bare-prefix citation
   * (`2.10` when the content actually sits in `2.10.1`…`2.10.4`) covers the whole prefix
   * family, because that is what the writer meant.
   */
  function regionFor(ref) {
    if (sections.has(ref)) return ownSpan(ref);
    const fam = headings.filter((h) => h.section.startsWith(`${ref}.`));
    if (fam.length === 0) return null;
    let end = 0;
    for (const h of fam) {
      const span = ownSpan(h.section);
      if (span && span[1] > end) end = span[1];
    }
    return [fam[0].line, end];
  }

  function decisionSpan(ref) {
    const start = decisions.get(ref);
    if (!start) return null;
    for (let i = start; i < docLines.length; i += 1) {
      if (DECISION_RE.test(docLines[i])) return [start, i];
    }
    return [start, docLines.length];
  }

  function contains(span, quote) {
    if (!span) return true; // region already reported as unknown; do not double-report
    const [a, b] = span;
    const region = docLines.slice(a - 1, b).join('').replace(/\s+/g, '');
    const parts = quote.split(/…|\.{3}/).map((p) => p.replace(/\s+/g, '')).filter((p) => p.length >= 2);
    if (parts.length === 0) return true;
    return parts.every((p) => region.includes(p));
  }

  /**
   * Is this 「…」 quoting the spec at all? A citation is often followed by the product's
   * own string (a toast label, a git error the code matches on), which is not something
   * DESIGN.md promises verbatim. A string that appears nowhere in the doc cannot have
   * drifted from it, so only doc-present quotes are region-checked.
   */
  const wholeDoc = docLines.join('').replace(/\s+/g, '');
  function quotesSpec(quote) {
    const parts = quote.split(/…|\.{3}/).map((p) => p.replace(/\s+/g, '')).filter((p) => p.length >= 2);
    return parts.length > 0 && parts.every((p) => wholeDoc.includes(p));
  }

  return { headings, sections, decisions, totalLines: docLines.length, sectionOf, regionFor, decisionSpan, contains, quotesSpec };
}

function validate(cite, allQuotes, doc) {
  const out = [];
  const ref = cite.ref;
  // Only quotes that actually come from DESIGN.md can drift out of their region.
  const quotes = allQuotes.filter((q) => doc.quotesSpec(q));

  if (/^D\d{2,3}$/.test(ref)) {
    if (!doc.decisions.has(ref)) out.push({ code: 'UNKNOWN_DECISION', cite: ref, detail: `no | ${ref} | row in DESIGN.md` });
    else {
      const span = doc.decisionSpan(ref);
      for (const q of quotes) {
        if (!doc.contains(span, q)) out.push({ code: 'DRIFTED_QUOTE', cite: ref, detail: `「${ellipsis(q)}」 is not inside the ${ref} row` });
      }
    }
    return out;
  }

  const dotted = ref.includes('.');
  if (dotted && cite.marker) {
    out.push({ code: 'MIXED_FORM', cite: `${cite.marker}${ref}`, detail: `a section number carries no colon; write \`DESIGN.md ${ref}\`` });
  }
  if (doc.sections.has(ref) || [...doc.sections].some((s) => s.startsWith(`${ref}.`))) {
    const span = doc.regionFor(ref);
    for (const q of quotes) {
      if (!doc.contains(span, q)) out.push({ code: 'DRIFTED_QUOTE', cite: ref, detail: `「${ellipsis(q)}」 is not inside section ${ref}` });
    }
    return out;
  }
  if (dotted) {
    out.push({ code: 'UNKNOWN_SECTION', cite: ref, detail: `no heading ${ref} (nor any ${ref}.x) in DESIGN.md` });
    return out;
  }

  // Bare integer. A short id naming a top-level section is a valid section citation.
  if (doc.sections.has(ref) && !cite.marker) {
    const span = doc.regionFor(ref);
    for (const q of quotes) {
      if (!doc.contains(span, q)) out.push({ code: 'DRIFTED_QUOTE', cite: ref, detail: `「${ellipsis(q)}」 is not inside section ${ref}` });
    }
    return out;
  }
  if (!cite.marker && ref.length <= 2) {
    out.push({ code: 'AMBIGUOUS_BARE', cite: ref, detail: 'names no section and is too short to be a line anchor; cite a section or D-id' });
    return out;
  }
  const n = Number(ref);
  const target = n >= 1 && n <= doc.totalLines ? doc.sectionOf(n) : null;
  out.push({
    code: 'LINE_ANCHOR',
    cite: `${cite.marker ?? ''}${ref}`,
    migration: target,
    detail: target
      ? `retired line anchor; rewrite as \`DESIGN.md ${target}\`${quotes.length ? ' and keep the 「…」 verbatim from that section' : ''}`
      : `line ${ref} is beyond the end of DESIGN.md (${doc.totalLines} lines)`,
  });
  return out;
}

/**
 * One file's findings. Each: { file, line, code, cite, detail, migration? }.
 * `line` is the first line of the comment block, which is where a reader lands.
 */
export function checkFileContent(filePath, source, doc, display) {
  const lines = source.split('\n');
  const findings = [];
  let i = 0;
  while (i < lines.length) {
    if (commentBody(lines[i]) === null) { i += 1; continue; }
    let j = i;
    while (j + 1 < lines.length && commentBody(lines[j + 1]) !== null) j += 1;
    const body = [];
    for (let k = i; k <= j; k += 1) body.push(commentBody(lines[k]));
    const text = body.join('').replaceAll('**', '');
    if (text.includes('DESIGN')) {
      const cites = [];
      CITE_RE.lastIndex = 0;
      for (let m = CITE_RE.exec(text); m !== null; m = CITE_RE.exec(text)) {
        cites.push({ index: m.index, end: m.index + m[0].length, marker: m[1], ref: m[2] });
      }
      if (cites.length > 0) {
        const quotes = [];
        QUOTE_RE.lastIndex = 0;
        for (let m = QUOTE_RE.exec(text); m !== null; m = QUOTE_RE.exec(text)) quotes.push({ index: m.index, text: m[1] });
        for (const cite of cites) {
          // A 「…」 is this citation's spec quote only when it directly follows the
          // citation (up to a short connective). Anything further away is the code's own
          // string, not something the doc promises verbatim.
          const mine = quotes
            .filter((q) => q.index >= cite.end && /^\s{0,6}$/.test(text.slice(cite.end, q.index)))
            .map((q) => q.text);
          for (const f of validate(cite, mine, doc)) findings.push({ file: display, line: i + 1, ...f });
        }
      }
      // `DESIGN.md 4.x`-style placeholders: they satisfy the numeric rules by resolving to
      // the bare parent section, so nothing else can surface them.
      PLACEHOLDER_RE.lastIndex = 0;
      for (let m = PLACEHOLDER_RE.exec(text); m !== null; m = PLACEHOLDER_RE.exec(text)) {
        findings.push({
          file: display,
          line: i + 1,
          code: 'PLACEHOLDER_REF',
          cite: m[0],
          detail: 'unresolved placeholder; name the section it stands for',
        });
      }
      // Retired second spelling: a `:NNN` nobody bound to a document. Report each distinct
      // anchor once per block — a block that names `:535`/`:536` twice in two sentences is
      // one stale coordinate pair, not four findings.
      const reported = new Set();
      INLINE_ANCHOR_RE.lastIndex = 0;
      for (let m = INLINE_ANCHOR_RE.exec(text); m !== null; m = INLINE_ANCHOR_RE.exec(text)) {
        const overlapped = cites.some((c) => m.index >= c.index && m.index < c.end);
        if (overlapped || reported.has(m[1]) || bindsToFile(text, m.index)) continue;
        reported.add(m[1]);
        const n = Number(m[1]);
        const target = n >= 1 && n <= doc.totalLines ? doc.sectionOf(n) : null;
        findings.push({
          file: display,
          line: i + 1,
          code: 'INLINE_ANCHOR',
          cite: m[0],
          migration: target,
          detail: target
            ? `unbound line anchor in a DESIGN comment; cite \`DESIGN.md ${target}\`${
                m[2] ? ' (the range ends on line ' + m[2] + ')' : ''
              }, or name the file the number belongs to`
            : `line ${m[1]} is beyond the end of DESIGN.md (${doc.totalLines} lines); name its file if it is not a DESIGN coordinate`,
        });
      }
    }
    i = j + 1;
  }
  return findings;
}

function fixtureDoc() {
  const docLines = [
    '# 标题',
    '',
    '## 2. 范围',
    '',
    '### 2.9 能力矩阵',
    '| 行 | 说明 |',
    '### 2.10 同步',
    '结论：先 stash 本地变更，再更新。',
    '#### 2.10.1 拉取',
    '拉取走系统 git。',
    '## 4. 交付',
    '### 4.10 发布',
    '单条消息上限 1MB，超出分块。',
    '## 11. 决策',
    '| D88 | 甲案 | 乙 | 丙 | 丁 |',
    '| D124 | 更新车道 | 乙 | 丙 | 丁 |',
  ];
  return parseDesign(docLines);
}

/**
 * The gate has to be able to fail, or it proves nothing (same rule the other checkers
 * follow with `--self-test`): every code is injected and must fire, and clean prose
 * citations must stay silent.
 */
function selfTest() {
  const doc = fixtureDoc();
  const cases = [
    ['UNKNOWN_SECTION', '/// DESIGN.md 2.99 说明'],
    ['UNKNOWN_SECTION', '/// DESIGN.md 9.1.1 说明'],
    ['MIXED_FORM', '/// DESIGN.md :2.10 「先 stash 本地变更，再更新」'],
    ['MIXED_FORM', '/// DESIGN.md §2.10 说明'],
    ['UNKNOWN_DECISION', '/// DESIGN.md D999 决策'],
    ['AMBIGUOUS_BARE', '/// DESIGN.md 42 说明'],
    ['LINE_ANCHOR', '/// DESIGN.md :8 「先 stash 本地变更，再更新」'],
    ['LINE_ANCHOR', '/// 见 DESIGN.md 427 附近'],
    ['AMBIGUOUS_BARE', '/// 见 DESIGN.md 8 行'],
    ['DRIFTED_QUOTE', '/// DESIGN.md 2.9 「拉取走系统 git」'],
    ['DRIFTED_QUOTE', '/// DESIGN.md D88 「拉取走系统 git」'],
    ['DRIFTED_QUOTE', '/// DESIGN.md 4.10 「拉取走系统 git」'],
    ['INLINE_ANCHOR', '/// DESIGN.md 2.10 `:12` 单条消息上限'],
    ['INLINE_ANCHOR', '/// DESIGN :12 makes it a state the panel expects'],
    ['INLINE_ANCHOR', '/// 范围也算：DESIGN.md 2.10 `:12-13`'],
    ['INLINE_ANCHOR', '/// DESIGN.md 2.10 之外还写了 :12 「先 stash 本地变更，再更新」。'],
    // Sentence-final citation: the trailing period must end the sentence, not hide the ref.
    ['LINE_ANCHOR', '/// 与 DESIGN.md:12 一致。'],
    ['PLACEHOLDER_REF', '/// 通知行见 DESIGN.md 4.x 的表格。'],
    ['PLACEHOLDER_REF', '/// 见 DESIGN.md 4.10.x 的说法。'],
  ];
  let pass = 0;
  for (const [want, src] of cases) {
    const got = checkFileContent('probe.rs', src, doc, 'probe.rs');
    if (got.some((f) => f.code === want)) pass += 1;
    else console.error(`self-test MISSING ${want}: ${src} -> ${JSON.stringify(got)}`);
  }
  const clean = [
    '/// DESIGN.md 2.10 「先 stash 本地变更，再更新」之后继续。',
    '/// 见 DESIGN.md D124 与 DESIGN.md 4.10 「单条消息上限 1MB，超出分块」。',
    '/// 前缀引用也算：DESIGN.md 2.10 「拉取走系统 git」。',
    '/// 无引用的纯文字：DESIGN 规格的能力矩阵。',
    "/// 引用后隔开一段：见 DESIGN.md 2.10，此处「完全不相干的代码字符串」不该被当作规格引用。",
    // Coordinates that belong to another file must stay silent: a vendored plugin's source
    // lines and a probe log's line are evidence about that file, not DESIGN.md anchors.
    '/// 与 DESIGN.md 4.10 一致，但上游 src/updater.rs:90 到 :87 的实现范围不同。',
    '/// 探测证据见 .tmp/probe-1212/out3.log:28，DESIGN.md 2.10 只给结论。',
    '/// 本机 DESIGN.md 规格评审 20:31 开始，样式按 padding:12px 走。',
    '/// 绑定地址 127.0.0.1:8484 与 DESIGN.md 4.10 的分块上限无关。',
    '/// 句末引用不报错：见 DESIGN.md 2.10。',
  ].join('\n');
  const cleanFindings = checkFileContent('probe.rs', clean, doc, 'probe.rs');
  if (cleanFindings.length === 0) pass += 1;
  else console.error(`self-test FALSE POSITIVE on clean text: ${JSON.stringify(cleanFindings)}`);
  const total = cases.length + 1;
  console.log(`self-test: ${pass}/${total} fixtures behave${pass === total ? '' : ' — FAILING'}`);
  process.exitCode = pass === total ? 0 : 1;
}

function main() {
  const args = process.argv.slice(2);
  if (args.includes('--self-test')) { selfTest(); return; }
  const docLines = readFileSync(join(ROOT, 'DESIGN.md'), 'utf8').split('\n');
  const doc = parseDesign(docLines);
  const explicit = args.filter((a) => !a.startsWith('--')).map((a) => resolve(ROOT, a));
  const files = explicit.length ? explicit : TREE_DIRS.flatMap((d) => collectFiles(join(ROOT, d), []));

  const findings = [];
  for (const f of files) {
    findings.push(...checkFileContent(f, readFileSync(f, 'utf8'), doc, relative(ROOT, f).replaceAll('\\', '/')));
  }
  const byCode = new Map();
  for (const f of findings) byCode.set(f.code, (byCode.get(f.code) ?? 0) + 1);
  if (!args.includes('--counts')) {
    for (const f of findings) console.log(`${f.file}:${f.line}  ${f.code}  ${f.cite}  ${f.detail}`);
  }
  const summary = [...byCode.entries()].sort().map(([c, n]) => `${c}=${n}`).join(' ');
  console.log(`${files.length} files scanned · ${findings.length} findings${byCode.size ? ` (${summary})` : ''}`);
  if (findings.length && !args.includes('--counts')) {
    console.log('policy: cite `DESIGN.md <section>` or `DESIGN.md <D-id>`; 「…」 must be verbatim inside that region.');
    process.exitCode = 1;
  }
}

if (process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url))) main();
