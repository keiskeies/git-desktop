#!/usr/bin/env node
/**
 * Count gate for the numeric evidence inside `DESIGN.md`.
 *
 * `check-coordinates.mjs` guards whether a line-number pointer still sits on the symbol it
 * names; this guards its other half — the sentences that cite *counts* as proof of work done:
 * `RepositoryOverridesPanel.tsx`（560 行）, `update.rs`（1984 行、13 条单测）, 「`RepoCommand`
 * … 对盘 142 个」. The doc records this class rotting twice, both found by hand (§10: variant
 * 112→142; `update.rs` 1926→1984). The numbers were true the day they were written; the gate
 * keeps them true.
 *
 * Measurement bases — each one had to reproduce the doc's own written numbers before this
 * gate trusted itself, and each reproduces exactly:
 *
 *   N 行      physical lines = count of '\n' bytes, i.e. `wc -l` semantics, which the doc
 *             itself uses as its tool of record (DESIGN.md 10「先 `wc -l`」). Unified on '\n'
 *             so CRLF and LF files count identically. Verified against DESIGN.md 2.9.8 and
 *             2.11.4 when this gate was written (560/349/908/928/150 still verbatim;
 *             `src-tauri/src/update.rs` has since grown and the doc follows the disk, not the
 *             other way round — that pair is what this gate is for).
 *   N 条单测  Rust: occurrences of the `#[test]` attribute. Verified: 13/15/22 reproduce
 *             DESIGN.md 2.11.4 verbatim; `#[tokio::test]`/`#[rstest]` occurrences measured at zero
 *             in core/ and src-tauri/, so they would change nothing if added blind.
 *             TS: `test(` / `it(` invocations at statement position — the project's UI tests
 *             are `node:test` (`import test from 'node:test'`), measured zero `describe(`/`it(`
 *             in the ui test directories. Verified: `settingsScope.test.ts` = 17 reproduces
 *             DESIGN.md 2.9.8「17 条」.
 *   N 个变体  the doc's own declared basis (DESIGN.md 2.11.4「口径：`command_tags.rs` 三张表各自
 *             穷尽的臂数，机械可核」): arms of the three exhaustive `match command` tables
 *             (`command_tag`/`command_repo_id`/`command_lane`), counted as lines at match-body
 *             depth that begin `RepoCommand::`. Verified: 142/142/142 — three equal tables,
 *             which is the doc's stated invariant; unequal tables are reported as their own
 *             code because then no single variant count exists to check.
 *
 * Tolerance: zero, everywhere, deliberately. All three bases are deterministic disk functions —
 * there is no legitimate noise (no timing, no environment, no parser fuzz) for a tolerance to
 * absorb, and the doc's claims are exact integers, not "约". A ±N window here would only
 * delay the finding the doc itself proves is real. Fix the doc; do not relax this gate.
 *
 * Short-path resolution (never by guess): a cited path is matched against a tree walk (same
 * SKIP_DIRS as check-coordinates). A path with '/' must suffix-match; a bare leaf must be
 * UNIQUE under the walk (core/, ui/, src-tauri/ included) or it is AMBIGUOUS_FILE — except
 * one mechanical tie-break: if another claim on the same line already names, fully qualified,
 * one of the leaf's candidates, the bare leaf means the remaining candidate (DESIGN.md 2.11.4
 * writes `update.rs` right next to `domain/update.rs`; the qualified one occupies core, so the
 * bare one is src-tauri). Still ambiguous → reported, never guessed, with each candidate's
 * measurement printed so the fixer can decide.
 *
 * `共 N 条单测` (「`update.rs` 与 `domain/appupdate.rs` 共 33 条单测」) binds to the sum of the
 * two files the 与 pairs. Dated variant snapshots（「2026-12-09 审计时 112 个」）are records of
 * a named day — only the newest dated figure on the line (or an undated「对盘 N 个」) is the
 * current claim; the same "dated record ≠ contract" policy §10/§11 enforce, applied inline.
 *
 * Codes:
 *   COUNT_DRIFT         measured ≠ claimed. Point the number at the disk, not the disk at it.
 *   AMBIGUOUS_FILE      the leaf name has >1 candidate; resolution refused by design.
 *   MISSING_FILE        no tree file ends with the cited path.
 *   UNPARSEABLE_CLAIM   a count whose basis this file type does not have (「.json（N 条单测」).
 *   INCONSISTENT_TABLES command_tags.rs tables disagree; the variant count is undefined.
 *
 * Usage:
 *   node scripts/check-metrics.mjs              # normative body only, exit 1 on findings
 *   node scripts/check-metrics.mjs --counts     # findings per code, exit 0
 *   node scripts/check-metrics.mjs --history    # also list §10/§11 counts, still exit 0
 *   node scripts/check-metrics.mjs --self-test  # fixtures must all fire / not-fire
 *
 * Offline, no dependencies: `node:` builtins only.
 */
import { readFileSync, readdirSync } from 'node:fs';
import { join, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SKIP_DIRS = new Set(['node_modules', 'target', '.tmp', 'dist', 'build', '.git']);
// Same extension universe as check-coordinates' CODE_EXT; .md is excluded on purpose — this
// gate measures code, and DESIGN.md measuring itself is not a disk fact about behavior.
const FILE_BODY = /^[\w./-]+\.(?:rs|tsx|ts|mjs|json|css)$/;
const SPAN = /`([^`\n]+)`/g;

/**
 * Gap that still lets a number be *this file's* claim: 「`x.tsx`（560 行」, 「`x.rs` 908 行」,
 * 「（UI 侧 effective 镜像，349 行」. Excluding digits, backticks, closing brackets and sentence
 * terminators from the class means a gap can never swallow a coordinate, jump to the next code
 * span, or cross a sentence end; the cap only has to beat the longest binding gap measured on
 * a normative line (「（UI 侧 effective 镜像，349 行」 = 12 chars at DESIGN.md 2.9.8, doubled for
 * headroom) and nothing else can bind past it anyway.
 */
const GAP = /^[^）)】\]`；;。！!？?0-9]{0,32}$/;
const CONT = /^[、，,/\s]{1,3}/;
// 「A 与 B 共 N」 — the longest joint gap measured on a normative line is 「 与 」 (3), doubled.
const JOINT = /^[与、，,\s]{0,6}$/;
// 行/条单测/条/个变体 are unambiguous; 测 needs a tail guard so 「1 测得」/「20 测试」 stay prose.
const NUM = /^(\d+)\s*(条单测|个变体|行|条|测(?![量试评校测验]))/;
// Variant snapshots as the doc spells them: 「2026-12-12 对盘 142 个」/「2026-12-09 审计时 112 个」.
const VARIANT_SNAP = /(?:(\d{4}-\d{2}-\d{2})\s*)?(?:对盘|审计时)\s*(\d+)\s*个(?![\d])/g;
const VARIANT_PLAIN = /(\d+)\s*个变体/g;
const HISTORY = /^## 1[01]\./;
const SECTION = /^## /;

const byLeaf = new Map();
(function walk(dir) {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (!SKIP_DIRS.has(entry.name)) walk(full);
    } else if (FILE_BODY.test(entry.name)) {
      const list = byLeaf.get(entry.name) ?? [];
      list.push(resolve(full).slice(ROOT.length + 1).replaceAll('\\', '/'));
      byLeaf.set(entry.name, list);
    }
  }
})(ROOT);

const sources = new Map();
function linesOf(rel) {
  if (!sources.has(rel)) sources.set(rel, readFileSync(join(ROOT, rel), 'utf8').split('\n'));
  return sources.get(rel);
}

/**
 * The three measures, keyed by what the claim unit asked for. Returns null when the file type
 * has no such basis (caller reports UNPARSEABLE_CLAIM) — refusing to measure is honest;
 * measuring the wrong thing is how a gate earns false greens.
 */
function measure(rel, kind) {
  const src = linesOf(rel).join('\n');
  if (kind === 'LINES') return linesOf(rel).length - 1;
  if (kind === 'VARIANTS') return rel.endsWith('command_tags.rs') ? variantArms(rel) : null;
  if (kind === 'TESTS') {
    if (rel.endsWith('.rs')) return (src.match(/#\[test\]/g) ?? []).length;
    if (/\.test\.tsx?$/.test(rel)) return (src.match(/^[ \t]*(?:test|it)(?:\.\w+)*\(/gm) ?? []).length;
    return null;
  }
  return null;
}

const VARIANT_FNS = ['pub fn command_tag', 'pub fn command_repo_id', 'pub fn command_lane'];
/**
 * Doc-declared basis (DESIGN.md 2.11.4): each of the three tables is exhaustive with no wildcard,
 * so arms-per-table is the variant count. An arm is a body line beginning `RepoCommand::` (the
 * match arms sit one block inside the fn, at the nested match's depth; a doc comment never
 * matches because `///` precedes the token) — this lands on 142/142/142 exactly as the doc
 * records it. Unequal tables return null: with no single answer the claim cannot be judged,
 * and INCONSISTENT_TABLES says why.
 */
function variantArms(rel) {
  const lines = linesOf(rel);
  const perTable = [];
  for (const head of VARIANT_FNS) {
    const start = lines.findIndex((l) => l.trimStart().startsWith(head));
    if (start < 0) return null;
    let depth = 0;
    let body = false;
    let arms = 0;
    for (let i = start; i < lines.length; i += 1) {
      if (body && /^\s*RepoCommand::/.test(lines[i])) arms += 1;
      for (const ch of lines[i]) {
        if (ch === '{') {
          depth += 1;
          body = true;
        } else if (ch === '}') {
          depth -= 1;
          if (body && depth === 0) {
            perTable.push(arms);
            i = lines.length;
            break;
          }
        }
      }
    }
  }
  if (perTable.length !== 3) return null;
  return perTable.every((n) => n === perTable[0]) ? perTable[0] : null;
}

/** Candidates for a cited path: suffix match if qualified, leaf set if bare. */
function candidates(rel) {
  if (rel.includes('/')) {
    return (byLeaf.get(rel.split('/').pop()) ?? []).filter((p) => p.endsWith(rel));
  }
  return [...(byLeaf.get(rel) ?? [])];
}

/**
 * Does a cited path plausibly have the TESTS basis? A bare 「N 条」 must not bind to
 * `types.ts` or a config file (「81 条 conflict 单测」 measures a suite named elsewhere; the
 * binding that produced it here would be invented), so the gate only answers 「条」/「测」 for
 * paths whose kind actually carries #[test] or node:test bodies.
 */
function candHasTestBasis(rel) {
  const pool = candidates(rel);
  return (pool.length ? pool : [rel]).some((p) => /\.rs$|\.test\.tsx?$/.test(p));
}

const KIND_LABEL = { LINES: '行', TESTS: '条单测', VARIANTS: '个变体' };

/**
 * File spans plus their count claims on one doc line. Claim chaining: 「（1984 行、13 条单测」
 * binds both numbers to the span before the bracket; 「908 行 / 15 测」 chains through 「 / 」;
 * a 「）+ `other.rs`」 or 「；」 ends the run. 「共 N」 back-binds to the 与-paired file, and a
 * bare leaf is resolved only after qualified claims have occupied their candidates.
 */
function auditLine(row) {
  const spans = [];
  for (const m of row.matchAll(SPAN)) {
    if (FILE_BODY.test(m[1])) spans.push({ body: m[1], start: m.index, end: m.index + m[0].length });
  }
  const findings = [];
  const claims = [];
  for (const span of spans) {
    let pos = span.end;
    let gap = '';
    let first = true;
    for (;;) {
      const rest = row.slice(pos);
      const unit = NUM.exec(rest);
      if (unit) {
        const kind = /行/.test(unit[2]) ? 'LINES' : unit[2] === '个变体' ? 'VARIANTS' : 'TESTS';
        // A bare 「N 条」/「N 测」 binds only to a file the TESTS basis can measure; otherwise it
        // is prose (「保留最近 1000 条」「81 条 conflict 单测」 measures a suite elsewhere).
        // The compound 「N 条单测」 names the basis itself, so it binds anywhere — unmeasurable
        // files then answer UNPARSEABLE_CLAIM rather than being silently excused.
        const basisless = kind === 'TESTS' && unit[2] !== '条单测' && !(candHasTestBasis(span.body));
        if (!basisless) {
          const joint = first && gap.includes('共');
          let withFile = null;
          if (joint) {
            for (const prev of spans) {
              if (prev.end > span.start) continue;
              if (JOINT.test(row.slice(prev.end, span.start))) withFile = prev.body;
            }
          }
          claims.push({ file: span.body, kind, claimed: Number(unit[1]), withFile, first });
          pos += unit[0].length;
          first = false;
          const tail = row.slice(pos);
          const cont = CONT.exec(tail);
          const next = cont ? NUM.exec(tail.slice(cont[0].length)) : null;
          if (!cont || !next) break;
          pos += cont[0].length;
          continue;
        }
      }
      const step = /^[\s\S]/.exec(rest);
      if (!step || !GAP.test(gap + step[0]) || spans.some((s) => s.start === pos || (s.start > pos && s.start < pos + 1))) {
        break;
      }
      gap += step[0];
      pos += step[0].length;
    }
  }

  // Variant snapshots live in their own doc-declared shape: dated 对盘/审计时 figures and
  // plain 「N 个变体」, bound to command_tags.rs (the doc names it as the basis; without that
  // span on the line the figure has no mechanical denominator and is left alone).
  const tags = spans.find((s) => s.body.endsWith('command_tags.rs'));
  if (tags) {
    const snaps = [...row.matchAll(VARIANT_SNAP)];
    const dated = snaps.filter((m) => m[1]);
    const keep = dated.length ? [dated.reduce((a, b) => (a[1] > b[1] ? a : b))] : snaps;
    for (const m of keep) claims.push({ file: tags.body, kind: 'VARIANTS', claimed: Number(m[2]), withFile: null, first: true });
    for (const m of row.matchAll(VARIANT_PLAIN)) claims.push({ file: tags.body, kind: 'VARIANTS', claimed: Number(m[1]), withFile: null, first: true });
  }
  if (!claims.length) return findings;

  // Pass 1: qualified claims own their unique resolution; pass 2: bare leaves lose occupied
  // candidates (the same-line qualified sibling) before the uniqueness test.
  const qualified = claims.filter((c) => c.file.includes('/'));
  for (const c of [...claims].filter((c) => !c.file.includes('/'))) qualified.push(c);
  const occupied = new Set();
  const resolved = new Map();
  for (const c of qualified) {
    if (resolved.has(c.file)) continue;
    const found = candidates(c.file).filter((p) => !occupied.has(p));
    const pool = found.length ? found : candidates(c.file);
    if (pool.length === 1) {
      occupied.add(pool[0]);
      resolved.set(c.file, pool[0]);
    }
  }

  for (const c of claims) {
    const kind = c.kind;
    const label = `${c.file}（${c.claimed} ${KIND_LABEL[kind]}）`;
    const checkOne = (fileRel, claimed) => {
      const pool = candidates(fileRel);
      if (!pool.length) {
        findings.push(['MISSING_FILE', label, fileRel]);
        return;
      }
      let chosen = resolved.get(fileRel);
      if (!chosen && pool.length > 1) {
        const detail = pool.map((p) => `${p}=${measure(p, kind) ?? '?'}`).join(' 或 ');
        findings.push(['AMBIGUOUS_FILE', label, `候选 ${detail}`]);
        return;
      }
      chosen = chosen ?? pool[0];
      const got = measure(chosen, kind);
      // A variant figure needs the three tables to agree before any number exists to compare.
      if (got === null && kind === 'VARIANTS') {
        findings.push(['INCONSISTENT_TABLES', label, `${chosen}: 三张穷尽表臂数不一致或结构变了`]);
        return;
      }
      if (got === null) {
        findings.push(['UNPARSEABLE_CLAIM', label, `${chosen} 没有「${KIND_LABEL[kind]}」这种口径`]);
        return;
      }
      if (got !== claimed) findings.push(['COUNT_DRIFT', label, `盘上 ${got}（${chosen}）`]);
    };
    if (c.withFile) {
      // 共 N: the claim is the SUM of both sides; an unresolvable side is that side's finding,
      // never a fabricated zero.
      const resolveOne = (f) => {
        const pool = candidates(f);
        if (!pool.length) return { miss: f };
        if (pool.length === 1) return { path: pool[0] };
        const r = resolved.get(f);
        return r ? { path: r } : { ambig: pool.map((p) => `${p}=${measure(p, kind) ?? '?'}`).join(' 或 ') };
      };
      const a = resolveOne(c.file);
      const b = resolveOne(c.withFile);
      if (a.miss || b.miss) {
        findings.push(['MISSING_FILE', label, a.miss ?? b.miss]);
      } else if (a.ambig || b.ambig) {
        findings.push(['AMBIGUOUS_FILE', label, `候选 ${a.ambig ?? b.ambig}`]);
      } else {
        const ma = measure(a.path, kind);
        const mb = measure(b.path, kind);
        if (ma === null || mb === null) {
          findings.push(['UNPARSEABLE_CLAIM', label, `${ma === null ? a.path : b.path} 没有「${KIND_LABEL[kind]}」这种口径`]);
        } else if (ma + mb !== c.claimed) {
          findings.push(['COUNT_DRIFT', label, `盘上 ${ma} + ${mb} = ${ma + mb}（${a.path} + ${b.path}）`]);
        }
      }
    } else {
      checkOne(c.file, c.claimed);
    }
  }
  return findings;
}

const design = readFileSync(join(ROOT, 'DESIGN.md'), 'utf8').split('\n');
const live = [];
const history = [];
let inHistory = false;
design.forEach((row, index) => {
  // §12 follows §11, so the flag must clear on every section heading — same rule check-coordinates
  // states for the same document.
  if (SECTION.test(row)) inHistory = HISTORY.test(row);
  const found = auditLine(row);
  (inHistory ? history : live).push(...found.map((f) => ({ line: index + 1, code: f[0], label: f[1], detail: f[2] })));
});

const byCode = (list) => {
  const out = {};
  for (const f of list) out[f.code] = (out[f.code] ?? 0) + 1;
  return out;
};

if (process.argv.includes('--counts')) {
  console.log(`normative findings ${live.length}`, JSON.stringify(byCode(live)));
  console.log(`record findings ${history.length}`, JSON.stringify(byCode(history)));
  process.exit(0);
}

if (process.argv.includes('--self-test')) {
  // Real files everywhere. The must-fire set is disk-derived so a fire cannot be lost to code
  // drift between runs; the must-not-fire set is disk-derived for the same reason, which is a
  // deliberate change from the literals this file shipped with. Reason, measured: two of those
  // literals were `update.rs`（1984 行 — a snapshot of a file that was then 1984 lines. The file
  // grew to 2003, DESIGN.md was corrected, the main gate stayed green, and the self-test went
  // red. A self-test that fails because an unrelated source file gained a line is not a guard,
  // it is a second place the same number has to be edited, which is the exact defect this gate
  // exists to remove from the doc.
  //
  // What that gives up, and where it went: a literal also proved the *basis* (that `measure`
  // still returns the number the doc records). It does not need to — the main gate is that
  // proof, permanently and without rot: it compares the doc's own numbers against `measure` on
  // every normative line, so a basis regression fires ~20 findings there. The fixtures here
  // guard the classifier: path resolution, claim chaining, joint 共, dated-snapshot recency, and
  // the prose cases that must stay silent. Those stay meaningful with derived numbers because
  // both halves of every pair still ship.
  const bad = (rel, kind) => (measure(rel, kind) ?? 0) + 1;
  const exact = (rel, kind) => measure(rel, kind);
  const fixtures = [
    ['COUNT_DRIFT', '`src-tauri/src/update.rs`（99999 行'],
    ['COUNT_DRIFT', `\`src-tauri/src/update.rs\`（${bad('src-tauri/src/update.rs', 'LINES')} 行、${bad('src-tauri/src/update.rs', 'TESTS')} 条单测`],
    ['COUNT_DRIFT', '`components/diff/BaselineDialog.tsx`（99999 行'],
    ['MISSING_FILE', '`no/such/thing.rs`（12 行'],
    ['AMBIGUOUS_FILE', '`update.rs`（99999 行'],
    ['COUNT_DRIFT', '`src-tauri/src/update.rs` 与 `core/src/domain/appupdate.rs` 共 '
      + `${exact('src-tauri/src/update.rs', 'TESTS') + exact('core/src/domain/appupdate.rs', 'TESTS') + 1} 条单测`],
    ['COUNT_DRIFT', `\`settingsScope.test.ts\` ${bad('ui/src/lib/__tests__/settingsScope.test.ts', 'TESTS')} 条`],
    ['COUNT_DRIFT', '`core/src/api/command_tags.rs` 2099-01-01 对盘 999 个'],
    ['UNPARSEABLE_CLAIM', '`LICENSE`（10 条单测'],
  ];
  // A real first-party .json with a unique leaf for the UNPARSEABLE twin (leaf chosen from the
  // walk so the fixture cannot rot when a directory moves; the basis verdict is what is tested).
  const jsonLeaf = [...byLeaf.entries()].find(([leaf, ps]) => leaf.endsWith('.json') && ps.length === 1);
  if (jsonLeaf) fixtures[8] = ['UNPARSEABLE_CLAIM', `\`${jsonLeaf[0]}\`（10 条单测`];
  const wellFormed = [
    // Every number below comes from `measure`, not from the doc: these rows exist to prove the
    // classifier parses a real multi-claim line and stays silent, and only the `twin` check
    // below can show that a silent verdict came from measuring correctly rather than from
    // measuring nothing. `twin` is null exactly where no number on the row is a file-bound
    // claim — there is no wrong number that would make a retention policy or a wire-name count
    // fire, so a twin for those rows would be an assertion the row can never satisfy.
    {
      row: `\`ui/src/components/settings/RepositoryOverridesPanel.tsx\`（${exact('ui/src/components/settings/RepositoryOverridesPanel.tsx', 'LINES')} 行）+ \`ui/src/lib/settingsScope.ts\`（UI 侧 effective 镜像，${exact('ui/src/lib/settingsScope.ts', 'LINES')} 行）`,
      twin: '`ui/src/components/settings/RepositoryOverridesPanel.tsx`（'
        + `${bad('ui/src/components/settings/RepositoryOverridesPanel.tsx', 'LINES')} 行）`,
    },
    {
      // The doc's densest claim: two chained numbers per side plus a bare-leaf sibling
      // tie-break, all on one line. The twin breaks only the first, which is what a real
      // drift looks like when one file grows.
      row: '`update.rs`（'
        + `${exact('src-tauri/src/update.rs', 'LINES')} 行、${exact('src-tauri/src/update.rs', 'TESTS')} 条单测；`
        + `另有域层 \`domain/update.rs\` ${exact('core/src/domain/update.rs', 'LINES')} 行 / ${exact('core/src/domain/update.rs', 'TESTS')} 测）`
        + `+ \`domain/appupdate.rs\`（${exact('core/src/domain/appupdate.rs', 'LINES')} 行、${exact('core/src/domain/appupdate.rs', 'TESTS')} 条单测）`,
      twin: '`update.rs`（'
        + `${bad('src-tauri/src/update.rs', 'LINES')} 行、${exact('src-tauri/src/update.rs', 'TESTS')} 条单测；`
        + `另有域层 \`domain/update.rs\` ${exact('core/src/domain/update.rs', 'LINES')} 行`,
    },
    {
      row: '`components/diff/BaselineDialog.tsx`（' + `${exact('ui/src/components/diff/BaselineDialog.tsx', 'LINES')} 行）`,
      twin: '`components/diff/BaselineDialog.tsx`（' + `${bad('ui/src/components/diff/BaselineDialog.tsx', 'LINES')} 行）`,
    },
    {
      row: '`settingsScope.test.ts` ' + `${exact('ui/src/lib/__tests__/settingsScope.test.ts', 'TESTS')} 条`,
      twin: '`settingsScope.test.ts` ' + `${bad('ui/src/lib/__tests__/settingsScope.test.ts', 'TESTS')} 条`,
    },
    {
      // Recency inside one line: the older dated figure is a record of a named day and stays
      // silent at any value, so the twin breaks the *newest* figure — the only one that is a
      // current claim.
      row: `\`command_tags.rs\` 三张表（2026-12-09 审计时 112 个，2026-12-12 对盘 ${exact('core/src/api/command_tags.rs', 'VARIANTS')} 个）`,
      twin: '`command_tags.rs` 三张表（2026-12-09 审计时 112 个，2026-12-12 对盘 '
        + `${bad('core/src/api/command_tags.rs', 'VARIANTS')} 个）`,
    },
    {
      // Sibling tie-break: the qualified leaf occupies core, so the bare `update.rs` is src-tauri.
      row: '`update.rs`（'
        + `${exact('src-tauri/src/update.rs', 'LINES')} 行；另有 \`domain/update.rs\` ${exact('core/src/domain/update.rs', 'LINES')} 行`,
      twin: '`update.rs`（'
        + `${bad('core/src/domain/update.rs', 'LINES')} 行；另有 \`domain/update.rs\` ${exact('core/src/domain/update.rs', 'LINES')} 行`,
    },
    // Measured non-claims: a retention policy and a wire-name count bound to nothing this gate measures.
    { row: '| 操作日志 | `state/oplog.jsonl` | 保留最近 1000 条 / 30 天 |', twin: null },
    { row: '`types.ts` 镜像全部落地，81 条 conflict 单测', twin: null },
  ];
  const failures = [];
  for (const [want, row] of fixtures) {
    const got = auditLine(row).map((f) => f[0]);
    if (!got.includes(want)) failures.push(`${want} did not fire on ${row} (got ${JSON.stringify(got)})`);
  }
  for (const { row, twin } of wellFormed) {
    const got = auditLine(row).map((f) => `${f[0]} ${f[1]}`);
    if (got.length) failures.push(`a well-formed claim fired: ${row} → ${got.join('; ')}`);
    // Anti-vacuity: the same shape with its current claim off by one has to fire. Without this,
    // a derived fixture also passes when `measure` returns null — 「null 行」 carries no digits,
    // so no claim is extracted and nothing is judged — and a green that cannot tell those two
    // states apart is not a self-test.
    if (twin !== null && auditLine(twin).length === 0) {
      failures.push(`a perturbed twin stayed silent, so the pair proves nothing: ${twin}`);
    }
  }
  if (failures.length) {
    for (const f of failures) console.log(`SELF-TEST FAIL ${f}`);
    process.exit(1);
  }
  console.log(`check-metrics self-test: ${fixtures.length + wellFormed.length} fixtures pass (+${wellFormed.filter((w) => w.twin !== null).length} twins)`);
  process.exit(0);
}

if (process.argv.includes('--history')) {
  for (const f of history) console.log(`DESIGN.md:${f.line} ${f.code} ${f.label} ${f.detail}`);
  console.log(`§10/§11 records: ${history.length} count findings left as written (dated records, not contracts)`);
}

for (const f of live) console.log(`DESIGN.md:${f.line} ${f.code} ${f.label} ${f.detail}`);
if (live.length) {
  console.log(`counts: ${live.length} normative count claim(s) no longer match what is on disk.`);
  console.log('Fix the number against the disk (or name the basis it now measures). Do not relax this gate to pass.');
  process.exit(1);
}
console.log(`counts: normative DESIGN.md claims match disk${history.length ? `; ${history.length} left as written in dated §10/§11 records` : ''}.`);
