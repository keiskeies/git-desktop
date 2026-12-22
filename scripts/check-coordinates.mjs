#!/usr/bin/env node
/**
 * Coordinate gate for the implementation pointers inside `DESIGN.md`.
 *
 * `check-citations.mjs` guards one direction: a `DESIGN.md §x` written in a *source comment*
 * must name a section that exists. This guards the other direction, which nothing checked:
 * DESIGN.md cites implementation code as `symbol`（`file.rs:123`）, and the code moves while
 * the coordinate stays. A reader follows the pointer, lands in unrelated code, and edits the
 * wrong function — which is worse than a missing pointer, because nothing tells them to look.
 * Measured when this gate was written: of 145 symbol-bound coordinates that could be checked,
 * 90 no longer sat on the thing their own sentence claimed.
 *
 * What is being enforced is the sentence's claim, not the file. Landing inside the right file
 * is not the contract; the contract is that a reader finds the named item at that line.
 *
 * Reading a citation:
 *   `symbol`（`file.rs:123`）          symbol binds 123
 *   `symbol`（`a.rs:1`、`b.rs:2`）     symbol binds both
 *   `read_one` `:877`、`PATHSPEC` `:908`  a bare `:NNN` continues the nearest preceding filename
 *   `file.rs:1224-1228`                the claim may sit on any line in the range
 *   `unstage_lines:3939`               name and line share one span — see DEFINES for the check
 *                                      this shape needs and the other three do not
 * A symbol binds a coordinate only across the doc's own punctuation (`（`, `、`, `,`, `:`) — a
 * prose comma does not bind, because `…归一为 `LineModifiers`，`UnifiedView.tsx:46`` names a
 * type declared in `lib/lineSelect.ts` while the coordinate is a call site in another file.
 * Binding the prose noun reports a defect no careful reader would ever hit.
 *
 * Resolution ambiguity is real here (`main.rs` exists under both `bench/` and `src-tauri/`), so
 * the candidate that actually contains the claimed symbol wins. Without that tie-break the
 * gate invents failures instead of finding them. A citation may also name a *dependency* rather
 * than a file of this repository (`tauri-utils-2.11.0/src/config.rs`, cited for a default that
 * is not ours to change); those resolve against the local cargo registry when it is present and
 * are skipped when it is not, because "not on this machine" is not a documentation defect.
 *
 * Codes:
 *   MISSING_FILE  no file in the tree ends with the cited path.
 *   PAST_END      the cited line is beyond the file's end.
 *   UNANCHORED    a bare `:NNN` with no filename anywhere before it on the line.
 *   CLAIM_MOVED   the symbol is in that file, but not within ±WINDOW lines: point it again.
 *   CLAIM_ABSENT  the symbol is not in that file at all (renamed, removed, or never there).
 *
 * Policy — and this is the part that decides whether the gate survives contact with the doc:
 *   §10 决策记录 and §11 讨论日志 are dated records of what was true on a named day. Rewriting
 *     their coordinates would falsify them, the same reason the round-65 entry was corrected in
 *     place rather than quietly edited. Findings there are informational: `--history` lists them,
 *     exit status stays 0.
 *   Everywhere else (the normative body: requirements, ledgers, capability tables) is the part
 *     developers act on. Findings there exit 1.
 *
 * Usage:
 *   node scripts/check-coordinates.mjs              # normative body only, exit 1 on findings
 *   node scripts/check-coordinates.mjs --history    # also list §10/§11 drift, still exit 0
 *   node scripts/check-coordinates.mjs --counts     # findings per code, exit 0
 *   node scripts/check-coordinates.mjs --self-test  # fixtures must all fire
 *
 * Offline, no dependencies: `node:` builtins only. ±WINDOW lines is a precision dial: the doc
 * cites the start of an item while the name appears a few lines into its body, or cites a call
 * while meaning the definition above it. Every finding is meant to be read, never auto-patched.
 */
import { readFileSync, readdirSync } from 'node:fs';
import { join, dirname, resolve } from 'node:path';
import { homedir } from 'node:os';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const WINDOW = 40;
const SKIP_DIRS = new Set(['node_modules', 'target', '.tmp', 'dist', 'build', '.git']);
const CODE_EXT = /\.(rs|tsx|ts|mjs|css|json)$/;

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
    } else if (CODE_EXT.test(entry.name)) {
      const list = byLeaf.get(entry.name) ?? [];
      list.push(resolve(full).slice(ROOT.length + 1).replaceAll('\\', '/'));
      byLeaf.set(entry.name, list);
    }
  }
})(ROOT);

/**
 * Resolve a cited path to the file the sentence means. `main.rs` exists under both `bench/` and
 * `src-tauri/`, so when the sentence names a symbol the candidate holding it wins; without that
 * tie-break the gate invents failures. A `name-<semver>/…` path is a vendored dependency and is
 * answered from the cargo registry (or skipped) rather than reported as missing.
 */
function sourceOf(rel, claim) {
  const leaf = rel.split('/').pop();
  let found = (byLeaf.get(leaf) ?? []).filter((p) => p.endsWith(rel));
  if (found.length === 0) found = vendoredSources(rel);
  if (found.length === 0) return null;
  let chosen = found[0];
  if (claim && found.length > 1) {
    const hit = found.find((p) => linesOf(p).some((l) => mentions(l, claim)));
    if (hit) chosen = hit;
  }
  return { path: chosen, lines: linesOf(chosen) };
}

const sources = new Map();
/**
 * Lines of a resolved target. Tree-relative keys read from ROOT; a vendored dependency is keyed
 * with VENDOR_PREFIX so one cache covers both and no first-party path can collide with it.
 */
const VENDOR_PREFIX = 'vendor:';
function linesOf(key) {
  if (!sources.has(key)) {
    sources.set(key, readFileSync(key.startsWith(VENDOR_PREFIX) ? key.slice(VENDOR_PREFIX.length) : join(ROOT, key), 'utf8').split('\n'));
  }
  return sources.get(key);
}
function mentions(line, name) {
  return new RegExp(`\\b${esc(name)}\\b`).test(line);
}
function esc(name) {
  return name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/**
 * Vendored dependency source. The doc cites `tauri-utils-2.11.0/src/config.rs` for a default that
 * is *not ours to change* — the honest statement of that fact names a file in a crate Cargo.lock
 * pins. Those files are not in the tree, so the tree walk cannot answer; the local cargo registry
 * can, and when the registry is absent (clean CI, another machine) the citation is skipped rather
 * than reported, because "this machine has no registry checkout" is not a defect in the document.
 * Only a path shaped like `name-<semver>/…` is routed here, so a typo in a first-party path still
 * reports MISSING_FILE.
 */
const VENDORED = /^([a-z0-9][a-z0-9_-]*-\d+\.\d+\.\d+[-\w.]*)\/(.+)$/i;
function vendoredSources(rel) {
  const spec = VENDORED.exec(rel);
  if (!spec) return [];
  const root = vendorRoots.get(spec[1]);
  if (!root) return [];
  const wanted = spec[2];
  const leaf = wanted.split('/').pop();
  const keys = [];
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
      } else if (entry.name === leaf && full.replaceAll('\\', '/').endsWith(wanted)) {
        keys.push(VENDOR_PREFIX + full);
      }
    }
  })(root);
  return keys;
}
const vendorRoots = (() => {
  const roots = new Map();
  let registrySrc;
  try {
    registrySrc = join(homedir(), '.cargo', 'registry', 'src');
  } catch {
    return roots;
  }
  let mirrors;
  try {
    mirrors = readdirSync(registrySrc, { withFileTypes: true });
  } catch {
    return roots;
  }
  for (const mirror of mirrors) {
    if (!mirror.isDirectory()) continue;
    let crates;
    try {
      crates = readdirSync(join(registrySrc, mirror.name), { withFileTypes: true });
    } catch {
      continue;
    }
    for (const crate of crates) {
      if (crate.isDirectory() && !roots.has(crate.name)) roots.set(crate.name, join(registrySrc, mirror.name, crate.name));
    }
  }
  return roots;
})();

const SPAN = /`([^`\n]+)`/g;
const QUALIFIED = /^([\w./-]+\.(?:rs|tsx|ts|mjs|json|css))(?::(\d+)(?:-(\d+))?)?((?:[,,/、]\s*:?\d+(?:-\d+)*)?)$/;
const FOLLOW = /^:(\d+)(?:-(\d+))?((?:[,,/、]\s*:?\d+(?:-\d+)*)*)$/;
const BARE_FILE = /^[\w./-]+\.(?:rs|tsx|ts|mjs|json|css)$/;
const SYMBOL = /^[A-Za-z_][\w.]{2,}(?:::[A-Za-z_][\w.]{1,})*$/;
const TIGHT_GAP = /^[（(]?\s*$/;
const RUN_GAP = /^[（(、,，:：\s]{0,3}$/;

/**
 * The doc's fifth shape puts name and line in one span: `unstage_lines:3939`. It needs a
 * stricter claim test than the other four, and the reason is measurable. The other shapes are
 * gap-checked twice over — punctuation binds the name to the coordinate, and the coordinate's
 * filename is a separate span — so a bare identifier in a code span is almost always a code
 * claim. This shape has neither guard, so its "name" swallows everything the doc writes in
 * backticks before a number: `blob 2` and `tag 128` are git's own `<type> <size>` answers quoted
 * from a rev-list probe, `chmod 644` is a mode, `E030:8` is half of the rustc diagnostic
 * `error[E030]: cannot borrow` split by a colon, `base6:4` is prose about a base64 threshold.
 * Binding those reports a defect nobody could follow.
 *
 * So the claim must be *defined* in the file the nearest preceding filename names — `fn`/`struct`
 * /`enum`/`trait`/`const`/`static`/`type`/`interface`/`class`, or an assignment/property shape.
 * That is exactly the claim a reader acts on when they follow `unstage_lines:3939`, and it is the
 * one shape where "mentioned somewhere in the file" is too weak: `blob` and `base6` are mentioned
 * all over `restore.rs` and `imagediff.rs`, so a mention test would happily bind them too. A
 * definition-shaped name in a file that never defines it is still reported (CLAIM_ABSENT), which
 * is the case worth catching: it means the name was renamed or the file was guessed.
 *
 * A separator between name and number is required, in either spelling — `unstage_lines:3939` or
 * `reset_to :2938`. Without that requirement the "name" is any word glued to any digits, which
 * measured one finding worth having against one false positive worth avoiding: `` `not_utf8` ``,
 * a real identifier in `CloneDialog.tsx` the sentence never cited as a coordinate, splits into
 * `not_utf` on line 8. Requiring a separator keeps both spellings the doc actually uses and makes
 * that split impossible, because the name group can only end where a colon or a space begins.
 */
const INLINE = /^([A-Za-z_][A-Za-z0-9_]{2,})\s*:\s*(\d+)(?:-(\d+))?((?:[,,/、]\s*:?\d+(?:-\d+)*)*)$/;

/**
 * The gap that still lets a *following* span be the thing a coordinate names. The doc writes
 * `` `router.rs:2988` `delete_branch` 现在第一件事就是…`` — citation first, name after — and that
 * is the one shape this gate could not see: the number goes stale while the name keeps reading
 * correctly, so the pointer fails silently. Measured when the bind was added: it fires on the
 * §552/§553 ledgers' own sentences, the ones that had already rotted once and been fixed by hand.
 *
 * The gap is deliberately narrower than the backward one. A backward bind is protected by the
 * bracket the doc closes around a citation (`sym`（`file:1`）), so almost any gap means a binding;
 * forward there is no bracket, so only whitespace and the doc's own binding punctuation count.
 * `）` is excluded on purpose: 「`:20`）↔ `match_pattern`」 pairs a UI mirror with its Rust
 * original, and binding `match_pattern` to the *UI* file would report a defect in a sentence that
 * is carefully saying the two live in different files.
 */
const TRAIL_GAP = /^[（(、,，:：\s的]{0,3}$/;

/**
 * The name a span actually claims. Normally that is the last segment: the doc writes
 * `GitSync::remote_prune` and `UpdateOptionsDto.stash_changes`, and the thing a reader greps for is
 * the member. But the engine's user-facing text is addressed by a *dotted key* (`identity.missing`,
 * `error.git_failed`, `refname.invalid`), and a key is one name — taking the tail turns a contract
 * identifier into the English word "missing", which is mentioned in half the files in the tree, so
 * the gate silently checks something else. Measured on this repo before the split was added: every
 * engine key literal is lowercase-with-underscores per segment (`error.git_failed`,
 * `compare.unknown_revision`), while the dotted strings that are *not* keys carry an uppercase
 * segment or a file extension (`CORE.FsMonitor`, `Code.exe`, `README.md`, `core.hooksPath`,
 * `job.pushTag`) and keep the member-segment reading. A message key never names a member of
 * anything, so the two readings cannot be confused for one another.
 */
const MESSAGE_KEY = /^[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)+$/;
const claimOf = (body) => (MESSAGE_KEY.test(body) ? body : body.split('::').pop().split('.').pop());
const DEFINES = (name) =>
  new RegExp(
    `\\b(?:fn|struct|enum|trait|const|static|type|interface|class|function)\\s+${esc(name)}\\b` +
      `|\\bpub\\s+(?:crate\\s+)?fn\\s+${esc(name)}\\b` +
      `|\\b(?:let|let\\s+mut|var|const)\\s+${esc(name)}\\b` +
      `|\\b${esc(name)}\\s*(?::\\s*(?!\\d)[A-Za-z_(\\[]|=\\s*[^=]|=>)`,
  );

/** Parse the doc's code spans on one line into claims, files and coordinates. */
function spansOf(row) {
  const out = [];
  for (const match of row.matchAll(SPAN)) {
    const body = match[1];
    out.push({
      body,
      start: match.index,
      end: match.index + match[0].length,
      qualified: QUALIFIED.exec(body),
      follow: FOLLOW.exec(body),
      inline: INLINE.exec(body),
      bareFile: BARE_FILE.test(body),
      symbol: SYMBOL.test(body),
    });
  }
  return out;
}

function numbersOf(tail) {
  const out = [];
  if (!tail) return out;
  for (const part of tail.split(/[,,/、]/)) {
    const m = /:?(\d+)(?:-(\d+))?/.exec(part.trim());
    if (m) out.push([Number(m[1]), Number(m[2] ?? m[1])]);
  }
  return out;
}

/** Every coordinate on a line, each bound to its claim and file, with the reason it fails. */
function auditLine(row) {
  const spans = spansOf(row);
  const findings = [];
  for (let i = 0; i < spans.length; i += 1) {
    const span = spans[i];
    if (!span.qualified && !span.follow && !span.inline) continue;

    let claim = null;
    let needsDefinition = false;
    if (span.inline) {
      claim = span.inline[1];
      needsDefinition = true;
    } else {
      for (let j = i - 1, edge = span.start; j >= 0; j -= 1) {
        const prev = spans[j];
        const isCite = prev.qualified || prev.follow || prev.bareFile;
        if (!(isCite ? RUN_GAP : TIGHT_GAP).test(row.slice(prev.end, edge))) break;
        if (prev.symbol) {
          claim = claimOf(prev.body);
          break;
        }
        if (!isCite) break;
        edge = prev.start;
      }
      // Nothing precedes this coordinate in a binding position, so let the span that *follows*
      // it name the claim (`router.rs:2988` `delete_branch` 现在第一件事就是…). A stale number
      // in that shape reads perfectly, which is exactly why it needs the check.
      const next = spans[i + 1];
      if (!claim && next?.symbol && TRAIL_GAP.test(row.slice(span.end, next.start))) {
        claim = claimOf(next.body);
      }
    }
    if (!claim || claim.length < 3) continue;

    let file = null;
    let anchored = false;
    // Deliberately gap-blind: the doc continues a previous file in prose (「而同文件的
    // `read_batch` `:119`」), and no gap rule reads that. Binding to the last file named on
    // the line is the reading that matches the sentence; the cost is a missed check when a
    // line names a file for an unrelated reason, and this gate prefers missing a check over
    // reporting a phantom one. The inline shape inherits the same blindness and pays for it the
    // other way: a quoted git answer like `blob 2` can bind to a file named for another reason,
    // which is why that shape also has to clear DEFINES.
    for (let j = i; j >= 0; j -= 1) {
      if (spans[j].qualified) {
        file = spans[j].qualified[1];
        anchored = true;
        break;
      }
      if (spans[j].bareFile) {
        file = spans[j].body;
        anchored = true;
        break;
      }
    }
    if (!anchored) {
      if (!span.inline) findings.push(['UNANCHORED', claim, span.body]);
      continue;
    }

    const ranges = span.qualified
      ? [[Number(span.qualified[2] ?? 0), Number(span.qualified[3] ?? span.qualified[2] ?? 0)], ...numbersOf(span.qualified[4])]
      : span.inline
        ? [[Number(span.inline[2]), Number(span.inline[3] ?? span.inline[2])], ...numbersOf(span.inline[4])]
        : [[Number(span.follow[1]), Number(span.follow[2] ?? span.follow[1])], ...numbersOf(span.follow[3])];

    const target = sourceOf(file, claim);
    if (!target) {
      // A dependency citation on a machine with no registry checkout is unanswerable, not wrong.
      const spec = VENDORED.exec(file);
      if (spec && !vendorRoots.has(spec[1])) continue;
      findings.push(['MISSING_FILE', claim, `${file}:${ranges.map(([a, b]) => (a === b ? a : `${a}-${b}`)).join('、')}`]);
      continue;
    }
    // The inline shape claims a definition, so "the name appears somewhere in this file" is not
    // the claim. A definition-shaped name that this file never defines is renamed or misfiled —
    // exactly the pointer that sends a reader to the wrong file, so it is reported, not excused.
    const defines = needsDefinition ? DEFINES(claim) : null;
    for (const [from, to] of ranges) {
      if (!from) continue;
      if (to > target.lines.length) {
        findings.push(['PAST_END', claim, `${file}:${from}-${to} (file has ${target.lines.length})`]);
        continue;
      }
      const lo = Math.max(0, from - 1 - WINDOW);
      const hi = Math.min(target.lines.length, to + WINDOW);
      const window = target.lines.slice(lo, hi);
      if (defines ? window.some((l) => defines.test(l)) : window.some((l) => mentions(l, claim))) continue;
      const hits = target.lines.map((l, idx) => ((defines ? defines.test(l) : mentions(l, claim)) ? idx + 1 : 0)).filter(Boolean);
      const near = hits.length ? hits.reduce((a, b) => (Math.abs(b - from) < Math.abs(a - from) ? b : a)) : null;
      findings.push([
        hits.length ? 'CLAIM_MOVED' : 'CLAIM_ABSENT',
        claim,
        `${file}:${from}${to !== from ? `-${to}` : ''} → ${target.path}${near ? ` nearest ${near}` : ' not present'}`,
      ]);
    }
  }
  return findings;
}

const HISTORY = /^## 1[01]\./;
const SECTION = /^## /;
const design = readFileSync(join(ROOT, 'DESIGN.md'), 'utf8').split('\n');
const live = [];
const history = [];
let inHistory = false;
design.forEach((row, index) => {
  // §12 exists after §11, so the flag has to clear: the record sections are exactly §10 and
  // §11, not "everything after §10".
  if (SECTION.test(row)) inHistory = HISTORY.test(row);
  const found = auditLine(row);
  (inHistory ? history : live).push(...found.map((f) => ({ line: index + 1, code: f[0], claim: f[1], where: f[2] })));
});

const counts = (list) => {
  const by = {};
  for (const f of list) by[f.code] = (by[f.code] ?? 0) + 1;
  return by;
};

if (process.argv.includes('--counts')) {
  console.log(`normative findings ${live.length}`, JSON.stringify(counts(live)));
  console.log(`record findings ${history.length}`, JSON.stringify(counts(history)));
  process.exit(0);
}

if (process.argv.includes('--self-test')) {
  // Fixtures are real files with deliberately wrong (and deliberately right) coordinates,
  // because a fixture that injects a virtual tree would test the fixture code, not the
  // resolver a failing run actually depends on.
  const HITS = 'core/src/adapters/fsread.rs'; // read_batch is defined in this file
  const fixtures = [
    ['CLAIM_MOVED', `\`read_batch\`（\`${HITS}:1\`）`],
    ['CLAIM_ABSENT', `\`read_batch_that_never_existed\`（\`${HITS}:174\`）`],
    ['MISSING_FILE', `\`read_batch\`（\`adapters/not_a_real_file.rs:1\`）`],
    ['PAST_END', `\`read_batch\`（\`${HITS}:99999\`）`],
    ['UNANCHORED', '`read_batch`（`:12`）'],
    // The inline shape, both directions: it must catch a stale pointer and must not invent one.
    // A passing "must not fire" fixture proves nothing unless its positive twin fires, so both
    // spellings get a stale coordinate as well as a correct one below.
    ['CLAIM_MOVED', `\`${HITS}\` 的 \`read_batch:1\` 是这个形状`],
    ['CLAIM_MOVED', `\`${HITS}\` 的 \`read_batch :1\` 是带空格的形状`],
    // Forward bind, the shape the §548 ledger actually writes: citation first, name after. Before
    // this bind existed the number could rot while the name kept reading correctly.
    ['CLAIM_MOVED', `\`${HITS}:1\` \`read_batch\` 现在第一件事就是读盘`],
  ];
  const failures = [];
  for (const [want, row] of fixtures) {
    const got = auditLine(row).map((f) => f[0]);
    if (!got.includes(want)) failures.push(`${want} did not fire on ${row} (got ${JSON.stringify(got)})`);
  }
  const wellFormed = [
    `\`read_batch\`（\`${HITS}:174\`）`,
    `\`read_batch\` range \`${HITS}:174-178\``,
    `\`${HITS}\` 的 \`read_batch\` \`:174\` continues the file named before it`,
    `\`read_batch\`（\`${HITS}:174\`、\`:174\`）`,
    // Inline, spelled each way the doc spells it: colon tight, and colon preceded by a space
    // (`reset_to :2938` — the shape line 548 uses for its five guard-ladder lanes).
    `\`${HITS}\` 的 \`read_batch:174\` 是紧凑写法`,
    `\`${HITS}\` 的 \`read_batch :174\` 是带空格的写法`,
    // Measured non-claims: git's own `<type> <size>` answer and an identifier whose tail is a
    // digit. Both matched the inline shape in an earlier draft and both are prose.
    `\`ports/mod.rs:1\` 答 \`blob 11\``,
    `\`ui/src/components/clone/CloneDialog.tsx:1\` 有 \`not_utf8\``,
    // Forward bind with a correct number, and the mirror sentence the TRAIL_GAP comment excludes:
    // `）` is not a binding gap, because the span after it names a symbol in *another* file.
    `\`${HITS}:174\` \`read_batch\` 现在第一件事就是读盘`,
    '`matchProtectedPattern`（`ui/src/lib/protectedBranches.ts:20`）↔ `match_pattern`',
  ];
  for (const row of wellFormed) {
    const got = auditLine(row).map((f) => `${f[0]} ${f[2]}`);
    if (got.length) failures.push(`a well-formed citation fired: ${row} → ${got.join('; ')}`);
  }
  if (failures.length) {
    for (const f of failures) console.log(`SELF-TEST FAIL ${f}`);
    process.exit(1);
  }
  console.log(`check-coordinates self-test: ${fixtures.length + wellFormed.length} fixtures pass`);
  process.exit(0);
}

if (process.argv.includes('--history')) {
  for (const f of history) console.log(`${f.line} ${f.code} ${f.claim} ${f.where}`);
  console.log(`§10/§11 records: ${history.length} coordinate findings left as written (dated records, not contracts)`);
}

for (const f of live) console.log(`DESIGN.md:${f.line} ${f.code} ${f.claim} ${f.where}`);
if (live.length) {
  console.log(`coordinates: ${live.length} normative citation(s) no longer point at what the sentence claims.`);
  console.log('Fix the pointer, or name the section it now lives in. Do not relax this gate to pass.');
  process.exit(1);
}
console.log(`coordinates: normative DESIGN.md citations resolve${history.length ? `; ${history.length} left as written in dated §10/§11 records` : ''}.`);
